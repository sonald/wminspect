//! Connects the threads: the collector owns the X connection, the state thread (the one
//! that calls [`run`]) owns everything that is known, and answers, new desktop entries and
//! a changed context file arrive over the same channel as the events.

use std::collections::BTreeSet;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notify::{RecursiveMode, Watcher};

use crate::context::ContextSource;
use crate::core::facts::{Facts, Micros, Sensitivity, Value, WindowEvent, WindowKey};
use crate::desktop::index::fnv1a;
use crate::desktop::watch::watch;
use crate::desktop::{AppLinker, DesktopIndex, data_dirs, message_locales};
use crate::dsl::RuleSet;
use crate::platform::collector::Collector;
use crate::platform::x11::XServer;
use crate::providers::mock::{MockProvider, Script};
use crate::providers::{DecisionProvider, Deliver};
use crate::runtime::record::{FORMAT, Header, Recorder, Redactor, Traces, create_private};
use crate::runtime::{
    ActionKind, Completion, Config, Effect, Input, News, Session, disclosure, session,
};
use crate::terminal::Printer;

/// Who answers questions.
#[derive(Clone, Default)]
pub enum ProviderChoice {
    #[default]
    None,
    /// Replies from a script.
    Mock(Script),
    #[cfg(feature = "models")]
    Service(crate::providers::systemone::Service),
}

pub struct Options {
    pub rules: RuleSet,
    pub config: Config,
    pub provider: ProviderChoice,
    pub context: ContextSource,
    pub monitor: bool,
    /// When a single query prints what it has.
    pub deadline: Duration,
    /// Windows the user ties to a project.
    pub binds: Vec<(u32, String)>,
    pub pins: Vec<u32>,
    pub keep: Keep,
    pub printer: Printer,
}

/// What the user wants to have in files.
#[derive(Debug, Clone, Default)]
pub struct Keep {
    pub recording: Option<PathBuf>,
    /// Where event blocks may leave their evidence.
    pub traces: Option<PathBuf>,
    /// Groups of texts that may be written down as they are.
    pub groups: BTreeSet<Sensitivity>,
}

/// One window as it is now, for a correction. The name of the desktop session comes with
/// it: windows of the same session are not independent of each other.
pub fn look(xid: u32) -> Result<(String, WindowKey, Facts), String> {
    let server = XServer::connect(None).map_err(|err| err.to_string())?;
    let host = rustix::system::uname();
    let index = Arc::new(DesktopIndex::from_env());
    let linker = AppLinker::new(index, host.nodename().to_string_lossy());
    let mut state = Session::new(RuleSet::default(), Config::default(), linker, None)
        .map_err(|error| error.to_string())?;
    let (_, snapshot) = Collector::start(Arc::new(server), 0);
    state.step(0, vec![News::Events(snapshot)]);
    let engine = &state.engine;
    let key = engine.key_of(xid).ok_or_else(|| {
        format!(
            "there is no window 0x{xid:x}; if it is gone, name an event of a recording with --session and --event"
        )
    })?;
    let session: Vec<String> = [
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok(),
        std::env::var("XDG_SESSION_ID").ok(),
        std::env::var("DISPLAY").ok(),
    ]
    .into_iter()
    .map(Option::unwrap_or_default)
    .collect();
    let session = format!("desktop-{:016x}", fnv1a(session.join("\n").as_bytes()));
    Ok((session, key, engine.facts(key).unwrap().clone()))
}

/// What the state thread waits for.
enum Message {
    News(News),
    Completion(Completion),
    /// The context file was written.
    ContextChanged,
    /// The user has seen enough.
    Stop,
    Disconnected(String),
}

/// Events taken in together at most, so that a flood cannot keep the view from updating.
const MAX_BATCH: usize = 1000;

pub fn run(mut options: Options) -> Result<(), String> {
    // Checked before anything else, so that a typo does not go unnoticed.
    let context = options.context.load(0)?;
    let server = XServer::connect(None).map_err(|err| err.to_string())?;
    let session = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_micros() as u64);
    let (sender, receiver) = channel();

    let index = Arc::new(DesktopIndex::from_env());
    let host = rustix::system::uname();
    let linker = AppLinker::new(index.clone(), host.nodename().to_string_lossy());
    let provider = start_provider(&options.provider, &sender);
    let rules = options.rules.save();
    if let Some(profile) = options
        .config
        .model
        .as_mut()
        .and_then(|it| it.profile.as_mut())
    {
        let program = session::compile(&options.rules).map_err(|error| error.to_string())?;
        profile.retain(&program);
    }
    let mut state = Session::new(options.rules, options.config.clone(), linker, provider)
        .map_err(|error| error.to_string())?;

    let (collector, snapshot) = Collector::start(Arc::new(server), session);
    let clock = Clock(collector.started());
    let by_hand = by_hand(&snapshot, &options.binds, &options.pins)?;
    let program = state.engine.program().clone();
    if let Some(model) = &options.config.model {
        for line in disclosure::warnings(&program, &options.config.view, &model.allowed) {
            eprintln!("{line}");
        }
    }
    let header = Header {
        format: FORMAT,
        program: env!("CARGO_PKG_VERSION").to_string(),
        session,
        monitor: options.monitor,
        kept: options.keep.groups.clone(),
        rules,
        fingerprint: program.fingerprint.clone(),
        config: options.config,
        context: String::new(),
    };
    let redactor = Arc::new(Redactor::new(program, options.keep.groups.clone()));
    let traces = keep(&mut state, &options.keep, redactor, header, &context)?;

    // All in one step, so that the first list is about one moment.
    let mut news = Vec::new();
    if !options.context.is_empty() {
        news.push(News::Input(Input::Context(context)));
    }
    news.push(News::Events(snapshot));
    news.extend(by_hand.into_iter().map(News::Input));
    if options.monitor {
        news.push(News::Input(Input::Observing));
    }
    let effects = state.step(clock.now(), news);

    if !options.monitor {
        wait_for_answers(&mut state, &clock, &receiver, options.deadline);
        options.printer.list(&state.engine);
        state.end();
        report(&state, false);
        return Ok(());
    }

    // The first list shows what is known now; whatever is still open follows.
    options.printer.begin(&state.engine, effects);
    let _index_watcher = watch_index(&index, sender.clone());
    let _context_watcher = watch_context(&options.context, sender.clone());
    let stop = sender.clone();
    ctrlc::set_handler(move || {
        let _ = stop.send(Message::Stop);
    })
    .map_err(|err| format!("cannot handle signals: {err}"))?;
    let (mut stop_collector, stopped) = UnixStream::pair().map_err(|err| err.to_string())?;
    let events = sender.clone();
    let collecting = thread::spawn(move || {
        let deliver = |batch| events.send(Message::News(News::Events(batch))).is_ok();
        if let Err(error) = collector.run(stopped.as_fd(), deliver) {
            let _ = events.send(Message::Disconnected(error));
        }
    });
    let result = follow(
        &mut state,
        &clock,
        &receiver,
        &mut options.printer,
        &options.context,
        traces.as_ref(),
    );
    state.end();
    let _ = stop_collector.write_all(&[0]);
    let _ = collecting.join();
    report(&state, true);
    result
}

struct Clock(Instant);

impl Clock {
    fn now(&self) -> Micros {
        self.0.elapsed().as_micros() as Micros
    }

    fn until(&self, at: Micros) -> Duration {
        Duration::from_micros(at.saturating_sub(self.now()))
    }
}

fn start_provider(
    choice: &ProviderChoice,
    sender: &Sender<Message>,
) -> Option<Box<dyn DecisionProvider>> {
    let sender = sender.clone();
    let deliver: Deliver = Box::new(move |completion| {
        let _ = sender.send(Message::Completion(completion));
    });
    match choice {
        ProviderChoice::None => None,
        ProviderChoice::Mock(script) => {
            Some(Box::new(MockProvider::start(script.clone(), deliver)))
        }
        #[cfg(feature = "models")]
        ProviderChoice::Service(service) => Some(Box::new(service.clone().start(deliver))),
    }
}

/// Say what will be written where, then open the files.
fn keep(
    state: &mut Session,
    keep: &Keep,
    redactor: Arc<Redactor>,
    header: Header,
    context: &Facts,
) -> Result<Option<Traces>, String> {
    if keep.recording.is_none() && keep.traces.is_none() {
        return Ok(None);
    }
    if let Some(path) = &keep.recording {
        eprintln!("recording to {}, readable by you only", path.display());
    }
    if let Some(directory) = &keep.traces {
        eprintln!(
            "evidence goes to {}, readable by you only",
            directory.display()
        );
    }
    eprintln!("{}", redactor.describe());
    let session = header.session;
    if let Some(path) = &keep.recording {
        let failed = |err| format!("cannot record to {}: {err}", path.display());
        let file = create_private(path).map_err(failed)?;
        let recorder = Recorder::new(file, redactor.clone(), header, context).map_err(failed)?;
        state.record(recorder);
    }
    let Some(directory) = keep.traces.clone() else {
        return Ok(None);
    };
    std::fs::create_dir_all(&directory)
        .map_err(|err| format!("cannot create {}: {err}", directory.display()))?;
    Ok(Some(Traces {
        directory,
        redactor,
        session,
    }))
}

/// `--bind` and `--pin` name windows by id.
fn by_hand(
    snapshot: &[WindowEvent],
    binds: &[(u32, String)],
    pins: &[u32],
) -> Result<Vec<Input>, String> {
    let find = |xid: u32| -> Result<WindowKey, String> {
        let mut keys = snapshot.iter().filter_map(|event| event.window);
        keys.find(|key| key.xid == xid)
            .ok_or_else(|| format!("there is no window 0x{xid:x}"))
    };
    let mut inputs = Vec::new();
    for (xid, project) in binds {
        inputs.push(Input::Bind {
            window: find(*xid)?,
            project: Some(Value::str(project.as_str())),
        });
    }
    for xid in pins {
        inputs.push(Input::Pin {
            window: find(*xid)?,
            on: true,
        });
    }
    Ok(inputs)
}

/// The one thing rules can do outside this process, and only where the user said.
fn save_evidence(traces: &Traces, effects: &[Effect]) {
    for effect in effects {
        let Effect::Act(action) = effect else {
            continue;
        };
        if !matches!(action.kind, ActionKind::Evidence(_)) {
            continue;
        }
        match traces.save(action) {
            Ok(path) => eprintln!("evidence saved to {}", path.display()),
            Err(err) => eprintln!("evidence for event {} is lost: {err}", action.event),
        }
    }
}

/// Take in answers until none is missing or time is up.
fn wait_for_answers(
    state: &mut Session,
    clock: &Clock,
    receiver: &Receiver<Message>,
    deadline: Duration,
) {
    let end = clock.now() + deadline.as_micros() as Micros;
    while state.engine.is_waiting() {
        let wake = state.engine.next_wake().map_or(end, |at| at.min(end));
        let input = match receiver.recv_timeout(clock.until(wake)) {
            Ok(Message::Completion(completion)) => Input::Receipt(completion),
            Ok(_) => continue,
            Err(_) if clock.now() >= end => Input::Deadline,
            Err(_) => Input::Tick,
        };
        state.step(clock.now(), vec![News::Input(input)]);
    }
}

/// The monitor loop.
fn follow(
    state: &mut Session,
    clock: &Clock,
    receiver: &Receiver<Message>,
    printer: &mut Printer,
    context: &ContextSource,
    traces: Option<&Traces>,
) -> Result<(), String> {
    loop {
        let wakes = [state.engine.next_wake(), printer.next_wake()];
        let first = match wakes.into_iter().flatten().min() {
            Some(at) => match receiver.recv_timeout(clock.until(at)) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            },
            None => Some(receiver.recv().map_err(|err| err.to_string())?),
        };
        let mut news = Vec::new();
        let mut end = None;
        let more = std::iter::from_fn(|| receiver.try_recv().ok());
        for message in first.into_iter().chain(more).take(MAX_BATCH) {
            match message {
                Message::News(item) => news.push(item),
                Message::Completion(completion) => {
                    news.push(News::Input(Input::Receipt(completion)));
                }
                Message::ContextChanged => match context.load(clock.now()) {
                    Ok(facts) => news.push(News::Input(Input::Context(facts))),
                    Err(error) => eprintln!("the context stays as it was: {error}"),
                },
                Message::Stop => end = Some(Ok(())),
                Message::Disconnected(error) => end = Some(Err(error)),
            }
            if end.is_some() {
                news.push(News::Input(Input::End));
                break;
            }
        }
        if news.is_empty() {
            news.push(News::Input(Input::Tick));
        }
        let effects = state.step(clock.now(), news);
        printer.changes(&state.engine, &effects);
        if let Some(traces) = traces {
            save_evidence(traces, &effects);
        }
        if let Some(result) = end {
            return result;
        }
    }
}

fn watch_index(index: &DesktopIndex, sender: Sender<Message>) -> Option<impl Watcher + use<>> {
    let version = index.version().to_string();
    let publish = move |index| {
        let news = News::Index(Arc::new(index));
        sender.send(Message::News(news)).is_ok()
    };
    let dirs = data_dirs(|name| std::env::var_os(name));
    let locales = message_locales(|name| std::env::var(name).ok());
    watch(dirs, locales, version, publish)
        .inspect_err(|err| eprintln!("changes to desktop entries will go unnoticed: {err}"))
        .ok()
}

/// Watch the directory, because editors replace files instead of writing into them.
fn watch_context(context: &ContextSource, sender: Sender<Message>) -> Option<impl Watcher + use<>> {
    let file = context.file.as_ref()?.canonicalize().ok()?;
    let directory = file.parent().map(Path::to_path_buf)?;
    let mut last = std::fs::read(&file).ok();
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if !event.is_ok_and(|event| event.paths.contains(&file)) {
            return;
        }
        // Reading is an event too; only new content counts. An empty file is most likely
        // one that is just being written.
        if let Ok(content) = std::fs::read(&file)
            && !content.is_empty()
            && last.as_ref() != Some(&content)
        {
            last = Some(content);
            let _ = sender.send(Message::ContextChanged);
        }
    });
    let mut watcher = watcher.ok()?;
    watcher
        .watch(&directory, RecursiveMode::NonRecursive)
        .inspect_err(|err| eprintln!("changes to the context will go unnoticed: {err}"))
        .ok()?;
    Some(watcher)
}

/// Counters, on stderr so that they do not end up among the windows.
fn report(state: &Session, always: bool) {
    let engine = &state.engine;
    let undecided = engine.view().iter().any(|row| !row.undecided.is_empty());
    if always || undecided || engine.stats().requests > 0 {
        eprintln!("{}", engine.summary());
    }
}
