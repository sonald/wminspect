//! What comparisons come to, kept from one look at a window to the next.
//!
//! Hardly any change makes a comparison come out differently: a window that is moved about
//! stays wider than one pixel. So the engine notes for each window what the comparisons of
//! decisions and rules came to: yes, no or open. After a change it repeats the ones that read
//! what has changed, and only where one comes out differently there is more to do.
//!
//! A condition is put together from these notes in a few steps, without looking at any value.
//! Reasons are not noted: why a condition is open and what to ask is left to the interpreter
//! in `scene.rs`. So is all that has to do with clocks and recent events, which changes by
//! itself.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use super::logic::Truth;
use crate::core::facts::{FieldId, FieldSet, Scope};
use crate::dsl::v2::check::{Compiled, Cond, InputSource, Moment, Need, NodeId, Ref, Test};

/// What a comparison or a condition comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Yes,
    No,
    /// There is no telling, or not yet.
    Open,
}

impl Outcome {
    pub fn of(truth: &Truth) -> Self {
        match truth {
            Truth::True => Self::Yes,
            Truth::False => Self::No,
            Truth::Unknown(_) => Self::Open,
        }
    }
}

/// One step of a condition. The steps work on a stack of outcomes.
#[derive(Debug, Clone, Copy)]
enum Step {
    Compare(usize),
    Not,
    /// The last two outcomes become one.
    All,
    Any,
}

/// Outcomes that the stack can hold.
const STACK: usize = u64::BITS as usize;

/// Where the steps of a condition are.
#[derive(Debug, Clone, Copy)]
pub struct Code {
    from: usize,
    to: usize,
}

/// A comparison, however many conditions make it.
#[derive(Debug)]
struct Comparison {
    test: Arc<Test>,
    /// Whose conditions make it, as numbers of `Table::conditions`.
    users: Vec<usize>,
}

#[derive(Debug)]
pub struct Table {
    comparisons: Vec<Comparison>,
    steps: Vec<Step>,
    /// The conditions of each decision, and after the last one those of the rules. Nothing for
    /// a condition that can change by itself.
    conditions: Vec<Vec<Option<Code>>>,
    /// Comparisons by the field that they read, and by the decision.
    of_field: Vec<Vec<usize>>,
    of_node: Vec<Vec<usize>>,
    /// Everything that decisions and rules read, whether it is noted or not.
    pub fields: FieldSet,
}

/// Numbers of comparisons by their text.
type Known<'a> = HashMap<&'a str, Vec<usize>>;

/// What the comparisons came to for one window. Nothing for those that nobody has made.
#[derive(Debug, Default)]
pub struct Notes(Vec<Cell<Option<Outcome>>>);

impl Table {
    pub fn new(program: &Compiled) -> Self {
        let mut table = Self {
            comparisons: Vec::new(),
            steps: Vec::new(),
            conditions: Vec::new(),
            of_field: vec![Vec::new(); FieldId::ALL.len()],
            of_node: vec![Vec::new(); program.nodes.len()],
            fields: fields(program),
        };
        let mut known = HashMap::new();
        for (user, node) in program.nodes.iter().enumerate() {
            let conditions = node.branches.iter().map(|branch| &branch.when);
            let codes = conditions.map(|cond| table.write(cond, user, &mut known));
            let codes = codes.collect();
            table.conditions.push(codes);
        }
        let rules = program.rules.iter().map(|rule| &rule.condition);
        let codes = rules.map(|cond| table.write(cond, program.nodes.len(), &mut known));
        let codes = codes.collect();
        table.conditions.push(codes);
        table
    }

    /// The steps of a condition, unless it can change by itself or takes too high a stack.
    fn write<'a>(&mut self, cond: &'a Cond, user: usize, known: &mut Known<'a>) -> Option<Code> {
        let is_steady = |what: &Ref| match what {
            Ref::Field(field) | Ref::At(Moment::Window, field) => !field.is_clock(),
            Ref::Node(_) => true,
            _ => false,
        };
        let tests = cond.tests();
        if !tests.into_iter().flat_map(Test::sides).all(is_steady) {
            return None;
        }
        let from = self.steps.len();
        if self.add(cond, user, known) > STACK {
            self.steps.truncate(from);
            return None;
        }
        let to = self.steps.len();
        Some(Code { from, to })
    }

    /// Returns how many outcomes the stack has to hold.
    fn add<'a>(&mut self, cond: &'a Cond, user: usize, known: &mut Known<'a>) -> usize {
        let (items, both) = match cond {
            Cond::Test(test) => {
                let number = self.number(test, user, known);
                self.steps.push(Step::Compare(number));
                return 1;
            }
            Cond::Not(item) => {
                let height = self.add(item, user, known);
                self.steps.push(Step::Not);
                return height;
            }
            Cond::All(items) => (items, Step::All),
            Cond::Any(items) => (items, Step::Any),
        };
        let mut height = 0;
        for (position, item) in items.iter().enumerate() {
            let before = usize::from(position > 0);
            height = height.max(before + self.add(item, user, known));
            self.steps.extend((position > 0).then_some(both));
        }
        height
    }

    /// The number of a comparison, which is the same wherever it is made.
    fn number<'a>(&mut self, test: &'a Arc<Test>, user: usize, known: &mut Known<'a>) -> usize {
        let alike = known.entry(&test.text).or_default();
        let is_same = |number: &usize| {
            let other = &self.comparisons[*number].test;
            other.read == test.read && other.check == test.check
        };
        let number = alike.iter().copied().find(is_same).unwrap_or_else(|| {
            let number = self.comparisons.len();
            alike.push(number);
            self.comparisons.push(Comparison {
                test: test.clone(),
                users: Vec::new(),
            });
            for what in test.sides() {
                match what {
                    Ref::Node(id) => self.of_node[*id].push(number),
                    _ => {
                        let field = what.field().unwrap();
                        self.of_field[field as usize].push(number);
                    }
                }
            }
            number
        });
        let users = &mut self.comparisons[number].users;
        if users.last() != Some(&user) {
            users.push(user);
        }
        number
    }

    pub fn code(&self, user: usize, condition: usize) -> Option<Code> {
        self.conditions[user][condition]
    }

    /// The comparisons of a condition in the order they are written.
    pub fn comparisons(&self, code: Code) -> impl Iterator<Item = usize> {
        let steps = self.steps[code.from..code.to].iter();
        steps.filter_map(|step| match step {
            Step::Compare(number) => Some(*number),
            _ => None,
        })
    }

    /// What a condition comes to. Comparisons that nobody has made yet are made and noted.
    pub fn run(
        &self,
        code: Code,
        notes: &Notes,
        mut compare: impl FnMut(usize, &Test) -> Outcome,
    ) -> Outcome {
        // Two stacks with their top in the lowest bit: what holds, and what fails.
        let (mut yes, mut no) = (0u64, 0u64);
        for step in &self.steps[code.from..code.to] {
            (yes, no) = match *step {
                Step::Compare(number) => {
                    let note = &notes.0[number];
                    let outcome = note.get().unwrap_or_else(|| {
                        let outcome = compare(number, &self.comparisons[number].test);
                        note.set(Some(outcome));
                        outcome
                    });
                    let holds = u64::from(outcome == Outcome::Yes);
                    let fails = u64::from(outcome == Outcome::No);
                    (yes << 1 | holds, no << 1 | fails)
                }
                Step::Not => {
                    let settled = (yes | no) & 1;
                    (yes ^ settled, no ^ settled)
                }
                Step::All => (yes >> 1 & (yes | !1), no >> 1 | no & 1),
                Step::Any => (yes >> 1 | yes & 1, no >> 1 & (no | !1)),
            };
        }
        match (yes & 1, no & 1) {
            (1, _) => Outcome::Yes,
            (_, 1) => Outcome::No,
            _ => Outcome::Open,
        }
    }

    /// Repeat the comparisons that read one of these fields, and note who has to look again.
    pub fn fields_changed(
        &self,
        changed: FieldSet,
        notes: &Notes,
        compare: impl Fn(&Test) -> Outcome,
        concerned: &mut BTreeSet<usize>,
    ) {
        for field in changed.intersection(self.fields).iter() {
            let numbers = &self.of_field[field as usize];
            self.renew(numbers, false, notes, &compare, concerned);
        }
    }

    /// The same after a decision has changed. If some of the answers behind it are not backed,
    /// comparisons do not tell all that has.
    pub fn decision_changed(
        &self,
        id: NodeId,
        in_doubt: bool,
        notes: &Notes,
        compare: impl Fn(&Test) -> Outcome,
        concerned: &mut BTreeSet<usize>,
    ) {
        self.renew(&self.of_node[id], in_doubt, notes, &compare, concerned);
    }

    fn renew(
        &self,
        numbers: &[usize],
        always: bool,
        notes: &Notes,
        compare: impl Fn(&Test) -> Outcome,
        concerned: &mut BTreeSet<usize>,
    ) {
        for &number in numbers {
            let note = &notes.0[number];
            let comparison = &self.comparisons[number];
            let stays = match note.get() {
                // Nobody has made it, so nobody goes by it.
                None => continue,
                // The reason may be another one. Whoever is concerned makes it again.
                Some(Outcome::Open) => {
                    note.set(None);
                    false
                }
                before => {
                    note.set(Some(compare(&comparison.test)));
                    note.get() == before
                }
            };
            if !stays || always {
                concerned.extend(&comparison.users);
            }
        }
    }
}

impl Notes {
    pub fn new(table: &Table) -> Self {
        Self(vec![Cell::new(None); table.comparisons.len()])
    }

    pub fn forget(&mut self) {
        self.0.fill(Cell::new(None));
    }

    /// Whether a comparison holds, if that is settled.
    pub fn settled(&self, number: usize) -> Option<bool> {
        match self.0[number].get()? {
            Outcome::Yes => Some(true),
            Outcome::No => Some(false),
            Outcome::Open => None,
        }
    }

    /// Comparisons that have been made, with what they came to.
    #[cfg(test)]
    pub fn made<'a>(&'a self, table: &'a Table) -> impl Iterator<Item = (&'a Test, Outcome)> {
        let comparisons = table.comparisons.iter().zip(&self.0);
        comparisons.filter_map(|(it, note)| Some((&*it.test, note.get()?)))
    }
}

/// The fields that decisions and rules read.
fn fields(program: &Compiled) -> FieldSet {
    let branches = program.nodes.iter().flat_map(|node| &node.branches);
    let branches = branches.map(|branch| &branch.when);
    let conditions = branches.chain(program.rules.iter().map(|rule| &rule.condition));
    let compared = conditions.flat_map(|cond| cond.tests().into_iter().flat_map(Test::sides));
    let questions = program.nodes.iter().flat_map(|node| &node.otherwise);
    let inputs = questions.flat_map(|query| &query.inputs);
    let inputs = inputs.filter_map(|input| match &input.source {
        InputSource::Value(what) => Some(what),
        InputSource::Events(_) => None,
    });
    let needs = program.nodes.iter().flat_map(|node| &node.requires);
    let needs = needs.flat_map(|need| match need {
        Need::Field(field) => vec![*field],
        Need::Project => {
            let fields = FieldId::ALL.iter().copied();
            let context = fields.filter(|field| field.scope() == Scope::Context);
            context.collect()
        }
    });
    let named = compared.chain(inputs).filter_map(Ref::field);
    named.chain(needs).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::RuleSet;
    use crate::runtime::session;
    use pretty_assertions::assert_eq;

    fn compile(sheets: &[&str]) -> Compiled {
        let mut rules = RuleSet::default();
        for sheet in sheets {
            rules.add_text(sheet).unwrap();
        }
        session::compile(&rules).unwrap()
    }

    fn directly(cond: &Cond, outcome: &impl Fn(&Test) -> Outcome) -> Outcome {
        // The first of these that one of them comes to.
        let first = |items: &[Cond], order: [Outcome; 3]| {
            let items: Vec<_> = items.iter().map(|item| directly(item, outcome)).collect();
            order.into_iter().find(|it| items.contains(it)).unwrap()
        };
        use Outcome::*;
        match cond {
            Cond::All(items) => first(items, [No, Open, Yes]),
            Cond::Any(items) => first(items, [Yes, Open, No]),
            Cond::Not(item) => opposite(directly(item, outcome)),
            Cond::Test(test) => outcome(test),
        }
    }

    fn opposite(outcome: Outcome) -> Outcome {
        match outcome {
            Outcome::Yes => Outcome::No,
            Outcome::No => Outcome::Yes,
            Outcome::Open => Outcome::Open,
        }
    }

    #[test]
    fn the_steps_come_to_what_the_condition_says() {
        let mut text = "geom.x>0".to_string();
        // As deep as the parser lets conditions be nested, which is once too much.
        for depth in 1..=STACK {
            text = match depth % 3 {
                0 => format!("all(geom.y>0, {text})"),
                2 if depth > 4 => format!("all(not(any(geom.y>0, geom.height>0)), {text})"),
                _ => format!("any(geom.width>0, {text})"),
            };
            let program = compile(&[&format!("version 2; {text}: pin;")]);
            let table = Table::new(&program);
            let code = table.code(0, 0);
            assert_eq!(code.is_some(), depth < STACK, "{depth}");
            let Some(code) = code else { continue };
            for case in 0..81 {
                let outcome = |test: &Test| {
                    let place = match test.read.field() {
                        Some(FieldId::GeomX) => 1,
                        Some(FieldId::GeomY) => 3,
                        Some(FieldId::GeomWidth) => 9,
                        _ => 27,
                    };
                    [Outcome::Yes, Outcome::No, Outcome::Open][case / place % 3]
                };
                let found = table.run(code, &Notes::new(&table), |_, test| outcome(test));
                let expected = directly(&program.rules[0].condition, &outcome);
                assert_eq!(found, expected, "case {case} of {text}");
            }
        }
    }

    #[test]
    fn a_comparison_has_one_number_wherever_it_is_made() {
        for (sheets, count) in [
            (
                &["version 2; geom.x>0: pin; all(geom.x>0, geom.y>0): highlight;"][..],
                2,
            ),
            // Those with the verdicts of these rules have the same text.
            (&["name=a: filter; name=b: pin;"][..], 2),
        ] {
            let table = Table::new(&compile(sheets));
            assert_eq!(table.comparisons.len(), count, "{sheets:?}");
        }
    }
}
