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
pub use check::{Compiled, compile, fields, merge};

pub use parser::parse;

pub const GRAMMAR: &str = include_str!("grammar.ebnf");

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_shows_this_grammar_and_every_field() {
        let reference = include_str!("../../../docs/dsl.md");
        assert!(reference.contains(&format!("```ebnf\n{GRAMMAR}```")));
        for line in fields().lines() {
            let field = line.split_whitespace().next().unwrap();
            assert!(reference.contains(&format!("`{field}`")), "{field}");
        }
    }

    /// Every example in the reference is a program that compiles.
    #[test]
    fn the_examples_of_the_reference_compile() {
        let reference = include_str!("../../../docs/dsl.md");
        let blocks = reference.split("```").skip(1).step_by(2);
        let examples: Vec<&str> = blocks
            .map(str::trim_start)
            .filter(|block| block.starts_with("version 2;"))
            .collect();
        assert_eq!(examples.len(), 4);
        for example in examples {
            let program = parse(example).unwrap_or_else(|errors| panic!("{example}\n{errors:?}"));
            compile(&program).unwrap_or_else(|errors| panic!("{example}\n{errors:?}"));
        }
    }
}
