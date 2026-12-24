//! One situation as conditions see it: a window at some moment, what surrounds it, and the
//! decisions made about it so far. Reading leaves a trace of what was read, which is how a
//! later change finds out whom it concerns.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::history::{History, Reach};
use super::ledger::{Key, Ledger, Question};
use super::logic::{Next, Truth, Why};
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
    pub state: State,
    /// Whether it may hide windows: it follows from facts, or from answers of a model with a
    /// record that backs them.
    pub proven: bool,
    pub reads: Reads,
    /// When idle: the decisions to ask next, possibly itself.
    pub wants: Vec<NodeId>,
    /// When a failed question may be put again.
    pub retry: Option<Micros>,
    pub via: Via,
    /// Its question, once all inputs are settled.
    pub question: Option<Question>,
    /// Branches passed over because an input is missing, counted from 1.
    pub skipped: Vec<(usize, Vec<super::logic::Cause>)>,
    /// Counts the different questions it has had.
    pub revision: u64,
    /// When the question last changed.
    pub since: Micros,
    /// The event that made it ask.
    pub event: EventId,
}

impl Standing {
    pub fn new(state: State) -> Self {
        Self {
            state,
            proven: true,
            reads: Reads::default(),
            wants: Vec::new(),
            retry: None,
            via: Via::Rule,
            question: None,
            skipped: Vec::new(),
            revision: 0,
            since: 0,
            event: 0,
        }
    }

    pub fn key(&self) -> Option<&Key> {
        self.question.as_ref().map(|question| &question.key)
    }
}

/// Why a question cannot be put together yet.
enum Blocked {
    Wait(RequestId),
    Ask(Vec<NodeId>),
}

enum Got {
    Value(Value),
    Not(Why),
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
    /// Take decisions that are not proven for unknown.
    pub strict: bool,
}

impl Scene<'_> {
    fn now(&self) -> Micros {
        self.reach.now
    }

    fn read(&self, what: &Ref, reads: &mut Reads) -> Got {
        let since = |from: Option<Micros>| match from {
            Some(from) => Got::Value(Value::Duration(self.now().saturating_sub(from))),
            None => Got::Not(Why::Missing(Reason::NotObserved)),
        };
        match what {
            Ref::Field(field) => {
                reads.fields.insert(*field);
                reads.groups.insert(field.sensitivity());
                match field {
                    FieldId::ObservedFor => since(Some(self.times.first_seen)),
                    FieldId::MappedFor => match self.times.mapped {
                        Mapped::No => Got::Not(Why::Missing(Reason::NotSet)),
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
                    None => Got::Not(Why::Missing(Reason::NotSet)),
                }
            }
            Ref::Lifetime => {
                reads.groups.insert(Sensitivity::Basic);
                since(self.times.created)
            }
            Ref::Node(node) => {
                reads.nodes.insert(*node);
                self.standing(&self.nodes[*node], reads)
            }
            Ref::Let(number) => self.standing(&self.lets[*number], reads),
            Ref::Measure(measure, query) => {
                reads.events = true;
                reads.groups.insert(Sensitivity::Basic);
                let window = self.window_of(query);
                let (number, expires) = self.history.measure(*measure, query, window, self.reach);
                reads.wake_at(expires);
                Got::Value(Value::Int(number))
            }
        }
    }

    /// What a name stands for at the moment, for explanations.
    pub fn show(&self, what: &Ref) -> String {
        match self.read(what, &mut Reads::default()) {
            Got::Value(value) => value.to_string(),
            Got::Not(why) => why.to_string(),
        }
    }

    fn standing(&self, standing: &Standing, reads: &mut Reads) -> Got {
        reads.groups.extend(&standing.reads.groups);
        match (&standing.state, Why::of(&standing.state, &standing.wants)) {
            (State::Ready(value), _) if self.strict && !standing.proven => {
                Got::Not(Why::Missing(Reason::Unproven(value.to_string())))
            }
            (State::Ready(value), _) => Got::Value(value.clone()),
            (_, why) => Got::Not(why.unwrap()),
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
        let unknown = |what: &Ref, why| Truth::unknown(what.clone(), why);
        let left = match self.read(&test.read, reads) {
            Got::Value(value) => value,
            Got::Not(why) => return unknown(&test.read, why),
        };
        let is_clock = |what: &Ref| what.field().is_some_and(FieldId::is_clock);
        if let (Value::Duration(passed), Check::Value { value, .. }) = (&left, &test.check)
            && let Value::Duration(limit) = value
            && is_clock(&test.read)
        {
            self.watch(*passed, *limit, reads);
        }
        let redacted = |known: Option<&bool>| match known {
            Some(&matches) => Truth::known(matches),
            None => unknown(&test.read, Why::Missing(Reason::Redacted)),
        };
        match (&test.check, left) {
            (Check::IsTrue, Value::Bool(value)) => Truth::known(value),
            (Check::Value { op, value }, left) => compare(&left, *op, value).map_or_else(
                || unknown(&test.read, Why::Missing(Reason::Redacted)),
                Truth::known,
            ),
            (Check::Text { negated, pattern }, left) => {
                let found = match &left {
                    Value::Redacted(redaction) => {
                        redacted(redaction.tests.get(&test.check.key().unwrap()))
                    }
                    left => Truth::known(left.as_str().is_some_and(|text| pattern.matches(text))),
                };
                if *negated { found.negate() } else { found }
            }
            (Check::Has(_), Value::Redacted(redaction)) => {
                redacted(redaction.tests.get(&test.check.key().unwrap()))
            }
            (Check::Has(item), Value::Set(items)) => Truth::known(items.contains(item)),
            (Check::Other { op, right }, left) => match self.read(right, reads) {
                Got::Not(why) => unknown(right, why),
                Got::Value(value) => {
                    if let (Value::Duration(a), Value::Duration(b)) = (&left, &value) {
                        match (is_clock(&test.read), is_clock(right)) {
                            (true, false) => self.watch(*a, *b, reads),
                            (false, true) => self.watch(*b, *a, reads),
                            // Two clocks run side by side and never pass each other.
                            _ => {}
                        }
                    }
                    compare(&left, *op, &value).map_or_else(
                        || unknown(&test.read, Why::Missing(Reason::Redacted)),
                        Truth::known,
                    )
                }
            },
            // The checker lets no other combination through.
            (_, left) => unknown(
                &test.read,
                Why::Missing(Reason::Unreadable(format!("unexpected {left}"))),
            ),
        }
    }

    /// A clock at `passed` compares differently once it reaches the limit, and again right
    /// after it.
    fn watch(&self, passed: Micros, limit: Micros, reads: &mut Reads) {
        let at = (self.now() - passed).checked_add(limit);
        let after = at.and_then(|at| at.checked_add(1));
        let next = [at, after].into_iter().flatten();
        reads.wake_at(next.filter(|at| *at > self.now()).min());
    }

    /// The same condition without the answers that are not proven. It is unknown where they
    /// make the difference.
    pub fn eval_proven(&self, cond: &Cond) -> Truth {
        let strict = Scene {
            strict: true,
            ..*self
        };
        strict.eval(cond, &mut Reads::default())
    }

    /// Work out one decision. The ones it uses must be up to date.
    pub fn decide(&self, node: &Node, id: NodeId, ledger: &Ledger) -> Standing {
        let mut result = Standing::new(State::Unknown(Reason::NoBranch));
        for need in &node.requires {
            if !self.satisfied(need, &mut result.reads) {
                result.state = State::Unknown(Reason::MissingContext(need.name().to_string()));
                return result;
            }
        }
        for (number, branch) in node.branches.iter().enumerate() {
            let number = number + 1;
            let truth = self.eval(&branch.when, &mut result.reads);
            let differs = |other| std::mem::discriminant(&truth) != std::mem::discriminant(&other);
            if result.reads.nodes.iter().any(|id| !self.nodes[*id].proven)
                && differs(self.eval_proven(&branch.when))
            {
                result.proven = false;
            }
            match truth {
                Truth::True => {
                    result.state = State::Ready(branch.value.clone());
                    result.via = Via::Branch(number);
                    return result;
                }
                Truth::False => {}
                // It was known at the time, so passing over the branch would be a guess.
                Truth::Unknown(unknown) if unknown.lost().is_some() => {
                    result.state = State::Unknown(unknown.lost().unwrap().clone());
                    result.skipped.push((number, unknown.causes));
                    return result;
                }
                // Missing for good: this branch cannot be the first one to hold.
                Truth::Unknown(unknown) if !unknown.may_be_true => {
                    result.skipped.push((number, unknown.causes));
                }
                Truth::Unknown(unknown) => match unknown.next() {
                    Next::Wait(request) => {
                        result.state = State::Pending(request);
                        return result;
                    }
                    Next::Ask(wants) => {
                        result.state = State::Idle;
                        result.wants = wants;
                        return result;
                    }
                    Next::Stuck => result.skipped.push((number, unknown.causes)),
                },
            }
        }
        if let Some(query) = &node.otherwise {
            self.pose(query, Some(id), ledger, &mut result);
        }
        result
    }

    /// Put a question together and look up where it stands.
    pub fn pose(
        &self,
        query: &Arc<CompiledQuery>,
        id: Option<NodeId>,
        ledger: &Ledger,
        result: &mut Standing,
    ) {
        let Some(model) = ledger.model() else {
            // Still tell a question without a basis from one without a model.
            let known = self.project(query, None, &mut result.reads);
            result.state = State::Unknown(match known {
                Ok((_, false, _)) => Reason::NoEvidence,
                _ => Reason::ModelDisabled,
            });
            return;
        };
        match self.project(query, Some(model), &mut result.reads) {
            Err(Blocked::Wait(request)) => result.state = State::Pending(request),
            Err(Blocked::Ask(wants)) => {
                result.state = State::Idle;
                result.wants = wants;
            }
            Ok((_, false, withheld)) => {
                result.state = State::Unknown(if withheld {
                    Reason::NotAuthorized
                } else {
                    Reason::NoEvidence
                });
            }
            Ok((inputs, true, _)) => {
                let question = Question::new(query, inputs, model);
                let (state, retry) = ledger.state(&question.key, self.clock);
                if state == State::Idle {
                    result.wants = id.into_iter().collect();
                }
                result.state = state;
                result.proven &= ledger.is_proven(&question.key);
                result.via = ledger.via(&question.key, None);
                result.retry = retry;
                result.question = Some(question);
            }
        }
    }

    fn satisfied(&self, need: &Need, reads: &mut Reads) -> bool {
        let mut known =
            |field: FieldId| matches!(self.read(&Ref::Field(field), reads), Got::Value(_));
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

    /// The inputs as the provider may see them, whether any of them is known, and whether
    /// something was kept back.
    fn project(
        &self,
        query: &CompiledQuery,
        model: Option<&ModelPolicy>,
        reads: &mut Reads,
    ) -> Result<(Vec<Projected>, bool, bool), Blocked> {
        let allowed = |groups: &BTreeSet<Sensitivity>| {
            model.is_none_or(|model| groups.is_subset(&model.allowed))
        };
        let (mut inputs, mut any, mut withheld) = (Vec::new(), false, false);
        let (mut waiting, mut wants) = (None, Vec::new());
        for input in &query.inputs {
            let content = match &input.source {
                InputSource::Value(what) => {
                    let mut own = Reads::default();
                    let got = self.read(what, &mut own);
                    let permitted = allowed(&own.groups);
                    if !permitted {
                        // The answer cannot give away what the question did not contain.
                        own.groups.clear();
                    }
                    reads.include(&own);
                    Content::Fact(match got {
                        // Keep quiet about whether there is something to keep quiet about.
                        Got::Value(_) | Got::Not(Why::Missing(_)) if !permitted => {
                            withheld = true;
                            Fact::Missing(Reason::NotAuthorized)
                        }
                        Got::Value(value) => {
                            any = true;
                            Fact::Known(shorten(value))
                        }
                        Got::Not(Why::Missing(reason)) => Fact::Missing(reason),
                        Got::Not(Why::Failed(error)) => {
                            Fact::Missing(Reason::Upstream(error.code().to_string()))
                        }
                        Got::Not(Why::Pending(request)) => {
                            waiting.get_or_insert(request);
                            continue;
                        }
                        Got::Not(Why::Idle(more)) => {
                            wants.extend(more);
                            continue;
                        }
                    })
                }
                InputSource::Events(events) => {
                    if !allowed(&[Sensitivity::Basic].into()) {
                        withheld = true;
                        Content::Fact(Fact::Missing(Reason::NotAuthorized))
                    } else {
                        reads.groups.insert(Sensitivity::Basic);
                        let titles = allowed(&[Sensitivity::Title].into());
                        if titles {
                            reads.groups.insert(Sensitivity::Title);
                        }
                        withheld |= !titles;
                        let lines = self.event_lines(events, titles);
                        any |= !lines.is_empty();
                        Content::Events(lines)
                    }
                }
            };
            inputs.push(Projected {
                name: input.name.clone(),
                content,
            });
        }
        // All inputs are needed, so everything that is missing is asked at once.
        if !wants.is_empty() {
            return Err(Blocked::Ask(wants));
        }
        if let Some(request) = waiting {
            return Err(Blocked::Wait(request));
        }
        Ok((inputs, any, withheld))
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

fn lookup(facts: &Facts, field: FieldId) -> Got {
    match facts.get(&field).map(|observation| &observation.fact) {
        Some(Fact::Known(value)) => Got::Value(value.clone()),
        Some(Fact::Missing(reason)) => Got::Not(Why::Missing(reason.clone())),
        None => Got::Not(Why::Missing(Reason::NotSet)),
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
