"""What every library reader returns, and what every kind of library answers. Readers only read: none of them ever
writes to a library."""

import os
import sqlite3
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Protocol

OS = "mac" if sys.platform == "darwin" else "win" if sys.platform.startswith("win") else "linux"


@dataclass(frozen=True)
class Cue:
    name: str  # the DJ software's own name for the slot, e.g. "Hot cue A", so the Setup mapping speaks its words
    at: float  # seconds from the start of the file
    loop: bool = False


@dataclass(frozen=True)
class Track:
    title: str
    artist: str = ""
    length: float = 0.0  # seconds; 0 when the library doesn't know it (streams, broken files)
    bpm: float = 0.0  # 0 when not analysed
    cues: tuple[Cue, ...] = field(default=())
    id: str = ""  # the library's own id for the track: the saved set-end line follows it, not a position

    def cue(self, name: str) -> Cue | None:
        return next((c for c in self.cues if c.name == name), None)


@dataclass(frozen=True)
class Playlist:
    id: str  # stable within one library: what the per-playlist set-end line is saved under
    path: tuple[str, ...]  # folders, then the playlist's own name
    count: int
    order: int = 0  # position in the DJ software's own sidebar, for the "As in rekordbox" playlist order
    changed: float | None = None  # Unix time its track list last changed; None where the software keeps no date

    @property
    def name(self) -> str:
        return self.path[-1]


class Reader(Protocol):
    software: str  # shown in the status strip, e.g. "rekordbox 7"
    cue_names: tuple[str, ...]  # every cue slot this software has, in its own order; the first four are the default A–D

    def playlists(self) -> list[Playlist]: ...

    def tracks(self, playlist_id: str) -> list[Track]:
        """The playlist's entries in playlist order, `-----` set-end tracks included. Cues sorted by time, so two reads
        of an unchanged playlist compare equal."""
        ...

    def close(self) -> None: ...


class LibraryMissing(Exception):
    """The chosen library file isn't there: the No library screen."""


class LibraryUnreadable(Exception):
    """The file is there but can't be read, e.g. a rekordbox update the bundled pyrekordbox can't decrypt yet."""


def home_short(path: Path) -> str:
    """A path as Setup shows it, with ~ for the home folder."""
    home = str(Path.home())
    return "~" + str(path)[len(home) :] if str(path).startswith(home) else str(path)


# Windows' registry names for the user's folders. They may live elsewhere than ~\Music, e.g. moved into OneDrive.
WINDOWS_FOLDERS = {"Music": "My Music", "Documents": "Personal"}


def user_folder(name: str) -> Path:
    """The user's Music or Documents folder, where Serato, Engine DJ and Traktor keep their libraries."""
    if OS == "win":
        try:
            import winreg

            key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders"
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as k:
                return Path(os.path.expandvars(winreg.QueryValueEx(k, WINDOWS_FOLDERS[name])[0]))
        except OSError:
            pass
    return Path.home() / name


def open_sqlite(path: Path) -> sqlite3.Connection:
    """A library database opened read-only, so no reader can ever write to it. Raises LibraryMissing or
    LibraryUnreadable, as Kind.open does."""
    if not path.is_file():
        raise LibraryMissing
    try:
        db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)  # as_uri: the paths have spaces
        db.row_factory = sqlite3.Row
        db.execute("SELECT count(*) FROM sqlite_master").fetchone()  # a file that isn't SQLite fails here
        return db
    except sqlite3.Error as e:
        raise LibraryUnreadable(str(e)) from e


@dataclass(frozen=True)
class SetupRow:
    status: str  # the small word beside the name: "found", "not found", "needs export", …
    path: str  # where it is, or what to do instead
    found: bool  # whether it can be read as it is


class Kind:
    """One kind of library: everything the app knows about it lives in its subclass, beside its reader. `libraries`
    lists them. The defaults are those of a kind without a reader yet: Setup shows it, nothing opens it."""

    id = ""
    name = ""  # Setup's name for it
    sub = ""  # Setup's line under the name
    ready = False  # whether a reader exists
    picked = False  # read only from a file the user picks (Setup asks for it), never found by the app itself
    file_filter = "All files (*.*)"  # the file dialog's filter when the user points to the library's file
    # Every cue slot its reader names, in the software's own order: Setup's cue step needs them before the first read,
    # and the first four are the cue map's default when the user switches to this library.
    cue_names: tuple[str, ...] = ()

    def __init__(self, id: str = "", name: str = "", sub: str = ""):
        self.id, self.name, self.sub = id or self.id, name or self.name, sub or self.sub

    def setup_row(self, path: str | None) -> SetupRow:
        """What Setup says about it; `path` is the one saved for this kind, if it is the chosen library."""
        return SetupRow("", "", False)

    def files(self, path: str | None) -> list[Path]:
        """The files whose writes mean the library may have changed: the watcher watches these. Empty: never watched."""
        return []

    def open(self, path: str | None) -> Reader:
        """A reader on the library. Raises LibraryMissing or LibraryUnreadable."""
        raise LibraryMissing

    def source(self, path: str | None) -> str:
        """The library's file as the status log names it."""
        return Path(path).name if path else "library"
