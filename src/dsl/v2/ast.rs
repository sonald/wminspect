//! Syntax tree of a version 2 program. It is also the content of compiled sheets, so
//! changing a type here changes the file formats.
//!
//! `Display` writes source text that parses back to the same tree.

use std::fmt::{self, Display, Formatter};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::text::{escape, quote};
use crate::core::facts::{MILLISECOND, Micros, SECOND};

/// Where something was written. Not part of its identity.
#[derive(Debug, Clone, Copy, Default, Eq)]
pub struct Span {
    pub line: u32,
    pub column: u32,
}

impl PartialEq for Span {
    fn eq(&self, _: &Span) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Item {
    Enum(EnumDef),
    Decision(Decision),
    Rule(Rule),
    On(Block),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<String>,
    #[serde(skip)]
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub name: String,
    /// `Bool`, `Score` or the name of an enum.
    #[serde(rename = "type")]
    pub ty: String,
    pub requires: Vec<Path>,
    pub branches: Vec<Branch>,
    pub otherwise: Option<Query>,
    #[serde(skip)]
    pub at: Span,
}

/// `when condition => value;`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Branch {
    pub when: Expr,
    pub value: Operand,
    #[serde(skip)]
    pub at: Span,
}

/// A question for a model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Query {
    pub ask: Ask,
    pub prompt: String,
    pub inputs: Vec<Path>,
    pub options: Option<Options>,
    #[serde(skip)]
    pub at: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Choose,
    Decide,
    Score,
}

impl Ask {
    pub fn name(self) -> &'static str {
        match self {
            Ask::Choose => "choose",
            Ask::Decide => "decide",
            Ask::Score => "score",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Options {
    /// The variants of a named enum.
    Enum(String),
    List(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expr {
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Not(Box<Expr>),
    Compare {
        left: Path,
        op: CmpOp,
        right: Operand,
    },
    /// Membership in a set.
    Has {
        set: Path,
        item: String,
    },
    /// Something that is a truth value by itself.
    Is(Path),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    #[serde(rename = "=")]
    Eq,
    #[serde(rename = "<>")]
    Ne,
    #[serde(rename = "<")]
    Lt,
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = ">")]
    Gt,
    #[serde(rename = ">=")]
    Ge,
}

impl CmpOp {
    pub fn sign(self) -> &'static str {
        match self {
            CmpOp::Eq => "=",
            CmpOp::Ne => "<>",
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
        }
    }

    pub fn is_ordering(self) -> bool {
        !matches!(self, CmpOp::Eq | CmpOp::Ne)
    }

    pub fn holds(self, ordering: std::cmp::Ordering) -> bool {
        match self {
            CmpOp::Eq => ordering.is_eq(),
            CmpOp::Ne => ordering.is_ne(),
            CmpOp::Lt => ordering.is_lt(),
            CmpOp::Le => ordering.is_le(),
            CmpOp::Gt => ordering.is_gt(),
            CmpOp::Ge => ordering.is_ge(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operand {
    Bool(bool),
    Int(i64),
    Num(f64),
    /// Literal text that may hold wildcards, see [`super::text`].
    Str(String),
    Duration(Micros),
    /// A field, a decision, or an enum value; which one depends on what it is compared to.
    Path(Path),
}

/// A dotted name with optional arguments: `app.categories`,
/// `events.of(window).kind(configure).last(500ms).count()`. Sheets store it as text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Path {
    pub parts: Vec<Part>,
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub args: Option<Vec<Operand>>,
}

impl Path {
    pub fn word(name: &str) -> Path {
        Path {
            parts: vec![Part {
                name: name.to_string(),
                args: None,
            }],
            at: Span::default(),
        }
    }

    /// The name when it is a single word.
    pub fn as_word(&self) -> Option<&str> {
        match self.parts.as_slice() {
            [Part { name, args: None }] => Some(name),
            _ => None,
        }
    }

    /// The dotted name when nothing in it has arguments.
    pub fn as_name(&self) -> Option<String> {
        let names: Option<Vec<&str>> = self
            .parts
            .iter()
            .map(|part| part.args.is_none().then_some(part.name.as_str()))
            .collect();
        Some(names?.join("."))
    }
}

impl Serialize for Path {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Path {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        super::parser::parse_path(&text).map_err(|err| {
            serde::de::Error::custom(format!("{text:?} is not a name: {}", err.message))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub name: Option<String>,
    #[serde(rename = "match")]
    pub condition: Expr,
    pub on_unknown: Option<OnUnknown>,
    pub action: Action,
    #[serde(skip)]
    pub at: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnUnknown {
    #[default]
    Show,
    Hide,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Filter,
    /// The window, or the one named in an event block.
    Pin(Option<Path>),
    Highlight(Option<Path>),
    Capture {
        before: Micros,
        after: Micros,
    },
    SaveTrace,
}

/// `on event { … }`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub event: String,
    pub body: Vec<Stmt>,
    #[serde(skip)]
    pub at: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stmt {
    Let {
        name: String,
        value: LetValue,
        #[serde(skip)]
        at: Span,
    },
    When {
        condition: Expr,
        body: Vec<Stmt>,
        #[serde(skip)]
        at: Span,
    },
    Act {
        action: Action,
        #[serde(skip)]
        at: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LetValue {
    Query(Query),
    Path(Path),
}

// ---- source text

pub fn duration(value: Micros) -> String {
    if value.is_multiple_of(60 * SECOND) && value > 0 {
        format!("{}m", value / (60 * SECOND))
    } else if value.is_multiple_of(SECOND) {
        format!("{}s", value / SECOND)
    } else {
        format!("{}ms", value as f64 / MILLISECOND as f64)
    }
}

/// Always with a decimal point, and never as `1e-5`, which cannot be read back.
fn decimal(value: f64) -> String {
    let text = value.to_string();
    if text.contains('.') {
        text
    } else {
        text + ".0"
    }
}

fn list<T: Display>(f: &mut Formatter, items: &[T]) -> fmt::Result {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        write!(f, "{item}")?;
    }
    Ok(())
}

impl Display for Path {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            f.write_str(&part.name)?;
            if let Some(args) = &part.args {
                f.write_str("(")?;
                list(f, args)?;
                f.write_str(")")?;
            }
        }
        Ok(())
    }
}

impl Display for Operand {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Operand::Bool(value) => write!(f, "{value}"),
            Operand::Int(value) => write!(f, "{value}"),
            Operand::Num(value) => f.write_str(&decimal(*value)),
            Operand::Str(literal) => f.write_str(&quote(literal)),
            Operand::Duration(value) => f.write_str(&duration(*value)),
            Operand::Path(path) => write!(f, "{path}"),
        }
    }
}

impl Display for Expr {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Expr::All(items) => {
                f.write_str("all(")?;
                list(f, items)?;
                f.write_str(")")
            }
            Expr::Any(items) => {
                f.write_str("any(")?;
                list(f, items)?;
                f.write_str(")")
            }
            Expr::Not(item) => write!(f, "not({item})"),
            Expr::Compare { left, op, right } => write!(f, "{left}{}{right}", op.sign()),
            Expr::Has { set, item } => write!(f, "has({set}, {})", quote(&escape(item))),
            Expr::Is(path) => write!(f, "{path}"),
        }
    }
}

impl Display for Query {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let prompt = quote(&escape(&self.prompt));
        write!(f, "{}({prompt}, inputs=[", self.ask.name())?;
        list(f, &self.inputs)?;
        f.write_str("]")?;
        match &self.options {
            Some(Options::Enum(name)) => write!(f, ", options={name}")?,
            Some(Options::List(names)) => write!(f, ", options=[{}]", names.join(", "))?,
            None => {}
        }
        f.write_str(")")
    }
}

impl Display for Action {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let target = |target: &Option<Path>| match target {
            Some(path) => format!("({path})"),
            None => String::new(),
        };
        match self {
            Action::Filter => f.write_str("filter"),
            Action::Pin(window) => write!(f, "pin{}", target(window)),
            Action::Highlight(window) => write!(f, "highlight{}", target(window)),
            Action::Capture { before, after } => write!(
                f,
                "capture(before={}, after={})",
                duration(*before),
                duration(*after)
            ),
            Action::SaveTrace => f.write_str("save_trace()"),
        }
    }
}

impl Display for Rule {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        if self.name.is_none() && self.on_unknown.is_none() {
            return write!(f, "{}: {};", self.condition, self.action);
        }
        writeln!(f, "rule {} {{", self.name.as_deref().unwrap_or_default())?;
        writeln!(f, "    match {};", self.condition)?;
        match self.on_unknown {
            Some(OnUnknown::Show) => writeln!(f, "    on_unknown show;")?,
            Some(OnUnknown::Hide) => writeln!(f, "    on_unknown hide;")?,
            None => {}
        }
        write!(f, "    action {};\n}}", self.action)
    }
}

impl Display for Decision {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "decision {}: {}", self.name, self.ty)?;
        if !self.requires.is_empty() {
            f.write_str(" requires ")?;
            list(f, &self.requires)?;
        }
        if let (true, Some(query)) = (self.branches.is_empty(), &self.otherwise) {
            return write!(f, " = {query};");
        }
        f.write_str(" {\n")?;
        for branch in &self.branches {
            writeln!(f, "    when {} => {};", branch.when, branch.value)?;
        }
        if let Some(query) = &self.otherwise {
            writeln!(f, "    otherwise {query};")?;
        }
        f.write_str("}")
    }
}

impl Stmt {
    fn write(&self, f: &mut Formatter, depth: usize) -> fmt::Result {
        let indent = "    ".repeat(depth);
        match self {
            Stmt::Let { name, value, .. } => match value {
                LetValue::Query(query) => writeln!(f, "{indent}let {name} = {query};"),
                LetValue::Path(path) => writeln!(f, "{indent}let {name} = {path};"),
            },
            Stmt::When {
                condition, body, ..
            } => {
                writeln!(f, "{indent}when {condition} {{")?;
                for stmt in body {
                    stmt.write(f, depth + 1)?;
                }
                writeln!(f, "{indent}}}")
            }
            Stmt::Act { action, .. } => writeln!(f, "{indent}{action};"),
        }
    }
}

impl Display for Program {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str("version 2;\n")?;
        for item in &self.items {
            match item {
                Item::Enum(def) => {
                    writeln!(f, "enum {} {{ {} }}", def.name, def.variants.join(", "))?
                }
                Item::Decision(decision) => writeln!(f, "{decision}")?,
                Item::Rule(rule) => writeln!(f, "{rule}")?,
                Item::On(block) => {
                    writeln!(f, "on {} {{", block.event)?;
                    for stmt in &block.body {
                        stmt.write(f, 1)?;
                    }
                    writeln!(f, "}}")?;
                }
            }
        }
        Ok(())
    }
}
