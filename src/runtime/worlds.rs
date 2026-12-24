//! Whether things can be so that conditions come to what somebody wishes, going by the rules
//! alone.
//!
//! In a world every field has a value of its type or is not there, and every question has an
//! answer. The rules tell only so many worlds apart: of all widths, for instance, it is enough
//! to look at one below, one at and one above each number that they compare it with. The
//! search goes through these worlds condition by condition.
//!
//! It takes the fields for things that have nothing to do with each other, as if a window could
//! have one type in `wm.type` and another one in `wm.types`. So a world that it finds may be
//! impossible. But if it finds none, there is none.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::scene::{holds, number};
use crate::core::facts::{FieldId, Scope, Value};
use crate::dsl::v2::ast::{Ask, CmpOp};
use crate::dsl::v2::check::{
    Check, Compiled, Cond, LetDef, Need, Node, NodeId, Ref, Test, ValueType,
};
use crate::dsl::v2::text::Pattern;

/// How long to look for the answer to one question, by the search's own count of nanoseconds.
const PATIENCE: usize = 300_000_000;

/// What a condition can come to, with one bit for each. One about something that is not there
/// neither holds nor fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcomes(u8);

pub const HOLDS: Outcomes = Outcomes(1);
pub const FAILS: Outcomes = Outcomes(2);
pub const NEITHER: Outcomes = Outcomes(4);

impl Outcomes {
    fn of(holds: bool) -> Self {
        if holds { HOLDS } else { FAILS }
    }

    pub fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether some of the others are among them.
    fn may(self, others: Self) -> bool {
        self.0 & others.0 != 0
    }

    /// Whether all of them are among the others.
    fn must(self, others: Self) -> bool {
        self.0 & !others.0 == 0
    }

    fn is_open(self) -> bool {
        self.0.count_ones() > 1
    }

    fn not(self) -> Self {
        Self(self.0 & NEITHER.0 | (self.0 & HOLDS.0) << 1 | (self.0 & FAILS.0) >> 1)
    }

    /// What two conditions come to together if each comes to any of these.
    fn all(self, other: Self) -> Self {
        let neither = |one: Self, other: Self| one.may(NEITHER) && other.may(HOLDS.or(NEITHER));
        let neither = u8::from(neither(self, other) || neither(other, self)) * NEITHER.0;
        Self(self.0 & other.0 & HOLDS.0 | (self.0 | other.0) & FAILS.0 | neither)
    }

    fn any(self, other: Self) -> Self {
        self.not().all(other.not()).not()
    }

    /// The same if all that counts is whether it holds.
    fn or_fails(self) -> Self {
        if self.may(NEITHER) {
            Self(self.0 & HOLDS.0).or(FAILS)
        } else {
            self
        }
    }
}

/// What a world is wanted for.
#[derive(Debug, Clone, Copy)]
pub enum Wish<'a> {
    /// The condition comes to one of these.
    Comes(&'a Cond, Outcomes),
    /// There is what the decision requires.
    Met(NodeId),
    /// The condition comes to something else with another one of two answers.
    Differs {
        cond: &'a Cond,
        /// Whether it is the same if it fails and if it neither holds nor fails.
        only_holds: bool,
    },
}

impl<'a> Wish<'a> {
    /// What comes to the same, piece by piece, if every piece is granted. The smaller they are,
    /// the easier it is to see which of them clash.
    fn pieces(self) -> Vec<Self> {
        let Wish::Comes(cond, wanted) = self else {
            return vec![self];
        };
        let each = |items: &'a [Cond]| {
            let pieces = items.iter().map(|item| Wish::Comes(item, wanted).pieces());
            pieces.flatten().collect()
        };
        match cond {
            Cond::Not(item) => Wish::Comes(item, wanted.not()).pieces(),
            Cond::All(items) if [HOLDS, HOLDS.or(NEITHER)].contains(&wanted) => each(items),
            Cond::Any(items) if [FAILS, FAILS.or(NEITHER)].contains(&wanted) => each(items),
            _ => vec![self],
        }
    }

    fn condition(&self) -> Option<&'a Cond> {
        match self {
            Wish::Comes(cond, _) | Wish::Differs { cond, .. } => Some(cond),
            Wish::Met(_) => None,
        }
    }

    /// The decisions that it depends on.
    fn nodes(&self, program: &Compiled) -> BTreeSet<NodeId> {
        let tests = self.condition().into_iter().flat_map(Cond::tests);
        with_all_behind(program, tests.flat_map(nodes).collect())
    }

    /// The decisions that have to have what they require.
    fn needs<'p>(&self, program: &'p Compiled) -> impl Iterator<Item = &'p Need> {
        let this = match self {
            Wish::Met(id) => Some(*id),
            _ => None,
        };
        let nodes = this.into_iter().chain(self.nodes(program));
        nodes.flat_map(|id| &program.nodes[id].requires)
    }
}

/// There was more to look at than anybody wants to wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooMuch;

/// Which of these wishes cannot be granted together. That is as few of them as possible, in the
/// sense that they can as soon as one is left out, unless it takes too long to find out which.
/// `None` if there is a world that grants all.
pub fn against<'a>(
    program: &'a Compiled,
    lets: &'a [LetDef],
    wishes: Vec<Wish<'a>>,
) -> Result<Option<BTreeSet<usize>>, TooMuch> {
    let all = (0..wishes.len()).collect();
    let mut search = Search::new(program, lets, wishes);
    let Some(mut some) = search.run(&all)? else {
        return Ok(None);
    };
    for wish in some.clone() {
        let fewer = some.iter().copied().filter(|it| *it != wish).collect();
        if let Ok(Some(still)) = search.run(&fewer) {
            some = still;
        }
    }
    Ok(Some(some))
}

/// Whether there is a world in which a condition comes to something else if the question of
/// this decision, which it looks at, is answered differently.
pub fn makes_a_difference<'a>(
    program: &'a Compiled,
    lets: &'a [LetDef],
    asked: NodeId,
    cond: &'a Cond,
    only_holds: bool,
) -> Result<bool, TooMuch> {
    // An answer only counts if there is what the decision requires and no branch holds.
    let branches = program.nodes[asked].branches.iter();
    let branches = branches.map(|it| Wish::Comes(&it.when, FAILS.or(NEITHER)));
    let wishes = [Wish::Differs { cond, only_holds }, Wish::Met(asked)];
    let wishes: Vec<Wish> = wishes.into_iter().chain(branches).collect();
    let all = (0..wishes.len()).collect();
    let mut search = Search::new(program, lets, wishes);
    let answer = search.decisions[&asked].answer;
    let answers = search.things[answer].all.clone();
    let answers: Vec<usize> = answers.into_iter().filter(|it| *it != NOTHING).collect();
    // If each answer is as good as the next one, they are all the same.
    let mut result = Ok(false);
    for pair in answers.windows(2) {
        search.answers = Some((answer, [pair[0], pair[1]]));
        match search.run(&all) {
            Ok(None) => return Ok(true),
            Ok(Some(_)) => {}
            Err(TooMuch) => result = Err(TooMuch),
        }
    }
    result
}

/// These decisions and all that they are made by. What a question passes on is not among them.
pub fn with_all_behind(program: &Compiled, mut nodes: BTreeSet<NodeId>) -> BTreeSet<NodeId> {
    // Decisions come after the ones they use, so one pass backwards finds them all.
    for (id, node) in program.nodes.iter().enumerate().rev() {
        if nodes.contains(&id) {
            nodes.extend(&node.nodes);
        }
    }
    nodes
}

/// Decisions that a comparison names.
fn nodes(test: &Test) -> impl Iterator<Item = NodeId> {
    test.sides().filter_map(|side| match side {
        Ref::Node(id) => Some(*id),
        _ => None,
    })
}

fn type_of(program: &Compiled, lets: &[LetDef], what: &Ref) -> ValueType {
    match what {
        Ref::Field(field) | Ref::At(_, field) => ValueType::of(*field),
        Ref::Node(id) => program.nodes[*id].ty.clone(),
        Ref::Lifetime => ValueType::Duration,
        Ref::Measure(..) => ValueType::Int,
        Ref::Let(number) => {
            let query = &lets[*number].query;
            match query.ask {
                Ask::Choose => ValueType::Sym(query.options.clone()),
                Ask::Decide => ValueType::Bool,
                Ask::Score => ValueType::Num,
            }
        }
    }
}

/// The fields one of which has to be there.
fn fields(need: &Need) -> Vec<FieldId> {
    let context = |field: &FieldId| field.scope() == Scope::Context;
    match need {
        Need::Project => FieldId::ALL.iter().copied().filter(context).collect(),
        Need::Field(field) => vec![*field],
    }
}

/// One of the things that something can be, as far as the rules can tell.
#[derive(Debug, Clone, PartialEq)]
enum Is {
    Nothing,
    Value(Value),
    /// A set, or a text that no rule names. What it contains or matches is another matter.
    Other,
}

/// Whatever can be missing has that for its first value.
const NOTHING: usize = 0;
/// Whether a text matches a pattern.
const YES: usize = 0;
const NO: usize = 1;

/// Something that conditions depend on. Its values go by their numbers.
#[derive(Debug, Default)]
struct Thing {
    values: Vec<Is>,
    /// The ones it can have in the first place.
    all: Vec<usize>,
    /// The ones that are left.
    can: Vec<usize>,
    /// The decision that comes to this, so that there is no choice.
    decision: Option<NodeId>,
    /// The text or set that this says more about, or else itself.
    about: usize,
    /// If it says whether a text matches a pattern.
    pattern: Option<Pattern>,
    /// If it is a text: whether it matches each of these patterns.
    patterns: Vec<usize>,
}

/// What a thing is found by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Ref(Ref),
    /// What the question of a decision is answered.
    Answer(NodeId),
    /// How two things compare, given one of two answers.
    Between(Ref, Ref, usize),
    /// Whether a text matches a pattern, or a set contains an item.
    Detail(Ref, String),
}

#[derive(Debug)]
struct Decision {
    /// What its question is answered.
    answer: usize,
    /// The number of the value that each branch gives.
    branches: Vec<usize>,
}

/// What a comparison comes to.
#[derive(Debug)]
struct Comparison {
    /// What it reads, with the outcome for each value where that settles it.
    sides: Vec<(usize, Vec<Option<Outcomes>>)>,
    /// What tells otherwise, given one of two answers, with the outcome for each value.
    rest: Option<([usize; 2], Vec<Outcomes>)>,
}

/// Something to look at part by part, with the values that make up each part.
type Split = (usize, Vec<Vec<usize>>);

struct Search<'a> {
    program: &'a Compiled,
    lets: &'a [LetDef],
    /// Pieces of wishes, each with the number of the whole.
    wishes: Vec<(usize, Wish<'a>)>,
    /// All that each piece depends on, apart from decisions.
    behind: Vec<BTreeSet<usize>>,
    things: Vec<Thing>,
    numbers: HashMap<Key, usize>,
    decisions: BTreeMap<NodeId, Decision>,
    comparisons: HashMap<*const Test, Comparison>,
    /// The answer to one question, and two values of it to compare.
    answers: Option<(usize, [usize; 2])>,
    work: Cell<usize>,
}

impl<'a> Search<'a> {
    fn new(program: &'a Compiled, lets: &'a [LetDef], wishes: Vec<Wish<'a>>) -> Self {
        let nodes = wishes.iter().flat_map(|wish| wish.nodes(program));
        let nodes: BTreeSet<NodeId> = nodes.collect();
        let branches = nodes.iter().flat_map(|id| &program.nodes[*id].branches);
        let conditions = wishes.iter().filter_map(Wish::condition);
        let conditions = conditions.chain(branches.map(|branch| &branch.when));
        let tests: Vec<&Test> = conditions.flat_map(Cond::tests).collect();
        let needs = wishes.iter().flat_map(|wish| wish.needs(program));
        let required: Vec<Ref> = needs.flat_map(fields).map(Ref::Field).collect();
        let mut checks: HashMap<&Ref, Vec<&Check>> = HashMap::new();
        for test in &tests {
            checks.entry(&test.read).or_default().push(&test.check);
        }
        let wishes = wishes.into_iter().map(Wish::pieces).enumerate();
        let pieces =
            wishes.flat_map(|(whole, pieces)| pieces.into_iter().map(move |it| (whole, it)));
        let mut search = Self {
            program,
            lets,
            wishes: pieces.collect(),
            behind: Vec::new(),
            things: Vec::new(),
            numbers: HashMap::new(),
            decisions: BTreeMap::new(),
            comparisons: HashMap::new(),
            answers: None,
            work: Cell::new(0),
        };
        let checks = |what: &Ref| checks.get(what).map_or(&[][..], Vec::as_slice);
        for what in &required {
            search.add_ref(what, checks(what));
        }
        for id in nodes {
            search.add_decision(id, checks(&Ref::Node(id)));
        }
        for test in tests {
            for side in test.sides() {
                search.add_ref(side, checks(side));
            }
            let comparison = search.comparison(test);
            search.comparisons.insert(test, comparison);
        }
        let behind = search
            .wishes
            .iter()
            .map(|(_, wish)| search.all_behind(wish));
        search.behind = behind.collect();
        search
    }

    /// The number of a thing, which is a new one unless there is one by this key.
    fn add(&mut self, key: Key, thing: impl FnOnce() -> Thing) -> usize {
        if let Some(number) = self.numbers.get(&key) {
            return *number;
        }
        let number = self.things.len();
        let mut thing = thing();
        if thing.all.is_empty() {
            thing.all = (0..thing.values.len()).collect();
        }
        thing.about = match &key {
            Key::Detail(what, _) => self.numbers[&Key::Ref(what.clone())],
            _ => number,
        };
        self.things.push(thing);
        self.numbers.insert(key, number);
        number
    }

    fn add_ref(&mut self, what: &Ref, checks: &[&Check]) {
        let ty = type_of(self.program, self.lets, what);
        self.add(Key::Ref(what.clone()), || Thing {
            values: values(&ty, what, checks),
            ..Thing::default()
        });
    }

    fn add_decision(&mut self, id: NodeId, checks: &[&Check]) {
        let node = &self.program.nodes[id];
        let own = node.branches.iter().map(|branch| Check::Value {
            op: CmpOp::Eq,
            value: branch.value.clone(),
        });
        let own: Vec<Check> = own.collect();
        let checks: Vec<&Check> = checks.iter().copied().chain(&own).collect();
        let values = values(&node.ty, &Ref::Node(id), &checks);
        self.add(Key::Ref(Ref::Node(id)), || Thing {
            values: values.clone(),
            decision: Some(id),
            ..Thing::default()
        });
        let is_answer = |number: &usize| match (&node.otherwise, &values[*number]) {
            (_, Is::Nothing) => true,
            (Some(query), Is::Value(Value::Sym(name))) => query.options.contains(name),
            (otherwise, _) => otherwise.is_some(),
        };
        let answer = self.add(Key::Answer(id), || Thing {
            all: (0..values.len()).filter(is_answer).collect(),
            values: values.clone(),
            ..Thing::default()
        });
        let number = |value: &Value| {
            let value = Is::Value(value.clone());
            values.iter().position(|other| *other == value).unwrap()
        };
        let branches = node.branches.iter();
        let branches = branches.map(|branch| number(&branch.value)).collect();
        self.decisions.insert(id, Decision { answer, branches });
    }

    fn comparison(&mut self, test: &Test) -> Comparison {
        let sides = test.sides().map(|side| {
            let thing = self.numbers[&Key::Ref(side.clone())];
            let values = self.things[thing].values.iter();
            let outcomes = values.map(|value| match (value, &test.check) {
                (Is::Nothing, _) => Some(NEITHER),
                (_, Check::Other { .. }) => None,
                (Is::Value(value), check) => holds(check, value).map(Outcomes::of),
                (Is::Other, Check::Text { negated, pattern }) if pattern.exact().is_some() => {
                    Some(Outcomes::of(*negated))
                }
                (Is::Other, _) => None,
            });
            (thing, outcomes.collect())
        });
        let sides = sides.collect();
        let rest = match &test.check {
            Check::Other { op, right } => Some(self.between(&test.read, *op, right)),
            Check::Text { negated, pattern } if pattern.exact().is_none() => {
                Some(self.detail(&test.read, pattern.literal(), Some(pattern), *negated))
            }
            Check::Has(item) => Some(self.detail(&test.read, item, None, false)),
            _ => None,
        };
        Comparison { sides, rest }
    }

    /// How two things compare. Nobody knows what one has to do with the other, so any way is
    /// possible, but it is the same one for every comparison of the two.
    fn between(&mut self, left: &Ref, op: CmpOp, right: &Ref) -> ([usize; 2], Vec<Outcomes>) {
        let key = |answer| Key::Between(right.clone(), left.clone(), answer);
        let is_turned = self.numbers.contains_key(&key(0));
        let (first, second) = if is_turned {
            (right, left)
        } else {
            (left, right)
        };
        let orders = [Ordering::Less, Ordering::Equal, Ordering::Greater];
        let has_order = matches!(
            type_of(self.program, self.lets, left),
            ValueType::Int | ValueType::Num | ValueType::Duration
        );
        let all = match (left == right, has_order) {
            (true, _) => vec![1],
            (false, true) => vec![0, 1, 2],
            // They are the same, or they are not.
            (false, false) => vec![0, 1],
        };
        // Another answer can only change what decisions come to.
        let is_fixed = ![left, right].iter().any(|it| matches!(it, Ref::Node(_)));
        let things = [0, 1].map(|answer| {
            let answer = if is_fixed { 0 } else { answer };
            let key = Key::Between(first.clone(), second.clone(), answer);
            self.add(key, || Thing {
                values: vec![Is::Other; orders.len()],
                all: all.clone(),
                ..Thing::default()
            })
        });
        let outcomes = orders.map(|order| {
            let order = if is_turned { order.reverse() } else { order };
            Outcomes::of(op.holds(order))
        });
        (things, outcomes.into())
    }

    /// Whether a text matches a pattern, or a set contains an item.
    fn detail(
        &mut self,
        what: &Ref,
        name: &str,
        pattern: Option<&Pattern>,
        negated: bool,
    ) -> ([usize; 2], Vec<Outcomes>) {
        let before = self.things.len();
        let thing = self.add(Key::Detail(what.clone(), name.to_string()), || Thing {
            values: vec![Is::Other; 2],
            all: match pattern.is_some_and(Pattern::is_any) {
                true => vec![YES],
                false => vec![YES, NO],
            },
            pattern: pattern.cloned(),
            ..Thing::default()
        });
        if thing == before && pattern.is_some() {
            let about = self.things[thing].about;
            self.things[about].patterns.push(thing);
        }
        let outcomes = [!negated, negated].map(Outcomes::of);
        ([thing; 2], outcomes.into())
    }

    fn all_behind(&self, wish: &Wish) -> BTreeSet<usize> {
        let nodes = wish.nodes(self.program);
        let answers = nodes.iter().map(|id| self.decisions[id].answer);
        let needs = wish.needs(self.program).flat_map(fields);
        let needs = needs.map(|field| self.field(field));
        let mut found: BTreeSet<usize> = answers.chain(needs).collect();
        let branches = nodes
            .iter()
            .flat_map(|id| &self.program.nodes[*id].branches);
        let conditions = branches.map(|branch| &branch.when).chain(wish.condition());
        for test in conditions.flat_map(Cond::tests) {
            let comparison = &self.comparisons[&std::ptr::from_ref(test)];
            let sides = comparison.sides.iter().map(|(thing, _)| thing);
            let rest = comparison.rest.iter().flat_map(|(things, _)| things);
            found.extend(sides.chain(rest).map(|thing| self.things[*thing].about));
        }
        found
    }

    fn field(&self, field: FieldId) -> usize {
        self.numbers[&Key::Ref(Ref::Field(field))]
    }

    /// Which of these wishes cannot be granted together, or `None` if there is a world that
    /// grants them. The things are left the way they are in it.
    fn run(&mut self, wishes: &BTreeSet<usize>) -> Result<Option<BTreeSet<usize>>, TooMuch> {
        for thing in &mut self.things {
            thing.can = thing.all.clone();
        }
        let pieces = self.wishes.iter().enumerate();
        let pieces = pieces.filter(|(_, (whole, _))| wishes.contains(whole));
        let pieces: Vec<usize> = pieces.map(|(piece, _)| piece).collect();
        let some = self.find(&pieces)?;
        Ok(some.map(|some| some.into_iter().map(|piece| self.wishes[piece].0).collect()))
    }

    /// Keep count of what takes time, in roughly the nanoseconds that it takes. A clock would
    /// come to something else each time.
    fn spend(&self, time: usize) {
        self.work.set(self.work.get() + time);
    }

    /// The same for pieces of wishes, in what is left of the worlds.
    fn find(&mut self, wishes: &[usize]) -> Result<Option<BTreeSet<usize>>, TooMuch> {
        if self.work.get() > PATIENCE {
            return Err(TooMuch);
        }
        let mut views = vec![View::new(self, 0, None)];
        if self.answers.is_some() {
            views.push(View::new(self, 1, views.first()));
        }
        let mut open = Vec::new();
        for &number in wishes {
            match views[0].grants(&self.wishes[number].1, views.last().unwrap()) {
                Some(true) => {}
                Some(false) => return Ok(Some([number].into())),
                None => open.push(number),
            }
        }
        let Some(&first) = open.first() else {
            return Ok(None);
        };
        let (thing, parts) = match &self.wishes[first].1 {
            Wish::Met(id) => views[0].split_needs(&self.program.nodes[*id]).unwrap(),
            Wish::Comes(cond, _) | Wish::Differs { cond, .. } => {
                let mut views = views.iter();
                let open = views.find(|view| view.comes(cond).is_open());
                open.unwrap().split(cond)
            }
        };
        let mut against = BTreeSet::new();
        for part in parts {
            let before = self.narrow(thing, part);
            let Some(some) = self.find(&open)? else {
                return Ok(None);
            };
            for (thing, can) in before.into_iter().rev() {
                self.things[thing].can = can;
            }
            // If this has nothing to do with it, the other parts are no better.
            let about = self.things[thing].about;
            if !some.iter().any(|wish| self.behind[*wish].contains(&about)) {
                return Ok(Some(some));
            }
            against.extend(some);
        }
        Ok(Some(against))
    }

    /// Leave only some values of a thing, and what goes with them. Returns what has changed,
    /// with the values that there were.
    fn narrow(&mut self, thing: usize, part: Vec<usize>) -> Vec<(usize, Vec<usize>)> {
        let mut before = vec![(thing, std::mem::replace(&mut self.things[thing].can, part))];
        let mut done = 0;
        while let Some(&(thing, _)) = before.get(done) {
            done += 1;
            let settled = &self.things[thing];
            let (Some(pattern), &[matches]) = (&settled.pattern, &settled.can[..]) else {
                continue;
            };
            let mut changes = Vec::new();
            for &other in &self.things[settled.about].patterns {
                let its = &self.things[other];
                if other == thing || its.can.len() < 2 {
                    continue;
                }
                self.spend(500);
                let its = its.pattern.as_ref().unwrap();
                // A text that matches a pattern matches all that cover it, and none that no
                // such text can match.
                changes.extend(match matches {
                    YES if its.covers(pattern) => Some((other, YES)),
                    YES if !its.meets(pattern) => Some((other, NO)),
                    NO if pattern.covers(its) => Some((other, NO)),
                    _ => None,
                });
            }
            for (other, only) in changes {
                let can = std::mem::replace(&mut self.things[other].can, vec![only]);
                before.push((other, can));
            }
        }
        before
    }
}

/// The worlds that are left, all with one of two answers.
struct View<'s> {
    search: &'s Search<'s>,
    answer: usize,
    /// What decisions can come to, by number.
    values: BTreeMap<NodeId, Vec<usize>>,
    /// Decisions that can come to something else than with the first of the answers.
    differ: BTreeSet<NodeId>,
}

impl<'s> View<'s> {
    fn new(search: &'s Search<'s>, answer: usize, first: Option<&Self>) -> Self {
        let mut view = Self {
            search,
            answer,
            values: BTreeMap::new(),
            differ: BTreeSet::new(),
        };
        for (&id, decision) in &search.decisions {
            let node = &search.program.nodes[id];
            let values = view.decide(node, decision);
            view.values.insert(id, values);
            if first.is_some_and(|first| view.decides_otherwise(first, node, decision)) {
                view.differ.insert(id);
            }
        }
        view
    }

    /// Whether a decision can still come to something else than with the first of the answers.
    fn decides_otherwise(&self, first: &Self, node: &Node, decision: &Decision) -> bool {
        if self.can(decision.answer) != first.can(decision.answer) {
            return true;
        }
        for branch in &node.branches {
            if self.comes_otherwise(first, &branch.when) {
                return true;
            }
            if self.comes(&branch.when) == HOLDS {
                break;
            }
        }
        false
    }

    /// The same for a condition. Without this all that has nothing to do with the answer would
    /// be gone through.
    fn comes_otherwise(&self, first: &Self, cond: &Cond) -> bool {
        let comes = self.comes(cond);
        if !comes.is_open() && comes == first.comes(cond) {
            return false;
        }
        match cond {
            Cond::All(items) | Cond::Any(items) => {
                items.iter().any(|item| self.comes_otherwise(first, item))
            }
            Cond::Not(item) => self.comes_otherwise(first, item),
            Cond::Test(test) => nodes(test).any(|id| self.differ.contains(&id)),
        }
    }

    fn can(&self, thing: usize) -> &[usize] {
        if let Some(id) = self.search.things[thing].decision {
            return &self.values[&id];
        }
        match &self.search.answers {
            Some((asked, answers)) if *asked == thing => {
                std::slice::from_ref(&answers[self.answer])
            }
            _ => &self.search.things[thing].can,
        }
    }

    fn is_there(&self, thing: usize) -> Outcomes {
        let can = self.can(thing).iter();
        can.fold(Outcomes(0), |found, value| {
            found.or(Outcomes::of(*value != NOTHING))
        })
    }

    /// Whether there is what a decision requires.
    fn met(&self, node: &Node) -> Outcomes {
        let needs = node.requires.iter().map(|need| {
            let fields = fields(need).into_iter();
            let there = fields.map(|field| self.is_there(self.search.field(field)));
            there.fold(FAILS, Outcomes::any)
        });
        needs.fold(HOLDS, Outcomes::all)
    }

    fn decide(&self, node: &Node, decision: &Decision) -> Vec<usize> {
        self.search.spend(100);
        let asked = self.search.answers.map(|(asked, _)| asked);
        if asked == Some(decision.answer) {
            // The other wishes see to it that this is what counts.
            return self.can(decision.answer).to_vec();
        }
        let met = self.met(node);
        let mut values = BTreeSet::new();
        values.extend(met.may(FAILS).then_some(NOTHING));
        if met.may(HOLDS) {
            let mut is_open = true;
            for (branch, value) in node.branches.iter().zip(&decision.branches) {
                let comes = self.comes(&branch.when);
                values.extend(comes.may(HOLDS).then_some(*value));
                is_open &= comes != HOLDS;
                if !is_open {
                    break;
                }
            }
            if is_open {
                values.extend(self.can(decision.answer));
            }
        }
        values.into_iter().collect()
    }

    /// What a condition can come to, at most. Once it is a single outcome, that is certain.
    fn comes(&self, cond: &Cond) -> Outcomes {
        let test = match cond {
            Cond::All(items) => {
                let items = items.iter().map(|item| self.comes(item));
                return items.fold(HOLDS, Outcomes::all);
            }
            Cond::Any(items) => {
                let items = items.iter().map(|item| self.comes(item));
                return items.fold(FAILS, Outcomes::any);
            }
            Cond::Not(item) => return self.comes(item).not(),
            Cond::Test(test) => test,
        };
        let comparison = &self.search.comparisons[&Arc::as_ptr(test)];
        let mut found = Outcomes(0);
        let mut is_open = true;
        for (thing, outcomes) in &comparison.sides {
            let can = self.can(*thing);
            self.search.spend(20 + can.len());
            for value in can {
                found = found.or(outcomes[*value].unwrap_or(Outcomes(0)));
            }
            is_open &= can.iter().any(|value| outcomes[*value].is_none());
        }
        if let (Some((things, outcomes)), true) = (&comparison.rest, is_open) {
            let can = self.can(things[self.answer]).iter();
            found = can.fold(found, |found, value| found.or(outcomes[*value]));
        }
        found
    }

    /// Whether a wish is granted in all worlds that are left, or in none.
    fn grants(&self, wish: &Wish, other: &View) -> Option<bool> {
        let (comes, wanted) = match wish {
            Wish::Comes(cond, wanted) => (self.comes(cond), *wanted),
            Wish::Met(id) => (self.met(&self.search.program.nodes[*id]), HOLDS),
            Wish::Differs { cond, only_holds } => {
                let comes = [self, other].map(|view| match only_holds {
                    true => view.comes(cond).or_fails(),
                    false => view.comes(cond),
                });
                return match comes {
                    [one, two] if !one.may(two) => Some(true),
                    [one, two] if !one.is_open() && !two.is_open() => Some(false),
                    _ if !other.comes_otherwise(self, cond) => Some(false),
                    _ => None,
                };
            }
        };
        match (comes.must(wanted), comes.may(wanted)) {
            (true, _) => Some(true),
            (_, false) => Some(false),
            _ => None,
        }
    }

    /// Something to look at part by part, to find out what an open condition comes to.
    fn split(&self, cond: &Cond) -> Split {
        let test = match cond {
            Cond::All(items) | Cond::Any(items) => {
                let open = items.iter().find(|item| self.comes(item).is_open());
                return self.split(open.unwrap());
            }
            Cond::Not(item) => return self.split(item),
            Cond::Test(test) => test,
        };
        let comparison = &self.search.comparisons[&Arc::as_ptr(test)];
        for (thing, outcomes) in &comparison.sides {
            let parts = parts(self.can(*thing), |value| outcomes[value]);
            if parts.len() > 1 {
                return match self.search.things[*thing].decision {
                    Some(id) => self.split_decision(id, parts),
                    None => (*thing, parts),
                };
            }
        }
        let (things, outcomes) = comparison.rest.as_ref().unwrap();
        let thing = things[self.answer];
        (thing, parts(self.can(thing), |value| Some(outcomes[value])))
    }

    /// The same for what a decision comes to. These are its parts if that is up to the answer.
    fn split_decision(&self, id: NodeId, parts: Vec<Vec<usize>>) -> Split {
        let node = &self.search.program.nodes[id];
        if let Some(split) = self.split_needs(node) {
            return split;
        }
        let mut branches = node.branches.iter().map(|branch| &branch.when);
        let open = branches.find(|when| {
            let comes = self.comes(when);
            comes.is_open() && comes.may(HOLDS)
        });
        match open {
            Some(when) => self.split(when),
            None => (self.search.decisions[&id].answer, parts),
        }
    }

    /// The same for what a decision requires, if that is open.
    fn split_needs(&self, node: &Node) -> Option<Split> {
        if !self.met(node).is_open() {
            return None;
        }
        let fields = node.requires.iter().flat_map(fields);
        let mut things = fields.map(|field| self.search.field(field));
        let open = things.find(|thing| self.is_there(*thing).is_open())?;
        let is_there = |value| Some(Outcomes::of(value != NOTHING));
        Some((open, parts(self.can(open), is_there)))
    }
}

/// Values that come to the same go together. Those that are not there come last.
fn parts(can: &[usize], outcome: impl Fn(usize) -> Option<Outcomes>) -> Vec<Vec<usize>> {
    let mut parts: Vec<(Option<Outcomes>, Vec<usize>)> = Vec::new();
    for &value in can {
        let comes = outcome(value);
        match parts.iter_mut().find(|(other, _)| *other == comes) {
            Some((_, part)) => part.push(value),
            None => parts.push((comes, vec![value])),
        }
    }
    parts.sort_by_key(|(comes, _)| *comes == Some(NEITHER));
    parts.into_iter().map(|(_, part)| part).collect()
}

/// What something of this type can be, as far as these comparisons can tell.
fn values(ty: &ValueType, what: &Ref, checks: &[&Check]) -> Vec<Is> {
    let named = checks.iter().filter_map(|check| match check {
        Check::Value { value, .. } => Some(value),
        _ => None,
    });
    let numbers: Vec<f64> = named.filter_map(number).collect();
    let mut other = None;
    let values: Vec<Value> = match ty {
        ValueType::Bool => [true, false].map(Value::Bool).into(),
        ValueType::Sym(names) => names.iter().map(|name| Value::sym(name.as_str())).collect(),
        ValueType::Num => shares(&numbers).into_iter().map(Value::Num).collect(),
        ValueType::Int => {
            // Nothing happens less often than never.
            let is_count = matches!(what, Ref::Measure(..));
            let least = if is_count { 0.0 } else { i64::MIN as f64 };
            let numbers = whole(&numbers, least, i64::MAX as f64).into_iter();
            numbers.map(|it| Value::Int(it as i64)).collect()
        }
        ValueType::Duration => {
            let numbers = whole(&numbers, 0.0, u64::MAX as f64).into_iter();
            numbers.map(|it| Value::Duration(it as u64)).collect()
        }
        ValueType::Id => {
            let numbers = whole(&numbers, 0.0, u32::MAX as f64).into_iter();
            numbers.map(|it| Value::Id(it as u32)).collect()
        }
        ValueType::Str => {
            other = Some(Is::Other);
            let texts = checks.iter().filter_map(|check| match check {
                Check::Text { pattern, .. } => pattern.exact(),
                _ => None,
            });
            let texts: BTreeSet<&str> = texts.collect();
            texts.into_iter().map(Value::str).collect()
        }
        ValueType::Set => {
            other = Some(Is::Other);
            Vec::new()
        }
    };
    let values = values.into_iter().map(Is::Value).chain(other);
    [Is::Nothing].into_iter().chain(values).collect()
}

/// Whole numbers that make all the difference: the ones that are named, and the next ones on
/// both sides that a comparison can tell from them.
fn whole(named: &[f64], least: f64, most: f64) -> Vec<f64> {
    let around = |it: &f64| [it.next_down().floor(), *it, it.next_up().ceil()];
    let found = named.iter().flat_map(around).chain([0.0]);
    let found = found.filter(|it| it.fract() == 0.0 && (least..=most).contains(it));
    let mut found: Vec<f64> = found.collect();
    found.sort_by(f64::total_cmp);
    found.dedup();
    found
}

/// The same for scores: the ones that are named, the lowest, the highest and one between any two.
fn shares(named: &[f64]) -> Vec<f64> {
    let found = named.iter().copied().chain([0.0, 1.0]);
    let mut found: Vec<f64> = found.filter(|it| (0.0..=1.0).contains(it)).collect();
    found.sort_by(f64::total_cmp);
    found.dedup();
    let between = found.windows(2).map(|pair| (pair[0] + pair[1]) / 2.0);
    let between: Vec<f64> = between.collect();
    found.extend(between);
    found
}

#[cfg(test)]
mod tests {
    use super::super::random::{self, Random, Shape};
    use super::super::scene::compare;
    use super::*;
    use crate::core::facts::MILLISECOND;

    /// A world the way the proofs in `formal/` have it: what there is, and what questions are
    /// answered. What decisions come to follows from that.
    type World = HashMap<Key, Option<Value>>;

    fn comes(world: &World, cond: &Cond) -> Option<bool> {
        let settle = |items: &[Cond], settles: bool| {
            let items: Vec<_> = items.iter().map(|item| comes(world, item)).collect();
            match items.contains(&Some(settles)) {
                true => Some(settles),
                false if items.contains(&None) => None,
                false => Some(!settles),
            }
        };
        match cond {
            Cond::All(items) => settle(items, false),
            Cond::Any(items) => settle(items, true),
            Cond::Not(item) => comes(world, item).map(|holds| !holds),
            Cond::Test(test) => {
                let value = |what: &Ref| world[&Key::Ref(what.clone())].as_ref();
                let left = value(&test.read)?;
                let holds = match &test.check {
                    Check::Other { op, right } => compare(left, *op, value(right)?),
                    check => holds(check, left),
                };
                Some(holds.unwrap())
            }
        }
    }

    fn is_met(world: &World, node: &Node) -> bool {
        let is_there = |field: &FieldId| world[&Key::Ref(Ref::Field(*field))].is_some();
        let mut needs = node.requires.iter();
        needs.all(|need| fields(need).iter().any(is_there))
    }

    fn decide(world: &World, id: NodeId, node: &Node) -> Option<Value> {
        let holds = |cond| comes(world, cond) == Some(true);
        match node.branches.iter().find(|branch| holds(&branch.when)) {
            _ if !is_met(world, node) => None,
            Some(branch) => Some(branch.value.clone()),
            None => world[&Key::Answer(id)].clone(),
        }
    }

    /// Every way things can be that some conditions look at. To go through all of them takes
    /// nothing but patience, and so it is what the search is compared with.
    struct Worlds<'a> {
        program: &'a Compiled,
        nodes: BTreeSet<NodeId>,
        choices: Vec<(Key, Vec<Option<Value>>)>,
        /// Whether the search can tell all of them apart.
        is_simple: bool,
    }

    impl<'a> Worlds<'a> {
        fn of(program: &'a Compiled, lets: &[LetDef], wishes: &[Wish]) -> Self {
            let nodes = wishes.iter().flat_map(|wish| wish.nodes(program));
            let nodes: BTreeSet<NodeId> = nodes.collect();
            let branches = nodes.iter().flat_map(|id| &program.nodes[*id].branches);
            let conditions = wishes.iter().filter_map(Wish::condition);
            let conditions = conditions.chain(branches.map(|branch| &branch.when));
            let mut checks: HashMap<Ref, Vec<&Check>> = HashMap::new();
            for test in conditions.flat_map(Cond::tests) {
                for side in test.sides() {
                    checks.entry(side.clone()).or_default().push(&test.check);
                }
            }
            let needs = wishes.iter().flat_map(|wish| wish.needs(program));
            let required = needs.flat_map(fields).map(Ref::Field);
            for what in required.chain(nodes.iter().copied().map(Ref::Node)) {
                checks.entry(what).or_default();
            }
            let is_simple = checks.values().all(|checks| {
                let inexact = |check: &&&Check| match check {
                    Check::Text { pattern, .. } => pattern.exact().is_none(),
                    _ => false,
                };
                let patterns = checks
                    .iter()
                    .filter(inexact)
                    .filter_map(|check| check.key());
                // Three patterns can be too much for a text when any two are not.
                patterns.collect::<BTreeSet<_>>().len() < 3
                    && !checks.iter().any(|it| matches!(it, Check::Other { .. }))
            });
            let mut choices = Vec::new();
            for (what, checks) in &checks {
                let ty = type_of(program, lets, what);
                let mut values = values(&ty, checks);
                // Besides its name, one thing to know about the project is as good as another.
                let is_needed = match what {
                    Ref::Field(FieldId::ProjectName | FieldId::ProjectGoal) => true,
                    Ref::Field(field) => field.scope() != Scope::Context,
                    _ => false,
                };
                if checks.is_empty() && !is_needed {
                    values.clear();
                }
                let key = match what {
                    Ref::Node(id) => Key::Answer(*id),
                    _ => Key::Ref(what.clone()),
                };
                let can = |value: &Value| match (what, value) {
                    (Ref::Node(id), value) => match (&program.nodes[*id].otherwise, value) {
                        (Some(query), Value::Sym(name)) => query.options.contains(name),
                        (otherwise, _) => otherwise.is_some(),
                    },
                    _ => true,
                };
                let values = values.into_iter().filter(can).map(Some);
                choices.push((key, [None].into_iter().chain(values).collect()));
            }
            Self {
                program,
                nodes,
                choices,
                is_simple,
            }
        }

        fn number(&self) -> usize {
            let numbers = self.choices.iter().map(|(_, values)| values.len());
            numbers.fold(1, usize::saturating_mul)
        }

        /// All that this finds, in an order in which the first of the choices changes fastest.
        fn map<T>(&self, look: impl Fn(&World) -> T) -> Vec<T> {
            let world = |mut number: usize| {
                let mut world = World::new();
                for (key, values) in &self.choices {
                    world.insert(key.clone(), values[number % values.len()].clone());
                    number /= values.len();
                }
                for &id in &self.nodes {
                    let value = decide(&world, id, &self.program.nodes[id]);
                    world.insert(Key::Ref(Ref::Node(id)), value);
                }
                look(&world)
            };
            (0..self.number()).map(world).collect()
        }
    }

    /// One of all the values that these comparisons cannot tell apart.
    fn values(ty: &ValueType, checks: &[&Check]) -> Vec<Value> {
        let texts = [
            "alpha", "alpha a", "alpha b", "gamma", "delta", "abcde", "zz", "Calc", "Vim",
        ];
        let sets = [&[][..], &["Game"], &["Office"], &["Game", "Office"]];
        let set = |items: &[&str]| Value::Set(items.iter().map(|&it| it.to_string()).collect());
        let share = |number: u32| Value::Num(f64::from(number) / 100.0);
        let values: Vec<Value> = match ty {
            ValueType::Bool => [true, false].map(Value::Bool).into(),
            ValueType::Int => (0..=300).map(Value::Int).collect(),
            ValueType::Num => {
                let small = [0.000_01, 0.000_001].map(Value::Num);
                (0..=100).map(share).chain(small).collect()
            }
            ValueType::Duration => {
                let times = (0..=1100).map(|it| it * MILLISECOND);
                times.map(Value::Duration).collect()
            }
            ValueType::Id => [1, 2].map(Value::Id).into(),
            ValueType::Str => texts.map(Value::str).into(),
            ValueType::Set => sets.map(set).into(),
            ValueType::Sym(names) => names.iter().map(|it| Value::sym(it.as_str())).collect(),
        };
        let is_compared = checks.iter().any(|it| matches!(it, Check::Other { .. }));
        let mut seen = Vec::new();
        let mut found = Vec::new();
        for (number, value) in values.into_iter().enumerate() {
            let comes: Vec<Option<bool>> = checks.iter().map(|it| holds(it, &value)).collect();
            let kind = (comes, is_compared.then_some(number.min(3)));
            if !seen.contains(&kind) {
                seen.push(kind);
                found.push(value);
            }
        }
        found
    }

    /// All conditions of the rules and decisions, and all that these are made of.
    fn conditions(program: &Compiled) -> Vec<&Cond> {
        let rules = program.rules.iter().map(|rule| &rule.condition);
        let branches = program.nodes.iter().flat_map(|node| &node.branches);
        let mut found: Vec<&Cond> = rules.chain(branches.map(|it| &it.when)).collect();
        let mut done = 0;
        while let Some(&cond) = found.get(done) {
            done += 1;
            match cond {
                Cond::All(items) | Cond::Any(items) => found.extend(items),
                Cond::Not(item) => found.push(item),
                Cond::Test(_) => {}
            }
        }
        found
    }

    /// More worlds than this are too many to go through.
    const MOST: usize = 5_000;

    #[test]
    fn the_search_finds_what_there_is_in_all_worlds() {
        let mut seen = BTreeMap::new();
        for seed in 0..random::runs(2000) {
            let mut random = Random(seed);
            let shape = Shape {
                deep: random.chance(30),
                blocks: false,
                ..Shape::EVERYTHING
            };
            let (text, program) = random::program(&mut random, shape);
            let conditions = conditions(&program);
            let outcomes = [
                HOLDS,
                FAILS,
                NEITHER,
                HOLDS.or(FAILS),
                HOLDS.or(NEITHER),
                FAILS.or(NEITHER),
            ];
            let wish = |random: &mut Random| match program.nodes.len() as u64 {
                nodes @ 1.. if random.chance(15) => Wish::Met(random.below(nodes) as usize),
                _ => Wish::Comes(random.one(&conditions), random.one(&outcomes)),
            };
            let wishes: Vec<Wish> = (0..1 + random.below(6))
                .map(|_| wish(&mut random))
                .collect();
            let worlds = Worlds::of(&program, &[], &wishes);
            if worlds.number() > MOST {
                continue;
            }
            // For each world, which of the wishes it grants.
            let granted = worlds.map(|world| {
                let grants = wishes.iter().map(|wish| match wish {
                    Wish::Met(id) => is_met(world, &program.nodes[*id]),
                    Wish::Comes(cond, wanted) => wanted.may(match comes(world, cond) {
                        Some(holds) => Outcomes::of(holds),
                        None => NEITHER,
                    }),
                    Wish::Differs { .. } => unreachable!(),
                });
                grants.collect::<Vec<bool>>()
            });
            let all: BTreeSet<Vec<bool>> = granted.into_iter().collect();
            let can = |some: &mut dyn Iterator<Item = &usize>| {
                let some: Vec<&usize> = some.collect();
                all.iter()
                    .any(|granted| some.iter().all(|it| granted[**it]))
            };
            let place = || format!("seed {seed}: {wishes:#?}\n{text}");
            let kind = match against(&program, &[], wishes.clone()).unwrap() {
                Some(some) => {
                    assert!(!can(&mut some.iter()), "{some:?} {}", place());
                    for left_out in some.iter().filter(|_| worlds.is_simple) {
                        let mut fewer = some.iter().filter(|it| *it != left_out);
                        assert!(can(&mut fewer), "{some:?} {left_out} {}", place());
                    }
                    ["against one", "against two", "against more"][some.len().min(3) - 1]
                }
                None if worlds.is_simple => {
                    assert!(
                        can(&mut (0..wishes.len()).collect::<Vec<_>>().iter()),
                        "{}",
                        place()
                    );
                    "possible"
                }
                None => "possible as far as it can tell",
            };
            *seen.entry(kind).or_insert(0) += 1;
        }
        println!("{seen:?}");
        assert!(
            seen.len() == 5 && seen.values().all(|&count| count >= 10),
            "{seen:?}"
        );
    }

    #[test]
    fn the_search_finds_every_difference_that_an_answer_makes() {
        let mut seen = BTreeMap::new();
        for seed in 0..random::runs(4000) {
            let mut random = Random(seed);
            let shape = Shape {
                deep: random.chance(30),
                blocks: false,
                ..Shape::EVERYTHING
            };
            let (text, program) = random::program(&mut random, shape);
            let cond = random.one(&conditions(&program));
            let wish = Wish::Comes(cond, HOLDS);
            let mut worlds = Worlds::of(&program, &[], &[wish]);
            let asks = |id: &NodeId| program.nodes[*id].otherwise.is_some();
            let asked: Vec<NodeId> = worlds.nodes.iter().copied().filter(asks).collect();
            if worlds.number() > MOST || asked.is_empty() {
                continue;
            }
            let asked = random.one(&asked);
            let only_holds = random.chance(50);
            // The worlds that differ in nothing but this answer come one after the other.
            let is_other = |(key, _): &(Key, _)| *key != Key::Answer(asked);
            worlds.choices.sort_by_key(is_other);
            let outcomes = worlds.map(|world| match comes(world, cond) {
                Some(true) => HOLDS,
                None if !only_holds => NEITHER,
                _ => FAILS,
            });
            let mut same = outcomes.chunks(worlds.choices[0].1.len());
            // The first one is that there is no answer.
            let differs = same.any(|same| same[1..].iter().any(|it| *it != same[1]));
            let found = makes_a_difference(&program, &[], asked, cond, only_holds).unwrap();
            let place = || format!("seed {seed}: {asked} {only_holds} {cond:?}\n{text}");
            assert!(found || !differs, "{}", place());
            assert!(!found || differs || !worlds.is_simple, "{}", place());
            *seen.entry((found, differs)).or_insert(0) += 1;
        }
        println!("{seen:?}");
    }
}
