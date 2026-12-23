//! X11 access: one connection, the requests wminspect needs, and the v1 view.
//!
//! wminspect only observes. It selects the non-exclusive event masks and never
//! asks for `SubstructureRedirect`, which belongs to the window manager.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use x11rb::connection::Connection as _;
use x11rb::cookie::Cookie;
use x11rb::errors::ConnectionError;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    self, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, GetGeometryReply,
    GetPropertyReply, GetWindowAttributesReply,
};
use x11rb::rust_connection::RustConnection;

use crate::core::colorized_output::ColorizedFormatter;
use crate::core::error::{WmError, WmResult};
use crate::core::output::emit;
use crate::core::state::{StateRef, create_state_ref};
use crate::core::types::{
    Attributes, Condition, Geometry, MapState, Window as CoreWindow, WindowId, WindowListView,
};
use crate::dsl::Filter;
use crate::{wm_info, wm_trace};

x11rb::atom_manager! {
    /// Every atom wminspect reads, interned once per connection.
    pub Atoms: AtomsCookie {
        UTF8_STRING,
        WM_STATE,
        _NET_SUPPORTING_WM_CHECK,
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_USER_TIME,
        _NET_WM_USER_TIME_WINDOW,
        _NET_WM_WINDOW_TYPE,
        _GTK_APPLICATION_ID,
        _KDE_NET_WM_DESKTOP_FILE,
    }
}

type PropertyCookie<'a> = Cookie<'a, RustConnection, GetPropertyReply>;

/// How deep below a root child a client may sit. Reparenting window managers
/// use one or two levels (KWin: frame, wrapper, client).
const MAX_FRAME_DEPTH: usize = 6;

/// Longest property wminspect reads, in 32-bit units (64 KiB).
const MAX_PROPERTY_LEN: u32 = 16 * 1024;

fn geometry_from_components(
    relative_x: i16,
    relative_y: i16,
    width: u16,
    height: u16,
    absolute_position: Option<(i16, i16)>,
) -> Geometry {
    let (x, y) = absolute_position.unwrap_or((relative_x, relative_y));

    Geometry {
        x,
        y,
        width,
        height,
    }
}

/// A connection to the X server plus everything resolved once at startup.
pub struct XServer {
    pub conn: RustConnection,
    pub root: u32,
    pub atoms: Atoms,
    atom_names: std::sync::Mutex<HashMap<u32, String>>,
}

impl XServer {
    pub fn connect(display: Option<&str>) -> WmResult<Self> {
        let (conn, screen) = RustConnection::connect(display).map_err(|err| {
            let name = display
                .map(str::to_string)
                .or_else(|| std::env::var("DISPLAY").ok())
                .unwrap_or_else(|| "(DISPLAY is not set)".to_string());
            WmError::X11Connection(format!("{name}: {err}"))
        })?;
        let root = conn
            .setup()
            .roots
            .get(screen)
            .ok_or_else(|| WmError::X11Connection(format!("the server has no screen {screen}")))?
            .root;
        let atoms = Atoms::new(&conn)
            .map_err(|err| WmError::X11Request(err.to_string()))?
            .reply()
            .map_err(|err| WmError::X11Request(err.to_string()))?;
        Ok(Self {
            conn,
            root,
            atoms,
            atom_names: Default::default(),
        })
    }

    /// Select `mask` on a window for this connection only.
    pub fn select(&self, window: u32, mask: EventMask) -> bool {
        self.conn
            .change_window_attributes(window, &ChangeWindowAttributesAux::new().event_mask(mask))
            .ok()
            .and_then(|cookie| cookie.check().ok())
            .is_some()
    }

    /// Direct children of `window`, bottom to top.
    pub fn children(&self, window: u32) -> Option<Vec<u32>> {
        let reply = self.conn.query_tree(window).ok()?.reply().ok()?;
        Some(reply.children)
    }

    /// Ask for a property without waiting for the answer.
    pub fn request_property(
        &self,
        window: u32,
        property: u32,
    ) -> Result<PropertyCookie<'_>, ConnectionError> {
        self.conn.get_property(
            false,
            window,
            property,
            xproto::AtomEnum::ANY,
            0,
            MAX_PROPERTY_LEN,
        )
    }

    pub fn property(&self, window: u32, property: u32) -> Option<GetPropertyReply> {
        self.request_property(window, property)
            .ok()?
            .reply()
            .ok()
            .filter(|reply| reply.type_ != x11rb::NONE)
    }

    pub fn property_u32s(&self, window: u32, property: u32) -> Option<Vec<u32>> {
        Some(self.property(window, property)?.value32()?.collect())
    }

    /// Text of a string property, whichever of the usual encodings it is in.
    pub fn decode_text(&self, reply: &GetPropertyReply) -> Option<String> {
        if reply.format != 8 {
            return None;
        }
        let bytes = reply.value.strip_suffix(b"\0").unwrap_or(&reply.value);
        if reply.type_ == u32::from(xproto::AtomEnum::STRING) {
            // STRING is Latin-1, but many clients put UTF-8 there: prefer it when valid.
            return Some(match std::str::from_utf8(bytes) {
                Ok(text) => text.to_string(),
                Err(_) => bytes.iter().map(|&byte| byte as char).collect(),
            });
        }
        if reply.type_ == self.atoms.UTF8_STRING {
            return Some(String::from_utf8_lossy(bytes).into_owned());
        }
        Some(decode_compound_text(bytes))
    }

    /// The instance and class of a `WM_CLASS` property: exactly two strings, each ended by
    /// a NUL, which some clients leave out after the second. The error says what was there
    /// instead.
    pub fn decode_class(&self, reply: &GetPropertyReply) -> Result<(String, String), String> {
        if reply.format != 8 {
            return Err("not a text property".to_string());
        }
        let parts: Vec<&[u8]> = reply.value.split(|&byte| byte == 0).collect();
        let decode = |bytes: &[u8]| match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) => bytes.iter().map(|&byte| byte as char).collect(),
        };
        match parts.as_slice() {
            [instance, class, b""] | [instance, class @ [_, ..]] => {
                Ok((decode(instance), decode(class)))
            }
            _ => Err(format!("{:?}", String::from_utf8_lossy(&reply.value))),
        }
    }

    /// Names of the atoms in a property, without `prefix` where they have it.
    pub fn atom_names(&self, reply: &GetPropertyReply, prefix: &str) -> Vec<String> {
        reply
            .value32()
            .into_iter()
            .flatten()
            .filter_map(|atom| self.atom_name(atom))
            .map(|name| {
                name.strip_prefix(prefix)
                    .map(str::to_string)
                    .unwrap_or(name)
            })
            .collect()
    }

    pub fn text(&self, window: u32, property: u32) -> Option<String> {
        let reply = self.property(window, property)?;
        self.decode_text(&reply)
    }

    /// `_NET_WM_NAME`, falling back to `WM_NAME`, with the property that supplied it.
    pub fn window_title(&self, window: u32) -> Option<(String, &'static str)> {
        if let Some(title) = self.text(window, self.atoms._NET_WM_NAME) {
            return Some((title, "_NET_WM_NAME"));
        }
        let title = self.text(window, xproto::AtomEnum::WM_NAME.into())?;
        Some((title, "WM_NAME"))
    }

    pub fn atom_name(&self, atom: u32) -> Option<String> {
        if let Some(name) = self.atom_names.lock().unwrap().get(&atom) {
            return Some(name.clone());
        }
        let reply = self.conn.get_atom_name(atom).ok()?.reply().ok()?;
        let name = String::from_utf8_lossy(&reply.name).into_owned();
        self.atom_names.lock().unwrap().insert(atom, name.clone());
        Some(name)
    }

    pub fn atom_list(&self, window: u32, property: u32) -> Option<Vec<String>> {
        let atoms = self.property_u32s(window, property)?;
        Some(
            atoms
                .into_iter()
                .filter_map(|atom| self.atom_name(atom))
                .collect(),
        )
    }

    /// The root child that contains `window`: the window itself when it is not
    /// reparented, its decoration frame otherwise.
    pub fn top_level(&self, window: u32) -> Option<u32> {
        let mut current = window;
        for _ in 0..=MAX_FRAME_DEPTH {
            let parent = self.conn.query_tree(current).ok()?.reply().ok()?.parent;
            if parent == self.root {
                return Some(current);
            }
            if parent == x11rb::NONE {
                return None;
            }
            current = parent;
        }
        None
    }

    /// Managed client windows and where the list came from. EWMH window managers
    /// publish `_NET_CLIENT_LIST`; without one, ICCCM `WM_STATE` marks clients.
    pub fn clients(&self) -> (Vec<u32>, ClientSource) {
        if let Some(clients) = self.property_u32s(self.root, self.atoms._NET_CLIENT_LIST) {
            return (clients, ClientSource::Ewmh);
        }
        let mut clients = Vec::new();
        for child in self.children(self.root).unwrap_or_default() {
            if let Some(client) = self.find_client_below(child, MAX_FRAME_DEPTH) {
                clients.push(client);
            }
        }
        (clients, ClientSource::WmState)
    }

    fn find_client_below(&self, window: u32, depth: usize) -> Option<u32> {
        if self.property(window, self.atoms.WM_STATE).is_some() {
            return Some(window);
        }
        if depth == 0 {
            return None;
        }
        self.children(window)?
            .into_iter()
            .find_map(|child| self.find_client_below(child, depth - 1))
    }

    /// Geometry in root coordinates and the attributes v1 rules look at.
    pub fn geometry_and_attributes(&self, window: u32) -> Option<(Geometry, Attributes)> {
        let attributes = self.conn.get_window_attributes(window).ok()?;
        let geometry = self.conn.get_geometry(window).ok()?;
        let translated = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)
            .ok()?;

        let attributes = attributes.reply();
        let geometry = geometry.reply();
        let translated = translated.reply();
        let (attributes, geometry) = (attributes.ok()?, geometry.ok()?);

        let absolute = translated
            .ok()
            .filter(|reply| reply.same_screen)
            .map(|reply| (reply.dst_x, reply.dst_y));
        Some((
            map_geometry(&geometry, absolute),
            map_attributes(&attributes),
        ))
    }

    /// The v1 window record. `None` when the window is gone.
    pub fn window(&self, id: u32) -> Option<CoreWindow> {
        let (geom, attrs) = self.geometry_and_attributes(id)?;
        Some(CoreWindow {
            id,
            name: self
                .window_title(id)
                .map(|(title, _)| title)
                .unwrap_or_default(),
            attrs,
            geom,
            valid: true,
        })
    }
}

/// Where the list of managed clients came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientSource {
    Ewmh,
    WmState,
}

/// COMPOUND_TEXT the way Xlib writes it today: Latin-1 with stretches of UTF-8 between
/// `ESC % G` and `ESC % @`. The older switches to national character sets are left as
/// they are.
fn decode_compound_text(bytes: &[u8]) -> String {
    const BEGIN: &[u8] = b"\x1b%G";
    const END: &[u8] = b"\x1b%@";
    let find = |bytes: &[u8], mark: &[u8]| bytes.windows(mark.len()).position(|w| w == mark);
    let plain = |bytes: &[u8]| match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&byte| byte as char).collect(),
    };
    let mut text = String::new();
    let mut rest = bytes;
    while let Some(begin) = find(rest, BEGIN) {
        text += &plain(&rest[..begin]);
        rest = &rest[begin + BEGIN.len()..];
        let end = find(rest, END).unwrap_or(rest.len());
        text += &String::from_utf8_lossy(&rest[..end]);
        rest = rest.get(end + END.len()..).unwrap_or_default();
    }
    text + &plain(rest)
}

fn map_attributes(attrs: &GetWindowAttributesReply) -> Attributes {
    Attributes {
        override_redirect: attrs.override_redirect,
        map_state: match attrs.map_state {
            xproto::MapState::UNMAPPED => MapState::Unmapped,
            xproto::MapState::UNVIEWABLE => MapState::Unviewable,
            _ => MapState::Viewable,
        },
    }
}

fn map_geometry(geom: &GetGeometryReply, absolute_position: Option<(i16, i16)>) -> Geometry {
    geometry_from_components(geom.x, geom.y, geom.width, geom.height, absolute_position)
}

/// Window types that `--no-special` leaves out.
const SPECIAL_TYPES: [&str; 6] = [
    "_NET_WM_WINDOW_TYPE_DOCK",
    "_NET_WM_WINDOW_TYPE_PANEL",
    "_NET_WM_WINDOW_TYPE_DESKTOP",
    "_NET_WM_WINDOW_TYPE_SPLASH",
    "_NET_WM_WINDOW_TYPE_TOOLBAR",
    "_NET_WM_WINDOW_TYPE_MENU",
];

/// Types of ordinary windows. A window that declares one is taken at its word.
const ORDINARY_TYPES: [&str; 3] = [
    "_NET_WM_WINDOW_TYPE_NORMAL",
    "_NET_WM_WINDOW_TYPE_DIALOG",
    "_NET_WM_WINDOW_TYPE_UTILITY",
];

/// Detect special windows (docks, panels, tooltips, etc.) from the declared types, and
/// from size and title when the window declares none.
fn is_special_window(window: &CoreWindow, types: &[String]) -> bool {
    // Override-redirect windows are typically special (tooltips, popups, etc.)
    if window.attrs.override_redirect {
        return true;
    }

    // Very small windows are often special (1x1 tracking windows, etc.)
    if window.geom.width <= 1 || window.geom.height <= 1 {
        return true;
    }

    let declares = |known: &[&str]| types.iter().any(|name| known.contains(&name.as_str()));
    if declares(&SPECIAL_TYPES) {
        return true;
    }
    // An editor showing docker-compose.yml is not a dock.
    if declares(&ORDINARY_TYPES) {
        return false;
    }

    // Windows with certain name patterns are often special
    let name_lower = window.name.to_lowercase();
    name_lower.contains("dock")
        || name_lower.contains("panel")
        || name_lower.contains("toolbar")
        || name_lower.contains("desktop")
        || name_lower.contains("notification")
        || name_lower.starts_with("xfce4-")
        || name_lower.starts_with("gnome-")
}

/// Does a window pass the command-line conditions? `types` supplies the declared
/// `_NET_WM_WINDOW_TYPE` list and is only asked when `--no-special` needs it.
fn passes_conditions(
    options: &[Condition],
    window: &CoreWindow,
    types: impl FnOnce() -> Vec<String>,
) -> bool {
    let has = |condition: Condition| options.contains(&condition);

    if has(Condition::MappedOnly) && window.attrs.map_state != MapState::Viewable {
        return false;
    }
    if has(Condition::OmitHidden) && window.attrs.map_state == MapState::Unviewable {
        return false;
    }
    if window.attrs.override_redirect
        && (has(Condition::ClientsOnly) || has(Condition::NoOverrideRedirect))
    {
        return false;
    }
    if has(Condition::NoSpecial) && is_special_window(window, &types()) {
        return false;
    }

    true
}

/// The v1 view: every root child (or every client with `-C`), filtered by
/// command-line conditions and v1 rules.
pub struct Context {
    x: Arc<XServer>,
    state: StateRef,
    formatter: ColorizedFormatter,
    /// Windows whose properties are watched; `None` outside monitor mode.
    watched: RefCell<Option<HashSet<WindowId>>>,
}

impl Context {
    pub fn new(x: Arc<XServer>, filter: Filter, formatter: ColorizedFormatter) -> Self {
        Context {
            x,
            state: create_state_ref(filter),
            formatter,
            watched: RefCell::new(None),
        }
    }

    pub fn state(&self) -> &StateRef {
        &self.state
    }

    pub fn add_option(&mut self, condition: Condition) {
        self.state.add_option(condition);
    }

    fn passes(&self, window: &CoreWindow) -> bool {
        passes_conditions(&self.state.read_options(), window, || {
            self.x
                .atom_list(window.id, self.x.atoms._NET_WM_WINDOW_TYPE)
                .unwrap_or_default()
        })
    }

    /// Take a new snapshot and return the windows that changed since the last one.
    pub fn refresh_windows(&self) -> WindowListView {
        wm_info!("Refreshing windows...");

        let Some(mut ids) = self.x.children(self.x.root) else {
            wm_trace!("Failed to query window tree");
            return WindowListView::new();
        };
        if self.state.has_option(&Condition::ClientsOnly) {
            // Show clients in the window manager's order; frames are of no interest.
            ids = self.x.clients().0;
        }
        // The root's property mask covers the root only; titles need one per window,
        // selected before the title is read so that no change falls in between.
        if let Some(watched) = self.watched.borrow_mut().as_mut() {
            watched.retain(|id| ids.contains(id));
            for &id in &ids {
                if watched.insert(id) {
                    self.x.select(id, EventMask::PROPERTY_CHANGE);
                }
            }
        }
        let windows: Vec<CoreWindow> = ids.iter().filter_map(|&id| self.x.window(id)).collect();

        let mut layout = self.state.write_layout();
        let changed = layout.replace_windows(windows);
        layout.retain_pins(|id| ids.contains(&id) || self.x.window(id).is_some());

        let filter = self.state.read_filter();
        let (mut view, mut pins) = (Vec::new(), WindowListView::new());
        for id in &layout.stack_view {
            let window = &layout.windows[id];
            if self.passes(window) && filter.apply_to(window) {
                view.push(*id);
                if filter.pins(window) {
                    pins.insert(*id);
                }
            }
        }
        layout.filtered_view = view;
        layout.rule_pins = pins;

        wm_info!(
            "Refreshed {} windows, {} passed filter",
            layout.window_count(),
            layout.filtered_view.len()
        );
        changed
    }

    /// Print the view. Pinned windows come first in a section of their own.
    pub fn dump_windows(&self, changes: Option<WindowListView>) {
        let layout = self.state.read_layout();
        let show_diff = self.state.has_option(&Condition::ShowDiff);

        let entry = |i: usize, id: &WindowId| {
            let w = &layout.windows[id];
            let is_diff = show_diff && changes.as_ref().is_some_and(|c| c.contains(id));
            self.formatter.format_window_entry(
                i,
                w.id,
                &w.name,
                &w.geom.to_string(),
                &w.attrs.to_string(),
                is_diff,
            )
        };

        let pinned: Vec<_> = layout
            .filtered_view
            .iter()
            .enumerate()
            .filter(|(_, id)| layout.is_window_pinned(**id))
            .collect();
        if !pinned.is_empty() {
            emit(
                self.formatter
                    .format_header(&format!("Pinned ({})", pinned.len())),
            );
            for (i, id) in pinned {
                emit(entry(i, id));
            }
            emit(
                self.formatter
                    .format_header(&format!("Windows ({})", layout.filtered_view.len())),
            );
        }
        for (i, id) in layout.filtered_view.iter().enumerate() {
            emit(entry(i, id));
        }
    }
}

/// One line about an event the monitor reacts to; `None` for the rest.
fn describe_event(event: &Event) -> Option<String> {
    Some(match event {
        Event::ConfigureNotify(e) => format!(
            "Window configured: 0x{:x} {}x{}+{}+{}",
            e.window, e.width, e.height, e.x, e.y
        ),
        Event::MapNotify(e) => format!("Window mapped: 0x{:x}", e.window),
        Event::UnmapNotify(e) => format!("Window unmapped: 0x{:x}", e.window),
        Event::CreateNotify(e) => format!("Window created: 0x{:x}", e.window),
        Event::DestroyNotify(e) => format!("Window destroyed: 0x{:x}", e.window),
        Event::PropertyNotify(e) => format!("Window property changed: 0x{:x}", e.window),
        _ => return None,
    })
}

/// Does this event change anything the v1 view shows? Clients update properties such as
/// `_NET_WM_USER_TIME` on every key press; only their titles matter here.
fn is_relevant(x: &XServer, event: &Event) -> bool {
    match event {
        Event::PropertyNotify(e) if e.window != x.root => {
            e.atom == x.atoms._NET_WM_NAME || e.atom == u32::from(xproto::AtomEnum::WM_NAME)
        }
        _ => true,
    }
}

pub fn monitor(ctx: &Context) {
    wm_info!("Starting monitor mode...");
    let show_sequence = ctx.state.has_option(&Condition::ShowSequenceNumbers);
    let run_once = std::env::var_os("WMINSPECT_MONITOR_ONCE").is_some();
    let mut event_count = 0u32;

    // Select first, read second: whatever changes in between arrives as an event.
    if !run_once {
        let event_mask = EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE
            | EventMask::SUBSTRUCTURE_NOTIFY;
        if !ctx.x.select(ctx.x.root, event_mask) {
            eprintln!("cannot watch the root window for events");
            return;
        }
        ctx.watched.replace(Some(HashSet::new()));
    }
    if show_sequence {
        emit(format!("Event #{event_count}: Initial window state"));
    }
    ctx.refresh_windows();
    ctx.dump_windows(None);
    if run_once {
        wm_info!("Monitor mode single-shot run completed");
        return;
    }

    wm_info!("Monitor mode active - watching for window events...");

    loop {
        let first = match ctx.x.conn.wait_for_event() {
            Ok(event) => event,
            Err(err) => {
                eprintln!("X11 connection lost: {err}");
                break;
            }
        };
        // One refresh covers every event that is already here.
        let mut relevant = false;
        let mut next = Some(first);
        while let Some(event) = next {
            if let Some(description) =
                describe_event(&event).filter(|_| is_relevant(&ctx.x, &event))
            {
                relevant = true;
                event_count += 1;
                wm_trace!("event received: {}", description);
                if show_sequence {
                    emit(format!("Event #{event_count}: {description}"));
                }
            }
            next = ctx.x.conn.poll_for_event().ok().flatten();
        }
        if relevant {
            let changed = ctx.refresh_windows();
            ctx.dump_windows(Some(changed));
        }
    }
    wm_info!("Monitor mode ended");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exercises the real condition logic with a window that declares no type.
    struct TestContext {
        state: StateRef,
    }

    impl TestContext {
        fn new() -> Self {
            Self {
                state: create_state_ref(Filter::new()),
            }
        }

        fn add_condition(&self, condition: Condition) {
            self.state.add_option(condition);
        }

        fn check(&self, window: &CoreWindow) -> bool {
            passes_conditions(&self.state.read_options(), window, Vec::new)
        }
    }

    fn create_test_window(
        name: &str,
        map_state: MapState,
        override_redirect: bool,
        width: u16,
        height: u16,
    ) -> CoreWindow {
        CoreWindow {
            id: 1,
            name: name.to_string(),
            attrs: Attributes {
                map_state,
                override_redirect,
            },
            geom: Geometry {
                x: 0,
                y: 0,
                width,
                height,
            },
            valid: true,
        }
    }

    #[test]
    fn test_geometry_prefers_absolute_position() {
        let geometry = geometry_from_components(0, 0, 400, 300, Some((120, 240)));

        assert_eq!(geometry.x, 120);
        assert_eq!(geometry.y, 240);
        assert_eq!(geometry.width, 400);
        assert_eq!(geometry.height, 300);
    }

    #[test]
    fn test_geometry_falls_back_to_relative_position() {
        let geometry = geometry_from_components(16, 32, 400, 300, None);

        assert_eq!(geometry.x, 16);
        assert_eq!(geometry.y, 32);
        assert_eq!(geometry.width, 400);
        assert_eq!(geometry.height, 300);
    }

    #[test]
    fn test_mapped_only_condition() {
        let ctx = TestContext::new();

        // Add MappedOnly condition
        ctx.add_condition(Condition::MappedOnly);

        // Test mapped window - should be included
        let mapped_window = create_test_window("test", MapState::Viewable, false, 100, 100);
        assert!(ctx.check(&mapped_window));

        // Test unmapped window - should be excluded
        let unmapped_window = create_test_window("test", MapState::Unmapped, false, 100, 100);
        assert!(!ctx.check(&unmapped_window));
    }

    #[test]
    fn test_omit_hidden_condition() {
        let ctx = TestContext::new();

        // Add OmitHidden condition
        ctx.add_condition(Condition::OmitHidden);

        // Test viewable window - should be included
        let viewable_window = create_test_window("test", MapState::Viewable, false, 100, 100);
        assert!(ctx.check(&viewable_window));

        // Test unviewable (hidden) window - should be excluded
        let hidden_window = create_test_window("test", MapState::Unviewable, false, 100, 100);
        assert!(!ctx.check(&hidden_window));
    }

    #[test]
    fn test_clients_only_condition() {
        let ctx = TestContext::new();

        // Add ClientsOnly condition
        ctx.add_condition(Condition::ClientsOnly);

        // Test client window (not override-redirect) - should be included
        let client_window = create_test_window("test", MapState::Viewable, false, 100, 100);
        assert!(ctx.check(&client_window));

        // Test override-redirect window - should be excluded
        let popup_window = create_test_window("test", MapState::Viewable, true, 100, 100);
        assert!(!ctx.check(&popup_window));
    }

    #[test]
    fn test_no_special_condition() {
        let ctx = TestContext::new();

        // Add NoSpecial condition
        ctx.add_condition(Condition::NoSpecial);

        // Test normal window - should be included
        let normal_window = create_test_window("firefox", MapState::Viewable, false, 800, 600);
        assert!(ctx.check(&normal_window));

        // Test dock window - should be excluded
        let dock_window = create_test_window("xfce4-panel", MapState::Viewable, false, 800, 30);
        assert!(!ctx.check(&dock_window));

        // Test override-redirect window - should be excluded
        let or_window = create_test_window("tooltip", MapState::Viewable, true, 100, 50);
        assert!(!ctx.check(&or_window));

        // Test tiny window - should be excluded
        let tiny_window = create_test_window("tracking", MapState::Viewable, false, 1, 1);
        assert!(!ctx.check(&tiny_window));
    }

    #[test]
    fn test_special_window_detection() {
        // Test various special window patterns
        let test_cases = vec![
            ("xfce4-panel", MapState::Viewable, false, 800, 30, true), // XFCE panel
            ("gnome-shell", MapState::Viewable, false, 1920, 1080, true), // GNOME shell
            ("dock", MapState::Viewable, false, 60, 800, true),        // Dock
            ("Desktop", MapState::Viewable, false, 1920, 1080, true),  // Desktop
            ("notification", MapState::Viewable, false, 300, 100, true), // Notification
            ("tooltip", MapState::Viewable, true, 100, 50, true),      // Override-redirect
            ("tracking", MapState::Viewable, false, 1, 1, true),       // Tiny window
            ("firefox", MapState::Viewable, false, 800, 600, false),   // Normal window
            ("text-editor", MapState::Viewable, false, 600, 400, false), // Normal window
        ];

        for (name, map_state, or, width, height, should_be_special) in test_cases {
            let window = create_test_window(name, map_state, or, width, height);
            let is_special = is_special_window(&window, &[]);
            assert_eq!(
                is_special, should_be_special,
                "Window '{}' special detection failed: expected {}, got {}",
                name, should_be_special, is_special
            );
        }
    }

    #[test]
    fn test_declared_type_beats_the_title() {
        let types = |name: &str| vec![format!("_NET_WM_WINDOW_TYPE_{name}")];
        let editor = create_test_window(
            "docker-compose.yml — wminspect",
            MapState::Viewable,
            false,
            800,
            600,
        );
        assert!(is_special_window(&editor, &[]));
        assert!(!is_special_window(&editor, &types("NORMAL")));

        let plain = create_test_window("plank", MapState::Viewable, false, 800, 60);
        assert!(!is_special_window(&plain, &[]));
        assert!(is_special_window(&plain, &types("DOCK")));
    }

    #[test]
    fn test_multiple_conditions() {
        let ctx = TestContext::new();

        // Add multiple conditions
        ctx.add_condition(Condition::MappedOnly);
        ctx.add_condition(Condition::ClientsOnly);

        // Test window that meets both conditions - should be included
        let good_window = create_test_window("firefox", MapState::Viewable, false, 800, 600);
        assert!(ctx.check(&good_window));

        // Test unmapped client window - should be excluded (fails MappedOnly)
        let unmapped_window = create_test_window("firefox", MapState::Unmapped, false, 800, 600);
        assert!(!ctx.check(&unmapped_window));

        // Test mapped override-redirect window - should be excluded (fails ClientsOnly)
        let popup_window = create_test_window("popup", MapState::Viewable, true, 200, 100);
        assert!(!ctx.check(&popup_window));
    }

    #[test]
    fn compound_text_may_contain_utf8() {
        let decode = decode_compound_text;
        assert_eq!(decode(b"a.yml \x1b%G\xe2\x80\x94\x1b%@ x"), "a.yml — x");
        assert_eq!(decode("\u{1b}%G文件".as_bytes()), "文件");
        assert_eq!(decode(b"caf\xe9"), "café");
        assert_eq!(decode(b"plain"), "plain");
    }

    #[test]
    fn test_no_override_redirect_condition() {
        let ctx = TestContext::new();
        ctx.add_condition(Condition::NoOverrideRedirect);

        // Test normal client window (not override-redirect) - should be included
        let client_window = create_test_window("firefox", MapState::Viewable, false, 800, 600);
        assert!(ctx.check(&client_window));

        // Test override-redirect window (popup) - should be excluded
        let popup_window = create_test_window("popup", MapState::Viewable, true, 200, 100);
        assert!(!ctx.check(&popup_window));

        // Test tooltip (override-redirect) - should be excluded
        let tooltip_window = create_test_window("tooltip", MapState::Viewable, true, 150, 30);
        assert!(!ctx.check(&tooltip_window));
    }

    #[test]
    fn test_show_sequence_numbers_condition() {
        let ctx = TestContext::new();

        // Test that the condition can be added without errors
        ctx.add_condition(Condition::ShowSequenceNumbers);

        // ShowSequenceNumbers doesn't affect window filtering, so any window should pass
        let window = create_test_window("test", MapState::Viewable, false, 400, 300);
        assert!(ctx.check(&window));

        // Verify the condition is stored
        let options = ctx.state.read_options();
        assert!(options.contains(&Condition::ShowSequenceNumbers));
    }
}
