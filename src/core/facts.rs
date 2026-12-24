//! What is known about windows, where it came from, and why something is missing.
//!
//! A field is never filled with an empty string or a default to hide that it could not
//! be read. Everything downstream (rules, explanations, recordings) works on these types.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::{self, Display};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Local monotonic time in microseconds since the session started.
pub type Micros = u64;

pub const MILLISECOND: Micros = 1_000;
pub const SECOND: Micros = 1_000_000;

/// Which data a field gives away. Remote providers and recordings are allowed groups,
/// never single fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    /// Window mechanics and which application it is.
    Basic,
    /// Window titles: file names, page titles, contacts.
    Title,
    /// What the user said about their task.
    Project,
    /// Paths, host names, process ids. Never leaves the machine.
    Local,
}

impl Sensitivity {
    pub fn name(self) -> &'static str {
        match self {
            Sensitivity::Basic => "basic",
            Sensitivity::Title => "title",
            Sensitivity::Project => "project",
            Sensitivity::Local => "local",
        }
    }
}

/// Whose field it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Window,
    Session,
    Context,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    Bool,
    Int,
    Str,
    /// One of a fixed list of names.
    Sym(&'static [&'static str]),
    Set,
    /// An X11 window id.
    Id,
    Duration,
}

pub const MAP_STATES: &[&str] = &["Unmapped", "Viewable", "Unviewable"];
pub const WINDOW_KINDS: &[&str] = &["client", "frame", "unmanaged"];
/// EWMH window types, without the `_NET_WM_WINDOW_TYPE_` prefix.
pub const WINDOW_TYPES: &[&str] = &[
    "DESKTOP",
    "DOCK",
    "TOOLBAR",
    "MENU",
    "UTILITY",
    "SPLASH",
    "DIALOG",
    "DROPDOWN_MENU",
    "POPUP_MENU",
    "TOOLTIP",
    "NOTIFICATION",
    "COMBO",
    "DND",
    "NORMAL",
];
pub const TYPE_SOURCES: &[&str] = &["explicit", "inferred"];
pub const APP_STATUSES: &[&str] = &[
    "matched",
    "ambiguous",
    "unresolved",
    "entry_missing",
    "not_applicable",
];

macro_rules! fields {
    ($($variant:ident = $name:literal, $scope:ident, $ty:expr, $group:ident;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u8)]
        pub enum FieldId { $($variant,)* }

        impl FieldId {
            pub const ALL: &'static [FieldId] = &[$(FieldId::$variant,)*];

            pub fn name(self) -> &'static str {
                match self { $(FieldId::$variant => $name,)* }
            }

            pub fn scope(self) -> Scope {
                match self { $(FieldId::$variant => Scope::$scope,)* }
            }

            pub fn field_type(self) -> FieldType {
                use FieldType::*;
                match self { $(FieldId::$variant => $ty,)* }
            }

            pub fn sensitivity(self) -> Sensitivity {
                match self { $(FieldId::$variant => Sensitivity::$group,)* }
            }
        }
    };
}

fields! {
    WindowId = "window.id", Window, Id, Basic;
    WindowTitle = "window.title", Window, Str, Title;
    MentionsProject = "window.mentions_project", Window, Bool, Project;
    WindowKind = "window.kind", Window, Sym(WINDOW_KINDS), Basic;
    WindowFrame = "window.frame", Window, Id, Basic;
    GeomX = "geom.x", Window, Int, Basic;
    GeomY = "geom.y", Window, Int, Basic;
    GeomWidth = "geom.width", Window, Int, Basic;
    GeomHeight = "geom.height", Window, Int, Basic;
    MapState = "attrs.map_state", Window, Sym(MAP_STATES), Basic;
    OverrideRedirect = "attrs.override_redirect", Window, Bool, Basic;
    InputOnly = "attrs.input_only", Window, Bool, Basic;
    WmInstance = "wm.instance", Window, Str, Basic;
    WmClass = "wm.class", Window, Str, Basic;
    WmType = "wm.type", Window, Sym(WINDOW_TYPES), Basic;
    WmTypes = "wm.types", Window, Set, Basic;
    WmTypeSource = "wm.type_source", Window, Sym(TYPE_SOURCES), Basic;
    WmState = "wm.state", Window, Set, Basic;
    WmModal = "wm.modal", Window, Bool, Basic;
    WmTransientFor = "wm.transient_for", Window, Id, Basic;
    WmSizeHints = "wm.size_hints", Window, Str, Basic;
    WmGtkId = "wm.gtk_id", Window, Str, Basic;
    WmKdeFile = "wm.kde_file", Window, Str, Local;
    WmPid = "wm.pid", Window, Int, Local;
    WmHost = "wm.host", Window, Str, Local;
    WmManaged = "wm.managed", Window, Bool, Basic;
    AppStatus = "app.status", Window, Sym(APP_STATUSES), Basic;
    AppId = "app.id", Window, Str, Basic;
    AppName = "app.name", Window, Str, Basic;
    AppGenericName = "app.generic_name", Window, Str, Basic;
    AppComment = "app.comment", Window, Str, Basic;
    AppCategories = "app.categories", Window, Set, Basic;
    AppKeywords = "app.keywords", Window, Set, Basic;
    AppIcon = "app.icon", Window, Str, Basic;
    AppPath = "app.path", Window, Str, Local;
    AppSource = "app.source", Window, Str, Basic;
    AppObserved = "app.observed", Window, Str, Local;
    AppAlternatives = "app.alternatives", Window, Set, Basic;
    BindingProject = "binding.project", Window, Str, Project;
    LegacyShown = "legacy.shown", Window, Bool, Basic;
    LegacyPinned = "legacy.pinned", Window, Bool, Basic;
    MappedFor = "session.mapped_for", Window, Duration, Basic;
    ObservedFor = "session.observed_for", Window, Duration, Basic;
    ActiveId = "session.active.id", Session, Id, Basic;
    ActiveTitle = "session.active.title", Session, Str, Title;
    ActiveApp = "session.active.app", Session, Str, Basic;
    PreviousActiveId = "session.previous_active.id", Session, Id, Basic;
    PreviousActiveTitle = "session.previous_active.title", Session, Str, Title;
    PreviousActiveApp = "session.previous_active.app", Session, Str, Basic;
    UserTimeHint = "session.user_time_hint", Session, Duration, Basic;
    ProjectName = "context.project.name", Context, Str, Project;
    ProjectAliases = "context.project.aliases", Context, Set, Project;
    ProjectGoal = "context.project.goal", Context, Str, Project;
    ProjectTopics = "context.project.topics", Context, Set, Project;
}

impl FieldId {
    pub fn from_name(name: &str) -> Option<FieldId> {
        Self::ALL.iter().copied().find(|field| field.name() == name)
    }

    /// How version 1 rules judge the window. Rules cannot name these.
    pub fn is_internal(self) -> bool {
        matches!(self, FieldId::LegacyShown | FieldId::LegacyPinned)
    }

    /// Changes with every tick of the clock rather than with an event.
    pub fn is_clock(self) -> bool {
        matches!(self, FieldId::MappedFor | FieldId::ObservedFor)
    }
}

impl Display for FieldId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Serialize for FieldId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for FieldId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = Cow::<str>::deserialize(deserializer)?;
        FieldId::from_name(&name)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown field {name:?}")))
    }
}

/// A set of fields, one bit each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FieldSet(u128);

impl FieldSet {
    pub fn insert(&mut self, field: FieldId) {
        self.0 |= 1 << field as u8;
    }

    pub fn contains(self, field: FieldId) -> bool {
        self.0 & (1 << field as u8) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn intersects(self, other: FieldSet) -> bool {
        self.0 & other.0 != 0
    }

    pub fn union(self, other: FieldSet) -> FieldSet {
        FieldSet(self.0 | other.0)
    }

    pub fn intersection(self, other: FieldSet) -> FieldSet {
        FieldSet(self.0 & other.0)
    }

    pub fn iter(self) -> impl Iterator<Item = FieldId> {
        FieldId::ALL
            .iter()
            .copied()
            .filter(move |&field| self.contains(field))
    }
}

impl FromIterator<FieldId> for FieldSet {
    fn from_iter<I: IntoIterator<Item = FieldId>>(fields: I) -> Self {
        let mut set = FieldSet::default();
        for field in fields {
            set.insert(field);
        }
        set
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    Sym(String),
    Set(Vec<String>),
    Id(u32),
    Duration(Micros),
    /// A text or set left out of a recording.
    Redacted(Redaction),
}

/// Stands in for a value that a recording leaves out. The token is a keyed hash, so equal
/// values keep equal tokens within one recording and reveal nothing outside it. `tests`
/// keeps the outcome of every comparison the recorded rules make with the value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Redaction {
    pub token: String,
    /// The token of the shortened text a model gets to see, if the text is that long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tests: BTreeMap<String, bool>,
}

impl Value {
    pub fn str(text: impl Into<String>) -> Value {
        Value::Str(text.into())
    }

    pub fn sym(name: impl Into<String>) -> Value {
        Value::Sym(name.into())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(text) | Value::Sym(text) => Some(text),
            _ => None,
        }
    }
}

impl Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Bool(value) => write!(f, "{value}"),
            Value::Int(value) => write!(f, "{value}"),
            Value::Num(value) => write!(f, "{value:.2}"),
            Value::Str(text) => write!(f, "{text:?}"),
            Value::Sym(name) => f.write_str(name),
            Value::Set(items) => write!(f, "[{}]", items.join(", ")),
            Value::Id(id) => write!(f, "0x{id:x}"),
            Value::Duration(micros) => f.write_str(&format_duration(*micros)),
            Value::Redacted(redaction) => write!(f, "<redacted {}>", redaction.token),
        }
    }
}

pub fn format_duration(micros: Micros) -> String {
    if micros < SECOND {
        format!("{}ms", micros / MILLISECOND)
    } else {
        format!("{:.1}s", micros as f64 / SECOND as f64)
    }
}

/// Why there is no value.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The window or its environment does not provide it.
    NotSet,
    /// It is there but malformed.
    Unreadable(String),
    /// The window was gone before it could be read.
    SnapshotUnavailable,
    /// It happened before wminspect was watching.
    NotObserved,
    /// So much has happened that not all of it is remembered.
    TooManyEvents,
    /// The window's relation to the window manager could not be established.
    Unconfirmed,
    /// No single application was found; the status says how it went.
    App(String),
    /// A decision needs something the user has not provided.
    MissingContext(String),
    /// None of the inputs a decision declares has a value.
    NoEvidence,
    /// No branch applies and the decision has no `otherwise`.
    NoBranch,
    /// A decision can still have any of these values, and nothing will tell which.
    Ambiguous(String),
    /// A decision has no value, whatever the reason. Other questions are not told more.
    Undecided,
    /// The model declined to answer.
    Abstained,
    /// The answer is less certain than required, in percent.
    LowConfidence(u8),
    /// The model gave this answer, but how far it can be trusted is not known.
    Unproven(String),
    /// No model provider is enabled.
    ModelDisabled,
    /// The provider may not see any of the inputs.
    NotAuthorized,
    /// The request budget of this session is used up.
    BudgetExhausted,
    /// Another decision it builds on has no value; this is how that came about.
    Upstream(String),
    /// The recording leaves out the value this needs.
    Redacted,
    /// The recording holds no answer to this question.
    NotRecorded,
}

impl Reason {
    /// Nothing is unknown here: there is no such thing for this window.
    pub fn is_absence(&self) -> bool {
        match self {
            Reason::NotSet => true,
            // A decoration belongs to no application.
            Reason::App(status) => status == "not_applicable",
            _ => false,
        }
    }

    /// It was known at the time, but the recording does not tell.
    pub fn is_lost(&self) -> bool {
        matches!(self, Reason::Redacted | Reason::NotRecorded)
    }

    pub fn code(&self) -> &'static str {
        match self {
            Reason::NotSet => "not_set",
            Reason::Unreadable(_) => "unreadable",
            Reason::SnapshotUnavailable => "snapshot_unavailable",
            Reason::NotObserved => "not_observed",
            Reason::TooManyEvents => "too_many_events",
            Reason::Unconfirmed => "unconfirmed",
            Reason::App(_) => "app",
            Reason::MissingContext(_) => "missing_context",
            Reason::NoEvidence => "no_evidence",
            Reason::NoBranch => "no_branch",
            Reason::Ambiguous(_) => "ambiguous",
            Reason::Undecided => "undecided",
            Reason::Abstained => "abstained",
            Reason::LowConfidence(_) => "low_confidence",
            Reason::Unproven(_) => "unproven",
            Reason::ModelDisabled => "model_disabled",
            Reason::NotAuthorized => "not_authorized",
            Reason::BudgetExhausted => "budget_exhausted",
            Reason::Upstream(_) => "upstream",
            Reason::Redacted => "redacted",
            Reason::NotRecorded => "not_recorded",
        }
    }
}

impl Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Reason::Unreadable(detail)
            | Reason::MissingContext(detail)
            | Reason::Unproven(detail)
            | Reason::Upstream(detail) => {
                write!(f, "{}({detail})", self.code())
            }
            Reason::App(status) => write!(f, "app_{status}"),
            Reason::Ambiguous(values) => write!(f, "may be {values}"),
            Reason::LowConfidence(percent) => write!(f, "low_confidence({percent}%)"),
            _ => f.write_str(self.code()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fact {
    Known(Value),
    Missing(Reason),
}

/// A field as it was read: the value or why there is none, the property or rule that
/// supplied it, and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub fact: Fact,
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub source: Cow<'static, str>,
    pub at: Micros,
}

impl Observation {
    pub fn known(value: Value, source: impl Into<Cow<'static, str>>, at: Micros) -> Self {
        Self {
            fact: Fact::Known(value),
            source: source.into(),
            at,
        }
    }

    pub fn missing(reason: Reason, source: impl Into<Cow<'static, str>>, at: Micros) -> Self {
        Self {
            fact: Fact::Missing(reason),
            source: source.into(),
            at,
        }
    }

    pub fn value(&self) -> Option<&Value> {
        match &self.fact {
            Fact::Known(value) => Some(value),
            Fact::Missing(_) => None,
        }
    }

    /// Same content; the time of reading does not make it a different fact.
    pub fn same_as(&self, other: &Observation) -> bool {
        self.fact == other.fact && self.source == other.source
    }
}

pub type Facts = BTreeMap<FieldId, Observation>;

/// Merge `delta` into `facts` and return the fields that changed.
pub fn merge_facts(facts: &mut Facts, delta: &Facts) -> FieldSet {
    let mut changed = FieldSet::default();
    for (&field, observation) in delta {
        if facts
            .get(&field)
            .is_some_and(|old| old.same_as(observation))
        {
            continue;
        }
        facts.insert(field, observation.clone());
        changed.insert(field);
    }
    changed
}

/// One life of a window. The X server reuses ids, so the id alone does not name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WindowKey {
    pub session: u64,
    pub xid: u32,
    pub generation: u64,
}

impl Display for WindowKey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "0x{:x}#{}", self.xid, self.generation)
    }
}

pub type EventId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// Already there when observation started.
    Present,
    Create,
    Map,
    Unmap,
    Configure,
    TitleChanged,
    /// Any other property of the window.
    PropertyChanged,
    Reparent,
    Destroy,
    ActiveWindowChanged,
    /// The stacking order or the list of clients changed.
    Restack,
    /// The desktop entry index changed and with it what is known about the application.
    AppsChanged,
    /// The user works on something else, which changes what the window has to do with it.
    ContextChanged,
}

impl EventKind {
    pub const ALL: [EventKind; 13] = [
        EventKind::Present,
        EventKind::Create,
        EventKind::Map,
        EventKind::Unmap,
        EventKind::Configure,
        EventKind::TitleChanged,
        EventKind::PropertyChanged,
        EventKind::Reparent,
        EventKind::Destroy,
        EventKind::ActiveWindowChanged,
        EventKind::Restack,
        EventKind::AppsChanged,
        EventKind::ContextChanged,
    ];

    pub fn name(self) -> &'static str {
        match self {
            EventKind::Present => "present",
            EventKind::Create => "create",
            EventKind::Map => "map",
            EventKind::Unmap => "unmap",
            EventKind::Configure => "configure",
            EventKind::TitleChanged => "title_changed",
            EventKind::PropertyChanged => "property_changed",
            EventKind::Reparent => "reparent",
            EventKind::Destroy => "destroy",
            EventKind::ActiveWindowChanged => "active_window_changed",
            EventKind::Restack => "restack",
            EventKind::AppsChanged => "apps_changed",
            EventKind::ContextChanged => "context_changed",
        }
    }

    pub fn from_name(name: &str) -> Option<EventKind> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// The two orders X11 keeps apart: the raw children of the root window, and the window
/// manager's client list. Both run from bottom to top.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Stacking {
    pub tree: Vec<u32>,
    pub clients: Vec<u32>,
    /// Property or search that supplied `clients`.
    pub clients_source: Cow<'static, str>,
}

/// Something that happened, with what it changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowEvent {
    pub id: EventId,
    /// When wminspect received it.
    pub at: Micros,
    /// The server's own timestamp in milliseconds, on the few events that carry one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_time: Option<u32>,
    pub kind: EventKind,
    /// `None` for events about the session, and when no window is active any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowKey>,
    #[serde(default, skip_serializing_if = "Facts::is_empty")]
    pub facts: Facts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stacking: Option<Stacking>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_names_are_unique_and_fit_the_bit_set() {
        assert!(FieldId::ALL.len() <= 128);
        for &field in FieldId::ALL {
            assert_eq!(FieldId::from_name(field.name()), Some(field));
        }
    }

    #[test]
    fn facts_survive_json() {
        let mut facts = Facts::new();
        facts.insert(
            FieldId::WindowTitle,
            Observation::known(Value::str("Copying — 文件"), "_NET_WM_NAME", 5),
        );
        facts.insert(
            FieldId::WmClass,
            Observation::missing(Reason::Unreadable("one string".into()), "WM_CLASS", 6),
        );
        let text = serde_json::to_string(&facts).unwrap();
        assert!(text.contains("\"window.title\""), "{text}");
        assert_eq!(serde_json::from_str::<Facts>(&text).unwrap(), facts);
        assert!(serde_json::from_str::<Facts>(&text.replace("wm.class", "wm.klass")).is_err());
    }

    #[test]
    fn merging_reports_only_real_changes() {
        let title = |text: &str, at| {
            Facts::from([(
                FieldId::WindowTitle,
                Observation::known(Value::str(text), "_NET_WM_NAME", at),
            )])
        };
        let mut facts = title("a", 1);
        assert!(merge_facts(&mut facts, &title("a", 9)).is_empty());
        assert_eq!(facts[&FieldId::WindowTitle].at, 1);
        let changed = merge_facts(&mut facts, &title("b", 9));
        assert_eq!(changed.iter().collect::<Vec<_>>(), [FieldId::WindowTitle]);
    }
}
