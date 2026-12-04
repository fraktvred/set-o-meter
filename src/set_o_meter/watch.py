"""Tells Set-o-meter when the library files change, after they have been quiet for 2 s (rekordbox writes often).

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

SETTLE = 2.0  # seconds without a write before a change counts
POLL = 30.0  # seconds between looks on network and USB drives, where file events don't arrive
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
        self._names = {f.name for f in files}
        self._on_change = on_change
        self._timer: threading.Timer | None = None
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
        if self._timer:
            self._timer.cancel()
        self._timer = threading.Timer(SETTLE, self._on_change)
        self._timer.daemon = True
        self._timer.start()

    def stop(self) -> None:
        if self._timer:
            self._timer.cancel()
        self._observer.stop()


class _Handler(FileSystemEventHandler):
    def __init__(self, watcher: Watcher):
        self._watcher = watcher

    def on_any_event(self, event: FileSystemEvent) -> None:
        self._watcher._event(event)
