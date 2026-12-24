//! Event blocks: each event that sets one off gets a run of its own, with everything as it
//! was at that moment. A run lasts until its questions are answered; the world moves on.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::engine::Engine;
use super::history::Reach;
use super::ledger::{Asker, Subscriber};
use super::logic::{Next, Step, Truth, Why};
use super::scene::{Reading, Reads, Scene, Standing, Times};
use super::*;
use crate::core::facts::{FieldId, Observation, SECOND};
use crate::dsl::v2::check::{
    CompiledAction, CompiledBlock, CompiledStmt, EventQuery, Moment, NodeId, TRACE_LEAD,
};

/// A trace of a window that stays open ends here.
const LONGEST_TRACE: Micros = 60 * SECOND;

/// A condition about recent events: its block, its position there, and whose events it is about.
pub(super) type EventCondition = (usize, Vec<usize>, Vec<Option<WindowKey>>);

/// One event block at work on one event.
pub(super) struct Run {
    id: u64,
    block: usize,
    event: Arc<WindowEvent>,
    pub at: Micros,
    window: Option<WindowKey>,
    facts: Facts,
    times: Times,
    previous: Option<(WindowKey, Facts)>,
    session: Facts,
    context: Facts,
    nodes: Vec<Standing>,
    lets: Vec<Standing>,
    /// Statements that have been carried out, by their position.
    done: BTreeSet<Vec<usize>>,
    /// Conditions about recent events that held, by their position, and whether this event was
    /// the first of its burst to find that. Settled once, however long the run lasts.
    bursts: BTreeMap<Vec<usize>, bool>,
    due: bool,
}

impl Run {
    pub fn standings(&self) -> impl Iterator<Item = &Standing> {
        self.nodes.iter().chain(&self.lets)
    }

    pub fn revisit(&mut self) {
        self.due = true;
    }

    /// When a failed question may be put again.
    pub fn wake(&self) -> Option<Micros> {
        self.standings().filter_map(|standing| standing.retry).min()
    }

    pub(super) fn scene<'a>(&'a self, engine: &'a Engine) -> Scene<'a> {
        Scene {
            clock: engine.now,
            window: self.window,
            facts: &self.facts,
            times: self.times,
            previous: self.previous.as_ref().map(|(key, facts)| (*key, facts)),
            session: &self.session,
            context: &self.context,
            nodes: &self.nodes,
            lets: &self.lets,
            history: &engine.history,
            reach: Reach {
                now: self.at,
                upto: self.event.id,
            },
            reading: Reading::default(),
            noted: None,
        }
    }

    fn subscriber(&self) -> Subscriber {
        Subscriber {
            window: self.window,
            asker: Asker::Run(self.id),
            revision: 0,
            event: self.event.id,
        }
    }
}

/// Evidence whose stretch of time has not ended yet.
pub(super) struct Collection {
    action: Action,
    window: Option<WindowKey>,
    pub from: Micros,
    /// Unknown while it waits for the window to go away.
    to: Option<Micros>,
    limit: Micros,
}

impl Collection {
    pub fn end(&self) -> Micros {
        self.to.unwrap_or(self.limit)
    }
}

impl Engine {
    pub(super) fn start_runs(&mut self, event: &Arc<WindowEvent>) {
        let program = self.program.clone();
        let window = event.window.and_then(|key| self.windows.get(&key));
        let kind = window.and_then(|window| window.symbol(FieldId::WindowKind));
        if kind == Some("frame") && !self.config.view.include_frames {
            // The client inside reports the same.
            return;
        }
        for (number, block) in program.blocks.iter().enumerate() {
            if block.event != event.kind {
                continue;
            }
            self.last_run += 1;
            let run = self.run(self.last_run, number, event);
            self.runs.insert(run.id, run);
        }
    }

    /// A block that is about to work on the latest event.
    pub(super) fn run(&self, id: u64, block: usize, event: &Arc<WindowEvent>) -> Run {
        let window = event.window.and_then(|key| self.windows.get(&key));
        Run {
            id,
            block,
            event: event.clone(),
            at: event.at,
            window: event.window,
            facts: window.map(|w| w.facts.clone()).unwrap_or_default(),
            times: window.map(|w| w.times).unwrap_or_default(),
            previous: self.previous().cloned(),
            session: self.session.clone(),
            context: self.context.clone(),
            nodes: vec![Standing::default(); self.program.nodes.len()],
            lets: vec![Standing::default(); self.program.blocks[block].lets.len()],
            done: BTreeSet::new(),
            bursts: BTreeMap::new(),
            due: true,
        }
    }

    /// Returns whether there was anything to do.
    pub(super) fn visit_runs(&mut self) -> bool {
        let now = self.now;
        let due: Vec<u64> = self
            .runs
            .values()
            .filter(|run| run.due || run.wake().is_some_and(|at| at <= now))
            .map(|run| run.id)
            .collect();
        let program = self.program.clone();
        let visited = !due.is_empty();
        for id in due {
            let mut run = self.runs.remove(&id).unwrap();
            let block = &program.blocks[run.block];
            run.due = false;
            self.refresh_run(&mut run, block);
            let on = format!("on {}", block.event.name());
            let waiting = self.walk(&mut run, block, &block.body, &on, &mut Vec::new());
            if waiting || run.wake().is_some() {
                self.runs.insert(id, run);
            } else {
                self.stop_waiting(run.standings());
            }
        }
        visited
    }

    fn refresh_run(&mut self, run: &mut Run, block: &CompiledBlock) {
        let program = self.program.clone();
        for &id in &block.nodes {
            let node = &program.nodes[id];
            let mut new = run.scene(self).decide(node, id, &self.ledger);
            let old = &run.nodes[id];
            self.succeed(&node.name, old, &mut new, run.subscriber(), Place::Block);
            run.nodes[id] = new;
        }
    }

    /// Put the questions of these decisions. Returns whether that got anywhere.
    fn ask_nodes(&mut self, run: &mut Run, block: &CompiledBlock, wants: &[NodeId]) -> bool {
        let mut progress = false;
        for &id in wants {
            if let Some(question) = run.nodes[id].unasked().cloned() {
                let name = self.program.nodes[id].name.clone();
                self.put(&name, &question);
                progress = true;
            }
        }
        if progress {
            self.refresh_run(run, block);
        }
        progress
    }

    /// Carry out what can be carried out. Returns whether something waits for an answer.
    fn walk(
        &mut self,
        run: &mut Run,
        block: &CompiledBlock,
        body: &[CompiledStmt],
        because: &str,
        path: &mut Vec<usize>,
    ) -> bool {
        let mut waiting = false;
        for (number, stmt) in body.iter().enumerate() {
            path.push(number);
            waiting |= match stmt {
                CompiledStmt::Let(number) => self.ask_let(run, block, *number),
                CompiledStmt::Act(action) => {
                    if run.done.insert(path.clone()) {
                        self.act(run, block, action, because, path);
                    }
                    false
                }
                CompiledStmt::When {
                    condition,
                    text,
                    body,
                    uses,
                    ..
                } => loop {
                    let truth = run.scene(self).eval(condition, &mut Reads::default());
                    match truth {
                        Truth::True => {
                            // Otherwise another event of the same burst has seen to it.
                            break self.is_first(run, path, &uses.events)
                                && self.walk(run, block, body, text, path);
                        }
                        Truth::False => break false,
                        Truth::Unknown(unknown) if unknown.lost().is_some() => {
                            self.unjudged.insert(run.event.id);
                            break false;
                        }
                        Truth::Unknown(unknown) => match unknown.to_hold {
                            Next::Open(Step::Ask(wants)) if self.ask_nodes(run, block, &wants) => {}
                            Next::Open(Step::Wait(_)) => break true,
                            _ => break false,
                        },
                    }
                },
            };
            path.pop();
        }
        waiting
    }

    /// Whether a condition that looks at these events holds for the first time in a burst. Two
    /// times belong to the same burst if there can be an event that counts for both.
    fn is_first(&mut self, run: &mut Run, path: &[usize], events: &[EventQuery]) -> bool {
        let Some(last) = events.iter().map(|query| query.last).max() else {
            return true;
        };
        if let Some(first) = run.bursts.get(path) {
            return *first;
        }
        let scene = run.scene(self);
        let whose = events.iter().map(|query| scene.window_of(query)).collect();
        let held = self.held.entry((run.block, path.to_vec(), whose));
        let held = held.or_default();
        let first = !held.iter().any(|at| at.abs_diff(run.at) < last);
        held.insert(run.at);
        run.bursts.insert(path.to_vec(), first);
        first
    }

    fn ask_let(&mut self, run: &mut Run, block: &CompiledBlock, number: usize) -> bool {
        let def = &block.lets[number];
        loop {
            let mut new = run.scene(self).ask(&def.query, &self.ledger);
            let old = &run.lets[number];
            self.succeed(&def.name, old, &mut new, run.subscriber(), Place::Block);
            let (question, result) = (new.unasked().cloned(), new.result.clone());
            run.lets[number] = new;
            match (question, result) {
                (Some(question), _) => {
                    self.put(&def.name, &question);
                    self.refresh_run(run, block);
                }
                (None, Err(Why::Idle(wants))) if self.ask_nodes(run, block, &wants) => {}
                (None, result) => return matches!(result, Err(Why::Pending(_))),
            }
        }
    }

    fn act(
        &mut self,
        run: &Run,
        block: &CompiledBlock,
        action: &CompiledAction,
        because: &str,
        path: &[usize],
    ) {
        let title = |facts: &Facts| {
            let title = facts.get(&FieldId::WindowTitle);
            title.and_then(Observation::value).cloned()
        };
        let current = run.window.map(|key| (key, title(&run.facts)));
        let previous = run.previous.as_ref();
        let previous = previous.map(|(key, facts)| (*key, title(facts)));
        let target = match action {
            CompiledAction::Pin(Moment::Previous) | CompiledAction::Highlight(Moment::Previous) => {
                previous.clone()
            }
            _ => current,
        };
        let names = block.lets.iter().map(|def| &def.name).zip(&run.lets);
        let nodes = block.nodes.iter().map(|&id| {
            let name = &self.program.nodes[id].name;
            (name, &run.nodes[id])
        });
        let position: Vec<String> = path.iter().map(usize::to_string).collect();
        let mut result = Action {
            id: format!("on{}.{}/{}", run.block, position.join("."), run.event.id),
            event: run.event.id,
            on: run.event.kind,
            window: target.as_ref().map(|(key, _)| *key),
            title: target.and_then(|(_, title)| title),
            previous: previous.filter(|_| run.event.kind == EventKind::ActiveWindowChanged),
            because: because.to_string(),
            labels: nodes
                .chain(names)
                .map(|(name, standing)| (name.clone(), standing.state()))
                .filter(|(_, state)| *state != State::Idle)
                .collect(),
            gaps: gaps(&run.lets),
            kind: ActionKind::Highlight,
        };
        match action {
            CompiledAction::Filter => {}
            CompiledAction::Highlight(_) => self.effects.push(Effect::Act(result)),
            CompiledAction::Pin(_) => {
                if let Some(window) = result.window.and_then(|key| self.windows.get_mut(&key)) {
                    window.pinned_by_block = Some(because.to_string());
                    window.look_again();
                }
                result.kind = ActionKind::Pin;
                self.effects.push(Effect::Act(result));
            }
            CompiledAction::Capture { .. } | CompiledAction::SaveTrace => {
                let ended = match run.event.kind {
                    EventKind::Destroy => Some(run.at),
                    _ => run.window.and_then(|key| self.history.end_of(key)),
                };
                result.window = run.window;
                self.collect(action, result, run.at, ended);
            }
        }
    }

    /// Start gathering evidence around the moment `at`. `ended` is when the window went
    /// away, if it has.
    pub(super) fn collect(
        &mut self,
        what: &CompiledAction,
        action: Action,
        at: Micros,
        ended: Option<Micros>,
    ) {
        let (from, to) = match what {
            CompiledAction::Capture { before, after } => {
                (at.saturating_sub(*before), Some(at + after))
            }
            _ => (at.saturating_sub(TRACE_LEAD), ended),
        };
        self.collections.push(Collection {
            window: action.window,
            action,
            from,
            to,
            limit: at + LONGEST_TRACE,
        });
    }

    /// The window is gone: that is where its traces end.
    pub(super) fn end_collections(&mut self, window: WindowKey, at: Micros) {
        for collection in &mut self.collections {
            if collection.window == Some(window) {
                collection.to.get_or_insert(at);
            }
        }
    }

    /// Hand over what is complete, or everything when observation stops.
    pub(super) fn finish_collections(&mut self, all: bool) {
        let now = self.now;
        let (ready, open): (Vec<_>, Vec<_>) = std::mem::take(&mut self.collections)
            .into_iter()
            .partition(|collection| all || collection.end() <= now);
        self.collections = open;
        for collection in ready {
            let to = collection.end().min(now);
            let (events, dropped) = self.history.between(collection.from, to);
            let cut = collection.to.is_none_or(|end| end > now);
            let mut action = collection.action;
            action.kind = ActionKind::Evidence(Evidence {
                from: collection.from,
                to,
                events: events.iter().map(|event| (**event).clone()).collect(),
                truncated: dropped || cut,
            });
            self.effects.push(Effect::Act(action));
        }
    }
}

/// Inputs that questions had to do without.
fn gaps(lets: &[Standing]) -> Vec<String> {
    let mut gaps = Vec::new();
    let questions = lets
        .iter()
        .filter_map(|standing| standing.question.as_ref());
    for input in questions.flat_map(|question| &question.inputs) {
        if let Content::Fact(Fact::Missing(reason)) = &input.content {
            let gap = format!("{}: {reason}", input.name);
            if !gaps.contains(&gap) {
                gaps.push(gap);
            }
        }
    }
    gaps
}
