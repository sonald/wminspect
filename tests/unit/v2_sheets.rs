//! Files that hold version 2 rules, next to the version 1 files they must not disturb.

use std::fs;
use std::path::Path;

use pretty_assertions::assert_eq;
use tempfile::tempdir;
use wminspect::dsl::filter::Filter;
use wminspect::dsl::sheets::{RuleSet, Sheet, read_sheet, verify_target};
use wminspect::dsl::v2::Program;

const RULES: &str = r#"# comments may come first
version 2;
enum Role { application, dialog, other }
decision role: Role {
    when wm.type=DIALOG => dialog;
    otherwise choose("判断窗口的角色", inputs=[window.title], options=Role);
}
rule ordinary { match role=application; on_unknown show; action filter; }
window.title="Save \"Main\" \*": pin;
on destroy { when lifetime<300ms { save_trace(); } }
"#;

fn read(path: &Path) -> Result<Program, String> {
    match read_sheet(path) {
        Ok(Sheet::V2(program)) => Ok(program),
        Ok(Sheet::V1(_)) => Err("version 1".to_string()),
        Err(err) => Err(err.to_string()),
    }
}

#[test]
fn compiled_sheets_hold_the_same_program() {
    let dir = tempdir().unwrap();
    let rule = dir.path().join("r.rule");
    fs::write(&rule, RULES).unwrap();
    let program = read(&rule).unwrap();
    for name in ["r.json", "r.bin"] {
        let compiled = dir.path().join(name);
        Filter::compile(&rule, &compiled).unwrap();
        assert_eq!(read(&compiled).unwrap(), program, "{name}");
        // Compiled sheets can be converted into each other.
        let again = dir.path().join(format!("again-{name}"));
        Filter::compile(&compiled, &again).unwrap();
        assert_eq!(fs::read(&again).unwrap(), fs::read(&compiled).unwrap());
    }
    assert!(
        fs::read(dir.path().join("r.bin"))
            .unwrap()
            .starts_with(b"WMI2")
    );
    let json = fs::read_to_string(dir.path().join("r.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["version"], 2);
}

#[test]
fn unknown_versions_are_errors_in_every_format() {
    let dir = tempdir().unwrap();
    let mut wrong_revision = b"WMI2".to_vec();
    wrong_revision.extend([9, 0, 0, 0]);
    let cases: [(&str, &[u8], &str); 8] = [
        (
            "a.rule",
            b"version 3; wm.modal: pin;",
            "version 3 is not supported",
        ),
        ("a.rule", b"version two;", "expected `version 2;`"),
        (
            "a.json",
            br#"{"version":3,"program":{"items":[]}}"#,
            "version 3 is not supported",
        ),
        ("a.json", br#"{"program":{"items":[]}}"#, "has no version"),
        ("a.json", br#"{"version":2}"#, "failed to parse json"),
        ("a.bin", b"WMI3\x01\x00", "unsupported version"),
        ("a.bin", &wrong_revision, "unsupported version"),
        ("a.bin", b"WMI2\x01\x00\x05", "failed to parse binary"),
    ];
    for (name, data, message) in cases {
        let path = dir.path().join(name);
        fs::write(&path, data).unwrap();
        let error = read(&path).unwrap_err();
        assert!(error.contains(message), "{name}: {error}");
    }
}

#[test]
fn compiled_sheets_are_checked_like_text() {
    let dir = tempdir().unwrap();
    let rule = dir.path().join("r.rule");
    fs::write(&rule, RULES).unwrap();
    let json = dir.path().join("r.json");
    Filter::compile(&rule, &json).unwrap();
    let text = fs::read_to_string(&json).unwrap();
    fs::write(&json, text.replace("wm.type", "wm.kind")).unwrap();
    let error = read(&json).unwrap_err();
    assert!(error.contains("unknown name `wm.kind`"), "{error}");
    // An invalid sheet does not replace an existing compiled one.
    let out = dir.path().join("out.bin");
    fs::write(&out, "keep").unwrap();
    Filter::compile(&json, &out).unwrap_err();
    assert_eq!(fs::read(&out).unwrap(), b"keep");
}

#[test]
fn verify_covers_both_versions_offline() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("new.rule"), RULES).unwrap();
    fs::write(dir.path().join("old.rule"), "name=dock*: filter").unwrap();
    fs::write(
        dir.path().join("cycle.rule"),
        "version 2; decision a: Bool { when b => true; } decision b: Bool { when a => true; }",
    )
    .unwrap();
    let report = verify_target(dir.path());
    assert_eq!((report.valid_sheets, report.invalid_sheets), (2, 1));
    let report = serde_json::to_value(&report).unwrap();
    let files = report["files"].as_array().unwrap();
    let error = files[0]["errors"][0].as_str().unwrap();
    assert!(error.contains("a -> b -> a"), "{error}");
    assert_eq!(files[1]["version"], 2);
    assert_eq!(files[1]["decision_count"], 1);
    assert_eq!(files[1]["question_count"], 1);
    assert_eq!(files[1]["event_block_count"], 1);
    assert_eq!(files[1]["rule_count"], 2);
    // Reports about old sheets look like they always did.
    assert!(files[2].get("version").is_none());
}

#[test]
fn both_versions_can_be_used_together() {
    let mut rules = RuleSet::default();
    rules.add_text("geom.width>=100: filter").unwrap();
    assert!(!rules.is_semantic());
    rules.add_text(RULES).unwrap();
    // Two sheets may share definitions.
    rules.add_text(RULES).unwrap();
    assert!(rules.is_semantic());
    assert_eq!(rules.legacy.rule_count(), 1);
    let (program, compiled) = rules.compile().unwrap();
    assert_eq!(compiled.nodes.len(), 1);
    assert_eq!(program.items.len(), 5);

    rules
        .add_text("version 2; enum Role { a, b }")
        .expect("valid by itself");
    let error = rules.compile().map(|_| ()).unwrap_err();
    assert!(error.to_string().contains("enum Role is defined twice"));
}
