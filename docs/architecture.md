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
- **runtime/possible**: What a decision can come to while something it depends on is not known: every value of a branch that may hold, and of what comes after it. A filter drops a window only if none of them would keep it.
- **runtime/disclosure**: Which fields decide whether a question is put. Being asked tells a service something about them, so wminspect names those it may not see.
- **runtime/ledger**: Which questions are under way and which answers are known. An answer only reaches a window through the question that window has now, so a late one ends up in the history.
- **runtime/profile**: What was measured about models, by name and question: what their numbers mean, and when an answer may hide a window. Recordings keep the raw answers and the records.
- **providers**: Whoever answers: a script for tests, or a decision service. They have a bounded queue and never block the engine.
- **teach**: Corrections, the conditions they suggest, and their check against other sessions.

Whatever the rules are, the following holds. The tests in `runtime/laws` try it with random rules, windows and answers:

1. What is certain stays so when more becomes known.
2. A question that is not put would have changed nothing.
3. Every question that is put can make a difference.
4. The order in which answers come makes none.
5. No window is hidden because of an answer that nothing backs.
6. `semantic-clean` judges every state it can tell apart as the values it has not seen would have it.
7. One burst of events is reported once.
8. Being asked tells a model nothing it may not see, unless the user was warned.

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

