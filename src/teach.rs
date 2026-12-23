//! Corrections: the user says what a window is, and what repeated corrections have in
//! common becomes a condition the user can check against other sessions and then put into
//! a rule file. Nothing is learned behind the user's back.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::facts::{EventId, Facts, FieldId, Observation, Sensitivity, Value, WindowKey};
use crate::dsl::RuleSet;
use crate::dsl::v2::ast::{Decision, Item};
use crate::dsl::v2::lexer::{self, Token};
use crate::dsl::v2::{self, text};
use crate::runtime::replay::Recording;

const FORMAT: u32 = 1;

/// Marks what this module writes into rule files.
const MARK: &str = "# taught from ";

/// What the user says about a window: the name of a decision and the right result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statement {
    pub name: String,
    pub value: String,
}

impl Statement {
    pub fn parse(text: &str) -> Result<Self, String> {
        let word = |text: &str| {
            !text.is_empty()
                && text
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        };
        match text.split_once('=') {
            Some((name, value)) if word(name) && word(value) => Ok(Self {
                name: name.to_string(),
                value: value.to_string(),
            }),
            _ => Err("write DECISION=VALUE, for example role=overlay".to_string()),
        }
    }
}

impl Display for Statement {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}={}", self.name, self.value)
    }
}

/// One correction, with what was known about the window at that moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub format: u32,
    /// The recording, or the desktop session, it was made in.
    pub session: String,
    pub window: WindowKey,
    /// The event of the recording it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<EventId>,
    #[serde(flatten)]
    pub statement: Statement,
    pub facts: Facts,
}

impl Correction {
    /// `kept` names the groups of texts that may be stored. What is left out is gone: a
    /// condition has no use for a token.
    pub fn new(
        session: String,
        window: WindowKey,
        event: Option<EventId>,
        statement: Statement,
        facts: &Facts,
        kept: &BTreeSet<Sensitivity>,
    ) -> Self {
        let facts = facts
            .iter()
            .filter(|(field, observation)| {
                let group = field.sensitivity();
                (group == Sensitivity::Basic || kept.contains(&group))
                    && !field.is_internal()
                    && !matches!(observation.value(), Some(Value::Redacted(_)))
            })
            .map(|(&field, observation)| (field, observation.clone()))
            .collect();
        Self {
            format: FORMAT,
            session,
            window,
            event,
            statement,
            facts,
        }
    }
}

/// Where a file of the user's own is kept.
pub fn user_file(name: &str) -> Option<PathBuf> {
    let absolute = |path: &PathBuf| path.is_absolute();
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let data = data.filter(absolute).or_else(|| {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        Some(home.join(".local/share"))
    })?;
    Some(data.join("wminspect").join(name))
}

/// The corrections made so far, in a file only the user can read.
pub struct Store {
    path: PathBuf,
}

impl Store {
    /// `given`, or `corrections.jsonl` in the user's data directory.
    pub fn at(given: Option<PathBuf>) -> Result<Self, String> {
        let path = given
            .or_else(|| user_file("corrections.jsonl"))
            .ok_or("there is no home directory; use --store")?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn add(&self, correction: &Correction) -> io::Result<()> {
        if let Some(directory) = self.path.parent() {
            fs::create_dir_all(directory)?;
        }
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut line = serde_json::to_vec(correction)?;
        line.push(b'\n');
        options.open(&self.path)?.write_all(&line)
    }

    /// All corrections. Of several about the same window and decision the last one counts.
    pub fn load(&self) -> Result<Vec<Correction>, String> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(format!("{}: {err}", self.path.display())),
        };
        let mut corrections: Vec<Correction> = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let failed = |what: String| format!("{}:{}: {what}", self.path.display(), number + 1);
            let correction: Correction =
                serde_json::from_str(line).map_err(|err| failed(err.to_string()))?;
            if correction.format != FORMAT {
                return Err(failed(format!(
                    "format {} is not supported",
                    correction.format
                )));
            }
            corrections.retain(|old| {
                (&old.session, old.window, &old.statement.name)
                    != (
                        &correction.session,
                        correction.window,
                        &correction.statement.name,
                    )
            });
            corrections.push(correction);
        }
        Ok(corrections)
    }
}

/// The window a correction is about. An id may stand for several windows of a recording,
/// one after the other, and then only an event tells which one is meant.
pub fn find(
    recording: &Recording,
    xid: Option<u32>,
    event: Option<EventId>,
) -> Result<(WindowKey, Facts), String> {
    if let Some(id) = event {
        let event = recording
            .event(id)
            .ok_or_else(|| format!("the recording has no event {id}"))?;
        let key = event
            .window
            .ok_or_else(|| format!("event {id} is not about a window"))?;
        if let Some(xid) = xid.filter(|xid| *xid != key.xid) {
            return Err(format!("event {id} is about {key}, not about 0x{xid:x}"));
        }
        let facts = recording.windows(Some(id)).remove(&key).unwrap().facts;
        return Ok((key, facts));
    }
    let xid = xid.ok_or("name a window, or an event with --event")?;
    let mut windows = recording.windows(None);
    windows.retain(|key, _| key.xid == xid);
    match windows.len() {
        0 => return Err(format!("the recording has no window 0x{xid:x}")),
        1 if windows.values().all(|seen| !seen.gone) => {
            let (key, seen) = windows.pop_first().unwrap();
            return Ok((key, seen.facts));
        }
        _ => {}
    }
    let mut message = format!("0x{xid:x} does not name one window that is still there;");
    message += " name an event with --event ID:";
    for (key, seen) in windows {
        let class = seen
            .facts
            .get(&FieldId::WmClass)
            .and_then(Observation::value);
        message += &format!(
            "\n  {key} until event {}{}{}",
            seen.event,
            if seen.gone { ", destroyed" } else { "" },
            class.map_or_else(String::new, |class| format!(", {class}"))
        );
    }
    Err(message)
}

/// What the facts of the corrected windows have in common, as equalities.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub conditions: Vec<(FieldId, Value)>,
    /// How many corrections it was made from.
    pub from: usize,
}

impl Candidate {
    pub fn holds(&self, facts: &Facts) -> bool {
        self.conditions
            .iter()
            .all(|(field, value)| facts.get(field).and_then(Observation::value) == Some(value))
    }
}

impl Display for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let tests: Vec<String> = self
            .conditions
            .iter()
            .map(|(field, value)| match value {
                Value::Str(value) => format!("{field}={}", text::quote(&text::escape(value))),
                value => format!("{field}={value}"),
            })
            .collect();
        match &tests[..] {
            [test] => f.write_str(test),
            tests => write!(f, "all({})", tests.join(", ")),
        }
    }
}

/// Which application a window belongs to, most direct evidence first.
const IDENTITY: [FieldId; 3] = [FieldId::WmClass, FieldId::WmInstance, FieldId::AppId];

/// How a window behaves. Titles, sizes and places are left to the user: what they have in
/// common is mostly chance.
const MECHANICS: [FieldId; 6] = [
    FieldId::OverrideRedirect,
    FieldId::WmType,
    FieldId::WmTypeSource,
    FieldId::WmModal,
    FieldId::WmManaged,
    FieldId::WmGtkId,
];

/// Does this set a window apart from the main window of its application?
fn is_telling(field: FieldId, value: &Value) -> bool {
    match (field, value) {
        (FieldId::OverrideRedirect | FieldId::WmModal, value) => *value == Value::Bool(true),
        (FieldId::WmType, Value::Sym(kind)) => kind != "NORMAL",
        _ => false,
    }
}

/// Conditions that hold for all corrections to `statement`, the most plausible first.
/// None of them holds for a window the user has called something else.
pub fn suggest(corrections: &[Correction], statement: &Statement) -> Vec<Candidate> {
    let about = |correction: &&Correction| correction.statement.name == statement.name;
    let (right, wrong): (Vec<&Correction>, Vec<&Correction>) = corrections
        .iter()
        .filter(about)
        .partition(|correction| correction.statement.value == statement.value);
    // Windows of different applications have nothing in common that would be worth a rule.
    let mut groups: BTreeMap<Option<(FieldId, String)>, Vec<&Correction>> = BTreeMap::new();
    for correction in right {
        let identity = IDENTITY.iter().find_map(|field| {
            let value = correction.facts.get(field)?.value()?;
            Some((*field, value.as_str()?.to_string()))
        });
        groups.entry(identity).or_default().push(correction);
    }
    let mut candidates = Vec::new();
    for (identity, group) in groups {
        let Some((field, value)) = identity else {
            continue;
        };
        let identity = vec![(field, Value::Str(value))];
        let shared: Vec<(FieldId, Value)> = MECHANICS
            .iter()
            .filter_map(|&field| {
                let value = group[0].facts.get(&field)?.value()?;
                let all = group.iter().all(|correction| {
                    correction.facts.get(&field).and_then(Observation::value) == Some(value)
                });
                all.then(|| (field, value.clone()))
            })
            .collect();
        let telling = shared
            .iter()
            .filter(|(field, value)| is_telling(*field, value))
            .cloned();
        let telling = identity.iter().cloned().chain(telling).collect();
        let everything = identity.iter().cloned().chain(shared.clone()).collect();
        let mut proposed: Vec<Candidate> = Vec::new();
        for conditions in [telling, identity, everything] {
            let candidate = Candidate {
                conditions,
                from: group.len(),
            };
            let excluded = wrong.iter().any(|other| candidate.holds(&other.facts));
            if !excluded && !proposed.contains(&candidate) {
                proposed.push(candidate);
            }
        }
        candidates.extend(proposed);
    }
    candidates
}

/// A window of a session that took no part in making the candidates.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub session: String,
    pub window: WindowKey,
    pub facts: Facts,
    /// What the user has said about it, if anything.
    pub value: Option<String>,
}

/// How a candidate does on windows it was not made from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Score {
    pub hits: usize,
    /// The user said yes, the condition says no.
    pub missed: Vec<Sample>,
    /// The user said something else, the condition says yes.
    pub wrong: Vec<Sample>,
    /// Matches the user has said nothing about.
    pub unknown: Vec<Sample>,
}

pub fn check(candidate: &Candidate, statement: &Statement, samples: &[Sample]) -> Score {
    let mut score = Score::default();
    for sample in samples {
        let holds = candidate.holds(&sample.facts);
        let right = sample.value.as_ref().map(|value| *value == statement.value);
        match (holds, right) {
            (true, Some(true)) => score.hits += 1,
            (false, Some(true)) => score.missed.push(sample.clone()),
            (true, Some(false)) => score.wrong.push(sample.clone()),
            (true, None) => score.unknown.push(sample.clone()),
            (false, _) => {}
        }
    }
    score
}

/// Corrections to learn from, and windows to test the result on. No session is in both.
pub struct Split {
    pub training: Vec<Correction>,
    pub samples: Vec<Sample>,
    pub held_out: BTreeSet<String>,
}

impl Split {
    /// Hold out the given recordings or, without any, the session corrected last.
    pub fn new(
        corrections: Vec<Correction>,
        statement: &Statement,
        recordings: &[Recording],
    ) -> Self {
        let mut held_out: BTreeSet<String> = recordings
            .iter()
            .map(|recording| recording.header.session.to_string())
            .collect();
        let about = |correction: &&Correction| correction.statement.name == statement.name;
        if held_out.is_empty() {
            let mut sessions = Vec::new();
            for correction in corrections.iter().filter(about) {
                sessions.retain(|session| *session != correction.session);
                sessions.push(correction.session.clone());
            }
            if sessions.len() > 1 {
                held_out.extend(sessions.pop());
            }
        }
        let (test, training): (Vec<_>, Vec<_>) = corrections
            .into_iter()
            .partition(|correction| held_out.contains(&correction.session));
        let mut samples: Vec<Sample> = test
            .iter()
            .filter(about)
            .map(|correction| Sample {
                session: correction.session.clone(),
                window: correction.window,
                facts: correction.facts.clone(),
                value: Some(correction.statement.value.clone()),
            })
            .collect();
        for recording in recordings {
            let session = recording.header.session.to_string();
            for (window, seen) in recording.windows(None) {
                let known = samples
                    .iter()
                    .any(|sample| (&sample.session, sample.window) == (&session, window));
                if !known {
                    samples.push(Sample {
                        session: session.clone(),
                        window,
                        facts: seen.facts,
                        value: None,
                    });
                }
            }
        }
        Self {
            training,
            samples,
            held_out,
        }
    }
}

/// The rule text with the candidate as the first branch of its decision, so that no other
/// branch gets in its way.
pub fn insert(
    source: &str,
    statement: &Statement,
    candidate: &Candidate,
) -> Result<String, String> {
    let name = &statement.name;
    // Tokens are counted without it.
    if let Some(rest) = source.strip_prefix('\u{feff}') {
        return Ok(format!("\u{feff}{}", insert(rest, statement, candidate)?));
    }
    let program = v2::parse(source).map_err(|errors| errors[0].to_string())?;
    let at = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Decision(Decision {
                name: found, at, ..
            }) if found == name => Some(*at),
            _ => None,
        })
        .ok_or_else(|| format!("there is no decision {name} in these rules"))?;
    let tokens = lexer::scan(source).map_err(|error| error.to_string())?;
    let mut tokens = tokens
        .iter()
        .skip_while(|(_, span)| (span.line, span.column) != (at.line, at.column));
    let open = tokens
        .find(|(token, _)| matches!(token, Token::Sign("{" | "=")))
        .filter(|(token, _)| *token == Token::Sign("{"))
        .ok_or_else(|| {
            format!("decision {name} has no branches; write it as a block with `otherwise` first")
        })?;
    let place = offset(source, open.1.line, open.1.column) + 1;
    let branch = format!(
        "\n    {MARK}{} correction{}\n    when {candidate} => {};",
        candidate.from,
        if candidate.from == 1 { "" } else { "s" },
        statement.value
    );
    let rest = &source[place..];
    let gap = if rest
        .trim_start_matches([' ', '\t'])
        .starts_with(['\n', '\r'])
    {
        ""
    } else {
        "\n   "
    };
    let result = format!("{}{branch}{gap}{rest}", &source[..place]);
    RuleSet::default()
        .add_text(&result)
        .map_err(|error| error.to_string())?;
    Ok(result)
}

/// Where a line and column, both counted from 1, are in the text.
fn offset(source: &str, line: u32, column: u32) -> usize {
    let start: usize = source
        .split_inclusive('\n')
        .take(line as usize - 1)
        .map(str::len)
        .sum();
    let rest = source[start..].char_indices().nth(column as usize - 1);
    rest.map_or(source.len(), |(position, _)| start + position)
}

fn backup(path: &Path, number: u32) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".bak{number}"));
    PathBuf::from(name)
}

/// Put the candidate into a rule file. The old version stays next to it; its path is
/// returned.
pub fn apply(path: &Path, statement: &Statement, candidate: &Candidate) -> Result<PathBuf, String> {
    let failed = |err: io::Error| format!("{}: {err}", path.display());
    let source = fs::read_to_string(path).map_err(failed)?;
    let result = insert(&source, statement, candidate)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let old = (1..)
        .map(|number| backup(path, number))
        .find(|backup| !backup.exists())
        .unwrap();
    fs::copy(path, &old).map_err(failed)?;
    fs::write(path, result).map_err(failed)?;
    Ok(old)
}

/// Take the latest change back, unless the file has been edited since.
pub fn undo(path: &Path) -> Result<(), String> {
    let failed = |err: io::Error| format!("{}: {err}", path.display());
    let old = (1..)
        .map(|number| backup(path, number))
        .take_while(|backup| backup.exists())
        .last()
        .ok_or_else(|| format!("there is no older version of {}", path.display()))?;
    let before = fs::read_to_string(&old).map_err(failed)?;
    let now = fs::read_to_string(path).map_err(failed)?;
    if !is_one_branch_more(&before, &now) {
        return Err(format!(
            "{} has been changed since; the version before is {}",
            path.display(),
            old.display()
        ));
    }
    fs::write(path, before).map_err(failed)?;
    fs::remove_file(old).map_err(failed)
}

/// Is `now` what [`insert`] made of `before`?
fn is_one_branch_more(before: &str, now: &str) -> bool {
    let Some(added) = now.len().checked_sub(before.len()) else {
        return false;
    };
    now.match_indices(MARK).any(|(mark, _)| {
        // The line of the mark begins right after the brace.
        let Some(start) = now[..mark].rfind('{').map(|brace| brace + 1) else {
            return false;
        };
        let end = start + added;
        now.is_char_boundary(end)
            && before.get(..start) == Some(&now[..start])
            && before.get(start..) == Some(&now[end..])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(xid: u32) -> WindowKey {
        WindowKey {
            session: 1,
            xid,
            generation: 1,
        }
    }

    fn popup(class: &str, override_redirect: bool) -> Facts {
        let known = |value| Observation::known(value, "test", 0);
        Facts::from([
            (FieldId::WindowTitle, known(Value::str("private"))),
            (FieldId::WmClass, known(Value::str(class))),
            (
                FieldId::OverrideRedirect,
                known(Value::Bool(override_redirect)),
            ),
            (FieldId::WmManaged, known(Value::Bool(!override_redirect))),
        ])
    }

    fn correction(session: &str, xid: u32, value: &str, facts: Facts) -> Correction {
        let statement = Statement {
            name: "role".into(),
            value: value.into(),
        };
        let kept = BTreeSet::new();
        Correction::new(session.into(), window(xid), None, statement, &facts, &kept)
    }

    fn overlay() -> Statement {
        Statement::parse("role=overlay").unwrap()
    }

    #[test]
    fn repeated_corrections_become_a_condition() {
        let corrections = [
            correction("a", 1, "overlay", popup("fcitx5", true)),
            correction("a", 2, "overlay", popup("fcitx5", true)),
        ];
        let found: Vec<String> = suggest(&corrections, &overlay())
            .iter()
            .map(Candidate::to_string)
            .collect();
        assert_eq!(
            found,
            [
                "all(wm.class=\"fcitx5\", attrs.override_redirect=true)",
                "wm.class=\"fcitx5\"",
                "all(wm.class=\"fcitx5\", attrs.override_redirect=true, wm.managed=false)",
            ]
        );

        // Its settings window is not an overlay, so the class alone will not do.
        let settings = correction("a", 3, "application", popup("fcitx5", false));
        let corrections = [&corrections[..], &[settings]].concat();
        let found = suggest(&corrections, &overlay());
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|candidate| candidate.conditions.len() > 1));
        assert!(!format!("{corrections:?}").contains("private"));
    }

    #[test]
    fn candidates_are_checked_on_another_session() {
        let corrections = vec![
            correction("a", 1, "overlay", popup("fcitx5", true)),
            correction("b", 1, "overlay", popup("fcitx5", true)),
            correction("b", 2, "other", popup("fcitx5", true)),
            correction("b", 3, "overlay", popup("ibus", true)),
        ];
        let split = Split::new(corrections, &overlay(), &[]);
        assert_eq!(split.held_out, ["b".to_string()].into());
        assert_eq!(split.training.len(), 1);
        let candidates = suggest(&split.training, &overlay());
        let score = check(&candidates[0], &overlay(), &split.samples);
        assert_eq!(score.hits, 1);
        assert_eq!(score.wrong[0].window, window(2));
        assert_eq!(score.missed[0].window, window(3));
        assert!(score.unknown.is_empty());
    }

    const SHEET: &str = "version 2;\n# roles\nenum Role { overlay, other }\ndecision role: Role {  # {\n    when wm.type=MENU => other;\n    otherwise choose(\"?\", inputs=[wm.class], options=Role);\n}\n";

    #[test]
    fn a_rule_file_can_be_taught_and_untaught() {
        let candidate = suggest(
            &[correction("a", 1, "overlay", popup("a*\"b", true))],
            &overlay(),
        )
        .remove(0);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("my.rule");
        fs::write(&path, SHEET).unwrap();
        let old = apply(&path, &overlay(), &candidate).unwrap();
        let once = fs::read_to_string(&path).unwrap();
        assert!(
            once.contains(
                "decision role: Role {\n    # taught from 1 correction\n    when all(wm.class=\"a\\*\\\"b\", attrs.override_redirect=true) => overlay;\n     # {\n"
            ),
            "{once}"
        );
        assert_eq!(fs::read_to_string(&old).unwrap(), SHEET);
        apply(&path, &overlay(), &candidate).unwrap();
        undo(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), once);

        // Later edits are not thrown away.
        fs::write(&path, once.replace("MENU", "DOCK")).unwrap();
        let error = undo(&path).unwrap_err();
        assert!(error.contains("changed since"), "{error}");
        fs::write(&path, once).unwrap();
        undo(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), SHEET);
        assert!(undo(&path).unwrap_err().contains("no older version"));
    }

    #[test]
    fn what_cannot_be_written_is_refused() {
        let candidate = suggest(
            &[correction("a", 1, "overlay", popup("a", true))],
            &overlay(),
        )
        .remove(0);
        let error = |source: &str, statement: &str| {
            let statement = Statement::parse(statement).unwrap();
            insert(source, &statement, &candidate).unwrap_err()
        };
        assert!(error(SHEET, "purpose=work").contains("no decision purpose"));
        assert!(error(SHEET, "role=blue").contains("blue"));
        let short = "version 2; decision work: Bool = decide(\"?\", inputs=[wm.class]);";
        assert!(error(short, "work=true").contains("no branches"));
        assert!(Statement::parse("role").is_err());
        assert!(Statement::parse("role=a; x").is_err());
    }
}
