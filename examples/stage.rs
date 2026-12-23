//! Opens made-up windows as told by JSON lines on stdin, until stdin ends. The evaluation
//! scripts in `evals/` drive it.

use std::collections::HashMap;
use std::error::Error;
use std::io::{self, BufRead, Write};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

struct Stage {
    x: RustConnection,
    root: Window,
    windows: HashMap<String, Window>,
}

impl Stage {
    fn atom(&self, name: &str) -> Result<Atom, Box<dyn Error>> {
        Ok(self.x.intern_atom(false, name.as_bytes())?.reply()?.atom)
    }

    fn set_title(&self, window: Window, title: &str) -> Result<(), Box<dyn Error>> {
        let (name, utf8) = (self.atom("_NET_WM_NAME")?, self.atom("UTF8_STRING")?);
        let replace = PropMode::REPLACE;
        self.x
            .change_property8(replace, window, name, utf8, title.as_bytes())?;
        Ok(())
    }

    fn open(&self, order: &Value) -> Result<Window, Box<dyn Error>> {
        let window = self.x.generate_id()?;
        let size = |index: usize, or: u64| order["size"][index].as_u64().unwrap_or(or) as u16;
        let place = |index: usize| order["at"][index].as_i64().unwrap_or(40) as i16;
        let bare = order["bare"].as_bool().unwrap_or(false);
        self.x.create_window(
            0,
            window,
            self.root,
            place(0),
            place(1),
            size(0, 700),
            size(1, 500),
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().override_redirect(u32::from(bare)),
        )?;
        let replace = PropMode::REPLACE;
        if let Some(title) = order["title"].as_str().filter(|title| !title.is_empty()) {
            self.set_title(window, title)?;
        }
        if let (Some(instance), Some(class)) = (order["cls"][0].as_str(), order["cls"][1].as_str())
        {
            let both = format!("{instance}\0{class}\0");
            let (name, string) = (AtomEnum::WM_CLASS, AtomEnum::STRING);
            self.x
                .change_property8(replace, window, name, string, both.as_bytes())?;
        }
        if let Some(kind) = order["type"].as_str() {
            let kind = self.atom(&format!("_NET_WM_WINDOW_TYPE_{kind}"))?;
            let name = self.atom("_NET_WM_WINDOW_TYPE")?;
            self.x
                .change_property32(replace, window, name, AtomEnum::ATOM, &[kind])?;
        }
        if let Some(parent) = order["parent"].as_str() {
            let (name, kind) = (AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW);
            self.x
                .change_property32(replace, window, name, kind, &[self.windows[parent]])?;
        }
        self.x.map_window(window)?;
        Ok(window)
    }

    fn obey(&mut self, order: &Value) -> Result<(), Box<dyn Error>> {
        let name = order["name"].as_str().unwrap_or_default();
        let window = self.windows.get(name).copied().unwrap_or_default();
        let pair = |key: &str, index: usize| order[key][index].as_i64().unwrap_or_default();
        match order["op"].as_str().unwrap_or_default() {
            "open" => {
                let window = self.open(order)?;
                self.windows.insert(name.to_string(), window);
                println!("{}", json!({"name": name, "id": format!("{window:#x}")}));
            }
            "title" => self.set_title(window, order["title"].as_str().unwrap_or_default())?,
            "resize" => {
                let size = ConfigureWindowAux::new()
                    .width(pair("to", 0) as u32)
                    .height(pair("to", 1) as u32);
                self.x.configure_window(window, &size)?;
            }
            "close" => {
                self.x.destroy_window(window)?;
            }
            // As an application asks for it, not a pager.
            "activate" => {
                let active = self.atom("_NET_ACTIVE_WINDOW")?;
                let event = ClientMessageEvent::new(32, window, active, [1, 0, 0, 0, 0]);
                let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
                self.x.send_event(false, self.root, mask, event)?;
            }
            "sleep" => {
                self.x.sync()?;
                thread::sleep(Duration::from_millis(order["ms"].as_u64().unwrap_or(0)));
            }
            "ready" => {
                self.x.sync()?;
                println!("ready");
            }
            op => return Err(format!("what is {op:?}?").into()),
        }
        self.x.flush()?;
        Ok(io::stdout().flush()?)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let (x, screen) = RustConnection::connect(None)?;
    let root = x.setup().roots[screen].root;
    let windows = HashMap::new();
    let mut stage = Stage { x, root, windows };
    for line in io::stdin().lock().lines() {
        stage.obey(&serde_json::from_str(&line?)?)?;
    }
    Ok(())
}
