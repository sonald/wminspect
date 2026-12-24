//! The state machine under fixed events and fixed answers: no server, no model, no clock.

use std::sync::Arc;

use wminspect::core::facts::*;
use wminspect::dsl::builtin_sheet_preset;
use wminspect::dsl::v2::{check, parse};
use wminspect::runtime::*;

const MS: Micros = MILLISECOND;

struct Sim {
    engine: Engine,
    events: EventId,
    effects: Vec<Effect>,
}

fn window(xid: u32, generation: u64) -> WindowKey {
    WindowKey {
        session: 1,
        xid,
        generation,
    }
}

fn policy(allowed: &[Sensitivity]) -> ModelPolicy {
    ModelPolicy {
        provider: "mock".into(),
        model: "test".into(),
        allowed: allowed.iter().copied().collect(),
        min_confidence: 0.0,
        profile: None,
    }
}

fn everything() -> ModelPolicy {
    use Sensitivity::*;
    policy(&[Basic, Title, Project])
}

fn facts(values: &[(FieldId, Value)], at: Micros) -> Facts {
    values
        .iter()
        .map(|(field, value)| (*field, Observation::known(value.clone(), "test", at)))
        .collect()
}

fn title(text: &str) -> (FieldId, Value) {
    (FieldId::WindowTitle, Value::str(text))
}

/// A mapped client with an ordinary shape.
fn ordinary(name: &str) -> Vec<(FieldId, Value)> {
    vec![
        title(name),
        (FieldId::WindowKind, Value::sym("client")),
        (FieldId::MapState, Value::sym("Viewable")),
        (FieldId::OverrideRedirect, Value::Bool(false)),
        (FieldId::GeomX, Value::Int(0)),
        (FieldId::GeomY, Value::Int(0)),
        (FieldId::GeomWidth, Value::Int(640)),
        (FieldId::GeomHeight, Value::Int(480)),
    ]
}

impl Sim {
    fn new(rules: &str, config: Config) -> Self {
        let program = parse(&format!("version 2; {rules}")).unwrap();
        let program = check::compile(&program).unwrap_or_else(|errors| panic!("{errors:#?}"));
        let mut engine = Engine::new(Arc::new(program), config);
        engine.step(0, vec![Input::Observing]);
        Sim {
            engine,
            events: 0,
            effects: Vec::new(),
        }
    }

    fn with_model(rules: &str) -> Self {
        Self::new(
            rules,
            Config {
                model: Some(everything()),
                ..Default::default()
            },
        )
    }

    fn step(&mut self, at: Micros, inputs: Vec<Input>) -> Vec<Effect> {
        let effects = self.engine.step(at, inputs);
        self.effects.extend(effects.clone());
        effects
    }

    fn event(
        &mut self,
        at: Micros,
        kind: EventKind,
        window: WindowKey,
        values: &[(FieldId, Value)],
    ) -> WindowEvent {
        self.events += 1;
        let mut facts = facts(values, at);
        if matches!(kind, EventKind::Create | EventKind::Present) {
            // A new window comes with a word about each of its properties.
            for field in FieldId::ALL.iter().copied() {
                if field.scope() == Scope::Window && field != FieldId::BindingProject {
                    let nothing = || Observation::missing(Reason::NotSet, "test", at);
                    facts.entry(field).or_insert_with(nothing);
                }
            }
        }
        WindowEvent {
            id: self.events,
            at,
            server_time: None,
            kind,
            window: Some(window),
            facts,
            stacking: None,
        }
    }

    fn happens(
        &mut self,
        at: Micros,
        kind: EventKind,
        window: WindowKey,
        values: &[(FieldId, Value)],
    ) -> Vec<Effect> {
        let event = self.event(at, kind, window, values);
        self.step(at, vec![Input::Event(event)])
    }

    fn tick(&mut self, at: Micros) -> Vec<Effect> {
        self.step(at, vec![Input::Tick])
    }

    fn answer(&mut self, at: Micros, request: RequestId, verdict: Verdict) -> Vec<Effect> {
        let outcome = Outcome::Answer(Answer {
            verdict,
            confidence: None,
            model: None,
        });
        self.reply(at, request, outcome)
    }

    fn choose(&mut self, at: Micros, request: RequestId, option: &str) -> Vec<Effect> {
        self.answer(at, request, Verdict::Choice(option.into()))
    }

    fn reply(&mut self, at: Micros, request: RequestId, outcome: Outcome) -> Vec<Effect> {
        self.step(at, vec![Input::Receipt(Completion { request, outcome })])
    }

    fn context(&mut self, at: Micros, values: &[(FieldId, Value)]) -> Vec<Effect> {
        self.step(at, vec![Input::Context(facts(values, at))])
    }

    fn requests(&self) -> Vec<Request> {
        self.effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Ask(request) => Some(request.clone()),
                _ => None,
            })
            .collect()
    }

    fn labels(&self, name: &str) -> Vec<Label> {
        self.effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Label(label) if label.name == name => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn actions(&self) -> Vec<Action> {
        self.effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Act(action) => Some(action.clone()),
                _ => None,
            })
            .collect()
    }

    fn row(&self, window: WindowKey) -> Option<Row> {
        let rows = self.engine.view();
        rows.into_iter().find(|row| row.window == window).cloned()
    }

    /// The label of a listed window, as text.
    fn shown(&self, window: WindowKey, name: &str) -> Option<String> {
        let row = self.row(window)?;
        let (_, state) = row.labels.into_iter().find(|(label, _)| label == name)?;
        Some(state.to_string())
    }
}

const INTENT: &str = "enum Intent { save_changes, progress, other }
    decision intent: Intent = choose(\"what is it for\", inputs=[window.title], options=Intent);
    intent=save_changes: highlight;";

const KINDS: &str = "enum Kind { work, overlay }
    decision kind: Kind {
        when window.title=\"Fact\" => overlay;
        otherwise choose(\"what is it\", inputs=[window.title], options=Kind);
    }
    decision wanted: Bool { when kind=work => true; when kind=overlay => false; }";

/// A model that may answer, and from which confidence its answers may hide windows.
fn measured(hides_from: Option<f64>) -> ModelPolicy {
    let record = profile::Record {
        ask: wminspect::dsl::v2::ast::Ask::Choose,
        question: "what is it".into(),
        options: ["overlay", "work"].map(String::from).into(),
        inputs: ["window.title".to_string()].into(),
        scale: Vec::new(),
        shares: Vec::new(),
        hides_from,
    };
    ModelPolicy {
        profile: Some(Profile {
            models: [("known".to_string(), vec![record])].into(),
        }),
        ..everything()
    }
}

/// However sure a model is, a window only goes when something backs its word.
#[test]
fn an_answer_that_nothing_backs_hides_no_window() {
    let run = |filter: &str, policy: ModelPolicy, model: &str, confidence: f64| {
        let config = Config {
            model: Some(policy),
            ..Default::default()
        };
        let mark = "kind=overlay: highlight;";
        let mut sim = Sim::new(&format!("{KINDS} {filter} {mark}"), config);
        let key = window(1, 1);
        sim.happens(0, EventKind::Create, key, &ordinary("tide.rs"));
        let outcome = Outcome::Answer(Answer {
            verdict: Verdict::Choice("overlay".into()),
            confidence: Some(confidence),
            model: Some(model.into()),
        });
        let request = sim.requests()[0].id;
        sim.reply(SECOND, request, outcome);
        (sim.row(key), sim.engine.explain(key).unwrap().to_string())
    };
    let hidden = |policy, model, confidence| run("kind=work: filter;", policy, model, confidence);

    let (row, why) = hidden(measured(Some(0.8)), "stranger", 0.99);
    let row = row.expect("the window is still there");
    assert_eq!(row.undecided[0].causes, ["kind unproven(overlay)"]);
    assert!(!row.undecided[0].open);
    // It is good enough for a mark.
    assert!(row.highlighted_by.is_some());
    assert!(why.contains("confidence 0.99, unproven"), "{why}");
    assert!(why.contains("filter: undecided"), "{why}");

    // With a record it depends on what the record says.
    assert!(hidden(measured(Some(0.8)), "known", 0.9).0.is_none());
    assert!(hidden(measured(Some(0.8)), "known", 0.7).0.is_some());
    assert!(hidden(measured(None), "known", 0.99).0.is_some());
    // The user may trust it all the same, in general or in one rule.
    assert!(hidden(everything(), "stranger", 0.99).0.is_none());
    let bold = "rule bold { match kind=work; on_unknown hide; action filter; }";
    assert!(run(bold, measured(None), "stranger", 0.99).0.is_none());

    // What a decision makes of such an answer is no better than the answer.
    let (row, _) = run("wanted: filter;", measured(None), "stranger", 0.99);
    assert_eq!(row.unwrap().undecided[0].causes, ["wanted unproven(false)"]);
    assert!(
        run("wanted: filter;", measured(Some(0.8)), "known", 0.9)
            .0
            .is_none()
    );
}

/// One rule, and models that mean different things by the same number.
#[test]
fn numbers_mean_what_the_record_of_a_model_says() {
    use wminspect::dsl::v2::ast::Ask;
    // Scores from 0 to 1 within a small range. Answers are right as often as these limits say.
    let record = |ask, from: f64, least, most| profile::Record {
        ask,
        question: "how much".into(),
        options: [].into(),
        inputs: ["window.title".to_string()].into(),
        scale: vec![(from, 0.0), (from + 0.2, 1.0)],
        shares: vec![profile::Share {
            from,
            to: from + 0.2,
            least,
            most,
        }],
        hides_from: None,
    };
    let of = |ask| Profile {
        models: [
            ("low".to_string(), vec![record(ask, 0.2, 0.75, 1.0)]),
            ("high".to_string(), vec![record(ask, 0.6, 0.0, 0.25)]),
            ("thin".to_string(), vec![record(ask, 0.4, 0.1, 0.9)]),
        ]
        .into(),
    };
    let marked = |rules: &str, verdict: Verdict, confidence, model: &str, profile| {
        let config = Config {
            model: Some(ModelPolicy {
                profile,
                min_confidence: 0.5,
                ..everything()
            }),
            ..Default::default()
        };
        let mut sim = Sim::new(rules, config);
        let key = window(1, 1);
        sim.happens(0, EventKind::Create, key, &ordinary("Puddle Racer"));
        let outcome = Outcome::Answer(Answer {
            verdict,
            confidence: Some(confidence),
            model: Some(model.into()),
        });
        let request = sim.requests()[0].id;
        sim.reply(SECOND, request, outcome);
        let why = sim.engine.explain(key).unwrap().to_string();
        (sim.row(key).unwrap().highlighted_by.is_some(), why)
    };

    let score = |number, model: &str, profile| {
        let rules = "decision much: Score = score(\"how much\", inputs=[window.title]);
            much>0.5: highlight;";
        marked(rules, Verdict::Score(number), 0.1, model, profile)
    };
    let known = || Some(of(Ask::Score));
    let (yes, why) = score(0.35, "low", known());
    assert!(yes && why.contains("score 0.35 taken for 0.75"), "{why}");
    assert!(!score(0.25, "low", known()).0);
    assert!(score(0.75, "high", known()).0);
    // More than half, but not for this one.
    assert!(!score(0.65, "high", known()).0);
    // Nobody knows what it means by that, so the rule does not hold, nor does its opposite.
    let (yes, why) = score(0.9, "stranger", known());
    assert!(!yes && why.contains("unproven(0.90)"), "{why}");
    assert!(why.contains("highlight: undecided"), "{why}");
    assert!(score(0.9, "stranger", None).0);

    let sure = |confidence, model: &str| {
        let rules = "decision much: Bool = decide(\"how much\", inputs=[window.title]);
            much: highlight;";
        marked(
            rules,
            Verdict::Bool(true),
            confidence,
            model,
            Some(of(Ask::Decide)),
        )
    };
    let (yes, why) = sure(0.35, "low");
    assert!(
        yes && why.contains("confidence 0.35 taken for 0.75"),
        "{why}"
    );
    let (yes, why) = sure(0.65, "high");
    assert!(!yes && why.contains("low_confidence(25%)"), "{why}");
    // A few answers say too little to correct it, one way or the other.
    let (yes, why) = sure(0.45, "thin");
    assert!(!yes && why.contains("low_confidence(45%)"), "{why}");
    let (yes, why) = sure(0.55, "thin");
    assert!(yes && !why.contains("taken for"), "{why}");
    // Without a record its own word has to do for a mark.
    assert!(sure(0.65, "stranger").0 && !sure(0.35, "stranger").0);
}

/// Facts need no record, also in decisions that could have asked.
#[test]
fn facts_hide_windows_whoever_would_answer() {
    let config = Config {
        model: Some(measured(None)),
        ..Default::default()
    };
    let mut sim = Sim::new(&format!("{KINDS} wanted: filter;"), config);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("Fact"));
    assert_eq!(sim.requests(), []);
    assert!(sim.row(key).is_none());
}

/// A client may say something that nobody can read. What it says could be anything, so the
/// decision can still go either way.
#[test]
fn a_branch_that_cannot_be_judged_hides_no_window() {
    let rules = "enum Kind { dialog, work, other }
        decision kind: Kind {
            when wm.modal=true => dialog;
            when attrs.override_redirect=false => work;
        }";
    let run = |filter: &str, modal: Option<Observation>| {
        let mut sim = Sim::new(&format!("{rules} {filter}"), Config::default());
        let key = window(1, 1);
        let mut event = sim.event(0, EventKind::Create, key, &ordinary("w"));
        event.facts.remove(&FieldId::WmModal);
        event.facts.extend(modal.map(|it| (FieldId::WmModal, it)));
        sim.step(0, vec![Input::Event(event)]);
        (sim.row(key), sim.engine.explain(key).unwrap().to_string())
    };
    let missing = |reason| Some(Observation::missing(reason, "test", 0));
    let malformed = || missing(Reason::Unreadable("not atoms".into()));

    let (row, why) = run("kind=dialog: filter;", malformed());
    let row = row.expect("the window is still there");
    assert_eq!(row.undecided[0].causes, ["kind may be dialog or work"]);
    assert!(!row.undecided[0].open);
    assert!(row.labels.iter().any(|(name, _)| name == "kind"));
    assert!(why.contains("kind                   unknown: may be dialog or work  branch 2: "));
    assert!(why.contains("branch 1 may give dialog: wm.modal unreadable(not atoms)"));
    // It is no other kind whatever the property says.
    assert!(run("kind=other: filter;", malformed()).0.is_none());
    let (row, _) = run("not(kind=other): filter;", malformed());
    assert_eq!(row.unwrap().undecided, []);

    // Each comparison by itself may go either way, while all of them together cannot.
    let (row, why) = run("any(kind=dialog, kind=work): filter;", malformed());
    assert_eq!(row.unwrap().undecided, []);
    assert!(why.contains("kind=dialog: may be dialog or work"), "{why}");
    let (row, _) = run("all(kind<>dialog, kind<>work): filter;", malformed());
    assert!(row.is_none());
    let (row, _) = run("any(kind=dialog, kind=work): pin;", malformed());
    assert!(row.unwrap().pinned_by.is_some());
    let (row, _) = run("any(kind=dialog, kind=other): filter;", malformed());
    assert_eq!(row.unwrap().undecided.len(), 1);

    // Without the property the window is certainly not modal.
    let (row, why) = run("kind=dialog: filter;", missing(Reason::NotSet));
    assert!(row.is_none());
    assert!(why.contains("branch 1 skipped: wm.modal not_set"), "{why}");
    // That nobody has said anything about it means nothing.
    let (row, why) = run("kind=dialog: filter;", None);
    assert_eq!(row.unwrap().undecided.len(), 1);
    assert!(why.contains("branch 1 may give dialog: wm.modal not_observed"));
}

/// That something is not there is a claim like any other. Where nobody can tell, the reason
/// says so.
#[test]
fn what_nobody_has_seen_is_not_taken_for_missing() {
    use EventKind::*;
    let key = window(1, 1);
    let to = |id| Observation::known(Value::Id(id), "test", 0);
    let nowhere = |reason| Observation::missing(reason, "test", 0);
    let why = |rule: &str, switches: &[(Option<WindowKey>, Observation)]| {
        let mut sim = Sim::new(rule, Config::default());
        sim.happens(0, Create, key, &ordinary("w"));
        for (at, (window, active)) in (1..).zip(switches) {
            let mut event = sim.event(at, ActiveWindowChanged, key, &[]);
            event.window = *window;
            event.facts.insert(FieldId::ActiveId, active.clone());
            sim.step(at, vec![Input::Event(event)]);
        }
        let acts = sim.actions().len();
        let undecided = sim.row(key).unwrap().undecided;
        (
            undecided
                .first()
                .map_or(String::new(), |it| it.causes.join(", ")),
            acts,
        )
    };
    let active = |switches| why("session.active.title=\"x\": filter;", switches).0;
    assert_eq!(active(&[]), "session.active.title not_observed");
    let away = [(None, nowhere(Reason::NotSet))];
    assert_eq!(active(&away), "session.active.title not_set");
    // The window manager does not say which window is active, or it was gone at once.
    let silent = [(None, nowhere(Reason::Unconfirmed))];
    assert_eq!(active(&silent), "session.active.title unconfirmed");
    let gone = [(None, to(7))];
    assert_eq!(active(&gone), "session.active.title not_observed");
    // Another window may have been active before anybody looked.
    let before = "session.previous_active.title=\"x\": filter;";
    let first = [(Some(key), to(1))];
    assert_eq!(
        why(before, &first).0,
        "session.previous_active.title not_observed"
    );

    // An event block knows no more about windows that nobody has seen or that do not exist.
    let block = |condition: &str, switches| {
        let rule = "on active_window_changed { when IT { highlight(window); } }";
        why(&rule.replace("IT", condition), switches).1
    };
    assert_eq!(block("events.last(1s).count()=2", &first), 1);
    assert_eq!(block("events.of(previous).last(1s).count()=0", &first), 0);
    assert_eq!(block("events.of(current).last(1s).count()=0", &away), 0);
    assert_eq!(block("session.observed_for>0ms", &away), 0);
}

/// The reference shows an example with what `--explain` says about it.
#[test]
fn the_reference_quotes_explanations_correctly() {
    let reference = include_str!("../../docs/dsl.md");
    let blocks: Vec<&str> = reference.split("```").skip(1).step_by(2).collect();
    let example = |block: &&str| block.contains("decision at_work");
    let position = blocks.iter().position(example).unwrap();
    let rules = blocks[position].trim_start().strip_prefix("version 2;");
    let mut sim = Sim::with_model(rules.unwrap());
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("tide.rs"));
    sim.reply(0, 1, Outcome::Failed(ProviderError::Timeout));
    assert!(sim.row(key).is_some());
    let why = sim.engine.explain(key).unwrap().to_string();
    for line in blocks[position + 1].trim().lines() {
        assert!(why.contains(line), "{line}\n{why}");
    }
}

/// An answer about something doubtful is no better, even if the model is known to be good at
/// the question.
#[test]
fn doubt_carries_over_to_the_questions_that_build_on_it() {
    let rules = "enum Kind { work, overlay }
        decision popup: Bool = decide(\"is it a popup\", inputs=[window.title]);
        decision role: Kind = choose(\"what role\", inputs=[popup, window.title], options=Kind);
        decision kind: Kind = choose(\"what is it\", inputs=[INPUTS], options=Kind);
        kind=work: filter;";
    let run = |inputs: &[&str], role: Verdict| {
        let mut policy = measured(Some(0.8));
        let models = &mut policy.profile.as_mut().unwrap().models;
        let record = &mut models.get_mut("known").unwrap()[0];
        record.inputs = inputs.iter().map(|name| name.to_string()).collect();
        let config = Config {
            model: Some(policy),
            ..Default::default()
        };
        let mut sim = Sim::new(&rules.replace("INPUTS", &inputs.join(", ")), config);
        let key = window(1, 1);
        sim.happens(0, EventKind::Create, key, &ordinary("tide.rs"));
        let mut asked = Vec::new();
        while let Some(request) = sim.requests().get(asked.len()).cloned() {
            let verdict = match request.name.as_str() {
                "popup" => Verdict::Bool(true),
                "role" => role.clone(),
                _ => Verdict::Choice("overlay".into()),
            };
            let outcome = Outcome::Answer(Answer {
                verdict,
                confidence: Some(0.9),
                model: Some("known".into()),
            });
            asked.push(request.name);
            sim.reply(request.id * SECOND, request.id, outcome);
        }
        (asked, sim.row(key))
    };
    let role = Verdict::Choice("work".into());
    let (asked, row) = run(&["window.title"], role.clone());
    assert_eq!((asked, row), (vec!["kind".to_string()], None));
    // That there was no answer may be due to the doubt just as well.
    let cases = [
        ("popup", 2, role.clone()),
        ("role", 3, role),
        ("role", 3, Verdict::Abstain),
    ];
    for (input, questions, role) in cases {
        let (asked, row) = run(&[input, "window.title"], role);
        assert_eq!(asked.len(), questions);
        let row = row.expect("the window is still there");
        assert_eq!(row.undecided[0].causes, ["kind unproven(overlay)"]);
    }
}

/// Without the answer about `popup` the question about the role would be another one, and its
/// answer could settle what is passed on as undecided here.
#[test]
fn doubt_carries_over_by_way_of_what_cannot_be_decided() {
    let run = |branch: &str, role: Verdict| {
        let rules = format!(
            "enum Kind {{ work, overlay }}
             decision popup: Bool = decide(\"is it a popup\", inputs=[window.title]);
             decision vague: Bool = decide(\"is it vague\", inputs=[window.title]);
             decision role: Kind = choose(\"what role\", inputs=[popup, window.title],
                 options=Kind);
             decision passed: Kind {{
                 when {branch} => work;
                 when attrs.override_redirect=false => overlay;
             }}
             decision kind: Kind = choose(\"what is it\", inputs=[passed, window.title],
                 options=Kind);
             kind=work: filter;"
        );
        let mut policy = measured(Some(0.8));
        let models = &mut policy.profile.as_mut().unwrap().models;
        let record = &mut models.get_mut("known").unwrap()[0];
        record.inputs = ["passed", "window.title"].map(String::from).into();
        let config = Config {
            model: Some(policy),
            ..Default::default()
        };
        let mut sim = Sim::new(&rules, config);
        let key = window(1, 1);
        sim.happens(0, EventKind::Create, key, &ordinary("tide.rs"));
        let mut answered = 0;
        while let Some(request) = sim.requests().get(answered).cloned() {
            answered += 1;
            let verdict = match request.name.as_str() {
                "popup" => Verdict::Bool(true),
                "vague" => Verdict::Abstain,
                "role" => role.clone(),
                _ => Verdict::Choice("overlay".into()),
            };
            let outcome = Outcome::Answer(Answer {
                verdict,
                confidence: Some(0.9),
                model: Some("known".into()),
            });
            sim.reply(request.id * SECOND, request.id, outcome);
        }
        let last = sim.requests().pop().unwrap();
        assert_eq!(last.name, "kind");
        let undecided = Content::Fact(Fact::Missing(Reason::Undecided));
        assert_eq!(last.inputs[0].content, undecided);
        sim.row(key)
    };
    for (branch, role) in [
        ("all(role=work, vague)", Verdict::Choice("work".into())),
        ("role=work", Verdict::Abstain),
    ] {
        let row = run(branch, role).expect("the window is still there");
        assert_eq!(row.undecided[0].causes, ["kind unproven(overlay)"]);
    }
    // That something is missing is no doubt by itself.
    assert_eq!(run("vague", Verdict::Abstain), None);
}

/// The branch may be the wrong one, but another question can show that it leads to the right
/// value. Then what was asked with that value was the right question, too.
#[test]
fn a_doubt_that_another_answer_can_lift_is_worth_the_question() {
    let rules = "enum Kind { work, overlay }
        decision popup: Bool = decide(\"is it a popup\", inputs=[window.title]);
        decision role: Kind {
            when popup => work;
            otherwise choose(\"what role\", inputs=[window.title], options=Kind);
        }
        decision kind: Kind = choose(\"what is it\", inputs=[role, window.title], options=Kind);
        kind=work: filter;";
    for (role, open) in [("work", None), ("overlay", Some(false))] {
        let mut policy = measured(Some(0.8));
        let records = policy
            .profile
            .as_mut()
            .unwrap()
            .models
            .get_mut("known")
            .unwrap();
        records.push(profile::Record {
            question: "what role".into(),
            ..records[0].clone()
        });
        records[0].inputs = ["role", "window.title"].map(String::from).into();
        let config = Config {
            model: Some(policy),
            ..Default::default()
        };
        let mut sim = Sim::new(rules, config);
        let key = window(1, 1);
        sim.happens(0, EventKind::Create, key, &ordinary("tide.rs"));
        let verdicts = [
            ("popup", Verdict::Bool(true)),
            ("kind", Verdict::Choice("overlay".into())),
            ("role", Verdict::Choice(role.into())),
        ];
        for (number, (name, verdict)) in verdicts.into_iter().enumerate() {
            assert!(sim.row(key).unwrap().undecided[0].open);
            let request = sim.requests()[number].clone();
            assert_eq!(request.name, name);
            let outcome = Outcome::Answer(Answer {
                verdict,
                confidence: Some(0.9),
                model: Some("known".into()),
            });
            sim.reply(request.id * SECOND, request.id, outcome);
        }
        let row = sim.row(key);
        assert_eq!(row.map(|row| row.undecided[0].open), open, "{role}");
    }
}

/// An answer that nothing backs may have led to the wrong branch. Then what comes after the
/// branch matters as well.
#[test]
fn doubt_looks_past_the_branch_it_led_to() {
    let rules = "enum Kind { work, overlay }
        decision popup: Bool = decide(\"is it a popup\", inputs=[window.title]);
        decision kind: Kind {
            when popup => overlay;
            otherwise choose(\"what is it\", inputs=[window.title], options=Kind);
        }
        kind=work: filter;";
    let run = |kind: &str| {
        let config = Config {
            model: Some(measured(Some(0.8))),
            ..Default::default()
        };
        let mut sim = Sim::new(rules, config);
        let key = window(1, 1);
        sim.happens(0, EventKind::Create, key, &ordinary("tide.rs"));
        for (step, verdict) in [(1, Verdict::Bool(true)), (2, Verdict::Choice(kind.into()))] {
            let outcome = Outcome::Answer(Answer {
                verdict,
                confidence: Some(0.9),
                model: Some("known".into()),
            });
            sim.reply(step * SECOND, step, outcome);
        }
        let names: Vec<String> = sim.requests().into_iter().map(|it| it.name).collect();
        assert_eq!(names, ["popup", "kind"]);
        sim.row(key)
    };
    assert_eq!(run("overlay"), None);
    let row = run("work").expect("the window is still there");
    assert_eq!(row.undecided[0].causes, ["kind unproven(overlay)"]);
}

/// A question costs time and money, so it has to be able to make a difference.
#[test]
fn only_answers_that_can_matter_are_asked_for() {
    let rules = "decision first: Bool = decide(\"first\", inputs=[window.title]);
        decision second: Bool = decide(\"second\", inputs=[window.title]);";
    let asked = |rule: &str, answers: &[bool]| -> Vec<String> {
        let mut sim = Sim::with_model(&format!("{rules} {rule}"));
        sim.happens(0, EventKind::Create, window(1, 1), &ordinary("w"));
        for (request, answer) in (1..).zip(answers) {
            sim.answer(request * MS, request, Verdict::Bool(*answer));
        }
        let requests = sim.requests().into_iter();
        requests.map(|request| request.name).collect()
    };
    // Nothing binds the window to a project, so the first answer cannot make this hold.
    let either = "any(all(binding.project=\"tidepool\", first), second)";
    assert_eq!(asked(&format!("{either}: highlight;"), &[]), ["second"]);
    assert_eq!(asked(&format!("{either}: pin;"), &[false]), ["second"]);
    // It takes both to be sure that a filter fails, but one to be sure that it holds.
    let filter = format!("{either}: filter;");
    assert_eq!(asked(&filter, &[true]), ["second"]);
    assert_eq!(asked(&filter, &[false]), ["second", "first"]);
    // If unknown is as good as no, only a yes is of interest.
    let hide = format!("rule {{ match {either}; on_unknown hide; action filter; }}");
    assert_eq!(asked(&hide, &[false]), ["second"]);
    let hopeless =
        "rule { match all(binding.project=\"tidepool\", first); on_unknown hide; action filter; }";
    assert_eq!(asked(hopeless, &[]), [""; 0]);
}

/// The experiment in section 11 of the design.
#[test]
fn answers_go_to_the_window_that_asked() {
    let mut sim = Sim::with_model(INTENT);
    let (first, second) = (window(0x42, 1), window(0x42, 2));
    use EventKind::*;
    sim.happens(0, Create, first, &ordinary("Save changes to main.rs?"));
    let evaluations = sim.engine.stats().evaluations;
    for i in 1..=20 {
        sim.happens(
            i * 4 * MS,
            Configure,
            first,
            &[(FieldId::GeomX, Value::Int(i as i64))],
        );
    }
    assert_eq!(sim.engine.stats().evaluations, evaluations);
    sim.happens(100 * MS, Destroy, first, &[]);
    sim.happens(130 * MS, Create, second, &ordinary("Copying files"));

    let requests = sim.requests();
    assert_eq!(requests.len(), 2);
    assert!(!sim.effects.iter().any(|e| matches!(e, Effect::Cancel(_))));

    sim.choose(160 * MS, requests[1].id, "progress");
    assert_eq!(sim.shown(second, "intent").unwrap(), "progress");
    let late = sim.choose(200 * MS, requests[0].id, "save_changes");

    // The old window's answer is kept with its event and nowhere else.
    let [Effect::Label(label)] = &late[..] else {
        panic!("{late:#?}")
    };
    assert_eq!(label.place, Place::History);
    assert_eq!((label.event, label.window), (1, Some(first)));
    assert_eq!(label.state, State::Ready(Value::sym("save_changes")));
    assert_eq!(sim.shown(second, "intent").unwrap(), "progress");
    assert_eq!(sim.engine.stats().late, 1);
    assert_eq!(sim.engine.stats().requests, 2);
    let wrong = |effect: &Effect| match effect {
        Effect::Show(row) => format!("{:?}", row.labels).contains("save_changes"),
        _ => false,
    };
    assert!(!sim.effects.iter().any(wrong));
}

#[test]
fn going_back_to_an_earlier_title_reuses_the_answer() {
    let mut sim = Sim::with_model(INTENT);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("A"));
    sim.happens(10 * MS, EventKind::TitleChanged, key, &[title("B")]);
    // Nobody waits for A any more; the request may still finish.
    let cancelled = sim.effects.iter().find_map(|effect| match effect {
        Effect::Cancel(ids) => Some(ids.clone()),
        _ => None,
    });
    assert_eq!(cancelled, Some(vec![1]));
    let late = sim.choose(20 * MS, 1, "save_changes");
    assert!(matches!(&late[..], [Effect::Label(label)] if label.place == Place::History));
    assert_eq!(sim.shown(key, "intent").unwrap(), "pending (request 2)");

    sim.happens(30 * MS, EventKind::TitleChanged, key, &[title("A")]);
    assert_eq!(sim.shown(key, "intent").unwrap(), "save_changes");
    assert_eq!(sim.requests().len(), 2);
    let label = sim.labels("intent").pop().unwrap();
    assert_eq!((label.via, label.event), (Via::Cache(1), 3));
    // The answer about B belongs to event 2.
    let late = sim.choose(40 * MS, 2, "progress");
    assert!(matches!(&late[..], [Effect::Label(label)] if label.event == 2));
    assert_eq!(sim.shown(key, "intent").unwrap(), "save_changes");
}

#[test]
fn a_cancelled_question_can_be_asked_again() {
    let mut sim = Sim::with_model(INTENT);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("A"));
    sim.happens(10 * MS, EventKind::TitleChanged, key, &[title("B")]);
    sim.happens(20 * MS, EventKind::TitleChanged, key, &[title("A")]);
    assert_eq!(sim.requests().len(), 2);
    let effects = sim.reply(30 * MS, 1, Outcome::Cancelled);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Ask(request) if request.id == 3))
    );
    sim.choose(40 * MS, 3, "progress");
    assert_eq!(sim.shown(key, "intent").unwrap(), "progress");
}

/// What a closed window asked last is still answered, for its history. Whoever takes the window
/// for a new one starts anew.
#[test]
fn a_window_that_comes_back_does_not_wait_for_what_it_asked_before() {
    let mut sim = Sim::with_model(INTENT);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("A"));
    let gone = sim.happens(10 * MS, EventKind::Destroy, key, &[]);
    assert_eq!(gone, [Effect::Hide(key)]);
    let back = sim.happens(20 * MS, EventKind::Create, key, &ordinary("B"));
    assert!(back.contains(&Effect::Cancel(vec![1])), "{back:#?}");
    assert_eq!(sim.shown(key, "intent").unwrap(), "pending (request 2)");
}

#[test]
fn windows_with_the_same_question_share_one_request() {
    let mut sim = Sim::with_model(INTENT);
    for xid in 1..=3 {
        sim.happens(0, EventKind::Create, window(xid, 1), &ordinary("Save?"));
    }
    assert_eq!(sim.requests().len(), 1);
    sim.choose(MS, 1, "save_changes");
    for xid in 1..=3 {
        assert_eq!(sim.shown(window(xid, 1), "intent").unwrap(), "save_changes");
        assert!(sim.row(window(xid, 1)).unwrap().highlighted_by.is_some());
    }
}

const ROLE: &str = r#"enum Role { application, dialog, notification, other }
    decision role: Role {
        when wm.type=DIALOG => dialog;
        when all(wm.type=NORMAL, wm.type_source=explicit) => application;
        otherwise choose("which role", inputs=[window.title, wm.class], options=Role);
    }"#;

/// Acceptance row 1: a declared normal window needs no model.
#[test]
fn an_editor_with_a_compose_file_is_kept_without_asking() {
    let mut sim = Sim::with_model(&format!("{ROLE} role=application: filter;"));
    let key = window(0x42, 1);
    let mut values = ordinary("docker-compose.yml — wminspect");
    values.push((FieldId::WmType, Value::sym("NORMAL")));
    values.push((FieldId::WmTypeSource, Value::sym("explicit")));
    sim.happens(0, EventKind::Create, key, &values);
    assert_eq!(sim.shown(key, "role").unwrap(), "application");
    assert!(sim.requests().is_empty());

    let explanation = sim.engine.explain(key).unwrap();
    assert!(explanation.shown);
    assert_eq!(explanation.model_calls, 0);
    let text = explanation.to_string();
    assert!(text.contains("docker-compose.yml"), "{text}");
    assert!(text.contains("branch 2: all(wm.type=NORMAL"), "{text}");
}

const RELATED: &str = r#"decision related: Bool requires context.project {
        when binding.project=context.project.name => true;
        otherwise decide("is it about the project",
            inputs=[window.title, app.categories, context.project]);
    }
    related=true: pin;"#;

/// Acceptance row 2: the application is shared, the project is not.
#[test]
fn two_windows_of_one_application_are_judged_separately() {
    let mut sim = Sim::with_model(RELATED);
    let (first, second) = (window(1, 1), window(2, 1));
    for (key, name) in [(first, "WM_CLASS — ICCCM"), (second, "New Tab")] {
        let mut values = ordinary(name);
        values.push((FieldId::AppId, Value::str("chromium.desktop")));
        values.push((
            FieldId::AppCategories,
            Value::Set(vec!["WebBrowser".into()]),
        ));
        sim.happens(0, EventKind::Create, key, &values);
    }
    // Without a project there is nothing to relate to.
    assert!(sim.requests().is_empty());
    let label = &sim.labels("related")[0];
    assert_eq!(
        label.state,
        State::Unknown(Reason::MissingContext("context.project".into()))
    );
    assert_eq!(sim.row(first).unwrap().app, "chromium.desktop");
    assert_eq!(sim.row(second).unwrap().app, "chromium.desktop");

    sim.context(MS, &[(FieldId::ProjectName, Value::str("wminspect"))]);
    let requests = sim.requests();
    assert_eq!(requests.len(), 2);
    sim.answer(2 * MS, requests[0].id, Verdict::Bool(true));
    sim.answer(3 * MS, requests[1].id, Verdict::Abstain);
    assert!(sim.row(first).unwrap().pinned_by.is_some());
    assert!(sim.row(second).unwrap().pinned_by.is_none());
    assert_eq!(sim.shown(second, "related").unwrap(), "unknown: abstained");

    // A window the user bound to the project needs no opinion.
    let bind = Input::Bind {
        window: second,
        project: Some(Value::str("wminspect")),
    };
    sim.step(4 * MS, vec![bind]);
    assert_eq!(sim.shown(second, "related").unwrap(), "true");
    assert_eq!(sim.requests().len(), 2);
}

#[test]
fn a_new_goal_only_concerns_what_builds_on_it() {
    let mut sim = Sim::with_model(&format!("{ROLE} {RELATED} role=dialog: highlight;"));
    let key = window(1, 1);
    sim.context(0, &[(FieldId::ProjectName, Value::str("a"))]);
    sim.happens(
        0,
        EventKind::Create,
        key,
        &ordinary("X11 Window Properties"),
    );
    let names = |sim: &Sim| {
        let requests = sim.requests();
        requests.into_iter().map(|r| r.name).collect::<Vec<_>>()
    };
    let mut asked = names(&sim);
    asked.sort();
    assert_eq!(asked, ["related", "role"]);
    for request in sim.requests() {
        let verdict = match request.ask {
            wminspect::dsl::v2::ast::Ask::Decide => Verdict::Bool(true),
            _ => Verdict::Choice("other".into()),
        };
        sim.answer(MS, request.id, verdict);
    }
    sim.context(2 * MS, &[(FieldId::ProjectName, Value::str("b"))]);
    assert_eq!(names(&sim)[2..], ["related"]);
    assert_eq!(sim.shown(key, "role").unwrap(), "other");
    // The answer for the old goal must not be shown while the new one is open.
    assert!(sim.row(key).unwrap().pinned_by.is_none());
    // Moving the window asks nothing.
    sim.happens(
        3 * MS,
        EventKind::Configure,
        key,
        &[(FieldId::GeomX, Value::Int(5))],
    );
    assert_eq!(sim.requests().len(), 3);
}

/// Acceptance row 5: a silent model neither hides windows nor holds up the query.
#[test]
fn a_silent_model_leaves_windows_undecided() {
    let mut sim = Sim::with_model(&format!("{ROLE} not(role=notification): filter;"));
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("?"));
    let row = sim.row(key).unwrap();
    assert_eq!(row.undecided[0].causes, ["role pending (request 1)"]);
    // The world goes on.
    sim.happens(MS, EventKind::Create, window(2, 1), &ordinary("?"));
    assert!(sim.row(window(2, 1)).is_some());
    assert!(sim.engine.is_waiting());

    sim.step(2 * MS, vec![Input::Deadline]);
    assert!(!sim.engine.is_waiting());
    let row = sim.row(key).unwrap();
    assert_eq!(row.undecided[0].causes, ["role failed: deadline_exceeded"]);
    assert_eq!(sim.shown(key, "role").unwrap(), "failed: deadline_exceeded");
}

#[test]
fn unknown_filters_can_be_told_to_hide() {
    let rule = "rule only { match role=dialog; on_unknown hide; action filter; }";
    let mut sim = Sim::with_model(&format!("{ROLE} {rule}"));
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("?"));
    assert!(sim.row(key).is_none());
    let effects = sim.choose(MS, 1, "dialog");
    assert!(effects.iter().any(|e| matches!(e, Effect::Show(_))));
    let effects = sim.happens(2 * MS, EventKind::TitleChanged, key, &[title("!")]);
    assert!(effects.contains(&Effect::Hide(key)));
}

#[test]
fn a_full_queue_is_counted_and_tried_again() {
    let mut sim = Sim::with_model(INTENT);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("?"));
    sim.reply(0, 1, Outcome::Failed(ProviderError::Overloaded));
    assert_eq!(sim.shown(key, "intent").unwrap(), "failed: overloaded");
    assert_eq!(sim.engine.stats().overloaded, 1);
    let wake = sim.engine.next_wake().unwrap();
    assert!(sim.tick(wake - 1).is_empty());
    let effects = sim.tick(wake);
    assert!(effects.iter().any(|e| matches!(e, Effect::Ask(_))));
}

#[test]
fn an_answer_that_takes_too_long_is_a_failure() {
    let mut sim = Sim::with_model(INTENT);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("?"));
    let wake = sim.engine.next_wake().unwrap();
    assert_eq!(wake, 30 * SECOND);
    sim.tick(wake);
    assert_eq!(sim.shown(key, "intent").unwrap(), "failed: timeout");
    // Better late than never.
    sim.choose(wake + MS, 1, "progress");
    assert_eq!(sim.shown(key, "intent").unwrap(), "progress");
}

#[test]
fn without_a_model_rules_still_work() {
    let rules = format!("{ROLE} not(role=notification): filter;");
    let mut sim = Sim::new(&rules, Config::default());
    let (plain, dialog) = (window(1, 1), window(2, 1));
    sim.happens(0, EventKind::Create, plain, &ordinary("?"));
    let mut values = ordinary("Save?");
    values.push((FieldId::WmType, Value::sym("DIALOG")));
    sim.happens(0, EventKind::Create, dialog, &values);
    assert_eq!(sim.shown(dialog, "role").unwrap(), "dialog");
    let row = sim.row(plain).unwrap();
    assert_eq!(row.undecided[0].causes, ["role model_disabled"]);
    assert!(sim.requests().is_empty());
    assert!(!sim.engine.is_waiting());
}

#[test]
fn a_window_that_is_filtered_out_costs_nothing() {
    let rules = format!("{INTENT} attrs.map_state=Viewable: filter;");
    let mut sim = Sim::with_model(&rules);
    let key = window(1, 1);
    let mut values = ordinary("Save?");
    values[2].1 = Value::sym("Unmapped");
    sim.happens(0, EventKind::Create, key, &values);
    assert!(sim.requests().is_empty());
    assert!(sim.row(key).is_none());
    let map = [(FieldId::MapState, Value::sym("Viewable"))];
    sim.happens(MS, EventKind::Map, key, &map);
    assert_eq!(sim.requests().len(), 1);
    // Pinning does not bring back what a filter leaves out either.
    sim.step(
        2 * MS,
        vec![Input::Pin {
            window: key,
            on: true,
        }],
    );
    assert_eq!(sim.row(key).unwrap().pinned_by.as_deref(), Some("hand"));
    let unmap = [(FieldId::MapState, Value::sym("Unmapped"))];
    sim.happens(3 * MS, EventKind::Unmap, key, &unmap);
    assert!(sim.row(key).is_none());
}

#[test]
fn questions_wait_for_the_ones_they_build_on() {
    let rules = format!(
        "{ROLE} enum Purpose {{ work, play }}
         decision purpose: Purpose = choose(\"purpose\", inputs=[role, window.title],
             options=Purpose);
         purpose=play: highlight;"
    );
    let mut sim = Sim::with_model(&rules);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("?"));
    assert_eq!(sim.requests().len(), 1);
    assert_eq!(sim.requests()[0].name, "role");
    sim.choose(MS, 1, "application");
    let request = sim.requests().pop().unwrap();
    assert_eq!(request.name, "purpose");
    assert_eq!(
        request.inputs[0].content,
        Content::Fact(Fact::Known(Value::sym("application")))
    );
    // What has no value is passed on as undecided; the question itself can still be answered.
    let mut sim = Sim::with_model(&rules);
    sim.happens(0, EventKind::Create, key, &ordinary("?"));
    sim.reply(
        MS,
        1,
        Outcome::Failed(ProviderError::Refused("quota".into())),
    );
    let request = sim.requests().pop().unwrap();
    assert_eq!(request.name, "purpose");
    let undecided = Fact::Missing(Reason::Undecided);
    assert_eq!(request.inputs[0].content, Content::Fact(undecided));
}

#[test]
fn a_model_hears_why_a_property_is_missing_but_not_why_a_decision_is() {
    let rules = "decision first: Bool { when wm.class=\"a\" => true; }
         decision wanted: Bool = decide(\"wanted\", inputs=[window.title, wm.class, first]);
         wanted: pin;";
    let mut sim = Sim::with_model(rules);
    sim.happens(0, EventKind::Create, window(1, 1), &ordinary("?"));
    let request = sim.requests().pop().unwrap();
    let missing = request.inputs.into_iter().map(|input| match input.content {
        Content::Fact(Fact::Missing(reason)) => Some(reason),
        _ => None,
    });
    assert_eq!(
        missing.collect::<Vec<_>>(),
        [None, Some(Reason::NotSet), Some(Reason::Undecided)]
    );
}

#[test]
fn the_provider_only_sees_what_it_may() {
    let rules = format!(
        "{ROLE} decision secret: Bool {{ when window.title=\"secret*\" => true; }}
         decision wide: Bool = decide(\"wide\", inputs=[role, secret, geom.width]);
         any(wide=true, role=dialog): pin;"
    );
    let mut sim = Sim::new(
        &rules,
        Config {
            model: Some(policy(&[Sensitivity::Basic])),
            ..Default::default()
        },
    );
    let key = window(1, 1);
    let mut values = ordinary("secret.txt");
    values.push((FieldId::WmClass, Value::str("Editor")));
    sim.happens(0, EventKind::Create, key, &values);
    let request = &sim.requests()[0];
    assert_eq!(request.name, "role");
    let withheld = Content::Fact(Fact::Missing(Reason::NotAuthorized));
    assert_eq!(request.inputs[0].content, withheld);
    assert!(!format!("{:?}", sim.requests()).contains("secret.txt"));
    sim.choose(MS, 1, "application");
    let request = sim.requests().pop().unwrap();
    assert_eq!(request.name, "wide");
    // The role was found without the title; the other decision looked at it.
    let role = Fact::Known(Value::sym("application"));
    assert_eq!(request.inputs[0].content, Content::Fact(role));
    assert_eq!(request.inputs[1].content, withheld);

    let mut sim = Sim::new(
        INTENT,
        Config {
            model: Some(policy(&[Sensitivity::Basic])),
            ..Default::default()
        },
    );
    sim.happens(0, EventKind::Create, key, &values);
    assert!(sim.requests().is_empty());
    assert_eq!(
        sim.labels("intent")[0].state,
        State::Unknown(Reason::NotAuthorized)
    );
}

/// A decision whose branches look at something the model may not see is not passed on. So there
/// is no need to find out what it comes to.
#[test]
fn nothing_is_asked_for_an_input_that_is_kept_back() {
    let rules = "decision small: Bool = decide(\"small\", inputs=[geom.width]);
        decision inner: Bool {
            when small => true;
            when window.title=\"secret*\" => true;
            otherwise decide(\"inner\", inputs=[wm.class]);
        }
        decision outer: Bool = decide(\"outer\", inputs=[inner, geom.height]);
        outer: highlight;";
    let asked = |allowed: &[Sensitivity]| {
        let model = Some(policy(allowed));
        let config = Config {
            model,
            ..Default::default()
        };
        let mut sim = Sim::new(rules, config);
        sim.happens(0, EventKind::Create, window(1, 1), &ordinary("notes"));
        if sim.requests()[0].name == "small" {
            sim.answer(MS, 1, Verdict::Bool(true));
        }
        let requests = sim.requests().into_iter();
        let shown = requests.map(|it| (it.name, it.inputs[0].content.clone()));
        shown.collect::<Vec<_>>()
    };
    let withheld = Content::Fact(Fact::Missing(Reason::NotAuthorized));
    let known = |value| Content::Fact(Fact::Known(value));
    assert_eq!(asked(&[Sensitivity::Basic]), [("outer".into(), withheld)]);
    assert_eq!(
        asked(&[Sensitivity::Basic, Sensitivity::Title]),
        [
            ("small".into(), known(Value::Int(640))),
            ("outer".into(), known(Value::Bool(true)))
        ]
    );
}

#[test]
fn quickly_changing_titles_are_asked_about_once() {
    let mut sim = Sim::new(
        INTENT,
        Config {
            model: Some(everything()),
            settle: 50 * MS,
            ..Default::default()
        },
    );
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("0%"));
    for i in 1..=10 {
        let name = format!("{i}%");
        sim.happens(i * 10 * MS, EventKind::TitleChanged, key, &[title(&name)]);
    }
    assert!(sim.requests().is_empty());
    let wake = sim.engine.next_wake().unwrap();
    assert_eq!(wake, 150 * MS);
    sim.tick(wake);
    assert_eq!(sim.requests().len(), 1);
}

#[test]
fn time_passes_without_events() {
    let rules = "all(session.mapped_for>=1s, attrs.map_state=Viewable): highlight;
        events.of(window).kind(configure).last(500ms).count()>=3: pin;";
    let mut sim = Sim::new(rules, Config::default());
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("w"));
    for i in 1..=3 {
        let x = (FieldId::GeomX, Value::Int(i as i64));
        sim.happens(i * 100 * MS, EventKind::Configure, key, &[x]);
    }
    assert!(sim.row(key).unwrap().pinned_by.is_some());
    assert!(sim.row(key).unwrap().highlighted_by.is_none());
    let wake = sim.engine.next_wake().unwrap();
    assert_eq!(wake, 600 * MS);
    sim.tick(wake);
    assert!(sim.row(key).unwrap().pinned_by.is_none());
    while sim.row(key).unwrap().highlighted_by.is_none() {
        let wake = sim.engine.next_wake().unwrap();
        assert!(wake <= SECOND);
        sim.tick(wake);
    }
    assert_eq!(sim.engine.now(), SECOND);
    assert_eq!(sim.engine.next_wake(), Some(SECOND + 1));
    sim.tick(SECOND + 1);
    assert_eq!(sim.engine.next_wake(), None);
}

/// What a clock is compared to need not be written in the rule.
#[test]
fn a_clock_is_watched_until_it_passes_another_value() {
    let rules = "session.mapped_for>session.user_time_hint: highlight;
        session.mapped_for<session.user_time_hint: pin;
        session.mapped_for<=session.observed_for: pin;";
    let mut sim = Sim::new(rules, Config::default());
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("w"));
    // Clocks that run side by side never pass each other.
    assert_eq!(sim.engine.next_wake(), None);
    let hint = (FieldId::UserTimeHint, Value::Duration(400 * MS));
    let active = (FieldId::ActiveId, Value::Id(1));
    sim.happens(
        10 * MS,
        EventKind::ActiveWindowChanged,
        key,
        &[active, hint],
    );
    for wake in [400 * MS, 400 * MS + 1] {
        assert!(sim.row(key).unwrap().highlighted_by.is_none());
        assert_eq!(sim.engine.next_wake(), Some(wake));
        sim.tick(wake);
    }
    assert!(sim.row(key).unwrap().highlighted_by.is_some());
    assert_eq!(sim.engine.next_wake(), None);
}

#[test]
fn a_time_that_never_comes_needs_no_waking() {
    let mut sim = Sim::new(
        "session.mapped_for<18446744073709s: highlight;",
        Config::default(),
    );
    let key = window(1, 1);
    sim.happens(SECOND, EventKind::Create, key, &ordinary("w"));
    assert!(sim.row(key).unwrap().highlighted_by.is_some());
    assert_eq!(sim.engine.next_wake(), None);
}

#[test]
fn a_window_that_comes_back_is_as_new() {
    let rules = "enum Age { young, old }
        decision age: Age { when session.mapped_for>=300ms => old; when session.mapped_for<300ms => young; }
        age=old: highlight;";
    let mut sim = Sim::new(rules, Config::default());
    let key = window(1, 1);
    let highlighted = |sim: &Sim| sim.row(key).unwrap().highlighted_by.is_some();
    sim.happens(0, EventKind::Create, key, &ordinary("w"));
    sim.tick(300 * MS);
    assert_eq!(sim.shown(key, "age").as_deref(), Some("old"));
    let state = |name: &str| (FieldId::MapState, Value::sym(name));
    sim.happens(400 * MS, EventKind::Unmap, key, &[state("Unmapped")]);
    assert_eq!(sim.shown(key, "age"), None);
    assert!(!highlighted(&sim));
    sim.happens(500 * MS, EventKind::Map, key, &[state("Viewable")]);
    assert_eq!(sim.shown(key, "age").as_deref(), Some("young"));
    sim.tick(800 * MS);
    assert!(highlighted(&sim));
}

#[test]
fn a_window_that_was_already_there_has_no_age() {
    let rules = "session.mapped_for>1s: highlight; session.observed_for>1s: pin;";
    let mut sim = Sim::new(rules, Config::default());
    let key = window(1, 1);
    sim.happens(0, EventKind::Present, key, &ordinary("w"));
    sim.tick(5 * SECOND);
    let row = sim.row(key).unwrap();
    assert!(row.pinned_by.is_some());
    assert!(row.highlighted_by.is_none());
    let text = sim.engine.explain(key).unwrap().to_string();
    assert!(text.contains("session.mapped_for not_observed"), "{text}");
}

#[test]
fn the_previous_window_is_remembered_as_it_was() {
    let rules = "session.previous_active.title=\"Editor*\": highlight;";
    let mut sim = Sim::new(rules, Config::default());
    let (editor, updater) = (window(1, 1), window(2, 1));
    sim.happens(0, EventKind::Create, editor, &ordinary("Editor — a.rs"));
    sim.happens(0, EventKind::Create, updater, &ordinary("Updater"));
    let active = |id: u32| (FieldId::ActiveId, Value::Id(id));
    sim.happens(MS, EventKind::ActiveWindowChanged, editor, &[active(1)]);
    assert!(sim.row(updater).unwrap().highlighted_by.is_none());
    sim.happens(
        2 * MS,
        EventKind::ActiveWindowChanged,
        updater,
        &[active(2)],
    );
    assert!(sim.row(updater).unwrap().highlighted_by.is_some());
    // A later title does not rewrite the past.
    sim.happens(
        3 * MS,
        EventKind::TitleChanged,
        editor,
        &[title("Terminal")],
    );
    assert!(sim.row(updater).unwrap().highlighted_by.is_some());
}

#[test]
fn what_comes_and_goes_within_one_batch_is_never_listed() {
    let mut sim = Sim::with_model(INTENT);
    let key = window(1, 1);
    let create = sim.event(0, EventKind::Create, key, &ordinary("Save?"));
    let destroy = sim.event(MS, EventKind::Destroy, key, &[]);
    let effects = sim.step(MS, vec![Input::Event(create), Input::Event(destroy)]);
    assert_eq!(effects, []);
}

/// A built-in sheet without its version line, which `Sim` adds.
fn sheet(name: &str) -> &'static str {
    let preset = builtin_sheet_preset(name).unwrap();
    preset.rule_text.strip_prefix("version 2;").unwrap()
}

/// The built-in sheet asks nobody. It keeps what happened around every switch to a window.
#[test]
fn every_focus_switch_leaves_evidence() {
    let mut sim = Sim::with_model(sheet("focus-changes"));
    let (editor, gone) = (window(1, 1), (FieldId::ActiveId, Value::Id(0)));
    let managed = [
        ordinary("Editor"),
        vec![(FieldId::WmManaged, Value::Bool(true))],
    ]
    .concat();
    use EventKind::*;
    sim.happens(0, Create, editor, &managed);
    let active = (FieldId::ActiveId, Value::Id(1));
    sim.happens(SECOND, ActiveWindowChanged, editor, &[active]);
    // Window managers often report that nothing is active in between.
    let nothing = sim.event(3 * SECOND, ActiveWindowChanged, editor, &[gone]);
    let nothing = WindowEvent {
        window: None,
        ..nothing
    };
    sim.step(3 * SECOND, vec![Input::Event(nothing)]);
    sim.tick(10 * SECOND);
    let kinds = sim.actions().into_iter().map(|action| match action.kind {
        ActionKind::Evidence(evidence) => evidence.events.iter().map(|e| e.kind).collect(),
        kind => panic!("{kind:?}"),
    });
    assert_eq!(
        kinds.collect::<Vec<Vec<_>>>(),
        [[Create, ActiveWindowChanged]]
    );
    assert_eq!(sim.requests(), []);
}

/// It takes a while to read what a window looks like, so events come later than they happen.
#[test]
fn a_late_event_finds_everything_that_counted_when_it_happened() {
    let rules = "on title_changed {
        when events.of(window).last(100ms).count()=3 { highlight(window); }
    }";
    let mut sim = Sim::new(rules, Config::default());
    let editor = window(1, 1);
    sim.happens(0, EventKind::Create, editor, &ordinary("a"));
    sim.happens(10 * MS, EventKind::TitleChanged, editor, &[title("b")]);
    let late = sim.event(90 * MS, EventKind::TitleChanged, editor, &[title("c")]);
    sim.tick(105 * MS);
    sim.step(110 * MS, vec![Input::Event(late)]);
    assert_eq!(sim.actions().len(), 1);
}

#[test]
fn a_question_is_told_when_events_had_to_be_dropped() {
    let rules = "on destroy {
        let why = choose(\"why\", inputs=[window.title, events.of(window).last(1s)], options=[a, b]);
        when why=a { highlight(window); }
    }";
    let mut sim = Sim::with_model(rules);
    let (quiet, busy) = (window(1, 1), window(2, 1));
    sim.happens(0, EventKind::Create, quiet, &ordinary("quiet"));
    sim.happens(0, EventKind::Create, busy, &ordinary("busy"));
    // More than is remembered, and all of it within the last second.
    let resized = |_| Input::Event(sim.event(MS, EventKind::Configure, busy, &[]));
    let resized = (0..50_000).map(resized).collect();
    sim.step(MS, resized);
    for window in [quiet, busy] {
        sim.happens(2 * MS, EventKind::Destroy, window, &[]);
    }
    let requests = sim.requests();
    let lists: Vec<_> = requests.iter().map(|it| &it.inputs[1].content).collect();
    let unknown = Content::Fact(Fact::Missing(Reason::TooManyEvents));
    assert_eq!(lists[0], &unknown);
    // A question only gets the last events anyway, and those of this window are all there.
    let Content::Events(lines) = lists[1] else {
        panic!("{:?}", lists[1])
    };
    assert_eq!(lines.len(), 40);
}

/// Section 9, first scenario.
#[test]
fn a_stolen_focus_leaves_evidence() {
    let rules = "on active_window_changed {
        let h = events.last(2s);
        let why = choose(\"Why did the focus move?\",
            inputs=[previous, current, h, session.user_time_hint],
            options=[user_switch, dialog, suspected_focus_steal,
                     closed, wm_recovery, other]);
        when why=suspected_focus_steal {
            capture(before=2s, after=1s);
            highlight(current);
        }
    }";
    let mut sim = Sim::with_model(rules);
    let (editor, updater) = (window(1, 1), window(2, 1));
    let active = |id: u32| (FieldId::ActiveId, Value::Id(id));
    sim.happens(0, EventKind::Create, editor, &ordinary("Editor"));
    sim.happens(MS, EventKind::ActiveWindowChanged, editor, &[active(1)]);
    // Nobody has seen which window was active before.
    let before = &sim.requests()[0].inputs[0];
    let unseen = Content::Fact(Fact::Missing(Reason::NotObserved));
    assert_eq!(
        (&*before.name, &before.content),
        ("previous.title", &unseen)
    );
    sim.choose(2 * MS, 1, "user_switch");
    let start = 10 * SECOND;
    sim.happens(start, EventKind::Create, updater, &ordinary("Updater"));
    let steal = start + 40 * MS;
    sim.happens(steal, EventKind::ActiveWindowChanged, updater, &[active(2)]);
    let request = sim.requests().pop().unwrap();
    let input = |name: &str| {
        let input = request.inputs.iter().find(|input| input.name == name);
        input
            .unwrap_or_else(|| panic!("{name}: {request:#?}"))
            .content
            .clone()
    };
    assert_eq!(
        input("previous.title"),
        Content::Fact(Fact::Known(Value::str("Editor")))
    );
    assert_eq!(
        input("current.title"),
        Content::Fact(Fact::Known(Value::str("Updater")))
    );
    let Content::Events(lines) = input("h") else {
        panic!()
    };
    let seen: Vec<_> = lines.iter().map(|line| (line.kind, line.ago_ms)).collect();
    use EventKind::*;
    assert_eq!(seen, [(Create, 40), (ActiveWindowChanged, 0)]);
    assert_eq!(lines[0].window, "window");

    // The window is gone before the answer arrives.
    sim.happens(steal + 30 * MS, Destroy, updater, &[]);
    let effects = sim.choose(steal + 500 * MS, request.id, "suspected_focus_steal");
    let highlight = effects.iter().find_map(|effect| match effect {
        Effect::Act(action) => Some(action.clone()),
        _ => None,
    });
    let highlight = highlight.unwrap();
    assert_eq!(highlight.kind, ActionKind::Highlight);
    assert_eq!(highlight.title, Some(Value::str("Updater")));
    assert_eq!(highlight.previous.unwrap().1, Some(Value::str("Editor")));
    let gap = "session.user_time_hint: not_observed".to_string();
    assert!(highlight.gaps.contains(&gap), "{:?}", highlight.gaps);
    // The stretch is anchored at the switch, and complete one second after it.
    assert_eq!(sim.engine.next_wake(), Some(steal + SECOND));
    sim.tick(steal + SECOND);
    let action = sim.actions().pop().unwrap();
    let ActionKind::Evidence(evidence) = action.kind else {
        panic!("{action:#?}")
    };
    assert_eq!(
        (evidence.from, evidence.to),
        (steal - 2 * SECOND, steal + SECOND)
    );
    let kinds: Vec<_> = evidence.events.iter().map(|event| event.kind).collect();
    assert_eq!(kinds, [Create, ActiveWindowChanged, Destroy]);
    assert!(!evidence.truncated);
}

/// Section 9, third scenario.
#[test]
fn a_short_lived_dialog_is_traced() {
    let mut sim = Sim::with_model(sheet("brief-windows"));
    use EventKind::*;
    let (brief, lasting, early) = (window(1, 1), window(2, 1), window(3, 1));
    sim.happens(0, Present, early, &ordinary("there before"));
    sim.happens(0, Create, lasting, &ordinary("stays"));
    sim.happens(100 * MS, Create, brief, &ordinary("Save failed"));
    sim.happens(250 * MS, Destroy, brief, &[]);
    assert_eq!(sim.requests().len(), 1);
    // Nobody knows when this one was created.
    sim.happens(260 * MS, Destroy, early, &[]);
    sim.happens(400 * MS, Destroy, lasting, &[]);
    assert_eq!(sim.requests().len(), 1);

    let effects = sim.choose(5 * SECOND, 1, "error_dialog");
    let action = effects.iter().find_map(|effect| match effect {
        Effect::Act(action) => Some(action.clone()),
        _ => None,
    });
    let ActionKind::Evidence(evidence) = action.unwrap().kind else {
        panic!()
    };
    assert_eq!((evidence.from, evidence.to), (0, 250 * MS));
    let of_brief = evidence.events.iter().filter(|e| e.window == Some(brief));
    assert_eq!(of_brief.count(), 2);
    let title = evidence.events[2].facts[&FieldId::WindowTitle].value();
    assert_eq!(title, Some(&Value::str("Save failed")));
}

/// Section 9, second scenario: one report per burst.
#[test]
fn a_burst_of_resizes_is_reported_once() {
    let rules = "on configure {
        let h = events.of(window).kind(configure).last(500ms);
        when all(h.count()>10, h.distinct_sizes()<=3, h.size_reversals()>=6) {
            highlight(window);
        }
    }";
    let resize = |sim: &mut Sim, at: Micros, width: i64| {
        let size = [(FieldId::GeomWidth, Value::Int(width))];
        sim.happens(at, EventKind::Configure, window(1, 1), &size);
    };
    let mut sim = Sim::new(rules, Config::default());
    sim.happens(0, EventKind::Create, window(1, 1), &ordinary("w"));
    for i in 0..30 {
        resize(&mut sim, i * 20 * MS, 600 + (i as i64 % 2) * 40);
    }
    assert_eq!(sim.actions().len(), 1);
    // A second burst is a second report.
    for i in 0..30 {
        resize(
            &mut sim,
            5 * SECOND + i * 20 * MS,
            600 + (i as i64 % 2) * 40,
        );
    }
    assert_eq!(sim.actions().len(), 2);
    let mut sim = Sim::new(rules, Config::default());
    sim.happens(0, EventKind::Create, window(1, 1), &ordinary("w"));
    for i in 0..30 {
        resize(&mut sim, i * 20 * MS, 600 + i as i64);
    }
    assert_eq!(sim.actions(), []);
}

/// No event counts for two reports, so a pause as long as the rule looks back starts anew.
#[test]
fn a_burst_ends_when_none_of_its_events_counts_any_more() {
    use EventKind::*;
    let acts = |rules: &str, events: &[(u64, EventKind, u32)]| -> Vec<u64> {
        let mut sim = Sim::new(rules, Config::default());
        for id in 1..=2 {
            sim.happens(0, Present, window(id, id.into()), &ordinary("w"));
        }
        for &(at, kind, id) in events {
            sim.happens(at * MS, kind, window(id, id.into()), &[]);
        }
        let number = |act: &Action| (act.event - 3) as usize;
        let acts = sim.actions();
        acts.iter().map(|act| events[number(act)].0).collect()
    };
    // A window that shows itself for a moment, twice and once more later.
    let flash =
        "on unmap { when events.of(window).kind(map).last(1s).count()>0 { highlight(window); } }";
    let events = [0, 500, 10_000].map(|at| [(at, Map, 1), (at + 100, Unmap, 1)]);
    assert_eq!(acts(flash, &events.concat()), [100, 10_100]);
    // The number goes up and down around the limit.
    let often = "on configure { when events.of(window).kind(configure).last(1s).count()>2 { highlight(window); } }";
    let events = [0, 400, 800, 1500, 1700, 3000, 3100, 3200].map(|at| (at, Configure, 1));
    assert_eq!(acts(often, &events), [800, 3200]);
    // Two windows with a burst each are not the same as one burst that is about all windows.
    let events = [0, 100, 200, 300].map(|at| [(at, Configure, 1), (at + 50, Configure, 2)]);
    assert_eq!(acts(often, &events.concat()), [200, 250]);
    let any = often.replace(".of(window)", "");
    assert_eq!(acts(&any, &events.concat()), [100]);
}

/// An event that found its burst already reported does not think again when an answer comes.
#[test]
fn a_late_answer_does_not_report_a_burst_again() {
    let rules = "on configure {
        let why = choose(\"why\", inputs=[window], options=[a, b]);
        when events.of(window).kind(configure).last(500ms).count()>=2 { highlight(window); }
    }";
    let mut sim = Sim::with_model(rules);
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("w"));
    let width = |width| [(FieldId::GeomWidth, Value::Int(width))];
    for (at, size) in [(10, 100), (20, 200), (30, 300)] {
        sim.happens(at * MS, EventKind::Configure, key, &width(size));
    }
    assert_eq!(sim.actions().len(), 1);
    let third = sim.requests()[2].id;
    // Calm again, and only then the answer to the third event.
    sim.happens(SECOND, EventKind::Configure, key, &width(400));
    sim.choose(SECOND + MS, third, "a");
    assert_eq!(sim.actions().len(), 1);
}

/// The same scenario as a sheet, which asks nobody, and with a question that only explains
/// what the numbers have already marked.
#[test]
fn a_resize_loop_is_marked_before_it_is_explained() {
    let found = "capture(before=1s, after=500ms);";
    let cause = "let cause = choose(\"Why does the size keep changing?\",
            inputs=[window, wm.size_hints, sizes],
            options=[user_drag, animation, suspected_layout_conflict, other]);
        when cause=suspected_layout_conflict { pin(window); }";
    assert_eq!(sheet("resize-loops").matches(found).count(), 1);
    let explained = sheet("resize-loops").replace(found, &format!("{found} {cause}"));
    let mut sim = Sim::with_model(&explained);
    let mut silent = Sim::with_model(sheet("resize-loops"));
    let key = window(1, 1);
    let mut facts = ordinary("w");
    facts.push((FieldId::WmSizeHints, Value::str("step 8x16")));
    for sim in [&mut sim, &mut silent] {
        sim.happens(0, EventKind::Create, key, &facts);
        for i in 0..14 {
            let size = [(FieldId::GeomWidth, Value::Int(600 + i % 2 * 40))];
            sim.happens(i as u64 * 20 * MS, EventKind::Configure, key, &size);
        }
    }
    let kinds = |sim: &Sim| -> Vec<&str> {
        let actions = sim.actions();
        actions.iter().map(|action| action.kind.name()).collect()
    };
    assert_eq!(kinds(&sim), ["highlight"]);
    let request = sim.requests().pop().unwrap();
    let hints = request.inputs.iter().find(|i| i.name == "wm.size_hints");
    assert_eq!(
        hints.unwrap().content,
        Content::Fact(Fact::Known(Value::str("step 8x16")))
    );
    sim.tick(2 * SECOND);
    assert_eq!(kinds(&sim), ["highlight", "evidence"]);
    assert!(sim.row(key).unwrap().pinned_by.is_none());
    sim.choose(3 * SECOND, request.id, "suspected_layout_conflict");
    assert!(sim.row(key).unwrap().pinned_by.is_some());

    silent.tick(2 * SECOND);
    assert_eq!(kinds(&silent), ["highlight", "evidence"]);
    assert_eq!(silent.requests(), []);
}

/// Sections 6 and 7: a sheet that marks windows for a task, step by step.
#[test]
fn windows_are_marked_by_what_they_have_to_do_with_the_task() {
    use FieldId::*;
    let editor = |name: &str| {
        let mut facts = ordinary(name);
        facts.push((WmManaged, Value::Bool(true)));
        facts.push((WmType, Value::sym("NORMAL")));
        facts.push((WmTypeSource, Value::sym("explicit")));
        facts
    };
    let mut dialog = ordinary("Discard changes to tide.rs?");
    dialog.push((WmManaged, Value::Bool(true)));
    dialog.push((WmType, Value::sym("DIALOG")));
    let mut helper = ordinary("Qt Selection Owner for editor");
    helper.push((WmManaged, Value::Bool(false)));
    let project = [
        (ProjectName, Value::str("tidepool")),
        (ProjectGoal, Value::str("find the lost wake-up")),
    ];

    // Without a project the question about it is never asked.
    let mut sim = Sim::with_model(sheet("project-windows"));
    let (code, question) = (window(1, 1), window(2, 1));
    sim.happens(0, EventKind::Create, code, &editor("tide.rs"));
    sim.happens(0, EventKind::Create, question, &dialog);
    let asked = |sim: &Sim| -> Vec<String> {
        let requests = sim.requests();
        let mut names: Vec<_> = requests.iter().map(|r| r.name.clone()).collect();
        names.sort();
        names.dedup();
        names
    };
    assert_eq!(asked(&sim), ["purpose"]);

    let mut sim = Sim::with_model(sheet("project-windows"));
    sim.context(0, &project);
    sim.happens(0, EventKind::Create, window(3, 1), &helper);
    sim.happens(0, EventKind::Create, code, &editor("tide.rs"));
    sim.happens(0, EventKind::Create, question, &dialog);
    let (game, letter) = (window(4, 1), window(5, 1));
    sim.happens(0, EventKind::Create, game, &editor("Puddle Racer"));
    sim.happens(0, EventKind::Create, letter, &editor("Inbox"));
    assert_eq!(asked(&sim), ["purpose", "related"]);
    let about_helper = |request: &Request| format!("{request:?}").contains("Qt Selection");
    assert!(!sim.requests().iter().any(about_helper));
    for request in sim.requests() {
        let title = format!("{request:?}");
        let answer = match request.name.as_str() {
            "purpose" if title.contains("Puddle") => Verdict::Choice("entertainment".into()),
            "purpose" if title.contains("Inbox") => Verdict::Choice("communication".into()),
            "purpose" => Verdict::Choice("debugging".into()),
            _ => Verdict::Bool(true),
        };
        sim.answer(SECOND, request.id, answer);
    }
    let because = |key| sim.row(key).unwrap().highlighted_by.clone();
    assert!(because(code).is_some() && because(game).is_some());
    assert_ne!(because(code), because(game));
    assert_eq!(because(letter), None);
    assert!(sim.row(code).unwrap().pinned_by.is_none());
    assert!(sim.row(question).unwrap().pinned_by.is_some());
}

#[test]
fn rules_gather_evidence_once_until_they_cease_to_hold() {
    let rules = "window.title=\"*failed*\": capture(before=1s, after=100ms);
        window.title=\"nothing\": filter;";
    let mut sim = Sim::new(rules, Config::default());
    let key = window(1, 1);
    sim.happens(0, EventKind::Create, key, &ordinary("working"));
    sim.happens(
        500 * MS,
        EventKind::TitleChanged,
        key,
        &[title("failed: 1")],
    );
    sim.happens(
        550 * MS,
        EventKind::TitleChanged,
        key,
        &[title("failed: 2")],
    );
    sim.tick(600 * MS);
    let actions = sim.actions();
    // It holds for a window the view leaves out, and it goes off once.
    assert!(sim.row(key).is_none());
    let [action] = &actions[..] else {
        panic!("{actions:#?}")
    };
    assert_eq!(action.event, 2);
    let ActionKind::Evidence(evidence) = &action.kind else {
        panic!()
    };
    assert_eq!(evidence.events.len(), 3);
    sim.happens(SECOND, EventKind::TitleChanged, key, &[title("fine")]);
    sim.happens(2 * SECOND, EventKind::TitleChanged, key, &[title("failed")]);
    sim.step(2 * SECOND + MS, vec![Input::End]);
    let action = sim.actions().pop().unwrap();
    let ActionKind::Evidence(evidence) = &action.kind else {
        panic!()
    };
    assert!(evidence.truncated);

    // Where there is no telling whether it holds, there is nothing to gather.
    let mut sim = Sim::new(rules, Config::default());
    let mut event = sim.event(0, EventKind::Create, key, &ordinary("failed"));
    event.facts.remove(&FieldId::WindowTitle);
    sim.step(0, vec![Input::Event(event)]);
    sim.step(SECOND, vec![Input::End]);
    assert_eq!(sim.actions(), []);
}

#[test]
fn view_options_come_before_rules() {
    let view = ViewOptions {
        clients_only: true,
        ..Default::default()
    };
    let mut sim = Sim::new(
        INTENT,
        Config {
            model: Some(everything()),
            view,
            ..Default::default()
        },
    );
    let (popup, client, frame) = (window(1, 1), window(2, 1), window(3, 1));
    sim.happens(0, EventKind::Create, popup, &ordinary("menu"));
    let mut values = ordinary("frame");
    values[1].1 = Value::sym("frame");
    sim.happens(0, EventKind::Create, frame, &values);
    assert!(sim.requests().is_empty());
    let mut values = ordinary("client");
    values.push((FieldId::WmManaged, Value::Bool(true)));
    sim.happens(0, EventKind::Create, client, &values);
    let listed: Vec<_> = sim.engine.view().iter().map(|row| row.window).collect();
    assert_eq!(listed, [client]);
    // Becoming a client brings a window into view, with everything worked out.
    let managed = [(FieldId::WmManaged, Value::Bool(true))];
    sim.happens(MS, EventKind::PropertyChanged, popup, &managed);
    assert_eq!(sim.engine.view().len(), 2);
    assert_eq!(sim.requests().len(), 2);
}

/// Of a decision that a rule names twice, only matters what tells its values apart.
#[test]
fn what_makes_no_difference_is_neither_asked_nor_a_reason() {
    let key = window(1, 1);
    for (condition, asked, causes) in [
        // Whichever of the two it is, only the other question counts.
        (
            "all(any(kind=work, kind=dialog), related)",
            "related",
            vec!["kind not asked", "related pending (request 1)"],
        ),
        (
            "all(any(kind=work, kind=other), related)",
            "popup",
            vec!["kind pending (request 1)", "related not asked"],
        ),
        // It is neither of them, so there is nothing to find out about it.
        (
            "any(all(mood=calm, not(kind=other)), all(not(mood=calm), kind=other))",
            "calm",
            vec!["mood pending (request 1)"],
        ),
    ] {
        let mut sim = Sim::with_model(&format!(
            "enum Kind {{ work, dialog, other }}
            enum Mood {{ calm, loud }}
            decision popup: Bool = decide(\"popup\", inputs=[window.title]);
            decision quiet: Bool = decide(\"calm\", inputs=[window.title]);
            decision related: Bool = decide(\"related\", inputs=[window.title]);
            decision kind: Kind {{
                when popup => dialog;
                when attrs.override_redirect=false => work;
            }}
            decision mood: Mood {{
                when quiet => calm;
                otherwise choose(\"mood\", inputs=[window.title], options=Mood);
            }}
            rule r {{ match {condition}; action filter; }}"
        ));
        sim.happens(0, EventKind::Create, key, &ordinary("Save?"));
        let prompts: Vec<String> = sim.requests().iter().map(|it| it.prompt.clone()).collect();
        assert_eq!(prompts, [asked], "{condition}");
        let mut named = sim.row(key).unwrap().undecided[0].causes.clone();
        named.dedup();
        assert_eq!(named, causes, "{condition}");
    }
}
