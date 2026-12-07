//! Tells Set-o-meter when the library files change, once they have been quiet for SETTLE (rekordbox writes in
//! bursts). (watch.py)
//!
//! The callback only means "look again": the app compares what it reads with what it shows before it says anything.

use notify::{Config, Event, EventKind, EventKindMask, PollWatcher, RecommendedWatcher, RecursiveMode, Watcher as _};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Seconds without a write before a change counts. rekordbox 7 finished each edit's writes within a second
/// (2026-12-05), and a read mid-burst is harmless: SQLite gives a reader the last committed state, a half-written XML
/// fails to parse (`Api::check` counts that as no change) and the burst's next write starts another wait.
pub const SETTLE: Duration = Duration::from_millis(500);
/// Between looks on network and USB drives, where file events don't arrive.
const POLL: Duration = Duration::from_secs(30);
/// macOS sends no event for writes into a file kept open: rekordbox 7 wrote its master.db-wal on every edit with no
/// event (checked 2026-12-05). So each watched file's size and modified time are also compared this often.
const PEEK: Duration = Duration::from_millis(250);

/// shortcut: guesses from the path alone; a network share mounted inside the home folder is watched by events.
pub fn on_external_drive(path: &Path) -> bool {
    let p = path.to_string_lossy();
    if cfg!(target_os = "macos") {
        p.starts_with("/Volumes/")
    } else if cfg!(windows) {
        let system = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".into())
            .to_uppercase();
        p.starts_with(r"\\") || !p.to_uppercase().starts_with(&system)
    } else {
        ["/media/", "/mnt/", "/run/media/"].iter().any(|d| p.starts_with(d))
    }
}

/// When the wait for quiet ends; None while nothing was written. `stopped` ends both threads.
#[derive(Default)]
struct Wait {
    deadline: Option<Instant>,
    stopped: bool,
}

#[derive(Default)]
struct Shared {
    wait: Mutex<Wait>,
    woken: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Wait> {
        self.wait.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A write: (re)start the wait for quiet.
    fn written(&self) {
        let mut wait = self.lock();
        if !wait.stopped {
            wait.deadline = Some(Instant::now() + SETTLE);
            self.woken.notify_all();
        }
    }
}

pub struct Watcher {
    shared: Arc<Shared>,
    // Kept for its events; dropping it stops them.
    _events: Option<Box<dyn notify::Watcher + Send>>,
}

impl Watcher {
    pub fn new(files: &[PathBuf], on_change: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        // A stat on a network or USB drive is a round trip to it; those files are left to the PollWatcher below.
        let local: Vec<PathBuf> = files.iter().filter(|f| !on_external_drive(f)).cloned().collect();
        if !local.is_empty() {
            let shared = shared.clone();
            std::thread::spawn(move || peek(&shared, &local));
        }
        {
            let shared = shared.clone();
            std::thread::spawn(move || settle(&shared, on_change));
        }
        Watcher {
            _events: watch_folders(files, shared.clone()),
            shared,
        }
    }

    pub fn stop(&self) {
        let mut wait = self.shared.lock();
        wait.stopped = true;
        wait.deadline = None;
        self.shared.woken.notify_all();
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// File events on the files' folders, for the files' names. Not opened / closed: reading a file isn't a change.
fn watch_folders(files: &[PathBuf], shared: Arc<Shared>) -> Option<Box<dyn notify::Watcher + Send>> {
    let names: HashSet<OsString> = files.iter().filter_map(|f| f.file_name().map(OsString::from)).collect();
    let handler = move |event: notify::Result<Event>| {
        let Ok(event) = event else { return };
        let write = matches!(
            event.kind,
            EventKind::Any | EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
        );
        if write
            && event
                .paths
                .iter()
                .any(|p| p.file_name().is_some_and(|n| names.contains(n)))
        {
            shared.written();
        }
    };
    let config = Config::default().with_event_kinds(EventKindMask::CORE);
    let mut watcher: Box<dyn notify::Watcher + Send> = if files.iter().any(|f| on_external_drive(f)) {
        Box::new(PollWatcher::new(handler, config.with_poll_interval(POLL)).ok()?)
    } else {
        Box::new(RecommendedWatcher::new(handler, config).ok()?)
    };
    let folders: HashSet<&Path> = files.iter().filter_map(|f| f.parent()).filter(|d| d.is_dir()).collect();
    for folder in folders {
        // a folder that can't be watched still has the peek thread, as a watchdog error left it in Python
        let _ = watcher.watch(folder, RecursiveMode::NonRecursive);
    }
    Some(watcher)
}

type Stamp = Option<(SystemTime, u64)>;

/// None: not there (yet), or a drive that went away.
fn stamps(files: &[PathBuf]) -> Vec<Stamp> {
    files
        .iter()
        .map(|f| {
            std::fs::metadata(f)
                .ok()
                .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
        })
        .collect()
}

fn peek(shared: &Shared, files: &[PathBuf]) {
    let mut last = stamps(files);
    loop {
        {
            let wait = shared.lock();
            let (wait, _) = shared
                .woken
                .wait_timeout_while(wait, PEEK, |w| !w.stopped)
                .unwrap_or_else(|e| e.into_inner());
            if wait.stopped {
                return;
            }
        }
        let now = stamps(files);
        if now != last {
            last = now;
            shared.written();
        }
    }
}

/// Calls back once a write's wait for quiet runs out without another write.
fn settle(shared: &Shared, on_change: impl Fn()) {
    let mut wait = shared.lock();
    loop {
        if wait.stopped {
            return;
        }
        match wait.deadline {
            None => wait = shared.woken.wait(wait).unwrap_or_else(|e| e.into_inner()),
            Some(at) if Instant::now() < at => {
                wait = shared
                    .woken
                    .wait_timeout(wait, at - Instant::now())
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            Some(_) => {
                wait.deadline = None;
                drop(wait);
                on_change();
                wait = shared.lock();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! The watcher on a temporary file: a write is reported once it settles, reading and other files are not.
    //! (test_watch.py)
    use super::*;
    use std::io::{Seek, Write};
    use std::sync::mpsc;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-watch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // the real path: macOS reports /private/var/… for the temp folder's /var/…
        dir.canonicalize().unwrap()
    }

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_write_is_reported_once_and_other_files_are_ignored() {
        let dir = scratch("once");
        let export = dir.join("rekordbox.xml");
        std::fs::write(&export, "<DJ_PLAYLISTS/>").unwrap();
        let (tx, rx) = mpsc::channel();
        let watcher = Watcher::new(std::slice::from_ref(&export), move || tx.send(()).unwrap());
        // macOS replays the folder's last events (the file's creation above) when watching starts: let those pass
        let _ = rx.recv_timeout(SETTLE + SECOND);
        while rx.try_recv().is_ok() {}
        std::fs::write(dir.join("other.txt"), "not the library").unwrap();
        std::fs::read_to_string(&export).unwrap();
        assert!(rx.recv_timeout(SETTLE + SECOND).is_err());
        for n in 0..3 {
            // several quick writes settle into one change
            std::fs::write(&export, format!("<DJ_PLAYLISTS v='{n}'/>")).unwrap();
        }
        assert!(rx.recv_timeout(SETTLE + 3 * SECOND).is_ok());
        assert!(rx.try_recv().is_err(), "one change, not one per write");
        watcher.stop();
    }

    #[test]
    fn a_write_into_a_file_kept_open_is_reported() {
        // SQLite writes its -wal file in place through a handle it keeps open; macOS sends no event for that.
        let dir = scratch("held");
        let wal = dir.join("master.db-wal");
        std::fs::write(&wal, [0u8; 64]).unwrap();
        let mut held = std::fs::OpenOptions::new().read(true).write(true).open(&wal).unwrap();
        let (tx, rx) = mpsc::channel();
        let watcher = Watcher::new(std::slice::from_ref(&wal), move || tx.send(()).unwrap());
        let _ = rx.recv_timeout(SETTLE + SECOND); // the replay of the creation above, as in the test before
        while rx.try_recv().is_ok() {}
        held.rewind().unwrap();
        held.write_all(b"frame").unwrap();
        held.flush().unwrap();
        assert!(rx.recv_timeout(SETTLE + 3 * SECOND).is_ok());
        watcher.stop();
    }
}
