//! Random programs, random worlds for them to look at, and random answers. What must hold of
//! every program is tested with these; a failure can be repeated by its seed.

use std::fmt::Write;
use std::sync::Arc;

use super::*;
use crate::core::facts::*;
use crate::dsl::v2::check::{self, Compiled};
use crate::dsl::v2::parse;

/// How many programs a test looks at: `usual`, or as many as the environment asks for.
pub fn runs(usual: u64) -> u64 {
    match std::env::var("WMINSPECT_PROGRAMS") {
        Ok(number) => number.parse().expect("WMINSPECT_PROGRAMS is a number"),
        Err(_) => usual,
    }
}

/// A splitmix64 generator.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % limit
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn one<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize].clone()
    }

    pub fn take<T>(&mut self, items: &mut Vec<T>) -> Option<T> {
        (!items.is_empty()).then(|| items.swap_remove(self.below(items.len() as u64) as usize))
    }
}

// ---- programs

/// Which parts of the language programs use.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    /// Conditions that change as time passes.
    pub clocks: bool,
    /// Numbers about recent events.
    pub measures: bool,
    pub blocks: bool,
    /// Questions that pass on what other decisions come to.
    pub chains: bool,
    /// Decisions that are used in several places. Without this no two things that are unknown
    /// have to do with each other, except for two comparisons that belong together.
    pub repeats: bool,
    /// Many decisions, that mostly look at others.
    pub deep: bool,
    /// Every decision has a question, and conditions about every second one come to the same
    /// with any value of it.
    pub moot: bool,
}

impl Shape {
    pub const EVERYTHING: Shape = Shape {
        clocks: true,
        measures: true,
        blocks: true,
        chains: true,
        repeats: true,
        deep: false,
        moot: false,
    };
}

/// What a decision or an answer can be.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Bool,
    Score,
    Color,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Bool => "Bool",
            Kind::Score => "Score",
            Kind::Color => "Color",
        }
    }

    fn values(self) -> &'static [&'static str] {
        match self {
            Kind::Bool => &["true", "false"],
            Kind::Score => &["0.2", "0.6", "0.9"],
            Kind::Color => &["red", "green", "blue"],
        }
    }
}

/// Writes a program from top to bottom.
struct Writer<'a> {
    random: &'a mut Random,
    shape: Shape,
    /// What conditions can name by now, besides fields.
    names: Vec<(String, Kind)>,
    /// How many things have been given a number.
    numbered: u32,
    /// The event of the block at hand.
    on: Option<&'static str>,
    text: String,
}

const EVENTS: [&str; 7] = [
    "configure",
    "title_changed",
    "property_changed",
    "map",
    "unmap",
    "destroy",
    "active_window_changed",
];

impl Writer<'_> {
    fn number(&mut self) -> u32 {
        self.numbered += 1;
        self.numbered - 1
    }

    fn test(&mut self) -> String {
        let r = &mut *self.random;
        let same = r.one(&["=", "<>"]);
        let order = r.one(&["<", "<=", ">", ">=", "=", "<>"]);
        // What matches the second one matches the first one, too, and never the last one.
        let title = r.one(&["alpha*", "alpha *", "gamma", "*a", "?????"]);
        let mut tests = vec![
            format!("window.title{same}\"{title}\""),
            format!("wm.class{same}\"{}\"", r.one(&["Calc", "V*"])),
            format!("wm.type{same}{}", r.one(&["DIALOG", "NORMAL", "DOCK"])),
            "wm.modal".to_string(),
            "clients".to_string(),
            format!("attrs.override_redirect{same}true"),
            format!("geom.width{order}{}", r.one(&["1", "100", "150.5", "200"])),
            format!("has(app.categories, \"{}\")", r.one(&["Game", "Office"])),
            "binding.project=context.project.name".to_string(),
            format!("window.title{same}session.active.title"),
            format!("window.title{same}session.previous_active.title"),
            format!("window.id{same}session.active.id"),
            "window.mentions_project".to_string(),
            format!("wm.pid{same}1"),
        ];
        if self.shape.clocks {
            let clock = r.one(&["session.mapped_for", "session.observed_for"]);
            let limit = r.one(&["40ms", "300ms", "1s"]);
            tests.extend([
                format!("{clock}{order}{limit}"),
                format!("{clock}{order}{limit}"),
                format!("{clock}{order}session.user_time_hint"),
                format!("session.user_time_hint{order}{clock}"),
                format!("session.mapped_for{order}session.observed_for"),
            ]);
        }
        if self.shape.measures {
            let of = match self.on {
                None => ".of(window)",
                Some("active_window_changed") => r.one(&["", ".of(window)", ".of(previous)"]),
                Some(_) => r.one(&["", ".of(window)"]),
            };
            let kind = r.one(&["", ".kind(configure)", ".kind(title_changed)", ".kind(map)"]);
            let last = r.one(&["100ms", "500ms", "2s"]);
            let measure = r.one(&["count", "distinct_sizes", "size_reversals"]);
            let test = format!(
                "events{of}{kind}.last({last}).{measure}(){order}{}",
                r.below(4)
            );
            tests.extend([test.clone(), test]);
        }
        match self.on {
            Some("active_window_changed") => {
                let previous = format!("previous.title{same}\"{title}\"");
                tests.extend([
                    previous.clone(),
                    previous,
                    "current.wm.modal".into(),
                    format!("previous.geom.width{order}100"),
                ]);
            }
            Some("destroy") => {
                tests.extend(["lifetime<300ms".into(), "last_snapshot.wm.modal".into()]);
            }
            Some(_) => tests.push("lifetime>300ms".into()),
            None => {}
        }
        // Half of what there is to compare should be decisions, once there are some.
        let fields = tests.len();
        let mut used = Vec::new();
        let all = fields * if self.shape.deep { 5 } else { 2 };
        while !self.names.is_empty() && tests.len() < all {
            let (name, kind) = r.one(&self.names);
            used.push(name.clone());
            tests.push(match kind {
                _ if self.shape.moot && name.ends_with(['1', '3', '5', '7', '9']) => {
                    let this = match kind {
                        Kind::Bool => name,
                        Kind::Score => format!("{name}>0.3"),
                        Kind::Color => format!("{name}=red"),
                    };
                    format!("any({this}, not({this}))")
                }
                Kind::Bool if r.chance(50) => name,
                Kind::Bool => format!("{name}{same}{}", r.one(kind.values())),
                // Two comparisons that belong together: some values pass, and some do not.
                Kind::Score if r.chance(20) => format!("all({name}>0.3, {name}<0.8)"),
                Kind::Color if r.chance(20) => {
                    let one = r.one(&["red", "blue"]);
                    format!("any({name}={one}, {name}=green)")
                }
                Kind::Score => {
                    let limit = r.one(&["0.00001", "0.3", "0.6", "0.8"]);
                    format!("{name}{order}{limit}")
                }
                Kind::Color => format!("{name}{same}{}", r.one(kind.values())),
            });
        }
        let number = r.below(tests.len() as u64) as usize;
        if let Some(name) = number.checked_sub(fields).map(|number| &used[number])
            && !self.shape.repeats
        {
            self.names.retain(|(other, _)| other != name);
        }
        tests.swap_remove(number)
    }

    fn condition(&mut self, depth: u32) -> String {
        if depth == 0 || self.random.chance(40) {
            return self.test();
        }
        if self.shape.repeats && self.random.chance(15) {
            // Exactly one of two: finding out about one of them never settles it.
            let (one, other) = (self.test(), self.test());
            return format!("any(all({one}, not({other})), all(not({one}), {other}))");
        }
        let (join, count) = match self.random.below(5) {
            0 => ("not", 1),
            1 | 2 => ("all", 2 + self.random.below(2)),
            _ => ("any", 2 + self.random.below(2)),
        };
        let items: Vec<String> = (0..count).map(|_| self.condition(depth - 1)).collect();
        format!("{join}({})", items.join(", "))
    }

    fn question(&mut self, kind: Kind) -> String {
        let mut known: Vec<String> = [
            "window.title",
            "wm.class",
            "wm.modal",
            "geom.width",
            "app.categories",
            "context.project",
            "session.previous_active.title",
            "window.mentions_project",
        ]
        .map(str::to_string)
        .into();
        if self.shape.chains {
            for _ in 0..if self.shape.deep { 5 } else { 1 } {
                known.extend(self.names.iter().map(|(name, _)| name.clone()));
            }
            known.extend(self.names.last().map(|(name, _)| name.clone()));
        }
        if let Some(event) = self.on {
            known.extend(["window".into(), "events.of(window).last(500ms)".into()]);
            if event == "active_window_changed" {
                known.extend(["previous".into(), "events.last(1s)".into()]);
            }
        }
        let most = if self.shape.deep { 2 } else { 3 };
        let inputs: Vec<String> = (0..1 + self.random.below(most))
            .filter_map(|_| self.random.take(&mut known))
            .collect();
        if !self.shape.repeats {
            self.names.retain(|(name, _)| !inputs.contains(name));
        }
        let number = match self.shape.repeats {
            // Two decisions may well ask the same.
            true => self.random.below(4) as u32,
            false => self.number(),
        };
        let (ask, options) = match kind {
            Kind::Bool => ("decide", ""),
            Kind::Score => ("score", ""),
            Kind::Color => ("choose", ", options=Color"),
        };
        format!(
            "{ask}(\"q{number}\", inputs=[{}]{options})",
            inputs.join(", ")
        )
    }

    fn decision(&mut self) {
        let kind = self.random.one(&[Kind::Bool, Kind::Score, Kind::Color]);
        let name = format!("d{}", self.number());
        let requires = match self.random.below(10) {
            0 => " requires context.project",
            1 => " requires context.project.name",
            _ => "",
        };
        writeln!(self.text, "decision {name}: {}{requires} {{", kind.name()).unwrap();
        let (most, depth) = if self.shape.deep { (2, 1) } else { (3, 2) };
        let branches = self.random.below(most + 1);
        for _ in 0..branches {
            let when = self.condition(depth);
            let value = self.random.one(kind.values());
            writeln!(self.text, "    when {when} => {value};").unwrap();
        }
        if branches == 0 || self.shape.moot || self.random.chance(60) {
            let question = self.question(kind);
            writeln!(self.text, "    otherwise {question};").unwrap();
        }
        self.text += "}\n";
        self.names.push((name, kind));
    }

    fn rule(&mut self, number: u64) {
        let condition = self.condition(3);
        let action = self.random.one(&[
            "filter",
            "filter",
            "filter",
            "pin",
            "highlight",
            "capture(before=50ms, after=50ms)",
            "save_trace()",
        ]);
        let unknown = match action {
            "filter" => self
                .random
                .one(&["", "", "on_unknown show; ", "on_unknown hide; "]),
            _ => "",
        };
        writeln!(
            self.text,
            "rule r{number} {{ match {condition}; {unknown}action {action}; }}"
        )
        .unwrap();
    }

    fn block(&mut self) {
        let on = self.random.one(&EVENTS);
        self.on = Some(on);
        writeln!(self.text, "on {on} {{").unwrap();
        self.statements(1);
        self.text += "}\n";
        self.on = None;
    }

    fn statements(&mut self, depth: usize) {
        let indent = "    ".repeat(depth);
        let mut answers = Vec::new();
        for _ in 0..1 + self.random.below(2) {
            match self.random.below(4) {
                0 => {
                    let kind = self.random.one(&[Kind::Bool, Kind::Score, Kind::Color]);
                    let name = format!("a{}", self.number());
                    let question = self.question(kind);
                    writeln!(self.text, "{indent}let {name} = {question};").unwrap();
                    answers.push(name.clone());
                    self.names.push((name, kind));
                }
                1 | 2 if depth < 3 => {
                    let condition = self.condition(2);
                    writeln!(self.text, "{indent}when {condition} {{").unwrap();
                    self.statements(depth + 1);
                    writeln!(self.text, "{indent}}}").unwrap();
                }
                _ => {
                    let mut actions = vec!["highlight(window)", "pin", "save_trace()"];
                    if self.on == Some("active_window_changed") {
                        actions.push("pin(previous)");
                    }
                    let action = self.random.one(&actions);
                    writeln!(self.text, "{indent}{action};").unwrap();
                }
            }
        }
        // They are known up to the end of these braces.
        self.names.retain(|(name, _)| !answers.contains(name));
    }
}

/// A program that uses these parts of the language, and its source.
pub fn program(random: &mut Random, shape: Shape) -> (String, Arc<Compiled>) {
    let mut writer = Writer {
        random,
        shape,
        names: Vec::new(),
        numbered: 0,
        on: None,
        text: "version 2;\nenum Color { red, green, blue }\n".to_string(),
    };
    let decisions = match shape.deep {
        true => 4 + writer.random.below(5),
        false => writer.random.below(5),
    };
    for _ in 0..decisions {
        writer.decision();
    }
    for number in 0..1 + writer.random.below(4) {
        writer.rule(number);
    }
    for _ in 0..writer.random.below(3) {
        if shape.blocks {
            writer.block();
        }
    }
    let text = writer.text;
    let tree = parse(&text).unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"));
    assert_eq!(parse(&tree.to_string()).as_ref(), Ok(&tree), "{text}");
    let program = check::compile(&tree).unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"));
    (text, Arc::new(program))
}

// ---- worlds

/// Windows that come, go and change, and questions that wait for an answer.
#[derive(Default)]
pub struct World {
    pub windows: Vec<WindowKey>,
    pub open: Vec<Request>,
    generation: u64,
    events: EventId,
}

fn values(field: FieldId) -> Vec<Value> {
    let texts = |texts: &[&str]| texts.iter().map(|&text| Value::str(text)).collect();
    match field {
        FieldId::WindowTitle => texts(&["alpha", "alpha beta", "gamma", "delta"]),
        FieldId::WmClass => texts(&["Calc", "Vim"]),
        FieldId::WmType => ["DIALOG", "NORMAL", "DOCK"].map(Value::sym).into(),
        FieldId::GeomWidth => [1, 100, 150, 300].map(Value::Int).into(),
        FieldId::WmPid => [1, 2].map(Value::Int).into(),
        FieldId::AppCategories => ["Game", "Office"]
            .map(|name| Value::Set(vec![name.to_string()]))
            .into(),
        FieldId::MapState => ["Viewable", "Viewable", "Unmapped"].map(Value::sym).into(),
        FieldId::WindowKind => ["client", "frame"].map(Value::sym).into(),
        FieldId::UserTimeHint => [50, 400, 2000]
            .map(|ms| Value::Duration(ms * MILLISECOND))
            .into(),
        _ => [true, false].map(Value::Bool).into(),
    }
}

/// What may be known about a window.
const PROPERTIES: [FieldId; 10] = [
    FieldId::WindowTitle,
    FieldId::MentionsProject,
    FieldId::WmPid,
    FieldId::WmClass,
    FieldId::WmType,
    FieldId::WmModal,
    FieldId::OverrideRedirect,
    FieldId::WmManaged,
    FieldId::GeomWidth,
    FieldId::AppCategories,
];

/// What the user says about their task.
fn project(random: &mut Random, at: Micros) -> Facts {
    match random.one(&["p", "q", ""]) {
        "" => Facts::new(),
        name => {
            let name = Observation::known(Value::str(name), "test", at);
            Facts::from([(FieldId::ProjectName, name)])
        }
    }
}

fn binding(random: &mut Random) -> Option<Value> {
    random.chance(60).then(|| Value::str("p"))
}

/// Known, not there, or impossible to read.
fn observe(random: &mut Random, field: FieldId, at: Micros) -> Observation {
    match random.below(10) {
        0 | 1 => Observation::missing(Reason::NotSet, "test", at),
        2 => Observation::missing(Reason::SnapshotUnavailable, "test", at),
        _ => Observation::known(random.one(&values(field)), "test", at),
    }
}

impl World {
    fn event(
        &mut self,
        kind: EventKind,
        window: Option<WindowKey>,
        facts: Facts,
        at: Micros,
    ) -> Input {
        self.events += 1;
        Input::Event(WindowEvent {
            id: self.events,
            at,
            server_time: None,
            kind,
            window,
            facts,
            stacking: None,
        })
    }

    fn new_window(&mut self, random: &mut Random, at: Micros) -> Input {
        self.generation += 1;
        let key = WindowKey {
            session: 1,
            xid: random.below(4) as u32 + 1,
            generation: self.generation,
        };
        // An id may be used again without a word about the window that had it before.
        self.windows.retain(|old| old.xid != key.xid);
        self.windows.push(key);
        let known = |value| Observation::known(value, "test", at);
        let mut facts = Facts::from([
            (FieldId::WindowId, known(Value::Id(key.xid))),
            (FieldId::WindowKind, known(Value::sym("client"))),
            (FieldId::GeomHeight, known(Value::Int(100))),
            (
                FieldId::MapState,
                known(random.one(&values(FieldId::MapState))),
            ),
        ]);
        for field in PROPERTIES {
            // Nobody may have said anything about it.
            if random.chance(90) {
                facts.insert(field, observe(random, field, at));
            }
        }
        let kind = random.one(&[EventKind::Create, EventKind::Create, EventKind::Present]);
        self.event(kind, Some(key), facts, at)
    }

    /// A window changes its size, or reports the one it has.
    pub fn resize(&mut self, random: &mut Random, window: WindowKey, at: Micros) -> Input {
        let width = random.one(&values(FieldId::GeomWidth));
        let width = Observation::known(width, "test", at);
        let facts = Facts::from([(FieldId::GeomWidth, width)]);
        self.event(EventKind::Configure, Some(window), facts, at)
    }

    /// Something that can happen now.
    pub fn next(&mut self, random: &mut Random, at: Micros) -> Input {
        if self.windows.is_empty() {
            return self.new_window(random, at);
        }
        let key = random.one(&self.windows);
        let known = |field, value| (field, Observation::known(value, "test", at));
        match random.below(14) {
            0 | 1 => self.new_window(random, at),
            2 => {
                self.windows.retain(|old| *old != key);
                self.event(EventKind::Destroy, Some(key), Facts::new(), at)
            }
            3 | 4 => {
                let title = random.one(&values(FieldId::WindowTitle));
                let facts = Facts::from([known(FieldId::WindowTitle, title)]);
                self.event(EventKind::TitleChanged, Some(key), facts, at)
            }
            5 | 6 => self.resize(random, key, at),
            7 | 8 => {
                let field = random.one(&PROPERTIES);
                let facts = Facts::from([(field, observe(random, field, at))]);
                self.event(EventKind::PropertyChanged, Some(key), facts, at)
            }
            9 => {
                let states = [(EventKind::Map, "Viewable"), (EventKind::Unmap, "Unmapped")];
                let (kind, state) = random.one(&states);
                let facts = Facts::from([known(FieldId::MapState, Value::sym(state))]);
                self.event(kind, Some(key), facts, at)
            }
            10 | 11 => {
                let key = random.chance(80).then_some(key);
                let mut facts = Facts::new();
                facts.extend(key.map(|key| known(FieldId::ActiveId, Value::Id(key.xid))));
                if random.chance(60) {
                    let hint = random.one(&values(FieldId::UserTimeHint));
                    facts.extend([known(FieldId::UserTimeHint, hint)]);
                }
                self.event(EventKind::ActiveWindowChanged, key, facts, at)
            }
            12 => Input::Context(project(random, at)),
            _ => Input::Bind {
                window: key,
                project: binding(random),
            },
        }
    }

    /// One window and what surrounds it, all there from the beginning.
    pub fn alone(&mut self, random: &mut Random) -> Vec<Input> {
        use EventKind::{Create, Destroy, Present};
        let mut inputs = vec![Input::Observing, self.new_window(random, 0)];
        let only = self.windows.clone();
        while inputs.len() < 6 {
            match self.next(random, 0) {
                Input::Event(WindowEvent {
                    kind: Create | Present | Destroy,
                    ..
                }) => self.windows = only.clone(),
                input => inputs.push(input),
            }
        }
        inputs
    }

    /// What happens in so many steps, and when.
    pub fn script(&mut self, random: &mut Random, steps: u64) -> Vec<(Micros, Vec<Input>)> {
        let mut now = 0;
        let mut step = |number| {
            now += random.below(120) * MILLISECOND;
            let mut inputs = vec![Input::Observing; usize::from(number == 0)];
            inputs.extend((0..random.below(3)).map(|_| self.next(random, now)));
            (now, inputs)
        };
        (0..steps).map(&mut step).collect()
    }

    /// Remember what an engine wants to know.
    pub fn note(&mut self, effects: &[Effect]) {
        self.open
            .extend(effects.iter().filter_map(|effect| match effect {
                Effect::Ask(request) => Some(request.clone()),
                _ => None,
            }));
    }
}

/// The same world, only that everything can be read.
pub fn clear_up(random: &mut Random, inputs: &[Input]) -> Vec<Input> {
    let mut inputs = inputs.to_vec();
    for input in &mut inputs {
        let Input::Event(event) = input else { continue };
        for (field, observation) in &mut event.facts {
            if observation.fact == Fact::Missing(Reason::SnapshotUnavailable) {
                // It turns out to be something, or that there is no such thing.
                observation.fact = match random.below(5) {
                    0 => Fact::Missing(Reason::NotSet),
                    _ => Fact::Known(random.one(&values(*field))),
                };
            }
        }
    }
    inputs
}

/// The same world, only that no window lacks anything.
pub fn fill_in(random: &mut Random, inputs: &[Input]) -> Vec<Input> {
    let mut inputs = inputs.to_vec();
    for input in &mut inputs {
        let Input::Event(event) = input else { continue };
        let is_new = matches!(event.kind, EventKind::Create | EventKind::Present);
        for field in PROPERTIES {
            let fact = event.facts.get(&field).map(|it| &it.fact);
            if matches!(fact, Some(Fact::Missing(_))) || is_new && fact.is_none() {
                let value = random.one(&values(field));
                let observation = Observation::known(value, "test", event.at);
                event.facts.insert(field, observation);
            }
        }
    }
    inputs
}

/// The same happens in another world, which is different where a model may not look.
pub fn disguise(
    random: &mut Random,
    at: Micros,
    inputs: &[Input],
    allowed: &BTreeSet<Sensitivity>,
) -> Vec<Input> {
    let hidden = |field: FieldId| {
        !allowed.contains(&field.sensitivity())
            || field == FieldId::MentionsProject && !allowed.contains(&Sensitivity::Title)
    };
    let mut inputs = inputs.to_vec();
    for input in &mut inputs {
        match input {
            Input::Event(event) => {
                let is_new = matches!(event.kind, EventKind::Create | EventKind::Present);
                for field in PROPERTIES.into_iter().filter(|&field| hidden(field)) {
                    let known = event.facts.remove(&field).is_some();
                    if known && !is_new || is_new && random.chance(90) {
                        event.facts.insert(field, observe(random, field, at));
                    }
                }
                // What happens to which window is the same.
                for field in [
                    FieldId::WindowKind,
                    FieldId::MapState,
                    FieldId::UserTimeHint,
                ] {
                    if let Some(observation) = event.facts.get_mut(&field).filter(|_| hidden(field))
                    {
                        observation.fact = Fact::Known(random.one(&values(field)));
                    }
                }
            }
            Input::Context(facts) if hidden(FieldId::ProjectName) => *facts = project(random, at),
            Input::Bind { project, .. } if hidden(FieldId::BindingProject) => {
                *project = binding(random);
            }
            _ => {}
        }
    }
    inputs
}

// ---- answers

/// An answer that depends on nothing but the question.
pub fn answer(request: &Request, seed: u64) -> Outcome {
    let question = (&request.prompt, request.ask, &request.inputs, seed);
    reply(request, serde_json::to_string(&question).unwrap())
}

/// An answer that is the same whatever is known about the window.
pub fn opinion(request: &Request, seed: u64) -> Outcome {
    let question = (&request.prompt, request.ask, seed);
    reply(request, serde_json::to_string(&question).unwrap())
}

fn reply(request: &Request, text: String) -> Outcome {
    let mut random = Random(crate::desktop::index::fnv1a(text.as_bytes()));
    let verdict = match request.ask {
        _ if random.chance(10) => Verdict::Abstain,
        Ask::Decide => Verdict::Bool(random.chance(50)),
        Ask::Score => Verdict::Score(random.below(11) as f64 / 10.0),
        Ask::Choose => Verdict::Choice(random.one(&request.options)),
    };
    Outcome::Answer(Answer {
        verdict,
        confidence: Some(random.one(&[0.4, 0.6, 0.8, 0.9])),
        model: Some("m".to_string()),
    })
}

/// Records of the model that answers, for this share of the questions of a program.
pub fn records(random: &mut Random, program: &Compiled, percent: u64) -> Profile {
    let known = program.queries().filter(|_| random.chance(percent));
    let records = known.map(|query| profile::Record {
        ask: query.ask,
        question: query.prompt.clone(),
        options: query.options.iter().cloned().collect(),
        inputs: query
            .inputs
            .iter()
            .map(|input| input.name.clone())
            .collect(),
        scale: vec![(0.1, 0.0), (0.5, 0.5), (0.9, 0.9)],
        shares: Vec::new(),
        hides_from: Some(0.7),
    });
    Profile {
        models: [("m".to_string(), records.collect())].into(),
    }
}

/// All a session may be started with.
pub fn config(random: &mut Random, program: &Compiled) -> Config {
    use Sensitivity::*;
    let share = random.one(&[50, 100]);
    let profile = random.chance(60).then(|| records(random, program, share));
    let model = ModelPolicy {
        provider: "mock".to_string(),
        model: "m".to_string(),
        allowed: random
            .one(&[
                vec![Basic, Title, Project],
                vec![Basic, Title],
                vec![Basic, Project],
                vec![Basic],
                vec![Title],
            ])
            .into_iter()
            .collect(),
        min_confidence: random.one(&[0.0, 0.5]),
        profile,
    };
    Config {
        model: random.chance(95).then_some(model),
        budget: random.one(&[3, 100_000, 100_000]),
        request_timeout: random.one(&[SECOND, 1000 * SECOND]),
        settle: random.one(&[0, 0, 100 * MILLISECOND]),
        view: ViewOptions {
            mapped_only: random.chance(20),
            omit_hidden: random.chance(10),
            clients_only: random.chance(10),
            no_override_redirect: random.chance(10),
            include_frames: random.chance(20),
        },
    }
}
