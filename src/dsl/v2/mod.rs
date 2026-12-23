//! Version 2 of the rule language: named decisions, declared inputs, three-valued logic
//! and event blocks. A source is version 2 when it starts with `version 2;`.
//!
//! Text goes through [`lexer`], [`parser`] and [`ast`]; [`check`] resolves every name,
//! rejects what cannot run and produces the program the runtime evaluates.

pub mod ast;
pub mod check;
pub mod lexer;
pub mod parser;
pub mod text;

pub use ast::Program;
pub use check::{Compiled, compile, merge};

pub use parser::parse;

/// Does this rule text declare a version? Comments and blank lines may come first.
pub fn declares_version(source: &str) -> bool {
    let first = source
        .lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim())
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let word: String = first
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let rest = first[word.len()..].trim_start();
    word.eq_ignore_ascii_case("version") && !rest.starts_with(['=', '<', '>', ':'])
}

/// A problem in a rule source, with where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub at: ast::Span,
    pub message: String,
}

impl Diagnostic {
    pub fn new(at: ast::Span, message: impl Into<String>) -> Self {
        Self {
            at,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.at.line > 0 {
            write!(f, "line {}:{}: ", self.at.line, self.at.column)?;
        }
        f.write_str(&self.message)
    }
}
