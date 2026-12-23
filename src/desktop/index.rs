//! Index of the desktop entries the session can see.
//!
//! Directories are ranked by the XDG base directory rules, and a file in a higher one
//! masks every file with the same id below it. Within one directory two files can still
//! claim one id (`foo/bar.desktop` and `foo-bar.desktop`); both are kept, because picking
//! one would make the answer depend on the order the disk returned them in.
//!
//! Entries are only read. `Exec`, actions and links are never followed.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

/// Keys wminspect reads. The rest of a file cannot make an entry unusable.
const KEYS: &[&str] = &[
    "Type",
    "Name",
    "GenericName",
    "Comment",
    "Categories",
    "Keywords",
    "Icon",
    "MimeType",
    "StartupWMClass",
    "Hidden",
    "NoDisplay",
];

const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct DesktopEntry {
    /// Desktop file id with its `.desktop` suffix, in the case the disk has it.
    pub id: String,
    pub path: PathBuf,
    /// Position of the data directory it came from; 0 is the user's own.
    pub layer: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generic_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mime_types: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup_wm_class: Option<String>,
    /// Left out of menus. Its windows are still this application's.
    pub no_display: bool,
}

/// A file that could not be indexed, or an id that names two files.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct IndexProblem {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct DesktopIndex {
    entries: Vec<Arc<DesktopEntry>>,
    by_id: BTreeMap<String, Vec<usize>>,
    by_class: BTreeMap<String, Vec<usize>>,
    problems: Vec<IndexProblem>,
    dirs: Vec<PathBuf>,
    version: String,
}

/// Data directories in order of precedence, from `XDG_DATA_HOME` and `XDG_DATA_DIRS`.
/// Relative paths are invalid and ignored, as the specification asks.
pub fn data_dirs(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let absolute = |value: Option<OsString>| -> Vec<PathBuf> {
        std::env::split_paths(&value.unwrap_or_default())
            .filter(|path| path.is_absolute())
            .collect()
    };
    let mut dirs: Vec<PathBuf> = var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(PathBuf::from(var("HOME")?).join(".local/share")))
        .into_iter()
        .collect();
    let mut system = absolute(var("XDG_DATA_DIRS"));
    if system.is_empty() {
        system = vec!["/usr/local/share".into(), "/usr/share".into()];
    }
    dirs.extend(system);
    let mut seen = HashSet::new();
    dirs.retain(|dir| seen.insert(dir.canonicalize().unwrap_or_else(|_| dir.clone())));
    dirs
}

/// Locale names to try for translated keys, most specific first, the way gettext reads
/// `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG`.
pub fn message_locales(var: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name: &str| var(name).filter(|value| !value.is_empty());
    let Some(locale) = set("LC_ALL")
        .or_else(|| set("LC_MESSAGES"))
        .or_else(|| set("LANG"))
        .filter(|locale| {
            let base = locale.split('.').next().unwrap_or_default();
            base != "C" && base != "POSIX"
        })
    else {
        return Vec::new();
    };
    let preferred = set("LANGUAGE").unwrap_or(locale);
    let mut names: Vec<String> = Vec::new();
    for locale in preferred.split(':').filter(|locale| !locale.is_empty()) {
        let (rest, modifier) = match locale.split_once('@') {
            Some((rest, modifier)) => (rest, Some(modifier)),
            None => (locale, None),
        };
        let territory = rest.split('.').next().unwrap_or(rest);
        let language = territory.split('_').next().unwrap_or(territory);
        for base in [territory, language] {
            if let Some(modifier) = modifier {
                names.push(format!("{base}@{modifier}"));
            }
            names.push(base.to_string());
        }
    }
    let mut seen = HashSet::new();
    names.retain(|name| seen.insert(name.clone()));
    names
}

impl DesktopIndex {
    /// The index of the current session.
    pub fn from_env() -> Self {
        let dirs = data_dirs(|name| std::env::var_os(name));
        let locales = message_locales(|name| std::env::var(name).ok());
        Self::build(&dirs, &locales)
    }

    /// Read `applications/` below each data directory, highest precedence first.
    pub fn build(data_dirs: &[PathBuf], locales: &[String]) -> Self {
        let mut index = DesktopIndex {
            dirs: data_dirs
                .iter()
                .map(|dir| dir.join("applications"))
                .collect(),
            ..Default::default()
        };
        // Ids that exist in a higher directory, whatever is inside those files.
        let mut masked: HashSet<String> = HashSet::new();
        for (layer, root) in index.dirs.clone().iter().enumerate() {
            let mut files = Vec::new();
            collect_files(root, String::new(), 0, &mut HashSet::new(), &mut files);
            // The disk order is arbitrary; everything below must not depend on it.
            files.sort();
            let mut ids: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
            for (id, path) in files {
                if !masked.contains(&id) {
                    ids.entry(id).or_default().push(path);
                }
            }
            for (id, paths) in ids {
                if paths.len() > 1 {
                    index.problems.push(IndexProblem {
                        path: paths[0].clone(),
                        message: format!("{} files share the id {id}", paths.len()),
                    });
                }
                for path in paths {
                    match read_entry(&id, &path, layer, locales) {
                        Ok(Some(entry)) => index.insert(entry),
                        Ok(None) => {}
                        Err(message) => index.problems.push(IndexProblem { path, message }),
                    }
                }
                masked.insert(id);
            }
        }
        index.version = index.fingerprint();
        index
    }

    fn insert(&mut self, entry: DesktopEntry) {
        let position = self.entries.len();
        self.by_id
            .entry(entry.id.clone())
            .or_default()
            .push(position);
        if let Some(class) = &entry.startup_wm_class {
            self.by_class
                .entry(class.clone())
                .or_default()
                .push(position);
        }
        self.entries.push(Arc::new(entry));
    }

    fn fingerprint(&self) -> String {
        let entries: Vec<&DesktopEntry> = self.entries.iter().map(Arc::as_ref).collect();
        let text = serde_json::to_string(&entries).unwrap_or_default();
        format!("{:016x}", fnv1a(text.as_bytes()))
    }

    fn at(&self, positions: Option<&Vec<usize>>) -> Vec<Arc<DesktopEntry>> {
        positions
            .into_iter()
            .flatten()
            .map(|&position| self.entries[position].clone())
            .collect()
    }

    /// Entries with exactly this id. More than one means the id is ambiguous.
    pub fn by_id(&self, id: &str) -> Vec<Arc<DesktopEntry>> {
        self.at(self.by_id.get(id))
    }

    /// Entries whose `StartupWMClass` is exactly this.
    pub fn by_startup_class(&self, class: &str) -> Vec<Arc<DesktopEntry>> {
        self.at(self.by_class.get(class))
    }

    /// The indexed entry at `path`. Nothing is opened to find out.
    pub fn by_path(&self, path: &Path) -> Vec<Arc<DesktopEntry>> {
        self.entries
            .iter()
            .filter(|entry| entry.path == path)
            .cloned()
            .collect()
    }

    pub fn entries(&self) -> &[Arc<DesktopEntry>] {
        &self.entries
    }

    pub fn problems(&self) -> &[IndexProblem] {
        &self.problems
    }

    /// The `applications` directories it was built from.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// Changes exactly when the content of an entry changes.
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// FNV-1a: short stable names for content. Not a defence against anybody.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn collect_files(
    dir: &Path,
    prefix: String,
    depth: usize,
    open: &mut HashSet<PathBuf>,
    files: &mut Vec<(String, PathBuf)>,
) {
    // Links may point back up; a directory is not entered again below itself.
    let Ok(real) = dir.canonicalize() else { return };
    if depth > MAX_DEPTH || !open.insert(real.clone()) {
        return;
    }
    for item in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = item.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            collect_files(&path, format!("{prefix}{name}-"), depth + 1, open, files);
        } else if metadata.is_file() && name.ends_with(".desktop") {
            files.push((format!("{prefix}{name}"), path));
        }
    }
    open.remove(&real);
}

/// `Ok(None)` for files that are fine but not an application the session offers.
fn read_entry(
    id: &str,
    path: &Path,
    layer: usize,
    locales: &[String],
) -> Result<Option<DesktopEntry>, String> {
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "not valid UTF-8".to_string())?;
    let parsed = freedesktop_desktop_entry::DesktopEntry::from_str(
        path.to_path_buf(),
        &relevant_lines(text),
        Some(locales),
    )
    .map_err(|err| err.to_string())?;

    let key = |name: &str| parsed.desktop_entry(name).map(str::trim);
    let is_true = |name: &str| key(name) == Some("true");
    if is_true("Hidden") {
        return Ok(None);
    }
    match key("Type") {
        Some("Application") => {}
        Some(_) => return Ok(None),
        None => return Err("no Type key in [Desktop Entry]".to_string()),
    }

    let text = |value: Option<std::borrow::Cow<str>>| {
        value
            .map(|value| value.into_owned())
            .filter(|value| !value.is_empty())
    };
    let list = |value: Option<std::borrow::Cow<str>>| -> Vec<String> {
        value
            .iter()
            .flat_map(|value| value.split(';'))
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect()
    };
    let plain = |name: &str| key(name).map(std::borrow::Cow::from);
    let localized = |name: &str| parsed.desktop_entry_localized(name, locales);
    Ok(Some(DesktopEntry {
        id: id.to_string(),
        path: path.to_path_buf(),
        layer,
        name: text(localized("Name")),
        generic_name: text(localized("GenericName")),
        comment: text(localized("Comment")),
        categories: list(plain("Categories")),
        keywords: list(localized("Keywords")),
        icon: text(plain("Icon")),
        mime_types: list(plain("MimeType")),
        startup_wm_class: text(plain("StartupWMClass")),
        no_display: is_true("NoDisplay"),
    }))
}

/// The `[Desktop Entry]` group reduced to the keys wminspect reads, so that a mistake in
/// an action or a vendor extension does not cost the whole entry.
fn relevant_lines(text: &str) -> String {
    let mut inside = false;
    let mut kept = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == "[Desktop Entry]";
            if inside {
                kept.push_str("[Desktop Entry]\n");
            }
            continue;
        }
        let key = trimmed.split(['=', '[']).next().unwrap_or_default().trim();
        if inside && KEYS.contains(&key) {
            // Trailing blanks belong to the value.
            kept.push_str(line.trim_start());
            kept.push('\n');
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write(root: &Path, file: &str, body: &str) {
        let path = root.join("applications").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("[Desktop Entry]\n{body}\n")).unwrap();
    }

    fn app(root: &Path, file: &str, name: &str, extra: &str) {
        let body = format!("Type=Application\nName={name}\nExec=/bin/true\n{extra}");
        write(root, file, &body);
    }

    fn build(dirs: &[&TempDir]) -> DesktopIndex {
        let dirs: Vec<PathBuf> = dirs.iter().map(|dir| dir.path().to_path_buf()).collect();
        DesktopIndex::build(&dirs, &[])
    }

    fn ids(index: &DesktopIndex) -> Vec<&str> {
        let mut ids: Vec<&str> = index.entries().iter().map(|e| e.id.as_str()).collect();
        ids.sort();
        ids
    }

    /// The five assertions of section 15 of the design, which GIO was seen to pass.
    #[test]
    fn masking_hiding_and_duplicates_follow_the_specification() {
        let (user, system) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        app(system.path(), "com.example.A.desktop", "System A", "");
        app(user.path(), "com.example.A.desktop", "User A", "");
        app(system.path(), "com.example.B.desktop", "System B", "");
        app(
            user.path(),
            "com.example.B.desktop",
            "User B",
            "Hidden=true",
        );
        app(user.path(), "com.example.C.desktop", "C", "NoDisplay=true");
        app(
            system.path(),
            "com.example.D.desktop",
            "D",
            "StartupWMClass=Shared",
        );
        app(
            system.path(),
            "com.example.E.desktop",
            "E",
            "StartupWMClass=Shared",
        );
        app(system.path(), "sub/F.desktop", "F", "");

        let index = build(&[&user, &system]);
        let a = index.by_id("com.example.A.desktop");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].name.as_deref(), Some("User A"));
        assert!(index.by_id("com.example.B.desktop").is_empty());
        assert!(index.by_id("com.example.C.desktop")[0].no_display);
        assert_eq!(index.by_startup_class("Shared").len(), 2);
        assert_eq!(index.by_id("sub-F.desktop")[0].name.as_deref(), Some("F"));
        assert!(index.problems().is_empty(), "{:?}", index.problems());
    }

    #[test]
    fn an_unusable_file_still_masks_the_one_below_it() {
        let (user, system) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        for file in ["broken.desktop", "link.desktop"] {
            app(system.path(), file, "System", "");
        }
        write(user.path(), "broken.desktop", "Name=No type");
        write(
            user.path(),
            "link.desktop",
            "Type=Link\nURL=https://example.com",
        );

        let index = build(&[&user, &system]);
        assert_eq!(ids(&index), [""; 0]);
        assert_eq!(index.problems().len(), 1);
        assert!(index.problems()[0].message.contains("Type"));
    }

    #[test]
    fn two_files_with_one_id_are_both_kept_and_reported() {
        let dir = TempDir::new().unwrap();
        app(dir.path(), "foo/bar.desktop", "Nested", "");
        app(dir.path(), "foo-bar.desktop", "Flat", "");
        let index = build(&[&dir]);
        assert_eq!(index.by_id("foo-bar.desktop").len(), 2);
        assert_eq!(index.problems().len(), 1);
    }

    #[test]
    fn mistakes_outside_the_keys_in_use_do_not_cost_the_entry() {
        let dir = TempDir::new().unwrap();
        let extra = "Exec=bad \\q escape\nX-Vendor[de]=no default\nCategories=;Utility;;TextEditor;\n\
                     [Desktop Action new]\nName[fr]=no default either";
        app(dir.path(), "Editor.desktop", "Editor", extra);
        let index = build(&[&dir]);
        assert!(index.problems().is_empty(), "{:?}", index.problems());
        let entry = &index.by_id("Editor.desktop")[0];
        assert_eq!(entry.categories, ["Utility", "TextEditor"]);
        assert!(
            index.by_id("editor.desktop").is_empty(),
            "ids keep their case"
        );
    }

    #[test]
    fn links_that_lead_back_up_end() {
        let dir = TempDir::new().unwrap();
        app(dir.path(), "one.desktop", "One", "");
        std::os::unix::fs::symlink(
            dir.path().join("applications"),
            dir.path().join("applications/again"),
        )
        .unwrap();
        assert_eq!(ids(&build(&[&dir])), ["one.desktop"]);
    }

    #[test]
    fn the_version_follows_the_content() {
        let dir = TempDir::new().unwrap();
        app(dir.path(), "one.desktop", "One", "");
        let before = build(&[&dir]).version().to_string();
        assert_eq!(build(&[&dir]).version(), before);
        app(dir.path(), "one.desktop", "One", "Categories=Utility;");
        assert_ne!(build(&[&dir]).version(), before);
    }

    #[test]
    fn names_are_translated_like_gettext_would() {
        let locales = |vars: &[(&str, &str)]| {
            message_locales(|name| {
                let found = vars.iter().find(|(key, _)| *key == name)?;
                Some(found.1.to_string())
            })
        };
        assert_eq!(locales(&[("LANG", "zh_CN.UTF-8")]), ["zh_CN", "zh"]);
        assert_eq!(
            locales(&[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "sr_RS@latin:de")]),
            ["sr_RS@latin", "sr_RS", "sr@latin", "sr", "de"]
        );
        // LANGUAGE does not override the C locale.
        assert!(locales(&[("LC_ALL", "C.UTF-8"), ("LANGUAGE", "de")]).is_empty());

        let dir = TempDir::new().unwrap();
        app(
            dir.path(),
            "e.desktop",
            "Editor",
            "Name[zh]=编辑器\nName[de]=Bearbeiter",
        );
        let dirs = [dir.path().to_path_buf()];
        let index = DesktopIndex::build(&dirs, &locales(&[("LANG", "zh_CN.UTF-8")]));
        assert_eq!(index.entries()[0].name.as_deref(), Some("编辑器"));
    }

    #[test]
    fn data_directories_come_from_the_environment() {
        let dirs = |vars: &[(&str, &str)]| {
            data_dirs(|name| {
                let found = vars.iter().find(|(key, _)| *key == name)?;
                Some(OsString::from(found.1))
            })
        };
        assert_eq!(
            dirs(&[("HOME", "/nonexistent")]),
            [
                "/nonexistent/.local/share",
                "/usr/local/share",
                "/usr/share"
            ]
            .map(PathBuf::from)
        );
        assert_eq!(
            dirs(&[
                ("HOME", "/nonexistent"),
                ("XDG_DATA_HOME", "relative"),
                ("XDG_DATA_DIRS", "/opt/a:relative:/opt/b:/opt/a")
            ]),
            ["/nonexistent/.local/share", "/opt/a", "/opt/b"].map(PathBuf::from)
        );
    }
}
