//! Recordings under other rules: what changes, and what the recording cannot tell.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use wminspect::RuleSet;
use wminspect::core::facts::*;
use wminspect::runtime::record::{FORMAT, Header, Recorder, Redactor};
use wminspect::runtime::replay::{Comparison, Recording};
use wminspect::runtime::session::compile;
use wminspect::runtime::*;

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const RULES: &str = r#"version 2;
enum Role { overlay, notification, other }
decision role: Role {
    when wm.type=NOTIFICATION => notification;
    otherwise choose("which role", inputs=[window.title, wm.class], options=Role);
}
not(role=notification): filter;
"#;

fn popup(xid: u32) -> WindowKey {
    WindowKey {
        session: 1,
        xid,
        generation: 1,
    }
}

/// An input method's candidate window that the model takes for something else, and a
/// notification. Only the first one needs an answer.
fn record(rules: &str, kept: BTreeSet<Sensitivity>) -> String {
    let mut set = RuleSet::default();
    set.add_text(rules).unwrap();
    let program = Arc::new(compile(&set).unwrap());
    let config = Config {
        model: Some(ModelPolicy {
            provider: "mock".into(),
            model: "m".into(),
            allowed: [Sensitivity::Basic, Sensitivity::Title].into(),
            min_confidence: 0.5,
            profile: None,
        }),
        ..Default::default()
    };
    let header = Header {
        format: FORMAT,
        program: "test".into(),
        session: 7,
        monitor: true,
        kept: kept.clone(),
        rules: set.save(),
        fingerprint: program.fingerprint.clone(),
        config: config.clone(),
        context: String::new(),
    };
    let file = Shared::default();
    let redactor = Arc::new(Redactor::new(program.clone(), kept));
    let mut recorder = Recorder::new(file.clone(), redactor, header, &Facts::new()).unwrap();
    let mut engine = Engine::new(program, config);
    let mut step = |now: Micros, inputs: Vec<Input>| {
        recorder.before(now, &inputs);
        let effects = engine.step(now, inputs);
        recorder.after(&engine, &effects);
        effects
    };
    let event = |id, window, values: &[(FieldId, Value)]| {
        let known = |value: &Value| Observation::known(value.clone(), "test", id);
        let facts = values.iter().map(|(field, value)| (*field, known(value)));
        Input::Event(WindowEvent {
            id,
            at: id * MILLISECOND,
            server_time: None,
            kind: EventKind::Create,
            window: Some(window),
            facts: facts.collect(),
            stacking: None,
        })
    };
    step(0, vec![Input::Observing]);
    let candidates = [
        (FieldId::WindowTitle, Value::str("private words")),
        (FieldId::WmClass, Value::str("fcitx5")),
        (FieldId::WmType, Value::sym("NORMAL")),
        (FieldId::OverrideRedirect, Value::Bool(true)),
    ];
    let effects = step(MILLISECOND, vec![event(1, popup(1), &candidates)]);
    let request = effects.iter().find_map(|effect| match effect {
        Effect::Ask(request) => Some(request.id),
        _ => None,
    });
    let notification = [
        (FieldId::WindowTitle, Value::str("mail")),
        (FieldId::WmClass, Value::str("plasmashell")),
        (FieldId::WmType, Value::sym("NOTIFICATION")),
    ];
    step(2 * MILLISECOND, vec![event(2, popup(2), &notification)]);
    let answer = Answer {
        verdict: Verdict::Choice("other".into()),
        confidence: Some(0.9),
        model: None,
    };
    let completion = Completion {
        request: request.unwrap(),
        outcome: Outcome::Answer(answer),
    };
    step(40 * MILLISECOND, vec![Input::Receipt(completion)]);
    step(50 * MILLISECOND, vec![Input::End]);
    recorder.end(&engine);
    let bytes = file.0.lock().unwrap().clone();
    String::from_utf8(bytes).unwrap()
}

fn compare(recording: &str, rules: &str) -> Comparison {
    let mut set = RuleSet::default();
    set.add_text(rules).unwrap();
    let recording = Recording::read(recording.as_bytes()).unwrap();
    recording.rejudge(set).unwrap()
}

fn changes(comparison: &Comparison) -> Vec<String> {
    let text = |result: &Option<String>| result.clone().unwrap_or("-".into());
    comparison
        .changes
        .iter()
        .map(|change| {
            format!(
                "{} {}: {} -> {}{}",
                change.window,
                change.what,
                text(&change.old),
                text(&change.new),
                if change.judgeable { "" } else { " ?" }
            )
        })
        .collect()
}

fn everything() -> BTreeSet<Sensitivity> {
    [Sensitivity::Title, Sensitivity::Project, Sensitivity::Local].into()
}

#[test]
fn the_same_rules_give_the_same_results_without_asking() {
    let recording = record(RULES, BTreeSet::new());
    assert!(!recording.contains("private"));
    let comparison = compare(&recording, RULES);
    assert_eq!(comparison.changes, []);
    assert_eq!(comparison.recorded, comparison.candidate);
    // The one answer that was needed comes out of the recording.
    let questions = comparison.questions;
    assert_eq!((questions.asked, questions.answered), (1, 1));
}

#[test]
fn a_taught_branch_changes_what_it_should() {
    let taught = RULES
        .replace(
            "when wm.type",
            "when all(wm.class=\"fcitx5\", attrs.override_redirect=true) => overlay; when wm.type",
        )
        .replace(
            "not(role=notification)",
            "not(any(role=notification, role=overlay))",
        );
    let comparison = compare(&record(RULES, BTreeSet::new()), &taught);
    assert_eq!(
        changes(&comparison),
        ["0x1#1 role: other -> overlay", "0x1#1 shown: yes -> no",]
    );
    assert_eq!(comparison.questions.asked, 0);
}

#[test]
fn what_was_left_out_is_not_made_up() {
    let by_title = RULES.replace(
        "when wm.type",
        "when window.title=\"private*\" => overlay; when wm.type",
    );
    let comparison = compare(&record(RULES, BTreeSet::new()), &by_title);
    // The later branches would give an answer, but it might be the wrong one. The first
    // window stays in either case.
    assert_eq!(
        changes(&comparison),
        [
            "0x1#1 role: other -> unknown: redacted ?",
            "0x2#1 role: notification -> unknown: redacted ?",
            "0x2#1 shown: no -> yes ?",
        ]
    );
    let comparison = compare(&record(RULES, everything()), &by_title);
    assert_eq!(changes(&comparison), ["0x1#1 role: other -> overlay"]);

    // Another question is another question, even about the same window.
    let reworded = RULES.replace("which role", "what is it");
    let comparison = compare(&record(RULES, everything()), &reworded);
    assert_eq!(
        changes(&comparison),
        [
            "0x1#1 role: other -> unknown: not_recorded ?",
            "0x1#1 shown: yes -> yes ?",
        ]
    );
    let questions = comparison.questions;
    assert_eq!((questions.asked, questions.answered), (1, 0));
}

#[test]
fn version_1_rules_can_be_judged_again_with_titles() {
    let old = "name = *private*:filter";
    let recording = |kept| {
        let mut set = RuleSet::default();
        set.add_text(RULES).unwrap();
        record(RULES, kept)
    };
    let comparison = compare(&recording(everything()), old);
    assert_eq!(
        changes(&comparison),
        ["0x1#1 role: other -> -", "0x2#1 role: notification -> -",]
    );
    let comparison = compare(&recording(BTreeSet::new()), old);
    let lost = comparison.changes.iter().filter(|change| !change.judgeable);
    assert_eq!(lost.count(), 2, "{comparison}");
}

#[test]
fn files_that_are_no_recordings_are_refused() {
    let error = |text: &str| Recording::read(text.as_bytes()).err().unwrap();
    let recording = record(RULES, BTreeSet::new());
    assert_eq!(error(""), "the file is empty");
    assert_eq!(error("[1, 2]\n"), "this is not a recording");
    assert_eq!(error("{\"version\": 2}\n"), "this is not a recording");
    let newer = recording.replacen("\"format\":1", "\"format\":2", 1);
    assert_eq!(error(&newer), "recordings of format 2 are not supported");
    let lines: Vec<&str> = recording.lines().collect();
    let gap = [&lines[..3], &lines[5..]].concat().join("\n");
    assert!(error(&gap).contains("out of order"), "{}", error(&gap));

    // A crash leaves the last line unfinished. The rest is still good.
    let cut = &recording[..recording.len() - 30];
    let recording = Recording::read(cut.as_bytes()).unwrap();
    assert!(!recording.complete);
    let mut replay = recording.replay().unwrap();
    while replay.step().is_some() {}
    assert_eq!(replay.differs_at, None);
}
