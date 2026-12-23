//! A private X server for tests, and a client that opens windows with chosen
//! properties. Nothing here touches the display of whoever runs the tests.
#![allow(dead_code)]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use x11rb::COPY_DEPTH_FROM_PARENT;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub struct TestDisplay {
    pub name: String,
    pub client: TestClient,
    children: Vec<Child>,
}

impl TestDisplay {
    /// Start Xvfb without a window manager. `None` (after a note on stderr) when
    /// Xvfb is not installed, unless `WMINSPECT_REQUIRE_X` is set.
    pub fn start() -> Option<Self> {
        Self::launch(None)
    }

    /// Start Xvfb with openbox, which reparents clients into decoration frames.
    pub fn start_with_openbox() -> Option<Self> {
        Self::launch(Some("openbox"))
    }

    fn launch(wm: Option<&str>) -> Option<Self> {
        if !cfg!(feature = "x11") {
            return None;
        }
        for program in ["Xvfb"].into_iter().chain(wm) {
            let found = std::env::split_paths(&std::env::var_os("PATH")?)
                .any(|dir| dir.join(program).is_file());
            if !found {
                assert!(
                    std::env::var_os("WMINSPECT_REQUIRE_X").is_none(),
                    "{program} is required but not installed"
                );
                eprintln!("skipped: {program} is not installed");
                return None;
            }
        }

        // -terminate: the server goes away with its last client, so a killed test
        // run leaves nothing behind.
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1280x800x24"])
            .args(["-nolisten", "tcp", "-terminate"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("cannot start Xvfb");
        let mut line = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut line)
            .expect("Xvfb did not report its display");
        let name = format!(":{}", line.trim());

        let client = TestClient::connect(&name);
        let mut children = vec![server];
        if let Some(wm) = wm {
            children.push(
                Command::new(wm)
                    .env("DISPLAY", &name)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("cannot start the window manager"),
            );
            client.wait_for("the window manager", |c| {
                c.has_property(c.root, "_NET_CLIENT_LIST")
            });
        }
        Some(Self {
            name,
            client,
            children,
        })
    }

    pub fn wminspect(&self) -> assert_cmd::Command {
        let mut cmd = assert_cmd::Command::new(env!("CARGO_BIN_EXE_wminspect"));
        cmd.env("DISPLAY", &self.name);
        cmd
    }

    pub fn monitor(&self, args: &[&str]) -> Monitor {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_wminspect"));
        cmd.env("DISPLAY", &self.name).args(args);
        Monitor::spawn(cmd)
    }

    /// Stop the window manager (or the server when there is none).
    pub fn stop_last(&mut self) {
        if let Some(mut child) = self.children.pop() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for TestDisplay {
    fn drop(&mut self) {
        while !self.children.is_empty() {
            self.stop_last();
        }
    }
}

/// A running wminspect whose output is read with a deadline and which never outlives
/// the test.
pub struct Monitor {
    child: Child,
    lines: Option<Receiver<String>>,
}

impl Monitor {
    pub fn spawn(mut cmd: Command) -> Self {
        let mut child = cmd.stdout(Stdio::piped()).spawn().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = channel();
        // Ends, closing the pipe, at the first line nobody receives any more.
        std::thread::spawn(move || {
            for line in stdout.lines() {
                if line
                    .map(|line| sender.send(line))
                    .is_ok_and(|sent| sent.is_ok())
                {
                    continue;
                }
                break;
            }
        });
        Self {
            child,
            lines: Some(lines),
        }
    }

    /// Read up to and including the first line that satisfies `found`.
    pub fn read_until(&self, what: &str, found: impl Fn(&str) -> bool) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.as_ref().unwrap().recv_timeout(left) {
                Ok(line) => {
                    let done = found(&line);
                    seen.push(line);
                    if done {
                        return seen;
                    }
                }
                Err(err) => panic!("no {what} ({err}) in: {seen:#?}"),
            }
        }
    }

    /// End it the way a user does, with Ctrl-C. Returns the rest of its output.
    pub fn interrupt(mut self) -> (ExitStatus, Vec<String>) {
        let pid = self.child.id().to_string();
        let sent = Command::new("kill").args(["-INT", &pid]).status().unwrap();
        assert!(sent.success());
        let deadline = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "still running after Ctrl-C");
            std::thread::sleep(Duration::from_millis(10));
        };
        let rest = self.lines.take().unwrap().iter().collect();
        (status, rest)
    }

    /// Stop reading and wait for the process to notice, poking it with `nudge`.
    pub fn close_output(mut self, nudge: impl Fn()) -> ExitStatus {
        self.lines = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            nudge();
            std::thread::sleep(Duration::from_millis(20));
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "still running without a reader");
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct TestClient {
    pub conn: RustConnection,
    pub root: u32,
}

/// What to open. Unset fields leave the property out entirely.
#[derive(Default, Clone)]
pub struct WindowSpec<'a> {
    pub title: &'a str,
    /// (instance, class)
    pub class: Option<(&'a str, &'a str)>,
    /// Suffixes of `_NET_WM_WINDOW_TYPE_*`, for example `DIALOG`.
    pub types: &'a [&'a str],
    pub override_redirect: bool,
    pub geometry: Option<(i16, i16, u16, u16)>,
    pub transient_for: Option<u32>,
    pub gtk_id: Option<&'a str>,
    pub kde_file: Option<&'a str>,
    pub unmapped: bool,
    pub input_only: bool,
    /// Use this id again, as a client may after destroying a window.
    pub id: Option<u32>,
}

impl TestClient {
    pub fn connect(display: &str) -> Self {
        let (conn, screen) = RustConnection::connect(Some(display)).expect("cannot connect");
        let root = conn.setup().roots[screen].root;
        Self { conn, root }
    }

    pub fn atom(&self, name: &str) -> u32 {
        self.conn
            .intern_atom(false, name.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    }

    pub fn has_property(&self, window: u32, name: &str) -> bool {
        let atom = self.atom(name);
        self.conn
            .get_property(false, window, atom, AtomEnum::ANY, 0, 1)
            .unwrap()
            .reply()
            .is_ok_and(|reply| reply.type_ != x11rb::NONE)
    }

    pub fn wait_for(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn set_text(&self, window: u32, property: &str, text: &str) {
        self.conn
            .change_property8(
                PropMode::REPLACE,
                window,
                self.atom(property),
                self.atom("UTF8_STRING"),
                text.as_bytes(),
            )
            .unwrap()
            .check()
            .unwrap();
    }

    pub fn set_title(&self, window: u32, title: &str) {
        self.set_text(window, "_NET_WM_NAME", title);
    }

    pub fn open(&self, spec: &WindowSpec) -> u32 {
        let id = self.create(spec);
        if !spec.unmapped {
            self.map(id);
        }
        id
    }

    pub fn create(&self, spec: &WindowSpec) -> u32 {
        let id = spec.id.unwrap_or_else(|| self.conn.generate_id().unwrap());
        let (x, y, width, height) = spec.geometry.unwrap_or((50, 60, 400, 300));
        self.conn
            .create_window(
                COPY_DEPTH_FROM_PARENT,
                id,
                self.root,
                x,
                y,
                width,
                height,
                0,
                match spec.input_only {
                    true => WindowClass::INPUT_ONLY,
                    false => WindowClass::INPUT_OUTPUT,
                },
                0,
                &CreateWindowAux::new()
                    .override_redirect(u32::from(spec.override_redirect))
                    .event_mask(EventMask::STRUCTURE_NOTIFY),
            )
            .unwrap()
            .check()
            .unwrap();
        if !spec.title.is_empty() {
            self.set_title(id, spec.title);
        }
        if let Some((instance, class)) = spec.class {
            self.conn
                .change_property8(
                    PropMode::REPLACE,
                    id,
                    AtomEnum::WM_CLASS,
                    AtomEnum::STRING,
                    format!("{instance}\0{class}\0").as_bytes(),
                )
                .unwrap();
        }
        if !spec.types.is_empty() {
            let atoms: Vec<u32> = spec
                .types
                .iter()
                .map(|name| self.atom(&format!("_NET_WM_WINDOW_TYPE_{name}")))
                .collect();
            self.conn
                .change_property32(
                    PropMode::REPLACE,
                    id,
                    self.atom("_NET_WM_WINDOW_TYPE"),
                    AtomEnum::ATOM,
                    &atoms,
                )
                .unwrap();
        }
        if let Some(parent) = spec.transient_for {
            self.conn
                .change_property32(
                    PropMode::REPLACE,
                    id,
                    AtomEnum::WM_TRANSIENT_FOR,
                    AtomEnum::WINDOW,
                    &[parent],
                )
                .unwrap();
        }
        if let Some(gtk_id) = spec.gtk_id {
            self.set_text(id, "_GTK_APPLICATION_ID", gtk_id);
        }
        if let Some(kde_file) = spec.kde_file {
            self.set_text(id, "_KDE_NET_WM_DESKTOP_FILE", kde_file);
        }
        self.conn.flush().unwrap();
        id
    }

    pub fn map(&self, window: u32) {
        self.wait_for("the window to become viewable", |c| {
            // Asked again every time: a window manager that is still starting can sit on
            // the first request until something else arrives.
            c.conn.map_window(window).unwrap().check().unwrap();
            c.conn
                .get_window_attributes(window)
                .unwrap()
                .reply()
                .is_ok_and(|reply| reply.map_state == MapState::VIEWABLE)
        });
    }

    pub fn resize(&self, window: u32, width: u32, height: u32) {
        self.conn
            .configure_window(
                window,
                &ConfigureWindowAux::new().width(width).height(height),
            )
            .unwrap()
            .check()
            .unwrap();
    }

    pub fn move_to(&self, window: u32, x: i32, y: i32) {
        self.conn
            .configure_window(window, &ConfigureWindowAux::new().x(x).y(y))
            .unwrap()
            .check()
            .unwrap();
    }

    pub fn destroy(&self, window: u32) {
        self.conn.destroy_window(window).unwrap().check().unwrap();
    }

    pub fn parent(&self, window: u32) -> u32 {
        self.conn
            .query_tree(window)
            .unwrap()
            .reply()
            .unwrap()
            .parent
    }
}
