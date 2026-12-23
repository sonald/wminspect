//! Adds the application to window events, so that everything after this point, recordings
//! included, works on facts and never needs the index again.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::index::DesktopIndex;
use super::resolve::{Candidate, Identity, Resolution, Role, resolve};
use crate::core::facts::{
    EventKind, Facts, FieldId, FieldSet, Micros, Observation, Value, WindowEvent, WindowKey,
    merge_facts,
};

/// Fields that decide which application a window belongs to.
const IDENTITY_FIELDS: [FieldId; 8] = [
    FieldId::WindowKind,
    FieldId::WmKdeFile,
    FieldId::WmGtkId,
    FieldId::WmInstance,
    FieldId::WmClass,
    FieldId::WmHost,
    FieldId::WmTransientFor,
    FieldId::WmPid,
];

const MAX_KNOWN: usize = 1024;

pub struct AppLinker {
    index: Arc<DesktopIndex>,
    host: String,
    /// Identity fields and the last `app.*` facts of every live window.
    windows: BTreeMap<WindowKey, Facts>,
    /// Many windows of one application ask the same question.
    known: HashMap<Identity, Resolution>,
}

impl AppLinker {
    /// `host` is the name of this machine; clients that report another one are remote.
    pub fn new(index: Arc<DesktopIndex>, host: impl Into<String>) -> Self {
        Self {
            index,
            host: host.into(),
            windows: BTreeMap::new(),
            known: HashMap::new(),
        }
    }

    pub fn index(&self) -> &Arc<DesktopIndex> {
        &self.index
    }

    /// Add what the event changes about the application of its window.
    pub fn annotate(&mut self, event: &mut WindowEvent) {
        let Some(key) = event.window else { return };
        if event.kind == EventKind::Destroy {
            self.windows.remove(&key);
            return;
        }
        if event.kind == EventKind::ActiveWindowChanged {
            return;
        }
        let relevant: FieldSet = IDENTITY_FIELDS.into_iter().collect();
        let identity: Facts = event
            .facts
            .iter()
            .filter(|(field, _)| relevant.contains(**field))
            .map(|(&field, observation)| (field, observation.clone()))
            .collect();
        let new = !self.windows.contains_key(&key);
        let changed = merge_facts(self.windows.entry(key).or_default(), &identity);
        if new || !changed.is_empty() {
            event.facts.extend(self.link(key, event.at));
        }
    }

    /// Switch to a new index. Returns the windows whose application changed with it.
    pub fn set_index(&mut self, index: Arc<DesktopIndex>, at: Micros) -> Vec<WindowEvent> {
        self.index = index;
        self.known.clear();
        let keys: Vec<WindowKey> = self.windows.keys().copied().collect();
        keys.into_iter()
            .filter_map(|key| {
                let before = self.windows[&key].clone();
                let facts = self.link(key, at);
                // A new index version alone is not news about a window.
                let differs = facts
                    .iter()
                    .any(|(field, new)| before.get(field).map(|old| &old.fact) != Some(&new.fact));
                differs.then_some(WindowEvent {
                    id: 0,
                    at,
                    server_time: None,
                    kind: EventKind::AppsChanged,
                    window: Some(key),
                    facts,
                    stacking: None,
                })
            })
            .collect()
    }

    /// Resolve one window and return the `app.*` facts that are new.
    fn link(&mut self, key: WindowKey, at: Micros) -> Facts {
        let identity = self.identity(key);
        // Forgetting costs a repeated lookup; a monitor can run for weeks.
        if self.known.len() >= MAX_KNOWN {
            self.known.clear();
        }
        let index = &self.index;
        let resolution = self
            .known
            .entry(identity)
            .or_insert_with_key(|identity| resolve(index, identity));
        let facts = resolution.facts(at);
        let stored = self.windows.get_mut(&key).unwrap();
        let changed = merge_facts(stored, &facts);
        facts
            .into_iter()
            .filter(|(field, _)| changed.contains(*field))
            .collect()
    }

    fn identity(&self, key: WindowKey) -> Identity {
        let facts = &self.windows[&key];
        let value = |field| facts.get(&field).and_then(Observation::value);
        let text = |field| value(field).and_then(Value::as_str).map(str::to_string);
        let host = text(FieldId::WmHost);
        let frame = value(FieldId::WindowKind) == Some(&Value::sym("frame"));
        Identity {
            role: if frame {
                Role::Decoration
            } else {
                Role::Window
            },
            kde_file: text(FieldId::WmKdeFile),
            gtk_id: text(FieldId::WmGtkId),
            instance: text(FieldId::WmInstance),
            class: text(FieldId::WmClass),
            remote: host.is_some_and(|host| !same_host(&host, &self.host)),
            related: self.related(key),
        }
    }

    /// Applications of the window it is transient for and of windows of the same process.
    fn related(&self, key: WindowKey) -> Vec<Candidate> {
        let own = &self.windows[&key];
        let value = |facts: &Facts, field| facts.get(&field).and_then(Observation::value).cloned();
        let parent = value(own, FieldId::WmTransientFor);
        // Process ids mean something only next to the machine they belong to.
        let process = |facts: &Facts| {
            let pid = value(facts, FieldId::WmPid)?;
            Some((pid.to_string(), value(facts, FieldId::WmHost)?.to_string()))
        };
        let own_process = process(own);
        let mut found = Vec::new();
        for (other, facts) in self.windows.iter().filter(|(other, _)| **other != key) {
            let Some(Value::Str(app)) = value(facts, FieldId::AppId) else {
                continue;
            };
            let relation = if parent == Some(Value::Id(other.xid)) {
                format!("transient for 0x{:x}", other.xid)
            } else if own_process.is_some() && process(facts) == own_process {
                format!("same process as 0x{:x}", other.xid)
            } else {
                continue;
            };
            found.push(Candidate {
                id: app,
                evidence: relation,
            });
        }
        found.sort_by_key(|candidate| !candidate.evidence.starts_with("transient"));
        found
    }
}

/// Clients report a short name, a full one or `localhost`.
fn same_host(a: &str, b: &str) -> bool {
    let short = |name: &str| name.split('.').next().unwrap_or(name).to_lowercase();
    let is_short = |name: &str| !name.contains('.');
    a.eq_ignore_ascii_case(b)
        || short(a) == "localhost"
        || ((is_short(a) || is_short(b)) && short(a) == short(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::facts::{Fact, Reason};
    use std::path::Path;

    fn index(dir: &Path, files: &[(&str, &str)]) -> Arc<DesktopIndex> {
        std::fs::create_dir_all(dir.join("applications")).unwrap();
        for (file, extra) in files {
            let body = format!("[Desktop Entry]\nType=Application\nName={file}\n{extra}\n");
            std::fs::write(dir.join("applications").join(file), body).unwrap();
        }
        Arc::new(DesktopIndex::build(&[dir.to_path_buf()], &[]))
    }

    fn event(xid: u32, kind: EventKind, facts: &[(FieldId, Value)]) -> WindowEvent {
        WindowEvent {
            id: 0,
            at: 1,
            server_time: None,
            kind,
            window: Some(WindowKey {
                session: 1,
                xid,
                generation: 1,
            }),
            facts: facts
                .iter()
                .map(|(field, value)| (*field, Observation::known(value.clone(), "test", 1)))
                .collect(),
            stacking: None,
        }
    }

    fn app(event: &WindowEvent) -> &Fact {
        &event.facts[&FieldId::AppId].fact
    }

    #[test]
    fn only_changes_of_identity_ask_again() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            ("a.desktop", "StartupWMClass=a"),
            ("b.desktop", "StartupWMClass=b"),
        ];
        let mut linker = AppLinker::new(index(dir.path(), &files), "here");
        let class = |name| [(FieldId::WmInstance, Value::str(name))];
        let mut created = event(1, EventKind::Create, &class("a"));
        linker.annotate(&mut created);
        assert_eq!(app(&created), &Fact::Known(Value::str("a.desktop")));

        let mut moved = event(1, EventKind::Configure, &[(FieldId::GeomX, Value::Int(9))]);
        linker.annotate(&mut moved);
        assert_eq!(moved.facts.len(), 1);

        let mut renamed = event(1, EventKind::PropertyChanged, &class("b"));
        linker.annotate(&mut renamed);
        assert_eq!(app(&renamed), &Fact::Known(Value::str("b.desktop")));
        // What stayed the same is not repeated.
        assert!(!renamed.facts.contains_key(&FieldId::AppStatus));
    }

    #[test]
    fn a_new_index_touches_only_the_windows_it_concerns() {
        let dir = tempfile::tempdir().unwrap();
        let first = index(dir.path(), &[("a.desktop", "StartupWMClass=a")]);
        let mut linker = AppLinker::new(first, "here");
        for (xid, name) in [(1, "a"), (2, "b")] {
            let class = [(FieldId::WmInstance, Value::str(name))];
            linker.annotate(&mut event(xid, EventKind::Create, &class));
        }
        let second = index(dir.path(), &[("b.desktop", "StartupWMClass=b")]);
        let events = linker.set_index(second, 5);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].window.unwrap().xid, 2);
        assert_eq!(events[0].kind, EventKind::AppsChanged);
        assert_eq!(app(&events[0]), &Fact::Known(Value::str("b.desktop")));
    }

    #[test]
    fn relations_are_hints_and_other_hosts_are_not_matched() {
        let dir = tempfile::tempdir().unwrap();
        let index = index(dir.path(), &[("a.desktop", "StartupWMClass=a")]);
        let mut linker = AppLinker::new(index, "here.example.org");
        let class = (FieldId::WmInstance, Value::str("a"));
        linker.annotate(&mut event(
            1,
            EventKind::Create,
            std::slice::from_ref(&class),
        ));
        let parent = [(FieldId::WmTransientFor, Value::Id(1))];
        let mut dialog = event(2, EventKind::Create, &parent);
        linker.annotate(&mut dialog);
        assert_eq!(
            app(&dialog),
            &Fact::Missing(Reason::App("unresolved".into()))
        );
        assert_eq!(
            dialog.facts[&FieldId::AppAlternatives].value(),
            Some(&Value::Set(vec!["a.desktop [transient for 0x1]".into()]))
        );
        for (xid, host, matched) in [(3, "here", true), (4, "there", false)] {
            let facts = [class.clone(), (FieldId::WmHost, Value::str(host))];
            let mut created = event(xid, EventKind::Create, &facts);
            linker.annotate(&mut created);
            assert_eq!(matches!(app(&created), Fact::Known(_)), matched, "{host}");
        }
    }
}
