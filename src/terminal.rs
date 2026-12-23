//! Prints what the engine reports: a list once, or a list and then its changes.

use std::collections::BTreeMap;

use crate::core::colorized_output::{ColorizedFormatter, OutputMode};
use crate::core::facts::{
    EventId, Fact, FieldId, MILLISECOND, Micros, Observation, SECOND, Value, WindowEvent,
    WindowKey, format_duration,
};
use crate::core::output::emit;
use crate::runtime::{Action, ActionKind, Effect, Engine, Evidence, Label, Place, Row, State};

/// While a window is dragged only the place where it comes to rest is printed.
const REST: Micros = 250 * MILLISECOND;

/// Events of one piece of evidence printed at most.
const MAX_LINES: usize = 40;

pub struct Printer {
    format: ColorizedFormatter,
    /// Print the reasons along with every window.
    explain: bool,
    /// Number the lines of a monitor.
    numbers: bool,
    times: bool,
    now: Micros,
    event: EventId,
    line: u64,
    printed: BTreeMap<WindowKey, Row>,
    moving: BTreeMap<WindowKey, Micros>,
}

impl Printer {
    pub fn new(format: ColorizedFormatter, explain: bool, numbers: bool) -> Self {
        Self {
            format,
            explain,
            numbers,
            times: false,
            now: 0,
            event: 0,
            line: 0,
            printed: BTreeMap::new(),
            moving: BTreeMap::new(),
        }
    }

    /// The whole view, pinned windows first.
    pub fn list(&mut self, engine: &Engine) {
        if self.explain {
            for key in engine.keys() {
                if let Some(explanation) = engine.explain(key).filter(|e| !e.left_out) {
                    emit(explanation);
                }
            }
        } else {
            let rows = engine.view();
            let pinned: Vec<_> = rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.pinned_by.is_some())
                .collect();
            if !pinned.is_empty() {
                let header = format!("Pinned ({})", pinned.len());
                emit(self.format.format_header(&header));
                for (i, row) in pinned {
                    emit(self.row(&format!("{i}:"), row));
                }
                let header = format!("Windows ({})", rows.len());
                emit(self.format.format_header(&header));
            }
            for (i, row) in rows.iter().enumerate() {
                emit(self.row(&format!("{i}:"), row));
            }
        }
        self.printed = engine
            .view()
            .into_iter()
            .map(|row| (row.window, row.clone()))
            .collect();
    }

    /// The whole view, and what else happened up to now.
    pub fn begin(&mut self, engine: &Engine, mut effects: Vec<Effect>) {
        self.list(engine);
        // The list has just been printed, so only the rest is news.
        effects.retain(|effect| !matches!(effect, Effect::Show(_) | Effect::Hide(_)));
        self.changes(engine, &effects);
    }

    /// Say when things happened: the time since the start and the latest event.
    pub fn with_times(mut self) -> Self {
        self.times = true;
        self
    }

    /// What has changed since the last time.
    pub fn changes(&mut self, engine: &Engine, effects: &[Effect]) {
        (self.now, self.event) = (engine.now(), engine.event());
        for effect in effects {
            match effect {
                Effect::Show(row) => self.show(engine, row),
                Effect::Hide(key) => {
                    self.moving.remove(key);
                    if let Some(row) = self.printed.remove(key) {
                        self.print(self.row("-", &row));
                    }
                }
                Effect::Label(label) if label.place == Place::History => {
                    self.print(answer("late answer", label, short(&label.state)));
                }
                // The action a block takes tells its reasons; without one there is only this.
                Effect::Label(label) if label.place == Place::Block && self.explain => {
                    self.print(answer("answer", label, label.state.to_string()));
                }
                Effect::Act(action) => self.print(self.action(action)),
                Effect::Label(_) | Effect::Ask(_) | Effect::Cancel(_) => {}
            }
        }
        self.come_to_rest(engine);
    }

    fn show(&mut self, engine: &Engine, row: &Row) {
        let old = self.printed.get(&row.window);
        if let Some(old) = old.map(certain)
            && let new = certain(row)
            && (Row {
                geometry: old.geometry,
                ..new.clone()
            }) == old
        {
            if new != old {
                self.moving.insert(row.window, engine.now() + REST);
            }
            return;
        }
        let mark = if old.is_some() { "~" } else { "+" };
        self.moving.remove(&row.window);
        self.print_row(engine, mark, row.clone());
    }

    fn come_to_rest(&mut self, engine: &Engine) {
        let now = engine.now();
        let due: Vec<WindowKey> = self
            .moving
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(key, _)| *key)
            .collect();
        for key in due {
            self.moving.remove(&key);
            let row = engine.view().into_iter().find(|row| row.window == key);
            if let Some(row) = row.cloned()
                && self.printed.get(&key).map(certain) != Some(certain(&row))
            {
                self.print_row(engine, "~", row);
            }
        }
    }

    /// When something is left to print although nothing happens.
    pub fn next_wake(&self) -> Option<Micros> {
        self.moving.values().copied().min()
    }

    fn print_row(&mut self, engine: &Engine, mark: &str, row: Row) {
        let line = self.row(mark, &row);
        self.print(line);
        if self.explain
            && let Some(explanation) = engine.explain(row.window)
        {
            emit(explanation);
        }
        self.printed.insert(row.window, row);
    }

    fn print(&mut self, text: String) {
        let mut line = String::new();
        if self.numbers {
            self.line += 1;
            line += &format!("{} ", self.line);
        }
        if self.times {
            let seconds = self.now as f64 / SECOND as f64;
            line += &format!("{seconds:.3}s #{} ", self.event);
        }
        emit(line + &text);
    }

    fn row(&self, mark: &str, row: &Row) -> String {
        let format = &self.format;
        let mut line = format!(
            "{mark} {}({})",
            format.format_window_id(row.window.xid),
            format.format_window_name(&title(&row.title))
        );
        if format.get_mode() != OutputMode::Concise {
            if let Some((x, y, width, height)) = row.geometry {
                let geometry = format!("{width}x{height}+{x}+{y}");
                line += &format!(" {}", format.format_geometry(&geometry));
            }
            let popup = if row.override_redirect { "OR " } else { "" };
            let state = row.map_state.as_deref().unwrap_or("?");
            let attributes = format!("{popup}{state}");
            line += &format!(" {}", format.format_attributes(&attributes));
            line += &format!("  {}", format.format_label("app", &row.app));
        }
        for (name, state) in &row.labels {
            line += &format!(" {}", format.format_label(name, &short(state)));
        }
        for undecided in &row.undecided {
            line += &format!(
                "  [undecided {}: {}]",
                undecided.rule,
                undecided.causes.join(", ")
            );
        }
        if let Some(rule) = &row.pinned_by {
            line += &format!("  [pinned: {rule}]");
        }
        if row.highlighted_by.is_some() {
            format.format_diff_line(&line)
        } else {
            line
        }
    }

    fn action(&self, action: &Action) -> String {
        let window = |key: &WindowKey, title: &Option<Value>| match title {
            Some(title) => format!("{key} {title}"),
            None => key.to_string(),
        };
        let what = action.kind.name();
        let mut line = format!("! {what} {} (event {})", action.on.name(), action.event);
        if let Some((key, title)) = &action.previous {
            line += &format!(" {} ->", window(key, title));
        }
        match &action.window {
            Some(key) => line += &format!(" {}", window(key, &action.title)),
            None => line += " no window",
        }
        for (name, state) in &action.labels {
            line += &format!(" {}", self.format.format_label(name, &short(state)));
        }
        if action.kind == ActionKind::Highlight {
            line = self.format.format_diff_line(&line);
        }
        line += &format!("\n    because {}", action.because);
        if !action.gaps.is_empty() {
            let shown = action.gaps.len().min(5);
            line += &format!("\n    without {}", action.gaps[..shown].join(", "));
            if shown < action.gaps.len() {
                line += &format!(" and {} more", action.gaps.len() - shown);
            }
        }
        if let ActionKind::Evidence(evidence) = &action.kind {
            line += &timeline(evidence, action.event);
        }
        line
    }
}

/// A row without what is still open. A question that has been put is no news.
fn certain(row: &Row) -> Row {
    let mut row = row.clone();
    row.labels.retain(|(_, state)| state.is_settled());
    for undecided in &mut row.undecided {
        if undecided.open {
            undecided.causes.clear();
        }
    }
    row
}

/// A title for people: no quotes, but nothing that could steer the terminal either.
fn title(title: &Fact) -> String {
    match title {
        Fact::Known(Value::Str(text)) => plain(text),
        Fact::Known(value) => value.to_string(),
        Fact::Missing(_) => String::new(),
    }
}

fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            plain.extend(c.escape_default());
        } else {
            plain.push(c);
        }
    }
    plain
}

/// A state in a word; `--explain` has the whole story.
fn short(state: &State) -> String {
    match state {
        State::Ready(value) => value.to_string(),
        State::Unknown(_) => "?".to_string(),
        State::Failed(error) => format!("!{}", error.code()),
        State::Pending(_) => "...".to_string(),
        State::Idle => "-".to_string(),
    }
}

fn answer(what: &str, label: &Label, state: String) -> String {
    let window = label.window.map(|key| key.to_string()).unwrap_or_default();
    format!(
        ". {what} for event {} {window} {}={state}",
        label.event, label.name
    )
}

fn timeline(evidence: &Evidence, cause: EventId) -> String {
    let at = evidence.events.iter().find(|event| event.id == cause);
    let zero = at.map_or(evidence.to, |event| event.at);
    let mut text = format!(
        "\n    {} of events, {} in all{}",
        format_duration(evidence.to - evidence.from),
        evidence.events.len(),
        if evidence.truncated {
            ", not complete"
        } else {
            ""
        }
    );
    for event in evidence.events.iter().take(MAX_LINES) {
        let ms = |micros: Micros| micros / MILLISECOND;
        let time = if event.at >= zero {
            format!("+{}ms", ms(event.at - zero))
        } else {
            format!("-{}ms", ms(zero - event.at))
        };
        text += &format!("\n    {time:>9} {}", describe(event));
    }
    if evidence.events.len() > MAX_LINES {
        text += &format!("\n    … {} more", evidence.events.len() - MAX_LINES);
    }
    text
}

fn describe(event: &WindowEvent) -> String {
    let mut text = event.kind.name().to_string();
    if let Some(key) = event.window {
        text += &format!(" {key}");
    }
    let value = |field| event.facts.get(&field).and_then(Observation::value);
    if let Some(title) = value(FieldId::WindowTitle) {
        text += &format!(" {title}");
    }
    let mut geometry = Vec::new();
    for (name, field) in [
        ("x", FieldId::GeomX),
        ("y", FieldId::GeomY),
        ("width", FieldId::GeomWidth),
        ("height", FieldId::GeomHeight),
    ] {
        if let Some(value) = value(field) {
            geometry.push(format!("{name}={value}"));
        }
    }
    if !geometry.is_empty() {
        text += &format!(" {}", geometry.join(" "));
    }
    text
}
