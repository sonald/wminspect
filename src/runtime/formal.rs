//! Writes down what random programs look at and what the engine makes of it, for the model in
//! `formal/` to work out the same. What holds of every program is proven there, about the
//! model; that the engine does what the model says is what this comparison is for.
//!
//! Every line of `cases` has words with a blank between them. A field, or whatever else a
//! condition reads, is `f` and a number, and a decision is `d` and a number. Numbers and
//! durations are `#` and the number. Other values have a name, for all the model needs to know
//! is how comparisons with them turn out.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write;
use std::sync::Arc;

use super::engine::{Engine, Window, weigh};
use super::ledger::{Ledger, Question};
use super::logic::{Next, Step, Truth, Unknown, Why};
use super::possible::Possible;
use super::random::{self, Random, Shape, World};
use super::scene::{Mapped, Reads, Scene, compare, holds};
use super::*;
use crate::core::facts::{FieldId, FieldType, MILLISECOND, Observation, SECOND, Scope};
use crate::dsl::v2::ast::OnUnknown;
use crate::dsl::v2::check::{
    Check, Compiled, CompiledAction, CompiledQuery, CompiledStmt, Cond, InputSource, Measure,
    Moment, Need, Ref, Test,
};

/// One program with all that it has been seen to look at.
struct Sheet<'a> {
    program: &'a Compiled,
    model: Option<ModelPolicy>,
    /// Whatever is looked up, apart from decisions.
    facts: Vec<Ref>,
    values: Vec<Value>,
    /// Which values each fact and each decision has had.
    had: [Vec<BTreeSet<usize>>; 2],
    tests: Vec<&'a Test>,
    /// Its decisions and rules, as the model gets them.
    text: String,
    /// What happens, and how things stand whenever somebody looks.
    course: String,
    results: String,
    seen: HashSet<String>,
}

/// Where in `Sheet::had` the values of something are.
type Side = (usize, usize);

impl<'a> Sheet<'a> {
    fn new(program: &'a Compiled, config: &Config) -> Self {
        let decisions = vec![BTreeSet::new(); program.nodes.len()];
        let mut sheet = Self {
            program,
            model: config.model.clone(),
            facts: Vec::new(),
            values: Vec::new(),
            had: [Vec::new(), decisions],
            tests: Vec::new(),
            text: String::new(),
            course: String::new(),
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
        let number = self.facts.iter().position(|it| it == what);
        number.unwrap_or_else(|| {
            self.facts.push(what.clone());
            self.had[0].push(BTreeSet::new());
            self.facts.len() - 1
        })
    }

    fn number(&mut self, value: &Value) -> usize {
        let number = self.values.iter().position(|it| it == value);
        number.unwrap_or_else(|| {
            self.values.push(value.clone());
            self.values.len() - 1
        })
    }

    fn word(&self, number: usize) -> String {
        match &self.values[number] {
            Value::Int(it) if *it >= 0 => format!("#{it}"),
            Value::Duration(it) => format!("#{it}"),
            _ => format!("v{number}"),
        }
    }

    fn value(&mut self, value: &Value) -> String {
        let number = self.number(value);
        self.word(number)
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
                let value = self.number(&branch.value);
                self.had[1][id].insert(value);
                let value = self.word(value);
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
                        let InputSource::Value(what) = input else {
                            unreachable!("only blocks pass on events");
                        };
                        self.reference(&what);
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
        for block in &self.program.blocks {
            let [CompiledStmt::When { condition, .. }] = &block.body[..] else {
                unreachable!("blocks have a single condition here");
            };
            self.write(format_args!("block {}", block.event.name()));
            self.condition(condition);
            self.write(format_args!("\n"));
        }
    }

    /// What there is to know about recent events is for the model to find out.
    fn event(&mut self, event: &WindowEvent, previous: Option<WindowKey>) {
        let mut size = |field: FieldId| match event.facts.get(&field).map(|it| &it.fact) {
            None => "=".to_string(),
            Some(Fact::Known(value)) => self.value(value),
            Some(Fact::Missing(reason)) => missing(reason).to_string(),
        };
        let (width, height) = (size(FieldId::GeomWidth), size(FieldId::GeomHeight));
        let (id, at, kind) = (event.id, event.at, event.kind.name());
        let (window, previous) = (number_of(event.window), number_of(previous));
        let line = format!("event {id} {at} {kind} {window} {width} {height} {previous}");
        writeln!(self.course, "{line}").unwrap();
    }

    /// One window at one moment, unless it has looked just the same before.
    fn look(&mut self, engine: &Engine, window: &Window) {
        let scene = engine.scene(window, &window.nodes);
        let listed = engine.left_out(window).is_none();
        let (now, key) = (engine.now, number_of(Some(window.key)));
        let mut look = format!("look {} {now} {key}", u8::from(listed));
        // What the engine makes of the time.
        let mut times = String::new();
        for number in 0..self.facts.len() {
            let found = scene.read(&self.facts[number], &mut Reads::default());
            let word = match &found {
                Ok(value) => {
                    let value = self.number(value);
                    self.had[0][number].insert(value);
                    self.word(value)
                }
                Err(Why::Missing(reason)) => missing(reason).to_string(),
                Err(_) => unreachable!("a fact waits for nobody"),
            };
            let start = match (&self.facts[number], window.times.mapped) {
                (Ref::Field(FieldId::ObservedFor), _) => Some(window.times.first_seen),
                (Ref::Field(FieldId::MappedFor), Mapped::Since(at)) => Some(at),
                _ => None,
            };
            if let Some(start) = start {
                write!(look, " since{start}").unwrap();
                write!(times, " {word}").unwrap();
            } else if matches!(self.facts[number], Ref::Measure(..)) {
                write!(times, " {word}").unwrap();
            } else {
                write!(look, " {word}").unwrap();
            }
        }
        for (id, node) in window.nodes.iter().enumerate() {
            let Some(question) = &node.question else {
                look.push_str(" -");
                continue;
            };
            let word = match engine.ledger.state(&question.key, now) {
                (State::Ready(value), _) => {
                    let value = self.number(&value);
                    self.had[1][id].insert(value);
                    let backed = engine.ledger.is_proven(&question.key);
                    format!("{}{}", if backed { "=" } else { "~" }, self.word(value))
                }
                (State::Unknown(_) | State::Failed(_), None) => "none".to_string(),
                (State::Unknown(_) | State::Failed(_), Some(at)) => format!("none@{at}"),
                (State::Pending(request), _) => format!("wait{request}"),
                // A new question waits for a moment before it is put.
                (State::Idle, _) if window.times.created.is_some() || node.revision > 1 => {
                    format!("idle@{}", node.since + engine.config.settle)
                }
                (State::Idle, _) => "idle".to_string(),
            };
            write!(look, " {word}").unwrap();
        }
        if !self.seen.insert(look.clone()) {
            return;
        }
        writeln!(self.course, "{look}").unwrap();
        writeln!(self.results, "look {}{times}", self.seen.len()).unwrap();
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
            let (wake, retry) = (time(node.reads.wake), time(node.retry));
            writeln!(self.results, "{line} until {wake} {retry}").unwrap();
        }
        for rule in &self.program.rules {
            let mut reads = Reads::default();
            let truth = truth_as_text(&weigh(scene, rule, &mut reads));
            writeln!(self.results, "r {truth} until {}", time(reads.wake)).unwrap();
        }
        // Asleep, a window has none of its own.
        let asleep = engine.judge(scene, listed);
        let ruling = if window.asleep {
            &asleep
        } else {
            &window.ruling
        };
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
        let (wants, wake) = (numbers(&ruling.wants, " "), time(window.wake));
        writeln!(self.results, "{line} wants{wants} until {wake}").unwrap();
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

    /// Where everything that is looked up comes from.
    fn sources(&self) -> String {
        let source = |what: &Ref| match what {
            Ref::Measure(measure, query) => {
                let measure = match measure {
                    Measure::Count => "count",
                    Measure::DistinctSizes => "distinct",
                    Measure::SizeReversals => "reversals",
                };
                let whose = match query.of {
                    None => "any",
                    Some(Moment::Window) => "own",
                    Some(Moment::Previous) => "previous",
                };
                let kind = query.kind.map_or("*", EventKind::name);
                format!("recent {measure} {whose} {kind} {}", query.last)
            }
            _ => "given".to_string(),
        };
        let facts = self.facts.iter();
        facts.map(|it| format!("fact {}\n", source(it))).collect()
    }

    /// How every comparison turns out, for the values that both sides have had. The model
    /// compares numbers of events and durations itself.
    fn checks(&mut self) -> String {
        let mut text = String::new();
        for test in std::mem::take(&mut self.tests) {
            let is_count = matches!(test.read, Ref::Measure(..));
            let field = test.read.field();
            let is_time = field.is_some_and(|it| it.field_type() == FieldType::Duration);
            match &test.check {
                Check::Value { op, value } if is_count || is_time => {
                    let limit = self.value(value);
                    writeln!(text, "check number {} {limit}", op.sign()).unwrap();
                    continue;
                }
                Check::Other { op, .. } if is_count || is_time => {
                    writeln!(text, "check numbers {}", op.sign()).unwrap();
                    continue;
                }
                _ => {}
            }
            let mut had = |what: &Ref| {
                let (group, number) = self.side(what);
                self.had[group][number].iter().copied().collect::<Vec<_>>()
            };
            let left = had(&test.read);
            let right = match &test.check {
                Check::Other { right, .. } => Some(had(right)),
                _ => None,
            };
            let words = |values: &[usize]| -> String {
                let words = values.iter().map(|it| format!(" {}", self.word(*it)));
                format!("{}{}", values.len(), words.collect::<String>())
            };
            let sides = if right.is_some() { "two" } else { "one" };
            write!(text, "check {sides} {}", words(&left)).unwrap();
            if let Some(right) = &right {
                write!(text, " {}", words(right)).unwrap();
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

fn missing(reason: &Reason) -> &'static str {
    match reason.is_absence() {
        true => "absent",
        false => "lost",
    }
}

fn number_of(window: Option<WindowKey>) -> String {
    window.map_or("-".to_string(), |key| key.generation.to_string())
}

fn time(at: Option<Micros>) -> String {
    at.map_or("-".to_string(), |at| at.to_string())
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
    fn write(&mut self, name: &str, mut sheet: Sheet) {
        let (checks, sources) = (sheet.checks(), sheet.sources());
        let text = sources + &checks + &sheet.text + &sheet.course;
        self.add(name, &text, &sheet.results);
    }

    fn add(&mut self, name: &str, case: &str, result: &str) {
        write!(self.cases, "program {name}\n{case}").unwrap();
        write!(self.results, "program {name}\n{result}").unwrap();
    }
}

/// Any program at all, and now and then a model that has little to say.
fn random_case(out: &mut Out, seed: u64) {
    let mut random = Random(seed);
    let shape = Shape {
        blocks: false,
        deep: random.chance(50),
        ..Shape::EVERYTHING
    };
    let (_, program) = random::program(&mut random, shape);
    let config = random::config(&mut random, &program);
    let is_silent = random.chance(30);
    run(out, &seed.to_string(), seed, &program, config, is_silent);
}

/// Decisions that build on each other, with answers that often do not come and that often
/// nothing backs.
fn chain_case(out: &mut Out, seed: u64) {
    let mut random = Random(seed);
    let condition = |random: &mut Random, number: u64| {
        let mut test = || {
            let name = format!("d{}", random.below(number));
            random.one(&[name.clone(), format!("not({name})")])
        };
        let (one, other) = (test(), test());
        random.one(&[
            one.clone(),
            format!("all({one}, {other})"),
            format!("any({one}, {other})"),
            format!("any(all({one}, not({other})), all(not({one}), {other}))"),
        ])
    };
    let mut text = "version 2;".to_string();
    let count = 3 + random.below(3);
    for number in 0..count {
        write!(text, " decision d{number}: Bool {{").unwrap();
        for _ in 0..random.below(number.min(2) + 1) {
            let condition = condition(&mut random, number);
            let value = random.one(&["true", "false"]);
            write!(text, " when {condition} => {value};").unwrap();
        }
        let inputs = match number.checked_sub(1 + random.below(3)) {
            Some(earlier) => format!("d{earlier}"),
            None => "window.title".to_string(),
        };
        write!(
            text,
            " otherwise decide(\"q{number}\", inputs=[{inputs}]); }}"
        )
        .unwrap();
    }
    for action in ["filter", "filter", "pin"] {
        write!(text, " {}: {action};", condition(&mut random, count)).unwrap();
    }
    let program = compile(&text);
    let model = ModelPolicy {
        provider: "mock".into(),
        model: "m".into(),
        allowed: [Sensitivity::Title].into(),
        min_confidence: 0.0,
        profile: Some(random::records(&mut random, &program, 50)),
    };
    let config = Config {
        model: Some(model),
        settle: 0,
        ..Config::default()
    };
    run(out, &format!("chain:{seed}"), seed, &program, config, true);
}

/// The same steps as in `random_programs_are_kept_up_to_date`: some answers come late, some
/// never, and some fail. `is_silent` is for a model that has little to say.
fn run(
    out: &mut Out,
    name: &str,
    seed: u64,
    program: &Arc<Compiled>,
    config: Config,
    is_silent: bool,
) {
    let mut random = Random(!seed);
    let mut sheet = Sheet::new(program, &config);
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
                // Without the first one there is not much to ask.
                3..8 if is_silent && request.name != "d0" => {
                    Outcome::Failed(ProviderError::Refused("no".into()))
                }
                _ => random::answer(&request, seed),
            };
            inputs.push(Input::Receipt(Completion {
                request: request.id,
                outcome,
            }));
        }
        let events: Vec<_> = inputs.iter().filter_map(event_of).cloned().collect();
        let effects = engine.step(now, inputs);
        events.iter().for_each(|event| sheet.event(event, None));
        world.note(&effects);
        for window in engine.windows.values().filter(|window| !window.asleep) {
            sheet.look(&engine, window);
        }
    }
    out.write(name, sheet);
}

fn event_of(input: &Input) -> Option<&WindowEvent> {
    match input {
        Input::Event(event) => Some(event),
        _ => None,
    }
}

/// A block with a condition about recent events, what becomes of it whenever its event happens,
/// and for which of the events it acts.
fn block_case(out: &mut Out, seed: u64) {
    let mut random = Random(seed);
    let on = random.one(&["configure", "title_changed", "active_window_changed"]);
    let mut test = || {
        let of = match on {
            "active_window_changed" => random.one(&["", ".of(window)", ".of(previous)"]),
            _ => random.one(&["", ".of(window)"]),
        };
        let kind = random.one(&["", ".kind(configure)", ".kind(title_changed)"]);
        let last = random.one(&["150ms", "400ms", "1s"]);
        let measure = random.one(&["count", "count", "distinct_sizes", "size_reversals"]);
        let op = random.one(&[">=", ">", "="]);
        let number = random.below(3);
        format!("events{of}{kind}.last({last}).{measure}(){op}{number}")
    };
    let (one, other) = (test(), test());
    let condition = random.one(&[
        one.clone(),
        format!("all({one}, {other})"),
        format!("any({one}, {other})"),
        format!("not({one})"),
    ]);
    let program = compile(&format!(
        "version 2; on {on} {{ when {condition} {{ highlight(window); }} }}"
    ));
    let [CompiledStmt::When { condition, .. }] = &program.blocks[0].body[..] else {
        unreachable!("the block has a single condition");
    };
    let mut sheet = Sheet::new(&program, &Config::default());
    let mut engine = Engine::new(program.clone(), Config::default());
    // Sees one event at a time, to tell how things stood when it happened.
    let mut witness = Engine::new(program.clone(), Config::default());
    let mut world = World::default();
    let mut now = 0;
    // Often two events are exactly as far apart as a condition looks back.
    let is_even = random.chance(50);
    let pause = |random: &mut Random| match is_even {
        true => random.below(4) * 50 * MILLISECOND,
        false => random.below(120) * MILLISECOND,
    };
    engine.step(now, vec![Input::Observing]);
    for _ in 0..30 {
        let mut inputs = Vec::new();
        for _ in 0..1 + random.below(3) {
            now += pause(&mut random);
            inputs.push(match world.windows.last() {
                Some(&window) if random.chance(40) => world.resize(&mut random, window, now),
                _ => world.next(&mut random, now),
            });
        }
        // Reading what a window looks like takes a while. What happens meanwhile is handed
        // over later, but has its own time.
        let then = now + pause(&mut random);
        let effects = engine.step(then, inputs.clone());
        let acts = |id: EventId| {
            let is_this = |effect: &Effect| matches!(effect, Effect::Act(it) if it.event == id);
            effects.iter().any(is_this)
        };
        for input in inputs {
            witness.step(then, vec![input.clone()]);
            let Some(event) = event_of(&input) else {
                continue;
            };
            sheet.event(event, witness.previous().map(|(key, _)| *key));
            if event.kind.name() == on {
                let run = witness.run(0, 0, &Arc::new(event.clone()));
                let truth = run.scene(&witness).eval(condition, &mut Reads::default());
                let (id, truth) = (event.id, truth_as_text(&truth));
                let word = if acts(id) { "acts" } else { "rests" };
                writeln!(sheet.results, "event {id} {truth} {word}").unwrap();
            }
        }
    }
    out.write(&format!("block:{seed}"), sheet);
}

/// A question that often fails. Many replies come late, some after it has been put again.
fn question_case(out: &mut Out, seed: u64) {
    let mut random = Random(seed);
    let policy = ModelPolicy {
        provider: "mock".into(),
        model: "m".into(),
        allowed: BTreeSet::new(),
        min_confidence: 0.0,
        profile: None,
    };
    let query = Arc::new(CompiledQuery {
        ask: Ask::Decide,
        prompt: "?".into(),
        inputs: Vec::new(),
        options: Vec::new(),
        fingerprint: "?".into(),
    });
    let question = Question::new(&query, Vec::new(), &policy);
    let timeout = 5 * SECOND;
    let mut ledger = Ledger::new(&Config {
        model: Some(policy),
        budget: u32::MAX,
        request_timeout: timeout,
        ..Config::default()
    });
    let (mut turns, mut results) = (String::new(), String::new());
    // Requests that may still get a reply, with the time at which they are given up on.
    let mut open: Vec<(RequestId, Option<Micros>)> = Vec::new();
    let mut now = 0;
    for _ in 0..80 {
        now += random.below(5) * SECOND / 2;
        let late = |(_, until): &(RequestId, Option<Micros>)| until.is_some_and(|at| at <= now);
        let turn = if let Some(at) = open.iter().position(late) {
            ledger.expire(now);
            open[at].1 = None;
            format!("fail {} 1", open[at].0)
        } else if ledger.state(&question.key, now).0 == State::Idle && random.chance(80) {
            let request = ledger.ask(now, "?", &question).unwrap().id;
            open.push((request, Some(now + timeout)));
            format!("ask {request}")
        } else if random.chance(30)
            && let Some((request, _)) = random.take(&mut open)
        {
            let answer = |verdict| {
                Outcome::Answer(Answer {
                    verdict,
                    confidence: None,
                    model: None,
                })
            };
            let (outcome, turn) = match random.below(20) {
                0 => (answer(Verdict::Abstain), "answer none".to_string()),
                1 => (answer(Verdict::Bool(true)), "answer =v1".to_string()),
                2 | 3 => (Outcome::Cancelled, format!("cancel {request}")),
                _ => {
                    let error = random.one(&[
                        ProviderError::Overloaded,
                        ProviderError::Overloaded,
                        ProviderError::Timeout,
                        ProviderError::Disconnected("reset".into()),
                        ProviderError::Refused("no".into()),
                    ]);
                    let passes = u8::from(error.is_temporary());
                    (Outcome::Failed(error), format!("fail {request} {passes}"))
                }
            };
            ledger.receive(now, Completion { request, outcome });
            turn
        } else {
            continue;
        };
        let later = now + random.below(20) * SECOND / 2;
        writeln!(turns, "turn {now} {later} {turn}").unwrap();
        results.push_str("turn");
        for at in [now, later] {
            let (state, retry) = ledger.state(&question.key, at);
            let state = match state {
                State::Ready(_) => "=v1".to_string(),
                State::Unknown(_) | State::Failed(_) => "none".to_string(),
                State::Pending(request) => format!("wait{request}"),
                State::Idle => "idle".to_string(),
            };
            write!(results, " {state} {}", time(retry)).unwrap();
        }
        results.push('\n');
    }
    out.add(&format!("question:{seed}"), &turns, &results);
}

fn compile(text: &str) -> Arc<Compiled> {
    let mut rules = crate::dsl::RuleSet::default();
    rules.add_text(text).unwrap();
    Arc::new(session::compile(&rules).unwrap())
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
    let program = compile(&text);
    let mut sheet = Sheet::new(&program, &Config::default());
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
    sheet.event(&event, None);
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
        chain_case(&mut out, seed);
        block_case(&mut out, seed);
        question_case(&mut out, seed);
    }
}
