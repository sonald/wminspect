//! Keeps a session in a file: what the engine was given, in the order and at the times it
//! got it, and what it made of that. One JSON object per line.
//!
//! Unless the user says otherwise, titles, paths and task texts stay out. A token takes
//! their place, together with the outcome of every comparison the rules make with them, so
//! that the recorded rules decide the same way when the file is replayed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::scene::shorten;
use super::*;
use crate::core::facts::{FieldId, FieldType, Observation, Redaction, SECOND};
use crate::dsl::SavedRules;
use crate::dsl::v2::check::{Check, Compiled, InputSource, Test};

/// Version of the file format.
pub const FORMAT: u32 = 1;

/// A full snapshot follows after this time, so that a moment can be found without
/// replaying everything before it.
const SNAPSHOT_EVERY: Micros = 60 * SECOND;

/// One line of a recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Line {
    Header(Box<Header>),
    /// Written before the engine sees the inputs, so that a crash can be replayed too.
    Step(Step),
    /// What the step with this number led to.
    Effects {
        step: u64,
        effects: Vec<Effect>,
    },
    Snapshot(Snapshot),
    End {
        stats: Stats,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub format: u32,
    /// The version of wminspect that wrote it.
    pub program: String,
    /// The session's name: the start in microseconds since 1970. All other times count
    /// from there on the local monotonic clock; times of the X server are marked as such.
    pub session: u64,
    /// Whether changes were followed, or one moment looked at.
    pub monitor: bool,
    /// Groups of data that are in the file as they were read.
    pub kept: BTreeSet<Sensitivity>,
    pub rules: SavedRules,
    /// Which program the rules amount to.
    pub fingerprint: String,
    pub config: Config,
    /// Names the context the session began with. Later ones are among the inputs.
    pub context: String,
}

/// What the engine got to see at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub step: u64,
    pub now: Micros,
    pub inputs: Vec<Input>,
}

/// Everything known after a step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub step: u64,
    pub now: Micros,
    pub event: EventId,
    pub windows: Vec<(WindowKey, Facts)>,
    pub session: Facts,
    pub context: Facts,
    pub view: Vec<Row>,
}

impl Snapshot {
    pub fn of(engine: &Engine, step: u64) -> Self {
        let windows = engine.windows.values();
        Self {
            step,
            now: engine.now,
            event: engine.event,
            windows: windows
                .map(|window| (window.key, window.facts.clone()))
                .collect(),
            session: engine.session.clone(),
            context: engine.context.clone(),
            view: engine.view().into_iter().cloned().collect(),
        }
    }
}

/// Takes texts out of what is about to be written.
pub struct Redactor {
    kept: BTreeSet<Sensitivity>,
    /// Lives as long as the session and is never written down.
    key: RandomState,
    program: Arc<Compiled>,
    checks: Vec<(Sensitivity, String, Check)>,
}

impl Redactor {
    pub fn new(program: Arc<Compiled>, kept: BTreeSet<Sensitivity>) -> Self {
        // A title is compared under several names. Keeping the outcomes by group makes
        // equal texts stay equal under all of them.
        let checks = program
            .text_checks()
            .into_iter()
            .filter_map(|(field, check)| Some((field.sensitivity(), check.key()?, check)))
            .collect();
        Self {
            kept,
            key: RandomState::new(),
            program,
            checks,
        }
    }

    /// For the user, before anything is written.
    pub fn describe(&self) -> String {
        use Sensitivity::*;
        let names = |groups: &[Sensitivity]| {
            let texts = groups.iter().map(|group| match group {
                Basic => "geometry, states, classes, application ids and what desktop entries say",
                Title => "window titles",
                Project => "project and task texts",
                Local => "paths and host names",
            });
            texts.collect::<Vec<_>>().join("; ")
        };
        let (kept, left_out): (Vec<_>, Vec<_>) = [Basic, Title, Project, Local]
            .into_iter()
            .partition(|group| self.kept.contains(group) || *group == Basic);
        let mut text = format!(
            "  kept: {}; process ids, the rules, questions and answers",
            names(&kept)
        );
        if !left_out.is_empty() {
            text += &format!(
                "\n  left out: {}; in their place a token, equal for equal texts, and which patterns of the rules match",
                names(&left_out)
            );
        }
        for test in self.lost() {
            text += &format!("\n  cannot be replayed without both texts: {test}");
        }
        text
    }

    /// Comparisons of a text that is left out with one that is kept. They cannot be
    /// repeated from the file.
    pub fn lost(&self) -> Vec<String> {
        let is_text = |field: FieldId| {
            matches!(
                field.field_type(),
                FieldType::Str | FieldType::Set | FieldType::Sym(_)
            )
        };
        let mixed = |test: &&Test| {
            let Check::Other { right, .. } = &test.check else {
                return false;
            };
            let (Some(left), Some(right)) = (test.read.field(), right.field()) else {
                return false;
            };
            is_text(left) && is_text(right) && self.omits(left) != self.omits(right)
        };
        let tests = self.program.tests();
        let mut lost: Vec<String> = tests
            .into_iter()
            .filter(mixed)
            .map(|test| test.text.clone())
            .collect();
        lost.dedup();
        lost
    }

    fn omits(&self, field: FieldId) -> bool {
        let group = field.sensitivity();
        group != Sensitivity::Basic && !self.kept.contains(&group)
    }

    fn token(&self, text: &str) -> String {
        format!("{:016x}", self.key.hash_one(text))
    }

    fn value(&self, field: FieldId, value: &mut Value) {
        if !self.omits(field) {
            return;
        }
        let checks = self
            .checks
            .iter()
            .filter(|(group, ..)| *group == field.sensitivity());
        let (token, short, tests) = match &*value {
            Value::Str(text) => {
                let short = match shorten(value.clone()) {
                    Value::Str(short) if short != *text => Some(self.token(&short)),
                    _ => None,
                };
                let tests: BTreeMap<String, bool> = checks
                    .filter_map(|(_, key, check)| match check {
                        Check::Text { pattern, .. } => Some((key.clone(), pattern.matches(text))),
                        _ => None,
                    })
                    .collect();
                (self.token(text), short, tests)
            }
            Value::Set(items) => {
                let tests = checks
                    .filter_map(|(_, key, check)| match check {
                        Check::Has(item) => Some((key.clone(), items.contains(item))),
                        _ => None,
                    })
                    .collect();
                (self.token(&items.join("\0")), None, tests)
            }
            // Numbers and flags say little by themselves, and rules calculate with them.
            _ => return,
        };
        *value = Value::Redacted(Redaction {
            token,
            short,
            tests,
        });
    }

    fn fact(&self, field: FieldId, fact: &mut Fact) {
        if let Fact::Known(value) = fact {
            self.value(field, value);
        }
    }

    pub fn facts(&self, facts: &mut Facts) {
        for (&field, Observation { fact, .. }) in facts {
            self.fact(field, fact);
        }
    }

    fn title(&self, title: &mut Option<Value>) {
        if let Some(title) = title {
            self.value(FieldId::WindowTitle, title);
        }
    }

    pub fn input(&self, input: &mut Input) {
        match input {
            Input::Event(event) => self.facts(&mut event.facts),
            Input::Context(facts) => self.facts(facts),
            Input::Bind { project, .. } => {
                if let Some(project) = project {
                    self.value(FieldId::BindingProject, project);
                }
            }
            Input::Pin { .. }
            | Input::Receipt(_)
            | Input::Observing
            | Input::Tick
            | Input::Deadline
            | Input::End => {}
        }
    }

    pub fn effect(&self, effect: &mut Effect) {
        match effect {
            Effect::Ask(request) => self.request(request),
            Effect::Show(row) => self.fact(FieldId::WindowTitle, &mut row.title),
            Effect::Act(action) => self.action(action),
            Effect::Cancel(_) | Effect::Label(_) | Effect::Hide(_) => {}
        }
    }

    pub fn action(&self, action: &mut Action) {
        self.title(&mut action.title);
        if let Some((_, title)) = &mut action.previous {
            self.title(title);
        }
        if let ActionKind::Evidence(evidence) = &mut action.kind {
            for event in &mut evidence.events {
                self.facts(&mut event.facts);
            }
        }
    }

    fn request(&self, request: &mut Request) {
        let query = self.program.queries().find(|query| {
            query.ask == request.ask
                && query.prompt == request.prompt
                && query.options == request.options
                && query
                    .inputs
                    .iter()
                    .map(|input| &input.name)
                    .eq(request.inputs.iter().map(|input| &input.name))
        });
        for (number, input) in request.inputs.iter_mut().enumerate() {
            let field = query.map(|query| match &query.inputs[number].source {
                InputSource::Value(read) => read.field(),
                InputSource::Events(_) => None,
            });
            match (&mut input.content, field) {
                (Content::Fact(Fact::Known(value)), Some(Some(field))) => {
                    self.value(field, value);
                    *value = shorten(value.clone());
                }
                // Answers of other decisions are names from the rules.
                (Content::Fact(_), Some(_)) => {}
                // Cannot happen; if it did, nothing should slip through.
                (content @ Content::Fact(_), None) => {
                    *content = Content::Fact(Fact::Missing(Reason::Redacted));
                }
                (Content::Events(lines), _) => {
                    for line in lines {
                        self.title(&mut line.title);
                        line.title = line.title.take().map(shorten);
                    }
                }
            }
        }
    }

    fn snapshot(&self, snapshot: &mut Snapshot) {
        for (_, facts) in &mut snapshot.windows {
            self.facts(facts);
        }
        self.facts(&mut snapshot.session);
        self.facts(&mut snapshot.context);
        for row in &mut snapshot.view {
            self.fact(FieldId::WindowTitle, &mut row.title);
        }
    }
}

/// A new file that only its owner can read. Existing files are left alone: they may hold
/// something else, and may be open to others.
pub fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Writes finished pieces of evidence into a directory, one file each.
pub struct Traces {
    pub directory: PathBuf,
    pub redactor: Arc<Redactor>,
    pub session: u64,
}

/// What a trace file holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub format: u32,
    pub program: String,
    pub session: u64,
    pub kept: BTreeSet<Sensitivity>,
    pub action: Action,
}

impl Traces {
    pub fn save(&self, action: &Action) -> io::Result<PathBuf> {
        let mut action = action.clone();
        self.redactor.action(&mut action);
        let id: String = action
            .id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let path = self.directory.join(format!("{}-{id}.json", self.session));
        let trace = Trace {
            format: FORMAT,
            program: env!("CARGO_PKG_VERSION").to_string(),
            session: self.session,
            kept: self.redactor.kept.clone(),
            action,
        };
        let mut file = BufWriter::new(create_private(&path)?);
        serde_json::to_writer_pretty(&mut file, &trace)?;
        file.write_all(b"\n")?;
        file.flush()?;
        Ok(path)
    }
}

pub struct Recorder {
    out: Box<dyn Write + Send>,
    redactor: Arc<Redactor>,
    step: u64,
    snapshot_at: Micros,
    snapshot_event: EventId,
    /// Writing failed; what comes later would have a gap before it.
    stopped: bool,
}

impl Recorder {
    /// Begin a recording. `context` is what the session starts out with.
    pub fn new(
        out: impl Write + Send + 'static,
        redactor: Arc<Redactor>,
        mut header: Header,
        context: &Facts,
    ) -> io::Result<Self> {
        let values: Vec<(FieldId, &Fact)> = context
            .iter()
            .map(|(&field, observation)| (field, &observation.fact))
            .collect();
        header.context = redactor.token(&serde_json::to_string(&values)?);
        let mut recorder = Self {
            out: Box::new(BufWriter::new(out)),
            redactor,
            step: 0,
            snapshot_at: 0,
            snapshot_event: 0,
            stopped: false,
        };
        recorder.write(&Line::Header(Box::new(header)))?;
        recorder.out.flush()?;
        Ok(recorder)
    }

    fn write(&mut self, line: &Line) -> io::Result<()> {
        serde_json::to_writer(&mut self.out, line)?;
        self.out.write_all(b"\n")
    }

    /// Before the engine sees the inputs.
    pub fn before(&mut self, now: Micros, inputs: &[Input]) {
        self.step += 1;
        let mut inputs = inputs.to_vec();
        for input in &mut inputs {
            self.redactor.input(input);
        }
        let step = self.step;
        self.attempt(|recorder| {
            recorder.write(&Line::Step(Step { step, now, inputs }))?;
            recorder.out.flush()
        });
    }

    /// After the engine has dealt with them.
    pub fn after(&mut self, engine: &Engine, effects: &[Effect]) {
        let mut effects = effects.to_vec();
        for effect in &mut effects {
            self.redactor.effect(effect);
        }
        let due = engine.now >= self.snapshot_at + SNAPSHOT_EVERY;
        let snapshot = (due && engine.event != self.snapshot_event).then(|| {
            self.snapshot_at = engine.now;
            self.snapshot_event = engine.event;
            let mut snapshot = Snapshot::of(engine, self.step);
            self.redactor.snapshot(&mut snapshot);
            snapshot
        });
        let step = self.step;
        self.attempt(|recorder| {
            recorder.write(&Line::Effects { step, effects })?;
            if let Some(snapshot) = snapshot {
                recorder.write(&Line::Snapshot(snapshot))?;
            }
            recorder.out.flush()
        });
    }

    pub fn end(&mut self, engine: &Engine) {
        let stats = engine.stats();
        self.attempt(|recorder| {
            recorder.write(&Line::End { stats })?;
            recorder.out.flush()
        });
        self.stopped = true;
    }

    fn attempt(&mut self, write: impl FnOnce(&mut Self) -> io::Result<()>) {
        if self.stopped {
            return;
        }
        if let Err(error) = write(self) {
            self.stopped = true;
            eprintln!("the recording ends here, it cannot be written: {error}");
        }
    }
}
