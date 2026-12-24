use std::collections::BTreeSet;
use std::time::Duration;

use clap::{Arg, Command};
use tracing::info;
use wminspect::core::colorized_output::{ColorizedFormatter, OutputMode};
use wminspect::core::facts::Sensitivity;
use wminspect::core::output::emit;
use wminspect::core::tracing::init_tracing;
use wminspect::desktop::{DesktopEntry, DesktopIndex};
use wminspect::dsl;
use wminspect::runtime::checkup::Checkup;
use wminspect::runtime::{ViewOptions, disclosure, legacy, session};

/// Stop on rules that cannot be used. Carrying on would list every window and look like a
/// filter that matched everything.
fn or_exit<T>(what: &str, result: Result<T, dsl::SheetDecodeError>) -> T {
    result.unwrap_or_else(|err| {
        for error in &err.errors {
            eprintln!("{what}: {error}");
        }
        std::process::exit(2);
    })
}

/// Look for mistakes that rules have wherever they are used. Returns whether there are none.
/// `allowed` is what a model on another machine may see, if somebody has said so.
fn check_sheets(
    files: &[&String],
    allowed: Option<BTreeSet<Sensitivity>>,
) -> Result<bool, dsl::SheetDecodeError> {
    let mut rules = dsl::RuleSet::default();
    for file in files {
        or_exit(file, rules.add_file(file));
    }
    let program = session::compile(&rules)?;
    // Rules of both versions are not compared with each other: where version 2 finds no title,
    // version 1 has an empty one.
    let old = legacy::as_program(&rules.legacy);
    let lines = [&old, &program].into_iter();
    let lines = lines.flat_map(|program| Checkup::of(program).report(program));
    let mut lines: Vec<dsl::v2::Diagnostic> = lines.collect();
    if files.len() > 1 {
        // The lines are counted in each file.
        lines
            .iter_mut()
            .for_each(|line| line.at = Default::default());
    }
    let mut lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
    let mut notes = Vec::new();
    let given_away =
        |groups: &BTreeSet<_>| disclosure::warnings(&program, &ViewOptions::default(), groups);
    match &allowed {
        Some(groups) => lines.extend(given_away(groups)),
        // Whether that is a mistake depends on what will be allowed.
        None => {
            use Sensitivity::*;
            for groups in [
                &[Basic][..],
                &[Basic, Title],
                &[Basic, Project],
                &[Basic, Title, Project],
            ] {
                let names: Vec<&str> = groups.iter().map(|group| group.name()).collect();
                let names = names.join(",");
                let lines = given_away(&groups.iter().copied().collect());
                let lines = lines.iter();
                notes.extend(lines.map(|it| format!("note: with --allow-remote {names}, {it}")));
            }
        }
    }
    let is_clean = lines.is_empty();
    if is_clean {
        lines.push("no problems found".to_string());
    }
    lines.iter().chain(&notes).for_each(emit);
    Ok(is_clean)
}

fn list_apps(json: bool) {
    let index = DesktopIndex::from_env();
    let mut entries: Vec<&DesktopEntry> = index.entries().iter().map(|entry| &**entry).collect();
    entries.sort_by(|a, b| (&a.id, &a.path).cmp(&(&b.id, &b.path)));
    if json {
        let report = serde_json::json!({
            "version": index.version(),
            "directories": index.dirs(),
            "entries": entries,
            "problems": index.problems(),
        });
        emit(serde_json::to_string_pretty(&report).unwrap());
        return;
    }
    for entry in &entries {
        emit(format!(
            "{}\t{}\t{}",
            entry.id,
            entry.startup_wm_class.as_deref().unwrap_or("-"),
            entry.categories.join(";")
        ));
    }
    emit(format!(
        "{} applications, {} with StartupWMClass, {} with categories",
        entries.len(),
        entries
            .iter()
            .filter(|entry| entry.startup_wm_class.is_some())
            .count(),
        entries
            .iter()
            .filter(|entry| !entry.categories.is_empty())
            .count(),
    ));
    for problem in index.problems() {
        eprintln!("{}: {}", problem.path.display(), problem.message);
    }
}

/// `0x3400021` or its decimal form.
fn parse_xid(text: &str) -> Result<u32, String> {
    let number = match text.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => text.parse(),
    };
    number.map_err(|_| "not a window id".to_string())
}

fn parse_binding(text: &str) -> Result<(u32, String), String> {
    let (xid, project) = text.split_once('=').ok_or("write XID=PROJECT")?;
    if project.is_empty() {
        return Err("the project has no name".to_string());
    }
    Ok((parse_xid(xid)?, project.to_string()))
}

/// `500ms`, `5s` or `2m`.
fn parse_time(text: &str) -> Result<Duration, String> {
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.');
    let (number, unit) = text.split_at(split.unwrap_or(text.len()));
    let number: f64 = number.parse().map_err(|_| "write 500ms or 5s")?;
    let seconds = match unit {
        "ms" => number / 1000.0,
        "s" => number,
        "m" => number * 60.0,
        _ => return Err("write 500ms or 5s".to_string()),
    };
    Duration::try_from_secs_f64(seconds).map_err(|err| err.to_string())
}

fn parse_share(text: &str) -> Result<f64, String> {
    text.parse()
        .ok()
        .filter(|value| (0.0..=1.0).contains(value))
        .ok_or_else(|| "a number from 0 to 1".to_string())
}

/// Groups of data the user lets out of memory or off the machine.
fn parse_group(text: &str) -> Result<Sensitivity, String> {
    use Sensitivity::*;
    [Basic, Title, Project, Local]
        .into_iter()
        .find(|group| group.name() == text)
        .ok_or_else(|| "use basic, title, project or local".to_string())
}

fn formatter(matches: &clap::ArgMatches) -> ColorizedFormatter {
    let mut formatter = ColorizedFormatter::new();
    if matches.get_flag("no-color") {
        formatter.set_mode(OutputMode::NoColor);
    } else if matches.get_flag("concise") {
        formatter.set_mode(OutputMode::Concise);
    } else if matches.get_flag("colored") {
        formatter.set_mode(OutputMode::Colorized);
    }
    formatter
}

/// Options that version 1 knows nothing about. Any of them selects the new runtime, which
/// evaluates version 1 rules as well.
#[cfg(feature = "x11")]
const SEMANTIC_OPTIONS: [&str; 10] = [
    "explain",
    "include-frames",
    "project",
    "goal",
    "context",
    "bind",
    "pin",
    "provider",
    "record",
    "trace-dir",
];

#[cfg(feature = "x11")]
fn given(matches: &clap::ArgMatches, name: &str) -> bool {
    matches.value_source(name) == Some(clap::parser::ValueSource::CommandLine)
}

/// A decision service, and what it may see. Says so before anything is sent.
#[cfg(all(feature = "x11", feature = "models"))]
fn service(
    matches: &clap::ArgMatches,
    jev: bool,
    timeout: Duration,
    min_confidence: f64,
) -> Result<
    (
        wminspect::providers::systemone::Service,
        wminspect::runtime::ModelPolicy,
    ),
    String,
> {
    use std::collections::BTreeSet;
    use wminspect::providers::systemone::{Service, is_loopback};
    use wminspect::runtime::ModelPolicy;

    const KEY: &str = "TYPESAFE_API_KEY";
    let text = |name| matches.get_one::<String>(name).cloned();
    let (url, model) = match jev {
        true => ("https://api.typesafe.ai/v1/systemone", "jev-1.14.0"),
        false => ("http://127.0.0.1:8093/v1/systemone", "local"),
    };
    let url = text("provider-url").unwrap_or_else(|| url.to_string());
    let model = text("model").unwrap_or_else(|| model.to_string());
    let remote = !is_loopback(&url);
    let key = if jev {
        if remote && !url.starts_with("https://") {
            return Err(format!("the key is not sent to {url} without encryption"));
        }
        Some(secret(KEY, matches.get_one::<String>("env-file"))?)
    } else {
        None
    };
    let allowed: BTreeSet<Sensitivity> = matches
        .get_many("allow-remote")
        .into_iter()
        .flatten()
        .copied()
        .collect();
    let allowed = if remote {
        if allowed.is_empty() {
            return Err(format!(
                "{url} is not on this machine; say what it may see, for example --allow-remote basic,title"
            ));
        }
        if allowed.contains(&Sensitivity::Local) {
            return Err("paths and host names never leave this machine".to_string());
        }
        let groups: Vec<&str> = allowed.iter().map(|group| group.name()).collect();
        eprintln!(
            "questions go to {url} ({model}); it may see: {}",
            groups.join(", ")
        );
        allowed
    } else {
        eprintln!("questions go to {url} ({model}), on this machine");
        use Sensitivity::*;
        [Basic, Title, Project, Local].into()
    };
    let budget = matches.get_one::<u32>("model-budget").unwrap();
    eprintln!("at most {budget} questions in this session");
    let profile = profile(matches)?;
    let policy = ModelPolicy {
        provider: if jev { "jev" } else { "local" }.to_string(),
        model: model.clone(),
        allowed,
        min_confidence,
        profile,
    };
    let service = Service {
        url,
        model,
        key,
        timeout,
        // One graphics card answers one call after another; a hosted service does not mind.
        workers: if remote { 4 } else { 1 },
    };
    Ok((service, policy))
}

/// What is known about the models that may answer; `None` when the user trusts them anyway.
#[cfg(all(feature = "x11", feature = "models"))]
fn profile(matches: &clap::ArgMatches) -> Result<Option<wminspect::runtime::Profile>, String> {
    use wminspect::runtime::Profile;

    if matches.get_flag("trust-answers") {
        return Ok(None);
    }
    let given = matches.get_one::<String>("model-profile");
    let path = given
        .map(std::path::PathBuf::from)
        .or_else(|| wminspect::teach::user_file("models.json"));
    let found = path.as_deref().map(Profile::load).transpose()?.flatten();
    if let (None, Some(path)) = (&found, &path) {
        let path = path.display();
        if given.is_some() {
            return Err(format!("{path}: no such file"));
        }
        eprintln!(
            "no record of how good models are in {path}: answers mark windows but hide none, and scores do not count"
        );
    }
    Ok(Some(found.unwrap_or_default()))
}

/// A key from the environment or from a file of `NAME=value` lines, never from the command
/// line, where others can see it.
#[cfg(all(feature = "x11", feature = "models"))]
fn secret(name: &str, file: Option<&String>) -> Result<String, String> {
    let value = match file {
        None => std::env::var(name).ok(),
        Some(file) => std::fs::read_to_string(file)
            .map_err(|err| format!("{file}: {err}"))?
            .lines()
            .filter_map(|line| line.trim().split_once('='))
            .find(|(key, _)| key.trim_start_matches("export ").trim() == name)
            .map(|(_, value)| value.trim().trim_matches(['"', '\'']).to_string()),
    };
    value.filter(|value| !value.is_empty()).ok_or_else(|| {
        let place = file.map_or("the environment", String::as_str);
        format!("there is no {name} in {place}; it can be read from a file with --env-file")
    })
}

#[cfg(feature = "x11")]
fn semantic_options(
    matches: &clap::ArgMatches,
    rules: dsl::RuleSet,
    formatter: ColorizedFormatter,
) -> wminspect::driver::Options {
    use wminspect::context::ContextSource;
    use wminspect::core::facts::MILLISECOND;
    use wminspect::driver::{Keep, Options, ProviderChoice};
    use wminspect::providers::mock::Script;
    use wminspect::runtime::{Config, ModelPolicy, ViewOptions};

    let fail = |message: String| -> ! {
        eprintln!("{message}");
        std::process::exit(2);
    };
    let monitor = matches.get_flag("monitor") || matches.subcommand_matches("monitor").is_some();
    let path = |name| {
        matches
            .get_one::<String>(name)
            .map(std::path::PathBuf::from)
    };
    if !monitor && given(matches, "trace-dir") {
        fail("--trace-dir needs --monitor: evidence is a stretch of time".to_string());
    }
    let name = matches.get_one::<String>("provider").unwrap();
    let min_confidence = *matches.get_one::<f64>("min-confidence").unwrap();
    let defaults = Config::default();
    let (provider, model) = match name.split_once(':') {
        None if name == "none" => (ProviderChoice::None, None),
        #[cfg(feature = "models")]
        None if name == "local" || name == "jev" => {
            let timeout = Duration::from_micros(defaults.request_timeout);
            let (service, policy) = service(matches, name == "jev", timeout, min_confidence)
                .unwrap_or_else(|error| fail(error));
            (ProviderChoice::Service(service), Some(policy))
        }
        Some(("mock", file)) => {
            use Sensitivity::*;
            let script = Script::load(file.as_ref()).unwrap_or_else(|error| fail(error));
            let policy = ModelPolicy {
                provider: "mock".to_string(),
                model: "script".to_string(),
                // The script is a local file; nothing leaves this process.
                allowed: [Basic, Title, Project, Local].into(),
                min_confidence,
                // Its answers are the user's own.
                profile: None,
            };
            (ProviderChoice::Mock(script), Some(policy))
        }
        _ => fail(format!(
            "unknown provider {name:?}; use none, {}or mock:FILE",
            if cfg!(feature = "models") {
                "local, jev "
            } else {
                ""
            }
        )),
    };
    let service_options = [
        "provider-url",
        "model",
        "env-file",
        "allow-remote",
        "model-profile",
        "trust-answers",
    ];
    if let ProviderChoice::None | ProviderChoice::Mock(_) = &provider
        && let Some(option) = service_options.iter().find(|option| given(matches, option))
    {
        fail(format!("--{option} needs --provider local or jev"));
    }
    Options {
        rules,
        provider,
        config: Config {
            model,
            budget: *matches.get_one("model-budget").unwrap(),
            // A single query looks at one moment, where nothing keeps changing.
            settle: if monitor { 50 * MILLISECOND } else { 0 },
            view: ViewOptions {
                mapped_only: matches.get_flag("only-mapped"),
                omit_hidden: matches.get_flag("omit-hidden"),
                clients_only: matches.get_flag("clients-only"),
                no_override_redirect: matches.get_flag("no-override-redirect"),
                include_frames: matches.get_flag("include-frames"),
            },
            ..defaults
        },
        context: ContextSource {
            file: path("context"),
            directory: path("project"),
            goal: matches.get_one("goal").cloned(),
        },
        monitor,
        deadline: *matches.get_one("deadline").unwrap(),
        binds: matches
            .get_many("bind")
            .into_iter()
            .flatten()
            .cloned()
            .collect(),
        pins: matches
            .get_many("pin")
            .into_iter()
            .flatten()
            .copied()
            .collect(),
        keep: Keep {
            recording: path("record"),
            traces: path("trace-dir"),
            groups: matches
                .get_many("record-keep")
                .into_iter()
                .flatten()
                .copied()
                .collect(),
        },
        printer: wminspect::terminal::Printer::new(
            formatter,
            matches.get_flag("explain"),
            matches.get_flag("num"),
        ),
    }
}

/// Run a recorded session again. Returns whether it went as recorded.
fn replay(matches: &clap::ArgMatches, formatter: ColorizedFormatter) -> Result<bool, String> {
    use wminspect::runtime::replay::Recording;

    let path = std::path::Path::new(matches.get_one::<String>("session").unwrap());
    let recording = Recording::load(path)?;
    if !recording.complete {
        eprintln!("the recording breaks off; the session was not ended in an orderly way");
    }
    if matches.get_flag("rejudge") {
        let mut rules = dsl::RuleSet::default();
        for file in matches.get_many::<String>("rules").into_iter().flatten() {
            or_exit(file, rules.add_file(file));
        }
        let comparison = recording.rejudge(rules)?;
        emit(&comparison);
        let output = match matches.get_one::<String>("output") {
            Some(output) => std::path::PathBuf::from(output),
            None => {
                let candidate = &comparison.candidate;
                path.with_extension(format!("{candidate}.rejudge.json"))
            }
        };
        comparison
            .save(&output)
            .map_err(|err| format!("cannot write {}: {err}", output.display()))?;
        eprintln!("saved to {}", output.display());
        return Ok(true);
    }

    #[cfg(feature = "models")]
    if matches.get_flag("questions") {
        let store = matches.get_one::<String>("store");
        questions(&recording, store.map(std::path::PathBuf::from))?;
        return Ok(true);
    }

    let mut printer =
        wminspect::terminal::Printer::new(formatter, matches.get_flag("explain"), false);
    if recording.header.monitor {
        printer = printer.with_times();
    }
    let mut replay = recording.replay()?;
    let mut steps = 0;
    while let Some((_, effects)) = replay.step() {
        steps += 1;
        match recording.header.monitor {
            true if steps == 1 => printer.begin(&replay.engine, effects),
            true => printer.changes(&replay.engine, &effects),
            false => {}
        }
    }
    if !recording.header.monitor {
        printer.list(&replay.engine);
    }
    match replay.differs_at {
        None => {
            eprintln!("{}", replay.engine.summary());
            eprintln!("{steps} steps, all as recorded; replaying asked nobody and did nothing");
        }
        Some(step) => eprintln!(
            "step {step} did not turn out as recorded by wminspect {}",
            recording.header.program
        ),
    }
    Ok(replay.differs_at.is_none())
}

fn confirmed(matches: &clap::ArgMatches, question: &str) -> bool {
    use std::io::Write;

    if matches.get_flag("yes") {
        return true;
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    matches!(answer.trim(), "y" | "Y" | "yes")
}

/// The questions of a recording with their answers, one JSON object per line.
#[cfg(feature = "models")]
fn questions(
    recording: &wminspect::runtime::replay::Recording,
    store: Option<std::path::PathBuf>,
) -> Result<(), String> {
    let corrections = wminspect::teach::Store::at(store)?.load()?;
    let found = wminspect::cases::collect(recording, &corrections)?;
    for case in &found.cases {
        emit(serde_json::to_string(case).map_err(|err| err.to_string())?);
    }
    let judged = found.cases.iter().filter(|case| case.expected.is_some());
    eprintln!(
        "{} questions with answers, {} of them corrected or confirmed",
        found.cases.len(),
        judged.count()
    );
    if found.unanswered > 0 {
        eprintln!("{} questions got no answer", found.unanswered);
    }
    if found.redacted > 0 {
        eprintln!(
            "{} left out: the recording does not have their texts (--record-keep title,project,local keeps them)",
            found.redacted
        );
    }
    for statement in found.unfit {
        eprintln!("{statement} is no answer to its question");
    }
    Ok(())
}

/// Take a correction, or turn the corrections so far into a rule.
fn teach(matches: &clap::ArgMatches) -> Result<(), String> {
    use wminspect::runtime::replay::Recording;
    use wminspect::teach::{Statement, Store, apply, undo};

    let path = |name| {
        matches
            .get_one::<String>(name)
            .map(std::path::PathBuf::from)
    };
    if let Some(file) = path("undo") {
        undo(&file)?;
        eprintln!("{} is what it was before", file.display());
        return Ok(());
    }

    let words = matches.get_many::<String>("what").into_iter().flatten();
    let (statements, windows): (Vec<_>, Vec<_>) = words.partition(|word| word.contains('='));
    let [statement] = statements[..] else {
        return Err("say what is right, for example role=overlay".to_string());
    };
    let statement = Statement::parse(statement)?;
    let xid = match windows[..] {
        [] => None,
        [xid] => Some(parse_xid(xid).map_err(|error| format!("{xid}: {error}"))?),
        _ => return Err("one window at a time".to_string()),
    };
    let store = Store::at(path("store"))?;
    let wanted = matches.get_one::<u32>("apply").copied();
    if !matches.get_flag("suggest") && wanted.is_none() {
        return correct(matches, &store, statement, xid);
    }

    if xid.is_some() {
        return Err("a suggestion is made from all corrections, not from one window".to_string());
    }
    let files = matches.get_many::<String>("holdout").into_iter().flatten();
    let recordings: Vec<Recording> = files
        .map(|file| Recording::load(file.as_ref()))
        .collect::<Result<_, _>>()?;
    let (candidates, checked) = suggest(&store, &statement, &recordings)?;
    let Some(wanted) = wanted else { return Ok(()) };
    let candidate = candidates
        .get((wanted as usize).wrapping_sub(1))
        .ok_or_else(|| format!("there is no candidate {wanted}"))?;
    if !checked {
        return Err(
            "not written: nothing but the corrections themselves speaks for it; check it on another session, for example with --holdout SESSION".to_string(),
        );
    }
    let file = path("to").unwrap();
    let question = format!(
        "Add `when {candidate} => {};` to decision {} in {}?",
        statement.value,
        statement.name,
        file.display()
    );
    if !confirmed(matches, &question) {
        return Err("nothing was changed".to_string());
    }
    let old = apply(&file, &statement, candidate)?;
    eprintln!(
        "{} is changed; the version before is {} (teach --undo {})",
        file.display(),
        old.display(),
        file.display()
    );
    Ok(())
}

/// Show what is known about the window, and keep it with the right answer.
fn correct(
    matches: &clap::ArgMatches,
    store: &wminspect::teach::Store,
    statement: wminspect::teach::Statement,
    xid: Option<u32>,
) -> Result<(), String> {
    use wminspect::core::facts::Fact;
    use wminspect::runtime::explain::show_fact;
    use wminspect::runtime::replay::Recording;
    use wminspect::teach::{Correction, find};

    let event = matches.get_one::<u64>("event").copied();
    let (session, window, facts) = match (matches.get_one::<String>("session"), xid) {
        (Some(file), _) => {
            let recording = Recording::load(file.as_ref())?;
            let (window, facts) = find(&recording, xid, event)?;
            (recording.header.session.to_string(), window, facts)
        }
        (None, None) => return Err("name a window by its id".to_string()),
        #[cfg(feature = "x11")]
        (None, Some(xid)) => wminspect::driver::look(xid)?,
        #[cfg(not(feature = "x11"))]
        (None, Some(_)) => return Err("name a recording with --session".to_string()),
    };
    let groups = matches
        .get_many::<Sensitivity>("keep")
        .into_iter()
        .flatten();
    let kept = groups.copied().collect();
    let correction = Correction::new(session, window, event, statement, &facts, &kept);
    emit(format!("window {window}"));
    for (field, observation) in &facts {
        if field.is_internal() || matches!(observation.fact, Fact::Missing(_)) {
            continue;
        }
        let omitted = match correction.facts.contains_key(field) {
            true => "",
            false => "  (will not be saved)",
        };
        let fact = show_fact(&observation.fact);
        emit(format!("  {:<22} {fact}{omitted}", field.name()));
    }
    let question = format!("Save {} for this window?", correction.statement);
    if !confirmed(matches, &question) {
        return Err("nothing was saved".to_string());
    }
    store
        .add(&correction)
        .map_err(|err| format!("{}: {err}", store.path().display()))?;
    eprintln!("saved to {}", store.path().display());
    Ok(())
}

/// Print conditions made from the corrections and how they do on other sessions. Returns
/// them, and whether there was another session.
fn suggest(
    store: &wminspect::teach::Store,
    statement: &wminspect::teach::Statement,
    recordings: &[wminspect::runtime::replay::Recording],
) -> Result<(Vec<wminspect::teach::Candidate>, bool), String> {
    use wminspect::core::facts::FieldId;
    use wminspect::runtime::explain::show_fact;
    use wminspect::teach::{Sample, Split, check, suggest};

    let split = Split::new(store.load()?, statement, recordings);
    let candidates = suggest(&split.training, statement);
    if candidates.is_empty() {
        return Err(format!(
            "the corrections in {} suggest no condition for {statement}",
            store.path().display()
        ));
    }
    let labelled = split.samples.iter().filter(|sample| sample.value.is_some());
    let (all, labelled) = (split.samples.len(), labelled.count());
    if split.held_out.is_empty() {
        eprintln!("all corrections are from one session, so nothing is left to check against");
    } else {
        eprintln!(
            "checked on {all} windows of {} other session(s), {labelled} of them corrected",
            split.held_out.len()
        );
    }
    let describe = |sample: &Sample| {
        let fact = |field| sample.facts.get(&field).map(|found| show_fact(&found.fact));
        format!(
            "{} in session {}, class {}, override_redirect {}",
            sample.window,
            sample.session,
            fact(FieldId::WmClass).unwrap_or_default(),
            fact(FieldId::OverrideRedirect).unwrap_or_default()
        )
    };
    for (number, candidate) in candidates.iter().enumerate() {
        emit(format!(
            "{}. {candidate} => {}",
            number + 1,
            statement.value
        ));
        let score = check(candidate, statement, &split.samples);
        emit(format!(
            "   from {} correction(s); {} right, {} missed, {} wrong, {} matches nobody has judged",
            candidate.from,
            score.hits,
            score.missed.len(),
            score.wrong.len(),
            score.unknown.len()
        ));
        for (what, samples) in [
            ("missed", &score.missed),
            ("wrong", &score.wrong),
            ("not judged", &score.unknown),
        ] {
            for sample in samples.iter().take(5) {
                emit(format!("   {what}: {}", describe(sample)));
            }
        }
    }
    // Without a corrected window there is no telling what is missed.
    Ok((candidates, labelled > 0))
}

pub fn main() {
    init_tracing();
    info!("Application started");
    let matches = Command::new("wminspect")
        .version(env!("CARGO_PKG_VERSION"))
        .author("Window Manager Inspector Team")
        .about("A tool for inspecting X11 window manager state and monitoring window events")
        .long_about("wminspect is a comprehensive tool for inspecting X11 window manager state, \nmonitoring window events, and applying filtering rules to window collections.")
        .args(&[
            Arg::new("only-mapped").short('v').long("only-mapped")
                .help("Show only mapped windows (exclude unmapped/hidden)").action(clap::ArgAction::SetTrue),
            Arg::new("colored").short('c').long("colored")
                .help("Enable colored output for better readability").action(clap::ArgAction::SetTrue),
            Arg::new("concise").long("concise")
                .help("Use concise output format (less verbose)").action(clap::ArgAction::SetTrue),
            Arg::new("no-color").long("no-color")
                .help("Disable colored output").action(clap::ArgAction::SetTrue),
            Arg::new("monitor").short('m').long("monitor")
                .help("Run in monitor mode (watch for window events)").action(clap::ArgAction::SetTrue),
            Arg::new("filter").short('f').long("filter").value_name("RULE")
                .help("Apply filtering rules to window collection\n(use --show-grammar for rule syntax)"),
            Arg::new("rules").short('r').long("rules").value_name("FILE")
                .help("Load rules from a sheet file; can be repeated").action(clap::ArgAction::Append),
            Arg::new("preset").long("preset").value_name("NAME")
                .help("Load a built-in preset before applying --filter; can be repeated")
                .action(clap::ArgAction::Append),
            Arg::new("omit-hidden").short('o').long("omit-hidden")
                .help("Omit hidden/iconified windows from output").action(clap::ArgAction::SetTrue),
            Arg::new("no-override-redirect").short('O').long("no-override-redirect")
                .help("Ignore override-redirect windows (popups, tooltips)").action(clap::ArgAction::SetTrue),
            Arg::new("no-special").short('s').long("no-special")
                .help("Ignore special windows (docks, panels, etc.)").action(clap::ArgAction::SetTrue),
            Arg::new("num").short('n').long("num")
                .help("Show event sequence numbers in monitor mode").action(clap::ArgAction::SetTrue),
            Arg::new("diff").short('d').long("diff")
                .help("Highlight differences between consecutive events").action(clap::ArgAction::SetTrue),
            Arg::new("clients-only").short('C').long("clients-only")
                .help("Trace only client windows (managed by window manager)").action(clap::ArgAction::SetTrue),
            Arg::new("show-grammar").long("show-grammar")
                .help("Show detailed grammar for filter rule syntax").action(clap::ArgAction::SetTrue),
        ])
        .next_help_heading("Semantic rules")
        .args(&[
            Arg::new("explain").long("explain")
                .help("Show where facts come from and why each window is kept or left out")
                .action(clap::ArgAction::SetTrue),
            Arg::new("include-frames").long("include-frames")
                .help("List window manager frames next to the clients inside them")
                .action(clap::ArgAction::SetTrue),
            Arg::new("project").long("project").value_name("DIR")
                .help("The project you are working on; only the directory's name is used"),
            Arg::new("goal").long("goal").value_name("TEXT")
                .help("What you are trying to do"),
            Arg::new("context").long("context").value_name("FILE")
                .help("Read project name, aliases, goal and topics from a TOML file\n(--project and --goal win over it; changes are picked up while monitoring)"),
            Arg::new("bind").long("bind").value_name("XID=PROJECT").value_parser(parse_binding)
                .help("Tie one window to a project; can be repeated").action(clap::ArgAction::Append),
            Arg::new("pin").long("pin").value_name("XID").value_parser(parse_xid)
                .help("Pin one window; can be repeated").action(clap::ArgAction::Append),
        ])
        .next_help_heading("Model provider (off unless chosen here; rules cannot turn it on)")
        .args(&[
            Arg::new("provider").long("provider").value_name("PROVIDER")
                .help("Who answers the questions of rules: none, local (a decision service on this\nmachine), jev (hosted), or mock:FILE for scripted replies")
                .default_value("none"),
            Arg::new("provider-url").long("provider-url").value_name("URL")
                .help("Address of the decision service"),
            Arg::new("model").long("model").value_name("NAME")
                .help("Model to ask for"),
            Arg::new("env-file").long("env-file").value_name("FILE")
                .help("Read TYPESAFE_API_KEY from this file instead of the environment"),
            Arg::new("allow-remote").long("allow-remote").value_name("GROUPS")
                .help("What a service on another machine may see: basic,title,project\n(basic: states, classes and application ids; paths and host names never leave)")
                .value_delimiter(',').value_parser(parse_group).action(clap::ArgAction::Append),
            Arg::new("model-budget").long("model-budget").value_name("N").default_value("200")
                .help("Requests this session may make").value_parser(clap::value_parser!(u32)),
            Arg::new("min-confidence").long("min-confidence").value_name("P").default_value("0.5")
                .help("Take choices that are less likely right than this as no answer\n(by the model's record or, without one, by its own word)").value_parser(parse_share),
            Arg::new("model-profile").long("model-profile").value_name("FILE")
                .help("How good models are at which questions, from evals/cases.py profile\n(default: wminspect/models.json in the user's data directory)"),
            Arg::new("trust-answers").long("trust-answers")
                .help("Take answers and scores as they are, even if nobody has measured the model")
                .conflicts_with("model-profile").action(clap::ArgAction::SetTrue),
            Arg::new("deadline").long("deadline").value_name("TIME").default_value("10s")
                .help("When a single query stops waiting for answers").value_parser(parse_time),
        ])
        .next_help_heading("Files (nothing is written unless asked for; rules cannot do that)")
        .args(&[
            Arg::new("record").long("record").value_name("FILE")
                .help("Keep the session in a new file, for `wminspect replay`"),
            Arg::new("trace-dir").long("trace-dir").value_name("DIR")
                .help("Save the evidence that rules gather with capture and save_trace"),
            Arg::new("record-keep").long("record-keep").value_name("GROUPS")
                .help("Texts these files may contain: title,project,local\n(others are replaced by tokens)")
                .value_delimiter(',').value_parser(parse_group).action(clap::ArgAction::Append),
        ])
        .next_help_heading(None::<&str>)
        .subcommand(
            Command::new("monitor")
                .about("Run in monitor mode (equivalent to -m flag)")
                .long_about("Monitor mode watches for window events in real-time,\nshowing changes as they occur.")
        )
        .subcommand(
            Command::new("apps")
                .about("List the desktop entries windows are matched against")
                .long_about("Shows the desktop entry index wminspect builds from XDG_DATA_HOME and XDG_DATA_DIRS:\nid, StartupWMClass and categories of every application, and the files it could not use.")
                .arg(
                    Arg::new("json").long("json")
                        .help("Emit every indexed field as JSON").action(clap::ArgAction::SetTrue),
                ),
        )
        .subcommand(
            Command::new("replay")
                .about("Run a recorded session again")
                .long_about("Feeds a recording made with --record to the rules it was made with and prints what\nthey did, or compares that with other rules. Nothing is asked of a model and nothing\nis done outside: answers come from the recording or not at all.")
                .args(&[
                    Arg::new("session").value_name("SESSION").required(true)
                        .help("The recording"),
                    Arg::new("explain").long("explain")
                        .help("Show the reasons along with every window")
                        .action(clap::ArgAction::SetTrue),
                    #[cfg(feature = "models")]
                    Arg::new("questions").long("questions").conflicts_with_all(["explain", "rejudge"])
                        .help("Print what the model was asked and what it said, as JSON lines for a\ndataset, along with the right answers given with `teach --session`")
                        .action(clap::ArgAction::SetTrue),
                    #[cfg(feature = "models")]
                    Arg::new("store").long("store").value_name("FILE").requires("questions")
                        .help("Where corrections are kept\n(default: wminspect/corrections.jsonl in the user's data directory)"),
                    Arg::new("rejudge").long("rejudge").requires("rules")
                        .help("Compare with what the rules given with --rules would have done")
                        .action(clap::ArgAction::SetTrue),
                    Arg::new("rules").short('r').long("rules").value_name("FILE").requires("rejudge")
                        .help("Rules to compare with; can be repeated").action(clap::ArgAction::Append),
                    Arg::new("output").long("output").value_name("FILE").requires("rejudge")
                        .help("Where to save the comparison as JSON\n(default: next to the recording)"),
                ]),
        )
        .subcommand(
            Command::new("teach")
                .about("Tell what a window is, and make rules from that")
                .override_usage("wminspect teach [XID] DECISION=VALUE [OPTIONS]\n       wminspect teach DECISION=VALUE --suggest [--holdout <FILE>]\n       wminspect teach DECISION=VALUE --apply <NUMBER> --to <FILE>\n       wminspect teach --undo <FILE>")
                .long_about("Saves what is known about a window together with the right result of a decision, as in\n`wminspect teach 0x3400021 role=overlay`. Repeated corrections suggest a condition, which\nis checked on other sessions before you may add it to a rule file.")
                .args(&[
                    Arg::new("what").value_names(["XID", "DECISION=VALUE"]).num_args(1..=2)
                        .required_unless_present("undo")
                        .help("The window, unless --event names it, and what it is"),
                    Arg::new("session").long("session").value_name("FILE")
                        .help("Take the window from a recording instead of the running session"),
                    Arg::new("event").long("event").value_name("ID").requires("session")
                        .help("The event it is about; needed when the window is gone or its id was reused")
                        .value_parser(clap::value_parser!(u64)),
                    Arg::new("keep").long("keep").value_name("GROUPS")
                        .help("Texts to save with the correction: title,project,local")
                        .value_delimiter(',').value_parser(parse_group).action(clap::ArgAction::Append),
                    Arg::new("suggest").long("suggest")
                        .help("Show conditions that fit the corrections so far")
                        .action(clap::ArgAction::SetTrue),
                    Arg::new("holdout").long("holdout").value_name("FILE")
                        .help("Check them on this recording and learn nothing from it; can be repeated\n(default: the session corrected last)")
                        .action(clap::ArgAction::Append),
                    Arg::new("apply").long("apply").value_name("NUMBER").requires("to")
                        .help("Add a suggested condition to a rule file")
                        .value_parser(clap::value_parser!(u32)),
                    Arg::new("to").long("to").value_name("FILE").requires("apply")
                        .help("The rule file that has the decision"),
                    Arg::new("undo").long("undo").value_name("FILE").exclusive(true)
                        .help("Take the latest addition to a rule file back"),
                    Arg::new("store").long("store").value_name("FILE")
                        .help("Where corrections are kept\n(default: wminspect/corrections.jsonl in the user's data directory)"),
                    Arg::new("yes").short('y').long("yes")
                        .help("Do not ask back").action(clap::ArgAction::SetTrue),
                ]),
        )
        .subcommand(
            Command::new("sheet")
                .about("Manage filter rule sheets")
                .long_about("Sheet management allows you to load, compile, and manage\nfilter rule collections stored in various formats.")
                .args(&[
                    Arg::new("load").long("load").value_name("SHEET_PATH")
                        .help("Load filter rules from a sheet file\n(supports .json, .bin, or .rule formats)"),
                    Arg::new("compile").long("compile").value_names(["INPUT", "OUTPUT"])
                        .help("Compile .rule file into .bin or .json format")
                        .long_help("Compile a human-readable .rule file into a binary (.bin) or JSON (.json) format\nfor faster loading and processing.")
                        .conflicts_with("load").num_args(2),
                    Arg::new("check").long("check").value_name("SHEET_PATH")
                        .help("Look for conditions that never hold, branches that never decide,\nfilters that no window can pass together, and useless questions")
                        .long_help("Look for mistakes in rule sheets without running them: conditions that never hold,\nbranches that never decide, filters that no window can pass together, and questions\nwhose answers make no difference. Several sheets are looked at together, the way\nthey work together with --rules.")
                        .conflicts_with_all(["load", "compile"]).num_args(1..),
                    Arg::new("allow-remote").long("allow-remote").value_name("GROUPS")
                        .help("With --check, count it as a problem if being asked tells a service more than\nit may see, which is this: basic,title,project")
                        .requires("check").value_delimiter(',')
                        .value_parser(|text: &str| match parse_group(text) {
                            Ok(Sensitivity::Local) => Err("this never leaves the machine".to_string()),
                            group => group,
                        }),
                ])
                .subcommand(
                    Command::new("verify")
                        .about("Verify one sheet file or all supported sheets under a directory")
                        .arg(
                            Arg::new("path")
                                .value_name("PATH")
                                .required(true)
                                .help("Sheet file or directory to verify recursively"),
                        )
                        .arg(
                            Arg::new("detail")
                                .long("detail")
                                .help("Show detailed plain-text diagnostics")
                                .action(clap::ArgAction::SetTrue),
                        )
                        .arg(
                            Arg::new("json")
                                .long("json")
                                .help("Emit a detailed JSON report")
                                .conflicts_with("detail")
                                .action(clap::ArgAction::SetTrue),
                        ),
                )
                .subcommand(
                    Command::new("builtin")
                        .about("List or show built-in troubleshooting sheet presets")
                        .subcommand_required(true)
                        .arg_required_else_help(true)
                        .subcommand(Command::new("list").about("List available built-in presets"))
                        .subcommand(
                            Command::new("show")
                                .about("Show the raw .rule text for one built-in preset")
                                .arg(
                                    Arg::new("name")
                                        .value_name("NAME")
                                        .required(true)
                                        .help("Built-in preset name"),
                                ),
                        ),
                )
        )
        .get_matches();

    if matches.get_flag("show-grammar") {
        println!("{}", dsl::filter_grammar());
        println!("version 2, for rules that start with `version 2;`:\n");
        println!("{}\nfields:\n{}", dsl::v2::GRAMMAR, dsl::v2::fields());
        return;
    }

    if let Some(sub) = matches.subcommand_matches("apps") {
        list_apps(sub.get_flag("json"));
        return;
    }

    if let Some(sub) = matches.subcommand_matches("replay") {
        match replay(sub, formatter(&matches)) {
            Ok(true) => return,
            Ok(false) => std::process::exit(1),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }

    if let Some(sub) = matches.subcommand_matches("teach") {
        if let Err(error) = teach(sub) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }

    let mut rules = dsl::RuleSet::default();

    if let Some(sub) = matches.subcommand_matches("sheet") {
        if let Some(builtin) = sub.subcommand_matches("builtin") {
            if builtin.subcommand_matches("list").is_some() {
                for preset in dsl::builtin_sheet_presets() {
                    println!("{}\t{}", preset.name, preset.summary);
                }
                return;
            }

            if let Some(show) = builtin.subcommand_matches("show") {
                let name = show.get_one::<String>("name").unwrap();
                let Some(preset) = dsl::builtin_sheet_preset(name) else {
                    eprintln!(
                        "unknown built-in preset {:?}; available presets: {}",
                        name,
                        dsl::builtin_sheet_presets()
                            .iter()
                            .map(|preset| preset.name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    std::process::exit(1);
                };
                print!("{}", preset.rule_text);
                return;
            }
        }

        if let Some(verify) = sub.subcommand_matches("verify") {
            let path = verify.get_one::<String>("path").unwrap();
            let report = dsl::verify_target(path);

            if verify.get_flag("json") {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else if verify.get_flag("detail") {
                println!("{}", dsl::render_plain_detail(&report));
            } else {
                println!("{}", dsl::render_plain_summary(&report));
            }

            if report.has_failures() {
                std::process::exit(1);
            }
            return;
        }

        if let Some(files) = sub.get_many::<String>("check") {
            let files: Vec<&String> = files.collect();
            let allowed = sub.get_many::<Sensitivity>("allow-remote");
            let allowed = allowed.map(|groups| groups.copied().collect());
            if !or_exit("invalid rules", check_sheets(&files, allowed)) {
                std::process::exit(1);
            }
            return;
        }

        if let Some(vals) = sub.get_many::<String>("compile") {
            let vals: Vec<&str> = vals.map(|s| s.as_str()).collect();
            or_exit("cannot compile", dsl::Filter::compile(vals[0], vals[1]));
            return;
        }

        if let Some(val) = sub.get_one::<String>("load") {
            or_exit(val, rules.add_file(val));
        }
    }

    for name in matches.get_many::<String>("preset").into_iter().flatten() {
        let Some(preset) = dsl::builtin_sheet_preset(name) else {
            eprintln!(
                "unknown built-in preset {:?}; available presets: {}",
                name,
                dsl::builtin_sheet_presets()
                    .iter()
                    .map(|preset| preset.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            std::process::exit(1);
        };

        or_exit(name, rules.add_text(preset.rule_text));
    }

    for path in matches.get_many::<String>("rules").into_iter().flatten() {
        or_exit(path, rules.add_file(path));
    }

    if let Some(rule) = matches.get_one::<String>("filter") {
        or_exit("invalid --filter", rules.add_text(rule));
    }

    #[cfg(feature = "x11")]
    {
        use std::sync::Arc;
        use wminspect::core::types::Condition;
        use wminspect::platform::x11::{Context, XServer, monitor};

        if rules.is_semantic() || SEMANTIC_OPTIONS.iter().any(|name| given(&matches, name)) {
            if matches.get_flag("no-special") {
                eprintln!(
                    "--no-special drops windows by a guess before any rule sees them, so it cannot be combined with version 2 rules or --explain; use a rule on wm.type instead"
                );
                std::process::exit(2);
            }
            or_exit("invalid rules", rules.compile());
            let options = semantic_options(&matches, rules, formatter(&matches));
            if let Err(error) = wminspect::driver::run(options) {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return;
        }

        let server = XServer::connect(None).unwrap_or_else(|err| {
            eprintln!("{err}");
            std::process::exit(1);
        });

        let mut ctx = Context::new(Arc::new(server), rules.legacy, formatter(&matches));
        for (flag, condition) in [
            ("only-mapped", Condition::MappedOnly),
            ("omit-hidden", Condition::OmitHidden),
            ("no-special", Condition::NoSpecial),
            ("no-override-redirect", Condition::NoOverrideRedirect),
            ("diff", Condition::ShowDiff),
            ("clients-only", Condition::ClientsOnly),
            ("num", Condition::ShowSequenceNumbers),
            ("colored", Condition::Colorful),
        ] {
            if matches.get_flag(flag) {
                ctx.add_option(condition);
            }
        }

        if matches.get_flag("monitor") || matches.subcommand_matches("monitor").is_some() {
            monitor(&ctx);
        } else {
            ctx.refresh_windows();
            ctx.dump_windows(None);
        }
    }

    #[cfg(not(feature = "x11"))]
    {
        // Check if we're running on Wayland
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|session| session == "wayland") {
            println!("Running on Wayland session - X11 window inspection is not supported.");
            println!("This tool requires X11 to inspect window manager state.");
            println!("Consider running in an X11 session or using XWayland.");
            std::process::exit(0); // Graceful exit for Wayland
        }

        // Check if we're on macOS
        if cfg!(target_os = "macos") {
            println!("Running on macOS - X11 support requires XQuartz.");
            println!(
                "Please install XQuartz and ensure it's running, then build with --features x11"
            );
            std::process::exit(1);
        }

        // Default error message for other platforms
        eprintln!("X11 support is required but not enabled. Please build with --features x11");
        std::process::exit(1);
    }
}
