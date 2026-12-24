##  0.6.0 (2026-12-24)

#### Meaning of Version 2 Rules

*   A decision keeps every value it can still have. A branch that could not be judged was passed over, as if it did not hold, and a filter could drop a window because of a value that was not certain. Now a filter only drops a window that is out whatever turns out
*   A rule that names a decision more than once is looked at for each value the decision can have, so `any(k=a, k=b)` holds if `k` is one of the two
*   An answer to a question that would have been another one without some answer that has no record hides no window either, however many decisions lie between the two
*   What is not there is told from what nobody could read or see. A property of the wrong kind, or a window that was active before wminspect started, no longer counts as absent
*   A `when` about recent events acts once per burst. It no longer repeats itself when a number goes back and forth around its limit, and with `events.of(window)` every window has bursts of its own
*   An event that is reported a little late finds everything that counted when it happened. Some of it could be forgotten already, and numbers about recent events were too small
*   Numbers about recent events are unknown if more has happened in that time than wminspect remembers, which is 50,000 events. They used to be too small. A question about such events is told so instead of getting a list with some of them missing

#### Questions to a Model

*   A question is only put when its answer may change what the rules do. In `all(any(kind=work, kind=dialog), related)`, what decides between `work` and `dialog` is left alone
*   A decision is passed on to other questions if the model may see all that its `requires` and its branches look at, whichever branch holds. `window.mentions_project` needs both `title` and `project`. A decision without a value is passed on as `undecided`, without the reason
*   When rules can make a question depend on something the service may not see, wminspect says so before it asks: being asked tells it something, too

#### Checking Rules

*   `wminspect sheet --check` looks for mistakes that rules have whatever there is on the screen: conditions that never hold, branches that never decide, filters that no window can pass together, and questions whose answers make no difference. With `--allow-remote` it also finds questions that tell a service more than it may see

#### Explanations

*   `--explain` shows which values a decision can still have, which branches may give them, and what keeps the question after them from having an answer

#### Speed

*   What a comparison came to is kept, and rules are only looked at again where one comes out differently. With a built-in sheet and 1000 windows, a change of focus takes about 10 microseconds instead of several hundred. With 1000 rules, moving a window takes 5 instead of 90

#### Breaking Changes

*   Recordings of earlier versions are replayed with the new meaning. `replay` names the first step that turns out differently, usually a question that passed on a decision without a value, or one put before the active window had changed for the first time

##  0.5.1 (2026-12-24)

#### Bug Fixes

*   Version 2 rules that compare two times, like `session.mapped_for > session.user_time_hint`, are looked at again when one passes the other, not at the next event
*   `session.mapped_for` begins anew in every decision when a window comes back
*   A window that waits because the request budget is spent, or for a question that another one has asked meanwhile, says so at once
*   Conditions of an event block see the state of a question asked by a `let` before them
*   A late answer no longer makes an event block report the same burst of events twice
*   `events.of(previous)` is an error outside `on active_window_changed`, where there is no previous window. It used to count events without noticing new ones
*   Very small and very large numbers in rules are written so that they can be read back
*   Absurdly long durations in rules do not crash debug builds

##  0.5.0 (2026-12-24)

#### Version 2 of the Rule Language

*   Rules that start with `version 2;` can use the application behind a window, its declared type, recent events and the project at hand, name decisions of their own, and ask a model where declarations are not enough. See docs/dsl.md
*   Unknown values stay unknown, with their reason, instead of counting as "no"
*   `--explain` shows every fact with its source and why a window is kept or left out
*   New presets: `semantic-clean`, `project-windows`, `focus-changes`, `brief-windows` and `resize-loops`
*   `--project`, `--goal`, `--context` and `--bind` describe the task
*   `--provider` chooses who answers questions: a service on this machine, a hosted one, or a script. The default is nobody
*   Answers of a model hide windows only if a record in `--model-profile` backs them, or with `--trust-answers`; otherwise the window stays, marked as undecided. The record also says what the numbers of a model mean, so that limits in rules do not depend on who answers
*   `--record` and `replay` keep a session and run it again, with its own rules or with others
*   `teach` saves corrections and turns repeated ones into conditions
*   `replay --questions` gives what a model was asked and said, for a dataset; `evals/` has the first ones with the tools for them
*   `wminspect apps` lists the desktop entries windows are matched against
*   `--rules FILE` loads sheets of either version

#### Bug Fixes

*   Patterns keep their case, so `name=*Chrome*` matches again
*   `pin` works: pinned windows are listed first and stay pinned
*   `-d` highlights windows that changed, appeared or were restacked
*   The monitor notices title changes and refreshes once per burst of events
*   `--no-special` no longer takes `docker-compose.yml` in an editor for a dock
*   `-C` works without an EWMH client list
*   Quotes, comments, negative numbers and comparisons without a meaning in rules are handled or reported; some used to panic
*   `[`, `{` and `\` in patterns stand for themselves, and `?` matches one character of any script
*   A missing X server is an error message, not a panic
*   Chrome windows are matched although it installs two desktop entries: one that menus do not show gives way
*   `WM_CLASS` is read when a client leaves out the NUL at its end, as fcitx does

#### Breaking Changes

*   Rules that cannot be used end the program with status 2. They used to be ignored, which listed every window
*   Patterns are case-sensitive, as documented
*   Rust 1.91 or later is needed; the X11 development libraries are not

##  0.4.0 (2024-12-19)

#### Continuous Integration & Release

*   Added GitHub Actions build matrix for stable and beta Rust toolchains
*   Enhanced CI pipeline with improved clippy checks and test coverage
*   Added automated release binary generation using cargo zip
*   Implemented multi-platform Docker image for easy trial
*   Published to crates.io for easier distribution

#### Infrastructure Improvements

*   Enhanced documentation for installation and usage
*   Improved project structure and build configuration
*   Added comprehensive release automation

##  0.3.1 (2024-12-19)

#### Upgrading to Rust 2024 Edition

*   Updated to Rust 2024 edition
*   Upgraded clap from 2.27 to 4.x with new API
*   Updated bincode from 1.x to 2.x
*   Replaced timer crate with crossbeam-channel
*   Updated xcb-util to 0.4 with required features
*   Added serde derive feature for automatic serialization
*   Fixed various compilation issues and warnings

#### Breaking Changes

*   Command line argument handling updated to clap 4.x API
*   Serialization format may have changed due to bincode upgrade
*   Timer functionality replaced with crossbeam-channel

##  0.1.0 (2017-11-29)

#### Features

*   se/deser are complete ([1f566a55](1f566a55))
*   use a better way to represent rule ([a2aa24f7](a2aa24f7))
*   make serialization work ([24e23450](24e23450))
*   allow to dump filter grammar ([23fa6927](23fa6927))
*   add macros mod ([86db7ccc](86db7ccc))
*   use clap for command line parsing ([a09e1013](a09e1013))

#### Bug Fixes

*   clap uses Arg name to index option ([0d7263ba](0d7263ba))



