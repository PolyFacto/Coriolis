//! Noticing that files changed on disk.
//!
//! Programs that write a file often do it in several writes. A
//! [`ChangeWatcher`] therefore reports a change only once the files have
//! stayed untouched for a short time, so that nothing is read half written.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use thiserror::Error;

/// Reason changes on disk will not be noticed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct WatchError(String);

impl From<notify::Error> for WatchError {
    fn from(error: notify::Error) -> Self {
        Self(error.to_string())
    }
}

/// Reports that one file, or anything under a directory, changed and has
/// settled.
#[derive(Debug)]
pub struct ChangeWatcher {
    /// Receives a message each time something watched changes.
    changes: Receiver<()>,
    /// When something last changed, while that change is still to be
    /// reported.
    changed_at: Option<Instant>,
    /// How long everything must stay untouched before a change is reported.
    settle_time: Duration,
    /// Kept alive for as long as the files are watched.
    _watcher: RecommendedWatcher,
}

impl ChangeWatcher {
    /// Watches one file.
    ///
    /// The directory is watched rather than the file, because many editors
    /// save by writing a new file and renaming it over the old one.
    ///
    /// # Errors
    ///
    /// Fails when the operating system refuses to watch the directory of
    /// the file.
    pub fn file(path: &Path, settle_time: Duration) -> Result<Self, WatchError> {
        let file_name = path.file_name().map(ToOwned::to_owned);
        let directory = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        Self::new(
            directory,
            RecursiveMode::NonRecursive,
            settle_time,
            move |changed| changed.file_name() == file_name.as_deref(),
        )
    }

    /// Watches everything under a directory, however deep.
    ///
    /// # Errors
    ///
    /// Fails when the directory does not exist or when the operating
    /// system refuses to watch it.
    pub fn tree(directory: &Path, settle_time: Duration) -> Result<Self, WatchError> {
        Self::new(directory, RecursiveMode::Recursive, settle_time, |_| true)
    }

    fn new(
        directory: &Path,
        depth: RecursiveMode,
        settle_time: Duration,
        concerns: impl Fn(&Path) -> bool + Send + 'static,
    ) -> Result<Self, WatchError> {
        let (sender, changes) = mpsc::channel();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else {
                    return;
                };
                let is_change = !matches!(event.kind, EventKind::Access(_));
                if is_change && event.paths.iter().any(|changed| concerns(changed)) {
                    // The receiver only goes away with the watcher being
                    // dropped.
                    let _ = sender.send(());
                }
            })?;
        watcher.watch(directory, depth)?;
        Ok(Self {
            changes,
            changed_at: None,
            settle_time,
            _watcher: watcher,
        })
    }

    /// Whether something changed and has stayed untouched since for the
    /// settle time. A change is reported once.
    pub fn poll(&mut self) -> bool {
        if self.changes.try_iter().count() > 0 {
            self.changed_at = Some(Instant::now());
        }
        match self.changed_at {
            Some(changed_at) if changed_at.elapsed() >= self.settle_time => {
                self.changed_at = None;
                true
            }
            _ => false,
        }
    }
}
