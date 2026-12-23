//! Runs a recording again: with the recorded rules, which must give the recorded result,
//! or with other rules, to see what would be different. Nothing is asked and nothing is
//! done outside: answers come from the recording or not at all.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{self, Display};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;

use super::legacy::LegacyRules;
use super::record::{FORMAT, Header, Line, Snapshot, Step, create_private};
use super::session::compile;
use super::*;
use crate::core::facts::{FieldId, merge_facts};
use crate::dsl::RuleSet;
use crate::dsl::v2::check::Compiled;

/// A recording, read and checked for its format.
pub struct Recording {
    pub header: Header,
    steps: Vec<Recorded>,
    /// The session was ended in an orderly way.
    pub complete: bool,
}

struct Recorded {
    step: Step,
    effects: Option<Vec<Effect>>,
    snapshot: Option<Snapshot>,
}

/// A window of a recording as it was last seen.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// The last event about it.
    pub event: EventId,
    pub facts: Facts,
    pub gone: bool,
}

impl Recording {
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::read(BufReader::new(file)).map_err(|err| format!("{}: {err}", path.display()))
    }

    pub fn read(source: impl BufRead) -> Result<Self, String> {
        let mut lines = source.lines().enumerate();
        let (_, first) = lines.next().ok_or("the file is empty")?;
        let first = first.map_err(|err| err.to_string())?;
        let header: serde_json::Value =
            serde_json::from_str(&first).map_err(|_| "this is not a recording")?;
        match &header["header"]["format"] {
            serde_json::Value::Null => return Err("this is not a recording".to_string()),
            format if *format != FORMAT => {
                return Err(format!("recordings of format {format} are not supported"));
            }
            _ => {}
        }
        let Ok(Line::Header(header)) = serde_json::from_value(header) else {
            return Err("the header cannot be read".to_string());
        };
        let mut recording = Self {
            header: *header,
            steps: Vec::new(),
            complete: false,
        };
        let mut lines = lines.peekable();
        while let Some((number, line)) = lines.next() {
            let line = line.map_err(|err| err.to_string())?;
            let line = match serde_json::from_str(&line) {
                Ok(line) => line,
                // Cut off in the middle of writing.
                Err(_) if lines.peek().is_none() => break,
                Err(err) => return Err(format!("line {}: {err}", number + 1)),
            };
            recording
                .take(line)
                .map_err(|err| format!("line {}: {err}", number + 1))?;
        }
        Ok(recording)
    }

    fn take(&mut self, line: Line) -> Result<(), String> {
        let last = self.steps.last_mut();
        match line {
            Line::Step(step) => {
                if last.is_some_and(|last| last.step.step + 1 != step.step) {
                    return Err(format!("step {} is out of order", step.step));
                }
                self.steps.push(Recorded {
                    step,
                    effects: None,
                    snapshot: None,
                });
            }
            Line::Effects { step, effects } => {
                let last = last.filter(|last| last.step.step == step);
                last.ok_or("effects without their step")?.effects = Some(effects);
            }
            Line::Snapshot(snapshot) => {
                let last = last.filter(|last| last.step.step == snapshot.step);
                last.ok_or("a snapshot without its step")?.snapshot = Some(snapshot);
            }
            Line::End { .. } => self.complete = true,
            Line::Header(_) => return Err("a second header".to_string()),
        }
        Ok(())
    }

    /// The rules the session ran with.
    pub fn rules(&self) -> Result<RuleSet, String> {
        RuleSet::restore(&self.header.rules).map_err(|error| error.to_string())
    }

    fn program(&self) -> Result<Arc<Compiled>, String> {
        let program = compile(&self.rules()?).map_err(|error| error.to_string())?;
        Ok(Arc::new(program))
    }

    pub fn replay(&self) -> Result<Replay<'_>, String> {
        Ok(Replay {
            engine: Engine::new(self.program()?, self.header.config.clone()),
            steps: self.steps.iter(),
            differs_at: None,
        })
    }

    fn events(&self) -> impl Iterator<Item = &WindowEvent> {
        let inputs = self.steps.iter().flat_map(|recorded| &recorded.step.inputs);
        inputs.filter_map(|input| match input {
            Input::Event(event) => Some(event),
            _ => None,
        })
    }

    /// Every window of the session, with everything that was found out about it up to and
    /// including the event `upto`.
    pub fn windows(&self, upto: Option<EventId>) -> BTreeMap<WindowKey, Seen> {
        let mut windows: BTreeMap<WindowKey, Seen> = BTreeMap::new();
        for event in self.events() {
            if upto.is_some_and(|upto| event.id > upto) {
                break;
            }
            let Some(key) = event.window else { continue };
            let seen = windows.entry(key).or_insert_with(|| Seen {
                event: event.id,
                facts: Facts::new(),
                gone: false,
            });
            seen.event = event.id;
            seen.gone |= event.kind == EventKind::Destroy;
            merge_facts(&mut seen.facts, &event.facts);
        }
        windows
    }

    pub fn event(&self, id: EventId) -> Option<&WindowEvent> {
        self.events().find(|event| event.id == id)
    }

    /// What was answered to which question, and how long that took.
    fn answers(&self) -> Result<HashMap<String, (Outcome, Micros)>, String> {
        let mut asked: HashMap<RequestId, (String, Micros)> = HashMap::new();
        let mut answers: HashMap<String, (Outcome, Micros)> = HashMap::new();
        let mut replay = self.replay()?;
        while let Some((step, effects)) = replay.step() {
            for input in &step.inputs {
                let Input::Receipt(completion) = input else {
                    continue;
                };
                let Some((question, at)) = asked.get(&completion.request) else {
                    continue;
                };
                let took = step.now.saturating_sub(*at);
                let answered = |outcome: &Outcome| matches!(outcome, Outcome::Answer(_));
                let known = answers.get(question).is_some_and(|(old, _)| answered(old));
                if !known && completion.outcome != Outcome::Cancelled {
                    answers.insert(question.clone(), (completion.outcome.clone(), took));
                }
            }
            for effect in effects {
                if let Effect::Ask(request) = effect {
                    asked.insert(request.id, (identity(&request), step.now));
                }
            }
        }
        Ok(answers)
    }

    /// Run the session with other rules and compare.
    pub fn rejudge(&self, rules: RuleSet) -> Result<Comparison, String> {
        let candidate = Arc::new(compile(&rules).map_err(|error| error.to_string())?);
        let recorded = self.program()?;
        let mut old = Track::default();
        let mut replay = self.replay()?;
        while let Some((step, effects)) = replay.step() {
            old.follow(&replay.engine, &step.inputs, &effects);
        }
        let mut engine = Engine::new(candidate.clone(), self.header.config.clone());
        let (new, questions) = self.run_with(&mut engine, rules)?;
        let mut comparison = Comparison {
            session: self.header.session,
            recorded: recorded.fingerprint.clone(),
            candidate: candidate.fingerprint.clone(),
            events: engine.stats().events,
            questions,
            same: 0,
            changes: Vec::new(),
            actions: Vec::new(),
        };
        comparison.compare_labels(&old, &new);
        comparison.compare_actions(&old, &new, &engine.unjudged);
        Ok(comparison)
    }

    fn run_with(&self, engine: &mut Engine, rules: RuleSet) -> Result<(Track, Questions), String> {
        let answers = self.answers()?;
        // Version 1 rules leave their verdicts in the events. Others need new ones.
        let version1 = rules.save().version1;
        let mut legacy = (version1 != self.header.rules.version1 && !version1.is_empty())
            .then(|| LegacyRules::new(rules.legacy));
        let mut track = Track::default();
        let mut questions = Questions::default();
        let mut due: BTreeMap<(Micros, RequestId), Outcome> = BTreeMap::new();
        let mut steps = self.steps.iter().map(|recorded| &recorded.step).peekable();
        loop {
            let recorded = steps.peek().map(|step| step.now);
            if recorded.is_none() && (self.header.monitor || !engine.is_waiting()) {
                return Ok((track, questions));
            }
            let answer = due.keys().next().map(|(at, _)| *at);
            let times = [answer, engine.next_wake(), recorded];
            let Some(now) = times.into_iter().flatten().min() else {
                return Ok((track, questions));
            };
            let inputs = if answer == Some(now) {
                let ((_, request), outcome) = due.pop_first().unwrap();
                vec![Input::Receipt(Completion { request, outcome })]
            } else if recorded == Some(now) {
                let mut inputs = steps.next().unwrap().inputs.clone();
                inputs.retain(|input| !matches!(input, Input::Receipt(_) | Input::Tick));
                for input in &mut inputs {
                    if let (Input::Event(event), Some(legacy)) = (input, &mut legacy) {
                        legacy.annotate_again(event);
                    }
                }
                inputs
            } else {
                vec![Input::Tick]
            };
            let effects = engine.step(now, inputs.clone());
            for effect in &effects {
                let Effect::Ask(request) = effect else {
                    continue;
                };
                questions.asked += 1;
                let (outcome, took) = match answers.get(&identity(request)) {
                    Some(answer) => {
                        questions.answered += 1;
                        answer.clone()
                    }
                    None => (Outcome::NotRecorded, 0),
                };
                due.insert((engine.now() + took, request.id), outcome);
            }
            track.follow(engine, &inputs, &effects);
        }
    }
}

/// What makes two questions the same, whoever asks.
fn identity(request: &Request) -> String {
    let Request {
        ask,
        prompt,
        options,
        inputs,
        ..
    } = request;
    serde_json::to_string(&(ask, prompt, options, inputs)).unwrap_or_default()
}

/// Feeds the recorded inputs to an engine of its own, step by step.
pub struct Replay<'a> {
    pub engine: Engine,
    steps: std::slice::Iter<'a, Recorded>,
    /// The first step that turned out differently than recorded.
    pub differs_at: Option<u64>,
}

impl<'a> Replay<'a> {
    pub fn step(&mut self) -> Option<(&'a Step, Vec<Effect>)> {
        let Recorded {
            step,
            effects: expected,
            snapshot,
        } = self.steps.next()?;
        let effects = self.engine.step(step.now, step.inputs.clone());
        let same = expected
            .as_ref()
            .is_none_or(|expected| *expected == effects)
            && snapshot
                .as_ref()
                .is_none_or(|snapshot| *snapshot == Snapshot::of(&self.engine, step.step));
        if !same && self.differs_at.is_none() {
            self.differs_at = Some(step.step);
        }
        Some((step, effects))
    }
}

/// How one run judged every window over time.
#[derive(Default)]
struct Track {
    /// By window and by what was judged: the result from each event on.
    judged: BTreeMap<(WindowKey, String), BTreeMap<EventId, Judged>>,
    actions: Vec<Action>,
    titles: BTreeMap<WindowKey, Value>,
}

#[derive(Debug, Clone, PartialEq)]
struct Judged {
    result: String,
    /// The recording does not tell enough.
    lost: bool,
    /// Still waiting for an answer.
    open: bool,
}

impl Track {
    fn follow(&mut self, engine: &Engine, inputs: &[Input], effects: &[Effect]) {
        let mut concerned = BTreeSet::new();
        for input in inputs {
            if let Input::Event(event) = input {
                concerned.extend(event.window);
            }
        }
        for effect in effects {
            match effect {
                Effect::Show(row) => {
                    concerned.insert(row.window);
                }
                Effect::Hide(key) => {
                    concerned.insert(*key);
                }
                Effect::Label(label) => concerned.extend(label.window),
                Effect::Act(action) => self.actions.push(action.clone()),
                Effect::Ask(_) | Effect::Cancel(_) => {}
            }
        }
        for key in concerned {
            self.judge(engine, key);
        }
    }

    fn judge(&mut self, engine: &Engine, key: WindowKey) {
        let Some(explanation) = engine.explain(key).filter(|found| !found.left_out) else {
            return;
        };
        let title = explanation
            .facts
            .iter()
            .find(|line| line.field == FieldId::WindowTitle);
        if let Some(Fact::Known(title)) = title.map(|line| &line.fact) {
            self.titles.insert(key, title.clone());
        }
        let mut results = Vec::new();
        let settled = |result, lost| Judged {
            result,
            lost,
            open: false,
        };
        for line in &explanation.decisions {
            let result = match &line.state {
                State::Pending(_) => "open".to_string(),
                state => state.to_string(),
            };
            let lost = matches!(&line.state, State::Unknown(reason) if reason.is_lost());
            let open = !line.state.is_settled();
            let judged = Judged { result, lost, open };
            results.push((line.name.as_str(), judged));
        }
        for (what, action) in [("pinned", "pin"), ("highlighted", "highlight")] {
            let mut rules = explanation
                .rules
                .iter()
                .filter(|line| line.action == action);
            let holds = rules.clone().any(|line| line.holds == Some(true));
            let lost = !holds && rules.any(|line| line.lost);
            let result = if holds { "yes" } else { "no" }.to_string();
            results.push((what, settled(result, lost)));
        }
        let mut filters = explanation
            .rules
            .iter()
            .filter(|line| line.action.starts_with("filter"));
        let hidden = filters.clone().any(|line| line.holds == Some(false));
        let lost = !hidden && filters.any(|line| line.lost);
        let result = if explanation.shown { "yes" } else { "no" }.to_string();
        results.push(("shown", settled(result, lost)));
        for (what, judged) in results {
            let results = self.judged.entry((key, what.to_string())).or_default();
            results.insert(engine.event, judged);
        }
    }
}

/// What other rules would have made of a recorded session.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comparison {
    pub session: u64,
    /// Fingerprints of the two programs.
    pub recorded: String,
    pub candidate: String,
    pub events: u64,
    pub questions: Questions,
    /// Results that are the same under both.
    pub same: u64,
    pub changes: Vec<Change>,
    pub actions: Vec<ActionChange>,
}

/// Questions of the candidate rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Questions {
    pub asked: u64,
    /// The recording has the answer to exactly this question.
    pub answered: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub event: EventId,
    pub window: WindowKey,
    pub title: Option<Value>,
    /// The name of a decision, or `shown`, `pinned`, `highlighted`.
    pub what: String,
    /// `None` when the rules have no such decision.
    pub old: Option<String>,
    pub new: Option<String>,
    /// Whether the recording tells enough to judge again.
    pub judgeable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionChange {
    pub event: EventId,
    pub on: EventKind,
    pub window: Option<WindowKey>,
    pub kind: &'static str,
    /// Whether the candidate rules act where the recorded ones did not, or the other way
    /// round.
    pub added: bool,
    pub judgeable: bool,
}

impl Comparison {
    /// Replaces an earlier comparison of the same name.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let part = path.with_extension("part");
        let mut file = BufWriter::new(create_private(&part)?);
        serde_json::to_writer_pretty(&mut file, self)?;
        file.write_all(b"\n")?;
        file.flush()?;
        std::fs::rename(part, path)
    }

    fn compare_labels(&mut self, old: &Track, new: &Track) {
        /// Waiting is no result, unless nothing came of it.
        fn settled(results: &BTreeMap<EventId, Judged>) -> BTreeMap<EventId, Judged> {
            let last = results.keys().next_back();
            let results = results.iter();
            results
                .filter(|(event, judged)| !judged.open || Some(*event) == last)
                .map(|(event, judged)| (*event, judged.clone()))
                .collect()
        }
        let keys: BTreeSet<_> = old.judged.keys().chain(new.judged.keys()).collect();
        for key in keys {
            let (window, what) = key;
            let before = old.judged.get(key).map(settled);
            let after = new.judged.get(key).map(settled);
            let events: BTreeSet<EventId> = before
                .iter()
                .chain(&after)
                .flat_map(|results| results.keys().copied())
                .collect();
            // Before the first result there is the first result, a little later.
            let at = |results: &Option<BTreeMap<EventId, Judged>>, event: EventId| {
                let results = results.as_ref()?;
                let judged = results.range(..=event).next_back();
                Some(judged.or_else(|| results.iter().next())?.1.clone())
            };
            let mut last = None;
            for event in events {
                let pair = (at(&before, event), at(&after, event));
                if last.as_ref() == Some(&pair) {
                    continue;
                }
                let lost = [&pair.0, &pair.1]
                    .into_iter()
                    .flatten()
                    .any(|judged| judged.lost);
                let result = |judged: &Option<Judged>| Some(judged.as_ref()?.result.clone());
                let (was, is) = (result(&pair.0), result(&pair.1));
                if was == is && !lost {
                    self.same += 1;
                } else {
                    let title = new.titles.get(window).or_else(|| old.titles.get(window));
                    self.changes.push(Change {
                        event,
                        window: *window,
                        title: title.cloned(),
                        what: what.clone(),
                        old: was,
                        new: is,
                        judgeable: !lost,
                    });
                }
                last = Some(pair);
            }
        }
        self.changes.sort_by_key(|change| change.event);
    }

    fn compare_actions(&mut self, old: &Track, new: &Track, unjudged: &BTreeSet<EventId>) {
        type Name = (EventId, &'static str, Option<WindowKey>);
        let names = |track: &Track| -> BTreeMap<Name, EventKind> {
            let actions = track.actions.iter();
            actions
                .map(|action| ((action.event, action.kind.name(), action.window), action.on))
                .collect()
        };
        let (old, new) = (names(old), names(new));
        for (added, some, others) in [(false, &old, &new), (true, &new, &old)] {
            for (name, on) in some {
                if others.contains_key(name) {
                    self.same += 1;
                    continue;
                }
                let (event, kind, window) = *name;
                self.actions.push(ActionChange {
                    event,
                    on: *on,
                    window,
                    kind,
                    added,
                    judgeable: added || !unjudged.contains(&event),
                });
            }
        }
        // Common actions were met twice.
        self.same -= old.keys().filter(|name| new.contains_key(name)).count() as u64;
        self.actions.sort_by_key(|action| action.event);
    }
}

impl Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let absent = || "-".to_string();
        for change in &self.changes {
            let title = change.title.as_ref().map(Value::to_string);
            writeln!(
                f,
                "event {:<5} {} {} {}: {} -> {}{}",
                change.event,
                change.window,
                title.unwrap_or_default(),
                change.what,
                change.old.clone().unwrap_or_else(absent),
                change.new.clone().unwrap_or_else(absent),
                if change.judgeable {
                    ""
                } else {
                    "  (cannot be judged from this recording)"
                }
            )?;
        }
        for action in &self.actions {
            let window = action.window.map(|key| key.to_string());
            writeln!(
                f,
                "event {:<5} {} {} on {}: {}",
                action.event,
                window.unwrap_or_default(),
                action.kind,
                action.on.name(),
                match (action.added, action.judgeable) {
                    (true, _) => "new",
                    (false, true) => "gone",
                    (false, false) => "(cannot be judged from this recording)",
                }
            )?;
        }
        let actions = self.actions.iter().map(|action| action.judgeable);
        let judgeable = self.changes.iter().map(|change| change.judgeable);
        let (changed, lost): (Vec<bool>, Vec<bool>) = judgeable.chain(actions).partition(|ok| *ok);
        write!(
            f,
            "{} events: {} results the same, {} different, {} cannot be judged; {} of {} questions have a recorded answer",
            self.events,
            self.same,
            changed.len(),
            lost.len(),
            self.questions.answered,
            self.questions.asked
        )
    }
}
