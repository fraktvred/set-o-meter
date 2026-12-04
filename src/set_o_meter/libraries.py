"""The DJ software Set-o-meter knows: where each keeps its library on this OS, and opening a reader for it."""

import sys
from pathlib import Path

from .readers.base import Reader

OS = "mac" if sys.platform == "darwin" else "win" if sys.platform.startswith("win") else "linux"

# id, name, what it reads, whether a reader exists yet (the rest arrive with step 5 of the build)
LIBRARIES = [
    ("rekordbox", "rekordbox 6 or 7", "Reads the library directly", True),
    ("rekordboxXml", "rekordbox XML", "Reads a collection exported as XML from any rekordbox", True),
    ("serato", "Serato DJ", "Reads crates and the cues stored in your files", False),
    ("traktor", "Traktor", "Reads collection.nml, including Fade In / Fade Out markers", False),
    ("engine", "Engine DJ", "Reads the Engine library on this computer or a drive", False),
    ("mixxx", "Mixxx", "Reads the Mixxx library and its hotcues", False),
]


class LibraryMissing(Exception):
    """The chosen library file isn't there: the No library screen."""


class LibraryUnreadable(Exception):
    """The file is there but can't be read, e.g. a rekordbox update the bundled pyrekordbox can't decrypt yet."""


def _short(path: Path) -> str:
    home = str(Path.home())
    return "~" + str(path)[len(home) :] if str(path).startswith(home) else str(path)


def rekordbox_db() -> tuple[Path, str] | None:
    """master.db of the newest rekordbox installed, as pyrekordbox finds it, and that rekordbox's name."""
    if OS == "linux":
        return None
    try:
        from pyrekordbox import config
    except ImportError:
        return None
    for major in ("7", "6"):
        try:
            path = Path(config.get_config(f"rekordbox{major}", "db_path"))
        except Exception:  # pyrekordbox raises plain errors when a version isn't installed
            continue
        if path.is_file():
            return path, f"rekordbox {major}"
    return None


def available(chosen: dict | None) -> list[dict]:
    """Setup's library list. `chosen` is the saved {id, path}, so a picked XML file shows its path."""
    db = rekordbox_db()
    rows = []
    for lib_id, name, sub, ready in LIBRARIES:
        path, status, found = "", "", False
        if lib_id == "rekordbox":
            if OS == "linux":
                status, path = "not on Linux", "Use an XML export from rekordbox 6 or 7"
            elif db:
                status, path, found = "found", _short(db[0]), True
            else:
                status, path = "not found", "rekordbox 6 or 7 isn't installed"
        elif lib_id == "rekordboxXml":
            picked = chosen and chosen.get("id") == lib_id and chosen.get("path")
            status, found = ("found", True) if picked else ("needs export", False)
            path = _short(Path(picked)) if picked else "Choose rekordbox.xml…"
        rows.append(
            {"id": lib_id, "name": name, "sub": sub, "ready": ready, "status": status, "found": found, "path": path}
        )
    return rows


def library_files(lib_id: str, path: str | None) -> list[Path]:
    """The files whose writes mean the library may have changed."""
    if lib_id == "rekordbox":
        db = Path(path) if path else (rekordbox_db() or (None,))[0]
        # rekordbox writes to SQLite's write-ahead file first and folds it into master.db later
        return [db, db.with_name(db.name + "-wal")] if db else []
    if lib_id == "rekordboxXml" and path:
        return [Path(path)]
    return []


def open_reader(lib_id: str, path: str | None) -> Reader:
    if lib_id == "demo":
        from .demo import DemoReader

        return DemoReader()
    if lib_id == "rekordbox":
        found = rekordbox_db()
        db, software = (Path(path), "rekordbox") if path else found or (None, "")
        if not db or not db.is_file():
            raise LibraryMissing
        try:
            from .readers.rekordbox import RekordboxReader

            reader = RekordboxReader(db)
            reader.software = software
            reader.playlists()  # decrypting happens lazily: fail here, not on the first playlist
            return reader
        except Exception as e:
            raise LibraryUnreadable(str(e)) from e
    if lib_id == "rekordboxXml":
        if not path or not Path(path).is_file():
            raise LibraryMissing
        from .readers.rekordbox_xml import RekordboxXmlReader

        try:
            return RekordboxXmlReader(Path(path))
        except Exception as e:  # ElementTree.ParseError, or an XML that isn't a rekordbox export
            raise LibraryUnreadable(str(e)) from e
    raise LibraryMissing
