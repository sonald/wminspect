//! The state machine: windows as they are now, what is decided about them, and what has to
//! be worked out again after a change.
//!
//! A change reaches a decision if one of its comparisons comes out differently, or if it
//! reads what has changed in another way, and from there the decisions that read this one.
//! Questions are asked when a rule cannot be settled without them, one at a time, so that a
//! cheap answer can make an expensive one unnecessary.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::blocks::{Collection, EventCondition, Run};
use super::history::{History, PastEvent, Reach};
use super::ledger::{Asker, Key, Ledger, Question, Subscriber};
use super::logic::{Truth, Why};
use super::scene::{Mapped, Reading, Reads, Scene, Standing, Times, text_of};
use super::table::{Notes, Table};
use super::*;
use crate::core::facts::{FieldId, FieldSet, MILLISECOND, Observation, Stacking, merge_facts};
use crate::dsl::v2::ast::OnUnknown;
use crate::dsl::v2::check::{Compiled, CompiledAction, CompiledRule, NodeId, Test};

/// A window that exists.
pub(super) struct Window {
    pub key: WindowKey,
    pub facts: Facts,
    pub times: Times,
    /// Decisions about it, by number.
    pub nodes: Vec<Standing>,
    /// The last event that concerned it.
    pub event: EventId,
    pub event_at: Micros,
    pub event_kind: EventKind,
    /// Requests made on its behalf.
    pub requests: u32,
    pub pinned_by_hand: bool,
    pub pinned_by_block: Option<String>,
    pub row: Option<Box<Row>>,
    /// Rules that have gathered evidence and not ceased to hold since.
    fired: BTreeSet<usize>,
    /// What the rules said last.
    pub(super) ruling: Ruling,
    /// What the comparisons came to last, for as long as it is not asleep.
    notes: Notes,

    // What has to be looked at again.
    changed: FieldSet,
    stale: BTreeSet<NodeId>,
    new_events: bool,
    redo: bool,
    pub(super) wake: Option<Micros>,
    /// Of no interest to anyone, so nothing about it is kept up to date.
    pub(super) asleep: bool,
}

impl Window {
    /// Set aside until the window is of interest again.
    fn sleep(&mut self) {
        self.changed = FieldSet::default();
        self.stale.clear();
        self.new_events = false;
        self.redo = false;
        self.asleep = true;
        for node in &mut self.nodes {
            let revision = node.revision;
            *node = Standing::default();
            node.revision = revision;
        }
    }

    fn is_due(&self, now: Micros) -> bool {
        self.redo
            || self.new_events
            || !self.changed.is_empty()
            || !self.stale.is_empty()
            || self.wake.is_some_and(|at| at <= now)
    }

    fn note(&mut self, event: &WindowEvent) {
        self.new_events = true;
        self.event = event.id;
        self.event_at = event.at;
        self.event_kind = event.kind;
    }

    pub fn look_again(&mut self) {
        self.new_events = true;
    }

    /// Look again at these decisions.
    fn touch(&mut self, concerned: impl Fn(&Standing) -> bool) {
        let nodes = self.nodes.iter().enumerate();
        let concerned = nodes.filter(|(_, node)| concerned(node));
        self.stale.extend(concerned.map(|(id, _)| id));
    }

    pub fn symbol(&self, field: FieldId) -> Option<&str> {
        self.facts.get(&field)?.value()?.as_str()
    }

    fn holds(&self, field: FieldId) -> bool {
        let value = self.facts.get(&field).and_then(Observation::value);
        value == Some(&Value::Bool(true))
    }
}

/// What the rules say about a window.
#[derive(Default)]
pub(super) struct Ruling {
    /// Whether the command line leaves it in, so that all rules were looked at.
    listed: bool,
    /// The rule that keeps it out of the view.
    pub hidden_by: Option<usize>,
    pub undecided: Vec<Undecided>,
    pub pinned_by: Option<usize>,
    pub highlighted_by: Option<usize>,
    /// Rules that gather evidence: whether they hold, `None` while that is open.
    pub evidence: Vec<(usize, Option<bool>)>,
    pub wants: Vec<NodeId>,
    reads: Reads,
}

pub struct Engine {
    pub(super) program: Arc<Compiled>,
    table: Arc<Table>,
    pub(super) config: Config,
    pub(super) ledger: Ledger,
    pub(super) now: Micros,
    /// The latest event.
    pub(super) event: EventId,
    /// When it happened. The next one may have happened before `now`, for it takes a while to
    /// read what a window looks like, but not before this.
    event_at: Micros,
    observing: bool,
    pub(super) windows: BTreeMap<WindowKey, Window>,
    by_xid: HashMap<u32, WindowKey>,
    pub(super) session: Facts,
    active: Option<WindowKey>,
    /// The last window that was active, as it was at the time.
    last_active: Option<(WindowKey, Facts)>,
    /// The one before it.
    previous_active: Option<(WindowKey, Facts)>,
    pub(super) context: Facts,
    stacking: Stacking,
    pub(super) history: History,
    pub(super) runs: BTreeMap<u64, Run>,
    pub(super) last_run: u64,
    /// When conditions of event blocks about recent events held.
    pub(super) held: BTreeMap<EventCondition, BTreeSet<Micros>>,
    pub(super) collections: Vec<Collection>,
    /// Events whose blocks a recording does not tell enough about.
    pub(super) unjudged: BTreeSet<EventId>,
    /// Questions that something no longer waits for since the last step.
    pub(super) dropped: BTreeSet<Key>,
    pub(super) effects: Vec<Effect>,
}

impl Engine {
    pub fn new(program: Arc<Compiled>, config: Config) -> Self {
        Self {
            ledger: Ledger::new(&config),
            table: Arc::new(Table::new(&program)),
            program,
            config,
            now: 0,
            event: 0,
            event_at: 0,
            observing: false,
            windows: BTreeMap::new(),
            by_xid: HashMap::new(),
            session: Facts::new(),
            active: None,
            last_active: None,
            previous_active: None,
            context: Facts::new(),
            stacking: Stacking::default(),
            history: History::default(),
            runs: BTreeMap::new(),
            last_run: 0,
            held: BTreeMap::new(),
            collections: Vec::new(),
            unjudged: BTreeSet::new(),
            dropped: BTreeSet::new(),
            effects: Vec::new(),
        }
    }

    pub fn program(&self) -> &Arc<Compiled> {
        &self.program
    }

    pub fn stats(&self) -> Stats {
        self.ledger.stats
    }

    /// What it took to get here, in one line.
    pub fn summary(&self) -> String {
        let stats = self.stats();
        let view = self.view();
        let undecided = view.iter().filter(|row| !row.undecided.is_empty());
        let mut text = format!(
            "{} events, {} windows undecided, {} questions asked, {} answers reused, {} late, {} turned away, {} failed, {} cancelled",
            stats.events,
            undecided.count(),
            stats.requests,
            stats.cache_hits,
            stats.late,
            stats.overloaded,
            stats.failures,
            stats.cancelled
        );
        let within = |share| self.ledger.answered_within(share);
        if let (Some(half), Some(most)) = (within(0.5), within(0.95)) {
            text += &format!(
                "; answers took {} ms (median), {} ms (P95), at most {} waited at once",
                half / MILLISECOND,
                most / MILLISECOND,
                stats.most_open
            );
        }
        text
    }

    pub fn now(&self) -> Micros {
        self.now
    }

    /// The latest event it has seen.
    pub fn event(&self) -> EventId {
        self.event
    }

    /// Take in what happened up to `now`, then bring everything it concerns up to date.
    /// Inputs of one step are seen together: a window that came and went within it is
    /// never shown, though event blocks have seen it.
    pub fn step(&mut self, now: Micros, inputs: Vec<Input>) -> Vec<Effect> {
        self.now = self.now.max(now);
        for input in inputs {
            self.apply(input);
        }
        for key in self.ledger.expire(self.now) {
            self.touch(&key);
        }
        loop {
            let visited = self.visit_runs();
            let due: Vec<WindowKey> = self
                .windows
                .values()
                .filter(|window| window.is_due(self.now))
                .map(|window| window.key)
                .collect();
            if due.is_empty() && !visited {
                break;
            }
            for key in due {
                self.settle(key);
            }
        }
        self.finish_collections(false);
        self.cancel_abandoned();
        self.forget();
        std::mem::take(&mut self.effects)
    }

    /// When something is due although nothing happens.
    pub fn next_wake(&self) -> Option<Micros> {
        let windows = self.windows.values().filter_map(|window| window.wake);
        let runs = self.runs.values().filter_map(Run::wake);
        let collections = self.collections.iter().map(Collection::end);
        windows
            .chain(runs)
            .chain(collections)
            .chain(self.ledger.next_timeout())
            .min()
    }

    /// Whether answers are still on their way, or will be asked for again shortly.
    pub fn is_waiting(&self) -> bool {
        self.ledger.open().next().is_some()
            || self
                .windows
                .values()
                .flat_map(|window| &window.nodes)
                .any(|node| {
                    let overloaded = Why::Failed(ProviderError::Overloaded);
                    node.retry.is_some() && node.unanswered() == Some(&overloaded)
                })
    }

    /// The listed windows from bottom to top.
    pub fn view(&self) -> Vec<&Row> {
        let mut inside: HashMap<u32, Vec<&Window>> = HashMap::new();
        for window in self.windows.values() {
            if let Some(Value::Id(frame)) = window
                .facts
                .get(&FieldId::WindowFrame)
                .and_then(Observation::value)
            {
                inside.entry(*frame).or_default().push(window);
            }
        }
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        let mut list = |window: &'_ Window| {
            if seen.insert(window.key) {
                rows.push(window.key);
            }
        };
        for xid in &self.stacking.tree {
            if let Some(window) = self.window(*xid) {
                list(window);
            }
            inside
                .get(xid)
                .into_iter()
                .flatten()
                .for_each(|window| list(window));
        }
        // Too new for the last look at the tree.
        self.windows.values().for_each(list);
        rows.iter()
            .filter_map(|key| self.windows[key].row.as_deref())
            .collect()
    }

    pub(super) fn window(&self, xid: u32) -> Option<&Window> {
        self.windows.get(self.by_xid.get(&xid)?)
    }

    pub fn key_of(&self, xid: u32) -> Option<WindowKey> {
        self.by_xid.get(&xid).copied()
    }

    // ---- taking things in

    fn apply(&mut self, input: Input) {
        match input {
            Input::Event(event) => self.happened(event),
            Input::Observing => self.observing = true,
            Input::Context(mut facts) => {
                for field in FieldId::ALL.iter().copied() {
                    if field.scope() == crate::core::facts::Scope::Context {
                        facts.entry(field).or_insert_with(|| {
                            Observation::missing(Reason::NotSet, "not provided", self.now)
                        });
                    }
                }
                let changed = merge_facts(&mut self.context, &facts);
                self.concerns_all(changed);
            }
            Input::Bind { window, project } => {
                let fact = match project {
                    Some(name) => Observation::known(name, "bound by hand", self.now),
                    None => Observation::missing(Reason::NotSet, "not bound", self.now),
                };
                if let Some(window) = self.windows.get_mut(&window) {
                    let delta = Facts::from([(FieldId::BindingProject, fact)]);
                    let changed = merge_facts(&mut window.facts, &delta);
                    window.changed = window.changed.union(changed);
                }
            }
            Input::Pin { window, on } => {
                if let Some(window) = self.windows.get_mut(&window) {
                    window.pinned_by_hand = on;
                    window.new_events = true;
                }
            }
            Input::Receipt(completion) => self.answered(completion),
            Input::Tick => {}
            Input::Deadline => {
                self.ledger.close();
                for window in self.windows.values_mut() {
                    window.touch(|node| matches!(node.unanswered(), Some(Why::Pending(_))));
                }
                self.runs.values_mut().for_each(Run::revisit);
            }
            Input::End => self.finish_collections(true),
        }
    }

    fn happened(&mut self, event: WindowEvent) {
        self.ledger.stats.events += 1;
        self.event = event.id;
        self.event_at = event.at;
        self.now = self.now.max(event.at);
        if let Some(stacking) = &event.stacking {
            self.stacking = stacking.clone();
        }
        let switch = event.kind == EventKind::ActiveWindowChanged;
        if switch {
            self.switch_active(&event);
        } else if let Some(key) = event.window {
            self.update_window(key, &event);
        }
        let event = Arc::new(event);
        let facts = event
            .window
            .and_then(|key| self.windows.get(&key))
            .map(|window| &window.facts);
        self.history.push(PastEvent {
            title: facts
                .and_then(|facts| facts.get(&FieldId::WindowTitle)?.value())
                .cloned(),
            app: facts.and_then(|facts| text_of(facts, FieldId::AppId)),
            size: facts.map(size_of).transpose(),
            event: event.clone(),
        });
        if self.observing {
            self.start_runs(&event);
        }
        if event.kind == EventKind::Destroy
            && let Some(key) = event.window
        {
            self.end_collections(key, event.at);
            self.remove(key);
        }
    }

    fn update_window(&mut self, key: WindowKey, event: &WindowEvent) {
        let begins = matches!(event.kind, EventKind::Present | EventKind::Create);
        if !self.windows.contains_key(&key) {
            // The id has a new owner, whatever became of the old one.
            if let Some(old) = self.by_xid.insert(key.xid, key) {
                self.remove(old);
            }
            self.by_xid.insert(key.xid, key);
            // What it asked before it was gone is not history any more.
            let open = self.ledger.open().map(|(_, asked)| asked);
            let before = open.filter(|asked| {
                let mut subscribers = asked.subscribers.iter();
                subscribers.any(|it| it.window == Some(key))
            });
            self.dropped.extend(before.map(|asked| asked.key.clone()));
            let window = Window {
                key,
                facts: Facts::new(),
                times: Times {
                    first_seen: event.at,
                    created: (event.kind == EventKind::Create).then_some(event.at),
                    mapped: Mapped::No,
                },
                nodes: vec![Standing::default(); self.program.nodes.len()],
                event: event.id,
                event_at: event.at,
                event_kind: event.kind,
                requests: 0,
                pinned_by_hand: false,
                pinned_by_block: None,
                row: None,
                fired: BTreeSet::new(),
                ruling: Ruling::default(),
                notes: Notes::new(&self.table),
                changed: FieldSet::default(),
                stale: BTreeSet::new(),
                new_events: true,
                redo: true,
                wake: None,
                asleep: false,
            };
            self.windows.insert(key, window);
        }
        let window = self.windows.get_mut(&key).unwrap();
        let mapped = window.times.mapped;
        let changed = merge_facts(&mut window.facts, &event.facts);
        window.changed = window.changed.union(changed);
        window.note(event);
        if event.kind == EventKind::Create && window.times.created.is_none() {
            // Seen in the snapshot first, but it began after observation did.
            window.times.created = Some(event.at);
        }
        match event.kind {
            EventKind::Map => window.times.mapped = Mapped::Since(event.at),
            EventKind::Unmap => window.times.mapped = Mapped::No,
            _ if begins => {
                let state = window.symbol(FieldId::MapState);
                if state.is_some_and(|state| state != "Unmapped") {
                    window.times.mapped = match event.kind {
                        EventKind::Create => Mapped::Since(event.at),
                        _ => Mapped::Before,
                    };
                }
            }
            _ => {}
        }
        if window.times.mapped != mapped {
            window.changed.insert(FieldId::MappedFor);
        }
        if self.active == Some(key) {
            self.describe_active(event.at);
        }
    }

    fn remove(&mut self, key: WindowKey) {
        let Some(window) = self.windows.remove(&key) else {
            return;
        };
        if self.by_xid.get(&key.xid) == Some(&key) {
            self.by_xid.remove(&key.xid);
        }
        if window.row.is_some() {
            self.effects.push(Effect::Hide(key));
        }
        if self.active == Some(key) {
            // The active window vanishes before the switch to the next one is announced.
            self.last_active = Some((key, window.facts));
        }
    }

    fn switch_active(&mut self, event: &WindowEvent) {
        if let Some(window) = self.active.and_then(|key| self.windows.get(&key)) {
            self.last_active = Some((window.key, window.facts.clone()));
        }
        if let Some(next) = event.window {
            // Coming back from nowhere is not a switch from a window to itself.
            if self
                .last_active
                .as_ref()
                .is_some_and(|(key, _)| *key != next)
            {
                self.previous_active = self.last_active.take();
            }
        }
        self.active = event.window;
        if let Some(window) = event.window.and_then(|key| self.windows.get_mut(&key)) {
            window.note(event);
        }
        let mut facts = event.facts.clone();
        let nothing = || Observation::missing(Reason::NotSet, "no active window", event.at);
        let active = facts.entry(FieldId::ActiveId).or_insert_with(nothing);
        let nothing = about_none(active, event.at);
        facts.entry(FieldId::UserTimeHint).or_insert(nothing);
        let mut changed = merge_facts(&mut self.session, &facts);
        let previous = self.previous().map(|(_, facts)| facts);
        let unseen = Observation::missing(Reason::NotObserved, "no earlier window", event.at);
        let facts = Facts::from(
            [
                (FieldId::PreviousActiveId, FieldId::WindowId),
                (FieldId::PreviousActiveTitle, FieldId::WindowTitle),
                (FieldId::PreviousActiveApp, FieldId::AppId),
            ]
            .map(|(field, from)| {
                let fact = previous.and_then(|facts| facts.get(&from)).cloned();
                (field, fact.unwrap_or_else(|| unseen.clone()))
            }),
        );
        changed = changed.union(merge_facts(&mut self.session, &facts));
        self.concerns_all(changed);
        self.describe_active(event.at);
    }

    /// The window that was active before the current one.
    pub(super) fn previous(&self) -> Option<&(WindowKey, Facts)> {
        match self.active {
            Some(_) => self.previous_active.as_ref(),
            None => self.last_active.as_ref(),
        }
    }

    /// Keep `session.active` in step with the window it is about.
    fn describe_active(&mut self, at: Micros) {
        let window = self.active.and_then(|key| self.windows.get(&key));
        let active = self.session.get(&FieldId::ActiveId);
        let facts = Facts::from(
            [
                (FieldId::ActiveTitle, FieldId::WindowTitle),
                (FieldId::ActiveApp, FieldId::AppId),
            ]
            .map(|(field, from)| {
                let fact = window.and_then(|window| window.facts.get(&from)).cloned();
                let none = || match active {
                    Some(active) => about_none(active, at),
                    None => Observation::missing(Reason::NotObserved, ACTIVE, at),
                };
                (field, fact.unwrap_or_else(none))
            }),
        );
        let changed = merge_facts(&mut self.session, &facts);
        self.concerns_all(changed);
    }

    fn concerns_all(&mut self, changed: FieldSet) {
        let changed = changed.intersection(self.table.fields);
        if changed.is_empty() {
            return;
        }
        for window in self.windows.values_mut() {
            window.changed = window.changed.union(changed);
        }
    }

    fn answered(&mut self, completion: Completion) {
        let cancelled = completion.outcome == Outcome::Cancelled;
        let overloaded = completion.outcome == Outcome::Failed(ProviderError::Overloaded);
        let Some(asked) = self.ledger.receive(self.now, completion) else {
            return;
        };
        let (state, _) = self.ledger.state(&asked.key, self.now);
        for subscriber in &asked.subscribers {
            let Asker::Live(node) = subscriber.asker else {
                continue;
            };
            let current = subscriber
                .window
                .and_then(|key| self.windows.get(&key))
                .is_some_and(|window| {
                    let node = &window.nodes[node];
                    node.revision == subscriber.revision && node.key() == Some(&asked.key)
                });
            // The answer has no way into the view by itself: only a window that asks this
            // very question now will find it.
            if !current && !cancelled && state.is_settled() {
                self.ledger.stats.late += 1;
                self.effects.push(Effect::Label(Label {
                    event: subscriber.event,
                    window: subscriber.window,
                    name: asked.name.clone(),
                    state: state.clone(),
                    via: self.ledger.via(&asked.key, None).awaited(),
                    place: Place::History,
                }));
            }
        }
        self.touch(&asked.key);
        if cancelled || overloaded {
            // The budget has room again.
            self.touch_unanswered(|why| *why == Why::Missing(Reason::BudgetExhausted));
        }
    }

    /// Whoever depends on this question has to look at it again.
    fn touch(&mut self, key: &Key) {
        for window in self.windows.values_mut() {
            window.touch(|node| node.key() == Some(key));
        }
        for run in self.runs.values_mut() {
            if run.standings().any(|standing| standing.key() == Some(key)) {
                run.revisit();
            }
        }
    }

    /// Whoever has no answer for such a reason has to look at it again.
    fn touch_unanswered(&mut self, concerned: impl Fn(&Why) -> bool) {
        let concerned = |standing: &Standing| standing.unanswered().is_some_and(&concerned);
        for window in self.windows.values_mut() {
            window.touch(concerned);
        }
        for run in self.runs.values_mut() {
            if run.standings().any(concerned) {
                run.revisit();
            }
        }
    }

    // ---- bringing a window up to date

    pub(super) fn scene<'a>(&'a self, window: &'a Window, nodes: &'a [Standing]) -> Scene<'a> {
        Scene {
            clock: self.now,
            window: Some(window.key),
            facts: &window.facts,
            times: window.times,
            previous: self.previous().map(|(key, facts)| (*key, facts)),
            session: &self.session,
            context: &self.context,
            nodes,
            lets: &[],
            history: &self.history,
            reach: Reach {
                now: self.now,
                upto: self.event,
            },
            reading: Reading::default(),
            noted: None,
        }
    }

    /// Why the command line leaves a window out, before any rule is looked at.
    pub(super) fn left_out(&self, window: &Window) -> Option<&'static str> {
        let view = &self.config.view;
        let state = window.symbol(FieldId::MapState);
        let popup = window.holds(FieldId::OverrideRedirect);
        if window.symbol(FieldId::WindowKind) == Some("frame") && !view.include_frames {
            Some("a window manager frame; its client is listed instead")
        } else if view.mapped_only && state != Some("Viewable") {
            Some("--only-mapped")
        } else if view.omit_hidden && state == Some("Unviewable") {
            Some("--omit-hidden")
        } else if view.clients_only && !window.holds(FieldId::WmManaged) {
            Some("--clients-only")
        } else if popup && (view.clients_only || view.no_override_redirect) {
            Some("--no-override-redirect")
        } else {
            None
        }
    }

    fn settle(&mut self, key: WindowKey) {
        let Some(mut window) = self.windows.remove(&key) else {
            return;
        };
        window.wake = None;
        let listed = self.left_out(&window).is_none();
        let program = self.program.clone();
        let gathers = program.rules.iter().any(|rule| {
            matches!(
                rule.action,
                CompiledAction::Capture { .. } | CompiledAction::SaveTrace
            )
        });
        let mut ruling = std::mem::take(&mut window.ruling);
        if listed || gathers {
            window.redo |= std::mem::take(&mut window.asleep);
            loop {
                if self.refresh(&mut window, &ruling.reads) || ruling.listed != listed {
                    let scene = Scene {
                        noted: Some((&self.table, &window.notes)),
                        ..self.scene(&window, &window.nodes)
                    };
                    ruling = self.judge(&scene, listed);
                }
                let mut asked = false;
                for id in ruling.wants.clone() {
                    asked |= self.demand(&mut window, id);
                }
                if !asked {
                    break;
                }
            }
            let mut wake = Reads::default();
            wake.wake_at(window.wake);
            wake.wake_at(ruling.reads.wake);
            for node in &window.nodes {
                wake.wake_at(node.reads.wake);
                wake.wake_at(node.retry);
            }
            window.wake = wake.wake;
        } else {
            ruling = Ruling::default();
            self.stop_waiting(&window.nodes);
            window.sleep();
        }
        self.gather(&mut window, &ruling);
        let row = (listed && ruling.hidden_by.is_none()).then(|| self.row(&window, &ruling));
        if row.as_ref() != window.row.as_deref() {
            self.effects.push(match &row {
                Some(row) => Effect::Show(row.clone()),
                None => Effect::Hide(key),
            });
            window.row = row.map(Box::new);
        }
        window.ruling = ruling;
        self.windows.insert(key, window);
    }

    /// Work out again which decisions the changes since the last time concern. Returns whether
    /// they concern what the rules say, too, given what that has read.
    fn refresh(&mut self, window: &mut Window, ruling: &Reads) -> bool {
        let program = self.program.clone();
        let table = self.table.clone();
        let mut nodes = std::mem::take(&mut window.nodes);
        let mut notes = std::mem::take(&mut window.notes);
        let changed = std::mem::take(&mut window.changed);
        let mut stale = std::mem::take(&mut window.stale);
        let new_events = std::mem::take(&mut window.new_events);
        let redo = std::mem::take(&mut window.redo);
        let now = self.now;
        let due = |at: Option<Micros>| at.is_some_and(|at| at <= now);
        let concerns = |reads: &Reads, altered: &BTreeSet<NodeId>| {
            redo || reads.fields.intersects(changed)
                || (new_events && reads.events)
                || due(reads.wake)
                || !reads.nodes.is_disjoint(altered)
        };
        if redo {
            notes.forget();
        } else {
            let scene = self.scene(window, &nodes);
            table.fields_changed(changed, &notes, |test| scene.compare(test), &mut stale);
        }
        let mut altered = BTreeSet::new();
        for (id, node) in program.nodes.iter().enumerate() {
            let old = &nodes[id];
            if !(stale.contains(&id) || due(old.retry) || concerns(&old.reads, &altered)) {
                continue;
            }
            let scene = Scene {
                noted: Some((&table, &notes)),
                ..self.scene(window, &nodes)
            };
            let mut new = scene.decide(node, id, &self.ledger);
            scene.doubt(node, id, &self.ledger, &mut new);
            let subscriber = Subscriber {
                window: Some(window.key),
                asker: Asker::Live(id),
                revision: 0,
                event: window.event,
            };
            // Whoever has looked at a doubt of before has this decision among its reads.
            let in_doubt = new.strict.is_some();
            let is_other = self.succeed(&node.name, old, &mut new, subscriber, Place::View);
            nodes[id] = new;
            if is_other {
                altered.insert(id);
                let scene = self.scene(window, &nodes);
                let compare = |test: &Test| scene.compare(test);
                table.decision_changed(id, in_doubt, &notes, compare, &mut stale);
            }
        }
        window.nodes = nodes;
        window.notes = notes;
        // The rules come after the last decision.
        stale.contains(&program.nodes.len()) || concerns(ruling, &altered)
    }

    /// Let `new` take the place of `old`: keep its history when the question is the same,
    /// claim the answer to a pending one, and announce a result. Returns whether anything
    /// that builds on it has to be looked at.
    pub(super) fn succeed(
        &mut self,
        name: &str,
        old: &Standing,
        new: &mut Standing,
        subscriber: Subscriber,
        place: Place,
    ) -> bool {
        self.ledger.stats.evaluations += 1;
        if old.awaited().is_some() && new.awaited() != old.awaited() {
            self.stop_waiting([old]);
        }
        let same_question = new.key() == old.key();
        let same_answer = same_question && new.answer == old.answer;
        if same_question {
            new.revision = old.revision;
            new.since = old.since;
            new.event = old.event;
            if let Some(key) = new.key().filter(|_| !new.is_by_branch()) {
                new.via = match old.unanswered() {
                    _ if same_answer && !old.is_by_branch() => old.via.clone(),
                    Some(Why::Pending(request)) => self.ledger.via(key, Some(*request)),
                    _ => self.ledger.via(key, None),
                };
            }
        } else {
            new.revision = old.revision + 1;
            new.since = self.now;
            new.event = subscriber.event;
        }
        if !same_answer {
            if let Some(Why::Pending(request)) = new.unanswered() {
                self.ledger.join(
                    *request,
                    Subscriber {
                        revision: new.revision,
                        event: new.event,
                        ..subscriber
                    },
                );
            }
            if matches!(new.via, Via::Cache(_)) {
                self.ledger.stats.cache_hits += 1;
            }
        }
        let state = new.state();
        let same_source = same_question || new.is_by_branch() && old.is_by_branch();
        if state.is_settled() && (!same_source || state != old.state()) {
            self.effects.push(Effect::Label(Label {
                event: subscriber.event,
                window: subscriber.window,
                name: name.to_string(),
                state,
                via: new.via.clone(),
                place,
            }));
        }
        new.possible != old.possible || new.strict != old.strict
    }

    /// Put the question of a decision, or find out that this is no longer possible.
    /// Returns whether its state may have changed.
    fn demand(&mut self, window: &mut Window, id: NodeId) -> bool {
        let node = &window.nodes[id];
        let Some(question) = node.unasked().cloned() else {
            return false;
        };
        let ready = node.since + self.config.settle;
        // Titles often change several times in a row, in particular at the beginning.
        // What was there before is past that.
        let fresh = window.times.created.is_some() || node.revision > 1;
        if ready > self.now && fresh {
            window.wake = Some(window.wake.map_or(ready, |at| at.min(ready)));
            return false;
        }
        let name = self.program.nodes[id].name.clone();
        let asked = self.put(&name, &question);
        window.requests += u32::from(asked);
        // While it is being looked at, nobody else reaches this window.
        let spent = asked && self.ledger.is_spent();
        window.touch(|node| node.key() == Some(&question.key) || spent && node.unasked().is_some());
        true
    }

    /// Ask unless the ledger has something better to offer. Returns whether that made a
    /// new request.
    pub(super) fn put(&mut self, name: &str, question: &Question) -> bool {
        if self.ledger.state(&question.key, self.now).0 != State::Idle {
            return false;
        }
        let Some(request) = self.ledger.ask(self.now, name, question) else {
            return false;
        };
        self.effects.push(Effect::Ask(request));
        // Others may have the same question without having had to ask it.
        self.touch(&question.key);
        if self.ledger.is_spent() {
            self.touch_unanswered(|why| matches!(why, Why::Idle(_)));
        }
        true
    }

    /// What the rules say. Filters come first; nothing else is worth asking for a window
    /// that they leave out.
    pub(super) fn judge(&self, scene: &Scene, listed: bool) -> Ruling {
        let mut ruling = Ruling {
            listed,
            ..Default::default()
        };
        let mut reads = Reads::default();
        let mut filters = Vec::new();
        let (mut pins, mut highlights) = (Vec::new(), Vec::new());
        let look = |number, rule: &CompiledRule, reads: &mut Reads| {
            scene.look((self.program.nodes.len(), number), &rule.condition, reads)
        };
        for (number, rule) in self.program.rules.iter().enumerate() {
            match &rule.action {
                CompiledAction::Capture { .. } | CompiledAction::SaveTrace => {
                    let truth = look(number, rule, &mut reads);
                    if let Truth::Unknown(unknown) = &truth {
                        ruling.wants.extend(unknown.to_hold.wants());
                    }
                    let holds = match truth {
                        Truth::True => Some(true),
                        Truth::False => Some(false),
                        Truth::Unknown(_) => None,
                    };
                    ruling.evidence.push((number, holds));
                }
                _ if !listed => {}
                CompiledAction::Filter => {
                    let truth = look(number, rule, &mut reads);
                    let truth = hold_back(scene, rule, truth, &mut reads);
                    let hide = rule.on_unknown == OnUnknown::Hide;
                    if let Truth::Unknown(unknown) = &truth {
                        ruling.undecided.push(Undecided {
                            rule: rule.name.clone(),
                            open: unknown.can_change(),
                            causes: self.causes(&unknown.causes),
                        });
                    }
                    if truth == Truth::False || hide && truth != Truth::True {
                        ruling.hidden_by.get_or_insert(number);
                    }
                    filters.push(if hide { truth.or_false() } else { truth });
                }
                CompiledAction::Pin(_) => {
                    let truth = look(number, rule, &mut reads);
                    if truth == Truth::True {
                        ruling.pinned_by.get_or_insert(number);
                    }
                    pins.push(truth);
                }
                CompiledAction::Highlight(_) => {
                    let truth = look(number, rule, &mut reads);
                    if truth == Truth::True {
                        ruling.highlighted_by.get_or_insert(number);
                    }
                    highlights.push(truth);
                }
            }
        }
        if listed {
            // Filters work together like all(), rules with the same effect like any().
            match Truth::all(filters) {
                Truth::Unknown(unknown) if unknown.can_change() => {
                    ruling.wants.extend(unknown.to_tell().wants());
                }
                Truth::False => {}
                _ => {
                    for rules in [pins, highlights] {
                        if let Truth::Unknown(unknown) = Truth::any(rules) {
                            ruling.wants.extend(unknown.to_hold.wants());
                        }
                    }
                }
            }
        }
        ruling.reads = reads;
        ruling
    }

    fn row(&self, window: &Window, ruling: &Ruling) -> Row {
        let int = |field| match window.facts.get(&field)?.value()? {
            Value::Int(value) => Some(*value),
            _ => None,
        };
        let geometry = || {
            Some((
                int(FieldId::GeomX)?,
                int(FieldId::GeomY)?,
                int(FieldId::GeomWidth)?,
                int(FieldId::GeomHeight)?,
            ))
        };
        let name = |rule: usize| self.program.rules[rule].name.clone();
        let title = window.facts.get(&FieldId::WindowTitle);
        Row {
            window: window.key,
            title: title.map_or(Fact::Missing(Reason::NotObserved), |it| it.fact.clone()),
            geometry: geometry(),
            map_state: window.symbol(FieldId::MapState).map(str::to_string),
            override_redirect: window.holds(FieldId::OverrideRedirect),
            app: window
                .symbol(FieldId::AppId)
                .or(window.symbol(FieldId::AppStatus))
                .unwrap_or("unresolved")
                .to_string(),
            labels: self.labels(window),
            undecided: ruling.undecided.clone(),
            pinned_by: if window.pinned_by_hand {
                Some("hand".to_string())
            } else {
                let block = || window.pinned_by_block.clone();
                ruling.pinned_by.map(name).or_else(block)
            },
            highlighted_by: ruling.highlighted_by.map(name),
        }
    }

    /// Decisions with something to say about a window.
    fn labels(&self, window: &Window) -> Vec<(String, State)> {
        let nodes = self.program.nodes.iter().zip(&window.nodes);
        nodes
            .filter(|(_, standing)| match &standing.result {
                Ok(_) | Err(Why::Failed(_) | Why::Missing(Reason::Ambiguous(_))) => true,
                // Waiting for itself, not for something it builds on.
                Err(Why::Pending(_)) => matches!(standing.unanswered(), Some(Why::Pending(_))),
                Err(Why::Missing(_)) => standing.question.is_some(),
                Err(Why::Idle(_) | Why::Doubt(_)) => false,
            })
            .map(|(node, standing)| (node.name.clone(), standing.state()))
            .collect()
    }

    /// Rules that gather evidence act when they begin to hold.
    fn gather(&mut self, window: &mut Window, ruling: &Ruling) {
        let program = self.program.clone();
        for (number, holds) in &ruling.evidence {
            match holds {
                Some(true) if window.fired.insert(*number) => {
                    let rule = &program.rules[*number];
                    let title = window.facts.get(&FieldId::WindowTitle);
                    let action = Action {
                        id: format!("rule{number}/{}/{}", window.key, window.event),
                        event: window.event,
                        on: window.event_kind,
                        window: Some(window.key),
                        title: title.and_then(Observation::value).cloned(),
                        previous: None,
                        because: rule.name.clone(),
                        labels: self.labels(window),
                        gaps: Vec::new(),
                        kind: ActionKind::Highlight,
                    };
                    self.collect(&rule.action, action, window.event_at, None);
                }
                Some(false) => {
                    window.fired.remove(number);
                }
                _ => {}
            }
        }
    }

    // ---- housekeeping

    /// These no longer wait for an answer. Whether anybody else does shows at the end of the step.
    pub(super) fn stop_waiting<'a>(&mut self, standings: impl IntoIterator<Item = &'a Standing>) {
        let awaited = standings.into_iter().filter_map(Standing::awaited);
        self.dropped.extend(awaited.cloned());
    }

    /// Take back requests that nobody waits for any more. Only what something has stopped
    /// waiting for can have come to that.
    fn cancel_abandoned(&mut self) {
        let dropped = std::mem::take(&mut self.dropped);
        let abandoned = match dropped.is_empty() {
            true => Vec::new(),
            false => self.abandoned(|key| dropped.contains(key)),
        };
        debug_assert_eq!(abandoned, self.abandoned(|_| true));
        if !abandoned.is_empty() {
            self.ledger.cancel(&abandoned);
            self.effects.push(Effect::Cancel(abandoned));
        }
    }

    /// Requests for these questions that nobody waits for.
    fn abandoned(&self, concerned: impl Fn(&Key) -> bool) -> Vec<RequestId> {
        let open = self.ledger.open().filter(|(_, asked)| !asked.cancelled);
        let mut abandoned: BTreeMap<&Key, RequestId> = open
            .filter(|(_, asked)| concerned(&asked.key))
            // What a closed window asked last belongs to its history.
            .filter(|(_, asked)| {
                let live = asked.subscribers.iter();
                let mut live = live.filter(|it| matches!(it.asker, Asker::Live(_)));
                live.all(|it| it.window.is_none_or(|key| self.windows.contains_key(&key)))
            })
            .map(|(request, asked)| (&asked.key, request))
            .collect();
        if !abandoned.is_empty() {
            let live = self.windows.values().flat_map(|window| &window.nodes);
            let runs = self.runs.values().flat_map(Run::standings);
            for key in live.chain(runs).filter_map(Standing::awaited) {
                abandoned.remove(key);
            }
        }
        let mut abandoned: Vec<RequestId> = abandoned.into_values().collect();
        abandoned.sort_unstable();
        abandoned
    }

    fn forget(&mut self) {
        let lookback = self.program.lookback;
        let gathers = self.program.rules.iter().any(|rule| {
            matches!(
                rule.action,
                CompiledAction::Capture { .. } | CompiledAction::SaveTrace
            )
        });
        // Evidence is wanted from before the event, however long the answer took.
        let patience = if gathers {
            self.config.request_timeout
        } else {
            0
        };
        let runs = self
            .runs
            .values()
            .map(|run| run.at.saturating_sub(lookback));
        let collections = self.collections.iter().map(|collection| collection.from);
        let keep = runs
            .chain(collections)
            .min()
            .unwrap_or(Micros::MAX)
            .min(self.event_at.saturating_sub(lookback + patience));
        self.history.forget_before(keep);
        self.held.retain(|_, times| {
            times.retain(|at| *at >= keep);
            !times.is_empty()
        });
    }
}

const ACTIVE: &str = "the active window";

/// What there is to say about an active window without any facts: that there is none, or that
/// nobody knows.
fn about_none(active: &Observation, at: Micros) -> Observation {
    match active.fact {
        Fact::Missing(_) => active.clone(),
        Fact::Known(_) => Observation::missing(Reason::NotObserved, ACTIVE, at),
    }
}

/// Width and height, or why there is no telling.
fn size_of(facts: &Facts) -> Result<(i64, i64), Reason> {
    let number = |field| match facts.get(&field).map(|observation| &observation.fact) {
        Some(Fact::Known(Value::Int(number))) => Ok(*number),
        Some(Fact::Missing(reason)) => Err(reason.clone()),
        _ => Err(Reason::NotObserved),
    };
    Ok((number(FieldId::GeomWidth)?, number(FieldId::GeomHeight)?))
}

impl Via {
    /// The reply itself, for those who had been waiting for it.
    fn awaited(self) -> Via {
        match self {
            Via::Cache(request) => Via::Request(request),
            via => via,
        }
    }
}

/// What a rule makes of a window.
pub(super) fn weigh(scene: &Scene, rule: &CompiledRule, reads: &mut Reads) -> Truth {
    hold_back(scene, rule, scene.eval(&rule.condition, reads), reads)
}

/// A model that nobody has measured may be wrong however sure it is. A wrong mark does little
/// harm, but nobody misses a window that is not there: a filter that needs such an answer to
/// hide one is undecided.
fn hold_back(scene: &Scene, rule: &CompiledRule, truth: Truth, reads: &mut Reads) -> Truth {
    if rule.action == CompiledAction::Filter && scene.is_doubtful() {
        truth.failing_only_if(scene.eval_strictly(&rule.condition, reads))
    } else {
        truth
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::facts::SECOND;
    use crate::dsl::v2::{check, parse};
    use crate::runtime::record::{FORMAT, Header, Recorder, Redactor};
    use crate::runtime::replay::Recording;
    use std::sync::Mutex;

    const RULES: &str = r#"version 2;
        enum Role { application, dialog, other }
        enum Purpose { work, play }
        decision role: Role {
            when wm.type=DIALOG => dialog;
            when all(wm.type=NORMAL, attrs.override_redirect=false) => application;
            otherwise choose("role", inputs=[window.title, wm.class], options=Role);
        }
        decision purpose: Purpose = choose("purpose", inputs=[role, window.title], options=Purpose);
        decision related: Bool requires context.project {
            when binding.project=context.project.name => true;
            otherwise decide("related", inputs=[window.title, context.project]);
        }
        decision distraction: Score = score("distraction",
            inputs=[purpose, session.previous_active.title]);
        attrs.map_state=Viewable: filter;
        rule kept { match not(role=other); on_unknown hide; action filter; }
        decision idle: Bool { when purpose=play => true; when purpose=work => false; }
        any(role=dialog, not(idle)): filter;
        all(role=dialog, related=true): pin;
        any(distraction>0.5, session.mapped_for>300ms): highlight;
        events.of(window).last(200ms).count()>2: pin;
        related=true: capture(before=100ms, after=100ms);
        on active_window_changed {
            let why = choose("why", inputs=[previous, current, events.last(1s)], options=[a, b]);
            when all(why=a, role=dialog) { highlight(current); pin(previous); }
        }
        on destroy { when lifetime<500ms { save_trace(); } }"#;

    /// A small generator, so that a failure can be repeated by its seed.
    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % limit
        }
    }

    fn random_input(random: &mut Random, world: &mut World, at: Micros) -> Option<Input> {
        let known = |field, value| (field, Observation::known(value, "test", at));
        // The last two are the same to a model, which gets to see shortened texts.
        let long = "x".repeat(450);
        let titles = ["secret-a", "secret-b", "c secret", "Save?"].map(str::to_string);
        let titles = [&titles[..], &[format!("{long}1"), format!("{long}2")]].concat();
        let title = Value::str(titles[random.below(6) as usize].as_str());
        let window = (!world.windows.is_empty())
            .then(|| world.windows[random.below(world.windows.len() as u64) as usize]);
        let mut event = |kind, window, facts| {
            world.events += 1;
            Some(Input::Event(WindowEvent {
                id: world.events,
                at,
                server_time: None,
                kind,
                window,
                facts,
                stacking: None,
            }))
        };
        match random.below(16) {
            0 | 1 => {
                world.generation += 1;
                let key = WindowKey {
                    session: 1,
                    xid: random.below(5) as u32,
                    generation: world.generation,
                };
                world.windows.retain(|old| old.xid != key.xid);
                world.windows.push(key);
                let kinds = [Some("DIALOG"), Some("NORMAL"), None];
                let mut facts = Facts::from([
                    known(FieldId::WindowId, Value::Id(key.xid)),
                    known(FieldId::WindowTitle, title),
                    known(FieldId::OverrideRedirect, Value::Bool(random.below(2) == 0)),
                    known(FieldId::MapState, Value::sym("Viewable")),
                ]);
                if let Some(kind) = kinds[random.below(3) as usize] {
                    facts.extend([known(FieldId::WmType, Value::sym(kind))]);
                }
                event(EventKind::Create, Some(key), facts)
            }
            2 => {
                let key = window?;
                world.windows.retain(|old| *old != key);
                event(EventKind::Destroy, Some(key), Facts::new())
            }
            3 | 4 => event(
                EventKind::TitleChanged,
                Some(window?),
                Facts::from([known(FieldId::WindowTitle, title)]),
            ),
            5 => event(
                EventKind::Configure,
                Some(window?),
                Facts::from([known(FieldId::GeomX, Value::Int(random.below(9) as i64))]),
            ),
            6 => {
                let (kind, state) = [(EventKind::Map, "Viewable"), (EventKind::Unmap, "Unmapped")]
                    [random.below(2) as usize];
                let facts = Facts::from([known(FieldId::MapState, Value::sym(state))]);
                event(kind, Some(window?), facts)
            }
            7 | 8 => {
                let window = window.filter(|_| random.below(4) > 0);
                let id = window.map(|key| known(FieldId::ActiveId, Value::Id(key.xid)));
                event(
                    EventKind::ActiveWindowChanged,
                    window,
                    id.into_iter().collect(),
                )
            }
            9 => {
                let name = Value::str(["p-secret", "q"][random.below(2) as usize]);
                let topics = Value::Set(vec!["secret topic".to_string(); random.below(2) as usize]);
                let facts = Facts::from([
                    known(FieldId::ProjectName, name),
                    known(FieldId::ProjectTopics, topics),
                ]);
                Some(Input::Context(if random.below(3) == 0 {
                    Facts::new()
                } else {
                    facts
                }))
            }
            10 => Some(Input::Bind {
                window: window?,
                project: (random.below(2) == 0).then(|| Value::str("p-secret")),
            }),
            11 => Some(Input::Pin {
                window: window?,
                on: random.below(2) == 0,
            }),
            _ => {
                if world.open.is_empty() {
                    return Some(Input::Tick);
                }
                let position = random.below(world.open.len() as u64) as usize;
                let request = world.open.remove(position);
                let sure = [0.4, 0.6, 0.8, 0.9][random.below(4) as usize];
                let model = ["m", "stranger"][usize::from(random.below(3) == 0)];
                let answer = |verdict| {
                    Outcome::Answer(Answer {
                        verdict,
                        confidence: Some(sure),
                        model: Some(model.to_string()),
                    })
                };
                let outcome = match (random.below(10), request.ask) {
                    (0, _) => Outcome::Failed(ProviderError::Overloaded),
                    (1, _) => Outcome::Failed(ProviderError::Refused("no".into())),
                    (2, _) => Outcome::Cancelled,
                    (3, _) => answer(Verdict::Abstain),
                    (_, Ask::Decide) => answer(Verdict::Bool(random.below(2) == 0)),
                    (_, Ask::Score) => answer(Verdict::Score(random.below(11) as f64 / 10.0)),
                    (_, Ask::Choose) => {
                        let options = &request.options;
                        let option = random.below(options.len() as u64) as usize;
                        answer(Verdict::Choice(options[option].clone()))
                    }
                };
                Some(Input::Receipt(Completion {
                    request: request.id,
                    outcome,
                }))
            }
        }
    }

    #[derive(Default)]
    struct World {
        windows: Vec<WindowKey>,
        generation: u64,
        events: EventId,
        open: Vec<Request>,
    }

    fn program(rules: &str) -> Arc<Compiled> {
        let program = check::compile(&parse(rules).unwrap());
        Arc::new(program.unwrap_or_else(|errors| panic!("{errors:#?}")))
    }

    /// Half of the runs know something about one of the two models that answer.
    fn config(seed: u64) -> Config {
        let record = |ask, question: &str, options: &[&str], inputs: &[&str]| profile::Record {
            ask,
            question: question.into(),
            options: options.iter().map(|name| name.to_string()).collect(),
            inputs: inputs.iter().map(|name| name.to_string()).collect(),
            scale: vec![(0.3, 0.1), (0.5, 0.6), (0.9, 0.8)],
            shares: [(0.2, 0.4, 0.5, 0.9), (0.6, 0.8, 0.5, 1.0)]
                .map(|(from, to, least, most)| profile::Share {
                    from,
                    to,
                    least,
                    most,
                })
                .into(),
            hides_from: Some(0.7),
        };
        let records = vec![
            record(
                Ask::Choose,
                "role",
                &["application", "dialog", "other"],
                &["window.title", "wm.class"],
            ),
            record(
                Ask::Choose,
                "purpose",
                &["work", "play"],
                &["role", "window.title"],
            ),
            record(
                Ask::Score,
                "distraction",
                &[],
                &["purpose", "session.previous_active.title"],
            ),
        ];
        let profile = Profile {
            models: [("m".to_string(), records)].into(),
        };
        Config {
            model: Some(ModelPolicy {
                provider: "mock".into(),
                model: "m".into(),
                allowed: [Sensitivity::Basic, Sensitivity::Title, Sensitivity::Project].into(),
                min_confidence: 0.5,
                profile: seed.is_multiple_of(2).then_some(profile),
            }),
            budget: 150,
            request_timeout: 2 * SECOND,
            ..Default::default()
        }
    }

    /// Working out only what a change concerns must give what working out everything
    /// would, and the same inputs must give the same effects.
    #[test]
    fn incremental_evaluation_misses_nothing() {
        let program = program(RULES);
        let mut seen = Stats::default();
        let (mut unproven, mut hidden) = (0, 0);
        for seed in 0..12 {
            let config = config(seed);
            let mut random = Random(seed);
            let mut world = World::default();
            let mut engine = Engine::new(program.clone(), config.clone());
            let mut twin = Engine::new(program.clone(), config.clone());
            let mut now = 0;
            for step in 0..300 {
                now += random.below(80) * MILLISECOND;
                if random.below(4) == 0 {
                    // Exactly on time, as a timer would.
                    now = engine.next_wake().unwrap_or(now).max(now);
                }
                let mut inputs = Vec::new();
                if step == 0 {
                    inputs.push(Input::Observing);
                }
                for _ in 0..=random.below(3) {
                    inputs.extend(random_input(&mut random, &mut world, now));
                }
                let effects = engine.step(now, inputs.clone());
                assert_eq!(
                    twin.step(now, inputs.clone()),
                    effects,
                    "seed {seed} step {step}"
                );
                for effect in &effects {
                    if let Effect::Ask(request) = effect {
                        world.open.push(request.clone());
                    }
                }
                let row = |effect: &Effect| match effect {
                    Effect::Show(row) => format!("{:?}", row.undecided).contains("unproven"),
                    _ => false,
                };
                unproven += effects.iter().filter(|effect| row(effect)).count();
                hidden += effects
                    .iter()
                    .filter(|e| matches!(e, Effect::Hide(_)))
                    .count();
                let before = engine.stats();
                for window in engine.windows.values_mut().filter(|window| !window.asleep) {
                    window.redo = true;
                }
                let more = engine.step(now, Vec::new());
                assert_eq!(more, [], "seed {seed} step {step} after {inputs:#?}");
                engine.ledger.stats = before;
                assert!(engine.next_wake().is_none_or(|at| at > now), "seed {seed}");
            }
            assert!(engine.stats().requests <= 150 + 60, "{:?}", engine.stats());
            let stats = engine.stats();
            seen.late += stats.late;
            seen.cache_hits += stats.cache_hits;
            seen.cancelled += stats.cancelled;
            seen.overloaded += stats.overloaded;
        }
        // The runs have to reach the interesting corners to mean anything.
        let corners = [seen.late, seen.cache_hits, seen.cancelled, seen.overloaded];
        assert!(corners.iter().all(|&count| count > 5), "{seen:?}");
        assert!(unproven > 5 && hidden > 5, "{unproven} {hidden}");
    }

    /// The same for programs that nobody has thought of.
    #[test]
    fn random_programs_are_kept_up_to_date() {
        use crate::runtime::random;
        // What an explanation says about a decision, and what may still happen to it.
        let standings = |engine: &Engine| -> Vec<_> {
            let nodes = engine.windows.values().flat_map(|window| &window.nodes);
            nodes
                .map(|node| {
                    let possible = (node.possible.clone(), node.strict.clone());
                    (possible, node.via.clone(), node.skipped.clone())
                })
                .collect()
        };
        let said = |ruling: &Ruling| {
            let marks = (ruling.hidden_by, ruling.pinned_by, ruling.highlighted_by);
            let open = (&ruling.undecided, &ruling.evidence, &ruling.wants);
            format!("{marks:?} {open:?} {:?}", ruling.reads.wake)
        };
        let mut reached: BTreeMap<&str, u64> = BTreeMap::new();
        let programs = random::runs(400);
        for seed in 0..programs {
            let mut random = random::Random(seed);
            let shape = random::Shape {
                deep: random.chance(30),
                ..random::Shape::EVERYTHING
            };
            let (text, program) = random::program(&mut random, shape);
            let config = random::config(&mut random, &program);
            let mut engine = Engine::new(program, config);
            let mut world = random::World::default();
            let mut now = 0;
            for step in 0..60 {
                now += random.below(120) * MILLISECOND;
                if random.chance(25) {
                    now = engine.next_wake().unwrap_or(now).max(now);
                }
                let mut inputs = vec![Input::Observing; usize::from(step == 2)];
                for _ in 0..random.below(3) {
                    inputs.push(world.next(&mut random, now));
                }
                if random.chance(60)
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
                let effects = engine.step(now, inputs.clone());
                world.note(&effects);
                for effect in &effects {
                    let what = match effect {
                        Effect::Show(row) if !row.undecided.is_empty() => "undecided",
                        Effect::Show(row) if row.pinned_by.is_some() => "pinned",
                        Effect::Show(row) if row.highlighted_by.is_some() => "highlighted",
                        Effect::Show(_) => "shown",
                        Effect::Hide(_) => "hidden",
                        Effect::Ask(_) => "asked",
                        Effect::Cancel(_) => "cancelled",
                        Effect::Label(label) if label.place == Place::History => "late",
                        Effect::Label(label) => match label.via {
                            Via::Branch(_) => "decided by a branch",
                            Via::Request(_) => "answered",
                            Via::Cache(_) => "answered before",
                            Via::Rule => "settled without asking",
                        },
                        Effect::Act(action) => action.kind.name(),
                    };
                    *reached.entry(what).or_default() += 1;
                }
                let place = || {
                    let inputs = serde_json::to_string(&inputs).unwrap();
                    format!("seed {seed} step {step}\n{text}\n{inputs}")
                };
                // What is known about the active window is kept twice.
                if engine
                    .active
                    .is_some_and(|key| engine.windows.contains_key(&key))
                {
                    let copies = engine.session.clone();
                    engine.describe_active(now);
                    assert_eq!(engine.session, copies, "{}", place());
                }
                for window in engine.windows.values().filter(|window| !window.asleep) {
                    let scene = engine.scene(window, &window.nodes);
                    for (test, noted) in window.notes.made(&engine.table) {
                        assert_eq!(scene.compare(test), noted, "{} {}", test.text, place());
                        *reached.entry("noted").or_default() += 1;
                    }
                    // This scene knows nothing of the notes.
                    for (id, node) in engine.program.nodes.iter().enumerate() {
                        let mut fresh = scene.decide(node, id, &engine.ledger);
                        scene.doubt(node, id, &engine.ledger, &mut fresh);
                        let kept = &window.nodes[id];
                        let name = &node.name;
                        assert_eq!(kept.possible, fresh.possible, "{name} {}", place());
                        assert_eq!(kept.strict, fresh.strict, "{name} {}", place());
                        assert_eq!(kept.skipped, fresh.skipped, "{name} {}", place());
                    }
                    let fresh = engine.judge(&scene, window.ruling.listed);
                    assert_eq!(said(&window.ruling), said(&fresh), "{}", place());
                }
                let before = standings(&engine);
                for window in engine.windows.values_mut().filter(|window| !window.asleep) {
                    window.redo = true;
                }
                engine.runs.values_mut().for_each(Run::revisit);
                let more = engine.step(now, Vec::new());
                assert_eq!(more, [], "{}", place());
                assert_eq!(standings(&engine), before, "{}", place());
                let next = engine.next_wake();
                assert!(next.is_none_or(|at| at > now), "{next:?} {}", place());
            }
        }
        // The runs have to reach the interesting corners to mean anything.
        let often = reached.values().filter(|&&count| count > 20).count();
        assert!(often == 16 || programs < 400, "{reached:#?}");
    }

    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Shared {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Without its texts a session still goes the same way, down to the last effect.
    #[test]
    fn a_redacted_recording_replays_exactly() {
        let rules = format!(
            "{RULES}
            rule named {{ match window.title=\"secret-*\"; action highlight; }}
            rule same {{ match window.title=session.active.title; action pin; }}
            rule topical {{ match has(context.project.topics, \"secret topic\"); action pin; }}
            on active_window_changed {{ when previous.title=\"*x1\" {{ highlight(current); }} }}"
        );
        let mut saved = crate::dsl::RuleSet::default();
        saved.add_text(&rules).unwrap();
        for seed in 100..108 {
            for kept in [[].into(), [Sensitivity::Title].into()] {
                let full = !BTreeSet::is_empty(&kept);
                let program = program(&rules);
                let file = Shared::default();
                let header = Header {
                    format: FORMAT,
                    program: String::new(),
                    session: 1,
                    monitor: true,
                    kept: kept.clone(),
                    rules: saved.save(),
                    fingerprint: program.fingerprint.clone(),
                    config: config(seed),
                    context: String::new(),
                };
                let redactor = Arc::new(Redactor::new(program.clone(), kept));
                let mut recorder =
                    Recorder::new(file.clone(), redactor, header, &Facts::new()).unwrap();
                let mut random = Random(seed);
                let mut world = World::default();
                let mut engine = Engine::new(program, config(seed));
                let (mut now, mut effects) = (0, 0);
                for step in 0..300 {
                    now += random.below(800) * MILLISECOND;
                    if random.below(4) == 0 {
                        now = engine.next_wake().unwrap_or(now).max(now);
                    }
                    let mut inputs = vec![Input::Observing; usize::from(step == 0)];
                    for _ in 0..=random.below(3) {
                        inputs.extend(random_input(&mut random, &mut world, now));
                    }
                    recorder.before(now, &inputs);
                    let more = engine.step(now, inputs);
                    recorder.after(&engine, &more);
                    for effect in &more {
                        if let Effect::Ask(request) = effect {
                            world.open.push(request.clone());
                        }
                    }
                    effects += more.len();
                }
                recorder.end(&engine);

                let text = String::from_utf8(file.0.lock().unwrap().clone()).unwrap();
                let (header, body) = text.split_once('\n').unwrap();
                // Patterns of the rules are quoted next to their outcomes.
                assert!(header.contains("secret-*"));
                for secret in ["\"secret-a", "secret-b", "c secret", "p-secret", "xxxx"] {
                    let title = !secret.starts_with('p');
                    assert_eq!(body.contains(secret), full && title, "{secret} {full}");
                }
                assert!(body.contains("{\"snapshot\":"));
                let recording = Recording::read(text.as_bytes()).unwrap();
                assert!(recording.complete);
                for _ in 0..2 {
                    let (mut replay, mut replayed) = (recording.replay().unwrap(), 0);
                    while let Some((_, more)) = replay.step() {
                        replayed += more.len();
                    }
                    assert_eq!(replay.differs_at, None, "seed {seed}");
                    assert_eq!(replayed, effects);
                    assert_eq!(replay.engine.stats(), engine.stats());
                }
            }
        }
    }
}
