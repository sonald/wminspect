//! One situation as conditions see it: a window at some moment, what surrounds it, and the
//! decisions made about it so far. Reading leaves a trace of what was read, which is how a
//! later change finds out whom it concerns.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::history::{History, Reach};
use super::ledger::{Key, Ledger, Question};
use super::logic::{Cause, Truth, Why};
use super::possible::{Candidate, Possible};
use super::*;
use crate::core::facts::{FieldId, FieldSet, FieldType, Observation, Redaction, Scope};
use crate::dsl::v2::ast::CmpOp;
use crate::dsl::v2::check::{
    Check, CompiledQuery, Cond, EventQuery, InputSource, Moment, Need, Node, NodeId, Ref, Test,
};

/// Longest text a question passes on.
const MAX_TEXT: usize = 400;
/// Most events a question passes on, the latest ones.
const MAX_EVENT_LINES: usize = 40;

/// When a window began, appeared and ended, as far as that was seen.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Times {
    pub first_seen: Micros,
    /// `None` when it was there before wminspect.
    pub created: Option<Micros>,
    pub mapped: Mapped,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Mapped {
    #[default]
    No,
    Since(Micros),
    /// Already mapped when first seen.
    Before,
}

/// What an evaluation depended on.
#[derive(Debug, Clone, Default)]
pub struct Reads {
    pub fields: FieldSet,
    pub nodes: BTreeSet<NodeId>,
    /// Looked at recent events.
    pub events: bool,
    /// When the result may change although nothing happens.
    pub wake: Option<Micros>,
    /// Groups of data that went into it, directly or through other decisions.
    pub groups: BTreeSet<Sensitivity>,
}

impl Reads {
    pub fn wake_at(&mut self, at: Option<Micros>) {
        self.wake = match (self.wake, at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }

    pub fn include(&mut self, other: &Reads) {
        self.fields = self.fields.union(other.fields);
        self.nodes.extend(&other.nodes);
        self.events |= other.events;
        self.wake_at(other.wake);
        self.groups.extend(&other.groups);
    }
}

/// A decision, or a question of an event block, as it currently stands.
#[derive(Debug, Clone)]
pub struct Standing {
    pub possible: Possible,
    /// What is possible as long as answers that nothing backs do not count, where that makes a
    /// difference. Windows are only hidden for what is certain in this sense.
    pub strict: Option<Possible>,
    /// Its value, or why there is not a single one.
    pub result: Result<Value, Why>,
    pub reads: Reads,
    /// When a failed question may be put again.
    pub retry: Option<Micros>,
    /// Where the end comes from: the branch that holds, or the answer.
    pub via: Via,
    /// Its question, unless a branch holds. Its inputs have to be settled first.
    pub question: Option<Question>,
    /// Branches that are about something the window does not have, counted from 1.
    pub skipped: Vec<(usize, Vec<Cause>)>,
    /// Counts the different questions it has had.
    pub revision: u64,
    /// When the question last changed.
    pub since: Micros,
    /// The event that made it ask.
    pub event: EventId,
}

impl Default for Standing {
    /// Not looked at yet.
    fn default() -> Self {
        let nothing = Why::Idle(Vec::new());
        Self {
            possible: Possible::only(Err(nothing.clone())),
            strict: None,
            result: Err(nothing),
            reads: Reads::default(),
            retry: None,
            via: Via::Rule,
            question: None,
            skipped: Vec::new(),
            revision: 0,
            since: 0,
            event: 0,
        }
    }
}

impl Standing {
    pub fn state(&self) -> State {
        State::of(&self.result)
    }

    pub fn key(&self) -> Option<&Key> {
        self.question.as_ref().map(|question| &question.key)
    }

    /// Why its own question has no answer, if it has one to put.
    pub fn unanswered(&self) -> Option<&Why> {
        self.question.as_ref()?;
        self.possible.end.as_ref().err()
    }

    /// Its question, if that can be put but has not been.
    pub fn unasked(&self) -> Option<&Question> {
        let idle = matches!(self.unanswered(), Some(Why::Idle(_)));
        self.question.as_ref().filter(|_| idle)
    }

    fn settle(&mut self, branches: Vec<Candidate>, end: Result<Value, Why>) {
        self.possible = Possible { branches, end };
        self.result = self.possible.single();
    }
}

/// The inputs of a question as the provider may see them.
struct Inputs {
    shown: Vec<Projected>,
    /// Whether any of them is known.
    any: bool,
    /// Whether something was kept back.
    withheld: bool,
    /// Whether they stand on more than answers that nothing backs.
    backed: bool,
}

#[derive(Clone, Copy)]
pub struct Scene<'a> {
    /// The time by which questions are put and answered. Differs from the moment looked
    /// at when that lies in the past.
    pub clock: Micros,
    pub window: Option<WindowKey>,
    pub facts: &'a Facts,
    pub times: Times,
    pub previous: Option<(WindowKey, &'a Facts)>,
    pub session: &'a Facts,
    pub context: &'a Facts,
    pub nodes: &'a [Standing],
    pub lets: &'a [Standing],
    pub history: &'a History,
    pub reach: Reach,
    /// Leave out answers that nothing backs.
    pub strict: bool,
}

impl Scene<'_> {
    fn now(&self) -> Micros {
        self.reach.now
    }

    /// The value of something, or why there is not a single one.
    fn read(&self, what: &Ref, reads: &mut Reads) -> Result<Value, Why> {
        let since = |from: Option<Micros>| match from {
            Some(from) => Ok(Value::Duration(self.now().saturating_sub(from))),
            None => Err(Why::Missing(Reason::NotObserved)),
        };
        match what {
            Ref::Field(field) => {
                reads.fields.insert(*field);
                reads.groups.insert(field.sensitivity());
                match field {
                    FieldId::ObservedFor => since(Some(self.times.first_seen)),
                    FieldId::MappedFor => match self.times.mapped {
                        Mapped::No => Err(Why::Missing(Reason::NotSet)),
                        Mapped::Since(at) => since(Some(at)),
                        Mapped::Before => since(None),
                    },
                    field => match field.scope() {
                        Scope::Window => lookup(self.facts, *field),
                        Scope::Session => lookup(self.session, *field),
                        Scope::Context => lookup(self.context, *field),
                    },
                }
            }
            Ref::At(Moment::Window, field) => self.read(&Ref::Field(*field), reads),
            Ref::At(Moment::Previous, field) => {
                reads.groups.insert(field.sensitivity());
                match self.previous {
                    Some((_, facts)) => lookup(facts, *field),
                    None => Err(Why::Missing(Reason::NotSet)),
                }
            }
            Ref::Lifetime => {
                reads.groups.insert(Sensitivity::Basic);
                since(self.times.created)
            }
            Ref::Node(_) | Ref::Let(_) => self.standing(what, reads).unwrap().result.clone(),
            Ref::Measure(measure, query) => {
                reads.events = true;
                reads.groups.insert(Sensitivity::Basic);
                let window = self.window_of(query);
                let (number, expires) = self.history.measure(*measure, query, window, self.reach);
                reads.wake_at(expires);
                Ok(Value::Int(number))
            }
        }
    }

    /// What a name stands for at the moment, for explanations.
    pub fn show(&self, what: &Ref) -> String {
        match self.read(what, &mut Reads::default()) {
            Ok(value) => value.to_string(),
            Err(why) => why.to_string(),
        }
    }

    fn standing(&self, what: &Ref, reads: &mut Reads) -> Option<&Standing> {
        let standing = match what {
            Ref::Node(node) => {
                reads.nodes.insert(*node);
                &self.nodes[*node]
            }
            Ref::Let(number) => &self.lets[*number],
            _ => return None,
        };
        reads.groups.extend(&standing.reads.groups);
        Some(standing)
    }

    /// Compare something with whatever `check` stands for. A decision that is open is
    /// compared with each value it can still have.
    fn each(
        &self,
        what: &Ref,
        reads: &mut Reads,
        mut check: impl FnMut(&Value, &mut Reads) -> Truth,
    ) -> Truth {
        let Some(standing) = self.standing(what, reads) else {
            return match self.read(what, reads) {
                Ok(value) => check(&value, reads),
                Err(why) => Truth::unknown(what.clone(), why),
            };
        };
        let strict = standing.strict.as_ref().filter(|_| self.strict);
        let why = match (&standing.result, strict) {
            (Ok(value), None) => return check(value, reads),
            (Ok(value), Some(_)) => unproven(value),
            (Err(why), _) => why.clone(),
        };
        let possible = strict.unwrap_or(&standing.possible);
        match possible.test(|value| check(value, reads)) {
            Truth::Unknown(mut unknown) => {
                let what = what.clone();
                unknown.causes.insert(0, Cause { what, why });
                Truth::Unknown(unknown)
            }
            known => known,
        }
    }

    fn window_of(&self, query: &EventQuery) -> Option<WindowKey> {
        match query.of? {
            Moment::Window => self.window,
            Moment::Previous => self.previous.map(|(key, _)| key),
        }
    }

    /// Evaluate a condition without asking anything.
    pub fn eval(&self, cond: &Cond, reads: &mut Reads) -> Truth {
        // Everything is read, even behind a false part: a later change there may matter
        // for the explanation, and the cost is a few comparisons.
        match cond {
            Cond::All(items) => {
                let items: Vec<_> = items.iter().map(|item| self.eval(item, reads)).collect();
                Truth::all(items)
            }
            Cond::Any(items) => {
                let items: Vec<_> = items.iter().map(|item| self.eval(item, reads)).collect();
                Truth::any(items)
            }
            Cond::Not(item) => self.eval(item, reads).negate(),
            Cond::Test(test) => self.test(test, reads),
        }
    }

    fn test(&self, test: &Test, reads: &mut Reads) -> Truth {
        let redacted = || Truth::unknown(test.read.clone(), Why::Missing(Reason::Redacted));
        let decided = |outcome: Option<bool>| outcome.map_or_else(redacted, Truth::known);
        let is_clock = |what: &Ref| what.field().is_some_and(FieldId::is_clock);
        self.each(&test.read, reads, |left, reads| match (&test.check, left) {
            (Check::IsTrue, Value::Bool(value)) => Truth::known(*value),
            (Check::Value { op, value }, left) => {
                if let (Value::Duration(passed), Value::Duration(limit)) = (left, value)
                    && is_clock(&test.read)
                {
                    self.watch(*passed, *limit, reads);
                }
                decided(compare(left, *op, value))
            }
            (Check::Text { negated, pattern }, left) => {
                let found = match left {
                    Value::Redacted(redaction) => {
                        decided(redaction.tests.get(&test.check.key().unwrap()).copied())
                    }
                    left => Truth::known(left.as_str().is_some_and(|text| pattern.matches(text))),
                };
                if *negated { found.negate() } else { found }
            }
            (Check::Has(_), Value::Redacted(redaction)) => {
                decided(redaction.tests.get(&test.check.key().unwrap()).copied())
            }
            (Check::Has(item), Value::Set(items)) => Truth::known(items.contains(item)),
            (Check::Other { op, right }, left) => self.each(right, reads, |value, reads| {
                if let (Value::Duration(a), Value::Duration(b)) = (left, value) {
                    match (is_clock(&test.read), is_clock(right)) {
                        (true, false) => self.watch(*a, *b, reads),
                        (false, true) => self.watch(*b, *a, reads),
                        // Two clocks run side by side and never pass each other.
                        _ => {}
                    }
                }
                decided(compare(left, *op, value))
            }),
            // The checker lets no other combination through.
            (_, left) => Truth::unknown(
                test.read.clone(),
                Why::Missing(Reason::Unreadable(format!("unexpected {left}"))),
            ),
        })
    }

    /// A clock at `passed` compares differently once it reaches the limit, and again right
    /// after it.
    fn watch(&self, passed: Micros, limit: Micros, reads: &mut Reads) {
        let at = (self.now() - passed).checked_add(limit);
        let after = at.and_then(|at| at.checked_add(1));
        let next = [at, after].into_iter().flatten();
        reads.wake_at(next.filter(|at| *at > self.now()).min());
    }

    /// The same condition without the answers that nothing backs. It is unknown where they
    /// make the difference.
    pub fn eval_strictly(&self, cond: &Cond) -> Truth {
        self.strictly().eval(cond, &mut Reads::default())
    }

    fn strictly(&self) -> Self {
        Scene {
            strict: true,
            ..*self
        }
    }

    /// Work out one decision. The ones it uses must be up to date.
    pub fn decide(&self, node: &Node, id: NodeId, ledger: &Ledger) -> Standing {
        let mut result = Standing::default();
        for need in &node.requires {
            if !self.satisfied(need, &mut result.reads) {
                let reason = Reason::MissingContext(need.name().to_string());
                result.settle(Vec::new(), Err(Why::Missing(reason)));
                return result;
            }
        }
        let (branches, held) = self.branches(node, &mut result.reads, &mut result.skipped);
        let by_branch = held.is_some();
        let (end, backed) = match (held, &node.otherwise) {
            (Some((number, value)), _) => {
                result.via = Via::Branch(number);
                (Ok(value), true)
            }
            (None, Some(query)) => self.pose(query, Some(id), ledger, &mut result),
            (None, None) => (Err(Why::Missing(Reason::NoBranch)), true),
        };
        result.settle(branches, end);
        let mut nodes = result.reads.nodes.iter();
        if backed && nodes.all(|id| self.nodes[*id].strict.is_none()) {
            return result;
        }
        let mut reads = Reads::default();
        let strictly = self.strictly();
        let (branches, held) = strictly.branches(node, &mut reads, &mut Vec::new());
        let end = match (held, &result.possible.end) {
            (Some((_, value)), _) => Ok(value),
            // Nobody has put the question that comes after the branch.
            (None, Ok(value)) if by_branch || !backed => Err(unproven(value)),
            (None, end) => end.clone(),
        };
        // None of this becomes part of a question.
        reads.groups.clear();
        result.reads.include(&reads);
        let strict = Possible { branches, end };
        let same = strict == result.possible || strict.single().is_ok();
        result.strict = (!same).then_some(strict);
        result
    }

    /// The branches that may hold, down to the first one that does.
    fn branches(
        &self,
        node: &Node,
        reads: &mut Reads,
        skipped: &mut Vec<(usize, Vec<Cause>)>,
    ) -> (Vec<Candidate>, Option<(usize, Value)>) {
        let mut open = Vec::new();
        for (number, branch) in (1..).zip(&node.branches) {
            let value = branch.value.clone();
            match self.eval(&branch.when, reads) {
                Truth::True => return (open, Some((number, value))),
                Truth::False => {}
                Truth::Unknown(when) if when.may_hold() => open.push(Candidate {
                    number,
                    value,
                    when,
                }),
                Truth::Unknown(when) => skipped.push((number, when.causes)),
            }
        }
        (open, None)
    }

    /// A question that no branch comes before.
    pub fn ask(&self, query: &Arc<CompiledQuery>, ledger: &Ledger) -> Standing {
        let mut result = Standing::default();
        let (answer, _) = self.pose(query, None, ledger, &mut result);
        result.settle(Vec::new(), answer);
        result
    }

    /// Put a question together and look up where it stands. Tells the answer, or why there
    /// is none, and whether the answer is backed.
    fn pose(
        &self,
        query: &Arc<CompiledQuery>,
        id: Option<NodeId>,
        ledger: &Ledger,
        result: &mut Standing,
    ) -> (Result<Value, Why>, bool) {
        let unknown = |reason| (Err(Why::Missing(reason)), true);
        let model = ledger.model();
        let inputs = match self.project(query, model, &mut result.reads) {
            Ok(inputs) => inputs,
            // Without a model there is nothing to wait for.
            Err(_) if model.is_none() => return unknown(Reason::ModelDisabled),
            Err(why) => return (Err(why), true),
        };
        // Still tell a question without a basis from one without a model.
        if !inputs.any {
            return unknown(if inputs.withheld {
                Reason::NotAuthorized
            } else {
                Reason::NoEvidence
            });
        }
        let Some(model) = model else {
            return unknown(Reason::ModelDisabled);
        };
        let question = Question::new(query, inputs.shown, model);
        let (state, retry) = ledger.state(&question.key, self.clock);
        let backed = inputs.backed && ledger.is_proven(&question.key);
        result.via = ledger.via(&question.key, None);
        result.retry = retry;
        result.question = Some(question);
        (state.result(id.into_iter().collect()), backed)
    }

    fn satisfied(&self, need: &Need, reads: &mut Reads) -> bool {
        let mut known = |field: FieldId| self.read(&Ref::Field(field), reads).is_ok();
        match need {
            Need::Field(field) => known(*field),
            Need::Project => {
                let fields = FieldId::ALL.iter().copied();
                let context = fields.filter(|field| field.scope() == Scope::Context);
                // Read them all, so that any of them arriving is noticed.
                context.map(&mut known).fold(false, |any, one| any | one)
            }
        }
    }

    /// The inputs of a question, or why it cannot be put together yet.
    fn project(
        &self,
        query: &CompiledQuery,
        model: Option<&ModelPolicy>,
        reads: &mut Reads,
    ) -> Result<Inputs, Why> {
        let allowed = |groups: &BTreeSet<Sensitivity>| {
            model.is_none_or(|model| groups.is_subset(&model.allowed))
        };
        let mut inputs = Inputs {
            shown: Vec::new(),
            any: false,
            withheld: false,
            backed: true,
        };
        let (mut waiting, mut wants) = (None, Vec::new());
        for input in &query.inputs {
            let content = match &input.source {
                InputSource::Value(what) => {
                    let mut own = Reads::default();
                    let result = self.read(what, &mut own);
                    let permitted = allowed(&own.groups);
                    if !permitted {
                        // The answer cannot give away what the question did not contain.
                        own.groups.clear();
                    }
                    reads.include(&own);
                    Content::Fact(match result {
                        Err(Why::Pending(request)) => {
                            waiting.get_or_insert(request);
                            continue;
                        }
                        Err(Why::Idle(more)) => {
                            wants.extend(more);
                            continue;
                        }
                        // Keep quiet about whether there is something to keep quiet about.
                        _ if !permitted => {
                            inputs.withheld = true;
                            Fact::Missing(Reason::NotAuthorized)
                        }
                        Ok(value) => {
                            inputs.any = true;
                            inputs.backed &= !self.is_doubtful(what);
                            Fact::Known(shorten(value))
                        }
                        // The question stays the same whatever it can still be.
                        Err(Why::Missing(reason @ Reason::Ambiguous(_))) => {
                            Fact::Missing(Reason::Upstream(reason.code().to_string()))
                        }
                        Err(Why::Missing(reason)) => Fact::Missing(reason),
                        Err(Why::Failed(error)) => {
                            Fact::Missing(Reason::Upstream(error.code().to_string()))
                        }
                    })
                }
                InputSource::Events(events) => {
                    if !allowed(&[Sensitivity::Basic].into()) {
                        inputs.withheld = true;
                        Content::Fact(Fact::Missing(Reason::NotAuthorized))
                    } else {
                        reads.groups.insert(Sensitivity::Basic);
                        let titles = allowed(&[Sensitivity::Title].into());
                        if titles {
                            reads.groups.insert(Sensitivity::Title);
                        }
                        inputs.withheld |= !titles;
                        let lines = self.event_lines(events, titles);
                        inputs.any |= !lines.is_empty();
                        Content::Events(lines)
                    }
                }
            };
            inputs.shown.push(Projected {
                name: input.name.clone(),
                content,
            });
        }
        // All inputs are needed, so everything that is missing is asked at once.
        if !wants.is_empty() {
            return Err(Why::Idle(wants));
        }
        waiting.map_or(Ok(inputs), |request| Err(Why::Pending(request)))
    }

    /// Whether a decision has its value only by an answer that nothing backs.
    fn is_doubtful(&self, what: &Ref) -> bool {
        matches!(what, Ref::Node(id) if self.nodes[*id].strict.is_some())
    }

    fn event_lines(&self, query: &EventQuery, titles: bool) -> Vec<EventLine> {
        let mut names: HashMap<WindowKey, String> = HashMap::new();
        if let Some((key, _)) = self.previous {
            names.insert(key, "previous".to_string());
        }
        if let Some(key) = self.window {
            names.insert(key, "window".to_string());
        }
        let mut others = 0;
        let window = self.window_of(query);
        let mut lines: Vec<EventLine> = self
            .history
            .select(query, window, self.reach)
            .filter(|past| {
                use EventKind::*;
                !matches!(
                    past.event.kind,
                    Present | PropertyChanged | Restack | AppsChanged | ContextChanged | Reparent
                )
            })
            .map(|past| EventLine {
                ago_ms: (self.now() - past.event.at) / crate::core::facts::MILLISECOND,
                kind: past.event.kind,
                window: match past.event.window {
                    None => "none".to_string(),
                    Some(key) => names
                        .entry(key)
                        .or_insert_with(|| {
                            others += 1;
                            format!("other-{others}")
                        })
                        .clone(),
                },
                title: past.title.clone().filter(|_| titles).map(shorten),
                app: past.app.clone(),
                size: past
                    .size
                    .filter(|_| past.event.kind == EventKind::Configure),
            })
            .collect();
        let extra = lines.len().saturating_sub(MAX_EVENT_LINES);
        lines.drain(..extra);
        lines
    }
}

fn unproven(value: &Value) -> Why {
    Why::Missing(Reason::Unproven(value.to_string()))
}

fn lookup(facts: &Facts, field: FieldId) -> Result<Value, Why> {
    match facts.get(&field).map(|observation| &observation.fact) {
        Some(Fact::Known(value)) => Ok(value.clone()),
        Some(Fact::Missing(reason)) => Err(Why::Missing(reason.clone())),
        None => Err(Why::Missing(Reason::NotSet)),
    }
}

/// `None` when a recording left out what would be needed to tell.
fn compare(left: &Value, op: CmpOp, right: &Value) -> Option<bool> {
    let number = |value: &Value| match value {
        Value::Int(value) => Some(*value as f64),
        Value::Num(value) => Some(*value),
        Value::Id(value) => Some(f64::from(*value)),
        Value::Duration(value) => Some(*value as f64),
        _ => None,
    };
    if let (Value::Redacted(a), Value::Redacted(b)) = (left, right) {
        return Some((a.token == b.token) == (op == CmpOp::Eq));
    }
    if matches!(left, Value::Redacted(_)) || matches!(right, Value::Redacted(_)) {
        return None;
    }
    match (number(left), number(right)) {
        (Some(a), Some(b)) => a.partial_cmp(&b).map(|ordering| op.holds(ordering)),
        _ => Some((left == right) == (op == CmpOp::Eq)),
    }
}

pub(super) fn shorten(value: Value) -> Value {
    match value {
        Value::Str(text) if text.chars().count() > MAX_TEXT => {
            Value::Str(text.chars().take(MAX_TEXT).chain(['…']).collect())
        }
        // Questions are the same when their texts are, whatever rules make of the texts.
        Value::Redacted(redaction) => Value::Redacted(Redaction {
            token: redaction.short.unwrap_or(redaction.token),
            short: None,
            tests: BTreeMap::new(),
        }),
        value => value,
    }
}

/// The plain text of a field, for display.
pub fn text_of(facts: &Facts, field: FieldId) -> Option<String> {
    debug_assert_ne!(field.field_type(), FieldType::Set);
    let value = facts.get(&field).and_then(Observation::value)?;
    Some(match value {
        Value::Str(text) | Value::Sym(text) => text.clone(),
        value => value.to_string(),
    })
}
