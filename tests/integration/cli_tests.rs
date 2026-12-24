use crate::common::TestDisplay;
use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::fs;
use tempfile::tempdir;

#[cfg(test)]
mod cli_integration_tests {
    use super::*;

    /// The binary without any display: these commands must not need one.
    fn wminspect() -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_wminspect"));
        cmd.env_remove("DISPLAY");
        cmd
    }

    #[test]
    fn test_help_command() {
        let mut cmd = wminspect();
        cmd.arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("Usage: wminspect"));
    }

    #[test]
    fn test_version_command() {
        let mut cmd = wminspect();
        cmd.arg("--version")
            .assert()
            .success()
            .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn test_show_grammar_flag() {
        let mut cmd = wminspect();
        cmd.arg("--show-grammar")
            .assert()
            .success()
            .stdout(predicate::str::contains("grammar:"))
            .stdout(predicate::str::contains("otherwise"))
            .stdout(predicate::str::contains("app.categories"));
    }

    #[test]
    fn test_cli_flag_matrix() {
        let Some(display) = TestDisplay::start() else {
            return;
        };
        let flags = vec![
            "--only-mapped",
            "--colored",
            "--omit-hidden",
            "--no-override-redirect",
            "--no-special",
            "--diff",
            "--clients-only",
        ];

        // Test individual flags
        for flag in &flags {
            let mut cmd = display.wminspect();
            cmd.arg(flag).assert().success();
        }

        // Test combination of flags
        let mut cmd = display.wminspect();
        cmd.args(["--only-mapped", "--colored", "--omit-hidden"])
            .assert()
            .success();
    }

    #[test]
    fn test_filter_flag() {
        let Some(display) = TestDisplay::start() else {
            return;
        };
        let mut cmd = display.wminspect();
        cmd.args(["--filter", "name = test"]).assert().success();
    }

    #[test]
    fn test_monitor_flag() {
        let Some(display) = TestDisplay::start() else {
            return;
        };
        let mut cmd = display.wminspect();
        cmd.env("WMINSPECT_MONITOR_ONCE", "1")
            .arg("--monitor")
            .assert()
            .success();
    }

    #[test]
    fn test_monitor_subcommand() {
        let Some(display) = TestDisplay::start() else {
            return;
        };
        let mut cmd = display.wminspect();
        cmd.env("WMINSPECT_MONITOR_ONCE", "1")
            .arg("monitor")
            .assert()
            .success();
    }

    #[test]
    fn test_sheet_compile_subcommand() {
        let temp_dir = tempdir().unwrap();
        let rule_file = temp_dir.path().join("test.rule");
        let json_file = temp_dir.path().join("test.json");

        // Create a test rule file
        fs::write(&rule_file, "name = test: pin").unwrap();

        let mut cmd = wminspect();
        cmd.args([
            "sheet",
            "--compile",
            rule_file.to_str().unwrap(),
            json_file.to_str().unwrap(),
        ])
        .assert()
        .success();

        // Check that the JSON file was created
        assert!(json_file.exists());
    }

    #[test]
    fn test_sheet_load_subcommand() {
        let Some(display) = TestDisplay::start() else {
            return;
        };
        let temp_dir = tempdir().unwrap();
        let json_file = temp_dir.path().join("test.json");

        // Create a test JSON file
        fs::write(&json_file, r#"[{"action":"Pin","rule":"ClientsOnly"}]"#).unwrap();

        let mut cmd = display.wminspect();
        cmd.args(["sheet", "--load", json_file.to_str().unwrap()])
            .assert()
            .success();
    }

    #[test]
    fn test_sheet_verify_file_summary() {
        let temp_dir = tempdir().unwrap();
        let rule_file = temp_dir.path().join("valid.rule");
        fs::write(&rule_file, "name = test: pin").unwrap();

        let mut cmd = wminspect();
        cmd.args(["sheet", "verify", rule_file.to_str().unwrap()])
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "verified 1 sheet(s): 1 valid, 0 invalid",
            ))
            .stdout(predicate::str::contains("0:").not());
    }

    #[test]
    fn test_sheet_verify_file_detail() {
        let temp_dir = tempdir().unwrap();
        let rule_file = temp_dir.path().join("valid.rule");
        fs::write(&rule_file, "name = test: pin").unwrap();

        let mut cmd = wminspect();
        cmd.args(["sheet", "verify", rule_file.to_str().unwrap(), "--detail"])
            .assert()
            .success()
            .stdout(predicate::str::contains("rule_count: 1"))
            .stdout(predicate::str::contains("pin_rule_count: 1"));
    }

    #[test]
    fn test_sheet_verify_file_json() {
        let temp_dir = tempdir().unwrap();
        let rule_file = temp_dir.path().join("valid.rule");
        fs::write(&rule_file, "name = test: pin").unwrap();

        let output = wminspect()
            .args(["sheet", "verify", rule_file.to_str().unwrap(), "--json"])
            .output()
            .unwrap();

        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        let json: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(json["sheets_found"], 1);
        assert_eq!(json["all_valid"], true);
        assert_eq!(json["files"][0]["format"], "rule");
    }

    #[test]
    fn test_sheet_builtin_list() {
        wminspect()
            .args(["sheet", "builtin", "list"])
            .assert()
            .success()
            .stdout(predicate::str::contains("mapped-clients"))
            .stdout(predicate::str::contains("clean-monitor"))
            .stdout(predicate::str::contains("hidden-or-unviewable"));
    }

    #[test]
    fn test_sheet_builtin_show() {
        wminspect()
            .args(["sheet", "builtin", "show", "clean-monitor"])
            .assert()
            .success()
            .stdout(predicate::str::contains("clients: filter;"))
            .stdout(predicate::str::contains("name=*notification*"));
    }

    #[test]
    fn test_sheet_builtin_show_invalid_name() {
        wminspect()
            .args(["sheet", "builtin", "show", "does-not-exist"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("unknown built-in preset"))
            .stderr(predicate::str::contains("mapped-clients"));
    }

    #[test]
    fn test_sheet_verify_directory_recursive_mixed_results() {
        let temp_dir = tempdir().unwrap();
        let nested = temp_dir.path().join("nested");
        fs::create_dir_all(&nested).unwrap();

        let valid_rule = temp_dir.path().join("valid.rule");
        fs::write(&valid_rule, "name = ok: pin").unwrap();

        let valid_bin = nested.join("valid.bin");
        let compiled = serde_json::from_str::<Vec<wminspect::dsl::filter::FilterItem>>(
            r#"[{"action":"Pin","rule":"ClientsOnly"}]"#,
        )
        .unwrap();
        fs::write(&valid_bin, bincode::serialize(&compiled).unwrap()).unwrap();

        let invalid_rule = nested.join("invalid.rule");
        fs::write(&invalid_rule, "attrs.map_state = broken").unwrap();

        let mut cmd = wminspect();
        cmd.args(["sheet", "verify", temp_dir.path().to_str().unwrap()])
            .assert()
            .failure()
            .stdout(predicate::str::contains(
                "verified 3 sheet(s): 2 valid, 1 invalid",
            ))
            .stdout(predicate::str::contains("invalid"));
    }

    #[test]
    fn test_sheet_verify_missing_path() {
        let mut cmd = wminspect();
        cmd.args(["sheet", "verify", "./does-not-exist"])
            .assert()
            .failure()
            .stdout(predicate::str::contains("target does not exist"));
    }

    #[test]
    fn test_sheet_verify_unsupported_file() {
        let temp_dir = tempdir().unwrap();
        let path = temp_dir.path().join("unsupported.txt");
        fs::write(&path, "name = test").unwrap();

        let mut cmd = wminspect();
        cmd.args(["sheet", "verify", path.to_str().unwrap()])
            .assert()
            .failure()
            .stdout(predicate::str::contains("unsupported sheet format"));
    }

    #[test]
    fn test_sheet_commands_do_not_require_display() {
        let temp_dir = tempdir().unwrap();
        let rule_file = temp_dir.path().join("valid.rule");
        let json_file = temp_dir.path().join("valid.json");
        fs::write(&rule_file, "name = test: pin").unwrap();

        wminspect()
            .args([
                "sheet",
                "--compile",
                rule_file.to_str().unwrap(),
                json_file.to_str().unwrap(),
            ])
            .assert()
            .success();

        wminspect()
            .args(["sheet", "verify", rule_file.to_str().unwrap()])
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "verified 1 sheet(s): 1 valid, 0 invalid",
            ));
    }

    #[test]
    fn test_builtin_sheet_directory_verifies_cleanly() {
        wminspect()
            .args(["sheet", "verify", "./sheets"])
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "verified 10 sheet(s): 10 valid, 0 invalid",
            ));
    }

    #[test]
    fn test_preset_flag_can_be_combined_with_filter() {
        let Some(display) = TestDisplay::start() else {
            return;
        };
        display
            .wminspect()
            .args(["--preset", "mapped-clients", "--filter", "geom.width>=400"])
            .assert()
            .success();
    }

    #[test]
    fn test_preset_flag_invalid_name() {
        wminspect()
            .args(["--preset", "does-not-exist"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("unknown built-in preset"))
            .stderr(predicate::str::contains("mapped-clients"));
    }

    #[test]
    fn test_invalid_filter_expression() {
        // Not a crash, and not a silent listing of every window either.
        wminspect()
            .args(["--filter", "invalid syntax here"])
            .assert()
            .code(2)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains("invalid --filter"));
    }

    #[test]
    fn test_unusable_sheets_fail() {
        let dir = tempdir().unwrap();
        let bad = dir.path().join("bad.rule");
        fs::write(&bad, "geom.depth = 1").unwrap();
        let out = dir.path().join("out.json");

        wminspect()
            .args(["sheet", "--load", "./no-such.rule"])
            .assert()
            .code(2)
            .stderr(predicate::str::contains("no-such.rule"));
        wminspect()
            .args(["sheet", "--compile"])
            .args([&bad, &out])
            .assert()
            .code(2)
            .stderr(predicate::str::contains("wrong geometry token"));
        assert!(!out.exists());
    }

    /// The exit code of `sheet --check`, and what it prints.
    fn check(args: &[&str]) -> (Option<i32>, String) {
        let output = wminspect().args(["sheet", "--check"]).args(args).output();
        let output = output.unwrap();
        let text = [output.stdout, output.stderr].concat();
        (output.status.code(), String::from_utf8(text).unwrap())
    }

    #[test]
    fn test_mistakes_in_sheets_are_found() {
        let dir = tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let path = dir.path().join(name);
            fs::write(&path, text).unwrap();
            path.to_str().unwrap().to_string()
        };
        let small = file("small.rule", "version 2;\ngeom.width<100: filter;\n");
        let large = file("large.rule", "version 2;\n\ngeom.width>100: filter;\n");
        let never = file("never.rule", "version 2;\n  not(clients=clients): pin;\n");
        let clean = (Some(0), "no problems found\n".to_string());
        assert_eq!(check(&[&small]), clean);
        assert_eq!(check(&[&large]), clean);
        let text = "line 2:3: `not(clients=clients)` never holds\n";
        assert_eq!(check(&[&never]), (Some(1), text.to_string()));
        // Together they are used together. Which line it is says little without the file.
        let text = "`geom.width<100` and `geom.width>100` never hold together, \
                    so every window is dropped or marked as undecided\n";
        assert_eq!(check(&[&small, &large]), (Some(1), text.to_string()));

        let (code, text) = check(&[&file("bad.rule", "version 2;\nwidth>1: pin;\n")]);
        assert_eq!(code, Some(2));
        assert!(text.contains("line 2:1: "), "{text}");
        let (code, text) = check(&["./no-such.rule"]);
        assert_eq!(code, Some(2));
        assert!(text.contains("no-such.rule"), "{text}");
    }

    #[test]
    fn test_builtin_sheets_have_no_mistakes() {
        for file in fs::read_dir("./sheets").unwrap() {
            let file = file.unwrap().path();
            let (code, text) = check(&[file.to_str().unwrap()]);
            assert_eq!(code, Some(0), "{file:?}: {text}");
            assert!(text.starts_with("no problems found\n"), "{file:?}: {text}");
        }
    }

    #[test]
    fn test_what_being_asked_gives_away_is_a_mistake_if_it_is_not_allowed() {
        let sheet = "./sheets/project-windows.rule";
        let given_away = "whether the model is asked about purpose, related and role";
        let (code, text) = check(&[sheet]);
        assert_eq!(code, Some(0));
        let note = format!("note: with --allow-remote basic,title, {given_away}");
        assert!(text.contains(&note), "{text}");
        let (code, text) = check(&[sheet, "--allow-remote", "basic,title"]);
        assert_eq!(code, Some(1));
        assert!(text.starts_with(given_away), "{text}");
        let everything = [sheet, "--allow-remote", "basic,title,project"];
        let clean = (Some(0), "no problems found\n".to_string());
        assert_eq!(check(&everything), clean);
        let (code, text) = check(&[sheet, "--allow-remote", "basic,local"]);
        assert_eq!(code, Some(2));
        assert!(text.contains("never leaves the machine"), "{text}");
    }

    #[test]
    fn test_complex_filter_expression() {
        let Some(display) = TestDisplay::start() else {
            return;
        };
        let mut cmd = display.wminspect();
        cmd.args([
            "--filter",
            "any(name = test*, all(geom.width > 400, geom.height > 300)): pin",
        ])
        .assert()
        .success();
    }
}

#[test]
fn apps_lists_the_index_and_reports_unusable_files() {
    let home = tempfile::tempdir().unwrap();
    let applications = home.path().join("applications");
    fs::create_dir(&applications).unwrap();
    let entry = |body: &str| format!("[Desktop Entry]\n{body}\n");
    fs::write(
        applications.join("org.example.Editor.desktop"),
        entry("Type=Application\nName=Editor\nName[de]=Bearbeiter\nStartupWMClass=editor\nCategories=Utility;TextEditor;"),
    )
    .unwrap();
    fs::write(applications.join("broken.desktop"), entry("Name=No type")).unwrap();

    let apps = |args: &[&str]| {
        Command::cargo_bin("wminspect")
            .unwrap()
            .env("XDG_DATA_HOME", home.path())
            .env("XDG_DATA_DIRS", "/nonexistent")
            .env("LC_ALL", "de_DE.UTF-8")
            .env_remove("LANGUAGE")
            .arg("apps")
            .args(args)
            .assert()
            .success()
    };
    apps(&[])
        .stdout(predicate::str::contains(
            "org.example.Editor.desktop\teditor\tUtility;TextEditor\n",
        ))
        .stdout(predicate::str::contains(
            "1 applications, 1 with StartupWMClass, 1 with categories",
        ))
        .stderr(predicate::str::contains("broken.desktop: no Type key"));
    let output = apps(&["--json"]).get_output().stdout.clone();
    let report: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(report["entries"][0]["name"], "Bearbeiter");
    assert_eq!(report["problems"].as_array().unwrap().len(), 1);
}
