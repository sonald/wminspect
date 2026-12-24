# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

wminspect is a powerful X11 window manager inspector and monitoring tool with a rich DSL for filtering and tracking window events. It provides real-time monitoring, window filtering, rule serialization, and flexible highlighting capabilities.

**Current Version**: 0.6.0  
**Rust Edition**: 2024 (upgraded from 2021)  
**Key Recent Updates**: 
- Modernized dependencies (2025 latest versions)
- Enhanced macOS support with Apple Silicon compatibility
- Eliminated all build warnings
- Refactored filtering architecture to maintain original design philosophy

## Development Commands

### Building and Testing
```bash
# Build the project (pure Rust, no X11 development libraries needed)
cargo build

# Build release version
cargo build --release

# Run all tests
cargo test

# Run specific test module
cargo test filter
cargo test wildcard

# Run tests with output
cargo test -- --nocapture

# Run library tests only (faster, no X11 required)
cargo test --lib
```

### Code Quality
```bash
# Format code
cargo fmt

# Run clippy linter
cargo clippy

# Run benchmarks
cargo bench
```

### macOS Development Notes
- X11 access goes through `x11rb`, which speaks the protocol itself: no XCB libraries to link
- Run against XQuartz; its `DISPLAY` socket path is understood

### Running the Application
```bash
# Basic window inspection (shows ALL windows by default)
./target/debug/wminspect

# Monitor mode with colored output
./target/debug/wminspect -m -c

# Show only client windows (wmctrl compatibility)
./target/debug/wminspect -C

# Test DSL filtering (note: use :filter action for inclusion)
./target/debug/wminspect -f "name=*Chrome*:filter"

# Show DSL grammar (both versions) and the fields of version 2
./target/debug/wminspect --show-grammar

# Version 2 rules, with the reasons
./target/debug/wminspect --preset semantic-clean --explain

# Rule management
./target/debug/wminspect sheet --compile rules.rule compiled.json
./target/debug/wminspect sheet --check rules.rule
./target/debug/wminspect --rules rules.rule
```

## Architecture Overview

### Core Module Structure
```
src/
├── core/           # Shared components
│   ├── facts.rs    # Version 2: typed fields with source, time, or reason for being unknown
│   ├── types.rs    # Version 1: Window and its attributes
│   ├── wildcard.rs # Pattern matching with caching (OptimizedWildcardMatcher)
│   └── ...         # errors, global state, stack diff, output, tracing
├── dsl/            # Rule languages
│   ├── filter.rs   # Version 1: tokenizer, parser and rule engine
│   ├── v2/         # Version 2: lexer, parser, checker; grammar.ebnf
│   ├── sheets.rs   # Sheet files of both versions (plain text, JSON, binary)
│   └── presets.rs  # Built-in sheets, from sheets/*.rule
├── platform/
│   ├── x11.rs      # X11 access and the version 1 monitor
│   └── collector.rs # Version 2: notifications to events with facts
├── desktop/        # Desktop entry index, and which entry a window belongs to
├── runtime/        # Version 2: engine (no threads, clock or network), requests,
│                   # history, explanations, recording and replay, records of models,
│                   # what decisions can still be, what comparisons came to, what being
│                   # asked gives away; mistakes that show in the rules alone; laws
│                   # that hold for every program, tried with random ones
├── providers/      # Who answers questions: scripted replies, System One services
├── driver.rs       # Threads of a version 2 run
├── terminal.rs     # Output of version 2 runs
├── teach.rs        # Corrections and the rules they suggest
├── cases.rs        # Questions and answers of a recording, as cases for a dataset
└── ui/             # Future GUI components (placeholder)
```

### Key Architectural Patterns

**Event Flow**: X11 events → Context dispatch → Filter application → Rule processing → Output formatting

**Two paths**: version 1 rules run in `platform/x11.rs`; any version 2 rule, or an option like `--explain`, selects `driver.rs` and `runtime/`, where version 1 rules take part through `legacy.*` facts.

**Threading Model**: 
- Version 1: one thread, a loop over X11 events
- Version 2: the collector, the providers' workers and watchers send to one state thread over a channel; `runtime/engine.rs` itself only takes inputs and returns effects, which is what makes recordings replay exactly

**State Management**: Centralized through `GlobalState` with thread-safe `StateRef` for shared access

### DSL Architecture
The version 1 DSL is implemented as a multi-stage pipeline:
1. **Tokenization**: Input string → Token stream (`scan_tokens`)
2. **Parsing**: Tokens → Abstract Syntax Tree (`parse_rule`, `parse_cond`)
3. **Compilation**: AST → Executable filter predicates
4. **Serialization**: Rules ↔ Multiple formats (plain text, JSON, binary)

Key types:
- `Token`: Lexical tokens (operators, literals, keywords)
- `Predicate`: Window properties (name, geometry, attributes)
- `FilterItem`: Complete rule with condition and action
- `Op`: Comparison operators (=, <>, >, <, etc.)

Version 2 sources start with `version 2;`. `v2::parse` gives a `Program`, `v2::compile` checks names, types and cycles and gives a `Compiled` for the engine. Values are three-valued: an unknown keeps its reason and is never treated as false. A decision keeps every value it can still have (`runtime/possible.rs`), and only something that is certainly not there (`Reason::NotSet`) lets a branch be passed over. The meaning is written down in docs/dsl.md under "Unknown values" and "Asking a Model".

### Pattern Matching System
`OptimizedWildcardMatcher` provides:
- Wildcard pattern caching with `GLOB_CACHE`
- Direct string comparison for non-wildcard patterns
- `*` and `?` only; every other character stands for itself
- Performance optimization for repeated pattern matching

## Feature System

The codebase uses Rust features for conditional compilation:
- `x11`: Core X11 functionality (default)
- `gui`: Future GUI components
- `models`: Decision services over HTTP; off at run time unless `--provider` chooses one
- `platform-*`: Platform-specific code paths
- Default features: `["x11", "gui", "models"]`

## Testing Architecture

### Test Organization
- Unit tests: Embedded in each module with `#[cfg(test)]`
- Integration tests: `tests/` directory with CLI and X11 interaction tests
- Laws: `src/runtime/laws.rs` has what must hold of every version 2 program, tried with the random programs and worlds of `runtime/random.rs` and with every state of `semantic-clean`. `WMINSPECT_PROGRAMS=100000 cargo test --release --lib laws` tries more of them, and a failure names its seed. A change of the meaning of rules keeps these laws or changes them on purpose. `WMINSPECT_TURNS=10` goes through longer orders of events and answers
- Proofs: `formal/` has the meaning of version 2 rules in Lean (`Model.lean`, `Time.lean`), what is proven about it (`Claims.lean`) and a program that works out the cases which `src/runtime/formal.rs` writes. `formal/compare.sh` runs both and compares every word. It needs Lean, for example from elan, in the version of `formal/lean-toolchain`; `cd formal && lake build` checks the proofs alone. Whoever changes what `logic.rs`, `possible.rs`, `scene.rs`, `history.rs`, `ledger.rs` or `blocks.rs` come to, or how `engine.rs` judges a window, changes the model in the same way, and the proofs have to go through again without a step left out. The model works everything out anew each time; that the engine, which goes by the notes of `table.rs`, keeps up with it is what `random_programs_are_kept_up_to_date` in `engine.rs` is for
- Benchmarks: `benches/filter_bench.rs` for performance testing

### Key Test Patterns
- DSL parsing: Comprehensive token scanning and rule parsing tests
- Pattern matching: Wildcard and glob pattern validation
- Serialization: Round-trip testing for all supported formats
- Error handling: Validation of parsing errors and recovery

## Error Handling Strategy

The project uses a layered error handling approach:
- `WmError`: Core window manager errors
- `CoreResult<T>`: Result type for core operations
- `WmResult<T>`: Window management specific results
- Error propagation through `?` operator with context preservation

## Configuration and Rules

### Rule File Formats
1. **Plain text** (`.rule`): Human-readable with comments
2. **JSON** (`.json`): Structured for programmatic access
3. **Binary** (`.bin`): Optimized for fast loading (~10x faster than JSON)

### DSL Grammar Key Points
- Logical operators: `any()`, `all()`, `not()`
- Predicates: `name`, `geom.width`, `attrs.map_state`, `clients`
- Actions: `filter` (include) or `pin` (highlight)
- Wildcards: `*` (multi-char), `?` (single char)

## Development Workflow Notes

### Common Development Tasks
- DSL modifications require updating both parser (`filter.rs`) and grammar documentation
- Version 2 syntax changes also go into `dsl/v2/grammar.ebnf` and docs/dsl.md, which tests compare; a new field is a line in the table of `core/facts.rs`, whatever fills it, and a row in docs/dsl.md
- New built-in sheets need a file in `sheets/` and an entry in `dsl/presets.rs`
- `sheet --check` knows of every comparison which values it tells apart (`runtime/worlds.rs`): a new kind of comparison or type needs its cases there, and in the test that goes through all worlds
- What a model may get to see is settled by the checker (`InputDef::groups`, `Basis` in `dsl/v2/check.rs`), never at run time: anything new that rules can read needs its group in `Checker::note`
- No model is the standard: numbers of a model (scores, confidence) mean something only through its record (`runtime/profile.rs`, written by `evals/cases.py profile`). Built-in sheets name kinds instead of comparing scores, and nothing is tuned to the model at hand
- Answers of a model that turn out wrong go into a dataset: `evals/cases.py add`, for the made-up desktop of `evals/desk.py` into `evals/made-up.jsonl`, for real applications (`evals/apps.py`) into `evals/apps.jsonl`. Cases of a real desktop hold window titles and never go into the repository or to a hosted service
- New predicates need enum updates and parsing logic in `parse_cond()`
- Pattern matching changes should update cached glob handling
- Cross-platform testing important due to X11 dependencies

### Performance Considerations
- Rule compilation is cached for repeated use
- Binary serialization preferred for production rule loading
- Wildcard patterns are pre-compiled and cached via `GLOB_CACHE`
- Event processing uses async patterns to avoid blocking main thread

## Window Filtering Architecture - CRITICAL UNDERSTANDING

wminspect follows a **parameter-based filtering** design philosophy:

### Default Behavior (No Parameters)
- Shows **ALL** windows collected from X11 window tree (~126 windows typically)
- Similar to `xwininfo -root -tree` behavior  
- **NO automatic filtering applied**

### Parameter-Based Filtering
Only when specific parameters are provided should filtering occur:

- `-v/--only-mapped`: Filter to only mapped/viewable windows
- `-C/--clients-only`: Show only EWMH client windows (matches `wmctrl -l` output)
- `-s/--no-special`: Filter out special window types (panels, docks, desktop windows)
- `-O/--no-override-redirect`: Filter out override-redirect windows (popups, tooltips)

### CRITICAL: Never Add Default Filtering
- **DO NOT** apply `wmctrl`-like filtering by default
- **DO NOT** automatically filter small windows, generic names, etc.
- Only filter when explicitly requested via command-line parameters

This design ensures compatibility with the original wminspect philosophy of showing complete window hierarchy unless specifically filtered.

## Testing with X11 Display

When testing wminspect functionality, use `DISPLAY=:0` to access the X11 display:

```bash
# Test basic functionality
DISPLAY=:0 ./target/debug/wminspect

# Test filtering options  
DISPLAY=:0 ./target/debug/wminspect -C
DISPLAY=:0 ./target/debug/wminspect -s
DISPLAY=:0 ./target/debug/wminspect -v

# Compare with reference tools
DISPLAY=:0 wmctrl -l
DISPLAY=:0 xwininfo -root -tree
```

# Development Instructions
Do what has been asked; nothing more, nothing less.
NEVER create files unless they're absolutely necessary for achieving your goal.
ALWAYS prefer editing an existing file to creating a new one.
NEVER proactively create documentation files (*.md) or README files. Only create documentation files if explicitly requested by the User.