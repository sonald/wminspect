//! Version 2 rules from the command line, against a real X server and scripted answers.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::common::{TestDisplay, WindowSpec};

const ROLES: &str = r#"version 2;
enum Role { application, dialog, notification, other }
decision role: Role {
    when wm.type=DIALOG => dialog;
    when all(wm.type=NORMAL, wm.type_source=explicit) => application;
    otherwise choose("which role", inputs=[window.title, wm.class], options=Role);
}
"#;

/// Rules, scripts and desktop entries of one test.
struct Files(TempDir);

impl Files {
    fn new() -> Self {
        Files(tempfile::tempdir().unwrap())
    }

    fn write(&self, name: &str, text: &str) -> String {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path.display().to_string()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn rules(&self, rules: &str) -> String {
        self.write("test.rule", &format!("{ROLES}{rules}"))
    }

    fn mock(&self, script: &str) -> String {
        format!("mock:{}", self.write("mock.json", script))
    }

    fn application(&self, id: &str, name: &str, class: &str, categories: &str) {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true\nStartupWMClass={class}\nCategories={categories}\n"
        );
        self.write(&format!("applications/{id}"), &text);
    }
}

struct Ran {
    lines: Vec<String>,
    errors: String,
}

fn run(display: &TestDisplay, files: &Files, args: &[&str]) -> Ran {
    let output = display
        .wminspect()
        .env("XDG_DATA_HOME", files.0.path())
        .env("XDG_DATA_DIRS", files.path("nothing"))
        .args(args)
        .output()
        .unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{errors}");
    let lines = String::from_utf8(output.stdout).unwrap();
    Ran {
        lines: lines.lines().map(str::to_string).collect(),
        errors,
    }
}

fn dialog(title: &str) -> WindowSpec<'_> {
    WindowSpec {
        title,
        ..Default::default()
    }
}

#[test]
fn a_declared_editor_is_kept_without_a_question() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    files.application(
        "mousepad.desktop",
        "Mousepad",
        "Mousepad",
        "Utility;TextEditor;",
    );
    let editor = display.client.open(&WindowSpec {
        title: "docker-compose.yml — wminspect",
        class: Some(("mousepad", "Mousepad")),
        types: &["NORMAL"],
        ..Default::default()
    });
    let rules = files.rules("rule ordinary { match role=application; action filter; }");
    let mock = files.mock(r#"{"replies": [{"silent": true}]}"#);
    let args = ["--rules", &rules, "--provider", &mock];
    let ran = run(&display, &files, &args);
    assert_eq!(
        ran.lines,
        [format!(
            "0: 0x{editor:x}(docker-compose.yml — wminspect) 400x300+50+60 Viewable  app=mousepad.desktop role=application"
        )]
    );
    assert_eq!(ran.errors, "");

    let ran = run(&display, &files, &[&args[..], &["--explain"]].concat());
    let text = ran.lines.join("\n");
    for part in [
        "window.title           \"docker-compose.yml — wminspect\"  [_NET_WM_NAME]",
        "wm.type_source         explicit  [_NET_WM_WINDOW_TYPE]",
        "app.id                 \"mousepad.desktop\"",
        "app.categories         [Utility, TextEditor]",
        "branch 2: all(wm.type=NORMAL, wm.type_source=explicit)",
        "show  rule ordinary  model_calls=0",
    ] {
        assert!(text.contains(part), "no {part:?} in\n{text}");
    }
}

#[test]
fn a_single_query_ends_at_its_deadline() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let window = display.client.open(&dialog("Save changes?"));
    let rules = files.rules("not(role=notification): filter;");
    let mock = files.mock(r#"{"replies": [{"silent": true}]}"#);
    let began = Instant::now();
    let args = ["-r", &rules, "--provider", &mock, "--deadline", "300ms"];
    let ran = run(&display, &files, &args);
    assert!(began.elapsed() < Duration::from_secs(5));
    // Unknown is not false: the window stays, with the reason.
    let [line] = &ran.lines[..] else {
        panic!("{:?}", ran.lines)
    };
    assert!(line.starts_with(&format!("0: 0x{window:x}(Save changes?)")));
    assert!(line.contains("role=!deadline_exceeded"), "{line}");
    assert!(line.contains("[undecided not(role=notification): role failed: deadline_exceeded]"));
    assert!(
        ran.errors
            .contains("1 windows undecided, 1 questions asked"),
        "{}",
        ran.errors
    );
}

#[test]
fn a_single_query_waits_for_answers() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    display.client.open(&dialog("Copying files"));
    display.client.open(&dialog("Save changes?"));
    let rules = files.rules("role=dialog: filter;");
    let mock = files.mock(
        r#"{"replies": [
            {"contains": "Save", "answer": "dialog", "delay_ms": 100},
            {"answer": "other", "confidence": 0.9}
        ]}"#,
    );
    let ran = run(&display, &files, &["-r", &rules, "--provider", &mock]);
    assert_eq!(ran.lines.len(), 1, "{:?}", ran.lines);
    assert!(ran.lines[0].contains("(Save changes?)"));
    assert!(ran.lines[0].ends_with("role=dialog"));
}

#[test]
fn both_versions_of_rules_work_together() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    for (title, kind) in [
        ("Alpha", "DIALOG"),
        ("Beta", "DIALOG"),
        ("Alpine", "NORMAL"),
    ] {
        display.client.open(&WindowSpec {
            title,
            types: &[kind],
            ..Default::default()
        });
    }
    let new = files.rules("role=dialog: filter;");
    let old = files.write("old.rule", "name=Al*: filter; name=Alpha: pin;");
    let ran = run(&display, &files, &["-r", &old, "-r", &new]);
    assert_eq!(ran.lines.len(), 4, "{:?}", ran.lines);
    assert_eq!(ran.lines[0], "=== Pinned (1) ===");
    assert!(ran.lines[1].contains("(Alpha)"));
    assert!(ran.lines[1].ends_with("[pinned: version 1 rules]"));
}

#[test]
fn rules_that_cannot_work_fail_before_anything_runs() {
    let files = Files::new();
    let wrong_type = files.write("type.rule", "version 2; geom.width=\"wide\": filter;");
    let newer = files.write("newer.rule", "version 3; geom.width>1: filter;");
    let good = files.rules("role=dialog: filter;");
    for (args, message) in [
        (vec!["-r", &wrong_type], "geom.width"),
        (vec!["-r", &newer], "version 3"),
        (vec!["-r", &good, "--no-special"], "--no-special"),
        (
            vec!["-r", &good, "--context", "/nonexistent.toml"],
            "nonexistent",
        ),
        (
            vec!["-r", &good, "--provider", "oracle"],
            "unknown provider",
        ),
    ] {
        let output = assert_cmd::Command::new(env!("CARGO_BIN_EXE_wminspect"))
            .env("DISPLAY", ":nowhere")
            .args(&args)
            .output()
            .unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty());
        assert!(errors.contains(message), "{args:?}: {errors}");
    }
}

/// The address is never contacted: all of this is settled before the first question.
#[cfg(feature = "models")]
#[test]
fn nothing_leaves_the_machine_without_permission() {
    let files = Files::new();
    let good = files.rules("role=dialog: filter;");
    let keys = files.write("keys", "OTHER=1\nexport TYPESAFE_API_KEY='not a key'\n");
    let jev = ["-r", &good, "--provider", "jev"];
    let elsewhere = "https://model.invalid/v1";
    for (args, message) in [
        (vec!["--env-file", &keys], "say what it may see"),
        (
            vec!["--env-file", &keys, "--allow-remote", "basic,local"],
            "never leave",
        ),
        (
            vec!["--allow-remote", "basic"],
            "no TYPESAFE_API_KEY in the environment",
        ),
        (
            vec!["--env-file", &good, "--allow-remote", "basic"],
            "no TYPESAFE_API_KEY in",
        ),
        (
            vec![
                "--provider-url",
                "http://model.invalid/",
                "--allow-remote",
                "basic",
            ],
            "without encryption",
        ),
    ] {
        let (ok, _, errors) = offline(&files, &[&jev[..], &args].concat());
        assert!(!ok && errors.contains(message), "{args:?}: {errors}");
        assert!(!errors.contains("not a key"));
    }
    let local = [
        "-r",
        &good,
        "--provider",
        "local",
        "--provider-url",
        elsewhere,
    ];
    let (ok, _, errors) = offline(&files, &local);
    assert!(!ok && errors.contains("not on this machine"), "{errors}");
    let (ok, _, errors) = offline(&files, &["-r", &good, "--allow-remote", "title"]);
    assert!(!ok && errors.contains("needs --provider"), "{errors}");
}

/// Nobody is asked about a window whose title does not match, so this address is not contacted
/// either.
#[cfg(feature = "models")]
#[test]
fn the_user_hears_what_being_asked_can_tell() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    display.client.open(&dialog("tide.rs"));
    let files = Files::new();
    let rules = files.write(
        "wages.rule",
        "version 2; decision wanted: Bool = decide(\"wanted?\", inputs=[wm.class]);
         all(window.title=\"*wages*\", wanted): pin;",
    );
    for (groups, warned) in [("basic", true), ("basic,title", false)] {
        let mut args = vec!["-r", &rules, "--provider", "local"];
        args.extend(["--provider-url", "https://model.invalid/v1"]);
        args.extend(["--allow-remote", groups]);
        let ran = run(&display, &files, &args);
        let line = "asked about wanted can depend on window.title, which it may not see";
        assert_eq!(ran.errors.contains(line), warned, "{}", ran.errors);
        // There would be a summary otherwise.
        assert!(!ran.errors.contains("questions asked"), "{}", ran.errors);
    }
}

/// A decision service that is very sure that everything is an overlay. Returns its address.
#[cfg(feature = "models")]
fn sure_of_overlays() -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = BufReader::new(stream.unwrap());
            let (mut line, mut length) = (String::new(), 0);
            while stream.read_line(&mut line).unwrap_or(0) > 2 {
                if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            let asked: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let answers = asked["questions"].as_object().unwrap().keys().map(|id| {
                let answer =
                    serde_json::json!({"type": "choice", "choice": "overlay", "confidence": 0.95});
                (id.clone(), answer)
            });
            let answers: serde_json::Map<_, _> = answers.collect();
            let reply = serde_json::json!({"model": "m", "answers": answers}).to_string();
            let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length:";
            let _ = write!(stream.get_mut(), "{head} {}\r\n\r\n{reply}", reply.len());
        }
    });
    url
}

#[cfg(feature = "models")]
#[test]
fn a_service_nobody_has_measured_hides_no_window() {
    let files = Files::new();
    let rules = files.write(
        "kinds.rule",
        "version 2; enum Kind { work, overlay }
         decision kind: Kind = choose(\"what is it\", inputs=[window.title], options=Kind);
         all(attrs.map_state=Viewable, kind=work): filter;",
    );
    let bad = files.write("bad.json", r#"{"models": {"m": [{"ask": "choose"}]}}"#);
    for (file, message) in [("/nonexistent.json", "no such file"), (&bad, "bad.json")] {
        let args = ["-r", &rules, "--provider", "local", "--model-profile", file];
        let (ok, _, errors) = offline(&files, &args);
        assert!(!ok && errors.contains(message), "{errors}");
    }

    let Some(display) = TestDisplay::start() else {
        return;
    };
    display.client.open(&dialog("tide.rs"));
    let url = sure_of_overlays();
    let service = ["-r", &rules, "--provider", "local", "--provider-url", &url];
    let ran = run(&display, &files, &service);
    assert!(ran.errors.contains("no record of how good models are"));
    assert_eq!(ran.lines.len(), 1, "{:?}", ran.lines);
    assert!(
        ran.lines[0].contains("kind unproven(overlay)"),
        "{:?}",
        ran.lines
    );
    let ran = run(
        &display,
        &files,
        &[&service[..], &["--trust-answers"]].concat(),
    );
    assert_eq!(ran.lines, [""; 0]);

    // Now somebody has, and left the record where it is looked for.
    fs::create_dir(files.path("wminspect")).unwrap();
    files.write(
        "wminspect/models.json",
        r#"{"models": {"m": [{"ask": "choose", "question": "what is it", "cases": 40,
            "options": ["overlay", "work"], "inputs": ["window.title"], "hides_from": 0.9}]}}"#,
    );
    let ran = run(&display, &files, &service);
    assert!(!ran.errors.contains("no record"), "{}", ran.errors);
    assert_eq!(ran.lines, [""; 0]);
}

#[test]
fn a_monitor_shows_facts_first_and_answers_when_they_come() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let rules = files.rules("role=dialog: highlight;");
    let mock = files.mock(
        r#"{"replies": [
            {"contains": "Save", "answer": "dialog", "delay_ms": 300},
            {"contains": "gone", "answer": "other", "delay_ms": 400},
            {"answer": "other"}
        ]}"#,
    );
    display.client.open(&dialog("there before"));
    let monitor = display.monitor(&["-m", "-r", &rules, "--provider", &mock]);
    monitor.read_until("the first answer", |line| line.contains("role=other"));

    let window = display.client.open(&dialog("Save changes?"));
    let id = format!("0x{window:x}(Save changes?)");
    let seen = monitor.read_until("the answer", |line| line.contains("role=dialog"));
    // The window may be noticed a moment before its title is set.
    let facts = seen.iter().find(|line| line.contains(&id)).unwrap();
    assert!(!facts.contains("role=dialog"), "{seen:#?}");
    assert!(seen.last().unwrap().starts_with(&format!(">>> ~ {id}")));

    // Dragging prints one line, where the window came to rest.
    for x in 1..=20 {
        display.client.move_to(window, x * 5, 70);
        std::thread::sleep(Duration::from_millis(4));
    }
    let seen = monitor.read_until("the new place", |line| line.contains("400x300+100+70"));
    assert_eq!(seen.len(), 1, "{seen:#?}");

    // The answer about a window that is gone stays with its event, also when the id
    // belongs to another window by then.
    let first = display.client.open(&dialog("gone soon"));
    std::thread::sleep(Duration::from_millis(100));
    display.client.destroy(first);
    let second = display.client.open(&WindowSpec {
        id: Some(first),
        ..dialog("Save changes?")
    });
    assert_eq!(first, second);
    let seen = monitor.read_until("the late answer", |line| line.starts_with(". late"));
    assert!(
        seen.last()
            .unwrap()
            .contains(&format!("0x{first:x}#1 role=other"))
    );
    let id = format!("0x{second:x}(");
    let new: Vec<_> = seen.iter().filter(|line| line.contains(&id)).collect();
    assert!(
        new.iter().any(|line| line.contains("role=dialog")),
        "{seen:#?}"
    );
}

#[test]
fn a_full_queue_does_not_stop_the_monitor() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let rules = files.rules("role=dialog: highlight;");
    let mock = files.mock(r#"{"capacity": 1, "replies": [{"silent": true}]}"#);
    display.client.open(&dialog("one"));
    display.client.open(&dialog("two"));
    let monitor = display.monitor(&["-m", "-r", &rules, "--provider", &mock]);
    monitor.read_until("the overload", |line| line.contains("role=!overloaded"));
    display.client.open(&WindowSpec {
        title: "three",
        types: &["DIALOG"],
        ..Default::default()
    });
    monitor.read_until("a later window", |line| {
        line.contains("(three)") && line.contains("role=dialog")
    });
}

#[test]
fn a_changed_context_file_is_picked_up() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let rules = files.write(
        "related.rule",
        r#"version 2;
        decision related: Bool requires context.project {
            when binding.project=context.project.name => true;
            otherwise decide("related?", inputs=[window.title, context.project]);
        }
        related=true: pin;"#,
    );
    let mock = files.mock(
        r#"{"replies": [{"contains": "window filters", "answer": true}, {"answer": false}]}"#,
    );
    let context = files.write("wm.toml", "[project]\ngoal = \"cook dinner\"\n");
    let window = display.client.open(&dialog("WM_CLASS — ICCCM"));
    let args = ["-r", &rules, "--provider", &mock, "--context", &context];
    let monitor = display.monitor(&[&args[..], &["-m"]].concat());
    monitor.read_until("the first goal", |line| line.contains("related=false"));
    fs::write(&context, "[project]\ngoal = \"debug window filters\"\n").unwrap();
    let seen = monitor.read_until("the new goal", |line| line.contains("related=true"));
    assert!(seen.last().unwrap().contains("[pinned: related=true]"));
    drop(monitor);

    // Without a project there is nothing to ask, unless the user says so.
    let ran = run(&display, &files, &args[..4]);
    assert!(!ran.lines[0].contains("related"), "{:?}", ran.lines);
    assert_eq!(ran.errors, "");
    fs::create_dir(files.path("wminspect")).unwrap();
    let project = files.path("wminspect").display().to_string();
    let bind = format!("0x{window:x}=wminspect");
    let project = ["-r", &rules, "--project", &project, "--bind", &bind];
    let ran = run(&display, &files, &project);
    assert!(ran.lines[1].contains("related=true"), "{:?}", ran.lines);
}

#[test]
fn clients_stand_for_their_frames() {
    let Some(display) = TestDisplay::start_with_openbox() else {
        return;
    };
    let files = Files::new();
    let client = display.client.open(&WindowSpec {
        title: "managed",
        ..Default::default()
    });
    display.client.wait_for("reparenting", |c| {
        c.parent(client) != c.root && c.has_property(client, "WM_STATE")
    });
    let frame = display.client.parent(client);
    let count = |args: &[&str], id: u32| {
        let ran = run(&display, &files, args);
        let id = format!("0x{id:x}(");
        ran.lines.iter().filter(|line| line.contains(&id)).count()
    };
    let rule = ["-f", "version 2; attrs.map_state=Viewable: filter;"];
    assert_eq!((count(&rule, client), count(&rule, frame)), (1, 0));
    let framed = [&rule[..], &["--include-frames"]].concat();
    assert_eq!((count(&framed, client), count(&framed, frame)), (1, 1));

    // A closed window takes its frame with it, without the frame showing up on the way.
    let monitor = display.monitor(&["-m", rule[0], rule[1]]);
    monitor.read_until("the list", |line| line.contains("(managed)"));
    display.client.destroy(client);
    display.client.open(&WindowSpec {
        title: "end",
        override_redirect: true,
        ..Default::default()
    });
    let seen = monitor.read_until("the end", |line| line.contains("(end)"));
    let frame = format!("0x{frame:x}(");
    assert!(!seen.iter().any(|line| line.contains(&frame)), "{seen:#?}");
}

#[test]
fn a_dialog_that_flashes_by_is_kept_as_evidence() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let rules = files.write(
        "short.rule",
        r#"version 2;
        on destroy {
            when lifetime<5s {
                let kind = choose("what was it",
                    inputs=[last_snapshot, events.of(window).last(1s)],
                    options=[tooltip, error_dialog, other]);
                when kind=error_dialog { save_trace(); highlight(window); }
            }
        }"#,
    );
    let mock = files.mock(
        r#"{"replies": [{"contains": "Save failed", "answer": "error_dialog", "delay_ms": 200}]}"#,
    );
    display.client.open(&dialog("there before"));
    let monitor = display.monitor(&["-m", "-r", &rules, "--provider", &mock, "--explain"]);
    monitor.read_until("the list", |line| line.contains("there before"));
    let window = display.client.open(&dialog("Save failed"));
    // A window that is gone before its title can be read leaves only its coming and going.
    monitor.read_until("the dialog", |line| line.contains("(Save failed)"));
    display.client.destroy(window);
    // Explained, every answer is there to read, whether or not something is done about it.
    let seen = monitor.read_until("the answer", |line| line.starts_with(". answer"));
    let answer = format!("0x{window:x}#1 kind=error_dialog");
    assert!(seen.last().unwrap().ends_with(&answer), "{seen:#?}");
    let seen = monitor.read_until("the trace", |line| {
        line.contains("destroy 0x") && line.contains("ms")
    });
    let text = seen.join("\n");
    assert!(text.contains("destroy (event"), "{text}");
    assert!(
        text.contains(&format!("0x{window:x}#1 \"Save failed\"")),
        "{text}"
    );
    assert!(text.contains("kind=error_dialog"), "{text}");
    assert!(text.contains(&format!("create 0x{window:x}#1")), "{text}");
}

/// Run without any X server, which is how recordings are worked with.
fn offline(files: &Files, args: &[&str]) -> (bool, String, String) {
    let output = assert_cmd::Command::new(env!("CARGO_BIN_EXE_wminspect"))
        .env("DISPLAY", ":nowhere")
        .env("XDG_DATA_HOME", files.path("data"))
        .env_remove("TYPESAFE_API_KEY")
        .args(args)
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        output.status.success(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_recorded_session_replays_the_same_every_time() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let rules = files.rules(
        r#"role=dialog: highlight;
        on destroy { when role=dialog { save_trace(); } }"#,
    );
    let mock = files.mock(
        r#"{"replies": [
            {"contains": "Save", "answer": "dialog", "delay_ms": 50},
            {"answer": "other", "delay_ms": 50}
        ]}"#,
    );
    let recording = files.path("session.jsonl").display().to_string();
    let traces = files.path("traces");
    let trace_dir = traces.display().to_string();
    display.client.open(&dialog("secret plans"));
    let args = ["-m", "-r", &rules, "--provider", &mock];
    let keep = ["--record", &recording, "--trace-dir", &trace_dir];
    let monitor = display.monitor(&[&args[..], &keep].concat());
    monitor.read_until("the first answer", |line| line.contains("role=other"));
    let window = display.client.open(&dialog("Save secret plans?"));
    monitor.read_until("the answer", |line| line.contains("role=dialog"));
    display.client.destroy(window);
    let live = monitor.read_until("the trace", |line| line.contains("destroy 0x"));
    assert!(live.join("\n").contains("secret plans"));
    let (status, _) = monitor.interrupt();
    assert!(status.success());

    // Neither file gives the titles away, and nobody else can read them.
    let trace: Vec<_> = fs::read_dir(&traces).unwrap().flatten().collect();
    assert_eq!(trace.len(), 1, "{trace:?}");
    for path in [files.path("session.jsonl"), trace[0].path()] {
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("redacted"));
        assert_eq!(mode(&path), 0o600);
    }

    let (ok, first, errors) = offline(&files, &["replay", &recording]);
    assert!(ok, "{errors}");
    assert!(errors.contains("all as recorded; replaying asked nobody and did nothing"));
    for part in [
        "role=dialog",
        "role=other",
        "! evidence destroy",
        "<redacted",
    ] {
        assert!(first.contains(part), "no {part:?} in {first}");
    }
    let (_, second, _) = offline(&files, &["replay", &recording]);
    assert_eq!(first, second);
    let (ok, explained, _) = offline(&files, &["replay", &recording, "--explain"]);
    assert!(
        ok && explained.contains("request 2, mock/script"),
        "{explained}"
    );
    assert_eq!(fs::read_dir(&traces).unwrap().count(), 1);

    // An existing file is not written over.
    let again = display
        .wminspect()
        .args(["-r", &rules, "--record", &recording])
        .output()
        .unwrap();
    assert!(!again.status.success());
    assert!(
        String::from_utf8(again.stderr)
            .unwrap()
            .contains("cannot record to")
    );

    // Other rules can be tried on it.
    let other = files.write(
        "other.rule",
        &fs::read_to_string(&rules)
            .unwrap()
            .replace("when wm.type=DIALOG", "when wm.pid=1"),
    );
    let compare = ["replay", &recording, "--rules", &other, "--rejudge"];
    let (ok, text, errors) = offline(&files, &compare);
    assert!(ok, "{errors}");
    assert!(
        text.contains("0 different, 0 cannot be judged; 2 of 2"),
        "{text}"
    );
    let saved = errors.trim().strip_prefix("saved to ").unwrap();
    assert!(saved.starts_with(&recording[..recording.len() - 6]));
    assert_eq!(mode(saved.as_ref()), 0o600);
}

#[test]
fn a_single_query_can_be_recorded_with_titles() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    display.client.open(&dialog("secret plans"));
    let recording = files.path("one.jsonl").display().to_string();
    let args = ["--explain", "--record", &recording];
    let ran = run(
        &display,
        &files,
        &[&args[..], &["--record-keep", "title"]].concat(),
    );
    assert!(ran.errors.contains("window titles"), "{}", ran.errors);
    assert!(
        ran.errors
            .contains("left out: project and task texts; paths")
    );
    let (ok, text, _) = offline(&files, &["replay", &recording, "--explain"]);
    assert!(ok);
    assert_eq!(text.lines().collect::<Vec<_>>(), ran.lines);
    assert!(text.contains("secret plans"));
}

#[test]
fn a_clean_list_has_work_windows_and_their_dialogs() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let open = |title, kind: &[&str], bare| {
        let spec = WindowSpec {
            title,
            types: kind,
            override_redirect: bare,
            ..Default::default()
        };
        display.client.open(&spec)
    };
    let editor = open("tide.rs", &["NORMAL"], false);
    let question = open("Save changes?", &["DIALOG"], false);
    open("", &["TOOLTIP"], true);
    // KWin puts one of these around every frame to catch the pointer at its borders.
    display.client.open(&WindowSpec {
        input_only: true,
        override_redirect: true,
        ..Default::default()
    });
    // Openbox has one of these outside the screen to say that it is there.
    display.client.open(&WindowSpec {
        title: "Openbox",
        override_redirect: true,
        geometry: Some((-100, -100, 1, 1)),
        ..Default::default()
    });
    let ran = run(&display, &files, &["--preset", "semantic-clean"]);
    let listed = |id: u32| {
        let id = format!("0x{id:x}(");
        ran.lines.iter().any(|line| line.contains(&id))
    };
    assert!(listed(editor) && listed(question), "{:?}", ran.lines);
    assert_eq!(ran.lines.len(), 2, "{:?}", ran.lines);
}

#[test]
fn a_title_that_names_the_project_answers_the_question() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let named = display.client.open(&dialog("Save tide.rs? — Tidepool"));
    display.client.open(&dialog("Save reef.rs?"));
    let rules = files.write(
        "related.rule",
        "version 2; window.mentions_project=true: filter;",
    );
    fs::create_dir(files.path("tidepool")).unwrap();
    let project = files.path("tidepool").display().to_string();
    let recording = files.path("one.jsonl").display().to_string();
    let args = ["-r", &rules, "--project", &project, "--record", &recording];
    let ran = run(&display, &files, &args);
    assert_eq!(ran.lines.len(), 1, "{:?}", ran.lines);
    assert!(ran.lines[0].contains(&format!("0x{named:x}(")));

    // The verdict is in the recording. Neither of the two texts is.
    let text = fs::read_to_string(&recording).unwrap();
    assert!(!text.to_lowercase().contains("tidepool"));
    let (ok, again, _) = offline(&files, &["replay", &recording]);
    assert!(ok && again.lines().count() == 1, "{again}");

    // Another task turns it around, while the windows stay the same.
    let context = files.write("wm.toml", "[project]\nname = \"atoll\"\n");
    let monitor = display.monitor(&["-m", "-r", &rules, "--context", &context]);
    fs::write(
        &context,
        "[project]\nname = \"atoll\"\naliases = [\"reef\"]\n",
    )
    .unwrap();
    monitor.read_until("the alias", |line| line.contains("Save reef.rs?"));
}

#[cfg(feature = "models")]
#[test]
fn questions_of_a_recording_become_cases() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let window = display.client.open(&dialog("Quit?"));
    display.client.open(&dialog("tide.rs"));
    let rules = files.rules("role=application: highlight;");
    let mock = files.mock(
        r#"{"replies": [{"contains": "Quit?", "answer": "other", "confidence": 0.7},
                        {"answer": "application"}]}"#,
    );
    let record = |name: &str, keep: &[&str]| {
        let path = files.path(name).display().to_string();
        let args = ["--rules", &rules, "--provider", &mock, "--record", &path];
        run(&display, &files, &[&args[..], keep].concat());
        path
    };
    let recording = record("kept.jsonl", &["--record-keep", "title"]);
    let store = files.path("corrections.jsonl").display().to_string();
    let id = format!("0x{window:x}");
    let teach = |value| {
        let args = ["teach", &id, value, "--session", &recording, "--yes"];
        let (ok, _, errors) = offline(&files, &[&args[..], &["--store", &store]].concat());
        assert!(ok, "{errors}");
    };
    let cases = |recording: &str| {
        let args = ["replay", recording, "--questions", "--store", &store];
        let (ok, text, errors) = offline(&files, &args);
        assert!(ok, "{errors}");
        let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
        (lines.collect::<Vec<serde_json::Value>>(), errors)
    };

    teach("role=dialog");
    let (found, errors) = cases(&recording);
    assert!(errors.contains("2 questions with answers, 1 of them corrected"));
    let case = found.iter().find(|case| case["windows"][0] == id.as_str());
    let case = case.unwrap();
    assert_eq!(case["decision"], "role");
    // As it goes over the wire, with the way out that every question gets.
    assert_eq!(case["state"]["window.title"], "Quit?");
    assert_eq!(case["state"]["wm.class"]["unknown"], "not_set");
    assert_eq!(case["question"]["instructions"], "which role");
    let options = case["question"]["criteria"].as_object().unwrap();
    assert!(options.contains_key("insufficient_evidence"));
    assert_eq!(
        (&case["said"], &case["confidence"]),
        (&"other".into(), &0.7.into())
    );
    assert_eq!(case["expected"], "dialog");
    assert!(found.iter().any(|case| case["expected"].is_null()));

    // The last word counts, and it can be that nobody could know.
    teach("role=unknown");
    let (found, _) = cases(&recording);
    let expected = found.iter().map(|case| &case["expected"]);
    assert!(
        expected
            .into_iter()
            .any(|right| right == "insufficient_evidence")
    );
    teach("role=sidebar");
    let (_, errors) = cases(&recording);
    assert!(errors.contains("role=sidebar is no answer to its question"));

    // Without the titles nobody could tell what was asked.
    let (found, errors) = cases(&record("tokens.jsonl", &[]));
    assert_eq!(found.len(), 0);
    assert!(errors.contains("2 left out"), "{errors}");
}

#[test]
fn corrections_become_a_rule_the_user_can_take_back() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let files = Files::new();
    let sheet = r#"version 2;
enum Role { overlay, other }
decision role: Role {
    when wm.type=NORMAL => other;
}
not(role=overlay): filter;
"#;
    let rules = files.write("mine.rule", sheet);
    let store = files.path("corrections.jsonl");
    let store_arg = store.display().to_string();
    let candidates = WindowSpec {
        title: "private words",
        class: Some(("fcitx5", "fcitx5")),
        override_redirect: true,
        ..Default::default()
    };
    let teach = |args: &[&str], answer: &str| {
        let output = display
            .wminspect()
            .env("XDG_DATA_HOME", files.0.path())
            .env("XDG_DATA_DIRS", files.path("nothing"))
            .args(["teach", "--store", &store_arg])
            .args(args)
            .write_stdin(answer.to_string())
            .output()
            .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (
            output.status.success(),
            text(output.stdout),
            text(output.stderr),
        )
    };

    // Saved only after a look at what is known, and without the title.
    let window = display.client.open(&candidates);
    let id = format!("0x{window:x}");
    let (ok, shown, _) = teach(&[&id, "role=overlay"], "\n");
    assert!(!ok);
    assert!(
        shown.contains("\"private words\"  (will not be saved)"),
        "{shown}"
    );
    assert!(!store.exists());
    assert!(teach(&[&id, "role=overlay"], "y\n").0);
    assert_eq!(mode(&store), 0o600);
    assert!(!fs::read_to_string(&store).unwrap().contains("private"));

    // One session alone is no proof.
    let (ok, shown, errors) = teach(&["role=overlay", "--apply", "1", "--to", &rules, "-y"], "");
    assert!(!ok);
    assert!(
        shown.starts_with("1. all(wm.class=\"fcitx5\", attrs.override_redirect=true) => overlay")
    );
    assert!(errors.contains("not written"), "{errors}");

    // A second session, in which the id is used twice.
    let recording = files.path("session.jsonl").display().to_string();
    let monitor = display.monitor(&["-m", "-r", &rules, "--record", &recording]);
    monitor.read_until("the list", |line| line.contains("(private words)"));
    display.client.destroy(window);
    monitor.read_until("the end", |line| line.starts_with("- "));
    display.client.open(&WindowSpec {
        id: Some(window),
        title: "settings",
        types: &["NORMAL"],
        class: candidates.class,
        ..Default::default()
    });
    monitor.read_until("the other window", |line| line.contains("(settings)"));
    monitor.interrupt();
    let (ok, _, errors) = teach(&[&id, "role=overlay", "--session", &recording], "y\n");
    assert!(!ok);
    assert!(errors.contains("name an event with --event ID"), "{errors}");
    let destroyed = errors
        .lines()
        .find_map(|line| line.split_once("until event ")?.1.split_once(", destroyed"))
        .unwrap()
        .0;
    let event = ["--session", &recording, "--event", destroyed];
    assert!(teach(&[&["role=overlay"], &event[..]].concat(), "y\n").0);

    let apply = [
        "role=overlay",
        "--holdout",
        &recording,
        "--apply",
        "1",
        "--to",
        &rules,
    ];
    let (ok, shown, errors) = teach(&apply, "y\n");
    assert!(ok, "{errors}");
    assert!(
        shown.contains("1 right, 0 missed, 0 wrong, 0 matches nobody has judged"),
        "{shown}"
    );
    let taught = fs::read_to_string(&rules).unwrap();
    assert!(
        taught.contains("when all(wm.class=\"fcitx5\", attrs.override_redirect=true) => overlay;")
    );
    display.client.open(&candidates);
    let ran = run(&display, &files, &["-r", &rules]);
    assert_eq!(ran.lines.len(), 1, "{:?}", ran.lines);
    assert!(ran.lines[0].contains("(settings)"));

    let (ok, _, errors) = offline(&files, &["teach", "--undo", &rules]);
    assert!(ok, "{errors}");
    assert_eq!(fs::read_to_string(&rules).unwrap(), sheet);
}
