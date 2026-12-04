"""Serato DJ: crates from _Serato_/Subcrates, track details from _Serato_/database V2, hot cues from the audio files.

Crates and the database share one binary format: a 4-byte ASCII tag, a 4-byte big-endian length, the value. Tags that
start with "o" hold more fields; "t…" and "p…" values are UTF-16 big-endian text. A crate's "otrk" holds "ptrk", a
track's path; the database's "otrk" holds "pfil" (the same path), "tsng" title, "tart" artist, "tlen" length as
"mm:ss.xx" and "tbpm". Paths have no leading slash or drive: they start at the root of the drive whose _Serato_ folder
lists them. Documented in github.com/Holzhaus/serato-tags; checked against crates and databases from serato-tools'
and cratetom3u's tests.

Serato also shows the crates of every connected drive that has a _Serato_ folder of its own, so this reads those too.
"""

import getpass
import os
import struct
from dataclasses import dataclass, field
from pathlib import Path, PurePath

from .audio_length import audio_length
from .base import OS, Cue, Kind, LibraryMissing, LibraryUnreadable, Playlist, SetupRow, Track, home_short, user_folder
from .serato_db import SeratoDbReader, master_db
from .serato_tags import hot_cues

CUE_NAMES = tuple(f"Hot cue {n}" for n in range(1, 9))
DATABASE = "database V2"
ORDER = "neworder.pref"  # the sidebar's crate order: UTF-16 big-endian lines, "[crate]Gigs%%Friday"


def fields(data: bytes) -> list[tuple[str, bytes]]:
    found, at = [], 0
    while at + 8 <= len(data):
        tag, (size,) = data[at : at + 4].decode("latin-1"), struct.unpack(">I", data[at + 4 : at + 8])
        found.append((tag, data[at + 8 : at + 8 + size]))
        at += 8 + size
    return found


def _text(value: bytes) -> str:
    return value.decode("utf-16-be", errors="replace").rstrip("\x00")


def _length(text: str) -> float:
    """ "05:23.45" or "1:05:23.45" in seconds; 0 when Serato hasn't analysed the file."""
    try:
        return sum(float(part) * 60**i for i, part in enumerate(reversed(text.split(":"))))
    except ValueError:
        return 0.0


def crate_paths(data: bytes) -> list[str]:
    return [_text(v) for tag, track in fields(data) if tag == "otrk" for t, v in fields(track) if t == "ptrk"]


def database_tracks(data: bytes) -> dict[str, dict[str, str]]:
    """The database's tracks by path, each a {tag: text} of its text fields."""
    tracks = {}
    for tag, value in fields(data):
        if tag == "otrk":
            track = {t: _text(v) for t, v in fields(value) if t[0] in "tp"}
            tracks[track.get("pfil", "")] = track
    return tracks


def sidebar_order(data: bytes) -> list[str]:
    """Crate names (as their files are named) in the order Serato's sidebar shows them. Checked against serato-tools'
    and Track-Studio's readers of the same file; no real one was at hand."""
    lines = data.decode("utf-16-be", errors="replace").lstrip("\ufeff").splitlines()
    return [line.removeprefix("[crate]").strip() for line in lines if line.startswith("[crate]")]


def drive_root(serato: Path) -> Path:
    """Where the paths of this _Serato_ folder start. The one in the Music folder lists the system drive's files (paths
    from / or C:\\); one on another drive sits at its root."""
    try:
        serato.relative_to(user_folder("Music"))
        return Path(serato.anchor)
    except ValueError:
        return serato.parent


def drive_seratos() -> list[Path]:
    """The _Serato_ folders at the roots of connected drives: USB sticks, external disks, SD cards. shortcut: a network
    drive that has gone away may make this wait for the system's timeout; skip those if it bites."""
    if OS == "mac":
        roots = [p for p in Path("/Volumes").glob("*") if not p.is_symlink()]  # the startup disk is a link to /
    elif OS == "win":
        system = os.environ.get("SystemDrive", "C:").upper()
        roots = [Path(d) for d in os.listdrives() if not d.upper().startswith(system)]
    else:
        user = getpass.getuser()
        roots = [p for pattern in (f"/media/{user}/*", f"/run/media/{user}/*", "/media/*", "/mnt/*")
                 for p in Path("/").glob(pattern.lstrip("/"))]  # fmt: skip
    return [r / "_Serato_" for r in dict.fromkeys(roots) if (r / "_Serato_" / DATABASE).is_file()]


@dataclass
class Folder:
    """One _Serato_ folder: the library's own, or a connected drive's."""

    path: Path
    label: str | None  # the drive's name, shown above its crates; None for the library's own folder
    root: Path = field(init=False)
    tracks: dict = field(init=False)

    def __post_init__(self):
        self.root = drive_root(self.path)
        db = self.path / DATABASE
        self.tracks = database_tracks(db.read_bytes()) if db.is_file() else {}

    def crates(self) -> list[Path]:
        # Smart crates (SmartCrates/*.scrate) hold rules, not tracks, so they aren't listed.
        return sorted((self.path / "Subcrates").glob("*.crate"))

    def order(self) -> list[str]:
        file = self.path / ORDER
        return sidebar_order(file.read_bytes()) if file.is_file() else []

    def crate_id(self, crate: Path) -> str:
        # The library's own crates keep their bare name, so a saved set-end line survives drives coming and going.
        return crate.stem if self.label is None else f"{self.label}\t{crate.stem}"


class SeratoReader:
    def __init__(self, serato: Path, drives: list[Path] | None = None):
        others = [d for d in (drive_seratos() if drives is None else drives) if d != serato]
        self._folders = [Folder(serato, None), *(Folder(d, d.parent.name or d.anchor) for d in others)]
        self.software = "Serato DJ"
        self.cue_names = CUE_NAMES

    def close(self) -> None:
        pass  # every file was read whole and closed

    def playlists(self) -> list[Playlist]:
        found = []
        for folder in self._folders:
            # Sidebar order: as neworder.pref lists them; crates it doesn't list follow, by name.
            listed = {name: i for i, name in enumerate(folder.order())}
            crates = sorted(
                folder.crates(), key=lambda c: (c.stem not in listed, listed.get(c.stem, 0), c.stem.lower())
            )
            for crate in crates:
                # A subcrate's file name is its path, joined by "%%": "Gigs%%Friday.crate".
                path = (*([folder.label] if folder.label else []), *crate.stem.split("%%"))
                count = len(crate_paths(crate.read_bytes()))
                found.append(Playlist(folder.crate_id(crate), path, count, len(found), crate.stat().st_mtime))
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        label, _, stem = playlist_id.rpartition("\t")
        folder = next(f for f in self._folders if (f.label or "") == label)
        crate = folder.path / "Subcrates" / f"{stem}.crate"
        return [self._track(folder, p) for p in crate_paths(crate.read_bytes())]

    def _track(self, folder: Folder, path: str) -> Track:
        info = folder.tracks.get(path, {})
        relative = PurePath(path.replace("\\", "/"))
        file = Path(path) if path[1:2] == ":" else folder.root.joinpath(*relative.parts)  # "C:…": already absolute
        bpm = info.get("tbpm", "")
        return Track(
            title=info.get("tsng") or relative.stem,
            artist=info.get("tart", ""),
            length=_length(info.get("tlen", "")) or audio_length(file),  # most records have no tlen
            bpm=float(bpm) if bpm.replace(".", "", 1).isdigit() else 0.0,
            cues=tuple(sorted((Cue(f"Hot cue {i + 1}", at) for i, at in hot_cues(file) if i < 8), key=lambda c: c.at)),
            id=path,
        )


class SeratoKind(Kind):
    """Serato 4 and 5 keep the library in master.sqlite (`serato_db`), which wins whenever it exists; Serato 3's is the
    _Serato_ folder, which the user points to by choosing its "database V2" file."""

    id, name, sub = "serato", "Serato DJ", "Reads crates and the cues stored in your files"
    ready = True
    file_filter = "Serato library (*.*)"  # "database V2" has no extension for a filter to name
    cue_names = CUE_NAMES

    def _master(self, path: str | None) -> Path | None:
        """The Serato 4/5 library to read: the chosen file if it is one, else the default one if Serato made it."""
        if path:
            return Path(path) if Path(path).suffix == ".sqlite" else None
        found = master_db()
        return found if found and found.is_file() else None

    def _dir(self, path: str | None) -> Path | None:
        if path:
            return Path(path).parent
        return None if OS == "linux" else user_folder("Music") / "_Serato_"

    def setup_row(self, path: str | None) -> SetupRow:
        master = self._master(path)
        if master and master.is_file():
            return SetupRow("found", home_short(master.parent), True)
        serato = self._dir(path)
        if serato and (serato / DATABASE).is_file():
            return SetupRow("found", home_short(serato), True)
        if OS == "linux":
            return SetupRow("not on Linux", "Choose _Serato_/database V2 on a drive", False)
        return SetupRow("not found", "Serato DJ isn't installed", False)

    def files(self, path: str | None) -> list[Path]:
        if master := self._master(path):
            return [master, master.with_name(master.name + "-wal")]
        # Crates added, and drives plugged in, after this was asked aren't watched; the check on the next window focus
        # still finds them.
        serato = self._dir(path)
        if not serato:
            return []
        folders = [serato, *(d for d in drive_seratos() if d != serato)]
        return [f for d in folders for f in (d / DATABASE, d / ORDER, *(d / "Subcrates").glob("*.crate"))]

    def open(self, path: str | None) -> SeratoReader | SeratoDbReader:
        if master := self._master(path):
            reader = SeratoDbReader(master)  # raises LibraryMissing / LibraryUnreadable itself
            try:
                reader.playlists()
                return reader
            except Exception as e:  # a schema this reader doesn't know
                reader.close()
                raise LibraryUnreadable(str(e)) from e
        serato = self._dir(path)
        if not serato or not (serato / DATABASE).is_file():
            raise LibraryMissing
        try:
            reader = SeratoReader(serato)
            reader.playlists()
            return reader
        except Exception as e:  # a damaged database or crate
            raise LibraryUnreadable(str(e)) from e

    def source(self, path: str | None) -> str:
        master = self._master(path)
        return master.name if master else DATABASE
