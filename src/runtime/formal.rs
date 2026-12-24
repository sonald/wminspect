//! Writes down what random programs look at and what the engine makes of it, for the model in
//! `formal/` to work out the same. What holds of every program is proven there, about the
//! model; that the engine does what the model says is what this comparison is for.
//!
//! Every line of `cases` has words with a blank between them. A field, or whatever else a
//! condition reads, is `f` and a number, and a decision is `d` and a number. Values have
//! numbers as well, for all the model needs to know is how comparisons with them turn out.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write;
use std::sync::Arc;

use super::engine::{Engine, Window, weigh};
use super::logic::{Next, Step, Truth, Unknown, Why};
use super::possible::Possible;
use super::random::{self, Random, Shape, World};
use super::scene::{Reads, Scene, compare, holds};
use super::*;
use crate::core::facts::{FieldId, MILLISECOND, Observation, Scope};
use crate::dsl::v2::ast::OnUnknown;
use crate::dsl::v2::check::{
    Check, Compiled, CompiledAction, Cond, EventQuery, InputSource, Need, Ref, Test,
};

/// Something that is looked up.
enum Source {
    Read(Ref),
    /// Whether there are any such events, as an input of a question.
    Events(EventQuery),
}

/// One program with all that it has been seen to look at.
struct Sheet<'a> {
    program: &'a Compiled,
    model: Option<ModelPolicy>,
    facts: Vec<Source>,
    values: Vec<Value>,
    /// Which values each fact and each decision has had.
    had: [Vec<BTreeSet<usize>>; 2],
    tests: Vec<&'a Test>,
    /// Its decisions and rules, as the model gets them.
    text: String,
    looks: String,
    results: String,
    seen: HashSet<String>,
}

/// Where in `Sheet::had` the values of something are.
type Side = (usize, usize);

impl<'a> Sheet<'a> {
    fn new(program: &'a Compiled, model: Option<ModelPolicy>) -> Self {
        let decisions = vec![BTreeSet::new(); program.nodes.len()];
        let mut sheet = Self {
            program,
            model,
            facts: Vec::new(),
            values: Vec::new(),
            had: [Vec::new(), decisions],
            tests: Vec::new(),
            text: String::new(),
            looks: String::new(),
            results: String::new(),
            seen: HashSet::new(),
        };
        sheet.describe();
        sheet
    }

    fn write(&mut self, text: std::fmt::Arguments) {
        self.text.write_fmt(text).unwrap();
    }

    fn fact(&mut self, what: &Ref) -> usize {
        let known = |it: &Source| matches!(it, Source::Read(it) if it == what);
        let number = self.facts.iter().position(known);
        number.unwrap_or_else(|| self.new_fact(Source::Read(what.clone())))
    }

    fn new_fact(&mut self, what: Source) -> usize {
        self.facts.push(what);
        self.had[0].push(BTreeSet::new());
        self.facts.len() - 1
    }

    fn value(&mut self, value: &Value) -> usize {
        let number = self.values.iter().position(|it| it == value);
        number.unwrap_or_else(|| {
            self.values.push(value.clone());
            self.values.len() - 1
        })
    }

    fn side(&mut self, what: &Ref) -> Side {
        match what {
            Ref::Node(id) => (1, *id),
            what => (0, self.fact(what)),
        }
    }

    fn reference(&mut self, what: &Ref) {
        let (group, number) = self.side(what);
        self.write(format_args!(" {}{number}", ["f", "d"][group]));
    }

    fn condition(&mut self, cond: &'a Cond) {
        let mut list = |items: &'a [Cond], word: &str, nothing: &str| match items.split_last() {
            None => self.write(format_args!(" {nothing}")),
            Some((last, items)) => {
                for item in items {
                    self.write(format_args!(" {word}"));
                    self.condition(item);
                }
                self.condition(last);
            }
        };
        match cond {
            Cond::All(items) => list(items, "all", "true"),
            Cond::Any(items) => list(items, "any", "not true"),
            Cond::Not(item) => {
                self.write(format_args!(" not"));
                self.condition(item);
            }
            Cond::Test(test) => {
                self.write(format_args!(" test {}", self.tests.len()));
                self.tests.push(test);
                test.sides().for_each(|side| self.reference(side));
            }
        }
    }

    fn describe(&mut self) {
        for (id, node) in self.program.nodes.iter().enumerate() {
            self.write(format_args!("decision {}", node.requires.len()));
            for need in &node.requires {
                let fields: Vec<FieldId> = match need {
                    Need::Field(field) => vec![*field],
                    Need::Project => {
                        let fields = FieldId::ALL.iter().copied();
                        fields.filter(|it| it.scope() == Scope::Context).collect()
                    }
                };
                self.write(format_args!(" {}", fields.len()));
                for field in fields {
                    self.reference(&Ref::Field(field));
                }
            }
            self.write(format_args!(" {}", node.branches.len()));
            for branch in &node.branches {
                let value = self.value(&branch.value);
                self.had[1][id].insert(value);
                self.write(format_args!(" {value}"));
                self.condition(&branch.when);
            }
            // Without a model no question is ever put.
            match (&node.otherwise, self.model.clone()) {
                (Some(query), Some(model)) => {
                    let inputs = query.inputs.iter();
                    let inputs = inputs.filter(|it| it.groups.is_subset(&model.allowed));
                    let inputs: Vec<_> = inputs.map(|it| it.source.clone()).collect();
                    self.write(format_args!(" ask {}", inputs.len()));
                    for input in inputs {
                        match input {
                            InputSource::Value(what) => self.reference(&what),
                            InputSource::Events(query) => {
                                let number = self.new_fact(Source::Events(query));
                                self.write(format_args!(" f{number}"));
                            }
                        }
                    }
                }
                _ => self.write(format_args!(" -")),
            }
            self.write(format_args!("\n"));
        }
        for rule in &self.program.rules {
            let action = match (&rule.action, rule.on_unknown) {
                (CompiledAction::Filter, OnUnknown::Show) => "filter",
                (CompiledAction::Filter, OnUnknown::Hide) => "filter-hide",
                (CompiledAction::Pin(_), _) => "pin",
                (CompiledAction::Highlight(_), _) => "highlight",
                (CompiledAction::Capture { .. } | CompiledAction::SaveTrace, _) => "gather",
            };
            self.write(format_args!("rule {action}"));
            self.condition(&rule.condition);
            self.write(format_args!("\n"));
        }
    }

    /// One window at one moment, unless it has looked just the same before.
    fn look(&mut self, engine: &Engine, window: &Window) {
        let scene = engine.scene(window, &window.nodes);
        let listed = engine.left_out(window).is_none();
        let mut look = format!("look {}", u8::from(listed));
        for number in 0..self.facts.len() {
            let found = match &self.facts[number] {
                Source::Read(what) => scene.read(what, &mut Reads::default()),
                Source::Events(query) => {
                    let there = query.of.is_none_or(|it| scene.about(it).is_ok());
                    match there && !scene.event_lines(query, false).is_empty() {
                        true => Ok(Value::Bool(true)),
                        false => Err(Why::Missing(Reason::NoEvidence)),
                    }
                }
            };
            match found {
                Ok(value) => {
                    let value = self.value(&value);
                    self.had[0][number].insert(value);
                    write!(look, " {value}").unwrap();
                }
                Err(Why::Missing(reason)) if reason.is_absence() => look.push_str(" absent"),
                Err(_) => look.push_str(" lost"),
            }
        }
        for (id, node) in window.nodes.iter().enumerate() {
            let Some(question) = &node.question else {
                look.push_str(" -");
                continue;
            };
            match engine.ledger.state(&question.key, engine.now).0 {
                State::Ready(value) => {
                    let value = self.value(&value);
                    self.had[1][id].insert(value);
                    let backed = engine.ledger.is_proven(&question.key);
                    let sign = if backed { "=" } else { "~" };
                    write!(look, " {sign}{value}").unwrap();
                }
                State::Unknown(_) | State::Failed(_) => look.push_str(" none"),
                State::Pending(request) => write!(look, " wait{request}").unwrap(),
                State::Idle => look.push_str(" idle"),
            }
        }
        if !self.seen.insert(look.clone()) {
            return;
        }
        writeln!(self.looks, "{look}").unwrap();
        writeln!(self.results, "look {}", self.seen.len()).unwrap();
        self.result(engine, window, &scene, listed);
    }

    fn result(&mut self, engine: &Engine, window: &Window, scene: &Scene, listed: bool) {
        for (node, def) in window.nodes.iter().zip(&self.program.nodes) {
            let strict = node.strict.as_ref().unwrap_or(&node.possible);
            let mut line = format!(
                "d {} {} {}",
                self.outcome(&node.result),
                self.possible(&node.possible),
                self.possible(strict),
            );
            if let (Some(question), Some(query)) = (&node.question, &def.otherwise) {
                line.push_str(" asks");
                for (input, shown) in query.inputs.iter().zip(&question.inputs) {
                    if !(self.model.as_ref()).is_some_and(|it| input.groups.is_subset(&it.allowed))
                    {
                        continue;
                    }
                    let is_decision = matches!(input.source, InputSource::Value(Ref::Node(_)));
                    match &shown.content {
                        Content::Fact(Fact::Known(value)) if is_decision => {
                            write!(line, " {}", self.value(value)).unwrap();
                        }
                        Content::Fact(Fact::Known(_)) => line.push_str(" +"),
                        Content::Events(lines) if !lines.is_empty() => line.push_str(" +"),
                        _ => line.push_str(" -"),
                    }
                }
            }
            writeln!(self.results, "{line}").unwrap();
        }
        for rule in &self.program.rules {
            let truth = weigh(scene, rule, &mut Reads::default());
            writeln!(self.results, "r {}", truth_as_text(&truth)).unwrap();
        }
        let ruling = engine.judge(window, listed);
        let number = |rule: Option<usize>| rule.map_or("-".to_string(), |it| it.to_string());
        let mut line = format!(
            "hidden {} pinned {} highlighted {} undecided",
            number(ruling.hidden_by),
            number(ruling.pinned_by),
            number(ruling.highlighted_by),
        );
        let open = |open| if open { "open" } else { "stuck" };
        for it in &ruling.undecided {
            write!(line, " {}", open(it.open)).unwrap();
        }
        line.push_str(" evidence");
        for (rule, holds) in &ruling.evidence {
            let holds = holds.map_or("open", |it| if it { "yes" } else { "no" });
            write!(line, " {rule}:{holds}").unwrap();
        }
        writeln!(self.results, "{line} wants{}", numbers(&ruling.wants, " ")).unwrap();
    }

    fn outcome(&mut self, result: &Result<Value, Why>) -> String {
        match result {
            Ok(value) => format!("={}", self.value(value)),
            Err(why) => next(&Next::of(why)),
        }
    }

    fn possible(&mut self, possible: &Possible) -> String {
        let mut text = String::from("[");
        for branch in &possible.branches {
            let value = self.value(&branch.value);
            write!(text, "{value}{} ", unknown(&branch.when)).unwrap();
        }
        text + &self.outcome(&possible.end) + "]"
    }

    /// How every comparison turns out, for the values that both sides have had.
    fn checks(&mut self) -> String {
        let mut text = String::new();
        for test in std::mem::take(&mut self.tests) {
            let mut had = |what: &Ref| {
                let (group, number) = self.side(what);
                self.had[group][number].iter().copied().collect::<Vec<_>>()
            };
            let left = had(&test.read);
            let right = match &test.check {
                Check::Other { right, .. } => Some(had(right)),
                _ => None,
            };
            let sides = if right.is_some() { "two" } else { "one" };
            write!(text, "check {sides} {}{}", left.len(), numbers(&left, " ")).unwrap();
            if let Some(right) = &right {
                write!(text, " {}{}", right.len(), numbers(right, " ")).unwrap();
            }
            text.push(' ');
            let mut note = |outcome: Option<bool>| {
                text.push(outcome.map_or('?', |it| if it { 'y' } else { 'n' }));
            };
            for a in left.iter().map(|it| &self.values[*it]) {
                match (&test.check, &right) {
                    (Check::Other { op, .. }, Some(right)) => {
                        let right = right.iter().map(|it| &self.values[*it]);
                        right.for_each(|b| note(compare(a, *op, b)));
                    }
                    (check, _) => note(holds(check, a)),
                }
            }
            text.push('\n');
        }
        text
    }
}

fn numbers<T: ToString>(numbers: &[T], before: &str) -> String {
    let numbers = numbers.iter();
    numbers
        .map(|it| before.to_string() + &it.to_string())
        .collect()
}

fn next(next: &Next) -> String {
    match next {
        Next::Done => "+".to_string(),
        Next::Open(step) => step_as_text(step),
        Next::Doubt(step) => format!("~{}", step.as_ref().map_or_default(step_as_text)),
        Next::Stuck => "-".to_string(),
    }
}

fn step_as_text(step: &Step) -> String {
    match step {
        Step::Wait(request) => format!("wait{request}"),
        Step::Ask(nodes) => format!("ask{}", numbers(nodes, ".")),
    }
}

fn unknown(it: &Unknown) -> String {
    let steps = [&it.to_hold, &it.to_fail, &it.to_not_hold, &it.to_not_fail];
    format!("?{}", steps.map(next).join(":"))
}

fn truth_as_text(truth: &Truth) -> String {
    match truth {
        Truth::True => "yes".to_string(),
        Truth::False => "no".to_string(),
        Truth::Unknown(it) => unknown(it),
    }
}

/// Where cases and results go.
struct Out {
    cases: Box<dyn std::io::Write>,
    results: Box<dyn std::io::Write>,
}

impl Out {
    fn write(&mut self, seed: &str, mut sheet: Sheet) {
        let (checks, text, looks) = (sheet.checks(), &sheet.text, &sheet.looks);
        write!(self.cases, "program {seed}\n{checks}{text}{looks}").unwrap();
        write!(self.results, "program {seed}\n{}", sheet.results).unwrap();
    }
}

/// The same steps as in `random_programs_are_kept_up_to_date`: some answers come late, some
/// never, and some fail.
fn random_case(out: &mut Out, seed: u64) {
    let mut random = Random(seed);
    let shape = Shape {
        blocks: false,
        deep: random.chance(50),
        ..Shape::EVERYTHING
    };
    let (_, program) = random::program(&mut random, shape);
    let config = random::config(&mut random, &program);
    let mut sheet = Sheet::new(&program, config.model.clone());
    let mut engine = Engine::new(program.clone(), config);
    let mut world = World::default();
    let mut now = 0;
    for step in 0..40 {
        now += random.below(120) * MILLISECOND;
        if random.chance(25) {
            now = engine.next_wake().unwrap_or(now).max(now);
        }
        let mut inputs = vec![Input::Observing; usize::from(step == 2)];
        inputs.extend((0..random.below(2)).map(|_| world.next(&mut random, now)));
        if random.chance(80)
            && let Some(request) = random.take(&mut world.open)
        {
            let outcome = match random.below(12) {
                0 => Outcome::Failed(ProviderError::Overloaded),
                1 => Outcome::Failed(ProviderError::Refused("no".into())),
                2 => Outcome::Cancelled,
                _ => random::answer(&request, seed),
            };
            inputs.push(Input::Receipt(Completion {
                request: request.id,
                outcome,
            }));
        }
        let effects = engine.step(now, inputs);
        world.note(&effects);
        for window in engine.windows.values().filter(|window| !window.asleep) {
            sheet.look(&engine, window);
        }
    }
    out.write(&seed.to_string(), sheet);
}

/// Decisions with this many possible values each, in one condition that names all of them
/// twice. Only up to 1000 combinations are looked at.
fn wide_case(out: &mut Out, widths: [usize; 3]) {
    let mut text = "version 2;".to_string();
    for (name, width) in ["a", "b", "c"].iter().zip(widths) {
        write!(text, " decision {name}: Score {{").unwrap();
        for number in 1..width {
            write!(text, " when wm.pid={number} => 0.{number:02};").unwrap();
        }
        text.push_str(" when session.observed_for>=0ms => 0.5; }");
    }
    text.push_str(
        " all(any(a<0.03, a>=0.03), any(b<0.03, b>=0.03), any(c<0.03, c>=0.03)): filter;
          any(all(a<0.03, b<0.03), all(b>=0.03, c<0.03), all(a>=0.03, c>=0.03)): pin;",
    );
    let mut rules = crate::dsl::RuleSet::default();
    rules.add_text(&text).unwrap();
    let program = Arc::new(session::compile(&rules).unwrap());
    let mut sheet = Sheet::new(&program, None);
    let mut engine = Engine::new(program.clone(), Config::default());
    let key = WindowKey {
        session: 1,
        xid: 1,
        generation: 1,
    };
    let unreadable = Reason::Unreadable("not a number".into());
    let event = WindowEvent {
        id: 1,
        at: 0,
        server_time: None,
        kind: EventKind::Create,
        window: Some(key),
        facts: Facts::from([(FieldId::WmPid, Observation::missing(unreadable, "test", 0))]),
        stacking: None,
    };
    engine.step(0, vec![Input::Event(event)]);
    sheet.look(&engine, &engine.windows[&key]);
    out.write(&format!("{widths:?}").replace(' ', ""), sheet);
}

/// `formal/compare.sh` names a folder for them and compares what the model says.
#[test]
fn cases_for_the_model() {
    let folder = std::env::var_os("WMINSPECT_FORMAL").map(std::path::PathBuf::from);
    let file = |name: &str| -> Box<dyn std::io::Write> {
        match &folder {
            Some(folder) => {
                let file = std::fs::File::create(folder.join(name)).unwrap();
                Box::new(std::io::BufWriter::new(file))
            }
            None => Box::new(std::io::sink()),
        }
    };
    let mut out = Out {
        cases: file("cases"),
        results: file("engine"),
    };
    for widths in [[2, 2, 2], [10, 10, 10], [10, 10, 11]] {
        wide_case(&mut out, widths);
    }
    for seed in 0..random::runs(if folder.is_some() { 3000 } else { 30 }) {
        random_case(&mut out, seed);
    }
}
