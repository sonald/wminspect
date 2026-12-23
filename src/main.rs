use clap::{Arg, Command};
use tracing::info;
use wminspect::core::output::emit;
use wminspect::core::tracing::init_tracing;
use wminspect::desktop::{DesktopEntry, DesktopIndex};
use wminspect::dsl;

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
            Arg::new("preset").long("preset").value_name("NAME")
                .help("Load a built-in troubleshooting preset before applying --filter"),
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
            Command::new("sheet")
                .about("Manage filter rule sheets")
                .long_about("Sheet management allows you to load, compile, and manage\nfilter rule collections stored in various formats.")
                .args(&[
                    Arg::new("load").long("load").value_name("SHEET_PATH")
                        .help("Load filter rules from a sheet file\n(supports .json, .bin, or .rule formats)"),
                    Arg::new("compile").long("compile").value_names(["INPUT", "OUTPUT"])
                        .help("Compile .rule file into .bin or .json format")
                        .long_help("Compile a human-readable .rule file into a binary (.bin) or JSON (.json) format\nfor faster loading and processing.")
                        .conflicts_with("load").num_args(2)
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
        return;
    }

    if let Some(sub) = matches.subcommand_matches("apps") {
        list_apps(sub.get_flag("json"));
        return;
    }

    let mut f = dsl::Filter::new();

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

        if let Some(vals) = sub.get_many::<String>("compile") {
            let vals: Vec<&str> = vals.map(|s| s.as_str()).collect();
            or_exit("cannot compile", dsl::Filter::compile(vals[0], vals[1]));
            return;
        }

        if let Some(val) = sub.get_one::<String>("load") {
            or_exit(val, f.load_sheet(val));
        }
    }

    if let Some(name) = matches.get_one::<String>("preset") {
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

        or_exit(
            name,
            f.extend_with(preset.rule_text, dsl::SheetFormat::Plain),
        );
    }

    if let Some(rule) = matches.get_one::<String>("filter") {
        or_exit(
            "invalid --filter",
            f.extend_with(rule, dsl::SheetFormat::Plain),
        );
    }

    #[cfg(feature = "x11")]
    {
        use std::sync::Arc;
        use wminspect::core::colorized_output::{ColorizedFormatter, OutputMode};
        use wminspect::core::types::Condition;
        use wminspect::platform::x11::{Context, XServer, monitor};

        let server = XServer::connect(None).unwrap_or_else(|err| {
            eprintln!("{err}");
            std::process::exit(1);
        });

        let mut formatter = ColorizedFormatter::new();
        if matches.get_flag("no-color") {
            formatter.set_mode(OutputMode::NoColor);
        } else if matches.get_flag("concise") {
            formatter.set_mode(OutputMode::Concise);
        } else if matches.get_flag("colored") {
            formatter.set_mode(OutputMode::Colorized);
        }

        let mut ctx = Context::new(Arc::new(server), f, formatter);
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
