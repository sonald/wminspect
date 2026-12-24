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
    Wildcard(regex::Regex, Vec<Step>),
}

/// One part of a wildcard pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// `*`
    Rest,
    /// `?`
    One,
    /// `?` next to a `*`, which it always comes before: together they stand for so many
    /// characters or more.
    More,
    Char(char),
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.literal == other.literal
    }
}

impl Pattern {
    pub fn new(literal: &str) -> Result<Self, String> {
        let mut steps = Vec::new();
        let mut chars = literal.chars();
        while let Some(c) = chars.next() {
            let step = match c {
                '*' => Step::Rest,
                '?' => Step::One,
                '\\' => Step::Char(chars.next().unwrap_or('\\')),
                c => Step::Char(c),
            };
            match (step, steps.last()) {
                (Step::Rest, Some(Step::Rest)) => {}
                (Step::Rest, _) => {
                    let ones = steps.iter_mut().rev();
                    ones.take_while(|step| **step == Step::One)
                        .for_each(|step| *step = Step::More);
                    steps.push(Step::Rest);
                }
                (Step::One, Some(Step::Rest)) => steps.insert(steps.len() - 1, Step::More),
                _ => steps.push(step),
            }
        }
        let kind = if steps.iter().all(|step| matches!(step, Step::Char(_))) {
            Kind::Exact(plain(literal))
        } else {
            let mut regex = String::from(r"(?s)\A");
            for step in &steps {
                match step {
                    Step::Rest => regex.push_str(".*"),
                    Step::One | Step::More => regex.push('.'),
                    Step::Char(c) => regex.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
                }
            }
            regex.push_str(r"\z");
            let regex = regex::Regex::new(&regex);
            Kind::Wildcard(
                regex.map_err(|_| "this pattern is too large".to_string())?,
                steps,
            )
        };
        Ok(Self {
            literal: literal.to_string(),
            kind,
        })
    }

    pub fn matches(&self, text: &str) -> bool {
        match &self.kind {
            Kind::Exact(exact) => exact == text,
            Kind::Wildcard(regex, _) => regex.is_match(text),
        }
    }

    /// The literal it was made from.
    pub fn literal(&self) -> &str {
        &self.literal
    }

    /// The only text it matches, if there is just one.
    pub fn exact(&self) -> Option<&str> {
        match &self.kind {
            Kind::Exact(exact) => Some(exact),
            Kind::Wildcard(..) => None,
        }
    }

    /// Whether it matches every text.
    pub fn is_any(&self) -> bool {
        self.steps() == [Step::Rest]
    }

    /// Whether this matches whatever another wildcard pattern matches.
    pub fn covers(&self, other: &Pattern) -> bool {
        side_by_side(self.steps(), other.steps(), false, |mine, its| {
            mine == its || matches!(mine, Step::One | Step::More) && its != Step::Rest
        })
    }

    /// Whether there is a text that this matches and another wildcard pattern as well.
    pub fn meets(&self, other: &Pattern) -> bool {
        side_by_side(self.steps(), other.steps(), true, |mine, its| {
            mine == its || [mine, its].iter().any(|it| !matches!(it, Step::Char(_)))
        })
    }

    fn steps(&self) -> &[Step] {
        match &self.kind {
            Kind::Exact(_) => &[],
            Kind::Wildcard(_, steps) => steps,
        }
    }
}

/// Whether two patterns come to their end together, going through both step by step. A `*` of
/// the first one takes in as many steps of the other as it likes, whatever they are, and `both`
/// ways round if that is allowed. All other steps go in pairs that have to fit.
fn side_by_side(
    first: &[Step],
    other: &[Step],
    both: bool,
    fits: impl Fn(Step, Step) -> bool,
) -> bool {
    // Whether the rest from here on works out, for one step of the first and each of the other.
    let mut after = vec![false; other.len() + 1];
    for i in (0..=first.len()).rev() {
        let mut here = vec![false; other.len() + 1];
        for j in (0..=other.len()).rev() {
            here[j] = match (first.get(i), other.get(j)) {
                (None, None) => true,
                (Some(Step::Rest), its) => after[j] || its.is_some() && here[j + 1],
                (mine, Some(Step::Rest)) if both => here[j + 1] || mine.is_some() && after[j],
                // Whatever that stands for goes to the `*` behind this one.
                (Some(Step::More), Some(Step::Rest)) => here[j + 1],
                (Some(mine), Some(its)) => fits(*mine, *its) && after[j + 1],
                _ => false,
            };
        }
        after = here;
    }
    after[0]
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

    /// All texts up to a length that three letters make, one of which no pattern names.
    fn texts() -> Vec<String> {
        let mut texts = vec![String::new()];
        let mut from = 0;
        for _ in 0..6 {
            let to = texts.len();
            for number in from..to {
                texts.extend(["a", "b", "#"].map(|c| format!("{}{c}", texts[number])));
            }
            from = to;
        }
        texts
    }

    #[test]
    fn patterns_are_compared_without_a_text() {
        let mut literals = vec![String::new()];
        for number in 0..85 {
            literals.extend(["a", "b", "*", "?"].map(|c| format!("{}{c}", literals[number])));
        }
        let patterns: Vec<Pattern> = literals
            .iter()
            .filter(|literal| literal.contains(['*', '?']))
            .map(|literal| Pattern::new(literal).unwrap())
            .collect();
        let texts = texts();
        let matched: Vec<Vec<bool>> = patterns
            .iter()
            .map(|pattern| texts.iter().map(|text| pattern.matches(text)).collect())
            .collect();
        let (mut covering, mut apart) = (0, 0);
        for (one, mine) in patterns.iter().zip(&matched) {
            assert_eq!(one.is_any(), mine.iter().all(|matches| *matches));
            for (other, its) in patterns.iter().zip(&matched) {
                let place = || format!("{} {}", one.literal, other.literal);
                let mut pairs = mine.iter().zip(its);
                let covers = pairs.clone().all(|(mine, its)| *mine || !its);
                let meets = pairs.any(|(mine, its)| *mine && *its);
                assert_eq!(one.covers(other), covers, "{}", place());
                assert_eq!(one.meets(other), meets, "{}", place());
                covering += u32::from(covers);
                apart += u32::from(!meets);
            }
        }
        assert!(covering > 1000 && apart > 1000, "{covering} {apart}");
    }
}
