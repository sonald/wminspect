//! Names, types and dependencies. What comes out of here can be evaluated without any
//! further surprise: every name is resolved, every comparison makes sense, decisions do
//! not depend on themselves, and how far back events are needed is known.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::Diagnostic;
use super::ast::*;
use super::text::{Pattern, quote};
use crate::core::facts::{
    EventKind, FieldId, FieldType, Micros, SECOND, Scope, Sensitivity, Value,
};
use crate::desktop::index::fnv1a;

/// Events are kept in memory for as long as a rule can look back.
pub const MAX_LOOKBACK: Micros = 300 * SECOND;

/// `save_trace()` begins this long before its trigger.
pub const TRACE_LEAD: Micros = SECOND;

/// Index into [`Compiled::nodes`].
pub type NodeId = usize;

#[derive(Debug, Clone, PartialEq)]
pub enum ValueType {
    Bool,
    Int,
    /// A score between 0 and 1.
    Num,
    Str,
    Sym(Vec<String>),
    Set,
    Id,
    Duration,
}

impl ValueType {
    pub(crate) fn of(field: FieldId) -> Self {
        match field.field_type() {
            FieldType::Bool => ValueType::Bool,
            FieldType::Int => ValueType::Int,
            FieldType::Str => ValueType::Str,
            FieldType::Sym(names) => {
                ValueType::Sym(names.iter().map(|name| name.to_string()).collect())
            }
            FieldType::Set => ValueType::Set,
            FieldType::Id => ValueType::Id,
            FieldType::Duration => ValueType::Duration,
        }
    }

    fn describe(&self) -> String {
        match self {
            ValueType::Bool => "true or false".into(),
            ValueType::Int => "a number".into(),
            ValueType::Num => "a score from 0 to 1".into(),
            ValueType::Str => "text".into(),
            ValueType::Sym(names) if names.len() <= 8 => format!("one of {}", names.join(", ")),
            ValueType::Sym(names) => format!("one of {}, …", names[..8].join(", ")),
            ValueType::Set => "a set".into(),
            ValueType::Id => "a window id".into(),
            ValueType::Duration => "a duration".into(),
        }
    }
}

/// Which window a value is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Moment {
    /// The window a rule looks at or an event is about, as it was at that moment.
    Window,
    /// The window that was active before the switch.
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Measure {
    Count,
    /// How many different sizes occurred.
    DistinctSizes,
    /// How often the size went back to the one before the last.
    SizeReversals,
}

/// A slice of the recent past.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EventQuery {
    pub of: Option<Moment>,
    pub kind: Option<EventKind>,
    pub last: Micros,
}

/// Anything with a value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ref {
    Field(FieldId),
    Node(NodeId),
    /// A field of a window other than the one at hand.
    At(Moment, FieldId),
    /// From creation to now, or to the end of the window.
    Lifetime,
    /// A question asked earlier in the same block.
    Let(usize),
    Measure(Measure, EventQuery),
}

#[derive(Debug, Clone)]
pub enum Cond {
    All(Vec<Cond>),
    Any(Vec<Cond>),
    Not(Box<Cond>),
    Test(Arc<Test>),
}

impl Cond {
    /// Its comparisons, in the order they are written.
    pub fn tests(&self) -> Vec<&Test> {
        fn visit<'a>(cond: &'a Cond, found: &mut Vec<&'a Test>) {
            match cond {
                Cond::All(items) | Cond::Any(items) => {
                    items.iter().for_each(|item| visit(item, found));
                }
                Cond::Not(item) => visit(item, found),
                Cond::Test(test) => found.push(test),
            }
        }
        let mut found = Vec::new();
        visit(self, &mut found);
        found
    }
}

impl Ref {
    /// The field it reads, of whichever window.
    pub fn field(&self) -> Option<FieldId> {
        match self {
            Ref::Field(field) | Ref::At(_, field) => Some(*field),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Test {
    pub read: Ref,
    pub check: Check,
    /// The source, for explanations.
    pub text: String,
}

impl Test {
    /// What it compares.
    pub fn sides(&self) -> impl Iterator<Item = &Ref> {
        let right = match &self.check {
            Check::Other { right, .. } => Some(right),
            _ => None,
        };
        [&self.read].into_iter().chain(right)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    IsTrue,
    Value { op: CmpOp, value: Value },
    Text { negated: bool, pattern: Pattern },
    Has(String),
    Other { op: CmpOp, right: Ref },
}

impl Check {
    /// Names the comparison in a recording that leaves the text itself out.
    pub fn key(&self) -> Option<String> {
        match self {
            Check::Text { pattern, .. } => Some(format!("={}", quote(pattern.literal()))),
            Check::Has(item) => Some(format!("has {}", quote(item))),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompiledBranch {
    pub when: Cond,
    pub value: Value,
    pub text: String,
    pub at: Span,
}

#[derive(Debug, Clone)]
pub struct InputDef {
    pub name: String,
    pub source: InputSource,
    /// What it gives something away of.
    pub groups: BTreeSet<Sensitivity>,
}

#[derive(Debug, Clone)]
pub enum InputSource {
    Value(Ref),
    Events(EventQuery),
}

#[derive(Debug, Clone)]
pub struct CompiledQuery {
    pub ask: Ask,
    pub prompt: String,
    pub inputs: Vec<InputDef>,
    pub options: Vec<String>,
    /// Names the question itself: same text, same choices, same inputs.
    pub fingerprint: String,
}

impl CompiledQuery {
    /// Decisions it passes on, with the groups of data each gives something away of.
    pub fn decisions(&self) -> impl Iterator<Item = (NodeId, &BTreeSet<Sensitivity>)> {
        self.inputs.iter().filter_map(|input| match input.source {
            InputSource::Value(Ref::Node(id)) => Some((id, &input.groups)),
            _ => None,
        })
    }
}

/// What a decision needs before it is asked at all.
#[derive(Debug, Clone, PartialEq)]
pub enum Need {
    /// Any description of the current project.
    Project,
    Field(FieldId),
}

impl Need {
    pub fn name(&self) -> &'static str {
        match self {
            Need::Project => "context.project",
            Need::Field(field) => field.name(),
        }
    }
}

/// What something builds on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uses {
    /// Decisions it names itself.
    pub nodes: BTreeSet<NodeId>,
    /// Recent events it looks at.
    pub events: Vec<EventQuery>,
    pub basis: Basis,
}

/// Names of the fields something depends on, directly or through decisions, each with the
/// group of data it belongs to. What a model was asked and answered on the way is not among
/// them: a question only contains what the model may see.
pub type Basis = BTreeMap<&'static str, Sensitivity>;

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub ty: ValueType,
    pub requires: Vec<Need>,
    pub branches: Vec<CompiledBranch>,
    pub otherwise: Option<Arc<CompiledQuery>>,
    /// Decisions its branches name.
    pub nodes: BTreeSet<NodeId>,
    /// What its value gives something away of, whichever branch it comes from.
    pub basis: Basis,
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CompiledAction {
    Filter,
    Pin(Moment),
    Highlight(Moment),
    Capture { before: Micros, after: Micros },
    SaveTrace,
}

#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub name: String,
    pub text: String,
    pub condition: Cond,
    pub on_unknown: OnUnknown,
    pub action: CompiledAction,
    pub uses: Uses,
    pub at: Span,
}

#[derive(Debug, Clone)]
pub struct LetDef {
    pub name: String,
    pub query: Arc<CompiledQuery>,
}

#[derive(Debug, Clone)]
pub enum CompiledStmt {
    Let(usize),
    When {
        condition: Cond,
        text: String,
        body: Vec<CompiledStmt>,
        /// If it looks at recent events, it holds for a whole burst of them, of which only
        /// the first one acts.
        uses: Box<Uses>,
        at: Span,
    },
    Act(CompiledAction),
}

#[derive(Debug, Clone)]
pub struct CompiledBlock {
    pub event: EventKind,
    /// Every decision it uses, directly or through another one.
    pub nodes: BTreeSet<NodeId>,
    pub lets: Vec<LetDef>,
    pub body: Vec<CompiledStmt>,
}

#[derive(Debug, Clone, Default)]
pub struct Compiled {
    /// Decisions, each after the ones it uses.
    pub nodes: Vec<Node>,
    pub rules: Vec<CompiledRule>,
    pub blocks: Vec<CompiledBlock>,
    /// How far back events have to be kept.
    pub lookback: Micros,
    pub fingerprint: String,
}

impl Compiled {
    pub fn node(&self, name: &str) -> Option<NodeId> {
        self.nodes.iter().position(|node| node.name == name)
    }

    /// Every question a decision or an event block may put.
    pub fn queries(&self) -> impl Iterator<Item = &Arc<CompiledQuery>> {
        let decisions = self.nodes.iter().filter_map(|node| node.otherwise.as_ref());
        let lets = self.blocks.iter().flat_map(|block| &block.lets);
        decisions.chain(lets.map(|def| &def.query))
    }

    /// Every comparison with text or set members, by the field it reads.
    pub fn text_checks(&self) -> Vec<(FieldId, Check)> {
        let mut found = Vec::new();
        for test in self.tests() {
            if let (Some(field), Some(_)) = (test.read.field(), test.check.key()) {
                found.push((field, test.check.clone()));
            }
        }
        found
    }

    /// Every comparison, in the order they are written.
    pub fn tests(&self) -> Vec<&Test> {
        fn visit_body<'a>(body: &'a [CompiledStmt], found: &mut Vec<&'a Test>) {
            for stmt in body {
                if let CompiledStmt::When {
                    condition, body, ..
                } = stmt
                {
                    found.extend(condition.tests());
                    visit_body(body, found);
                }
            }
        }
        let mut found = Vec::new();
        for branch in self.nodes.iter().flat_map(|node| &node.branches) {
            found.extend(branch.when.tests());
        }
        for rule in &self.rules {
            found.extend(rule.condition.tests());
        }
        for block in &self.blocks {
            visit_body(&block.body, &mut found);
        }
        found
    }
}

/// The fields rules can name, one per line with their type.
pub fn fields() -> String {
    let fields = FieldId::ALL.iter().filter(|field| !field.is_internal());
    fields
        .map(|&field| {
            let ty = match field.field_type() {
                FieldType::Sym(names) => names.join(" | "),
                _ => ValueType::of(field).describe(),
            };
            format!("{:<30}{ty}\n", field.name())
        })
        .collect()
}

/// Put several sources together. What two sources share word for word counts once; two
/// different definitions of one name are left for the check to report.
pub fn merge(programs: impl IntoIterator<Item = Program>) -> Program {
    let mut merged = Program::default();
    for item in programs.into_iter().flat_map(|program| program.items) {
        if !merged.items.contains(&item) {
            merged.items.push(item);
        }
    }
    merged
}

pub fn compile(program: &Program) -> Result<Compiled, Vec<Diagnostic>> {
    let mut checker = Checker::default();
    checker.collect(program);
    let order = checker.order();
    let mut compiled = Compiled {
        fingerprint: format!("{:016x}", fnv1a(program.to_string().as_bytes())),
        ..Default::default()
    };
    // Without an order there is nothing to number the decisions by; the types below only
    // need a number that exists.
    checker.numbers = order
        .iter()
        .enumerate()
        .map(|(number, decision)| (decision.name.clone(), number))
        .collect();
    for decision in &order {
        let node = checker.decision(decision);
        compiled.nodes.extend(node);
    }
    for item in &program.items {
        match item {
            Item::Rule(rule) => compiled.rules.extend(checker.rule(rule)),
            Item::On(block) => compiled.blocks.extend(checker.block(block)),
            Item::Enum(_) | Item::Decision(_) => {}
        }
    }
    compiled.lookback = checker.lookback;
    for block in &mut compiled.blocks {
        // Decisions come after the ones they use, so one pass backwards finds them all.
        for id in (0..compiled.nodes.len()).rev() {
            if block.nodes.contains(&id) {
                let node = &compiled.nodes[id];
                block.nodes.extend(&node.nodes);
                let passed_on = node.otherwise.iter().flat_map(|it| it.decisions());
                block.nodes.extend(passed_on.map(|(id, _)| id));
            }
        }
    }
    if checker.errors.is_empty() {
        Ok(compiled)
    } else {
        checker
            .errors
            .sort_by_key(|error| (error.at.line, error.at.column));
        Err(checker.errors)
    }
}

const RESERVED: [&str; 23] = [
    "all",
    "any",
    "not",
    "has",
    "true",
    "false",
    "events",
    "window",
    "previous",
    "current",
    "last_snapshot",
    "lifetime",
    "clients",
    "wm",
    "app",
    "geom",
    "attrs",
    "session",
    "context",
    "binding",
    "when",
    "otherwise",
    "let",
];

/// Events a block can wait for.
const TRIGGERS: [EventKind; 8] = [
    EventKind::ActiveWindowChanged,
    EventKind::Create,
    EventKind::Map,
    EventKind::Unmap,
    EventKind::Configure,
    EventKind::TitleChanged,
    EventKind::PropertyChanged,
    EventKind::Destroy,
];

/// What a model gets to see of a window when a block passes on the whole window.
const SNAPSHOT_FIELDS: [FieldId; 13] = [
    FieldId::WindowTitle,
    FieldId::WindowKind,
    FieldId::WmClass,
    FieldId::WmInstance,
    FieldId::WmType,
    FieldId::WmModal,
    FieldId::OverrideRedirect,
    FieldId::MapState,
    FieldId::GeomWidth,
    FieldId::GeomHeight,
    FieldId::AppId,
    FieldId::AppName,
    FieldId::AppCategories,
];

/// What a name stands for.
#[derive(Debug, Clone)]
enum Named {
    Value(Ref, ValueType),
    /// Several fields under one name, with their own names.
    Record(Vec<(String, Ref)>),
    /// A window, whose fields can be asked for one by one.
    Window(Moment),
    Events(EventQuery),
}

/// The block a name is used in, if any.
struct BlockScope {
    event: EventKind,
    names: HashMap<String, Named>,
    lets: Vec<LetDef>,
    nodes: BTreeSet<NodeId>,
}

#[derive(Default)]
struct Checker {
    errors: Vec<Diagnostic>,
    enums: BTreeMap<String, Vec<String>>,
    decisions: BTreeMap<String, Decision>,
    numbers: HashMap<String, NodeId>,
    /// What the values of decisions give away, as far as they have been looked at.
    bases: HashMap<NodeId, Basis>,
    lookback: Micros,
}

impl Checker {
    fn error(&mut self, at: Span, message: impl Into<String>) {
        self.errors.push(Diagnostic::new(at, message));
    }

    /// Record an error and carry on without the value.
    fn report<T>(&mut self, result: Result<T, Diagnostic>) -> Option<T> {
        result.map_err(|error| self.errors.push(error)).ok()
    }

    fn check_name(&mut self, name: &str, at: Span) {
        if RESERVED.contains(&name.to_lowercase().as_str()) {
            self.error(
                at,
                format!("`{name}` has a fixed meaning; use another name"),
            );
        }
    }

    fn collect(&mut self, program: &Program) {
        let mut rules = BTreeSet::new();
        for item in &program.items {
            match item {
                Item::Enum(def) => {
                    self.check_name(&def.name, def.at);
                    if ["Bool", "Score"].contains(&def.name.as_str()) {
                        self.error(def.at, format!("`{}` is a built-in type", def.name));
                    }
                    self.check_options(&def.variants, def.at);
                    let twice = self.enums.insert(def.name.clone(), def.variants.clone());
                    if twice.is_some() {
                        self.error(def.at, format!("enum {} is defined twice", def.name));
                    }
                }
                Item::Decision(decision) => {
                    self.check_name(&decision.name, decision.at);
                    let twice = self
                        .decisions
                        .insert(decision.name.clone(), decision.clone());
                    if twice.is_some() {
                        let message = format!("decision {} is defined twice", decision.name);
                        self.error(decision.at, message);
                    }
                }
                Item::Rule(rule) => {
                    if let Some(name) = &rule.name
                        && !rules.insert(name)
                    {
                        self.error(rule.at, format!("rule {name} is defined twice"));
                    }
                }
                Item::On(_) => {}
            }
        }
    }

    fn check_options(&mut self, options: &[String], at: Span) {
        let unique: BTreeSet<&String> = options.iter().collect();
        if unique.len() < options.len() {
            self.error(at, "an option is listed twice");
        }
        if options.len() < 2 {
            self.error(at, "a choice needs at least two options");
        }
    }

    /// Decisions sorted so that each comes after the ones it uses. A cycle is an error.
    fn order(&mut self) -> Vec<Decision> {
        let decisions = self.decisions.clone();
        let mut order = Vec::new();
        let mut done = BTreeSet::new();
        for name in decisions.keys() {
            let mut trail = Vec::new();
            self.visit(name, &decisions, &mut trail, &mut done, &mut order);
        }
        order
    }

    fn visit(
        &mut self,
        name: &str,
        decisions: &BTreeMap<String, Decision>,
        trail: &mut Vec<String>,
        done: &mut BTreeSet<String>,
        order: &mut Vec<Decision>,
    ) {
        let Some(decision) = decisions.get(name) else {
            return;
        };
        if done.contains(name) {
            return;
        }
        if let Some(start) = trail.iter().position(|step| step == name) {
            let mut cycle = trail[start..].to_vec();
            cycle.push(name.to_string());
            let message = format!("decisions depend on each other: {}", cycle.join(" -> "));
            self.error(decision.at, message);
            return;
        }
        trail.push(name.to_string());
        for used in self.mentions(decision) {
            self.visit(&used, decisions, trail, done, order);
        }
        trail.pop();
        if done.insert(name.to_string()) {
            order.push(decision.clone());
        }
    }

    /// Single words a decision uses, which may name other decisions.
    fn mentions(&self, decision: &Decision) -> Vec<String> {
        let mut found = Vec::new();
        for branch in &decision.branches {
            self.mentions_in(&branch.when, &mut found);
        }
        let inputs = decision.otherwise.iter().flat_map(|query| &query.inputs);
        found.extend(inputs.filter_map(|path| path.as_word().map(str::to_string)));
        found
    }

    fn mentions_in(&self, expr: &Expr, found: &mut Vec<String>) {
        match expr {
            Expr::All(items) | Expr::Any(items) => {
                items.iter().for_each(|item| self.mentions_in(item, found));
            }
            Expr::Not(item) => self.mentions_in(item, found),
            Expr::Compare { left, right, .. } => {
                found.extend(left.as_word().map(str::to_string));
                let Operand::Path(path) = right else { return };
                let Some(word) = path.as_word() else { return };
                // In `role=dialog` the word is a value of role, whatever else has that name.
                let is_value = matches!(
                    self.resolve(left, None),
                    Ok(Named::Value(_, ValueType::Sym(names))) if names.iter().any(|n| n == word)
                );
                if !is_value {
                    found.push(word.to_string());
                }
            }
            Expr::Has { set: path, .. } | Expr::Is(path) => {
                found.extend(path.as_word().map(str::to_string));
            }
        }
    }

    // ---- names

    fn unknown(&self, path: &Path) -> Diagnostic {
        let name = path.to_string();
        let root = name.split(['.', '(']).next().unwrap_or_default();
        let hint = match name.as_str() {
            "name" => "; it is called window.title in version 2".to_string(),
            "id" => "; it is called window.id in version 2".to_string(),
            _ => {
                let similar: Vec<&str> = FieldId::ALL
                    .iter()
                    .map(|field| field.name())
                    .filter(|field| field.split('.').next() == Some(root))
                    .collect();
                if similar.is_empty() {
                    String::new()
                } else {
                    format!("; there are {}", similar.join(", "))
                }
            }
        };
        Diagnostic::new(path.at, format!("unknown name `{name}`{hint}"))
    }

    fn resolve(&self, path: &Path, scope: Option<&BlockScope>) -> Result<Named, Diagnostic> {
        let first = path.parts[0].name.as_str();
        let rest = &path.parts[1..];
        if let Some(named) = scope.and_then(|scope| scope.names.get(first)) {
            return match named {
                Named::Events(query) => self.events(query.clone(), true, rest, path),
                named if rest.is_empty() => Ok(named.clone()),
                Named::Window(moment) => self.window_field(*moment, path),
                _ => Err(self.unknown(path)),
            };
        }
        if first == "events" {
            let everything = EventQuery {
                of: None,
                kind: None,
                last: 0,
            };
            let named = self.events(everything, false, rest, path)?;
            if let Named::Events(query) | Named::Value(Ref::Measure(_, query), _) = &named {
                let switch = EventKind::ActiveWindowChanged;
                let error = |message| Err(Diagnostic::new(path.at, message));
                match query.of {
                    None if scope.is_none() => {
                        return error("outside an event block, write events.of(window)");
                    }
                    Some(Moment::Previous) if scope.is_none_or(|scope| scope.event != switch) => {
                        return error("`previous` only exists in `on active_window_changed`");
                    }
                    _ => {}
                }
            }
            return Ok(named);
        }
        let Some(name) = path.as_name() else {
            return Err(self.unknown(path));
        };
        if name == "clients" {
            return Ok(Named::Value(
                Ref::Field(FieldId::WmManaged),
                ValueType::Bool,
            ));
        }
        if let Some(decision) = self.decisions.get(&name) {
            let ty = self.decision_type(decision).unwrap_or(ValueType::Bool);
            let number = self.numbers.get(&name).copied().unwrap_or_default();
            return Ok(Named::Value(Ref::Node(number), ty));
        }
        if let Some(field) = FieldId::from_name(&name).filter(|field| !field.is_internal()) {
            return Ok(Named::Value(Ref::Field(field), ValueType::of(field)));
        }
        let fields = |prefix: &str| {
            let prefix = format!("{prefix}.");
            let fields = FieldId::ALL.iter().copied();
            Named::Record(
                fields
                    .filter(|field| field.name().starts_with(&prefix))
                    .map(|field| (field.name().to_string(), Ref::Field(field)))
                    .collect(),
            )
        };
        if [
            "context.project",
            "session.active",
            "session.previous_active",
        ]
        .contains(&name.as_str())
        {
            return Ok(fields(&name));
        }

        let in_block = |only: Option<EventKind>, named: Named| match scope {
            Some(scope) if only.is_none_or(|only| only == scope.event) => Ok(named),
            Some(_) => Err(Diagnostic::new(
                path.at,
                format!("`{first}` only exists in `on {}`", only.unwrap().name()),
            )),
            None => Err(Diagnostic::new(
                path.at,
                format!("`{first}` only exists in event blocks"),
            )),
        };
        let switch = Some(EventKind::ActiveWindowChanged);
        let window = match first {
            "lifetime" if rest.is_empty() => {
                return in_block(None, Named::Value(Ref::Lifetime, ValueType::Duration));
            }
            "window" if scope.is_some() => in_block(None, Named::Window(Moment::Window))?,
            "current" => in_block(switch, Named::Window(Moment::Window))?,
            "previous" => in_block(switch, Named::Window(Moment::Previous))?,
            "last_snapshot" => in_block(Some(EventKind::Destroy), Named::Window(Moment::Window))?,
            _ => return Err(self.unknown(path)),
        };
        match window {
            Named::Window(moment) if !rest.is_empty() => self.window_field(moment, path),
            window => Ok(window),
        }
    }

    /// `previous.title`, `current.app.id`: the names of plain fields, `window.` left out.
    fn window_field(&self, moment: Moment, path: &Path) -> Result<Named, Diagnostic> {
        let rest = Path {
            parts: path.parts[1..].to_vec(),
            at: path.at,
        };
        let field = rest
            .as_name()
            .and_then(|name| {
                FieldId::from_name(&name).or_else(|| FieldId::from_name(&format!("window.{name}")))
            })
            .filter(|field| {
                field.scope() == Scope::Window && !field.is_clock() && !field.is_internal()
            })
            .ok_or_else(|| self.unknown(path))?;
        let read = match moment {
            Moment::Window => Ref::Field(field),
            Moment::Previous => Ref::At(moment, field),
        };
        Ok(Named::Value(read, ValueType::of(field)))
    }

    /// `.of(window).kind(configure).last(500ms).count()`
    fn events(
        &self,
        mut query: EventQuery,
        bounded: bool,
        parts: &[Part],
        path: &Path,
    ) -> Result<Named, Diagnostic> {
        let fail = |message: String| Err(Diagnostic::new(path.at, message));
        let mut bounded = bounded;
        for (i, part) in parts.iter().enumerate() {
            let args = part.args.as_deref();
            let word = match args {
                Some([Operand::Path(path)]) => path.as_word(),
                _ => None,
            };
            let measure = match (part.name.as_str(), args) {
                ("of", _) => {
                    query.of = Some(match word {
                        Some("window" | "current") => Moment::Window,
                        Some("previous") => Moment::Previous,
                        _ => return fail("write events.of(window) or events.of(previous)".into()),
                    });
                    continue;
                }
                ("kind", _) => {
                    let Some(kind) = word.and_then(EventKind::from_name) else {
                        let names = TRIGGERS.map(EventKind::name).join(", ");
                        return fail(format!("events.kind() takes one of {names}"));
                    };
                    query.kind = Some(kind);
                    continue;
                }
                ("last", Some([Operand::Duration(last)])) => {
                    if *last == 0 || *last > MAX_LOOKBACK {
                        let limit = duration(MAX_LOOKBACK);
                        return fail(format!("events are kept for up to {limit}"));
                    }
                    query.last = *last;
                    bounded = true;
                    continue;
                }
                ("last", _) => return fail("write events.last(2s)".into()),
                ("count", Some([])) => Measure::Count,
                ("distinct_sizes", Some([])) => Measure::DistinctSizes,
                ("size_reversals", Some([])) => Measure::SizeReversals,
                (name, _) => {
                    return fail(format!(
                        "events have no `{name}`; there are of(), kind(), last(), count(), distinct_sizes() and size_reversals()"
                    ));
                }
            };
            if i + 1 < parts.len() {
                return fail(format!("nothing can follow {}()", part.name));
            }
            if !bounded {
                break;
            }
            return Ok(Named::Value(Ref::Measure(measure, query), ValueType::Int));
        }
        if !bounded {
            return fail("say how far back to look: events.last(2s)".into());
        }
        Ok(Named::Events(query))
    }

    fn decision_type(&self, decision: &Decision) -> Result<ValueType, Diagnostic> {
        match decision.ty.as_str() {
            "Bool" => Ok(ValueType::Bool),
            "Score" => Ok(ValueType::Num),
            name => self
                .enums
                .get(name)
                .cloned()
                .map(ValueType::Sym)
                .ok_or_else(|| {
                    let message = format!("unknown type `{name}`; use Bool, Score or an enum");
                    Diagnostic::new(decision.at, message)
                }),
        }
    }

    // ---- conditions

    fn condition(
        &mut self,
        expr: &Expr,
        scope: Option<&BlockScope>,
        uses: &mut Uses,
    ) -> Option<Cond> {
        match expr {
            Expr::All(items) | Expr::Any(items) => {
                // Check every part, so that one run reports all mistakes.
                let conds: Vec<Option<Cond>> = items
                    .iter()
                    .map(|item| self.condition(item, scope, uses))
                    .collect();
                let conds: Vec<Cond> = conds.into_iter().collect::<Option<_>>()?;
                if conds.is_empty() {
                    self.error(Span::default(), "all() and any() need a condition");
                    return None;
                }
                Some(match expr {
                    Expr::All(_) => Cond::All(conds),
                    _ => Cond::Any(conds),
                })
            }
            Expr::Not(item) => Some(Cond::Not(Box::new(self.condition(item, scope, uses)?))),
            Expr::Is(path) => {
                let (read, ty) = self.value(path, scope, uses)?;
                if ty != ValueType::Bool {
                    let message = format!("`{path}` is {}; compare it with one", ty.describe());
                    self.error(path.at, message);
                    return None;
                }
                Some(self.test(read, Check::IsTrue, expr))
            }
            Expr::Has { set, item } => {
                let (read, ty) = self.value(set, scope, uses)?;
                if ty != ValueType::Set {
                    let message = format!("has() needs a set, but `{set}` is {}", ty.describe());
                    self.error(set.at, message);
                    return None;
                }
                Some(self.test(read, Check::Has(item.clone()), expr))
            }
            Expr::Compare { left, op, right } => {
                let (read, ty) = self.value(left, scope, uses)?;
                let check = self.comparison(left, &ty, *op, right, scope, uses);
                let check = self.report(check)?;
                Some(self.test(read, check, expr))
            }
        }
    }

    fn test(&self, read: Ref, check: Check, source: &Expr) -> Cond {
        Cond::Test(Arc::new(Test {
            read,
            check,
            text: source.to_string(),
        }))
    }

    fn value(
        &mut self,
        path: &Path,
        scope: Option<&BlockScope>,
        uses: &mut Uses,
    ) -> Option<(Ref, ValueType)> {
        match self.resolve(path, scope) {
            Ok(Named::Value(read, ty)) => {
                self.note(&read, uses);
                Some((read, ty))
            }
            Ok(Named::Events(_)) => {
                self.error(path.at, format!("compare a number: {path}.count()"));
                None
            }
            // The name of a `let` that failed, which has been reported.
            Ok(Named::Record(fields)) if fields.is_empty() => None,
            Ok(Named::Record(_) | Named::Window(_)) => {
                let message = format!("`{path}` has several fields; name one of them");
                self.error(path.at, message);
                None
            }
            Err(error) => {
                self.errors.push(error);
                None
            }
        }
    }

    fn note(&mut self, read: &Ref, uses: &mut Uses) {
        match read {
            Ref::Field(field) | Ref::At(_, field) => {
                uses.basis.insert(field.name(), field.sensitivity());
                if *field == FieldId::MentionsProject {
                    // It is as much about the title as about the project.
                    self.note(&Ref::Field(FieldId::WindowTitle), uses);
                }
            }
            Ref::Node(node) => {
                uses.nodes.insert(*node);
                uses.basis
                    .extend(self.bases.get(node).into_iter().flatten());
            }
            Ref::Measure(_, query) => {
                self.lookback = self.lookback.max(query.last);
                uses.events.push(query.clone());
                uses.basis.insert("events", Sensitivity::Basic);
            }
            Ref::Lifetime => {
                uses.basis.insert("lifetime", Sensitivity::Basic);
            }
            Ref::Let(_) => {}
        }
    }

    fn comparison(
        &mut self,
        left: &Path,
        ty: &ValueType,
        op: CmpOp,
        right: &Operand,
        scope: Option<&BlockScope>,
        uses: &mut Uses,
    ) -> Result<Check, Diagnostic> {
        let fail = |message: String| Err(Diagnostic::new(left.at, message));
        let ordered = matches!(ty, ValueType::Int | ValueType::Num | ValueType::Duration);
        if op.is_ordering() && !ordered {
            return fail(format!(
                "`{left}` is {}, which has no order; use = or <>",
                ty.describe()
            ));
        }
        let value = |value| Ok(Check::Value { op, value });
        match (ty, right) {
            (ValueType::Set, _) => fail(format!("`{left}` is a set; write has({left}, \"…\")")),
            (ValueType::Bool, Operand::Bool(v)) => value(Value::Bool(*v)),
            (ValueType::Int, Operand::Int(v)) => value(Value::Int(*v)),
            (ValueType::Int | ValueType::Num, Operand::Num(v)) => value(Value::Num(*v)),
            (ValueType::Num, Operand::Int(v)) => value(Value::Num(*v as f64)),
            (ValueType::Duration, Operand::Duration(v)) => value(Value::Duration(*v)),
            (ValueType::Id, Operand::Int(v)) => match u32::try_from(*v) {
                Ok(id) => value(Value::Id(id)),
                Err(_) => fail(format!("{v} is not a window id")),
            },
            (ValueType::Str, Operand::Str(literal)) => match Pattern::new(literal) {
                Ok(pattern) => Ok(Check::Text {
                    negated: op == CmpOp::Ne,
                    pattern,
                }),
                Err(message) => fail(message),
            },
            (ty, Operand::Path(path)) => {
                if let (ValueType::Sym(names), Some(word)) = (ty, path.as_word()) {
                    if names.iter().any(|name| name == word) {
                        return value(Value::sym(word));
                    }
                    if let Some(name) = names.iter().find(|name| name.eq_ignore_ascii_case(word)) {
                        return fail(format!("`{word}` is written `{name}`"));
                    }
                }
                match self.resolve(path, scope) {
                    Ok(Named::Value(read, other)) if other == *ty => {
                        self.note(&read, uses);
                        Ok(Check::Other { op, right: read })
                    }
                    Ok(Named::Value(_, other)) => fail(format!(
                        "`{left}` is {}, but `{path}` is {}",
                        ty.describe(),
                        other.describe()
                    )),
                    Err(_) if *ty == ValueType::Str => fail(format!(
                        "text goes in quotes: {left}{}\"{path}\"",
                        op.sign()
                    )),
                    _ => fail(format!("`{left}` is {}, not `{path}`", ty.describe())),
                }
            }
            (ty, right) => fail(format!("`{left}` is {}, not {right}", ty.describe())),
        }
    }

    // ---- questions

    fn query(&mut self, query: &Query, scope: Option<&BlockScope>) -> Option<CompiledQuery> {
        let errors = self.errors.len();
        let options = match (&query.ask, &query.options) {
            (Ask::Choose, Some(Options::List(names))) => {
                self.check_options(names, query.at);
                names.clone()
            }
            (Ask::Choose, Some(Options::Enum(name))) => match self.enums.get(name) {
                Some(names) => names.clone(),
                None => {
                    self.error(query.at, format!("unknown enum `{name}`"));
                    Vec::new()
                }
            },
            (Ask::Choose, None) => {
                self.error(query.at, "choose() needs options=");
                Vec::new()
            }
            (ask, Some(_)) => {
                self.error(query.at, format!("{}() takes no options", ask.name()));
                Vec::new()
            }
            (_, None) => Vec::new(),
        };
        if query.prompt.trim().is_empty() {
            self.error(query.at, "the question is empty");
        }
        if query.inputs.is_empty() {
            self.error(query.at, "a question needs inputs=[…] to be answered from");
        }
        let mut inputs: Vec<InputDef> = Vec::new();
        for path in &query.inputs {
            for (name, source) in self.input(path, scope) {
                let mut own = Uses::default();
                let groups = match &source {
                    InputSource::Value(read) => {
                        self.note(read, &mut own);
                        own.basis.into_values().collect()
                    }
                    InputSource::Events(_) => [Sensitivity::Basic].into(),
                };
                if !inputs.iter().any(|old| old.name == name) {
                    inputs.push(InputDef {
                        name,
                        source,
                        groups,
                    });
                }
            }
        }
        if self.errors.len() > errors {
            return None;
        }
        let names: Vec<&str> = inputs.iter().map(|input| input.name.as_str()).collect();
        let identity = format!(
            "{} {:?} {options:?} {names:?}",
            query.ask.name(),
            query.prompt
        );
        Some(CompiledQuery {
            ask: query.ask,
            prompt: query.prompt.clone(),
            inputs,
            options,
            fingerprint: format!("{:016x}", fnv1a(identity.as_bytes())),
        })
    }

    /// The inputs a path stands for, by name.
    fn input(&mut self, path: &Path, scope: Option<&BlockScope>) -> Vec<(String, InputSource)> {
        let named = match self.resolve(path, scope) {
            Ok(named) => named,
            Err(error) => {
                self.errors.push(error);
                return Vec::new();
            }
        };
        let name = path.to_string();
        if scope.is_none() {
            // Every tick would be a new question.
            let moving = match &named {
                Named::Value(Ref::Field(field), _) => field.is_clock(),
                Named::Value(Ref::Measure(..), _) | Named::Events(_) => true,
                _ => false,
            };
            if moving {
                let message = format!(
                    "`{name}` changes all the time and cannot be an input here; use it in a condition or in an event block"
                );
                self.error(path.at, message);
                return Vec::new();
            }
        }
        match named {
            Named::Value(read, _) => vec![(name, InputSource::Value(read))],
            Named::Record(fields) => fields
                .into_iter()
                .map(|(name, read)| (name, InputSource::Value(read)))
                .collect(),
            Named::Window(moment) => SNAPSHOT_FIELDS
                .iter()
                .map(|&field| {
                    let short = field.name().strip_prefix("window.").unwrap_or(field.name());
                    let read = match moment {
                        Moment::Window => Ref::Field(field),
                        Moment::Previous => Ref::At(moment, field),
                    };
                    (format!("{name}.{short}"), InputSource::Value(read))
                })
                .collect(),
            Named::Events(query) => {
                self.lookback = self.lookback.max(query.last);
                vec![(name, InputSource::Events(query))]
            }
        }
    }

    // ---- items

    fn decision(&mut self, decision: &Decision) -> Option<Node> {
        let mut uses = Uses::default();
        let mut requires = Vec::new();
        for path in &decision.requires {
            let name = path.as_name().unwrap_or_default();
            let field = FieldId::from_name(&name).filter(|field| field.scope() == Scope::Context);
            match field {
                Some(field) => {
                    self.note(&Ref::Field(field), &mut uses);
                    requires.push(Need::Field(field));
                }
                None if name == Need::Project.name() => {
                    uses.basis
                        .insert(Need::Project.name(), Sensitivity::Project);
                    requires.push(Need::Project);
                }
                None => {
                    let message = format!(
                        "requires takes context.project or one of its fields, not `{path}`"
                    );
                    self.error(path.at, message);
                }
            }
        }
        let ty = self.decision_type(decision);
        let ty = self.report(ty)?;
        let mut branches = Vec::new();
        for branch in &decision.branches {
            let when = self.condition(&branch.when, None, &mut uses);
            let value = match (&ty, &branch.value) {
                (ValueType::Bool, Operand::Bool(value)) => Some(Value::Bool(*value)),
                (ValueType::Num, Operand::Num(value)) if (0.0..=1.0).contains(value) => {
                    Some(Value::Num(*value))
                }
                (ValueType::Num, Operand::Int(value @ 0..=1)) => Some(Value::Num(*value as f64)),
                (ValueType::Sym(names), Operand::Path(path)) => path
                    .as_word()
                    .filter(|word| names.iter().any(|name| name == word))
                    .map(Value::sym),
                _ => None,
            };
            if value.is_none() {
                let message = format!(
                    "{} is {}, not {}",
                    decision.name,
                    ty.describe(),
                    branch.value
                );
                self.error(branch.at, message);
            }
            if let (Some(when), Some(value)) = (when, value) {
                branches.push(CompiledBranch {
                    when,
                    value,
                    text: branch.when.to_string(),
                    at: branch.at,
                });
            }
        }
        if decision.branches.is_empty() && decision.otherwise.is_none() {
            let message = format!("decision {} has no way to decide", decision.name);
            self.error(decision.at, message);
        }
        let otherwise = decision.otherwise.as_ref().and_then(|query| {
            let compiled = self.query(query, None);
            let fits = matches!(
                (&ty, query.ask),
                (ValueType::Bool, Ask::Decide)
                    | (ValueType::Num, Ask::Score)
                    | (ValueType::Sym(_), Ask::Choose)
            );
            if !fits {
                let ask = match ty {
                    ValueType::Bool => "decide",
                    ValueType::Num => "score",
                    _ => "choose",
                };
                let message = format!("{} is {}; ask with {ask}()", decision.name, ty.describe());
                self.error(query.at, message);
            }
            if let (ValueType::Sym(names), Some(compiled)) = (&ty, &compiled)
                && let Some(extra) = compiled.options.iter().find(|name| !names.contains(name))
            {
                let message = format!("`{extra}` is not a value of {}", decision.ty);
                self.error(query.at, message);
            }
            compiled
        });
        let number = self.numbers.get(&decision.name).copied();
        self.bases.extend(number.map(|id| (id, uses.basis.clone())));
        Some(Node {
            name: decision.name.clone(),
            ty,
            requires,
            branches,
            otherwise: otherwise.map(Arc::new),
            nodes: uses.nodes,
            basis: uses.basis,
            at: decision.at,
        })
    }

    fn action(
        &mut self,
        action: &Action,
        at: Span,
        scope: Option<&BlockScope>,
    ) -> Option<CompiledAction> {
        let mut target = |target: &Option<Path>| match target {
            None => Some(Moment::Window),
            Some(path) => {
                let named = match (path.as_word(), scope) {
                    (Some("window"), None) => Ok(Named::Window(Moment::Window)),
                    _ => self.resolve(path, scope),
                };
                match self.report(named)? {
                    Named::Window(moment) => Some(moment),
                    _ => {
                        self.error(path.at, format!("`{path}` is not a window"));
                        None
                    }
                }
            }
        };
        match action {
            Action::Filter if scope.is_some() => {
                self.error(
                    at,
                    "filter decides which windows are listed; it belongs in a rule",
                );
                None
            }
            Action::Filter => Some(CompiledAction::Filter),
            Action::Pin(window) => target(window).map(CompiledAction::Pin),
            Action::Highlight(window) => target(window).map(CompiledAction::Highlight),
            Action::Capture { before, after } => {
                if (*before).max(*after) > MAX_LOOKBACK {
                    let limit = duration(MAX_LOOKBACK);
                    self.error(at, format!("capture reaches at most {limit} each way"));
                    return None;
                }
                self.lookback = self.lookback.max(*before);
                Some(CompiledAction::Capture {
                    before: *before,
                    after: *after,
                })
            }
            Action::SaveTrace => {
                self.lookback = self.lookback.max(TRACE_LEAD);
                Some(CompiledAction::SaveTrace)
            }
        }
    }

    fn rule(&mut self, rule: &Rule) -> Option<CompiledRule> {
        let mut uses = Uses::default();
        let condition = self.condition(&rule.condition, None, &mut uses);
        let action = self.action(&rule.action, rule.at, None);
        if rule.on_unknown.is_some() && rule.action != Action::Filter {
            self.error(rule.at, "on_unknown only applies to the filter action");
        }
        let text = rule.condition.to_string();
        Some(CompiledRule {
            name: rule.name.clone().unwrap_or_else(|| text.clone()),
            text,
            condition: condition?,
            on_unknown: rule.on_unknown.unwrap_or_default(),
            action: action?,
            uses,
            at: rule.at,
        })
    }

    fn block(&mut self, block: &Block) -> Option<CompiledBlock> {
        let event = EventKind::from_name(&block.event).filter(|kind| TRIGGERS.contains(kind));
        let Some(event) = event else {
            let names = TRIGGERS.map(EventKind::name).join(", ");
            let message = format!("unknown event `{}`; there are {names}", block.event);
            self.error(block.at, message);
            return None;
        };
        let mut scope = BlockScope {
            event,
            names: HashMap::new(),
            lets: Vec::new(),
            nodes: BTreeSet::new(),
        };
        let body = self.body(&block.body, &mut scope);
        Some(CompiledBlock {
            event,
            nodes: scope.nodes,
            lets: scope.lets,
            body,
        })
    }

    fn body(&mut self, stmts: &[Stmt], scope: &mut BlockScope) -> Vec<CompiledStmt> {
        // Names last until the end of the braces they are in.
        let outer = scope.names.clone();
        let mut body = Vec::new();
        for stmt in stmts {
            let mut uses = Uses::default();
            match stmt {
                Stmt::Let { name, value, at } => {
                    self.check_name(name, *at);
                    if scope.names.contains_key(name) || self.decisions.contains_key(name) {
                        self.error(*at, format!("`{name}` already has a meaning here"));
                    }
                    let named = match value {
                        LetValue::Path(path) => {
                            let named = self.resolve(path, Some(scope));
                            if let Ok(Named::Events(query)) = &named {
                                self.lookback = self.lookback.max(query.last);
                            }
                            self.report(named)
                        }
                        LetValue::Query(query) => self.query(query, Some(scope)).map(|query| {
                            let ty = match query.ask {
                                Ask::Choose => ValueType::Sym(query.options.clone()),
                                Ask::Decide => ValueType::Bool,
                                Ask::Score => ValueType::Num,
                            };
                            let number = scope.lets.len();
                            let passed_on = query.decisions().map(|(id, _)| id);
                            scope.nodes.extend(passed_on);
                            scope.lets.push(LetDef {
                                name: name.clone(),
                                query: Arc::new(query),
                            });
                            body.push(CompiledStmt::Let(number));
                            Named::Value(Ref::Let(number), ty)
                        }),
                    };
                    // After a mistake the name still exists; one message is enough.
                    let named = named.unwrap_or(Named::Record(Vec::new()));
                    scope.names.insert(name.clone(), named);
                }
                Stmt::When {
                    condition,
                    body: inner,
                    at,
                } => {
                    let cond = self.condition(condition, Some(scope), &mut uses);
                    let inner = self.body(inner, scope);
                    if let Some(cond) = cond {
                        body.push(CompiledStmt::When {
                            condition: cond,
                            text: condition.to_string(),
                            body: inner,
                            uses: Box::new(uses.clone()),
                            at: *at,
                        });
                    }
                }
                Stmt::Act { action, at } => {
                    let action = self.action(action, *at, Some(scope));
                    body.extend(action.map(CompiledStmt::Act));
                }
            }
            scope.nodes.extend(&uses.nodes);
        }
        scope.names = outer;
        body
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::*;
    use pretty_assertions::assert_eq;

    const ROLE: &str = "enum Role { application, dialog, other }
        decision role: Role { when wm.type=DIALOG => dialog; when wm.type=NORMAL => application; }";

    fn check(source: &str) -> Result<Compiled, String> {
        let program = parse(&format!("version 2;{source}")).map_err(|e| format!("{e:#?}"))?;
        compile(&program).map_err(|errors| {
            let lines: Vec<String> = errors.iter().map(Diagnostic::to_string).collect();
            lines.join("\n")
        })
    }

    #[test]
    fn every_example_in_the_design_compiles() {
        let doc = include_str!("../../../docs/wminspect-semantic-dsl.md");
        let examples: Vec<&str> = doc
            .split("```text\n")
            .skip(1)
            .map(|rest| rest.split("```").next().unwrap())
            .filter(|text| {
                ["version 2;", "enum ", "on "]
                    .iter()
                    .any(|start| text.starts_with(start))
            })
            .collect();
        assert_eq!(examples.len(), 5);
        let roles = parse(examples[1]).unwrap();
        for example in examples {
            let body = example.trim_start_matches("version 2;");
            let program = parse(&format!("version 2;{body}")).unwrap();
            let program = merge([roles.clone(), program]);
            compile(&program).unwrap_or_else(|errors| panic!("{errors:#?}\n{example}"));
        }
    }

    #[test]
    fn decisions_come_after_the_ones_they_use() {
        let compiled = check(&format!(
            "decision a: Bool {{ when b => true; }}
             decision b: Bool = decide(\"?\", inputs=[role]); {ROLE}
             all(a, geom.x>0): pin;
             on map {{ when a {{ pin; }} }}"
        ))
        .unwrap();
        let names: Vec<&str> = compiled
            .nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(names, ["role", "b", "a"]);
        assert_eq!(compiled.nodes[2].nodes, BTreeSet::from([1]));
        let question = compiled.nodes[1].otherwise.as_ref().unwrap();
        let passed_on: Vec<NodeId> = question.decisions().map(|(id, _)| id).collect();
        assert_eq!(passed_on, [0]);
        assert_eq!(compiled.rules[0].uses.nodes, BTreeSet::from([2]));
        assert_eq!(compiled.blocks[0].nodes, BTreeSet::from([0, 1, 2]));
    }

    #[test]
    fn a_value_gives_away_what_its_branches_look_at() {
        use Sensitivity::*;
        let compiled = check(
            "decision named: Bool requires context.project.name {
                 when wm.type=DIALOG => false;
                 otherwise decide(\"?\", inputs=[window.title, app.id]);
             }
             decision outer: Bool {
                 when not(named) => true;
                 when events.of(window).last(1s).count()>1 => true;
                 otherwise decide(\"??\", inputs=[named, wm.class]);
             }
             on active_window_changed {
                 let why = decide(\"???\", inputs=[outer, previous.title, window.mentions_project]);
                 when all(why, previous.wm.pid=1) { pin(window); }
             }",
        )
        .unwrap();
        let named = Basis::from([("context.project.name", Project), ("wm.type", Basic)]);
        assert_eq!(compiled.nodes[0].basis, named);
        let mut outer = named.clone();
        outer.insert("events", Basic);
        assert_eq!(compiled.nodes[1].basis, outer);
        let groups = |query: &CompiledQuery| -> Vec<BTreeSet<Sensitivity>> {
            let inputs = query.inputs.iter();
            inputs.map(|input| input.groups.clone()).collect()
        };
        let query = compiled.nodes[1].otherwise.as_ref().unwrap();
        assert_eq!(groups(query), [[Basic, Project].into(), [Basic].into()]);
        let block = &compiled.blocks[0];
        assert_eq!(
            groups(&block.lets[0].query),
            [
                BTreeSet::from([Basic, Project]),
                [Title].into(),
                [Title, Project].into()
            ]
        );
        let CompiledStmt::When { uses, .. } = &block.body[1] else {
            panic!("{:?}", block.body);
        };
        // An answer only gives away what the question contained.
        assert_eq!(uses.basis, Basis::from([("wm.pid", Local)]));
    }

    #[test]
    fn cycles_are_named() {
        let error = check(
            "decision a: Bool { when b => true; }
             decision b: Bool { when not(c) => true; }
             decision c: Bool { otherwise decide(\"?\", inputs=[a]); }",
        )
        .unwrap_err();
        assert!(error.contains("a -> b -> c -> a"), "{error}");
        assert_eq!(error.lines().count(), 1, "{error}");
        // A value that shares its name with a decision is not a dependency.
        check(&format!(
            "{ROLE} decision dialog: Bool {{ when role=dialog => true; }}"
        ))
        .unwrap();
    }

    #[test]
    fn wrong_types_and_names_fail_with_an_explanation() {
        for (source, message) in [
            ("name=\"x\";", "called window.title"),
            ("wm.klass=\"x\";", "there are wm.instance, wm.class"),
            ("window.title=Docker;", "in quotes: window.title=\"Docker\""),
            ("window.title>\"a\";", "has no order"),
            ("app.categories=\"TextEditor\";", "write has(app.categories"),
            ("has(wm.class, \"x\");", "needs a set"),
            ("wm.type=dialog;", "`dialog` is written `DIALOG`"),
            ("wm.type=WINDOW;", "not `WINDOW`"),
            ("geom.x=\"3\";", "is a number, not \"3\""),
            ("geom.x;", "compare it with one"),
            ("session.mapped_for>5;", "is a duration, not 5"),
            ("wm.pid=wm.host;", "is a number, but `wm.host` is text"),
            ("context.project=\"x\";", "has several fields"),
            ("lifetime<1s;", "only exists in event blocks"),
            ("events.last(1s).count()>3;", "events.of(window)"),
            ("events.of(window).count()>3;", "how far back"),
            ("events.of(window).last(1s)>3;", ".count()"),
            (
                "events.of(window).last(20m).count()>3;",
                "kept for up to 5m",
            ),
            ("events.of(window).last(1s).sum()>3;", "no `sum`"),
            ("wm.modal: capture(before=20m);", "at most 5m"),
            (
                "rule r { match wm.modal; on_unknown hide; action pin; }",
                "only applies to the filter",
            ),
            (
                "rule r { match wm.modal; } rule r { match geom.x>1; }",
                "rule r is defined twice",
            ),
            ("enum E { a, a }", "listed twice"),
            ("enum E { a, b } enum E { a, c }", "enum E is defined twice"),
            (
                "decision window: Bool { when wm.modal => true; }",
                "has a fixed meaning",
            ),
            (
                "decision d: Role { when wm.modal => true; }",
                "unknown type `Role`",
            ),
            ("decision d: Bool { }", "no way to decide"),
            ("decision d: Bool { when wm.modal => maybe; }", "not maybe"),
            ("decision d: Score { when wm.modal => 1.5; }", "not 1.5"),
            (
                "decision d: Bool = choose(\"?\", inputs=[wm.class], options=[a, b]);",
                "ask with decide()",
            ),
            (
                "decision d: Bool = decide(\"?\", inputs=[]);",
                "needs inputs",
            ),
            (
                "decision d: Bool = decide(\" \", inputs=[wm.class]);",
                "question is empty",
            ),
            (
                "decision d: Bool = decide(\"?\", inputs=[wm.class], options=[a, b]);",
                "takes no options",
            ),
            (
                "decision d: Bool = decide(\"?\", inputs=[session.mapped_for]);",
                "changes all the time",
            ),
            (
                "decision d: Bool = decide(\"?\", inputs=[events.of(window).last(1s)]);",
                "changes all the time",
            ),
            (
                "decision d: Bool requires window.title = decide(\"?\", inputs=[wm.class]);",
                "requires takes context.project",
            ),
            (
                "enum E { a, b } decision d: E = choose(\"?\", inputs=[wm.class], options=[a, c]);",
                "`c` is not a value of E",
            ),
            ("on focus { pin; }", "unknown event `focus`"),
            ("on create { filter; }", "belongs in a rule"),
            (
                "on create { pin(previous); }",
                "only exists in `on active_window_changed`",
            ),
            (
                "on destroy { when previous.title=\"x\" { pin; } }",
                "only exists in `on active",
            ),
            (
                "events.of(previous).kind(configure).last(2s).count()>2;",
                "only exists in `on active_window_changed`",
            ),
            (
                "on unmap { when events.of(previous).last(1s).count()>0 { pin; } }",
                "only exists in `on active_window_changed`",
            ),
            (
                "on create { let h = events.of(previous).last(1s); }",
                "only exists in `on active_window_changed`",
            ),
            (
                "on create { let a = events.last(1s); let a = events.last(2s); }",
                "already has a meaning",
            ),
            (
                "on create { when a=x { } let a = choose(\"?\", inputs=[window], options=[x, y]); }",
                "unknown name `a`",
            ),
        ] {
            let error = check(source).map(|_| ()).expect_err(source);
            assert!(error.contains(message), "{source}\n{error}");
        }
    }

    #[test]
    fn all_mistakes_are_reported_at_once() {
        let error = check("\nwm.klass=\"a\";\nall(wm.type=X, geom.y=\"b\"): pin;").unwrap_err();
        let lines: Vec<&str> = error.lines().map(|line| &line[..7]).collect();
        assert_eq!(lines, ["line 2:", "line 3:", "line 3:"]);
    }

    #[test]
    fn blocks_know_their_windows_and_how_far_back_they_look() {
        let compiled = check(
            "on active_window_changed {
                let h = events.of(previous).last(2s);
                let why = choose(\"?\", inputs=[previous.title, current, h], options=[a, b]);
                when all(why=a, h.count()>3, current.app.id=\"x\") { capture(before=3s, after=1s); }
             }",
        )
        .unwrap();
        assert_eq!(compiled.lookback, 3 * SECOND);
        let block = &compiled.blocks[0];
        let inputs = &block.lets[0].query.inputs;
        assert_eq!(inputs[0].name, "previous.title");
        assert_eq!(inputs[1].name, "current.title");
        assert_eq!(inputs.last().unwrap().name, "h");
        let [CompiledStmt::Let(0), CompiledStmt::When { uses, .. }] = block.body.as_slice() else {
            panic!("{:?}", block.body);
        };
        let earlier = EventQuery {
            of: Some(Moment::Previous),
            kind: None,
            last: 2 * SECOND,
        };
        assert_eq!(uses.events, [earlier]);
    }

    #[test]
    fn one_mistake_gives_one_message() {
        let errors = check(
            "on configure {
                 let cause = choose(\"?\", inputs=[current], options=[a, b]);
                 when cause=a { pin(window); }
             }",
        )
        .unwrap_err();
        assert_eq!(
            errors.lines().collect::<Vec<_>>(),
            ["line 2:50: `current` only exists in `on active_window_changed`"]
        );
    }

    #[test]
    fn shared_definitions_merge_and_conflicts_do_not() {
        let parse = |source: &str| parse(&format!("version 2;{source}")).unwrap();
        let both = merge([parse(ROLE), parse(&format!("{ROLE} role=dialog: pin;"))]);
        assert_eq!(both.items.len(), 3);
        compile(&both).unwrap();
        let conflict = merge([
            parse(ROLE),
            parse("decision role: Bool { when wm.modal => true; }"),
        ]);
        let errors = compile(&conflict).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("role is defined twice"))
        );
    }

    #[test]
    fn text_checks_are_listed_by_field() {
        let compiled = check(
            "decision d: Bool { when not(window.title=\"*a*\") => true; }
             all(d, has(app.categories, \"X\")): pin;
             on active_window_changed { when previous.title<>\"b\" { pin; } }",
        )
        .unwrap();
        let found: Vec<(FieldId, String)> = compiled
            .text_checks()
            .iter()
            .map(|(field, check)| (*field, check.key().unwrap()))
            .collect();
        assert_eq!(
            found,
            [
                (FieldId::WindowTitle, "=\"*a*\"".to_string()),
                (FieldId::AppCategories, "has \"X\"".to_string()),
                (FieldId::WindowTitle, "=\"b\"".to_string()),
            ]
        );
    }
}
