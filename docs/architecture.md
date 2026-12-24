# Architecture Overview

## High-Level Component Diagram

```mermaid
graph LR
    Context -->|manages| Filter
    Context -->|interacts| Sheets
    Context -->|controls| "WM Core"
    Filter -->|parses| DSL
    Sheets -->|serialize| Rules
    "WM Core" -->|handles| Events
```

## Components

- **Context**: Serves as the core of the application, managing connections to the X11 server and tracking the state of windows. It acts as the mediator between different components.

- **Filter**: Implements the DSL for filtering windows. It processes rules and applies them to determine which windows to monitor or ignore.

- **Sheets**: Responsible for rule serialization and compilation to various formats (`.rule`, `.json`, `.bin`).

- **WM Core**: Directly interacts with the X11 server, handling window events (create, destroy, configure, map/unmap, property changes).

## Event Flow

1. **Event Reception**: Events are received from the X11 server.
2. **Context Dispatch**: The `Context` component dispatches these events to relevant subcomponents.
3. **Filtering**: Events related to windows are filtered according to the set rules using the `Filter` component.
4. **Rule Application**: Filtered events are processed further, potentially altering the window state or triggering actions.
5. **Serialization**: Rules can be saved and loaded using the `Sheets` component, allowing persistent configurations.

## Thread Model

- **Main Thread**: Responsible for starting the application and initializing components. It also handles command-line interface interactions.

- **Event Loop**: Listens for X11 events and dispatches them asynchronously to avoid blocking the main thread.

- **Worker Threads**: With version 2 rules, the collector and the questions to a model have threads of their own. One thread owns the state and receives everything over a channel.

- **Synchronization**: Mutexes and channels are utilized to synchronize access to shared data among threads, maintaining consistency across window states and filters.

## Version 2 Rules

Rules that start with `version 2;`, and options like `--explain`, run on a second path. Version 1 rules take part in it through facts about their verdict.

```mermaid
graph LR
    X11[X server] -->|notifications| Collector[platform/collector]
    Entries[desktop entries] --> Index[desktop/index]
    Collector -->|events with facts| Session[runtime/session]
    Index -->|applications| Session
    Context[project and goal] --> Session
    Session <-->|inputs, effects| Engine[runtime/engine]
    Session <-->|questions, answers| Provider[providers]
    Session --> Terminal[terminal]
    Session --> Recorder[runtime/record]
    Recorder -->|session.jsonl| Replay[runtime/replay]
    Replay <--> Engine
```

- **core/facts**: Typed fields of a window. Each value has its source and time, or a reason why it is missing.
- **desktop**: The index of desktop entries and the rules that tie a window to one of them. Conflicting evidence gives `ambiguous`, never the first match.
- **platform/collector**: One thread that turns X11 notifications into events with the facts they changed. Identity comes from the client window, not from its frame, and a reused window id starts a new generation.
- **dsl/v2**: Lexer, parser and checker. The checker resolves all names and types and works out which decision reads what.
- **runtime/engine**: A state machine without threads, clock or network. It is given events, answers and the time, and returns rows, questions and actions; that is what makes a recording replay exactly.
- **runtime/table**: What the comparisons of decisions and rules came to for each window: yes, no or open. After a change only those that read what has changed are made again, and only where one comes out differently there is more to do. Most changes end there.
- **runtime/possible**: What a decision can come to while something it depends on is not known: every value of a branch that may hold, and of what comes after it. A filter drops a window only if none of them would keep it.
- **runtime/disclosure**: Which fields decide whether a question is put. Being asked tells a service something about them, so wminspect names those it may not see.
- **runtime/checkup**, **runtime/worlds**: What is wrong with rules whatever there is on the screen, for `sheet --check`. In a world every field has a value or is not there, and every question has an answer. Rules can only tell so many worlds apart, and the search goes through these for one in which a condition holds, a branch decides, a window passes all filters, or another answer makes a difference. If there is none, that is a mistake.
- **runtime/ledger**: Which questions are under way and which answers are known. An answer only reaches a window through the question that window has now, so a late one ends up in the history.
- **runtime/profile**: What was measured about models, by name and question: what their numbers mean, and when an answer may hide a window. Recordings keep the raw answers and the records.
- **providers**: Whoever answers: a script for tests, or a decision service. They have a bounded queue and never block the engine.
- **teach**: Corrections, the conditions they suggest, and their check against other sessions.

Whatever the rules are, the following holds. The tests in `runtime/laws` try it with random rules, windows and answers:

1. What is certain stays so when more becomes known.
2. A question that is not put would have changed nothing.
3. Every question that is put can make a difference, provided that the open parts of a condition have nothing to do with each other. `any(k, not(k))` asks about `k`, although it holds with any answer.
4. The order in which answers come makes none.
5. No window is hidden because of an answer that nothing backs.
6. `semantic-clean` judges every state it can tell apart as the values it has not seen would have it.
7. One burst of events is reported once.
8. Being asked tells a model nothing it may not see, unless the user was warned.
9. An answer about a title that a window no longer has, or about a window that is gone, never shows, in whatever order things happen.
10. What `sheet --check` says never happens does not, and an answer that it says makes no difference makes none once everything else is known.

What the rules mean is also written down in Lean 4, in `formal/`, function by function as the engine works it out. This much is proven about that model, for all rules, windows and answers:

- A window that a filter hides does not meet it, whatever the missing facts are and whatever the answers should have been that nothing backs. Only a filter with `on_unknown hide` goes further, as it says. A window that is shown without a mark meets every filter, and one is only pinned, highlighted or taken as evidence if the condition for that holds.
- As long as the facts stay the same, what is certain is never taken back by later answers. Once there is nothing to ask and nothing to wait for, they change nothing at all.
- As long as nothing happens, nothing changes before the moment at which the engine has said it will look again, although clocks go on and events do not count any more.
- A condition about recent events acts once per burst: never for two events that are closer together than the time it looks back, and for at least one of those that follow each other within that time.
- A question is put four times at most, unless it is cancelled because nobody wants to know any more, and somebody does later.

`formal/compare.sh` ties the engine to the model. Both work out the same random cases and have to agree word for word, down to the next question to ask and the next moment to look again. CI checks the proofs and runs this comparison and the laws with thousands of programs.

The proofs do not cover everything:

- That the engine does what the model says is tested, not proven. The model works everything out anew each time, while the engine only repeats what a change concerns. That both come to the same is compared after each step of random programs.
- What a field holds is taken as given, and so is what comes of comparing anything but numbers.
- What is said about later answers is only proven for conditions with up to 1000 combinations of values. That they change nothing in the end is not proven for a question that has failed and is put again: what has been settled without its answer may come out differently with it.
- That nothing changes before the engine looks again is proven for rules that compare what can be compared and pass neither clocks nor numbers of events on to a question. The checker lets no others through. That is not proven either, but looked at in each of the random cases.
- The model remembers every event, the engine 50,000 at most. What becomes of numbers and questions about events that had to be dropped is only covered by tests.
- Of event blocks there is only how a condition about recent events deals with bursts.
- The laws 3, 8 and 10 are only tested. The search of `sheet --check` is compared with going through all worlds of small random programs.

## Diagrams

### Component Interaction

```plantuml
@startuml

context -> Filter : Apply rules
context -> "WM Core" : Dispatch event
context -> Sheets : Load/Serialize rules

Filter -> DSL : Parse expressions
Sheets -> Filter : Compile rules
"WM Core" -> context : Notify events

@enduml
```

