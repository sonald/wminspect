//! Source text to tokens. Only keywords ignore case, and only the parser knows where a
//! keyword can stand, so words are passed on as written.

use super::Diagnostic;
use super::ast::Span;
use crate::core::facts::{MILLISECOND, Micros, SECOND};

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Word(String),
    /// Literal text, see [`super::text`].
    Str(String),
    Int(i64),
    Num(f64),
    Duration(Micros),
    /// Punctuation and operators.
    Sign(&'static str),
    End,
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Token::Word(word) => write!(f, "`{word}`"),
            Token::Str(literal) => f.write_str(&super::text::quote(literal)),
            Token::Int(value) => write!(f, "{value}"),
            Token::Num(value) => write!(f, "{value}"),
            Token::Duration(value) => f.write_str(&super::ast::duration(*value)),
            Token::Sign(sign) => write!(f, "`{sign}`"),
            Token::End => f.write_str("the end of the rules"),
        }
    }
}

/// Longer signs first: `=>` is not `=` followed by `>`.
const SIGNS: [&str; 18] = [
    "=>", "<>", "!=", "<=", ">=", "=", "<", ">", "(", ")", "{", "}", "[", "]", ",", ";", ":", ".",
];

pub fn scan(source: &str) -> Result<Vec<(Token, Span)>, Diagnostic> {
    let mut scanner = Scanner {
        rest: source.strip_prefix('\u{feff}').unwrap_or(source),
        at: Span { line: 1, column: 1 },
    };
    let mut tokens = Vec::new();
    loop {
        scanner.skip_blanks();
        let at = scanner.at;
        let token = scanner.token()?;
        let done = token == Token::End;
        tokens.push((token, at));
        if done {
            return Ok(tokens);
        }
    }
}

struct Scanner<'a> {
    rest: &'a str,
    at: Span,
}

impl<'a> Scanner<'a> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.rest = &self.rest[c.len_utf8()..];
        if c == '\n' {
            self.at.line += 1;
            self.at.column = 1;
        } else {
            self.at.column += 1;
        }
        Some(c)
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let start = self.rest;
        while self.peek().is_some_and(&accept) {
            self.bump();
        }
        &start[..start.len() - self.rest.len()]
    }

    fn skip_blanks(&mut self) {
        loop {
            self.take_while(char::is_whitespace);
            if self.peek() != Some('#') {
                return;
            }
            self.take_while(|c| c != '\n');
        }
    }

    fn token(&mut self) -> Result<Token, Diagnostic> {
        let at = self.at;
        let Some(c) = self.peek() else {
            return Ok(Token::End);
        };
        if c.is_alphabetic() || c == '_' {
            let word = self.take_while(|c| c.is_alphanumeric() || c == '_');
            return Ok(Token::Word(word.to_string()));
        }
        let negative_number =
            self.rest.starts_with('-') && self.rest[1..].starts_with(|c: char| c.is_ascii_digit());
        if c.is_ascii_digit() || negative_number {
            return self.number(at);
        }
        if c == '"' {
            return self.string(at);
        }
        for sign in SIGNS {
            if self.rest.starts_with(sign) {
                for _ in 0..sign.len() {
                    self.bump();
                }
                return Ok(Token::Sign(sign));
            }
        }
        Err(Diagnostic::new(
            at,
            match c {
                '\'' => "text goes in double quotes".to_string(),
                '*' | '?' => format!("`{c}` is a wildcard only inside quotes"),
                _ => format!("unexpected character `{c}`"),
            },
        ))
    }

    fn number(&mut self, at: Span) -> Result<Token, Diagnostic> {
        let negative = self.rest.starts_with('-');
        if negative {
            self.bump();
        }
        if self.rest.starts_with("0x") || self.rest.starts_with("0X") {
            self.bump();
            self.bump();
            let digits = self.take_while(|c| c.is_alphanumeric());
            return i64::from_str_radix(digits, 16)
                .map(|value| Token::Int(if negative { -value } else { value }))
                .map_err(|_| Diagnostic::new(at, format!("0x{digits} is not a number")));
        }
        let mut digits = self.take_while(|c| c.is_ascii_digit()).to_string();
        // `500ms.count()` cannot be written, so a dot before a digit is a decimal point.
        let decimal =
            self.rest.starts_with('.') && self.rest[1..].starts_with(|c: char| c.is_ascii_digit());
        if decimal {
            self.bump();
            digits.push('.');
            digits.push_str(self.take_while(|c| c.is_ascii_digit()));
        }
        let unit = self.take_while(|c| c.is_alphanumeric() || c == '_');
        let bad = || Diagnostic::new(at, format!("{digits}{unit} is not a number or a duration"));
        let scale = match unit {
            "" => {
                let sign = if negative { "-" } else { "" };
                let text = format!("{sign}{digits}");
                return if decimal {
                    let value = text.parse().ok().filter(|value: &f64| value.is_finite());
                    value.map(Token::Num).ok_or_else(bad)
                } else {
                    text.parse().map(Token::Int).map_err(|_| bad())
                };
            }
            "ms" => MILLISECOND,
            "s" => SECOND,
            "m" => 60 * SECOND,
            _ => {
                let message = format!("{digits}{unit}: durations end in ms, s or m");
                return Err(Diagnostic::new(at, message));
            }
        };
        if negative {
            return Err(Diagnostic::new(at, "a duration cannot be negative"));
        }
        let value: f64 = digits.parse().map_err(|_| bad())?;
        Ok(Token::Duration((value * scale as f64).round() as Micros))
    }

    fn string(&mut self, at: Span) -> Result<Token, Diagnostic> {
        self.bump();
        let mut text = String::new();
        loop {
            let here = self.at;
            match self.bump() {
                None => return Err(Diagnostic::new(at, "this text has no closing quote")),
                Some('"') => return Ok(Token::Str(text)),
                Some('\\') => match self.bump() {
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some('r') => text.push('\r'),
                    Some('"') => text.push('"'),
                    Some(c @ ('\\' | '*' | '?')) => text.extend(['\\', c]),
                    Some('u') => text.push(self.code_point(here)?),
                    Some(c) => {
                        let message = format!("unknown escape `\\{c}`");
                        return Err(Diagnostic::new(here, message));
                    }
                    None => return Err(Diagnostic::new(at, "this text has no closing quote")),
                },
                Some(c) => text.push(c),
            }
        }
    }

    fn code_point(&mut self, at: Span) -> Result<char, Diagnostic> {
        let digits = self
            .rest
            .strip_prefix('{')
            .and_then(|rest| rest.split_once('}'))
            .map(|(digits, _)| digits);
        let c = digits
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .and_then(char::from_u32)
            .ok_or_else(|| Diagnostic::new(at, "write a code point as \\u{1f5d4}"))?;
        self.take_while(|c| c != '}');
        self.bump();
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn tokens(source: &str) -> Vec<Token> {
        let mut tokens: Vec<_> = scan(source).unwrap().into_iter().map(|t| t.0).collect();
        assert_eq!(tokens.pop(), Some(Token::End));
        tokens
    }

    fn error(source: &str) -> String {
        scan(source).unwrap_err().to_string()
    }

    #[test]
    fn signs_and_comments() {
        assert_eq!(
            tokens("a=>b # a=b\n c<>d<=1"),
            [
                Token::Word("a".into()),
                Token::Sign("=>"),
                Token::Word("b".into()),
                Token::Word("c".into()),
                Token::Sign("<>"),
                Token::Word("d".into()),
                Token::Sign("<="),
                Token::Int(1),
            ]
        );
    }

    #[test]
    fn numbers_and_durations() {
        assert_eq!(
            tokens("300ms 1.5s 2m 0x3400021 -10 0.8"),
            [
                Token::Duration(300_000),
                Token::Duration(1_500_000),
                Token::Duration(120_000_000),
                Token::Int(0x3400021),
                Token::Int(-10),
                Token::Num(0.8),
            ]
        );
        assert!(error("300us").contains("ms, s or m"));
        assert!(error("-3s").contains("negative"));
        assert!(error("99999999999999999999").contains("not a number"));
    }

    #[test]
    fn text_keeps_its_case_and_resolves_escapes() {
        assert_eq!(
            tokens(r#""Save \"Main.rs\"?\n" "50\*" "\u{6587}#x""#),
            [
                Token::Str("Save \"Main.rs\"?\n".into()),
                Token::Str(r"50\*".into()),
                Token::Str("文#x".into()),
            ]
        );
        assert_eq!(
            error("a\n  \"open"),
            "line 2:3: this text has no closing quote"
        );
        assert!(error(r#""\q""#).contains("unknown escape"));
        assert!(error("'x'").contains("double quotes"));
    }
}
