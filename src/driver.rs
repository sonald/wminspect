//! Connects the threads: the collector owns the X connection, the state thread (the one
//! that calls [`run`]) owns everything that is known, and answers, new desktop entries and
//! a changed context file arrive over the same channel as the events.

use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notify::{RecursiveMode, Watcher};

use crate::context::ContextSource;
use crate::core::facts::Micros;
use crate::desktop::watch::watch;
use crate::desktop::{AppLinker, DesktopIndex, data_dirs, message_locales};
use crate::dsl::RuleSet;
use crate::platform::collector::Collector;
use crate::platform::x11::XServer;
use crate::providers::mock::{MockProvider, Script};
use crate::providers::{DecisionProvider, Deliver};
use crate::runtime::{Completion, Config, Effect, Input, News, Session};
use crate::terminal::Printer;

/// Who answers questions.
#[derive(Debug, Clone, Default)]
pub enum ProviderChoice {
    #[default]
    None,
    /// Replies from a script.
    Mock(Script),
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
    pub printer: Printer,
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
    let mut state = Session::new(options.rules, options.config, linker, provider)
        .map_err(|error| error.to_string())?;

    let (collector, snapshot) = Collector::start(Arc::new(server), session);
    let clock = Clock(collector.started());
    let mut news = vec![News::Events(snapshot)];
    if !options.context.is_empty() {
        news.push(News::Input(Input::Context(context)));
    }
    if options.monitor {
        news.push(News::Input(Input::Observing));
    }
    let mut effects = state.step(clock.now(), news);
    effects.extend(by_hand(&mut state, &clock, &options.binds, &options.pins)?);

    if !options.monitor {
        wait_for_answers(&mut state, &clock, &receiver, options.deadline);
        options.printer.list(&state.engine);
        report(&state, false);
        return Ok(());
    }

    // The first list shows what is known now; whatever is still open follows.
    options.printer.list(&state.engine);
    options
        .printer
        .changes(&state.engine, &without_rows(effects));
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
    );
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
    }
}

/// Apply `--bind` and `--pin`, which name windows by id.
fn by_hand(
    state: &mut Session,
    clock: &Clock,
    binds: &[(u32, String)],
    pins: &[u32],
) -> Result<Vec<Effect>, String> {
    let find = |xid: u32| {
        let key = state.engine.key_of(xid);
        key.ok_or_else(|| format!("there is no window 0x{xid:x}"))
    };
    let mut news = Vec::new();
    for (xid, project) in binds {
        news.push(News::Input(Input::Bind {
            window: find(*xid)?,
            project: Some(project.clone()),
        }));
    }
    for xid in pins {
        news.push(News::Input(Input::Pin {
            window: find(*xid)?,
            on: true,
        }));
    }
    if news.is_empty() {
        return Ok(Vec::new());
    }
    Ok(state.step(clock.now(), news))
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
        if let Some(result) = end {
            return result;
        }
    }
}

/// The list has just been printed, so only the rest is news.
fn without_rows(effects: Vec<Effect>) -> Vec<Effect> {
    effects
        .into_iter()
        .filter(|effect| !matches!(effect, Effect::Show(_) | Effect::Hide(_)))
        .collect()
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
    let stats = state.engine.stats();
    let undecided = state
        .engine
        .view()
        .iter()
        .filter(|row| !row.undecided.is_empty())
        .count();
    if !always && stats.requests == 0 && undecided == 0 {
        return;
    }
    eprintln!(
        "{} events, {undecided} windows undecided, {} questions asked, {} answers reused, {} late, {} turned away, {} failed, {} cancelled",
        stats.events,
        stats.requests,
        stats.cache_hits,
        stats.late,
        stats.overloaded,
        stats.failures,
        stats.cancelled
    );
}
