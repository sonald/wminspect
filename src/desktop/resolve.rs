//! Which application a window belongs to.
//!
//! Evidence is tried from strong to weak, and only a single result at a strong level
//! counts as a match. Everything else is reported as candidates: this is a debugging
//! tool, so a conflict is a finding and not something to paper over.
//!
//! `matched` means that the policy found exactly one entry. Windows can claim to be
//! anything, so it never justifies trusting them.

use std::path::Path;
use std::sync::Arc;

use super::index::{DesktopEntry, DesktopIndex};
use crate::core::facts::{Facts, FieldId, Micros, Observation, Reason, Value};

/// What a window says about itself, plus what is known about its surroundings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Identity {
    pub role: Role,
    pub kde_file: Option<String>,
    pub gtk_id: Option<String>,
    pub instance: Option<String>,
    pub class: Option<String>,
    /// The client runs on another machine, whose applications are not indexed here.
    pub remote: bool,
    /// Applications of related windows, with the relation. Hints only.
    pub related: Vec<Candidate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Role {
    #[default]
    Window,
    /// The root window or a decoration frame, which belong to no application.
    Decoration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppStatus {
    Matched,
    Ambiguous,
    Unresolved,
    /// The window names its entry, but it is not installed.
    EntryMissing,
    NotApplicable,
}

impl AppStatus {
    pub fn name(self) -> &'static str {
        match self {
            AppStatus::Matched => "matched",
            AppStatus::Ambiguous => "ambiguous",
            AppStatus::Unresolved => "unresolved",
            AppStatus::EntryMissing => "entry_missing",
            AppStatus::NotApplicable => "not_applicable",
        }
    }
}

/// An entry that some evidence points to without settling the matter.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Candidate {
    pub id: String,
    pub evidence: String,
}

impl std::fmt::Display for Candidate {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} [{}]", self.id, self.evidence)
    }
}

#[derive(Debug, Clone)]
pub struct Resolution {
    pub status: AppStatus,
    pub entry: Option<Arc<DesktopEntry>>,
    /// Which evidence decided, for example `StartupWMClass(instance)`.
    pub source: String,
    /// What the window declared there.
    pub observed: Option<String>,
    pub alternatives: Vec<Candidate>,
    pub index_version: String,
}

const KDE: &str = "_KDE_NET_WM_DESKTOP_FILE";
const GTK: &str = "_GTK_APPLICATION_ID";

pub fn resolve(index: &DesktopIndex, identity: &Identity) -> Resolution {
    let mut resolution = Resolution {
        status: AppStatus::Unresolved,
        entry: None,
        source: String::new(),
        observed: None,
        alternatives: Vec::new(),
        index_version: index.version().to_string(),
    };
    if identity.role == Role::Decoration {
        resolution.status = AppStatus::NotApplicable;
        return resolution;
    }

    let explicit: Vec<Lookup> = [(KDE, &identity.kde_file), (GTK, &identity.gtk_id)]
        .into_iter()
        .filter_map(|(property, id)| {
            let id = id.as_deref().filter(|id| !id.is_empty())?;
            Some(Lookup::new(property, id, by_declared_id(index, id)))
        })
        .collect();
    let startup: Vec<Lookup> = [("instance", &identity.instance), ("class", &identity.class)]
        .into_iter()
        .filter_map(|(part, value)| {
            let value = value.as_deref().filter(|value| !value.is_empty())?;
            let found = index.by_startup_class(value);
            Some(Lookup::new(
                &format!("StartupWMClass({part})"),
                value,
                found,
            ))
        })
        .collect();

    if identity.remote {
        resolution.source = "WM_CLIENT_MACHINE(other host)".to_string();
    } else if !explicit.is_empty() {
        resolution.decide_explicit(&explicit);
    } else if let Some(first) = startup.iter().find(|lookup| !lookup.found.is_empty()) {
        resolution.source = first.evidence.clone();
        resolution.observed = Some(first.observed.clone());
        // Some applications install a second entry that menus do not show, as Chrome does
        // under the name portals know it by.
        let mut found = first.found.clone();
        if found.iter().filter(|entry| !entry.no_display).count() == 1 {
            found.retain(|entry| !entry.no_display);
        }
        match found.as_slice() {
            [entry] => resolution.accept(entry.clone()),
            several => {
                resolution.status = AppStatus::Ambiguous;
                resolution.suggest(several, &first.evidence);
            }
        }
    }

    // Whatever weaker evidence says differently belongs in the explanation. Guesses are
    // only worth showing while nothing has been decided.
    for lookup in explicit.iter().chain(&startup) {
        resolution.suggest(&lookup.found, &lookup.evidence);
    }
    if !matches!(resolution.status, AppStatus::Matched | AppStatus::Ambiguous) {
        for (entry, evidence) in guesses(index, identity) {
            resolution.suggest(&[entry], evidence);
        }
        for related in &identity.related {
            resolution.add(related.clone());
        }
    }
    resolution
}

struct Lookup {
    evidence: String,
    observed: String,
    found: Vec<Arc<DesktopEntry>>,
}

impl Lookup {
    fn new(evidence: &str, observed: &str, found: Vec<Arc<DesktopEntry>>) -> Self {
        Self {
            evidence: evidence.to_string(),
            observed: observed.to_string(),
            found,
        }
    }
}

impl Resolution {
    /// Declared ids decide alone: a window that names its entry is not matched to another
    /// one by its class, even when the entry is not installed.
    fn decide_explicit(&mut self, declared: &[Lookup]) {
        let join = |part: fn(&Lookup) -> &str, lookups: &[&Lookup]| {
            let mut parts: Vec<&str> = lookups.iter().map(|lookup| part(lookup)).collect();
            parts.dedup();
            parts.join(" + ")
        };
        let usable: Vec<&Lookup> = declared.iter().filter(|l| !l.found.is_empty()).collect();
        let decisive = if usable.is_empty() {
            declared.iter().collect()
        } else {
            usable
        };
        self.source = join(|lookup| &lookup.evidence, &decisive);
        self.observed = Some(join(|lookup| &lookup.observed, &decisive));

        let mut entries: Vec<&Arc<DesktopEntry>> = Vec::new();
        for entry in decisive.iter().flat_map(|lookup| &lookup.found) {
            if !entries.contains(&entry) {
                entries.push(entry);
            }
        }
        match entries.as_slice() {
            [] => self.status = AppStatus::EntryMissing,
            [entry] => {
                self.accept((*entry).clone());
                for lookup in declared.iter().filter(|l| l.found.is_empty()) {
                    self.add(Candidate {
                        id: lookup.observed.clone(),
                        evidence: format!("{}, not installed", lookup.evidence),
                    });
                }
            }
            _ => self.status = AppStatus::Ambiguous,
        }
    }

    fn accept(&mut self, entry: Arc<DesktopEntry>) {
        self.status = AppStatus::Matched;
        self.entry = Some(entry);
    }

    fn suggest(&mut self, entries: &[Arc<DesktopEntry>], evidence: &str) {
        let twice = |id: &str| entries.iter().filter(|entry| entry.id == id).count() > 1;
        for entry in entries {
            if self.entry.as_ref().is_some_and(|chosen| chosen == entry) {
                continue;
            }
            // Two files with one id are told apart by their paths.
            let id = if twice(&entry.id) {
                format!("{} ({})", entry.id, entry.path.display())
            } else {
                entry.id.clone()
            };
            self.add(Candidate {
                id,
                evidence: evidence.to_string(),
            });
        }
    }

    fn add(&mut self, candidate: Candidate) {
        if !self.alternatives.iter().any(|old| old.id == candidate.id) {
            self.alternatives.push(candidate);
        }
    }

    /// The `app.*` fields, with the evidence and the index version as their source.
    pub fn facts(&self, at: Micros) -> Facts {
        let source = match (self.source.as_str(), self.status) {
            (_, AppStatus::NotApplicable) => "window kind".to_string(),
            ("", _) => format!("index {}", self.index_version),
            (evidence, _) => format!("{evidence}, index {}", self.index_version),
        };
        let missing = Reason::App(self.status.name().to_string());
        let mut facts = Facts::new();
        let mut put = |field, value: Option<Value>, reason: &Reason| {
            let observation = match value {
                Some(value) => Observation::known(value, source.clone(), at),
                None => Observation::missing(reason.clone(), source.clone(), at),
            };
            facts.insert(field, observation);
        };
        put(
            FieldId::AppStatus,
            Some(Value::sym(self.status.name())),
            &missing,
        );

        let entry = self.entry.as_deref();
        // An entry without a comment is a different gap than having no entry.
        let gap = if entry.is_some() {
            &Reason::NotSet
        } else {
            &missing
        };
        let text = |part: fn(&DesktopEntry) -> Option<&String>| {
            entry.and_then(part).map(|text| Value::str(text.as_str()))
        };
        let set = |part: fn(&DesktopEntry) -> &Vec<String>| {
            entry
                .map(part)
                .filter(|items| !items.is_empty())
                .map(|items| Value::Set(items.clone()))
        };
        put(FieldId::AppId, text(|e| Some(&e.id)), gap);
        put(FieldId::AppName, text(|e| e.name.as_ref()), gap);
        put(
            FieldId::AppGenericName,
            text(|e| e.generic_name.as_ref()),
            gap,
        );
        put(FieldId::AppComment, text(|e| e.comment.as_ref()), gap);
        put(FieldId::AppIcon, text(|e| e.icon.as_ref()), gap);
        put(FieldId::AppCategories, set(|e| &e.categories), gap);
        put(FieldId::AppKeywords, set(|e| &e.keywords), gap);
        let path = entry.map(|e| Value::str(e.path.to_string_lossy()));
        put(FieldId::AppPath, path, gap);

        let evidence = Some(&self.source).filter(|source| !source.is_empty());
        put(
            FieldId::AppSource,
            evidence.map(|source| Value::str(source.as_str())),
            &Reason::NotSet,
        );
        put(
            FieldId::AppObserved,
            self.observed.as_ref().map(|text| Value::str(text.as_str())),
            &Reason::NotSet,
        );
        let alternatives: Vec<String> =
            self.alternatives.iter().map(Candidate::to_string).collect();
        put(
            FieldId::AppAlternatives,
            Some(alternatives).filter(|a| !a.is_empty()).map(Value::Set),
            &Reason::NotSet,
        );
        facts
    }
}

/// `_KDE_NET_WM_DESKTOP_FILE` and `_GTK_APPLICATION_ID` name an entry with or without its
/// suffix. A path is compared with the paths already indexed and never opened.
fn by_declared_id(index: &DesktopIndex, declared: &str) -> Vec<Arc<DesktopEntry>> {
    if declared.contains('/') {
        let found = index.by_path(Path::new(declared));
        if !found.is_empty() || declared.ends_with(".desktop") {
            return found;
        }
        return index.by_path(Path::new(&format!("{declared}.desktop")));
    }
    let found = index.by_id(declared);
    if !found.is_empty() || declared.ends_with(".desktop") {
        return found;
    }
    index.by_id(&format!("{declared}.desktop"))
}

/// Similar names. Good enough to show, not good enough to act on.
fn guesses<'a>(
    index: &'a DesktopIndex,
    identity: &'a Identity,
) -> impl Iterator<Item = (Arc<DesktopEntry>, &'static str)> + 'a {
    fn fold(text: &str) -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    }
    let declared = [&identity.kde_file, &identity.gtk_id]
        .into_iter()
        .flatten()
        .map(|id| id.rsplit('/').next().unwrap_or(id))
        .map(|id| id.strip_suffix(".desktop").unwrap_or(id));
    let clues: Vec<String> = [&identity.instance, &identity.class]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .chain(declared)
        .map(fold)
        .filter(|clue| !clue.is_empty())
        .collect();

    let like = move |text: &str| clues.contains(&fold(text));
    let by_class = like.clone();
    let class = index
        .entries()
        .iter()
        .filter(move |entry| entry.startup_wm_class.as_deref().is_some_and(&by_class))
        .map(|entry| (entry.clone(), "StartupWMClass, other spelling"));
    let name = index
        .entries()
        .iter()
        .filter(move |entry| {
            let stem = entry.id.strip_suffix(".desktop").unwrap_or(&entry.id);
            like(stem) || stem.rsplit('.').next().is_some_and(&like)
        })
        .map(|entry| (entry.clone(), "similar file name"));
    class.chain(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// (file, extra lines)
    fn index(files: &[(&str, &str)]) -> (TempDir, DesktopIndex) {
        let dir = TempDir::new().unwrap();
        for (file, extra) in files {
            let path = dir.path().join("applications").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let body = format!("[Desktop Entry]\nType=Application\nName={file}\n{extra}\n");
            fs::write(path, body).unwrap();
        }
        let index = DesktopIndex::build(&[dir.path().to_path_buf()], &[]);
        (dir, index)
    }

    fn class(instance: &str, class: &str) -> Identity {
        Identity {
            instance: Some(instance.to_string()),
            class: Some(class.to_string()),
            ..Default::default()
        }
    }

    fn matched(resolution: &Resolution) -> Option<&str> {
        assert_eq!(
            resolution.entry.is_some(),
            resolution.status == AppStatus::Matched
        );
        resolution.entry.as_ref().map(|entry| entry.id.as_str())
    }

    fn alternatives(resolution: &Resolution) -> Vec<String> {
        resolution
            .alternatives
            .iter()
            .map(Candidate::to_string)
            .collect()
    }

    /// Section 5: a web app that shares its class with the browser it runs in.
    #[test]
    fn the_instance_wins_over_the_shared_class() {
        let files = [
            ("chromium.desktop", "StartupWMClass=Chromium"),
            ("notes.desktop", "StartupWMClass=crx_notes"),
        ];
        let (_dir, index) = index(&files);
        let found = resolve(&index, &class("crx_notes", "Chromium"));
        assert_eq!(matched(&found), Some("notes.desktop"));
        assert_eq!(found.source, "StartupWMClass(instance)");
        assert_eq!(found.observed.as_deref(), Some("crx_notes"));
        assert_eq!(
            alternatives(&found),
            ["chromium.desktop [StartupWMClass(class)]"]
        );
        // A plain browser window falls through to the class.
        let browser = resolve(&index, &class("chromium", "Chromium"));
        assert_eq!(matched(&browser), Some("chromium.desktop"));
        assert_eq!(browser.source, "StartupWMClass(class)");
    }

    #[test]
    fn duplicate_startup_classes_are_ambiguous_in_any_order() {
        let files = [
            ("zeta.desktop", "StartupWMClass=crx_notes"),
            ("alpha.desktop", "StartupWMClass=crx_notes"),
            ("chromium.desktop", "StartupWMClass=Chromium"),
        ];
        let mut reversed = files;
        reversed.reverse();
        let results: Vec<_> = [files, reversed]
            .iter()
            .map(|files| {
                let (_dir, index) = index(files);
                let found = resolve(&index, &class("crx_notes", "Chromium"));
                assert_eq!(found.status, AppStatus::Ambiguous);
                assert!(found.entry.is_none());
                alternatives(&found)
            })
            .collect();
        assert_eq!(
            results[0],
            [
                "alpha.desktop [StartupWMClass(instance)]",
                "zeta.desktop [StartupWMClass(instance)]",
                "chromium.desktop [StartupWMClass(class)]"
            ]
        );
        assert_eq!(results[0], results[1]);
    }

    #[test]
    fn a_second_entry_that_menus_do_not_show_gives_way() {
        let hidden = "StartupWMClass=google-chrome\nNoDisplay=true";
        let files = [
            ("com.google.Chrome.desktop", hidden),
            ("google-chrome.desktop", "StartupWMClass=google-chrome"),
        ];
        let browser = class("google-chrome", "Google-chrome");
        let (_dir, both) = index(&files);
        let found = resolve(&both, &browser);
        assert_eq!(matched(&found), Some("google-chrome.desktop"));
        assert_eq!(
            alternatives(&found),
            ["com.google.Chrome.desktop [StartupWMClass(instance)]"]
        );
        let (_dir, alone) = index(&files[..1]);
        let found = resolve(&alone, &browser);
        assert_eq!(matched(&found), Some("com.google.Chrome.desktop"));
    }

    #[test]
    fn conflicting_declared_ids_are_ambiguous() {
        let (_dir, index) = index(&[("org.a.A.desktop", ""), ("org.b.B.desktop", "")]);
        let declared = |kde: &str, gtk: &str| Identity {
            kde_file: Some(kde.to_string()),
            gtk_id: Some(gtk.to_string()),
            ..Default::default()
        };
        let conflict = resolve(&index, &declared("org.a.A", "org.b.B"));
        assert_eq!(conflict.status, AppStatus::Ambiguous);
        assert_eq!(
            alternatives(&conflict),
            [
                "org.a.A.desktop [_KDE_NET_WM_DESKTOP_FILE]",
                "org.b.B.desktop [_GTK_APPLICATION_ID]"
            ]
        );

        let agree = resolve(&index, &declared("org.a.A.desktop", "org.a.A"));
        assert_eq!(matched(&agree), Some("org.a.A.desktop"));
        assert_eq!(
            agree.source,
            "_KDE_NET_WM_DESKTOP_FILE + _GTK_APPLICATION_ID"
        );

        // Only one of the two exists here: it decides, the other is reported.
        let half = resolve(&index, &declared("org.a.A", "org.gone.G"));
        assert_eq!(matched(&half), Some("org.a.A.desktop"));
        assert_eq!(
            alternatives(&half),
            ["org.gone.G [_GTK_APPLICATION_ID, not installed]"]
        );
    }

    #[test]
    fn a_declared_but_missing_entry_is_not_replaced_by_a_guess() {
        let (_dir, index) = index(&[("editor.desktop", "StartupWMClass=editor")]);
        let identity = Identity {
            gtk_id: Some("org.example.Editor".to_string()),
            ..class("editor", "Editor")
        };
        let found = resolve(&index, &identity);
        assert_eq!(found.status, AppStatus::EntryMissing);
        assert_eq!(found.observed.as_deref(), Some("org.example.Editor"));
        assert_eq!(
            alternatives(&found),
            ["editor.desktop [StartupWMClass(instance)]"]
        );
    }

    #[test]
    fn a_declared_id_overrides_a_class_and_lists_it() {
        let files = [
            ("org.a.A.desktop", ""),
            ("other.desktop", "StartupWMClass=a"),
        ];
        let (_dir, index) = index(&files);
        let identity = Identity {
            gtk_id: Some("org.a.A".to_string()),
            ..class("a", "A")
        };
        let found = resolve(&index, &identity);
        assert_eq!(matched(&found), Some("org.a.A.desktop"));
        assert_eq!(
            alternatives(&found),
            ["other.desktop [StartupWMClass(instance)]"]
        );
    }

    #[test]
    fn two_files_with_one_id_do_not_resolve() {
        let (_dir, index) = index(&[("foo/bar.desktop", ""), ("foo-bar.desktop", "")]);
        let identity = Identity {
            gtk_id: Some("foo-bar".to_string()),
            ..Default::default()
        };
        let found = resolve(&index, &identity);
        assert_eq!(found.status, AppStatus::Ambiguous);
        assert_eq!(found.alternatives.len(), 2);
    }

    #[test]
    fn weak_clues_stay_candidates() {
        let files = [
            ("org.xfce.mousepad.desktop", "Categories=TextEditor;"),
            ("viewer.desktop", "StartupWMClass=PDF-Viewer"),
        ];
        let (_dir, index) = index(&files);
        let editor = resolve(&index, &class("mousepad", "Mousepad"));
        assert_eq!(editor.status, AppStatus::Unresolved);
        assert_eq!(
            alternatives(&editor),
            ["org.xfce.mousepad.desktop [similar file name]"]
        );
        let viewer = resolve(&index, &class("pdf_viewer", "pdfviewer"));
        assert_eq!(
            alternatives(&viewer),
            ["viewer.desktop [StartupWMClass, other spelling]"]
        );

        let mut dialog = Identity::default();
        dialog.related.push(Candidate {
            id: "viewer.desktop".to_string(),
            evidence: "transient for 0x7".to_string(),
        });
        let dialog = resolve(&index, &dialog);
        assert_eq!(dialog.status, AppStatus::Unresolved);
        assert_eq!(
            alternatives(&dialog),
            ["viewer.desktop [transient for 0x7]"]
        );
    }

    #[test]
    fn remote_clients_and_frames_are_not_matched() {
        let (_dir, index) = index(&[("editor.desktop", "StartupWMClass=editor")]);
        let remote = Identity {
            remote: true,
            ..class("editor", "Editor")
        };
        let found = resolve(&index, &remote);
        assert_eq!(found.status, AppStatus::Unresolved);
        assert_eq!(found.alternatives.len(), 1);

        let frame = Identity {
            role: Role::Decoration,
            ..class("editor", "Editor")
        };
        let found = resolve(&index, &frame);
        assert_eq!(found.status, AppStatus::NotApplicable);
        assert!(found.alternatives.is_empty());
    }

    #[test]
    fn a_path_is_only_compared_with_indexed_paths() {
        let (dir, index) = index(&[("editor.desktop", "")]);
        let outside = dir.path().join("outside.desktop");
        fs::write(
            &outside,
            "[Desktop Entry]\nType=Application\nName=Outside\n",
        )
        .unwrap();
        let declared = |path: &Path| Identity {
            kde_file: Some(path.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let indexed = dir.path().join("applications/editor.desktop");
        let found = resolve(&index, &declared(&indexed));
        assert_eq!(matched(&found), Some("editor.desktop"));
        let found = resolve(&index, &declared(&outside));
        assert_eq!(found.status, AppStatus::EntryMissing);
    }

    #[test]
    fn facts_say_why_a_field_is_missing() {
        let (_dir, index) = index(&[("editor.desktop", "StartupWMClass=editor")]);
        let found = resolve(&index, &class("editor", "Editor")).facts(7);
        assert_eq!(
            found[&FieldId::AppId].value(),
            Some(&Value::str("editor.desktop"))
        );
        assert_eq!(found[&FieldId::AppId].at, 7);
        assert!(found[&FieldId::AppId].source.contains(index.version()));
        let gap = |facts: &Facts| facts[&FieldId::AppCategories].fact.clone();
        use crate::core::facts::Fact::Missing;
        assert_eq!(gap(&found), Missing(Reason::NotSet));
        let unknown = resolve(&index, &class("x", "X")).facts(7);
        assert_eq!(gap(&unknown), Missing(Reason::App("unresolved".into())));
    }
}
