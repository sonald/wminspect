# Domain Specific Language (DSL) Reference

## Overview

The wminspect DSL provides a powerful and flexible way to define window filtering rules. It supports complex logical expressions, wildcard matching, and various window properties for precise window management.

There are two versions of the language. Rules without a version line are version 1, which judges windows by title, geometry and attributes and is described first. Rules that start with `version 2;` can also use what clients declare about themselves, desktop entries, recent events, and questions to a decision model. See [Version 2](#version-2). Sheets of both versions can be used together.

## Formal Grammar (EBNF)

This is version 1.

```ebnf
(* Top-level rule definition *)
rules ::= rule (';' rule)*

(* Individual rule with optional action *)
rule ::= condition (':' action)?

(* Condition expressions *)
condition ::= logical_expr | predicate_expr | 'clients'

(* Logical expressions *)
logical_expr ::= 'any' '(' condition (',' condition)* ')'
               | 'all' '(' condition (',' condition)* ')'  
               | 'not' '(' condition ')'

(* Predicate expressions *)
predicate_expr ::= predicate operator value

(* Predicates *)
predicate ::= 'id' | 'name' | attribute_predicate | geometry_predicate

(* Attribute predicates *)
attribute_predicate ::= 'attrs' '.' ('map_state' | 'override_redirect')

(* Geometry predicates *)
geometry_predicate ::= 'geom' '.' ('x' | 'y' | 'width' | 'height')

(* Operators *)
operator ::= '=' | '<>' | '>' | '<' | '>=' | '<='

(* Values *)
value ::= string_literal | number | boolean | map_state_value

(* Map state values *)
map_state_value ::= 'Viewable' | 'Unmapped' | 'Unviewable'

(* Actions *)
action ::= 'filter' | 'pin'

(* Literals *)
string_literal ::= STRING_TOKEN | QUOTED_STRING
number ::= INTEGER
boolean ::= 'true' | 'false' | '0' | '1'
```

## Predicates

### Window Identification

| Predicate | Type | Description | Example |
|-----------|------|-------------|---------|
| `id` | Window ID | Matches window ID (hex or decimal) | `id=0x1000001` |
| `name` | String | Matches window name/title | `name=*firefox*` |

### Window Attributes

| Predicate | Type | Description | Example |
|-----------|------|-------------|---------|
| `attrs.map_state` | MapState | Window visibility state | `attrs.map_state=Viewable` |
| `attrs.override_redirect` | Boolean | Override redirect attribute | `attrs.override_redirect=true` |

### Window Geometry

| Predicate | Type | Description | Example |
|-----------|------|-------------|---------|
| `geom.x` | Integer | X coordinate | `geom.x>100` |
| `geom.y` | Integer | Y coordinate | `geom.y<500` |
| `geom.width` | Integer | Window width | `geom.width>=800` |
| `geom.height` | Integer | Window height | `geom.height<=600` |

### Special Predicates

| Predicate | Description | Example |
|-----------|-------------|---------|
| `clients` | Matches only WM-managed client windows | `clients` |

A window is listed when it passes every `filter` rule. Several `filter` rules narrow the list; put alternatives into one rule with `any(...)`.

## Operators

### Comparison Operators

| Operator | Description | Applicable To |
|----------|-------------|---------------|
| `=` | Equals | All types |
| `<>` | Not equals | All types |
| `>` | Greater than | Numeric values |
| `<` | Less than | Numeric values |
| `>=` | Greater than or equal | Numeric values |
| `<=` | Less than or equal | Numeric values |

### Logical Operators

| Operator | Description | Example |
|----------|-------------|---------|
| `any()` | Logical OR | `any(name=*term*, name=*bash*)` |
| `all()` | Logical AND | `all(geom.width>800, geom.height>600)` |
| `not()` | Logical NOT | `not(attrs.override_redirect=true)` |

## Actions

| Action | Description | Example |
|--------|-------------|---------|
| `filter` | Keep only windows that match (default) | `name=*browser*: filter` |
| `pin` | List matching windows first; filters still apply to them | `name=*important*: pin` |

## Operator Precedence

1. **Parentheses** - Highest precedence
2. **Logical NOT** (`not()`)
3. **Logical AND** (`all()`)
4. **Logical OR** (`any()`) - Lowest precedence

## Examples

### Basic Filtering

```
# Filter by window name
name=*firefox*

# Filter by geometry
geom.width>800

# Filter by attributes
attrs.map_state=Viewable
```

### Wildcard Matching

```
# Simple wildcard
name=*browser*

# Multiple wildcards
name=*fire*fox*

# Question mark for single character
id=0x10000??

# Mixed patterns
name=term*al?
```

### Logical Expressions

```
# OR condition
any(name=*firefox*, name=*chrome*, name=*browser*)

# AND condition
all(geom.width>800, geom.height>600, attrs.map_state=Viewable)

# NOT condition
not(attrs.override_redirect=true)

# Nested conditions
any(
    all(name=*browser*, geom.width>1000),
    all(name=*terminal*, geom.height>400)
)
```

### Actions

```
# Pin specific windows
name=*important*: pin;

# Filter and pin in one rule
attrs.map_state=Viewable: filter;
name=*dialog*: pin;

# Complex rule with actions
any(
    all(name=*dev*, geom.width>1200),
    name=*terminal*
): filter;
```

### Complete Rule Examples

```
# Development environment monitoring
any(name=*vscode*, name=*terminal*, name=*browser*): filter;
attrs.override_redirect=true: pin;

# Large window filtering
all(geom.width>1000, geom.height>800): filter;

# Exclude small or hidden windows
not(any(
    all(geom.width<100, geom.height<100),
    geom.x<0,
    geom.y<0
)): filter;
```

## Serialization Formats

### 1. Plain Text Rules (`.rule`)

Human-readable format for writing and editing rules:

```
# comments are supported
name=*browser*: filter;
attrs.map_state=Viewable: pin;
```

### 2. JSON Format (`.json`)

Structured format for programmatic access:

```json
[
  {
    "action": "FilterOut",
    "rule": {
      "Single": {
        "pred": { "Name": null },
        "op": "Eq",
        "matcher": { "Wildcard": "*browser*" }
      }
    }
  }
]
```

### 3. Binary Format (`.bin`)

Optimized binary format for fast loading:

```
Binary serialized using bincode crate
```

## CLI Usage

### Rule Compilation

```bash
# Compile plain text rules to JSON
wminspect sheet --compile rules.rule compiled.json

# Compile plain text rules to binary
wminspect sheet --compile rules.rule compiled.bin

# Compile with error handling
wminspect sheet --compile complex.rule output.json 2>errors.log
```

### Rule Loading

```bash
# Load a built-in preset by name
wminspect --preset clean-monitor

# Load rules in any of the three formats; can be repeated
wminspect --rules rules.rule
wminspect --rules compiled.json --rules compiled.bin

# Load rules and start monitoring
wminspect --monitor --rules rules.rule

# The older spelling of --rules
wminspect sheet --load rules.rule
```

### Built-in Presets

```bash
# List built-in troubleshooting presets
wminspect sheet builtin list

# Show the raw .rule text for one built-in preset
wminspect sheet builtin show clean-monitor

# Start from a preset and further narrow it with an ad-hoc filter
wminspect --preset mapped-clients --filter "geom.width>=400"

# The same presets are also tracked as editable files in ./sheets
wminspect --rules ./sheets/special-windows.rule
```

### Rule Validation

```bash
# Verify a single sheet file
wminspect sheet verify test.rule

# Verify all supported sheets under a directory recursively
wminspect sheet verify ./rules

# Show detailed plain-text diagnostics
wminspect sheet verify complex.rule --detail

# Emit a detailed JSON report
wminspect sheet verify ./rules --json
```

`sheet verify` supports `.rule`, `.json`, and `.bin` sheets. It exits with `0` only when every discovered supported sheet is valid. It exits with `1` if any sheet is invalid, the path is missing, a direct file target has an unsupported extension, or a directory contains no supported sheet files.

A valid sheet can still have rules that never do anything. See [Looking for Mistakes](#looking-for-mistakes).

## Advanced Features

### String Literals

```
# Simple strings
name=firefox

# Quoted strings with spaces
name='Firefox Browser'
name="Terminal Emulator"

# Escaped characters in quotes
name="Name with \"quotes\""
```

### Numeric Values

```
# Decimal integers
geom.width>800

# Hexadecimal (for IDs)
id=0x1000001

# Negative values
geom.x>-100
```

### Case Sensitivity

- String comparisons are case-sensitive
- Keywords (`any`, `all`, `not`, `filter`, `pin`) are case-insensitive
- Attribute values (`Viewable`, `true`, `false`) are case-insensitive

### Error Handling

Common parsing errors and solutions:

```
# There is no such operator
name~=browser
# Use a pattern: name=*browser*

# Not an error, but not what was meant: without a colon this looks for the title "browser filter"
name=browser filter
# Write the action after a colon: name=browser: filter

# A quoted value that is not closed is reported
name="browser
```

Rules that cannot be used end the program with exit status 2, with the reason on standard error.

## Performance Considerations

- **Compilation**: Binary format loads ~10x faster than JSON
- **Wildcards**: Simple wildcards (`*text*`) are faster than complex patterns
- **Nesting**: Deeply nested logical expressions may impact performance
- **Caching**: Compiled rules are cached for subsequent uses

## Version 2

```
version 2;
all(
    attrs.map_state=Viewable,
    any(has(app.categories, "TextEditor"),
        has(app.categories, "WebBrowser"))
): filter;
```

What is different from version 1:

- Text is written in quotes and keeps its case. `*` and `?` are wildcards; `\*`, `\?`, `\"` and `\\` stand for the characters themselves.
- The title is `window.title`, the id `window.id`.
- A value can be unknown, for instance because a client does not say what its window is. The reason is kept, and an unknown is never taken for "no". See [Unknown values](#unknown-values).
- `sheet verify` finds unknown names, wrong types, circular definitions and missing options without a display or a model.
- `--no-special` does not go with version 2 rules, because it would drop windows by a guess before the rules see them. Use `wm.type` instead.

### Grammar

```ebnf
source    ::= 'version' '2' ';' item*
item      ::= enum | decision | rule | block

enum      ::= 'enum' NAME '{' NAME (',' NAME)* '}'
decision  ::= 'decision' NAME ':' type ('requires' path (',' path)*)?
              ( '=' question ';' | '{' branch* ('otherwise' question ';')? '}' )
type      ::= 'Bool' | 'Score' | NAME
branch    ::= 'when' condition '=>' value ';'
question  ::= 'choose' '(' TEXT ',' inputs ',' options ')'
            | ('decide' | 'score') '(' TEXT ',' inputs ')'
inputs    ::= 'inputs' '=' '[' path (',' path)* ']'
options   ::= 'options' '=' ( NAME | '[' NAME (',' NAME)* ']' )

rule      ::= condition (':' action)? ';'
            | 'rule' NAME? '{' 'match' condition ';'
                               ('on_unknown' ('show' | 'hide') ';')?
                               ('action' action ';')? '}'
condition ::= ('all' | 'any') '(' condition (',' condition)* ')'
            | 'not' '(' condition ')'
            | 'has' '(' path ',' TEXT ')'
            | path (('=' | '<>' | '<' | '<=' | '>' | '>=') value)?
value     ::= TEXT | NUMBER | DURATION | 'true' | 'false' | path
path      ::= NAME ('.' NAME ('(' value? ')')?)*

block     ::= 'on' event '{' statement* '}'
event     ::= 'create' | 'map' | 'unmap' | 'configure' | 'title_changed'
            | 'property_changed' | 'active_window_changed' | 'destroy'
statement ::= 'let' NAME '=' (path | question) ';'
            | 'when' condition '{' statement* '}'
            | action ';'
action    ::= 'filter'
            | ('pin' | 'highlight') ('(' path ')')?
            | 'capture' '(' 'before' '=' DURATION ',' 'after' '=' DURATION ')'
            | 'save_trace' ('(' ')')?
```

Durations are written `300ms`, `2s` or `1m`. Comments start with `#`.

### Fields

`wminspect --explain` shows every field of every window with its source, or the reason why it is missing.

| Field | Type | Meaning |
|---|---|---|
| `window.title`, `window.id` | text, id | As in version 1 |
| `window.mentions_project` | yes/no | Whether the title contains the project's name or one of its aliases as a word, in upper or lower case |
| `window.kind` | `client`, `frame`, `unmanaged` | Frames are only listed with `--include-frames` |
| `window.frame` | id | The window manager's frame around a client |
| `geom.x`, `geom.y`, `geom.width`, `geom.height` | number | Position on the screen, and size |
| `attrs.map_state` | `Unmapped`, `Viewable`, `Unviewable` | |
| `attrs.override_redirect` | yes/no | |
| `attrs.input_only` | yes/no | A window that takes input and can show nothing, such as the borders KWin puts around frames |
| `wm.instance`, `wm.class` | text | The two parts of `WM_CLASS` |
| `wm.type` | `NORMAL`, `DIALOG`, `DOCK`, ... | The window type without `_NET_WM_WINDOW_TYPE_`; what EWMH prescribes when a client does not say |
| `wm.type_source` | `explicit`, `inferred` | Whether the client said so |
| `wm.types`, `wm.state` | set | All declared types; states such as `HIDDEN` |
| `wm.modal`, `wm.managed` | yes/no | `clients` is another name for `wm.managed` |
| `wm.transient_for` | id | The window a dialog belongs to |
| `wm.size_hints` | text | Limits a client puts on its size: `min 80x24, step 8x16` |
| `wm.gtk_id`, `wm.kde_file` | text | Application ids declared for GTK and KDE |
| `wm.pid`, `wm.host` | number, text | May be wrong for remote clients and containers |
| `app.status` | `matched`, `ambiguous`, `unresolved`, `entry_missing`, `not_applicable` | How the search for a desktop entry ended. An entry that menus do not show gives way to one of the same class that they do |
| `app.id`, `app.name`, `app.generic_name`, `app.comment`, `app.icon`, `app.path` | text | From the desktop entry |
| `app.categories`, `app.keywords` | set | From the desktop entry |
| `app.source`, `app.observed`, `app.alternatives` | text, text, set | What matched, and which other entries would have |
| `session.mapped_for` | duration | Since the window appeared; unknown when wminspect did not see that |
| `session.observed_for` | duration | Since wminspect first saw the window |
| `session.active.id`, `session.active.title`, `session.active.app` | id, text, text | The active window |
| `session.previous_active.id`, `session.previous_active.title`, `session.previous_active.app` | id, text, text | The one before, as it was when it lost the focus |
| `session.user_time_hint` | duration | How long before it became active the active window last saw input, as its client claims |
| `context.project.name`, `context.project.goal` | text | From `--project`, `--goal` or `--context` |
| `context.project.aliases`, `context.project.topics` | set | From `--context` |
| `binding.project` | text | From `--bind` |

Sets are tested with `has(app.categories, "WebBrowser")`, which compares whole entries. Fields with yes or no can stand alone: `wm.modal: pin;`.

### Decisions

A decision gives a name to something worth knowing about a window. Its branches are tried in order, and the first one that holds decides. If none does, `otherwise` asks a model.

```
version 2;
enum Role { application, dialog, notification, other }

decision role: Role {
    when wm.type=DIALOG => dialog;
    when wm.type=NOTIFICATION => notification;
    when all(wm.type=NORMAL, wm.type_source=explicit) => application;
    otherwise choose("What role does this window play on the desktop?",
        inputs=[window.title, wm.class, app.categories],
        options=Role);
}

rule ordinary { match role=application; on_unknown show; action filter; }
```

- `choose` picks one of the options, `decide` answers yes or no (type `Bool`), and `score` gives a number from 0 to 1 (type `Score`).
- `inputs` lists all that a model gets to see. Decisions can be inputs of other decisions.
- `requires context.project` makes the result unknown, without a question, as long as no project is given.
- A question is only put when a rule cannot be settled without the answer: not for a window that a filter has already dropped, nor for a decision that no rule uses, nor when the rule stays undecided whatever the answer is. Questions are put one after the other, in the order in which the conditions are written.
- An answer is reused while the inputs stay the same. Moving a window changes nothing for a decision that does not read its position.

Models are off unless `--provider` chooses one, and rules cannot turn them on. Without a model the branches still work, and the rest stays unknown.

### Unknown values

Something without a value is one of two things:

- **It is not there.** The client does not set `wm.class`, or the window is not bound to a project. That much is certain: a comparison with it does not hold, and neither does its opposite.
- **There is no telling.** A property is malformed, the window was gone before it could be read, nobody has seen which window was active before, or a question is open, has failed or was declined. The comparison may hold or not.

A condition about either is unknown. `not(x)` of an unknown is unknown, `all(...)` is false as soon as one part is false, and `any(...)` is true as soon as one part is true.

A decision keeps every value it can still have:

1. The first branch that holds gives the last possible value. Without one it is the answer to the question, and without an answer it can be anything.
2. A branch before that may hold adds its value. One about something that is not there cannot hold and is passed over.

```
version 2;
enum Kind { work, other }
decision at_work: Bool = decide("Is this window used for work?", inputs=[window.title]);
decision kind: Kind {
    when at_work=true => work;
    when attrs.override_redirect=false => other;
}
rule only_work { match kind=work; action filter; }
```

A comparison with a decision holds if it holds for every possible value, fails if it fails for every one, and is unknown otherwise. So does a condition that names a decision more than once: `any(kind=work, kind=other)` holds for an ordinary window here whatever `at_work` is. Every rule is judged by itself, though: of two filters `kind=work` and `kind=other` one must fail, but as long as neither is known to, the window stays and is marked. If one condition has more than 1000 combinations of values to look at, each comparison in it is taken by itself. And a question without an answer is just open, even if any answer would do: `any(at_work=true, at_work=false)` is unknown until there is one.

Until the question has an answer, `kind` is `work` or `other`, so an ordinary window stays and is marked. `--explain` tells which branches may still hold and why, and in a line `otherwise ...` what keeps a question after them from having an answer:

```
at_work                failed: timeout  request 1, mock/test, asking again in 2s
kind                   unknown: may be work or other  branch 2: attrs.override_redirect=false
                         branch 1 may give work: at_work failed: timeout
```

So a filter only drops a window that is out whatever the missing facts and answers turn out to be.

| Action | The condition holds | The condition is unknown |
|---|---|---|
| `filter` | Keeps the window | Keeps it and marks it as undecided; `on_unknown hide` drops it |
| `pin` | Lists the window first while the condition holds | Nothing |
| `highlight` | Highlights the line | Nothing |
| `capture(before=2s, after=1s)`, `save_trace` | Prints the events around the moment the condition came true; `--trace-dir` also saves them | Nothing |

`save_trace` is short for `capture(before=1s, after=0s)`. Evidence covers all windows, including those the filters drop.

### Events

A block runs whenever its event happens. It sees the window as it was at that moment, even when an answer takes longer than the window lives.

```
version 2;
on destroy {
    when lifetime<300ms {
        let kind = choose("What was this short-lived window?",
            inputs=[last_snapshot, events.of(window).last(1s)],
            options=[tooltip, menu, notification, error_dialog, other]);
        when kind=error_dialog { save_trace(); }
    }
}
```

- The events are `create`, `map`, `unmap`, `configure`, `title_changed`, `property_changed`, `active_window_changed` and `destroy`.
- `window` is the window the event is about. `last_snapshot` is the same in `on destroy`; `current` and `previous` are the two windows in `on active_window_changed`. As inputs they stand for the title, class, type, state, size and application; `current.title` names a single field.
- `lifetime` is known when the creation was observed.
- `events.last(2s)` are the events of the last two seconds, of all windows. `.of(window)` and `.kind(configure)` select, and `.count()`, `.distinct_sizes()` and `.size_reversals()` give numbers to compare. The last two are unknown if the size after one of the events could not be read, and all of them if more has happened in that time than is remembered, which is 50,000 events. Rules outside of blocks can use `events.of(window)` too.
- As an input, `events.last(2s)` is a list of these events, at most the last 40. If one of them is not remembered any more, the question is told so instead.
- A `when` on such numbers acts once per burst, not once per event. It acts again once none of the events that made it hold before counts any more. With `.of(window)` every window has bursts of its own.

### Built-in Sheets

| Preset | Purpose |
|---|---|
| `semantic-clean` | Work windows and dialogs, recognised by what clients declare |
| `project-windows` | Marks windows for the work and dialogs of the project given with `--project` and `--goal`, and entertainment |
| `focus-changes` | Keeps what happened around each focus switch, for you to judge |
| `brief-windows` | Identifies windows that vanish within 300 ms |
| `resize-loops` | Finds windows whose size keeps jumping between a few values |

```bash
wminspect --preset semantic-clean --explain
wminspect -m --preset project-windows --project ~/src/tidepool --goal "find the lost wake-up" --provider local
wminspect -m --preset focus-changes --trace-dir ./traces
wminspect -m --preset brief-windows --provider local --trace-dir ./traces
```

Definitions that several sheets share word for word count once, so presets can be combined with each other and with sheets of your own.

### Asking a Model

| Option | Meaning |
|---|---|
| `--provider none` | The default: nobody is asked |
| `--provider local` | A System One service on this machine, by default at port 8093; `--provider-url` changes the address |
| `--provider jev` | The hosted service. The key comes from `TYPESAFE_API_KEY` or from `--env-file FILE` |
| `--provider mock:FILE` | Scripted answers, for tests |
| `--allow-remote basic,title,project` | What a service on another machine may see. Required for one, and nothing else is sent. Paths, process ids and host names never are |
| `--model-budget N` | How many questions a session may put, 200 by default |
| `--min-confidence P` | How likely right the answer to `choose` or `decide` has to be to count, 0.5 by default |
| `--model-profile FILE` | How good models are at which questions, by default `~/.local/share/wminspect/models.json` |
| `--trust-answers` | Take answers and scores as they are, whatever is known about the model |
| `--deadline TIME` | How long a single query waits, 10 seconds by default |

Any model can be wrong and sure of it. A wrong mark does little harm, but nobody misses a window that is not there. So an answer can always pin and highlight, but a filter only drops a window because of facts, or because of a model with a record of enough right answers to this very question. Without one the window stays and is marked, for example `[undecided ordinary: role unproven(overlay)]`; a rule with `on_unknown hide` drops it. An answer to a question that would have been another one without such an answer is no better, however good the model is at it. The answers of a script count as your own.

A question is put whether or not there is a record for it, and only if its answer can still change what the rules do. A record says what an answer is good for: where one is not enough to drop a window, wminspect goes on to the next question that might settle it.

A decision among the inputs of another question is passed on with its value, or as `undecided` if it has none, without the reason. The value can give away whatever its `requires` and its branches look at. So if the service may not see all of that, the decision is left out, whichever branch holds. In the same way `window.mentions_project` needs both `title` and `project`.

Being asked tells a service something, too. With `all(window.title="*salary*", wanted): pin;` a question about `wanted` says that the title matched, even if it contains nothing but the class of the window. Where rules, or options that leave windows out, can make a question depend on something the service may not see, wminspect says so before it asks:

```
whether the model is asked about wanted can depend on window.title, which it may not see
```

It goes by what the rules look at, so in some of them it may never come to that. The question is put all the same; whether it tells too much is for you to judge.

The numbers of two models do not mean the same, and those of one model change when it is trained again. A record therefore says what they turned out to mean. A score stands for the score people gave, so `distraction>0.5` is the same rule whoever answers; without a record it stays unknown. A confidence is the model's own word for how likely it is right, and `--min-confidence` corrects it only as far as the cases contradict it: a few answers change nothing, many can show that a model is right more or less often than it says. `--explain` shows both numbers, as in `score 0.51 taken for 0.67`. Scores never hide a window. Where a question can be put in words, as in `purpose=entertainment`, prefer that to a score.

Every listed window can raise several questions. Adding `--preset semantic-clean` keeps their number small.

Titles and desktop entries are written by other programs, and a window can claim to be anything. Do not let answers decide about anything that matters for security.

### Recording and Correcting

```bash
wminspect -m --preset semantic-clean --record session.jsonl
wminspect replay session.jsonl --explain
wminspect replay session.jsonl --rules candidate.rule --rejudge
wminspect teach 0x3400021 role=overlay
wminspect teach role=overlay --suggest
```

A recording leaves out titles, project texts and paths unless `--record-keep title,project,local` names them. In their place it has tokens, and which patterns of the rules matched, so that the same rules decide the same way when it is replayed. Replaying asks nobody and does nothing outside.

`teach` saves what a window looked like together with the right result. Once several corrections have something in common, `--suggest` shows a condition with the number of windows it gets right and wrong in other sessions, `teach role=overlay --apply 1 --to my.rule` adds it to a sheet, and `teach --undo my.rule` takes it back.

### Collecting Cases

```bash
wminspect -m --preset project-windows --project ~/src/tidepool --provider local \
    --record session.jsonl --record-keep title,project,local
wminspect teach 0x3400021 related=true --session session.jsonl
wminspect replay session.jsonl --questions > cases.jsonl
```

`replay --questions` prints every question that got an answer as one JSON object: what the model was shown and asked, in the words of the wire, what it said and how sure it was, and what is right according to `teach`. With `teach`, `unknown` says that nobody could have known, and `distraction=0.8` corrects a score. This is material to measure a model with, or to train one on; it has the titles of your windows in it.

`evals/` has datasets of a made-up desktop and of real applications on a display of their own, the scripts that record both (`desk.py`, `apps.py`), and `evals/cases.py`, which merges such files, asks which answers are right, puts the questions to a service again and compares. Keep the cases of your own desktop outside the repository, for example next to the corrections in `~/.local/share/wminspect/`.

The same cases tell what a model is good for. After changing or training a model, put the questions to it and write its record:

```bash
python3 evals/cases.py ask evals/made-up.jsonl --url http://127.0.0.1:8093/v1/systemone --model NAME
python3 evals/cases.py profile evals/made-up.jsonl ~/.local/share/wminspect/cases.jsonl \
    --out ~/.local/share/wminspect/models.json
```

A record belongs to one question in its exact words, with its options and inputs. It needs ten answers. To hide windows, a model needs so many right ones that more than one mistake in ten is unlikely, which takes 22 without a mistake or 38 with one; `--wrong` and `--certainty` change that. Cases of your own desktop count for more than made-up ones: a model can be good at the windows of `evals/` and bad at yours.

### Looking for Mistakes

```bash
wminspect sheet --check my.rule
wminspect sheet --check my.rule ./sheets/semantic-clean.rule
wminspect sheet --check my.rule --allow-remote basic,title
```

`sheet --check` goes by the rules alone, without a display or a model, and finds what is wrong with them whatever there is on the screen:

| What it finds | For example |
|---|---|
| A condition that never holds, by itself or inside the `when` around it | `all(wm.type=DOCK, wm.type=NORMAL)` |
| A branch that never decides, because it never holds or others before it do whenever it could | `when geom.width<50 => ...;` after `when geom.width<100 => ...;` |
| Filters that never hold together | `geom.width<100: filter;` and `geom.width>200: filter;` |
| A question that nothing uses, or whose answer makes no difference | `any(kind=work, kind=chat): pin;` if these are all the answers there are |
| With `--allow-remote`: a question that tells a service [more than it may see](#asking-a-model) | `all(window.title="*salary*", wanted): pin;` for one that may only see `basic` |

For these rules

```
version 2;
decision small: Bool {
    when geom.width<100 => true;
    when geom.width<50 => false;
    when geom.width>=100 => false;
}
small: filter;
all(clients, geom.width>300): filter;
```

it prints

```
line 4:5: this branch of `small` never decides: whenever `geom.width<50` holds, branch 1 does
line 8:1: `small` and `all(clients, geom.width>300)` never hold together, so every window is dropped or marked as undecided
```

The exit status is `0` if there is nothing to say about the rules, `1` if there is, and `2` if they cannot be used. Sheets that are used together have to be checked together, because each of them can be fine by itself; then there are no line numbers. Rules of version 1 are only compared with each other.

What it says is so for every window. The other way round it does not see every mistake, because it takes things to be independent of each other that are not. It does not know that a dialog in `wm.type` is one in `wm.types`, too, or that no width is below 0. What `window.title=session.active.title` says about the two is not carried over to other comparisons of either. And patterns for one text are compared in pairs: a text may well match any two of three patterns and never all of them. If it takes too long to find something out, it says so.

If an answer makes no difference, the rules come to the same whatever it is, so they can be written without the question. Only as long as something else is not known, one answer can show earlier than another what comes out.

### Sheet Files

`sheet --compile` and `sheet verify` work for both versions. JSON of version 2 has a `version` field, and binary files start with `WMI2`; files compiled from version 1 are unchanged.

## Extending the DSL

For version 1:

1. Update the grammar in `src/dsl/filter.rs`
2. Add new predicates to the `Predicate` enum
3. Implement parsing logic in `parse_cond()`
4. Update serialization support
5. Add tests and documentation

For version 2, a new field is a line in the table of `src/core/facts.rs` and the place in `src/platform/collector.rs` or `src/desktop/` that fills it. Syntax belongs in `src/dsl/v2/parser.rs`, its meaning in `check.rs`, and its evaluation in `src/runtime/`.
