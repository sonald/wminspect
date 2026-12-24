//! The collector against a real X server, with and without a reparenting window manager.

use std::collections::BTreeMap;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use wminspect::core::facts::*;
use wminspect::platform::collector::Collector;
use wminspect::platform::x11::XServer;
use x11rb::properties::{WmSizeHints, WmSizeHintsSpecification};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
use x11rb::wrapper::ConnectionExt as _;

use crate::common::{TestDisplay, WindowSpec};

/// What the events add up to.
#[derive(Default)]
struct Observed {
    windows: BTreeMap<WindowKey, Facts>,
    events: Vec<WindowEvent>,
    stacking: Stacking,
}

impl Observed {
    fn take(&mut self, events: Vec<WindowEvent>) {
        for event in events {
            if let Some(key) = event.window {
                match event.kind {
                    EventKind::Destroy => assert!(
                        self.windows.remove(&key).is_some(),
                        "{key} was never announced"
                    ),
                    EventKind::ActiveWindowChanged => {}
                    _ => {
                        merge_facts(self.windows.entry(key).or_default(), &event.facts);
                    }
                }
            }
            if let Some(stacking) = &event.stacking {
                self.stacking = stacking.clone();
            }
            self.events.push(event);
        }
    }

    fn key(&self, xid: u32) -> WindowKey {
        *self.windows.keys().rfind(|key| key.xid == xid).unwrap()
    }

    fn fact(&self, xid: u32, field: FieldId) -> &Fact {
        &self.windows[&self.key(xid)][&field].fact
    }

    fn value(&self, xid: u32, field: FieldId) -> String {
        match self.fact(xid, field) {
            Fact::Known(value) => value.to_string(),
            Fact::Missing(reason) => format!("?{reason}"),
        }
    }

    fn kinds(&self, key: WindowKey) -> Vec<EventKind> {
        let of_window = self.events.iter().filter(|event| event.window == Some(key));
        of_window.map(|event| event.kind).collect()
    }
}

struct Session {
    collector: Collector,
    seen: Observed,
}

impl Session {
    fn start(display: &TestDisplay) -> Self {
        Self::attach(&display.name)
    }

    fn attach(display: &str) -> Self {
        let server = Arc::new(XServer::connect(Some(display)).unwrap());
        let (collector, events) = Collector::start(server, 7);
        let mut seen = Observed::default();
        seen.take(events);
        Self { collector, seen }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Observed) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let events = self.collector.drain().unwrap();
            self.seen.take(events);
            if done(&self.seen) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[test]
fn a_window_is_followed_from_creation_to_destruction() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let mut session = Session::start(&display);
    let spec = WindowSpec {
        title: "Save changes?",
        class: Some(("mousepad", "Mousepad")),
        types: &["DIALOG"],
        geometry: Some((10, 20, 300, 200)),
        gtk_id: Some("org.xfce.mousepad"),
        ..Default::default()
    };
    let id = display.client.open(&spec);
    session.until("the window", |seen| {
        seen.windows
            .keys()
            .any(|key| key.xid == id && seen.value(id, FieldId::MapState) == "Viewable")
    });
    let first = session.seen.key(id);
    assert_eq!(first.generation, 1);
    for (field, value) in [
        (FieldId::WindowTitle, "\"Save changes?\""),
        (FieldId::WmInstance, "\"mousepad\""),
        (FieldId::WmClass, "\"Mousepad\""),
        (FieldId::WmType, "DIALOG"),
        (FieldId::WmTypeSource, "explicit"),
        (FieldId::WmGtkId, "\"org.xfce.mousepad\""),
        (FieldId::WmKdeFile, "?not_set"),
        (FieldId::WindowKind, "unmanaged"),
        (FieldId::GeomX, "10"),
        (FieldId::GeomHeight, "200"),
    ] {
        assert_eq!(session.seen.value(id, field), value, "{field}");
    }

    display.client.set_title(id, "Copying");
    display.client.resize(id, 320, 240);
    display.client.move_to(id, 15, 25);
    session.until("title and geometry", |seen| {
        seen.value(id, FieldId::WindowTitle) == "\"Copying\""
            && seen.value(id, FieldId::GeomX) == "15"
    });
    assert_eq!(session.seen.value(id, FieldId::GeomWidth), "320");

    // The id is used again before anybody looked.
    display.client.destroy(id);
    let again = display.client.create(&WindowSpec {
        title: "Second life",
        unmapped: true,
        id: Some(id),
        ..Default::default()
    });
    assert_eq!(again, id);
    session.until("the second life", |seen| {
        seen.windows
            .keys()
            .any(|key| key.xid == id && key.generation == 2)
    });
    assert!(!session.seen.windows.contains_key(&first));
    let second = session.seen.key(id);
    assert_eq!(
        session.seen.value(id, FieldId::WindowTitle),
        "\"Second life\""
    );
    let kinds = session.seen.kinds(first);
    assert_eq!(kinds.first(), Some(&EventKind::Create));
    assert_eq!(kinds.last(), Some(&EventKind::Destroy));
    assert_eq!(session.seen.kinds(second)[0], EventKind::Create);
}

#[test]
fn properties_that_are_missing_or_broken_say_so() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let client = &display.client;
    let plain = client.open(&WindowSpec::default());
    let broken = client.open(&WindowSpec::default());
    let unended = client.open(&WindowSpec::default());
    for (window, class) in [(broken, &b"only one"[..]), (unended, b"fcitx\0Fcitx")] {
        let (name, string) = (AtomEnum::WM_CLASS, AtomEnum::STRING);
        client
            .conn
            .change_property8(PropMode::REPLACE, window, name, string, class)
            .unwrap();
    }
    for name in ["_NET_WM_WINDOW_TYPE", "_NET_WM_STATE", "_NET_WM_PID"] {
        client.set_text(broken, name, "TEXT");
    }
    let astray = client.open(&WindowSpec::default());
    client.set_text(astray, "WM_TRANSIENT_FOR", "TEXT");
    let transient = client.open(&WindowSpec {
        transient_for: Some(plain),
        ..Default::default()
    });
    let popup = client.open(&WindowSpec {
        transient_for: Some(plain),
        override_redirect: true,
        ..Default::default()
    });
    let private_type = client.create(&WindowSpec::default());
    let types = [
        "_KDE_NET_WM_WINDOW_TYPE_OVERRIDE",
        "_NET_WM_WINDOW_TYPE_UTILITY",
    ]
    .map(|name| client.atom(name));
    client
        .conn
        .change_property32(
            PropMode::REPLACE,
            private_type,
            client.atom("_NET_WM_WINDOW_TYPE"),
            AtomEnum::ATOM,
            &types,
        )
        .unwrap()
        .check()
        .unwrap();

    let seen = Session::start(&display).seen;
    let class = seen.value(broken, FieldId::WmClass);
    assert!(class.starts_with("?unreadable(") && class.contains("only one"));
    // fcitx leaves the last NUL out.
    assert_eq!(seen.value(unended, FieldId::WmInstance), "\"fcitx\"");
    assert_eq!(seen.value(unended, FieldId::WmClass), "\"Fcitx\"");
    assert_eq!(seen.value(plain, FieldId::WmClass), "?not_set");
    assert_eq!(seen.value(plain, FieldId::WindowTitle), "?not_set");
    let declared = |id| {
        let of = |field| seen.value(id, field);
        format!("{} {}", of(FieldId::WmType), of(FieldId::WmTypeSource))
    };
    assert_eq!(declared(plain), "NORMAL inferred");
    let not_atoms = "?unreadable(not atoms)";
    let not_a_window = "?unreadable(not a window id)";
    assert_eq!(declared(broken), format!("{not_atoms} {not_atoms}"));
    for (id, field, value) in [
        (broken, FieldId::WmTypes, not_atoms),
        (broken, FieldId::WmState, not_atoms),
        (broken, FieldId::WmModal, not_atoms),
        (broken, FieldId::WmPid, "?unreadable(not a number)"),
        (astray, FieldId::WmTransientFor, not_a_window),
        // Whether it is a dialog depends on what cannot be read.
        (astray, FieldId::WmType, not_a_window),
        (plain, FieldId::WmTypes, "?not_set"),
        (plain, FieldId::WmState, "[]"),
        (plain, FieldId::WmModal, "false"),
        (plain, FieldId::WmPid, "?not_set"),
        (plain, FieldId::WmTransientFor, "?not_set"),
    ] {
        assert_eq!(seen.value(id, field), value, "{field:?}");
    }
    assert_eq!(declared(transient), "DIALOG inferred");
    assert_eq!(declared(popup), "NORMAL inferred");
    assert_eq!(declared(private_type), "UTILITY explicit");
    assert_eq!(
        seen.value(private_type, FieldId::WmTypes),
        "[_KDE_NET_WM_WINDOW_TYPE_OVERRIDE, UTILITY]"
    );
}

#[test]
fn size_hints_are_read_as_limits() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let client = &display.client;
    let [terminal, fixed, placed, wrong] = [(); 4].map(|()| client.open(&WindowSpec::default()));
    let set = |window, hints: WmSizeHints| {
        let request = hints.set_normal_hints(&client.conn, window).unwrap();
        request.check().unwrap();
    };
    let terminal_hints = WmSizeHints {
        min_size: Some((80, 24)),
        base_size: Some((4, 4)),
        size_increment: Some((8, 16)),
        ..Default::default()
    };
    set(terminal, terminal_hints);
    let fixed_hints = WmSizeHints {
        min_size: Some((300, 200)),
        max_size: Some((300, 200)),
        size_increment: Some((1, 1)),
        ..Default::default()
    };
    set(fixed, fixed_hints);
    // Where a window wants to be does not limit its size.
    let placed_hints = WmSizeHints {
        position: Some((WmSizeHintsSpecification::ProgramSpecified, 5, 5)),
        ..Default::default()
    };
    set(placed, placed_hints);
    client.set_text(wrong, "WM_NORMAL_HINTS", "big");

    let mut session = Session::start(&display);
    let of_terminal = "\"min 80x24, base 4x4, step 8x16\"";
    for (id, value) in [
        (terminal, of_terminal),
        (fixed, "\"fixed 300x200\""),
        (placed, "?not_set"),
        (wrong, "?unreadable(not size hints)"),
    ] {
        assert_eq!(session.seen.value(id, FieldId::WmSizeHints), value);
    }
    set(placed, terminal_hints);
    session.until("new hints", |seen| {
        seen.value(placed, FieldId::WmSizeHints) == of_terminal
    });
}

#[test]
fn a_window_that_is_gone_before_it_is_read_leaves_a_trace() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let mut session = Session::start(&display);
    let id = display.client.open(&WindowSpec {
        title: "blink",
        ..Default::default()
    });
    display.client.destroy(id);
    session.until("the end", |seen| {
        seen.events
            .iter()
            .any(|event| event.kind == EventKind::Destroy)
    });
    let created = session
        .seen
        .events
        .iter()
        .find(|event| event.kind == EventKind::Create)
        .unwrap();
    let fact = |field| &created.facts[&field].fact;
    assert_eq!(
        fact(FieldId::WindowTitle),
        &Fact::Missing(Reason::SnapshotUnavailable)
    );
    // The creation event itself carries the geometry.
    assert_eq!(fact(FieldId::GeomWidth), &Fact::Known(Value::Int(400)));
    let kinds = session.seen.kinds(created.window.unwrap());
    // The server unmaps a window before it destroys it.
    use EventKind::*;
    assert_eq!(kinds, [Create, Map, Unmap, Destroy]);
}

#[test]
fn identity_comes_from_the_client_and_not_from_its_frame() {
    let Some(display) = TestDisplay::start_with_openbox() else {
        return;
    };
    let client = &display.client;
    let early = client.open(&WindowSpec {
        title: "early",
        class: Some(("early", "Early")),
        types: &["NORMAL"],
        ..Default::default()
    });
    client.wait_for("openbox to manage it", |c| c.parent(early) != c.root);
    let mut session = Session::start(&display);
    let late = client.open(&WindowSpec {
        title: "late",
        class: Some(("late", "Late")),
        types: &["NORMAL"],
        geometry: Some((200, 150, 320, 200)),
        ..Default::default()
    });
    session.until("both clients", |seen| {
        [early, late].iter().all(|&id| {
            seen.windows.keys().any(|key| key.xid == id)
                && seen.value(id, FieldId::WindowKind) == "client"
                && seen.value(id, FieldId::MapState) == "Viewable"
        })
    });
    for id in [early, late] {
        let Fact::Known(Value::Id(frame)) = *session.seen.fact(id, FieldId::WindowFrame) else {
            panic!("no frame");
        };
        assert_eq!(client.parent(frame), client.root);
        assert_eq!(session.seen.value(frame, FieldId::WindowKind), "frame");
        assert_eq!(session.seen.value(frame, FieldId::WmClass), "?not_set");
        assert!(session.seen.stacking.tree.contains(&frame));
        assert!(!session.seen.stacking.tree.contains(&id));
        assert!(session.seen.stacking.clients.contains(&id));
    }
    assert_eq!(
        session.seen.stacking.clients_source,
        "_NET_CLIENT_LIST_STACKING"
    );

    // Root coordinates, although the client only ever hears about its place in the frame.
    client.move_to(late, 333, 222);
    let at = |id: u32| {
        let place = client.conn.translate_coordinates(id, client.root, 0, 0);
        let place = place.unwrap().reply().unwrap();
        (place.dst_x.to_string(), place.dst_y.to_string())
    };
    session.until("the move", |seen| {
        let of = |field| seen.value(late, field);
        at(late).0.parse::<i32>().unwrap() >= 333
            && (of(FieldId::GeomX), of(FieldId::GeomY)) == at(late)
    });

    let focus = |seen: &Observed| {
        let mut events = seen.events.iter().rev();
        let event = events.find(|event| event.kind == EventKind::ActiveWindowChanged);
        event.and_then(|event| event.window).map(|key| key.xid)
    };
    session.until("the new window to be active", |seen| {
        focus(seen) == Some(late)
    });
    client.destroy(late);
    session.until("the first window to be active", |seen| {
        focus(seen) == Some(early) && !seen.windows.keys().any(|key| key.xid == late)
    });
}

/// Whatever happens while it is watching, the events must add up to what a fresh look finds.
fn events_add_up(display: TestDisplay) {
    let client = &display.client;
    let mut ids: Vec<u32> = (0..4)
        .map(|i| {
            client.open(&WindowSpec {
                title: &format!("w{i}"),
                ..Default::default()
            })
        })
        .collect();
    let name = display.name.clone();
    // Events pile up while the snapshot is being taken.
    let busy = std::thread::spawn(move || Session::attach(&name));
    // Small steps from a fixed sequence, so that a failure can be repeated.
    let mut seed = 0x2545_f491_u32;
    let mut random = |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    for step in 0..200 {
        let pick = random(ids.len() as u32) as usize;
        let id = ids[pick];
        match random(7) {
            0 => client.set_title(id, &format!("step {step}")),
            1 => client.resize(id, 100 + random(300), 100 + random(300)),
            2 => client.move_to(id, random(500) as i32, random(400) as i32),
            3 => {
                client.conn.unmap_window(id).unwrap().check().unwrap();
            }
            4 => {
                client.conn.map_window(id).unwrap().check().unwrap();
            }
            5 => {
                client.destroy(id);
                let title = format!("again {step}");
                client.create(&WindowSpec {
                    title: &title,
                    id: Some(id),
                    override_redirect: random(2) == 0,
                    ..Default::default()
                });
                client.conn.map_window(id).unwrap().check().unwrap();
            }
            _ => ids.push(client.create(&WindowSpec {
                title: "more",
                class: Some(("more", "More")),
                ..Default::default()
            })),
        }
    }
    let mut session = busy.join().unwrap();
    type View = BTreeMap<u32, BTreeMap<FieldId, Fact>>;
    let view = |seen: &Observed| -> View {
        seen.windows
            .iter()
            .map(|(key, facts)| {
                let facts = facts.iter().map(|(&field, o)| (field, o.fact.clone()));
                (key.xid, facts.collect())
            })
            .collect()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        session.until("quiet", |_| true);
        let fresh = Session::attach(&display.name).seen;
        let (kept, fresh_view) = (view(&session.seen), view(&fresh));
        if kept == fresh_view && session.seen.stacking == fresh.stacking {
            break;
        }
        if Instant::now() > deadline {
            pretty_assertions::assert_eq!(session.seen.stacking, fresh.stacking);
            pretty_assertions::assert_eq!(kept, fresh_view);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn events_add_up_to_the_state_without_a_window_manager() {
    if let Some(display) = TestDisplay::start() {
        events_add_up(display);
    }
}

#[test]
fn events_add_up_to_the_state_with_a_reparenting_window_manager() {
    if let Some(display) = TestDisplay::start_with_openbox() {
        events_add_up(display);
    }
}

#[test]
fn the_loop_delivers_while_idle_and_stops_when_told() {
    let Some(display) = TestDisplay::start() else {
        return;
    };
    let server = Arc::new(XServer::connect(Some(&display.name)).unwrap());
    let (collector, _) = Collector::start(server, 7);
    let (stop, stopped) = UnixStream::pair().unwrap();
    let (sender, batches) = channel();
    let thread = std::thread::spawn(move || {
        collector.run(stopped.as_fd(), |events| sender.send(events).is_ok())
    });
    let id = display.client.open(&WindowSpec::default());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let events = batches.recv_timeout(left).expect("no events arrived");
        let created = |event: &WindowEvent| {
            event.kind == EventKind::Create && event.window.is_some_and(|key| key.xid == id)
        };
        if events.iter().any(created) {
            break;
        }
    }
    drop(stop);
    assert_eq!(thread.join().unwrap(), Ok(()));
}
