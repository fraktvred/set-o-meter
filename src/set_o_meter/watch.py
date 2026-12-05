"""Tells Set-o-meter when the library files change, once they have been quiet for SETTLE (rekordbox writes in bursts).

The callback only means "look again": the app compares what it reads with what it shows before it says anything.
"""

import os
import sys
import threading
from collections.abc import Callable
from pathlib import Path

from watchdog.events import FileSystemEvent, FileSystemEventHandler
from watchdog.observers import Observer
from watchdog.observers.polling import PollingObserver

# Seconds without a write before a change counts. rekordbox 7 finished each edit's writes within a second (2026-12-05),
# and a read mid-burst is harmless: SQLite gives a reader the last committed state, a half-written XML fails to parse
# (`Api.check` counts that as no change) and the burst's next write starts another wait.
SETTLE = 0.5
POLL = 30.0  # seconds between looks on network and USB drives, where file events don't arrive
# macOS sends no event for writes into a file kept open: rekordbox 7 wrote its master.db-wal on every edit with no
# event (checked 2026-12-05). So each watched file's size and modified time are also compared this often.
PEEK = 0.25
WRITES = {"modified", "created", "moved", "deleted"}  # not opened / closed: reading a file isn't a change


def on_external_drive(path: Path) -> bool:
    """shortcut: guesses from the path alone; a network share mounted inside the home folder is watched by events."""
    p = str(path)
    if sys.platform == "darwin":
        return p.startswith("/Volumes/")
    if sys.platform.startswith("win"):
        system = os.environ.get("SystemDrive", "C:").upper()
        return p.startswith("\\\\") or not p.upper().startswith(system)
    return p.startswith(("/media/", "/mnt/", "/run/media/"))


class Watcher:
    def __init__(self, files: list[Path], on_change: Callable[[], None]):
        # A stat on a network or USB drive is a round trip to it; those files are left to the PollingObserver below.
        self._files = [f for f in files if not on_external_drive(f)]
        self._names = {f.name for f in files}
        self._on_change = on_change
        self._timer: threading.Timer | None = None
        self._timer_lock = threading.Lock()  # events and the peek thread both restart the timer
        self._stopped = threading.Event()
        if self._files:
            threading.Thread(target=self._peek, daemon=True).start()
        self._observer = PollingObserver(timeout=POLL) if any(map(on_external_drive, files)) else Observer()
        self._observer.daemon = True
        for folder in {f.parent for f in files if f.parent.is_dir()}:
            self._observer.schedule(_Handler(self), str(folder), recursive=False)
        self._observer.start()

    def _event(self, event: FileSystemEvent) -> None:
        if event.is_directory or event.event_type not in WRITES:
            return
        paths = [event.src_path, getattr(event, "dest_path", "")]
        if not any(os.path.basename(os.fsdecode(p)) in self._names for p in paths if p):
            return
        self._written()

    def _stamps(self) -> list[tuple[int, int] | None]:
        stamps = []
        for f in self._files:
            try:
                s = f.stat()
                stamps.append((s.st_mtime_ns, s.st_size))
            except OSError:  # not there (yet), or a drive that went away
                stamps.append(None)
        return stamps

    def _peek(self) -> None:
        last = self._stamps()
        while not self._stopped.wait(PEEK):
            now = self._stamps()
            if now != last:
                last = now
                self._written()

    def _written(self) -> None:
        """A write: (re)start the wait for quiet."""
        with self._timer_lock:
            if self._stopped.is_set():
                return
            if self._timer:
                self._timer.cancel()
            self._timer = threading.Timer(SETTLE, self._on_change)
            self._timer.daemon = True
            self._timer.start()

    def stop(self) -> None:
        with self._timer_lock:
            self._stopped.set()
            if self._timer:
                self._timer.cancel()
        self._observer.stop()


class _Handler(FileSystemEventHandler):
    def __init__(self, watcher: Watcher):
        self._watcher = watcher

    def on_any_event(self, event: FileSystemEvent) -> None:
        self._watcher._event(event)
