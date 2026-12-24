//! String literals. A comparison treats `*` and `?` as wildcards unless they are escaped,
//! so literals keep `\*`, `\?` and `\\` until it is known how they are used.

use std::fmt::Write;

/// A literal as written between the quotes, with the other escapes already resolved.
pub fn plain(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len());
    let mut chars = literal.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    out
}

/// The literal that stands for exactly this text.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '*' | '?') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Source form of a literal, quotes included.
pub fn quote(literal: &str) -> String {
    let mut out = String::from("\"");
    for c in literal.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A comparison with text: exact, or a wildcard pattern for the whole text.
#[derive(Debug, Clone)]
pub struct Pattern {
    literal: String,
    kind: Kind,
}

#[derive(Debug, Clone)]
enum Kind {
    Exact(String),
    Wildcard(regex::Regex),
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.literal == other.literal
    }
}

impl Pattern {
    pub fn new(literal: &str) -> Result<Self, String> {
        let mut regex = String::from(r"(?s)\A");
        let mut wildcard = false;
        let mut chars = literal.chars();
        while let Some(c) = chars.next() {
            let exact = match c {
                '*' => {
                    regex.push_str(".*");
                    wildcard = true;
                    continue;
                }
                '?' => {
                    regex.push('.');
                    wildcard = true;
                    continue;
                }
                '\\' => chars.next().unwrap_or('\\'),
                c => c,
            };
            regex.push_str(&regex::escape(exact.encode_utf8(&mut [0; 4])));
        }
        regex.push_str(r"\z");
        let kind = if wildcard {
            Kind::Wildcard(
                regex::Regex::new(&regex).map_err(|_| "this pattern is too large".to_string())?,
            )
        } else {
            Kind::Exact(plain(literal))
        };
        Ok(Self {
            literal: literal.to_string(),
            kind,
        })
    }

    pub fn matches(&self, text: &str) -> bool {
        match &self.kind {
            Kind::Exact(exact) => exact == text,
            Kind::Wildcard(regex) => regex.is_match(text),
        }
    }

    /// The literal it was made from.
    pub fn literal(&self) -> &str {
        &self.literal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_can_be_escaped() {
        let matches = |literal: &str, text: &str| Pattern::new(literal).unwrap().matches(text);
        assert!(matches("docker*", "docker-compose.yml"));
        assert!(!matches("docker", "docker-compose.yml"));
        assert!(!matches("Docker*", "docker-compose.yml"));
        assert!(matches(r"what\?", "what?"));
        assert!(!matches(r"what\?", "whats"));
        assert!(matches(r"\**", "* unsaved"));
        assert!(!matches(r"\**", "unsaved"));
        assert!(matches(r"C:\\*", r"C:\temp"));
        assert!(matches("?", "文"));
        assert!(matches("[a]", "[a]"));
        for text in [r"a\b*c?", "plain", ""] {
            assert!(matches(&escape(text), text));
            assert_eq!(plain(&escape(text)), text);
        }
    }
}
