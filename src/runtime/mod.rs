//! Evaluates version 2 rules while windows come, go and change.
//!
//! [`engine::Engine`] is a state machine without threads, clocks or network: everything it
//! learns arrives as an [`Input`] with a time, everything it wants done leaves as an
//! [`Effect`]. The same inputs give the same effects, which is what makes recordings
//! worth replaying.

use std::collections::BTreeSet;
use std::fmt::{self, Display};

use serde::{Deserialize, Serialize};

use crate::core::facts::{
    EventId, EventKind, Fact, Facts, Micros, Reason, Sensitivity, Value, WindowEvent, WindowKey,
};
use crate::dsl::v2::ast::Ask;

mod blocks;
pub mod checkup;
pub mod disclosure;
pub mod engine;
pub mod explain;
#[cfg(test)]
mod formal;
pub mod history;
#[cfg(test)]
mod laws;
pub mod ledger;
pub mod legacy;
pub mod logic;
pub mod mention;
pub mod possible;
pub mod profile;
#[cfg(test)]
mod random;
pub mod record;
pub mod replay;
pub mod scene;
pub mod session;
pub mod table;
mod worlds;

pub use engine::Engine;
pub use profile::Profile;
pub use session::{News, Session};

pub type RequestId = u64;

/// What happened, from the engine's point of view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Event(WindowEvent),
    /// The snapshot is complete; from here on events are news.
    Observing,
    /// The user's project, replacing whatever was known about it.
    Context(Facts),
    /// The user ties one window to a project, or takes that back.
    Bind {
        window: WindowKey,
        project: Option<Value>,
    },
    /// The user pins one window by hand.
    Pin {
        window: WindowKey,
        on: bool,
    },
    Receipt(Completion),
    /// Time passed: some condition or limit may depend on it.
    Tick,
    /// A single query ends now, whatever is still missing.
    Deadline,
    /// Observation stops. Evidence that is still being gathered is handed over as it is.
    End,
}

/// What the engine wants to happen or to be known.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Put a question to the model provider.
    Ask(Request),
    /// Nobody waits for these any more. Requests already on their way may still finish.
    Cancel(Vec<RequestId>),
    /// A decision has a result.
    Label(Label),
    /// A window entered the view or looks different there.
    Show(Row),
    /// A window left the view.
    Hide(WindowKey),
    /// A rule or an event block did something other than change how a window is listed.
    Act(Action),
}

/// One question about one situation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: RequestId,
    /// The decision that asks.
    pub name: String,
    pub ask: Ask,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    pub inputs: Vec<Projected>,
}

/// A declared input as the model gets to see it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Projected {
    pub name: String,
    pub content: Content,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    Fact(Fact),
    Events(Vec<EventLine>),
}

/// A past event, in the few words a question needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventLine {
    /// How long before the moment in question, in milliseconds.
    pub ago_ms: u64,
    pub kind: EventKind,
    /// Which window: the one in question, the previous one, or a running number.
    pub window: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(i64, i64)>,
}

/// A provider's reply to one request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Completion {
    pub request: RequestId,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Answer(Answer),
    Failed(ProviderError),
    /// Cancelled before it was sent.
    Cancelled,
    /// Asked of a recording, which has no answer to this question.
    NotRecorded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub verdict: Verdict,
    /// Between 0 and 1, when the provider reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    /// The model that answered, when the provider says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Choice(String),
    Bool(bool),
    Score(f64),
    Abstain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderError {
    /// The queue is full.
    Overloaded,
    /// No answer in time.
    Timeout,
    /// The single query ended first.
    DeadlineExceeded,
    /// The provider could not be reached or broke off.
    Disconnected(String),
    /// The provider answered with something that was not asked for.
    Protocol(String),
    /// The provider will not serve us: credentials, quota, region.
    Refused(String),
}

impl ProviderError {
    /// Worth asking again later with the same words?
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            ProviderError::Overloaded | ProviderError::Timeout | ProviderError::Disconnected(_)
        )
    }

    pub fn code(&self) -> &'static str {
        match self {
            ProviderError::Overloaded => "overloaded",
            ProviderError::Timeout => "timeout",
            ProviderError::DeadlineExceeded => "deadline_exceeded",
            ProviderError::Disconnected(_) => "disconnected",
            ProviderError::Protocol(_) => "protocol_error",
            ProviderError::Refused(_) => "refused",
        }
    }
}

impl Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.code())?;
        match self {
            ProviderError::Disconnected(detail)
            | ProviderError::Protocol(detail)
            | ProviderError::Refused(detail) => write!(f, "({detail})"),
            _ => Ok(()),
        }
    }
}

/// Where a decision stands. Only `Ready` has a truth value; the others are unknown to
/// the logic and differ in what may still happen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready(Value),
    Unknown(Reason),
    Failed(ProviderError),
    Pending(RequestId),
    /// It could be asked, but nothing has depended on it so far.
    Idle,
}

impl State {
    pub fn is_settled(&self) -> bool {
        !matches!(self, State::Pending(_) | State::Idle)
    }
}

impl Display for State {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            State::Ready(value) => write!(f, "{value}"),
            State::Unknown(reason) => write!(f, "unknown: {reason}"),
            State::Failed(error) => write!(f, "failed: {error}"),
            State::Pending(request) => write!(f, "pending (request {request})"),
            State::Idle => f.write_str("not needed"),
        }
    }
}

/// How a result came about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// The branch with this number, counted from 1.
    Branch(usize),
    Request(RequestId),
    /// An earlier answer to the same question.
    Cache(RequestId),
    /// Settled without asking, for example because the project is missing.
    Rule,
}

/// A decision's result, attached to the event that raised the question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub event: EventId,
    pub window: Option<WindowKey>,
    pub name: String,
    pub state: State,
    pub via: Via,
    pub place: Place,
}

/// What a label is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// The window as it is now.
    View,
    /// Only the event: the window has changed or gone since. Never reaches the view.
    History,
    /// The event an event block looks at.
    Block,
}

/// Something done because a rule or an event block said so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    /// Unique within a session: the rule or statement and what set it off.
    pub id: String,
    pub event: EventId,
    pub on: EventKind,
    pub window: Option<WindowKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Value>,
    /// The window that was active before, for a change of the active window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<(WindowKey, Option<Value>)>,
    /// The condition that held.
    pub because: String,
    /// What the block found out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<(String, State)>,
    /// Declared inputs that were not available.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<String>,
    pub kind: ActionKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Highlight,
    Pin,
    Evidence(Evidence),
}

impl ActionKind {
    pub fn name(&self) -> &'static str {
        match self {
            ActionKind::Highlight => "highlight",
            ActionKind::Pin => "pin",
            ActionKind::Evidence(_) => "evidence",
        }
    }
}

/// The events of one stretch of time, before any filtering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub from: Micros,
    pub to: Micros,
    pub events: Vec<WindowEvent>,
    /// Some events of the stretch are missing.
    pub truncated: bool,
}

/// A window as the view shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub window: WindowKey,
    pub title: Fact,
    /// Position and size.
    pub geometry: Option<(i64, i64, i64, i64)>,
    pub map_state: Option<String>,
    pub override_redirect: bool,
    /// The application's id, or its status when there is no single one.
    pub app: String,
    /// Decisions that have, or are waiting for, a result.
    pub labels: Vec<(String, State)>,
    /// Kept although these rules are undecided, with the reasons.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undecided: Vec<Undecided>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlighted_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Undecided {
    pub rule: String,
    /// Whether an answer may still settle it.
    pub open: bool,
    pub causes: Vec<String>,
}

/// Limits and permissions. Rules have no say in any of this.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// `None` when no model may be asked.
    pub model: Option<ModelPolicy>,
    /// Requests this session may make.
    pub budget: u32,
    /// How long to wait for one answer.
    pub request_timeout: Micros,
    /// How long inputs must be unchanged before a question is worth asking.
    pub settle: Micros,
    pub view: ViewOptions,
}

impl Default for Config {
    fn default() -> Self {
        use crate::core::facts::SECOND;
        Self {
            model: None,
            budget: 200,
            request_timeout: 30 * SECOND,
            settle: 0,
            view: ViewOptions::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelPolicy {
    pub provider: String,
    pub model: String,
    /// Groups of fields the provider may see.
    pub allowed: BTreeSet<Sensitivity>,
    /// Choices that are right with less than this probability count as no answer. How probable
    /// that is says the record of the model or, without one, the model itself.
    pub min_confidence: f64,
    /// What is known about the models that may answer. Without a record an answer can mark
    /// a window but not hide it, and a score says nothing. `None` takes answers as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Profile>,
}

/// The command-line view options, which come before any rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewOptions {
    pub mapped_only: bool,
    pub omit_hidden: bool,
    pub clients_only: bool,
    pub no_override_redirect: bool,
    pub include_frames: bool,
}

/// Counters worth showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Stats {
    pub events: u64,
    pub requests: u64,
    pub cache_hits: u64,
    /// Answers that came after what they were about had changed.
    pub late: u64,
    pub overloaded: u64,
    pub failures: u64,
    pub cancelled: u64,
    /// The most requests that waited for an answer at one time.
    pub most_open: u64,
    /// Decisions that were worked out again.
    pub evaluations: u64,
}

/// Several names as text: `red, green or blue`.
fn in_words<T: AsRef<str>>(names: &[T], word: &str) -> String {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    match names.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, names)) => format!("{} {word} {last}", names.join(", ")),
        None => String::new(),
    }
}
