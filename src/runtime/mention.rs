//! Whether a window's title names the project. A comparison of two texts, which rules cannot
//! write down themselves. Like the application it is added to events before the engine and
//! the recorder see them, so that it survives when the texts are left out of a recording.

use std::collections::BTreeMap;

use crate::core::facts::{
    EventKind, Fact, Facts, FieldId, Micros, Observation, Reason, Value, WindowEvent, WindowKey,
};

const SOURCE: &str = "window.title, context.project";

#[derive(Default)]
pub struct Mentions {
    /// The project's name and aliases, in lower case. `None` as long as the user has said
    /// nothing about the task.
    names: Option<Vec<String>>,
    titles: BTreeMap<WindowKey, Fact>,
}

impl Mentions {
    /// Add the verdict to an event that brings a title.
    pub fn annotate(&mut self, event: &mut WindowEvent) {
        let Some(key) = event.window else { return };
        if event.kind == EventKind::Destroy {
            self.titles.remove(&key);
        } else if let Some(title) = event.facts.get(&FieldId::WindowTitle) {
            self.titles.insert(key, title.fact.clone());
            let verdict = self.verdict(&title.fact, event.at);
            event.facts.insert(FieldId::MentionsProject, verdict);
        }
    }

    /// Take over what is known about the project. Returns an event for every window that
    /// this makes a difference for.
    pub fn set_context(&mut self, context: &Facts, at: Micros) -> Vec<WindowEvent> {
        let value = |field| context.get(&field).and_then(Observation::value);
        let mut names: Vec<String> = Vec::new();
        names.extend(match value(FieldId::ProjectName) {
            Some(Value::Str(name)) => Some(name.to_string()),
            _ => None,
        });
        if let Some(Value::Set(aliases)) = value(FieldId::ProjectAliases) {
            names.extend(aliases.iter().cloned());
        }
        names.iter_mut().for_each(|name| {
            *name = name.trim().to_lowercase();
        });
        names.retain(|name| !name.is_empty());
        let given = context.values().any(|it| it.value().is_some());
        let before = std::mem::replace(&mut self.names, given.then_some(names));
        let old = Mentions {
            names: before,
            titles: BTreeMap::new(),
        };
        self.titles
            .iter()
            .filter_map(|(&key, title)| {
                let verdict = self.verdict(title, at);
                (verdict.fact != old.verdict(title, at).fact).then(|| WindowEvent {
                    id: 0,
                    at,
                    server_time: None,
                    kind: EventKind::ContextChanged,
                    window: Some(key),
                    facts: Facts::from([(FieldId::MentionsProject, verdict)]),
                    stacking: None,
                })
            })
            .collect()
    }

    fn verdict(&self, title: &Fact, at: Micros) -> Observation {
        let missing = |reason| Observation::missing(reason, SOURCE, at);
        match (&self.names, title) {
            (None, _) => missing(Reason::MissingContext("context.project".to_string())),
            // There is a task, but no project with a name to look for.
            (Some(names), _) if names.is_empty() => missing(Reason::NotSet),
            (Some(names), Fact::Known(title)) => {
                let title = title.as_str().unwrap_or_default().to_lowercase();
                let named = names.iter().any(|name| is_named(&title, name));
                Observation::known(Value::Bool(named), SOURCE, at)
            }
            (_, Fact::Missing(reason)) => missing(reason.clone()),
        }
    }
}

/// Does `name` stand in `title` as a word of its own? `tide` is not in `tidepool`, but it is
/// in `tide-core`, `~/tide/src` and `项目tide笔记`: only letters of scripts with cases, which
/// are the ones that put spaces between words, and digits continue a word.
fn is_named(title: &str, name: &str) -> bool {
    let joins = |c: char| c.is_numeric() || c.is_lowercase() || c.is_uppercase();
    let (first, last) = (name.chars().next(), name.chars().next_back());
    title.match_indices(name).any(|(start, _)| {
        let before = title[..start].chars().next_back();
        let after = title[start + name.len()..].chars().next();
        let continues =
            |a: Option<char>, b: Option<char>| a.is_some_and(joins) && b.is_some_and(joins);
        !continues(before, first) && !continues(last, after)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(xid: u32) -> WindowKey {
        WindowKey {
            session: 1,
            xid,
            generation: 1,
        }
    }

    fn titled(xid: u32, title: Option<&str>) -> WindowEvent {
        let title = match title {
            Some(title) => Observation::known(Value::str(title), "test", 0),
            None => Observation::missing(Reason::NotSet, "test", 0),
        };
        WindowEvent {
            id: 0,
            at: 0,
            server_time: None,
            kind: EventKind::Present,
            window: Some(window(xid)),
            facts: Facts::from([(FieldId::WindowTitle, title)]),
            stacking: None,
        }
    }

    fn project(name: &str, aliases: &[&str]) -> Facts {
        let aliases = aliases.iter().map(|alias| alias.to_string()).collect();
        Facts::from([
            (
                FieldId::ProjectName,
                Observation::known(Value::str(name), "test", 0),
            ),
            (
                FieldId::ProjectAliases,
                Observation::known(Value::Set(aliases), "test", 0),
            ),
        ])
    }

    fn verdict(event: &WindowEvent) -> Fact {
        event.facts[&FieldId::MentionsProject].fact.clone()
    }

    #[test]
    fn a_name_counts_as_a_word_of_its_own() {
        let mut mentions = Mentions::default();
        mentions.set_context(&project("Tide", &["潮汐", " "]), 0);
        let mut named = |title| {
            let mut event = titled(1, Some(title));
            mentions.annotate(&mut event);
            verdict(&event) == Fact::Known(Value::Bool(true))
        };
        for title in [
            "docker-compose.yml — tide",
            "TIDE",
            "cargo test -p tide-core",
            "~/work/tide/src",
            "tide_core.rs",
            "项目tide笔记",
            "新潮汐表 (3)",
            "tidepool, tide",
        ] {
            assert!(named(title), "{title}");
        }
        for title in ["", "tidepool", "Tide2", "riptide", "marée", "tid e"] {
            assert!(!named(title), "{title}");
        }
    }

    #[test]
    fn another_project_is_news_for_the_windows_it_concerns() {
        let mut mentions = Mentions::default();
        let missing = Fact::Missing(Reason::MissingContext("context.project".into()));
        for (xid, title) in [(1, Some("tide")), (2, Some("reef")), (3, None)] {
            let mut event = titled(xid, title);
            mentions.annotate(&mut event);
            assert_eq!(verdict(&event), missing);
        }
        let mut changes = |context| -> Vec<(u32, Fact)> {
            let events = mentions.set_context(&context, 5);
            let changes = events.iter();
            changes
                .map(|event| (event.window.unwrap().xid, verdict(event)))
                .collect()
        };
        let is = |named| Fact::Known(Value::Bool(named));
        let untitled = Fact::Missing(Reason::NotSet);
        assert_eq!(
            changes(project("tide", &[])),
            [(1, is(true)), (2, is(false)), (3, untitled)]
        );
        assert_eq!(changes(project("tide", &["reef"])), [(2, is(true))]);
        assert_eq!(changes(project("tide", &["reef", "atoll"])), []);
        let gone = changes(Facts::new());
        assert!(gone.len() == 3 && gone.iter().all(|(_, fact)| *fact == missing));
        // No title can name a project that has no name.
        let goal = Observation::known(Value::str("find the leak"), "test", 0);
        let nameless = changes(Facts::from([(FieldId::ProjectGoal, goal)]));
        let nothing = Fact::Missing(Reason::NotSet);
        assert!(nameless.len() == 3 && nameless.iter().all(|(_, fact)| *fact == nothing));
    }
}
