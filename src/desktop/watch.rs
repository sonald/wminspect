//! Keeps the index current. Package managers touch many files at once, so changes are
//! collected until the directories are quiet, a new index is built off to the side, and
//! readers switch to it in one step.

use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use notify::{EventKind, RecursiveMode, Watcher};

use super::index::DesktopIndex;

const QUIET: Duration = Duration::from_millis(500);

/// Watch the data directories and hand every changed index to `publish`, which returns
/// whether anyone still listens. Dropping the returned watcher ends the thread.
pub fn watch(
    data_dirs: Vec<PathBuf>,
    locales: Vec<String>,
    mut version: String,
    mut publish: impl FnMut(DesktopIndex) -> bool + Send + 'static,
) -> notify::Result<impl Watcher> {
    let (changed, changes) = channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // Reading the entries is an access too; reacting to it would never end.
        if !event.is_ok_and(|event| matches!(event.kind, EventKind::Access(_))) {
            let _ = changed.send(());
        }
    })?;
    for dir in &data_dirs {
        let applications = dir.join("applications");
        // A directory that does not exist yet shows up as a change in its parent.
        if watcher
            .watch(&applications, RecursiveMode::Recursive)
            .is_err()
        {
            let _ = watcher.watch(dir, RecursiveMode::NonRecursive);
        }
    }
    thread::spawn(move || {
        while changes.recv().is_ok() {
            loop {
                match changes.recv_timeout(QUIET) {
                    Ok(()) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            let index = DesktopIndex::build(&data_dirs, &locales);
            if index.version() != version {
                version = index.version().to_string();
                if !publish(index) {
                    return;
                }
            }
        }
    });
    Ok(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_new_entry_is_published_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("applications")).unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        let version = DesktopIndex::build(&dirs, &[]).version().to_string();
        let (sender, published) = channel();
        let _watcher = watch(dirs, Vec::new(), version, move |index| {
            sender.send(index).is_ok()
        })
        .unwrap();

        let file = dir.path().join("applications/new.desktop");
        fs::write(&file, "[Desktop Entry]\nType=Application\nName=New\n").unwrap();
        let index = published.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(index.by_id("new.desktop").len(), 1);
        // Touching a file without changing an entry publishes nothing.
        fs::write(dir.path().join("applications/mimeinfo.cache"), "x").unwrap();
        assert!(published.recv_timeout(QUIET * 3).is_err());
    }
}
