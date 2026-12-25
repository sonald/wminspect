//! What has to hold of every program, tried with random ones and with every state of a
//! built-in sheet. The engine is only ever compared with itself: with what it says once more
//! is known, once everything has been asked, or once somebody else has answered.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::checkup::{Checkup, Problem};
use super::engine::{Engine, weigh};
use super::ledger::{Ledger, Question};
use super::logic::{Next, Truth, Why};
use super::possible::Possible;
use super::random::{self, Random, Shape, World};
use super::scene::{Reads, Standing};
use super::worlds::with_all_behind;
use super::*;
use crate::core::facts::*;
use crate::dsl::v2::ast::OnUnknown;
use crate::dsl::v2::check::{
    Compiled, CompiledAction, CompiledQuery, CompiledRule, InputDef, InputSource, NodeId, Ref,
};

/// What there is to see of a window.
#[derive(Debug, Clone, PartialEq)]
enum Look {
    Hidden,
    Listed {
        /// Not marked as undecided.
        certain: bool,
        pinned: bool,
        highlighted: bool,
    },
}

const UNDECIDED: Look = Look::Listed {
    certain: false,
    pinned: false,
    highlighted: false,
};

/// An engine, and somebody who answers its questions at once.
struct Desk<'a> {
    engine: Engine,
    answer: Box<dyn Fn(&Request) -> Outcome + 'a>,
    asked: Vec<Request>,
    /// What rules and event blocks have done.
    acts: BTreeSet<String>,
}

impl<'a> Desk<'a> {
    fn new(
        program: &Arc<Compiled>,
        config: &Config,
        answer: impl Fn(&Request) -> Outcome + 'a,
    ) -> Self {
        Self {
            engine: Engine::new(program.clone(), config.clone()),
            answer: Box::new(answer),
            asked: Vec::new(),
            acts: BTreeSet::new(),
        }
    }

    fn step(&mut self, at: Micros, mut inputs: Vec<Input>) {
        loop {
            let mut receipts = Vec::new();
            for effect in self.engine.step(at, inputs) {
                match effect {
                    Effect::Ask(request) => {
                        receipts.push(receipt(&request, (self.answer)(&request)));
                        self.asked.push(request);
                    }
                    Effect::Act(action) => {
                        self.acts.insert(action.id);
                    }
                    _ => {}
                }
            }
            if receipts.is_empty() {
                break;
            }
            inputs = receipts;
        }
    }

    /// Put every question that can be put, whether anything depends on it or not.
    fn ask_everything(&mut self, at: Micros) {
        loop {
            let nodes = self.engine.windows.values().flat_map(|it| &it.nodes);
            let questions: Vec<Question> = nodes.filter_map(|it| it.unasked().cloned()).collect();
            if questions.is_empty() {
                break;
            }
            for question in questions {
                self.engine.put("forced", &question);
            }
            self.step(at, Vec::new());
        }
    }

    fn looks(&self) -> BTreeMap<WindowKey, Look> {
        looks(&self.engine)
    }

    /// Rules that gather evidence and hold, with the window they hold for.
    fn evidence(&self) -> Vec<(WindowKey, usize)> {
        let rules = &self.engine.program().rules;
        let gathers = |rule: &CompiledRule| {
            matches!(
                rule.action,
                CompiledAction::Capture { .. } | CompiledAction::SaveTrace
            )
        };
        let keys = self.engine.keys().into_iter();
        let truths = keys.flat_map(|key| {
            self.truths(key)
                .into_iter()
                .enumerate()
                .map(move |it| (key, it))
        });
        truths
            .filter(|(_, (number, truth))| *truth == Some(true) && gathers(&rules[*number]))
            .map(|(key, (number, _))| (key, number))
            .collect()
    }

    /// Whether a filter fails if every answer counts.
    fn would_fail(&self, key: WindowKey) -> bool {
        let window = &self.engine.windows[&key];
        let scene = self.engine.scene(window, &window.nodes);
        let mut filters = self.engine.program().rules.iter();
        filters.any(|rule| {
            rule.action == CompiledAction::Filter
                && scene.eval(&rule.condition, &mut Reads::default()) == Truth::False
        })
    }

    /// Whether a filter fails for certain.
    fn fails(&self, key: WindowKey) -> bool {
        let rules = self.engine.program().rules.iter().zip(self.truths(key));
        rules
            .filter(|(rule, _)| rule.action == CompiledAction::Filter)
            .any(|(_, truth)| truth == Some(false))
    }

    /// What the decisions come to for a window, where that is clear.
    fn values(&self, key: WindowKey) -> Vec<Option<Value>> {
        let nodes = self.engine.windows[&key].nodes.iter();
        nodes.map(|node| node.possible.single().ok()).collect()
    }

    /// What the rules make of a window, one by one.
    fn truths(&self, key: WindowKey) -> Vec<Option<bool>> {
        let window = &self.engine.windows[&key];
        let scene = self.engine.scene(window, &window.nodes);
        let rules = self.engine.program().rules.iter();
        rules
            .map(|rule| match weigh(&scene, rule, &mut Reads::default()) {
                Truth::True => Some(true),
                Truth::False => Some(false),
                Truth::Unknown(_) => None,
            })
            .collect()
    }
}

fn looks(engine: &Engine) -> BTreeMap<WindowKey, Look> {
    let look = |row: Option<&Row>| match row {
        None => Look::Hidden,
        Some(row) => Look::Listed {
            certain: row.undecided.is_empty(),
            pinned: row.pinned_by.is_some(),
            highlighted: row.highlighted_by.is_some(),
        },
    };
    let windows = engine.windows.iter();
    windows
        .map(|(key, it)| (*key, look(it.row.as_deref())))
        .collect()
}

fn compile(text: &str) -> Arc<Compiled> {
    let mut rules = crate::dsl::RuleSet::default();
    rules.add_text(text).unwrap();
    Arc::new(session::compile(&rules).unwrap())
}

fn receipt(request: &Request, outcome: Outcome) -> Input {
    Input::Receipt(Completion {
        request: request.id,
        outcome,
    })
}

/// Nothing is asked late, turned away or given up on.
fn patient(config: Config) -> Config {
    Config {
        budget: u32::MAX,
        request_timeout: Micros::MAX / 2,
        settle: 0,
        view: ViewOptions::default(),
        ..config
    }
}

/// A program for a world in which something is not known. An answer that nothing backs is
/// not something that is known: a question that passes it on is another one, whose answer is
/// not backed either. So either questions do not build on each other, or every answer counts.
fn vague_program(random: &mut Random) -> (String, Arc<Compiled>, Config) {
    let chains = random.chance(50);
    let shape = Shape {
        chains,
        repeats: chains,
        deep: random.chance(30),
        ..NO_BLOCKS
    };
    let (text, program) = random::program(random, shape);
    let mut config = patient(random::config(random, &program));
    if let Some(model) = config.model.as_mut().filter(|_| chains) {
        model.profile = None;
    }
    (text, program, config)
}

/// A coin that falls the same way for the same question.
fn is_declined(request: &Request, seed: u64) -> bool {
    let text = format!("{:?} {} {seed}", request.ask, request.prompt);
    Random(crate::desktop::index::fnv1a(text.as_bytes())).chance(40)
}

const NO_BLOCKS: Shape = Shape {
    blocks: false,
    ..Shape::EVERYTHING
};

/// How often the interesting cases came up, so that a law cannot hold for want of them.
#[derive(Default)]
struct Seen(BTreeMap<&'static str, u64>);

impl Seen {
    fn note(&mut self, what: &'static str, seen: bool) {
        *self.0.entry(what).or_default() += u64::from(seen);
    }

    fn at_least(&self, times: u64) {
        assert!(
            self.0.values().all(|&count| count >= times),
            "{:#?}",
            self.0
        );
    }
}

/// Properties that could not be read and questions without an answer may turn out to be
/// anything. Whatever is certain without them stays so.
#[test]
fn nothing_certain_is_taken_back_when_more_is_known() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(400) {
        let mut random = Random(seed);
        let (text, program, config) = vague_program(&mut random);
        let script = World::default().script(&mut random, 25);
        let mut vague = Desk::new(&program, &config, |request| {
            match is_declined(request, seed) {
                true => Outcome::Failed(ProviderError::Refused("no".into())),
                false => random::opinion(request, seed),
            }
        });
        let mut clear = Desk::new(&program, &config, |request| random::opinion(request, seed));
        for (step, (at, inputs)) in script.into_iter().enumerate() {
            clear.step(at, random::clear_up(&mut random, &inputs));
            vague.step(at, inputs);
            let (before, after) = (vague.looks(), clear.looks());
            for (key, before) in &before {
                let after = &after[key];
                let place =
                    || format!("seed {seed} step {step} {key}\n{before:?} {after:?}\n{text}");
                let (old, new) = (vague.truths(*key), clear.truths(*key));
                let turned = |(old, new): (&Option<bool>, &Option<bool>)| {
                    old.is_some() && new.is_some() && old != new
                };
                assert!(
                    !old.iter().zip(&new).any(turned),
                    "{old:?} {new:?} {}",
                    place()
                );
                let out = vague.fails(*key);
                seen.note("hidden for certain", out);
                assert!(
                    !out || *before == Look::Hidden && *after == Look::Hidden,
                    "{}",
                    place()
                );
                let Look::Listed {
                    certain,
                    pinned,
                    highlighted,
                } = before
                else {
                    continue;
                };
                seen.note(
                    "not certain, and hidden later",
                    !certain && *after == Look::Hidden,
                );
                match after {
                    Look::Hidden => assert!(!certain, "{}", place()),
                    Look::Listed {
                        certain: later,
                        pinned: pins,
                        highlighted: lights,
                    } => {
                        seen.note("became certain", !certain && *later);
                        seen.note("pinned", *pinned);
                        seen.note("highlighted", *highlighted);
                        assert!(
                            certain <= later && pinned <= pins && highlighted <= lights,
                            "{}",
                            place()
                        );
                    }
                }
            }
        }
    }
    seen.at_least(20);
}

/// Whatever windows there are and whatever is known about them.
#[test]
fn what_the_checkup_says_never_happens_does_not() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(700) {
        let mut random = Random(seed);
        let shape = Shape {
            deep: random.chance(30),
            ..Shape::EVERYTHING
        };
        let (text, program) = random::program(&mut random, shape);
        let problems = Checkup::of(&program).problems;
        let mut config = patient(random::config(&mut random, &program));
        if let Some(model) = &mut config.model {
            model.profile = None;
        }
        let script = World::default().script(&mut random, 25);
        let mut vague = Desk::new(&program, &config, |request| random::answer(request, seed));
        let mut clear = Desk::new(&program, &config, |request| random::opinion(request, seed));
        for (step, (at, inputs)) in script.into_iter().enumerate() {
            clear.step(at, random::clear_up(&mut random, &inputs));
            clear.ask_everything(at);
            vague.step(at, inputs);
            for desk in [&vague, &clear] {
                let looks = desk.looks();
                for (key, window) in &desk.engine.windows {
                    let holds = |rule: &usize| desk.truths(*key)[*rule] == Some(true);
                    let is_listed_for_certain =
                        matches!(looks[key], Look::Listed { certain: true, .. });
                    for problem in &problems {
                        let happens = match problem {
                            Problem::Rule(number) => holds(number),
                            // Every window is dropped or marked.
                            Problem::Filters(rules) => {
                                rules.iter().all(holds) || is_listed_for_certain
                            }
                            Problem::Branch { node, number, .. } => {
                                let node = &window.nodes[*node];
                                let is_certain = node.possible.branches.is_empty();
                                is_certain && node.via == Via::Branch(*number)
                            }
                            Problem::When { .. } | Problem::Question(_) => false,
                        };
                        assert!(
                            !happens,
                            "seed {seed} step {step} {key} {problem:?}\n{text}"
                        );
                    }
                }
            }
        }
        for problem in &problems {
            if let Problem::When { block, path, .. } = problem {
                let path: Vec<String> = path.iter().map(usize::to_string).collect();
                let inside = format!("on{block}.{}.", path.join("."));
                let mut acts = vague.acts.iter().chain(&clear.acts);
                let happens = acts.any(|act| act.starts_with(&inside));
                assert!(!happens, "seed {seed} {problem:?}\n{text}");
            }
            seen.note("rule", matches!(problem, Problem::Rule(_)));
            seen.note("branch", matches!(problem, Problem::Branch { .. }));
            seen.note("when", matches!(problem, Problem::When { .. }));
            seen.note("filters", matches!(problem, Problem::Filters(_)));
        }
    }
    seen.at_least(5);
}

/// An answer that the checkup says makes no difference makes none, as long as the other
/// decisions have a value. Otherwise it may be enough to see what comes out with any value,
/// but never that something else does.
#[test]
fn answers_that_the_checkup_calls_useless_change_nothing() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(400) {
        let mut random = Random(seed);
        let shape = Shape {
            deep: random.chance(30),
            moot: true,
            ..Shape::EVERYTHING
        };
        let (text, program) = random::program(&mut random, shape);
        let problems = Checkup::of(&program).problems.into_iter();
        let useless = problems.filter_map(|problem| match problem {
            Problem::Question(id) => Some(id),
            _ => None,
        });
        let useless: BTreeSet<NodeId> = useless.collect();
        // What can act, and the decisions that it depends on.
        let rules = program.rules.iter().enumerate();
        let rules = rules.map(|(number, rule)| (format!("rule{number}/"), &rule.uses.nodes));
        let blocks = program.blocks.iter().enumerate();
        let blocks = blocks.map(|(number, block)| (format!("on{number}."), &block.nodes));
        let actors = rules.chain(blocks);
        let actors = actors.map(|(name, nodes)| (name, with_all_behind(&program, nodes.clone())));
        let actors: Vec<(String, BTreeSet<NodeId>)> = actors.collect();
        if actors
            .iter()
            .all(|(_, behind)| behind.is_disjoint(&useless))
        {
            continue;
        }
        let mut config = patient(random::config(&mut random, &program));
        if let Some(model) = &mut config.model {
            model.profile = None;
            model.min_confidence = 0.0;
        }
        // Another answer every second time, and never none.
        let answer = |request: &Request, first: u64| {
            let is_this =
                |it: &CompiledQuery| (it.ask, &it.prompt) == (request.ask, &request.prompt);
            let useless = useless
                .iter()
                .filter_map(|id| program.nodes[*id].otherwise.as_ref());
            // Others may ask the same and make something of the answer.
            let same = program.queries().filter(|it| is_this(it)).count();
            let is_useless = useless.filter(|it| is_this(it)).count() == same;
            let first = seed + if is_useless { first } else { 0 };
            let mut answers = (first..).step_by(2).map(|it| random::opinion(request, it));
            let is_real =
                |it: &Outcome| !matches!(it, Outcome::Answer(it) if it.verdict == Verdict::Abstain);
            answers.find(is_real).unwrap()
        };
        let mut desks =
            [0, 1].map(|first| Desk::new(&program, &config, move |request| answer(request, first)));
        // Decisions mostly have a value then.
        let is_full = random.chance(70);
        // Those that have had one all the time.
        let all = 0..program.nodes.len();
        let mut settled: BTreeSet<NodeId> = all.clone().collect();
        let script = World::default().script(&mut random, 25);
        for (step, (at, inputs)) in script.into_iter().enumerate() {
            let inputs = match is_full {
                true => random::fill_in(&mut random, &inputs),
                false => random::clear_up(&mut random, &inputs),
            };
            for desk in &mut desks {
                desk.step(at, inputs.clone());
                desk.ask_everything(at);
            }
            let place = || format!("seed {seed} step {step} {useless:?}\n{text}");
            for key in desks[0].engine.keys() {
                let values = desks.each_ref().map(|desk| desk.values(key));
                let is_clear = |id: &NodeId| values.iter().all(|values| values[*id].is_some());
                let is_changed = |id: &NodeId| is_clear(id) && values[0][*id] != values[1][*id];
                settled.retain(is_clear);
                let truths = desks.each_ref().map(|desk| desk.truths(key));
                for (number, rule) in program.rules.iter().enumerate() {
                    let [one, two] = [truths[0][number], truths[1][number]];
                    // Only a filter that marks windows makes something of a condition that
                    // neither holds nor fails.
                    let marks =
                        rule.action == CompiledAction::Filter && rule.on_unknown == OnUnknown::Show;
                    let is_same = one == two || !marks && one.max(two) != Some(true);
                    let behind = &actors[number].1;
                    let is_settled = behind.iter().all(is_clear);
                    let is_open = !is_settled && (one.is_none() || two.is_none());
                    let name = &rule.name;
                    assert!(
                        is_same || is_open,
                        "{key} {name} {one:?} {two:?} {}",
                        place()
                    );
                    seen.note("rule", is_settled && behind.iter().any(is_changed));
                }
            }
            // Something to see here only comes up once in a hundred programs.
            for (name, behind) in &actors {
                let acts = desks.each_ref().map(|desk| {
                    let acts = desk.acts.iter().filter(|act| act.starts_with(name));
                    acts.collect::<Vec<_>>()
                });
                let is_same = acts[0] == acts[1] || !behind.is_subset(&settled);
                assert!(is_same, "{acts:?} {}", place());
            }
        }
    }
    seen.at_least(20);
}

/// The engine asks for as little as it can. Asking for the rest makes no difference.
#[test]
fn what_is_not_asked_would_change_nothing() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(800) {
        let mut random = Random(seed);
        let shape = Shape {
            deep: random.chance(30),
            ..NO_BLOCKS
        };
        let (text, program) = random::program(&mut random, shape);
        let config = patient(random::config(&mut random, &program));
        let script = World::default().script(&mut random, 25);
        let mut desk = Desk::new(&program, &config, |request| random::answer(request, seed));
        let mut now = 0;
        for (at, inputs) in script {
            desk.step(at, inputs);
            now = at;
        }
        // What a decision comes to for good, with all answers and with those that count when it
        // comes to hiding a window: a value, or nothing.
        let settled = |desk: &Desk| -> Vec<[Option<Option<Value>>; 2]> {
            let nodes = desk.engine.windows.values().flat_map(|it| &it.nodes);
            let settled = |possible: &Possible| match possible.single() {
                Ok(value) => Some(Some(value)),
                Err(Why::Missing(_) | Why::Failed(_) | Why::Doubt(_)) => Some(None),
                Err(Why::Pending(_) | Why::Idle(_)) => None,
            };
            nodes
                .map(|node| {
                    let strict = node.strict.as_ref().unwrap_or(&node.possible);
                    [settled(&node.possible), settled(strict)]
                })
                .collect()
        };
        let (looks, before, asked) = (desk.looks(), settled(&desk), desk.asked.len());
        desk.ask_everything(now);
        let all = desk.asked.len();
        seen.note("a question that was not put", all > asked);
        seen.note("a question that was", asked > 0);
        assert_eq!(desk.looks(), looks, "seed {seed}: {asked} of {all}\n{text}");
        for (number, (before, after)) in before.iter().zip(settled(&desk)).enumerate() {
            for (before, after) in before.iter().zip(&after) {
                seen.note("a decision that was given up", *before == Some(None));
                assert!(
                    before.is_none() || before == after,
                    "seed {seed}: decision {number} {before:?} {after:?}\n{text}"
                );
            }
        }
    }
    seen.at_least(20);
}

/// Whatever is asked can matter: the rest may turn out so that only this answer decides what
/// becomes of the window. The rules tell what to ask, whether or not anybody has measured the
/// model, so this one has a record for every question.
#[test]
fn every_question_can_make_a_difference() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(6000) {
        let mut random = Random(seed);
        // One moment of one window, and nothing that is unknown in two places.
        let shape = Shape {
            repeats: false,
            ..NO_BLOCKS
        };
        let (text, program) = random::program(&mut random, shape);
        let queries: Vec<_> = program.queries().cloned().collect();
        if queries.len() < 2 {
            continue;
        }
        // Where a question passes on what others have answered, its own answer can depend on
        // that, and is good for as little as theirs.
        let passes_on = |input: &InputDef| matches!(input.source, InputSource::Value(Ref::Node(_)));
        let chained = queries
            .iter()
            .any(|query| query.inputs.iter().any(passes_on));
        let mut config = patient(random::config(&mut random, &program));
        if let Some(profile) = config.model.as_mut().and_then(|it| it.profile.as_mut()) {
            *profile = random::records(&mut random, &program, 100);
            for record in profile.models.values_mut().flatten() {
                record.scale = vec![(0.0, 0.0), (1.0, 1.0)];
                if chained {
                    record.hides_from = Some(0.0);
                }
            }
        }
        let inputs = World::default().alone(&mut random);
        let outcome = |answers: &BTreeMap<&str, (usize, Vec<Answer>)>, round: usize| {
            let answer = |request: &Request| {
                let (number, answers) = &answers[request.prompt.as_str()];
                let shown = format!("{round} {:?}", request.inputs);
                let shown = crate::desktop::index::fnv1a(shown.as_bytes()) as usize;
                answers[number.wrapping_add(shown) % answers.len()].clone()
            };
            let mut desk = Desk::new(&program, &config, |it| Outcome::Answer(answer(it)));
            desk.step(0, inputs.clone());
            (desk.looks(), desk.evidence())
        };
        let mut known: BTreeMap<&str, Answer> = BTreeMap::new();
        let mut engine = Engine::new(program.clone(), config.clone());
        let mut effects = engine.step(0, inputs.clone());
        loop {
            let (ask, rest): (Vec<_>, Vec<_>) = queries
                .iter()
                .filter(|query| !known.contains_key(query.prompt.as_str()))
                .partition(|query| requests(&effects).any(|it| it.prompt == query.prompt));
            for query in &ask {
                let others = ask
                    .iter()
                    .chain(&rest)
                    .filter(|it| it.prompt != query.prompt);
                let others: Vec<_> = others.map(|it| (it.prompt.as_str(), answers(it))).collect();
                let total: usize = others.iter().map(|(_, answers)| answers.len()).product();
                // All combinations, those next to each other as different as can be.
                let mut tries = 0..total * if chained { 50 } else { 1 };
                let matters = tries.any(|number| {
                    let (round, mut number) = (number / total, number * 7919 % total);
                    let one = |answer: &Answer| (0, vec![answer.clone()]);
                    let mut all: BTreeMap<&str, (usize, Vec<Answer>)> = known
                        .iter()
                        .map(|(prompt, it)| (*prompt, one(it)))
                        .collect();
                    for (prompt, answers) in &others {
                        all.insert(prompt, (number % answers.len(), answers.clone()));
                        number /= answers.len();
                    }
                    let mut outcomes = answers(query).into_iter().map(|answer| {
                        all.insert(&query.prompt, one(&answer));
                        outcome(&all, round)
                    });
                    let first = outcomes.next();
                    outcomes.any(|other| Some(other) != first)
                });
                let prompt = &query.prompt;
                assert!(
                    matters,
                    "seed {seed}: {prompt} after {known:?}\n{text}\n{inputs:#?}"
                );
                seen.note("asked first", known.is_empty());
                seen.note("asked later", !known.is_empty());
                seen.note("asked where answers are passed on", chained);
            }
            let mut receipts = Vec::new();
            for request in requests(&effects) {
                let query = ask
                    .iter()
                    .find(|query| query.prompt == request.prompt)
                    .unwrap();
                let answer = random.one(&answers(query));
                receipts.push(receipt(request, Outcome::Answer(answer.clone())));
                known.insert(&query.prompt, answer);
            }
            if receipts.is_empty() {
                break;
            }
            effects = engine.step(0, receipts);
        }
    }
    seen.at_least(20);
}

fn requests(effects: &[Effect]) -> impl Iterator<Item = &Request> {
    effects.iter().filter_map(|effect| match effect {
        Effect::Ask(request) => Some(request),
        _ => None,
    })
}

/// Every answer a question can get, as far as random programs can tell them apart.
fn answers(query: &Arc<CompiledQuery>) -> Vec<Answer> {
    let verdicts: Vec<Verdict> = match query.ask {
        Ask::Decide => [true, false].map(Verdict::Bool).into(),
        Ask::Score => [0.0, 0.00001, 0.1, 0.2, 0.3, 0.5, 0.6, 0.7, 0.8, 0.9]
            .map(Verdict::Score)
            .into(),
        Ask::Choose => query.options.iter().cloned().map(Verdict::Choice).collect(),
    };
    let answer = |(verdict, confidence)| Answer {
        verdict,
        confidence: Some(confidence),
        model: Some("m".to_string()),
    };
    let answers = verdicts.iter().flat_map(|verdict| {
        // Turned down as too vague by some, taken for what it is, and good enough to hide.
        [0.4, 0.6, 0.9].map(|sure| answer((verdict.clone(), sure)))
    });
    answers.chain([answer((Verdict::Abstain, 0.9))]).collect()
}

/// Answers may take their time and overtake each other. In the end it is all the same.
#[test]
fn the_order_of_answers_makes_no_difference() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(300) {
        let mut random = Random(seed);
        // Which event of a burst acts depends on which one gets its answer first.
        let blocks = random.chance(50);
        let shape = Shape {
            blocks,
            measures: !blocks,
            deep: random.chance(30),
            ..Shape::EVERYTHING
        };
        let (text, program) = random::program(&mut random, shape);
        let config = patient(random::config(&mut random, &program));
        let script = World::default().script(&mut random, 25);
        let mut run = |haste: u64| {
            let mut engine = Engine::new(program.clone(), config.clone());
            let (mut open, mut acts, mut overtaken) = (Vec::new(), BTreeSet::new(), 0);
            let mut steps = script.clone().into_iter();
            let mut now = 0;
            loop {
                let next = steps.next();
                let is_over = next.is_none();
                let mut inputs = Vec::new();
                if let Some((at, more)) = next {
                    (now, inputs) = (at, more);
                }
                while (is_over || random.chance(haste)) && !open.is_empty() {
                    let latest = open.iter().map(|it: &Request| it.id).max();
                    let request = random.take(&mut open).unwrap();
                    overtaken += u64::from(latest == Some(request.id) && !open.is_empty());
                    inputs.push(receipt(&request, random::answer(&request, seed)));
                }
                if is_over && inputs.is_empty() {
                    break;
                }
                let effects = engine.step(now, inputs);
                open.extend(requests(&effects).cloned());
                acts.extend(effects.iter().filter_map(|effect| match effect {
                    Effect::Act(act) if act.id.starts_with("on") => Some(act.id.clone()),
                    _ => None,
                }));
            }
            (looks(&engine), acts, overtaken)
        };
        let (looks, acts, _) = run(100);
        for haste in [0, 20, 60] {
            let (other, others, overtaken) = run(haste);
            seen.note("one answer overtook another", overtaken > 0);
            seen.note("a block acted", !others.is_empty());
            assert_eq!(
                (&other, &others),
                (&looks, &acts),
                "seed {seed} {haste}\n{text}"
            );
        }
    }
    seen.at_least(20);
}

/// One thing that can happen to a window that questions are asked about.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Turn {
    /// It gets the number that the one before it had: the server hands them out again.
    Appear,
    Rename(&'static str),
    Vanish,
    AnswerOldest,
    AnswerLatest,
    TimeOut,
    /// Nothing happens until the engine wants to look again.
    Wait,
}

const TURNS: [Turn; 8] = [
    Turn::Appear,
    Turn::Rename("alpha"),
    Turn::Rename("gamma"),
    Turn::Vanish,
    Turn::AnswerOldest,
    Turn::AnswerLatest,
    Turn::TimeOut,
    Turn::Wait,
];

const WORK_AND_LOUD: &str = r#"version 2;
decision work: Bool = decide("work?", inputs=[window.title]);
decision loud: Bool = decide("loud?", inputs=[window.title, work]);
work=true: filter;
loud=true: highlight;"#;

/// The right answer to both questions.
fn is_so(question: &str, title: &str) -> bool {
    title == if question == "work" { "alpha" } else { "gamma" }
}

/// Whether all this can happen, one after the other. If so, what is on the screen in the end has
/// to be right for the window that is there and the title that it has by then.
fn play(program: &Arc<Compiled>, config: &Config, turns: &[Turn]) -> bool {
    let mut engine = Engine::new(program.clone(), config.clone());
    let mut open: Vec<Request> = Vec::new();
    let (mut now, mut generation, mut title) = (SECOND, 0, None);
    engine.step(now, vec![Input::Observing]);
    for (number, turn) in turns.iter().enumerate() {
        now += 10 * MILLISECOND;
        let event = |kind, generation, title: Option<&str>| {
            let fact = |title| Observation::known(Value::str(title), "test", now);
            let facts = title.map(|title| (FieldId::WindowTitle, fact(title)));
            Input::Event(WindowEvent {
                id: number as u64 + 1,
                at: now,
                server_time: None,
                kind,
                window: Some(WindowKey {
                    session: 1,
                    xid: 7,
                    generation,
                }),
                facts: facts.into_iter().collect(),
                stacking: None,
            })
        };
        let input = match *turn {
            Turn::Appear if title.is_none() => {
                (generation, title) = (generation + 1, Some("alpha"));
                event(EventKind::Create, generation, title)
            }
            Turn::Rename(new) if title.is_some_and(|old| old != new) => {
                title = Some(new);
                event(EventKind::TitleChanged, generation, title)
            }
            Turn::Vanish if title.is_some() => {
                title = None;
                event(EventKind::Destroy, generation, title)
            }
            Turn::AnswerOldest if !open.is_empty() => answer_rightly(open.remove(0)),
            Turn::AnswerLatest if open.len() > 1 => answer_rightly(open.pop().unwrap()),
            Turn::TimeOut if !open.is_empty() => {
                let outcome = Outcome::Failed(ProviderError::Timeout);
                receipt(&open.remove(0), outcome)
            }
            Turn::Wait if engine.next_wake().is_some_and(|at| at > now) => {
                now = engine.next_wake().unwrap();
                Input::Tick
            }
            _ => return false,
        };
        open.extend(requests(&engine.step(now, vec![input])).cloned());
    }

    let looks: Vec<Look> = looks(&engine).into_values().collect();
    let Some(title) = title else {
        assert_eq!(looks, [], "{turns:?}");
        return true;
    };
    let (work, loud) = (is_so("work", title), is_so("loud", title));
    let counts = config.model.as_ref().unwrap().profile.is_none();
    let is_right = |look: &Look| match look {
        Look::Hidden => !work && counts,
        Look::Listed {
            certain,
            highlighted,
            ..
        } => (work || !certain) && (loud || !highlighted),
    };
    assert!(looks.iter().all(is_right), "{turns:?}: {looks:?}");
    // A question is given up on after four attempts. Some may end while nothing else happens.
    let ends = |turn: &&Turn| matches!(turn, Turn::TimeOut | Turn::Wait);
    let may_give_up = turns.iter().filter(ends).count() > 3;
    if open.is_empty() && engine.next_wake().is_none() && !may_give_up {
        let settled = match counts && !work {
            true => Look::Hidden,
            false => Look::Listed {
                certain: work,
                pinned: false,
                highlighted: loud,
            },
        };
        assert_eq!(looks, [settled], "{turns:?}");
    }
    true
}

fn answer_rightly(request: Request) -> Input {
    let title = request
        .inputs
        .iter()
        .find_map(|input| match &input.content {
            Content::Fact(Fact::Known(Value::Str(title))) => Some(title),
            _ => None,
        });
    let answer = Answer {
        verdict: Verdict::Bool(is_so(&request.name, title.unwrap())),
        confidence: Some(0.9),
        model: Some("m".to_string()),
    };
    receipt(&request, Outcome::Answer(answer))
}

/// Everything that can happen from here on, up to so many turns altogether. Returns in how many
/// ways that goes.
fn play_on(program: &Arc<Compiled>, config: &Config, turns: &mut Vec<Turn>, most: usize) -> u64 {
    if !play(program, config, turns) {
        return 0;
    }
    let mut ways = 1;
    if turns.len() < most {
        for turn in TURNS {
            turns.push(turn);
            ways += play_on(program, config, turns, most);
            turns.pop();
        }
    }
    ways
}

/// An answer may be about a title that the window does not have any more, or about a window that
/// is gone and whose number another one has got. Nothing of that ever shows, in whatever order
/// things happen, and once there is nothing to wait for, everything is settled.
/// `WMINSPECT_TURNS` says how many things happen.
#[test]
fn every_order_of_events_and_answers_comes_out_right() {
    let most = std::env::var("WMINSPECT_TURNS").map_or(7, |number| {
        number.parse().expect("WMINSPECT_TURNS is a number")
    });
    let program = compile(WORK_AND_LOUD);
    for profile in [None, Some(Profile::default())] {
        let config = Config {
            model: Some(ModelPolicy {
                provider: "mock".to_string(),
                model: "m".to_string(),
                allowed: [Sensitivity::Title].into(),
                min_confidence: 0.0,
                profile,
            }),
            settle: 0,
            request_timeout: 1000 * SECOND,
            ..Config::default()
        };
        let ways: u64 = std::thread::scope(|scope| {
            let (program, config) = (&program, &config);
            let begin = |turns: [Turn; 3]| {
                scope.spawn(move || play_on(program, config, &mut turns.into(), most))
            };
            let pairs = TURNS
                .iter()
                .flat_map(|one| TURNS.map(|other| (*one, other)));
            let tasks: Vec<_> = pairs
                .map(|(one, other)| begin([Turn::Appear, one, other]))
                .collect();
            tasks.into_iter().map(|task| task.join().unwrap()).sum()
        });
        assert!(ways > 1000, "only {ways}");
        println!("{ways} ways in up to {most} steps");
    }
}

/// A condition about recent events holds for a whole burst of them. The first event for which
/// it does acts, and the next one that acts has none of the earlier events in common with it.
#[test]
fn a_burst_is_reported_once() {
    const KINDS: [&str; 5] = [
        "configure",
        "title_changed",
        "property_changed",
        "map",
        "unmap",
    ];
    const MEASURES: [&str; 5] = [
        "count()>0",
        "count()>1",
        "count()<3",
        "distinct_sizes()>1",
        "size_reversals()>0",
    ];
    let mut seen = Seen::default();
    for seed in 0..random::runs(1000) {
        let mut random = Random(seed);
        let on = random.one(&KINDS);
        let counted = match random.below(3) {
            0 => String::new(),
            1 => format!(".kind({on})"),
            _ => format!(".kind({})", random.one(&KINDS)),
        };
        let last = random.one(&[100, 300]);
        let measure = random.one(&MEASURES);
        let also = random.one(&["wm.modal", "not(wm.modal)", "window.title<>\"\""]);
        let condition = format!("all(events.of(window){counted}.last({last}ms).{measure}, {also})");
        let script = World::default().script(&mut random, 100);
        let acts = |rules: &str| -> Vec<(WindowKey, Micros)> {
            let mut engine =
                Engine::new(compile(&format!("version 2; {rules}")), Config::default());
            let mut acts = Vec::new();
            for (at, inputs) in &script {
                let effects = engine.step(*at, inputs.clone());
                acts.extend(effects.into_iter().filter_map(|effect| match effect {
                    Effect::Act(act) => Some((act.window?, *at)),
                    _ => None,
                }));
            }
            acts
        };
        let once = acts(&format!(
            "on {on} {{ when {condition} {{ highlight(window); }} }}"
        ));
        // What a decision looks at is its own affair, so this acts every time.
        let always = acts(&format!(
            "decision held: Bool {{ when {condition} => true; }}
             on {on} {{ when held {{ highlight(window); }} }}"
        ));
        let mut right = Vec::new();
        for (number, (window, at)) in always.iter().enumerate() {
            let near = |(other, before): &(WindowKey, Micros)| {
                other == window && at - before < last * MILLISECOND
            };
            if !always[..number].iter().any(near) {
                right.push((*window, *at));
            }
        }
        assert_eq!(once, right, "seed {seed}: on {on} {condition}\n{always:?}");
        seen.note("reported", !once.is_empty());
        seen.note("not reported again", always.len() > once.len());
        let again = |(window, _): &(WindowKey, Micros)| {
            once.iter().filter(|(other, _)| other == window).count() > 1
        };
        seen.note("a second burst", once.iter().any(again));
    }
    seen.at_least(20);
}

/// A window that is hidden for certain would be hidden as well if the answers that nothing
/// backs had never come.
#[test]
fn answers_that_nothing_backs_hide_no_window() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(400) {
        let mut random = Random(seed);
        let shape = Shape {
            deep: random.chance(50),
            ..NO_BLOCKS
        };
        let (text, program) = random::program(&mut random, shape);
        let config = patient(random::config(&mut random, &program));
        let script = World::default().script(&mut random, 25);
        let mut desk = Desk::new(&program, &config, |request| random::answer(request, seed));
        let mut wary = Desk::new(&program, &config, |request| {
            let answer = random::answer(request, seed);
            match counts_without_a_record(&program, &config, request, &answer) {
                true => Outcome::Failed(ProviderError::Refused("not backed".into())),
                false => answer,
            }
        });
        for (step, (at, inputs)) in script.into_iter().enumerate() {
            desk.step(at, inputs.clone());
            wary.step(at, inputs);
            if shape.deep {
                desk.ask_everything(at);
                wary.ask_everything(at);
            }
            let looks = wary.looks();
            for key in desk.engine.keys() {
                let nodes = |desk: &Desk| desk.engine.windows[&key].nodes.clone();
                for (number, (node, other)) in nodes(&desk).iter().zip(&nodes(&wary)).enumerate() {
                    let shown = |it: &Standing| match &it.result {
                        Ok(value) => Some(Some(value.clone())),
                        Err(Why::Missing(_) | Why::Failed(_) | Why::Doubt(_)) => Some(None),
                        Err(Why::Pending(_) | Why::Idle(_)) => None,
                    };
                    let (Some(shown), Some(other)) = (shown(node), shown(other)) else {
                        continue;
                    };
                    let is_sure = node.to_be_sure() == Next::Done;
                    seen.note("passed on without a doubt", is_sure);
                    seen.note("passed on with a doubt", !is_sure);
                    assert!(
                        !is_sure || shown == other,
                        "seed {seed} step {step} {key} decision {number}: {shown:?} {other:?}\n{text}"
                    );
                }
                let (hidden, also) = (desk.fails(key), looks[&key] == Look::Hidden);
                seen.note("hidden", hidden);
                seen.note(
                    "not hidden for want of a record",
                    !hidden && desk.would_fail(key),
                );
                assert!(!hidden || also, "seed {seed} step {step} {key}\n{text}");
            }
        }
    }
    seen.at_least(20);
}

/// Being asked can tell a model something that no question contains. Then the user has been
/// warned. Any other question is put just the same in a world that only differs in what the
/// model may not see.
#[test]
fn being_asked_gives_away_nothing_without_a_warning() {
    let mut seen = Seen::default();
    for seed in 0..random::runs(1500) {
        let mut random = Random(seed);
        let shape = Shape {
            deep: random.chance(30),
            ..Shape::EVERYTHING
        };
        let (text, program) = random::program(&mut random, shape);
        let config = random::config(&mut random, &program);
        let Some(model) = &config.model else { continue };
        let script = World::default().script(&mut random, 25);
        let script = script.into_iter().map(|(at, inputs)| {
            let others = random::disguise(&mut random, at, &inputs, &model.allowed);
            (at, inputs, others)
        });
        let script: Vec<_> = script.collect();
        let occasions = disclosure::occasions(&program, &config.view, &model.allowed);
        let telling = occasions.iter().filter(|(_, fields)| !fields.is_empty());
        // Two decisions may well ask the same, so go by what the questions say.
        let telling: BTreeSet<&str> = telling
            .flat_map(|(name, _)| prompts(&program, name))
            .collect();
        let answer = |request: &Request| random::answer(request, seed);
        let differs = script.iter().any(|(_, inputs, others)| inputs != others);
        if telling.is_empty() {
            // Everything the model hears is the same, also when it is slow or fails.
            let engine = || Engine::new(program.clone(), config.clone());
            let (mut here, mut there) = (engine(), engine());
            let mut open: Vec<Request> = Vec::new();
            for (step, (at, mut inputs, mut others)) in script.into_iter().enumerate() {
                if random.chance(30)
                    && let Some(request) = random.take(&mut open)
                {
                    let refused = ProviderError::Refused("no".into());
                    let outcome = match random.below(10) {
                        0 => Outcome::Failed(ProviderError::Timeout),
                        1 => Outcome::Failed(refused),
                        _ => answer(&request),
                    };
                    others.push(receipt(&request, outcome.clone()));
                    inputs.push(receipt(&request, outcome));
                }
                let effects = [here.step(at, inputs), there.step(at, others)];
                let [heard, elsewhere] = effects.each_ref().map(|effects| {
                    let heard = |it: &&Effect| matches!(it, Effect::Ask(_) | Effect::Cancel(_));
                    effects.iter().filter(heard).collect::<Vec<_>>()
                });
                assert_eq!(heard, elsewhere, "seed {seed} step {step}\n{text}");
                let cancelled = heard.iter().any(|it| matches!(it, Effect::Cancel(_)));
                seen.note("no warning, and a question", differs && !heard.is_empty());
                seen.note("no warning, and one given up", differs && cancelled);
                open.extend(requests(&effects[0]).cloned());
            }
            continue;
        }
        let config = Config {
            view: config.view,
            ..patient(config.clone())
        };
        let desk = || Desk::new(&program, &config, answer);
        let (mut here, mut there) = (desk(), desk());
        for (step, (at, inputs, others)) in script.into_iter().enumerate() {
            here.step(at, inputs);
            there.step(at, others);
            let asked = |desk: &Desk, is_telling: bool| -> BTreeSet<String> {
                let asked = desk.asked.iter();
                let asked = asked.filter(|it| telling.contains(&*it.prompt) == is_telling);
                let asked = asked.map(|it| (&it.prompt, it.ask, &it.options, &it.inputs));
                asked
                    .map(|it| serde_json::to_string(&it).unwrap())
                    .collect()
            };
            let quiet = asked(&here, false);
            assert_eq!(
                quiet,
                asked(&there, false),
                "seed {seed} step {step}\n{text}"
            );
            let comes_true = asked(&here, true) != asked(&there, true);
            seen.note("a warning that comes true", comes_true);
            seen.note(
                "a question without a warning next to it",
                comes_true && !quiet.is_empty(),
            );
        }
    }
    seen.at_least(20);
}

/// What the questions of that name say.
fn prompts<'a>(program: &'a Compiled, name: &str) -> Vec<&'a str> {
    let nodes = program.nodes.iter();
    let nodes = nodes.filter_map(|node| Some((&node.name, node.otherwise.as_ref()?)));
    let lets = program.blocks.iter().flat_map(|block| &block.lets);
    let queries = nodes.chain(lets.map(|def| (&def.name, &def.query)));
    let queries = queries.filter(|(other, _)| *other == name);
    queries.map(|(_, query)| query.prompt.as_str()).collect()
}

/// Whether an answer gives a value, but not one that may hide windows.
fn counts_without_a_record(
    program: &Compiled,
    config: &Config,
    request: &Request,
    answer: &Outcome,
) -> bool {
    let names = |query: &CompiledQuery| {
        let names = query.inputs.iter().map(|input| &input.name);
        names.eq(request.inputs.iter().map(|input| &input.name))
    };
    let mut queries = program.queries();
    let same = |query: &&Arc<CompiledQuery>| {
        (query.ask, &query.prompt) == (request.ask, &request.prompt) && names(query)
    };
    let query = queries.find(same).unwrap();
    let mut ledger = Ledger::new(config);
    let model = config.model.as_ref().unwrap();
    let question = Question::new(query, request.inputs.clone(), model);
    let again = ledger.ask(0, "", &question).unwrap();
    let Input::Receipt(completion) = receipt(&again, answer.clone()) else {
        unreachable!()
    };
    ledger.receive(0, completion);
    let (state, _) = ledger.state(&question.key, 0);
    matches!(state, State::Ready(_)) && !ledger.is_proven(&question.key)
}

/// Right for something unknown is what is right whatever it turns out to be.
fn common<'a>(mut looks: impl Iterator<Item = &'a Look>) -> Look {
    let first = looks.next().unwrap();
    match looks.all(|look| look == first) {
        true => first.clone(),
        false => UNDECIDED,
    }
}

/// Every state a window can be in as far as the sheet `semantic-clean` cares: each property
/// has one of its values, is not there or could not be read, and the model gives one of its
/// answers or none.
#[test]
fn every_state_of_semantic_clean_is_judged_right() {
    use FieldId::*;
    let sheet = crate::dsl::builtin_sheet_preset("semantic-clean").unwrap();
    let program = compile(sheet.rule_text);
    let roles = program.queries().next().unwrap().options.clone();

    let names = |names: &[&str]| names.iter().map(|&name| Value::sym(name)).collect();
    let (flags, sizes) = ([true, false].map(Value::Bool), [1, 500].map(Value::Int));
    let properties: [(FieldId, Vec<Value>); 7] = [
        (WmType, names(WINDOW_TYPES)),
        (WmTypeSource, names(TYPE_SOURCES)),
        (OverrideRedirect, flags.to_vec()),
        (InputOnly, flags.to_vec()),
        (GeomWidth, sizes.to_vec()),
        (GeomHeight, sizes.to_vec()),
        (MapState, names(MAP_STATES)),
    ];
    // Behind its values, each property has two more states.
    let sizes = properties.each_ref().map(|(_, values)| values.len() + 2);
    let digit = |state: usize, position: usize| {
        let below: usize = sizes[..position].iter().product();
        (state / below % sizes[position], below)
    };
    let facts = |state: usize| {
        let facts = properties
            .iter()
            .enumerate()
            .map(|(position, (field, values))| {
                let (digit, _) = digit(state, position);
                let fact = match values.get(digit) {
                    Some(value) => Fact::Known(value.clone()),
                    None if digit == values.len() => Fact::Missing(Reason::NotSet),
                    None => Fact::Missing(Reason::SnapshotUnavailable),
                };
                (*field, fact)
            });
        facts.collect::<Vec<_>>()
    };

    let config = patient(Config {
        model: Some(ModelPolicy {
            provider: "mock".into(),
            model: "m".into(),
            allowed: [Sensitivity::Basic, Sensitivity::Title].into(),
            min_confidence: 0.5,
            profile: None,
        }),
        ..Config::default()
    });
    // One window for every answer, told apart by the title.
    let answer = |title: &str| {
        let answer = |verdict| {
            Outcome::Answer(Answer {
                verdict,
                confidence: Some(0.9),
                model: None,
            })
        };
        match title {
            "abstain" => Some(answer(Verdict::Abstain)),
            "late" => Some(Outcome::Failed(ProviderError::Timeout)),
            "waiting" => None,
            role => Some(answer(Verdict::Choice(role.to_string()))),
        }
    };
    let no_answers = ["abstain", "late", "waiting"].map(str::to_string);
    let titles = [&roles[..], &no_answers].concat();
    let judge = |state: usize| -> Vec<Look> {
        let windows = titles.iter().zip(1..).map(|(title, number)| {
            let title = (WindowTitle, Fact::Known(Value::str(title.as_str())));
            let facts = facts(state).into_iter().chain([title]);
            let observed = |(field, fact)| {
                let (source, at) = ("test".into(), 0);
                (field, Observation { fact, source, at })
            };
            Input::Event(WindowEvent {
                id: number,
                at: 0,
                server_time: None,
                kind: EventKind::Create,
                window: Some(WindowKey {
                    session: 1,
                    xid: number as u32,
                    generation: 1,
                }),
                facts: facts.map(observed).collect(),
                stacking: None,
            })
        });
        let mut engine = Engine::new(program.clone(), config.clone());
        let effects = engine.step(0, windows.collect());
        let receipts = requests(&effects).filter_map(|request| {
            let Content::Fact(Fact::Known(title)) = &request.inputs[0].content else {
                unreachable!()
            };
            Some(receipt(request, answer(title.as_str()?)?))
        });
        engine.step(0, receipts.collect());
        looks(&engine).into_values().collect()
    };

    let total: usize = sizes.iter().product();
    let judged: Vec<OnceCell<Vec<Look>>> = vec![OnceCell::new(); total];
    let judged = |state: usize| judged[state].get_or_init(|| judge(state));
    let mut seen = Seen::default();
    let part = if cfg!(debug_assertions) { 61 } else { 1 };
    for state in (0..total).step_by(part) {
        let looks = judged(state);
        // Without an answer any role is possible.
        let (answered, unanswered) = looks.split_at(roles.len());
        let right = common(answered.iter());
        assert_eq!(
            unanswered,
            [&right, &right, &right].map(Clone::clone),
            "{:?}",
            facts(state)
        );
        for look in looks {
            seen.note("hidden", *look == Look::Hidden);
            seen.note("undecided", *look == UNDECIDED);
            seen.note("shown", !matches!(look, Look::Hidden) && *look != UNDECIDED);
        }
        let mut positions = 0..properties.len();
        let Some(lost) = positions.find(|&it| digit(state, it).0 == sizes[it] - 1) else {
            // Everything is known, if only that it is not there. A decision passes over that,
            // so nothing is left open but what a rule compares itself.
            let compared = properties.len() - 1;
            let is_there = digit(state, compared).0 < sizes[compared] - 2;
            let open = answered.contains(&UNDECIDED);
            assert!(!(is_there && open), "{:?}", facts(state));
            continue;
        };
        let (last, below) = digit(state, lost);
        for (number, look) in looks.iter().enumerate() {
            let cases = (1..=last).map(|less| &judged(state - less * below)[number]);
            let right = common(cases);
            assert_eq!(*look, right, "{} {:?}", titles[number], facts(state));
        }
    }
    seen.at_least(20);
}
