# wminspect

A powerful X11 window manager inspector and monitoring tool with a rich DSL for filtering and tracking window events.

## Project Goal

wminspect is designed to provide deep insights into X11 window manager behavior through real-time monitoring and flexible filtering capabilities. It allows developers, system administrators, and X11 enthusiasts to:

- **Monitor window events** in real-time (create, destroy, configure, map/unmap, property changes)
- **Filter windows** using a powerful Domain Specific Language (DSL)
- **Track window stacking order** and geometry changes
- **Serialize and load filtering rules** for reusable monitoring configurations
- **Highlight changes** across events for better visibility
- **Pin specific windows** for persistent monitoring
- **Recognise windows by what they declare**: application, type and role instead of names
- **Ask a decision model**, on this machine or hosted, where declarations are not enough
- **Record, replay and correct** sessions to find out why a rule decided as it did

## Installation

### Prerequisites

- Rust 1.91 or later
- An X11 session to inspect. No X11 development libraries are needed: the X11
  protocol code is pure Rust.
- `Xvfb` and `openbox`, only for the integration tests (they are skipped when missing)

### Building from Source

```bash
git clone https://github.com/your-username/wminspect.git
cd wminspect
cargo build --release
```

### Installation

```bash
cargo install --path .
# or
cargo install --git https://github.com/your-username/wminspect.git
```

## Quick Start

### Basic Usage

```bash
# List all windows once
wminspect

# Monitor window events in real-time
wminspect --monitor
# or
wminspect monitor

# Monitor with colored output
wminspect -m -c

# Show only mapped windows
wminspect --only-mapped

# Omit hidden windows (outside screen boundaries)
wminspect --omit-hidden

# Show event sequence numbers
wminspect -m -n

# Highlight differences between events
wminspect -m -d
```

### Basic Filtering

```bash
# Filter by window name
wminspect -f "name=*firefox*"

# Filter by geometry
wminspect -f "geom.width>800"

# Filter by attributes
wminspect -f "attrs.map_state=Viewable"

# Complex filtering with logical operators
wminspect -f "any(name=*browser*, all(geom.x>100, geom.width>500))"
```

### Rule Management

```bash
# Show the complete DSL grammar
wminspect --show-grammar

# Load rules from a file; can be repeated and combined with --monitor
wminspect --rules rules.rule

# Load a built-in troubleshooting preset
wminspect --preset clean-monitor

# List built-in presets
wminspect sheet builtin list

# Compile rules to JSON format
wminspect sheet --compile rules.rule compiled.json

# Compile rules to binary format
wminspect sheet --compile rules.rule compiled.bin

# Verify one sheet file
wminspect sheet verify rules.rule

# Verify all supported sheets under a directory
wminspect sheet verify ./sheets

# Emit a detailed JSON verification report
wminspect sheet verify ./sheets --json

# Look for rules that can never do anything
wminspect sheet --check rules.rule
```

Built-in presets are also stored as editable `.rule` files under [`sheets/`](sheets).

### Semantic Rules

Rules that start with `version 2;` can use the application behind a window, its declared type, recent events and the project you are working on. See [Version 2](docs/dsl.md#version-2) for the language.

```bash
# Work windows and dialogs only, recognised by what clients declare
wminspect --preset semantic-clean

# Why is a window listed, and where does each fact come from?
wminspect --preset semantic-clean --explain

# Which desktop entries are windows matched against?
wminspect apps

# Mark windows that belong to a task, with a decision service on this machine
wminspect -m --preset project-windows --project ~/src/tidepool \
    --goal "find the lost wake-up" --provider local

# Keep evidence of dialogs that vanish before they can be read
wminspect -m --preset brief-windows --provider local --trace-dir ./traces
```

No model is asked unless `--provider` names one, and a service on another machine only sees the groups given with `--allow-remote`. Without a model, everything that declarations settle still works; the rest is marked as undecided and stays visible.

```bash
# Record a session, look at it again, and try other rules on it
wminspect -m --preset semantic-clean --record session.jsonl
wminspect replay session.jsonl --explain
wminspect replay session.jsonl --rules candidate.rule --rejudge

# Correct a decision, and turn repeated corrections into a rule
wminspect teach 0x3400021 role=overlay
wminspect teach role=overlay --suggest
```

Recordings are only readable by you and leave out titles, project texts and paths unless `--record-keep` asks for them.

## Advanced Examples

### Complex Window Filtering

```bash
# Monitor all Firefox windows above a certain size
wminspect -m -f "all(name=*firefox*, geom.width>=1200, geom.height>=800)"

# Pin specific windows and filter others
wminspect -m -f "name=*terminal*: pin; attrs.map_state=Viewable: filter"

# Monitor only client windows (managed by window manager)
wminspect -m -C

# Complex rule with multiple conditions
wminspect -m -f "
    any(
        all(name=*browser*, geom.x>0, geom.y>0),
        all(attrs.override_redirect=false, geom.width>800)
    ): filter;
    name=*important*: pin
"
```

### Rule Files

Create a `monitoring.rule` file:
```
# Keep the windows of a development environment and of chat programs.
# A window has to pass every filter, so alternatives go into one rule.
any(name=*vscode*, name=*terminal*, name=*browser*,
    name=*slack*, name=*discord*, name=*signal*): filter;

# Leave out small windows
not(all(geom.width<200, geom.height<200)): filter;

# List popups first
attrs.override_redirect=true: pin;
```

Load and use:
```bash
wminspect --monitor --rules monitoring.rule
```

### Serialization Formats

```bash
# Compile to JSON (human-readable)
wminspect sheet --compile monitoring.rule rules.json

# Compile to binary (faster loading)
wminspect sheet --compile monitoring.rule rules.bin

# Load compiled rules
wminspect --rules rules.json
wminspect --rules rules.bin

# Verify compiled or source sheets
wminspect sheet verify monitoring.rule --detail
wminspect sheet verify .
```

### Built-in Troubleshooting Presets

```bash
# Load a built-in preset directly
wminspect --preset mapped-clients

# Refine a built-in preset with an extra ad-hoc filter
wminspect --preset mapped-clients --filter "geom.width>=400"

# List built-in presets
wminspect sheet builtin list

# Print one preset as raw .rule text
wminspect sheet builtin show clean-monitor

# Load the same preset through the tracked file in sheets/
wminspect --rules ./sheets/clean-monitor.rule
```

### Sheet Verification

`wminspect sheet verify <path>` validates either a single `.rule`, `.json`, or `.bin` file or every supported sheet below a directory recursively.

- Default output is a short summary plus one line per invalid file.
- `--detail` prints expanded plain-text diagnostics for each verified file.
- `--json` emits a machine-readable detailed report to stdout.
- Exit code is `0` only when every discovered supported sheet is valid. Missing paths, unsupported direct file targets, empty directories with no supported sheets, or any invalid sheet return `1`.

`wminspect sheet --check <path>...` looks for mistakes in sheets that are valid: conditions that never hold, branches that never decide, filters that no window can pass together, and questions whose answers make no difference. See [Looking for Mistakes](docs/dsl.md#looking-for-mistakes).

## Architecture Overview

wminspect consists of several key components:

- **Context**: Main application context managing X11 connections and window state
- **Filter**: DSL parser and rule engine for window filtering
- **Sheets**: Rule serialization and compilation system
- **WM Core**: X11 event handling and window management integration
- **Runtime**: Evaluates version 2 rules over facts, events and answers

For detailed architecture information, see [docs/architecture.md](docs/architecture.md).

## DSL Reference

The filtering DSL supports rich expressions for window matching. For complete grammar and examples, see [docs/dsl.md](docs/dsl.md) or run:

```bash
wminspect --show-grammar
```

## Contributing

We welcome contributions! Please see our [contribution guidelines](CONTRIBUTING.md) for details.

### Development Setup

```bash
git clone https://github.com/your-username/wminspect.git
cd wminspect
cargo build
cargo test
```

### Code Style

- Follow Rust standard formatting: `cargo fmt`
- Ensure code passes linting: `cargo clippy`
- Add tests for new functionality
- Update documentation for API changes

### Testing

```bash
# Run all tests
cargo test

# Run specific test module
cargo test filter

# Run tests with output
cargo test -- --nocapture
```

### Submitting Changes

1. Fork the repository
2. Create a feature branch: `git checkout -b feature/new-feature`
3. Make your changes with tests
4. Ensure all tests pass: `cargo test`
5. Format code: `cargo fmt`
6. Submit a pull request

### Issue Reporting

When reporting issues, please include:

- Operating system and version
- X11 window manager in use
- wminspect version
- Minimal reproduction steps
- Expected vs actual behavior

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

## Future Ideas

- Better event tracing with dynamic tracepoints
- SQL-like syntax for rules
- SystemTap-like dynamic tracing capabilities
- GUI interface for rule management
- Real-time rule injection/removal
- Support for Wayland compositors
- Rule databases with version control
