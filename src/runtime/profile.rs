//! What is known about models: how their answers to a question compared with the right ones.
//!
//! The rules cannot know who will answer, and the numbers of two models do not mean the
//! same. What depends on the model is therefore kept here, by its name and by the exact
//! question, and nothing is taken for granted about a model that nobody has measured.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::dsl::v2::ast::Ask;
use crate::dsl::v2::check::{Compiled, CompiledQuery};

/// By the name a model gives itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub models: BTreeMap<String, Vec<Record>>,
}

/// How a model did on one question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub ask: Ask,
    pub question: String,
    /// For `choose`, in any order.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub options: BTreeSet<String>,
    pub inputs: BTreeSet<String>,
    /// The scores people gave where this model gave its own, as points with straight lines
    /// between them. Empty when the cases do not show it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scale: Vec<(f64, f64)>,
    /// How many of the answers to `choose` and `decide` were right, by their confidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<Share>,
    /// From this confidence on, enough answers were right to hide a window on the word of
    /// this model. `None` when the cases do not show that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hides_from: Option<f64>,
}

/// Between these two confidences, the share of right answers is hardly less than `least` and
/// hardly more than `most`. A few answers say little, and then the two are far apart.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub from: f64,
    pub to: f64,
    pub least: f64,
    pub most: f64,
}

impl Record {
    /// How likely an answer is right: what the model says itself, corrected only as far as
    /// the cases contradict it.
    pub fn share(&self, confidence: f64) -> f64 {
        let below = self.shares.iter().rfind(|share| share.from <= confidence);
        let above = self.shares.iter().find(|share| share.to >= confidence);
        confidence
            .max(below.map_or(0.0, |share| share.least))
            .min(above.map_or(1.0, |share| share.most))
    }

    /// What a score of this model means.
    pub fn meaning(&self, score: f64) -> Option<f64> {
        let (first, last) = (self.scale.first()?, self.scale.last()?);
        if score <= first.0 {
            return Some(first.1);
        }
        let pairs = self.scale.windows(2);
        let around = pairs
            .map(|pair| (pair[0], pair[1]))
            .find(|(_, b)| score <= b.0);
        Some(around.map_or(last.1, |(a, b)| {
            a.1 + (b.1 - a.1) * (score - a.0) / (b.0 - a.0)
        }))
    }

    /// Numbers are shares, and more never means less.
    fn is_sound(&self) -> bool {
        let numbers = self.scale.iter().flat_map(|(from, to)| [from, to]);
        let shares = self.shares.iter();
        let shares = shares.flat_map(|it| [&it.from, &it.to, &it.least, &it.most]);
        let mut numbers = numbers.chain(shares).chain(&self.hides_from);
        numbers.all(|number| (0.0..=1.0).contains(number))
            && self
                .shares
                .iter()
                .all(|share| share.from <= share.to && share.least <= share.most)
            && self.shares.windows(2).all(|pair| {
                pair[0].to < pair[1].from
                    && pair[0].least <= pair[1].least
                    && pair[0].most <= pair[1].most
            })
            && self
                .scale
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0 && pair[0].1 <= pair[1].1)
    }

    fn is_about(&self, query: &CompiledQuery) -> bool {
        let options: BTreeSet<&String> = query.options.iter().collect();
        let inputs: BTreeSet<&String> = query.inputs.iter().map(|input| &input.name).collect();
        self.ask == query.ask
            && self.question == query.prompt
            && self.options.iter().eq(options)
            && self.inputs.iter().eq(inputs)
    }
}

impl Profile {
    /// `None` when there is no such file.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        let profile: Self =
            serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        if let Some(record) = profile.models.values().flatten().find(|it| !it.is_sound()) {
            let question = &record.question;
            return Err(format!(
                "{}: the numbers for {question:?} make no sense",
                path.display()
            ));
        }
        Ok(Some(profile))
    }

    pub fn of(&self, model: &str, query: &CompiledQuery) -> Option<&Record> {
        let records = self.models.get(model)?;
        records.iter().find(|record| record.is_about(query))
    }

    /// Only what concerns these rules.
    pub fn retain(&mut self, program: &Compiled) {
        for records in self.models.values_mut() {
            records.retain(|record| program.queries().any(|query| record.is_about(query)));
        }
        self.models.retain(|_, records| !records.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::v2::{check, parse};

    #[test]
    fn numbers_between_the_points_lie_on_a_line() {
        let record = |scale: &[(f64, f64)]| Record {
            ask: Ask::Score,
            question: String::new(),
            options: BTreeSet::new(),
            inputs: BTreeSet::new(),
            scale: scale.to_vec(),
            shares: Vec::new(),
            hides_from: None,
        };
        let known = record(&[(0.2, 0.1), (0.4, 0.5), (0.6, 0.5), (0.7, 0.9)]);
        for (number, meaning) in [
            (0.0, 0.1),
            (0.2, 0.1),
            (0.3, 0.3),
            (0.5, 0.5),
            (0.65, 0.7),
            (0.7, 0.9),
            (1.0, 0.9),
        ] {
            let found = known.meaning(number).unwrap();
            assert!((found - meaning).abs() < 1e-9, "{number}: {found}");
        }
        assert_eq!(record(&[(0.5, 0.3)]).meaning(0.9), Some(0.3));
        assert_eq!(record(&[]).meaning(0.5), None);

        assert!(known.is_sound() && record(&[]).is_sound());
        for scale in [
            [(0.2, 0.5), (0.4, 0.4)],
            [(0.4, 0.1), (0.4, 0.2)],
            [(0.2, 0.5), (0.4, 1.5)],
            [(f64::NAN, 0.5), (0.4, 0.6)],
        ] {
            assert!(!record(&scale).is_sound(), "{scale:?}");
        }
    }

    #[test]
    fn a_confidence_moves_only_as_far_as_the_cases_force_it() {
        let share = |from, to, least, most| Share {
            from,
            to,
            least,
            most,
        };
        let record = |shares: &[Share]| Record {
            ask: Ask::Decide,
            question: String::new(),
            options: BTreeSet::new(),
            inputs: BTreeSet::new(),
            scale: Vec::new(),
            shares: shares.to_vec(),
            hides_from: None,
        };
        let known = record(&[share(0.2, 0.3, 0.1, 0.5), share(0.5, 0.6, 0.7, 0.9)]);
        assert!(known.is_sound());
        for (confidence, expected) in [
            // Nothing against it.
            (0.05, 0.05),
            (0.25, 0.25),
            (0.4, 0.4),
            // Always right more often than it says, also when it is surer still.
            (0.5, 0.7),
            (0.65, 0.7),
            (0.95, 0.95),
        ] {
            assert_eq!(known.share(confidence), expected, "{confidence}");
        }
        let boaster = record(&[share(0.8, 0.9, 0.1, 0.4)]);
        assert_eq!(boaster.share(0.85), 0.4);
        // Being less sure does not make it any better.
        assert_eq!(boaster.share(0.6), 0.4);
        assert_eq!(boaster.share(0.95), 0.95);
        assert_eq!(record(&[]).share(0.6), 0.6);

        for shares in [
            [share(0.2, 0.5, 0.1, 0.5), share(0.5, 0.6, 0.2, 0.6)],
            [share(0.2, 0.3, 0.3, 0.5), share(0.5, 0.6, 0.2, 0.6)],
            [share(0.2, 0.3, 0.1, 0.7), share(0.5, 0.6, 0.2, 0.6)],
            [share(0.2, 0.3, 0.5, 0.4), share(0.5, 0.6, 0.5, 0.6)],
            [share(0.3, 0.2, 0.1, 0.5), share(0.5, 0.6, 0.2, 0.6)],
            [share(0.2, 0.3, 0.1, 0.5), share(0.5, 0.6, 0.2, 1.6)],
        ] {
            assert!(!record(&shares).is_sound(), "{shares:?}");
        }
    }

    #[test]
    fn a_record_is_about_one_question_in_its_words() {
        let compile = |source: &str| {
            let program = parse(&format!("version 2; {source}")).unwrap();
            check::compile(&program).unwrap()
        };
        let ask = |text: &str, inputs: &str, options: &str| {
            compile(&format!(
                "enum K {{ {options} }}
                 decision k: K = choose(\"{text}\", inputs=[{inputs}], options=K);"
            ))
        };
        let profile: Profile = serde_json::from_str(
            r#"{"models": {"m": [{"ask": "choose", "question": "which", "options": ["b", "a"],
                "inputs": ["window.title", "wm.class"], "cases": 30, "hides_from": 0.7}]}}"#,
        )
        .unwrap();
        let known = |program: &Compiled, model: &str| {
            let query = program.queries().next().unwrap();
            profile.of(model, query).is_some()
        };
        let same = ask("which", "wm.class, window.title", "a, b");
        assert!(known(&same, "m") && !known(&same, "n"));
        // Another text, another input or another way out makes it another question.
        assert!(!known(
            &ask("which one", "wm.class, window.title", "a, b"),
            "m"
        ));
        assert!(!known(&ask("which", "window.title", "a, b"), "m"));
        assert!(!known(
            &ask("which", "wm.class, window.title", "a, b, c"),
            "m"
        ));

        let mut kept = profile.clone();
        kept.retain(&same);
        assert_eq!(kept, profile);
        kept.retain(&compile("window.title=\"a\": pin;"));
        assert_eq!(kept, Profile::default());
    }
}
