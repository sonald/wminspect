//! Turns X11 notifications into window events with the facts they changed.
//!
//! The order of work matters: events are selected before anything is read, so a change that
//! happens during the snapshot arrives as an event afterwards. Reading later than an event
//! was sent is harmless, because an event only reaches the outside when it changes a fact.
//!
//! Identity comes from the client window, not from the decoration frame around it. A window
//! id only names a window until it is destroyed; every new life gets its own generation.

use std::collections::{HashMap, HashSet};
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::Arc;
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, poll};
use x11rb::connection::Connection as _;
use x11rb::errors::ConnectionError;
use x11rb::properties::{AspectRatio, WmSizeHints};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    self, AtomEnum, ConfigureNotifyEvent, ConnectionExt as _, EventMask, GetPropertyReply,
    ReparentNotifyEvent,
};

use super::x11::{ClientSource, XServer};
use crate::core::facts::{
    EventKind, Fact, Facts, FieldId, FieldSet, MILLISECOND, Micros, Observation, Reason, Stacking,
    Value, WINDOW_TYPES, WindowEvent, WindowKey, merge_facts,
};

/// Fields read from properties. A window that vanishes first gets a reason for each.
const PROPERTY_FIELDS: &[FieldId] = &[
    FieldId::WindowTitle,
    FieldId::WmInstance,
    FieldId::WmClass,
    FieldId::WmType,
    FieldId::WmTypes,
    FieldId::WmTypeSource,
    FieldId::WmState,
    FieldId::WmModal,
    FieldId::WmTransientFor,
    FieldId::WmSizeHints,
    FieldId::WmGtkId,
    FieldId::WmKdeFile,
    FieldId::WmPid,
    FieldId::WmHost,
];

struct Tracked {
    key: WindowKey,
    facts: Facts,
    /// Child of the root window, as far as the events seen so far tell.
    top_level: bool,
    /// The root child around it, when there is one.
    frame: Option<u32>,
    mapped: bool,
    /// Position inside the parent, which is what `ConfigureNotify` reports.
    relative: (i16, i16),
}

impl Tracked {
    fn int(&self, field: FieldId) -> i64 {
        match self.facts.get(&field).and_then(Observation::value) {
            Some(Value::Int(value)) => *value,
            _ => 0,
        }
    }

    fn is_override_redirect(&self) -> bool {
        self.facts
            .get(&FieldId::OverrideRedirect)
            .and_then(Observation::value)
            == Some(&Value::Bool(true))
    }
}

pub struct Collector {
    x: Arc<XServer>,
    session: u64,
    started: Instant,
    windows: HashMap<u32, Tracked>,
    generations: HashMap<u32, u64>,
    stacking: Stacking,
    active: Option<u32>,
    /// Windows whose map state is worth confirming once the queue is empty.
    unsettled: HashSet<u32>,
    clients_changed: bool,
    tree_changed: bool,
    out: Vec<WindowEvent>,
}

/// The properties of one window, requested together.
struct Properties(Vec<(u32, GetPropertyReply)>);

impl Properties {
    fn get(&self, atom: u32) -> Option<&GetPropertyReply> {
        let (_, reply) = self.0.iter().find(|(name, _)| *name == atom)?;
        (reply.type_ != x11rb::NONE).then_some(reply)
    }

    /// What a property says. It may be there and say that there is nothing, or be no `what`.
    fn read<T>(
        &self,
        atom: u32,
        what: &str,
        decode: impl FnOnce(&GetPropertyReply) -> Option<Option<T>>,
    ) -> Result<T, Reason> {
        let reply = self.get(atom).ok_or(Reason::NotSet)?;
        let malformed = || Reason::Unreadable(format!("not {what}"));
        decode(reply).ok_or_else(malformed)?.ok_or(Reason::NotSet)
    }
}

struct Shape {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
    relative: (i16, i16),
    override_redirect: bool,
    input_only: bool,
    map_state: xproto::MapState,
}

impl Collector {
    /// Start observing: select events, then read what is there. The snapshot is the first
    /// batch: a `Present` event per window from bottom to top, the two stacking orders and
    /// the active window.
    pub fn start(x: Arc<XServer>, session: u64) -> (Self, Vec<WindowEvent>) {
        let mut collector = Collector {
            x,
            session,
            started: Instant::now(),
            windows: HashMap::new(),
            generations: HashMap::new(),
            stacking: Stacking::default(),
            active: None,
            unsettled: HashSet::new(),
            clients_changed: false,
            tree_changed: false,
            out: Vec::new(),
        };
        let root = collector.x.root;
        collector.x.select(
            root,
            EventMask::SUBSTRUCTURE_NOTIFY
                | EventMask::STRUCTURE_NOTIFY
                | EventMask::PROPERTY_CHANGE,
        );
        let tree = collector.x.children(root).unwrap_or_default();
        for &window in &tree {
            collector.track(window, EventKind::Present, None);
        }
        collector.stacking = collector.read_stacking(tree);
        for window in collector.stacking.clients.clone() {
            collector.track(window, EventKind::Present, None);
        }
        collector.reclassify(EventKind::Present);
        // The windows were read before the client list was: one record each is enough.
        collector.fold_snapshot();
        let stacking = collector.stacking.clone();
        collector.emit_stacking(stacking);
        collector.refresh_active(None);
        let events = std::mem::take(&mut collector.out);
        (collector, events)
    }

    pub fn now(&self) -> Micros {
        self.started.elapsed().as_micros() as Micros
    }

    /// The instant that timestamps count from.
    pub fn started(&self) -> Instant {
        self.started
    }

    /// Handle everything that has arrived without waiting for more.
    pub fn drain(&mut self) -> Result<Vec<WindowEvent>, ConnectionError> {
        while let Some(event) = self.x.conn.poll_for_event()? {
            self.handle(&event);
        }
        self.settle();
        Ok(std::mem::take(&mut self.out))
    }

    /// Deliver batches until `stop` becomes readable, `deliver` returns false or the server
    /// goes away.
    pub fn run(
        mut self,
        stop: BorrowedFd,
        mut deliver: impl FnMut(Vec<WindowEvent>) -> bool,
    ) -> Result<(), String> {
        let x = self.x.clone();
        loop {
            // Requests read events into a queue of their own, so the socket can be silent
            // while events wait. Empty the queue before sleeping.
            let events = self.drain().map_err(|err| err.to_string())?;
            if !events.is_empty() {
                if !deliver(events) {
                    return Ok(());
                }
                continue;
            }
            x.conn.flush().map_err(|err| err.to_string())?;
            let mut fds = [
                PollFd::from_borrowed_fd(x.conn.stream().as_fd(), PollFlags::IN),
                PollFd::from_borrowed_fd(stop, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(err) => return Err(err.to_string()),
            }
            if !fds[1].revents().is_empty() {
                return Ok(());
            }
        }
    }

    fn emit(
        &mut self,
        kind: EventKind,
        window: Option<WindowKey>,
        facts: Facts,
        server_time: Option<u32>,
    ) {
        self.out.push(WindowEvent {
            id: 0,
            at: self.now(),
            server_time,
            kind,
            window,
            facts,
            stacking: None,
        });
    }

    fn emit_stacking(&mut self, stacking: Stacking) {
        self.emit(EventKind::Restack, None, Facts::new(), None);
        self.out.last_mut().unwrap().stacking = Some(stacking);
    }

    /// Merge `delta` into a window and report it when something changed.
    fn update(&mut self, window: u32, kind: EventKind, delta: Facts, server_time: Option<u32>) {
        let Some(tracked) = self.windows.get_mut(&window) else {
            return;
        };
        let changed = merge_facts(&mut tracked.facts, &delta);
        if changed.is_empty() {
            return;
        }
        let facts = only(&delta, changed);
        let key = tracked.key;
        self.emit(kind, Some(key), facts, server_time);
    }

    // ---- windows coming and going

    /// Begin a new life for `window`. `known` holds what the event itself said, in case
    /// nothing else can be read any more.
    fn track(&mut self, window: u32, kind: EventKind, known: Option<Facts>) {
        if self.windows.contains_key(&window) {
            return;
        }
        // Selected first, so that a change after the reads below is an event.
        self.x.select(
            window,
            EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE,
        );
        let at = self.now();
        let mut facts = known.unwrap_or_default();
        facts.insert(
            FieldId::WindowId,
            Observation::known(Value::Id(window), "X11", at),
        );
        let shape = self.read_shape(window);
        let properties = self.fetch(window, &self.property_atoms());
        match (&shape, &properties) {
            (Some(shape), Some(properties)) => {
                facts.extend(shape_facts(shape, at));
                facts.extend(self.interpret(properties, shape.override_redirect, at));
            }
            _ => {
                let shape = [
                    FieldId::GeomX,
                    FieldId::GeomY,
                    FieldId::GeomWidth,
                    FieldId::GeomHeight,
                    FieldId::MapState,
                    FieldId::OverrideRedirect,
                    FieldId::InputOnly,
                ];
                for &field in PROPERTY_FIELDS.iter().chain(&shape) {
                    facts.entry(field).or_insert_with(|| {
                        Observation::missing(Reason::SnapshotUnavailable, "X11", at)
                    });
                }
            }
        }
        let generation = self.generations.entry(window).or_default();
        *generation += 1;
        let key = WindowKey {
            session: self.session,
            xid: window,
            generation: *generation,
        };
        let top = match kind {
            // A window created below the root has no frame yet.
            EventKind::Create => Some(window),
            _ => self.x.top_level(window),
        };
        let tracked = Tracked {
            key,
            facts,
            top_level: top == Some(window),
            frame: top.filter(|&top| top != window),
            mapped: shape
                .as_ref()
                .is_some_and(|shape| shape.map_state != xproto::MapState::UNMAPPED),
            relative: shape.as_ref().map_or((0, 0), |shape| shape.relative),
        };
        self.windows.insert(window, tracked);
        let relation = self.relation(window, at);
        let tracked = self.windows.get_mut(&window).unwrap();
        merge_facts(&mut tracked.facts, &relation);
        let facts = tracked.facts.clone();
        self.emit(kind, Some(key), facts, None);
    }

    fn untrack(&mut self, window: u32) {
        let Some(tracked) = self.windows.remove(&window) else {
            return;
        };
        self.emit(EventKind::Destroy, Some(tracked.key), Facts::new(), None);
        self.unsettled.remove(&window);
        for other in self.windows.values_mut() {
            if other.frame == Some(window) {
                other.frame = None;
            }
        }
        self.tree_changed = true;
    }

    /// Merge the later snapshot events of a window into its `Present` event.
    fn fold_snapshot(&mut self) {
        let mut first: HashMap<WindowKey, usize> = HashMap::new();
        let mut folded: Vec<WindowEvent> = Vec::new();
        for event in std::mem::take(&mut self.out) {
            match event.window.and_then(|key| first.get(&key)) {
                Some(&position) => folded[position].facts.extend(event.facts),
                None => {
                    if let Some(key) = event.window {
                        first.insert(key, folded.len());
                    }
                    folded.push(event);
                }
            }
        }
        self.out = folded;
    }

    // ---- reading

    fn read_shape(&self, window: u32) -> Option<Shape> {
        let conn = &self.x.conn;
        let attributes = conn.get_window_attributes(window).ok()?;
        let geometry = conn.get_geometry(window).ok()?;
        let absolute = conn.translate_coordinates(window, self.x.root, 0, 0).ok()?;
        let (attributes, geometry, absolute) =
            (attributes.reply(), geometry.reply(), absolute.reply());
        let (attributes, geometry) = (attributes.ok()?, geometry.ok()?);
        let (x, y) = absolute.map_or((geometry.x, geometry.y), |at| (at.dst_x, at.dst_y));
        Some(Shape {
            x,
            y,
            width: geometry.width,
            height: geometry.height,
            relative: (geometry.x, geometry.y),
            override_redirect: attributes.override_redirect,
            input_only: attributes.class == xproto::WindowClass::INPUT_ONLY,
            map_state: attributes.map_state,
        })
    }

    fn property_atoms(&self) -> [u32; 11] {
        let atoms = &self.x.atoms;
        [
            atoms._NET_WM_NAME,
            AtomEnum::WM_NAME.into(),
            AtomEnum::WM_CLASS.into(),
            atoms._NET_WM_WINDOW_TYPE,
            atoms._NET_WM_STATE,
            AtomEnum::WM_TRANSIENT_FOR.into(),
            AtomEnum::WM_NORMAL_HINTS.into(),
            atoms._GTK_APPLICATION_ID,
            atoms._KDE_NET_WM_DESKTOP_FILE,
            atoms._NET_WM_PID,
            AtomEnum::WM_CLIENT_MACHINE.into(),
        ]
    }

    /// `None` when the window is gone.
    fn fetch(&self, window: u32, atoms: &[u32]) -> Option<Properties> {
        let cookies: Vec<_> = atoms
            .iter()
            .map(|&atom| (atom, self.x.request_property(window, atom)))
            .collect();
        let mut replies = Vec::new();
        for (atom, cookie) in cookies {
            replies.push((atom, cookie.ok()?.reply().ok()?));
        }
        Some(Properties(replies))
    }

    /// The facts that the fetched properties support.
    fn interpret(&self, properties: &Properties, override_redirect: bool, at: Micros) -> Facts {
        let atoms = &self.x.atoms;
        let mut facts = Facts::new();
        let mut put = |field, fact: Fact, source: &'static str| {
            let source = source.into();
            facts.insert(field, Observation { fact, source, at });
        };

        // Title: the first of the two that holds text.
        let names = [
            (atoms._NET_WM_NAME, "_NET_WM_NAME"),
            (AtomEnum::WM_NAME.into(), "WM_NAME"),
        ];
        let title = names.iter().find_map(|&(atom, source)| {
            let text = self.x.decode_text(properties.get(atom)?)?;
            Some((Fact::Known(Value::Str(text)), source))
        });
        let present = names
            .iter()
            .any(|&(atom, _)| properties.get(atom).is_some());
        let (title, source) = title.unwrap_or((
            Fact::Missing(if present {
                Reason::Unreadable("not a text property".into())
            } else {
                Reason::NotSet
            }),
            "_NET_WM_NAME, WM_NAME",
        ));
        put(FieldId::WindowTitle, title, source);

        let (instance, class) = match properties.get(AtomEnum::WM_CLASS.into()) {
            None => (Fact::Missing(Reason::NotSet), Fact::Missing(Reason::NotSet)),
            Some(reply) => match self.x.decode_class(reply) {
                Ok((instance, class)) => (
                    Fact::Known(Value::Str(instance)),
                    Fact::Known(Value::Str(class)),
                ),
                Err(problem) => {
                    let reason = Reason::Unreadable(problem);
                    (Fact::Missing(reason.clone()), Fact::Missing(reason))
                }
            },
        };
        put(FieldId::WmInstance, instance, "WM_CLASS");
        put(FieldId::WmClass, class, "WM_CLASS");

        let transient_for = properties.read(
            AtomEnum::WM_TRANSIENT_FOR.into(),
            "a window id",
            |reply| match reply.value32()?.next() {
                None | Some(x11rb::NONE) => Some(None),
                window => Some(window),
            },
        );
        put(
            FieldId::WmTransientFor,
            fact(transient_for.clone().map(Value::Id)),
            "WM_TRANSIENT_FOR",
        );

        let hints = AtomEnum::WM_NORMAL_HINTS.into();
        let limits = properties.read(hints, "size hints", |reply| {
            Some(size_limits(&WmSizeHints::from_reply(reply).ok()??))
        });
        put(
            FieldId::WmSizeHints,
            fact(limits.map(Value::Str)),
            "WM_NORMAL_HINTS",
        );

        let types = properties.read(atoms._NET_WM_WINDOW_TYPE, "atoms", |reply| {
            Some(Some(self.x.atom_names(reply, "_NET_WM_WINDOW_TYPE_")?))
        });
        // Applications list types in order of preference and may start with private ones.
        let declared = match &types {
            Ok(types) => Ok(types
                .iter()
                .find(|name| WINDOW_TYPES.contains(&name.as_str()))),
            Err(Reason::NotSet) => Ok(None),
            Err(reason) => Err(reason),
        };
        let sym = |name: &str| Fact::Known(Value::sym(name));
        let unknown = |reason: &Reason| Fact::Missing(reason.clone());
        let (wm_type, type_source, source) = match (declared, &transient_for) {
            (Ok(Some(name)), _) => (sym(name), sym("explicit"), "_NET_WM_WINDOW_TYPE"),
            (Err(reason), _) => (unknown(reason), unknown(reason), "_NET_WM_WINDOW_TYPE"),
            // The defaults EWMH prescribes.
            (Ok(None), _) if override_redirect => (
                sym("NORMAL"),
                sym("inferred"),
                "EWMH default, override-redirect",
            ),
            (Ok(None), Ok(_)) => (sym("DIALOG"), sym("inferred"), "EWMH default, transient"),
            (Ok(None), Err(Reason::NotSet)) => (sym("NORMAL"), sym("inferred"), "EWMH default"),
            (Ok(None), Err(reason)) => (unknown(reason), sym("inferred"), "WM_TRANSIENT_FOR"),
        };
        put(FieldId::WmType, wm_type, source);
        put(FieldId::WmTypeSource, type_source, source);
        put(
            FieldId::WmTypes,
            fact(types.map(Value::Set)),
            "_NET_WM_WINDOW_TYPE",
        );

        let states = properties.read(atoms._NET_WM_STATE, "atoms", |reply| {
            Some(Some(self.x.atom_names(reply, "_NET_WM_STATE_")?))
        });
        // No property means no state, by definition.
        let (states, source) = match states {
            Err(Reason::NotSet) => (Ok(Vec::new()), "_NET_WM_STATE is not set"),
            states => (states, "_NET_WM_STATE"),
        };
        let modal = |states: Vec<String>| Value::Bool(states.iter().any(|it| it == "MODAL"));
        put(FieldId::WmModal, fact(states.clone().map(modal)), source);
        put(FieldId::WmState, fact(states.map(Value::Set)), source);

        for (field, atom, source) in [
            (
                FieldId::WmGtkId,
                atoms._GTK_APPLICATION_ID,
                "_GTK_APPLICATION_ID",
            ),
            (
                FieldId::WmKdeFile,
                atoms._KDE_NET_WM_DESKTOP_FILE,
                "_KDE_NET_WM_DESKTOP_FILE",
            ),
            (
                FieldId::WmHost,
                AtomEnum::WM_CLIENT_MACHINE.into(),
                "WM_CLIENT_MACHINE",
            ),
        ] {
            let text = properties.read(atom, "a text property", |reply| {
                let text = self.x.decode_text(reply)?;
                Some(Some(text).filter(|text| !text.is_empty()))
            });
            put(field, fact(text.map(Value::Str)), source);
        }
        let pid = properties.read(atoms._NET_WM_PID, "a number", |reply| {
            Some(Some(reply.value32()?.next()?))
        });
        let pid = pid.map(|pid| Value::Int(pid.into()));
        put(FieldId::WmPid, fact(pid), "_NET_WM_PID");
        facts
    }

    fn read_stacking(&self, tree: Vec<u32>) -> Stacking {
        let (clients, source) = self.x.clients();
        if source == ClientSource::WmState {
            return Stacking {
                tree,
                clients,
                clients_source: "WM_STATE search".into(),
            };
        }
        let stacked = self
            .x
            .property_u32s(self.x.root, self.x.atoms._NET_CLIENT_LIST_STACKING)
            .filter(|stacked| {
                stacked.len() == clients.len() && clients.iter().all(|id| stacked.contains(id))
            });
        match stacked {
            Some(clients) => Stacking {
                tree,
                clients,
                clients_source: "_NET_CLIENT_LIST_STACKING".into(),
            },
            None => Stacking {
                tree,
                clients,
                clients_source: "_NET_CLIENT_LIST".into(),
            },
        }
    }

    // ---- how windows relate to the window manager

    fn relation(&self, window: u32, at: Micros) -> Facts {
        let Some(tracked) = self.windows.get(&window) else {
            return Facts::new();
        };
        let managed = self.stacking.clients.contains(&window);
        let source = self.stacking.clients_source.clone();
        let is_frame = || {
            // An empty frame is on its way out. It has not turned into a window of its own.
            let was = tracked.facts.get(&FieldId::WindowKind);
            was.and_then(Observation::value) == Some(&Value::sym("frame"))
                || self.windows.iter().any(|(id, other)| {
                    other.frame == Some(window) && self.stacking.clients.contains(id)
                })
        };
        let kind = if managed {
            Observation::known(Value::sym("client"), source.clone(), at)
        } else if is_frame() {
            Observation::known(Value::sym("frame"), "window tree", at)
        } else if tracked.top_level {
            Observation::known(Value::sym("unmanaged"), "window tree", at)
        } else {
            // Inside another window without being a client: embedded, or not a client yet.
            Observation::missing(Reason::Unconfirmed, "window tree", at)
        };
        let frame = match tracked.frame {
            Some(frame) => Observation::known(Value::Id(frame), "window tree", at),
            None if tracked.top_level => Observation::missing(Reason::NotSet, "window tree", at),
            None => Observation::missing(Reason::Unconfirmed, "window tree", at),
        };
        Facts::from([
            (FieldId::WindowKind, kind),
            (FieldId::WindowFrame, frame),
            (
                FieldId::WmManaged,
                Observation::known(Value::Bool(managed), source, at),
            ),
        ])
    }

    fn reclassify(&mut self, kind: EventKind) {
        let mut windows: Vec<u32> = self.windows.keys().copied().collect();
        windows.sort_unstable();
        for window in windows {
            let relation = self.relation(window, self.now());
            self.update(window, kind, relation, None);
        }
    }

    // ---- events

    fn handle(&mut self, event: &Event) {
        let root = self.x.root;
        match event {
            Event::CreateNotify(e) if e.parent == root => {
                self.tree_changed = true;
                if let Some(tracked) = self.windows.get(&e.window) {
                    // Created after the events were selected but before the snapshot. The
                    // snapshot has the facts, this says when it began.
                    let key = tracked.key;
                    self.emit(EventKind::Create, Some(key), Facts::new(), None);
                    return;
                }
                let at = self.now();
                let mut known = geometry_facts((e.x, e.y), (e.width, e.height), "CreateNotify", at);
                known.insert(
                    FieldId::OverrideRedirect,
                    Observation::known(Value::Bool(e.override_redirect), "CreateNotify", at),
                );
                self.track(e.window, EventKind::Create, Some(known));
            }
            Event::DestroyNotify(e) => self.untrack(e.window),
            Event::MapNotify(e) => self.set_mapped(e.window, true),
            Event::UnmapNotify(e) => self.set_mapped(e.window, false),
            Event::ReparentNotify(e) => self.reparented(e),
            Event::ConfigureNotify(e) => {
                // The top bit of the code marks events that a client sent.
                let synthetic = e.response_type & 0x80 != 0;
                self.configured(e, synthetic);
            }
            Event::CirculateNotify(_) => self.tree_changed = true,
            Event::PropertyNotify(e) if e.window == root => {
                let atoms = &self.x.atoms;
                if e.atom == atoms._NET_ACTIVE_WINDOW {
                    self.refresh_active(Some(e.time));
                } else if e.atom == atoms._NET_CLIENT_LIST
                    || e.atom == atoms._NET_CLIENT_LIST_STACKING
                {
                    self.clients_changed = true;
                }
            }
            Event::PropertyNotify(e) => {
                if e.atom == self.x.atoms.WM_STATE {
                    // Only a client list without EWMH depends on it.
                    self.clients_changed |= self.stacking.clients_source == "WM_STATE search";
                } else if self.property_atoms().contains(&e.atom) {
                    self.reread(e.window, e.atom, e.time);
                }
            }
            _ => {}
        }
    }

    /// Read everything again after one property changed. The defaults for the window type
    /// depend on two properties, and one round trip fetches all of them.
    fn reread(&mut self, window: u32, atom: u32, server_time: u32) {
        let Some(tracked) = self.windows.get(&window) else {
            return;
        };
        let override_redirect = tracked.is_override_redirect();
        // Gone already: keep the last facts, the destroy event is on its way.
        let Some(properties) = self.fetch(window, &self.property_atoms()) else {
            return;
        };
        let facts = self.interpret(&properties, override_redirect, self.now());
        let atoms = &self.x.atoms;
        let title = [atoms._NET_WM_NAME, AtomEnum::WM_NAME.into()].contains(&atom);
        let kind = if title {
            EventKind::TitleChanged
        } else {
            EventKind::PropertyChanged
        };
        // Another property may have changed as well. It gets its own event, so that a title
        // event is about the title and nothing else.
        let (own, other): (Facts, Facts) = facts
            .into_iter()
            .partition(|(field, _)| (*field == FieldId::WindowTitle) == title);
        self.update(window, kind, own, Some(server_time));
        let other_kind = if title {
            EventKind::PropertyChanged
        } else {
            EventKind::TitleChanged
        };
        self.update(window, other_kind, other, Some(server_time));
    }

    fn set_mapped(&mut self, window: u32, mapped: bool) {
        let Some(tracked) = self.windows.get_mut(&window) else {
            return;
        };
        tracked.mapped = mapped;
        for id in self.with_contents(window) {
            self.refresh_map_state(id, None);
            self.unsettled.insert(id);
        }
    }

    /// The window and the clients that sit inside it when it is a frame.
    fn with_contents(&self, window: u32) -> Vec<u32> {
        let mut ids: Vec<u32> = self
            .windows
            .iter()
            .filter(|(_, tracked)| tracked.frame == Some(window))
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        ids.insert(0, window);
        ids
    }

    /// Report a map state. Without a confirmed one it follows from the events: viewable
    /// means mapped inside a mapped frame.
    fn refresh_map_state(&mut self, window: u32, confirmed: Option<xproto::MapState>) {
        let Some(tracked) = self.windows.get(&window) else {
            return;
        };
        let frame_mapped = tracked
            .frame
            .and_then(|frame| self.windows.get(&frame))
            .is_none_or(|frame| frame.mapped);
        let state = match (tracked.mapped, frame_mapped) {
            _ if confirmed.is_some() => map_state_name(confirmed.unwrap()),
            (true, true) => "Viewable",
            (true, false) => "Unviewable",
            (false, _) => "Unmapped",
        };
        let kind = match state {
            "Viewable" => EventKind::Map,
            _ => EventKind::Unmap,
        };
        let at = self.now();
        let source = if confirmed.is_some() {
            "GetWindowAttributes"
        } else {
            "MapNotify, UnmapNotify"
        };
        let same = tracked
            .facts
            .get(&FieldId::MapState)
            .and_then(Observation::value)
            == Some(&Value::sym(state));
        if !same {
            let fact = Observation::known(Value::sym(state), source, at);
            self.update(window, kind, Facts::from([(FieldId::MapState, fact)]), None);
        }
    }

    fn configured(&mut self, e: &ConfigureNotifyEvent, synthetic: bool) {
        let Some(tracked) = self.windows.get(&e.window) else {
            return;
        };
        let (old_x, old_y) = (tracked.int(FieldId::GeomX), tracked.int(FieldId::GeomY));
        let framed = !tracked.top_level;
        let mut absolute = (e.x, e.y);
        if framed && !synthetic {
            // Relative to the frame. Only a move inside it needs a question to the server.
            absolute = (old_x as i16, old_y as i16);
            if tracked.relative != (e.x, e.y) {
                if let Some(shape) = self.read_shape(e.window) {
                    absolute = (shape.x, shape.y);
                }
                self.windows.get_mut(&e.window).unwrap().relative = (e.x, e.y);
            }
        }
        let at = self.now();
        let facts = geometry_facts(absolute, (e.width, e.height), "ConfigureNotify", at);
        self.move_window(e.window, facts);
        if framed {
            return;
        }
        // Clients travel with their frame.
        let (dx, dy) = (i64::from(e.x) - old_x, i64::from(e.y) - old_y);
        if (dx, dy) != (0, 0) {
            for id in self.with_contents(e.window).into_iter().skip(1) {
                let client = &self.windows[&id];
                let position = (
                    (client.int(FieldId::GeomX) + dx) as i16,
                    (client.int(FieldId::GeomY) + dy) as i16,
                );
                let size = (
                    client.int(FieldId::GeomWidth) as u16,
                    client.int(FieldId::GeomHeight) as u16,
                );
                let facts = geometry_facts(position, size, "ConfigureNotify of the frame", at);
                self.move_window(id, facts);
            }
        }
        // The event names the sibling below. Asking for the order on every step of a drag
        // would be a round trip per pixel.
        let below = self
            .stacking
            .tree
            .iter()
            .position(|&id| id == e.window)
            .map(|position| match position {
                0 => x11rb::NONE,
                _ => self.stacking.tree[position - 1],
            });
        self.tree_changed |= below != Some(e.above_sibling);
    }

    /// Geometry counts as changed when a number did, whichever event brought it.
    fn move_window(&mut self, window: u32, facts: Facts) {
        let Some(tracked) = self.windows.get(&window) else {
            return;
        };
        let differs = facts.iter().any(|(field, new)| {
            tracked.facts.get(field).and_then(Observation::value) != new.value()
        });
        if differs {
            self.update(window, EventKind::Configure, facts, None);
        }
    }

    fn reparented(&mut self, e: &ReparentNotifyEvent) {
        self.tree_changed = true;
        let to_root = e.parent == self.x.root;
        if !self.windows.contains_key(&e.window) {
            // An inner window became a top-level one.
            if to_root {
                self.track(e.window, EventKind::Reparent, None);
            }
            return;
        }
        let frame = if to_root {
            None
        } else {
            self.x.top_level(e.window).filter(|&top| top != e.window)
        };
        let tracked = self.windows.get_mut(&e.window).unwrap();
        tracked.top_level = to_root;
        tracked.frame = frame;
        tracked.relative = (e.x, e.y);
        let mut facts = self.relation(e.window, self.now());
        if let Some(shape) = self.read_shape(e.window) {
            let position = (shape.x, shape.y);
            let size = (shape.width, shape.height);
            facts.extend(geometry_facts(position, size, "GetGeometry", self.now()));
        }
        self.update(e.window, EventKind::Reparent, facts, None);
        self.unsettled.insert(e.window);
        self.clients_changed = true;
    }

    /// Work that is worth doing once per batch: confirm map states and compare the orders.
    fn settle(&mut self) {
        let mut unsettled: Vec<u32> = self.unsettled.drain().collect();
        unsettled.sort_unstable();
        for window in unsettled {
            let state = self.x.conn.get_window_attributes(window);
            if let Some(reply) = state.ok().and_then(|cookie| cookie.reply().ok()) {
                self.refresh_map_state(window, Some(reply.map_state));
            }
        }
        let clients_changed = std::mem::take(&mut self.clients_changed);
        let tree_changed = std::mem::take(&mut self.tree_changed);
        if !clients_changed && !tree_changed {
            return;
        }
        let tree = match self.x.children(self.x.root) {
            Some(tree) if tree_changed => tree,
            _ => self.stacking.tree.clone(),
        };
        let stacking = if clients_changed || self.stacking.clients_source == "WM_STATE search" {
            self.read_stacking(tree)
        } else {
            let clients = self.stacking.clients.clone();
            Stacking {
                tree,
                // A destroyed client leaves before the window manager says so.
                clients: clients
                    .into_iter()
                    .filter(|id| self.windows.contains_key(id))
                    .collect(),
                clients_source: self.stacking.clients_source.clone(),
            }
        };
        if stacking == self.stacking && !clients_changed {
            return;
        }
        let changed = stacking != self.stacking;
        self.stacking = stacking.clone();
        for window in &stacking.clients {
            // Clients that are not created below the root are news as well.
            self.track(*window, EventKind::Present, None);
        }
        self.reclassify(EventKind::PropertyChanged);
        if changed {
            self.emit_stacking(stacking);
        }
    }

    fn refresh_active(&mut self, server_time: Option<u32>) {
        let atoms = &self.x.atoms;
        let source = "_NET_ACTIVE_WINDOW";
        let property = self.x.property_u32s(self.x.root, atoms._NET_ACTIVE_WINDOW);
        let supported = property.is_some();
        let window = property
            .and_then(|ids| ids.first().copied())
            .filter(|&id| id != x11rb::NONE);
        if server_time.is_some() && window == self.active {
            return;
        }
        self.active = window;
        let at = self.now();
        let mut facts = Facts::new();
        facts.insert(
            FieldId::ActiveId,
            match window {
                Some(id) => Observation::known(Value::Id(id), source, at),
                None if supported => Observation::missing(Reason::NotSet, "no active window", at),
                // There may be one. The window manager does not say.
                None => Observation::missing(Reason::Unconfirmed, source, at),
            },
        );
        if let Some(window) = window {
            facts.insert(
                FieldId::UserTimeHint,
                self.user_time(window, server_time, at),
            );
            self.track(window, EventKind::Present, None);
        }
        let key = window.and_then(|id| Some(self.windows.get(&id)?.key));
        self.emit(EventKind::ActiveWindowChanged, key, facts, server_time);
    }

    /// How long before `activated` the window says it last saw input. Some toolkits keep
    /// the time on a helper window.
    fn user_time(&self, window: u32, activated: Option<u32>, at: Micros) -> Observation {
        let source = "_NET_WM_USER_TIME";
        let atoms = &self.x.atoms;
        let names = [atoms._NET_WM_USER_TIME, atoms._NET_WM_USER_TIME_WINDOW];
        let Some(properties) = self.fetch(window, &names) else {
            return Observation::missing(Reason::SnapshotUnavailable, source, at);
        };
        let number = |atom| properties.get(atom)?.value32()?.next();
        let helper = || {
            let window = number(atoms._NET_WM_USER_TIME_WINDOW)?;
            let times = self.x.property_u32s(window, atoms._NET_WM_USER_TIME)?;
            times.first().copied()
        };
        let time = number(atoms._NET_WM_USER_TIME).or_else(helper);
        let Some(input) = time.filter(|&time| time != 0) else {
            return Observation::missing(Reason::NotSet, source, at);
        };
        let Some(activated) = activated else {
            return Observation::missing(Reason::NotObserved, source, at);
        };
        // Server time wraps every 49.7 days. A time after the activation is a clock that
        // does not belong to this server.
        match activated.wrapping_sub(input) {
            age if age < u32::MAX / 2 => {
                Observation::known(Value::Duration(Micros::from(age) * MILLISECOND), source, at)
            }
            _ => Observation::missing(
                Reason::Unreadable("later than the activation".into()),
                source,
                at,
            ),
        }
    }
}

fn fact(value: Result<Value, Reason>) -> Fact {
    value.map_or_else(Fact::Missing, Fact::Known)
}

/// The limits a client puts on its size, such as `min 80x24, step 8x16`. What it says about
/// its position or its initial size does not limit anything.
fn size_limits(hints: &WmSizeHints) -> Option<String> {
    let mut limits = Vec::new();
    let mut limit = |name: &str, size: Option<(i32, i32)>| {
        limits.extend(size.map(|(width, height)| format!("{name} {width}x{height}")));
    };
    match (hints.min_size, hints.max_size) {
        (Some(min), Some(max)) if min == max => limit("fixed", Some(min)),
        (min, max) => {
            limit("min", min);
            limit("max", max);
        }
    }
    limit("base", hints.base_size);
    limit("step", hints.size_increment.filter(|&step| step != (1, 1)));
    limits.extend(hints.aspect.map(|(min, max)| {
        let ratio = |r: AspectRatio| format!("{}/{}", r.numerator, r.denominator);
        format!("aspect {} to {}", ratio(min), ratio(max))
    }));
    (!limits.is_empty()).then(|| limits.join(", "))
}

fn only(facts: &Facts, fields: FieldSet) -> Facts {
    facts
        .iter()
        .filter(|(field, _)| fields.contains(**field))
        .map(|(field, observation)| (*field, observation.clone()))
        .collect()
}

fn geometry_facts(
    (x, y): (i16, i16),
    (width, height): (u16, u16),
    source: &'static str,
    at: Micros,
) -> Facts {
    [
        (FieldId::GeomX, i64::from(x)),
        (FieldId::GeomY, i64::from(y)),
        (FieldId::GeomWidth, i64::from(width)),
        (FieldId::GeomHeight, i64::from(height)),
    ]
    .into_iter()
    .map(|(field, value)| (field, Observation::known(Value::Int(value), source, at)))
    .collect()
}

fn shape_facts(shape: &Shape, at: Micros) -> Facts {
    let mut facts = geometry_facts(
        (shape.x, shape.y),
        (shape.width, shape.height),
        "GetGeometry",
        at,
    );
    let source = "GetWindowAttributes";
    facts.insert(
        FieldId::MapState,
        Observation::known(Value::sym(map_state_name(shape.map_state)), source, at),
    );
    facts.insert(
        FieldId::OverrideRedirect,
        Observation::known(Value::Bool(shape.override_redirect), source, at),
    );
    facts.insert(
        FieldId::InputOnly,
        Observation::known(Value::Bool(shape.input_only), source, at),
    );
    facts
}

fn map_state_name(state: xproto::MapState) -> &'static str {
    match state {
        xproto::MapState::UNMAPPED => "Unmapped",
        xproto::MapState::UNVIEWABLE => "Unviewable",
        _ => "Viewable",
    }
}
