"""Serato DJ: crates from _Serato_/Subcrates, track details from _Serato_/database V2, hot cues from the audio files.

Crates and the database share one binary format: a 4-byte ASCII tag, a 4-byte big-endian length, the value. Tags that
start with "o" hold more fields; "t…" and "p…" values are UTF-16 big-endian text. A crate's "otrk" holds "ptrk", a
track's path; the database's "otrk" holds "pfil" (the same path), "tsng" title, "tart" artist, "tlen" length as
"mm:ss.xx" and "tbpm". Paths have no leading slash or drive: they start at the root of the drive whose _Serato_ folder
lists them. Documented in github.com/Holzhaus/serato-tags; checked against crates and databases from serato-tools'
and cratetom3u's tests.
"""

import struct
from pathlib import Path, PurePath

from .base import OS, Cue, Kind, LibraryMissing, LibraryUnreadable, Playlist, SetupRow, Track, home_short, user_folder
from .serato_tags import hot_cues

CUE_NAMES = tuple(f"Hot cue {n}" for n in range(1, 9))
DATABASE = "database V2"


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


def drive_root(serato: Path) -> Path:
    """Where the paths of this _Serato_ folder start. The one in the Music folder lists the system drive's files (paths
    from / or C:\\); one on another drive sits at its root. shortcut: only the chosen _Serato_ folder is read, not the
    ones Serato also merges in from connected drives."""
    try:
        serato.relative_to(user_folder("Music"))
        return Path(serato.anchor)
    except ValueError:
        return serato.parent


class SeratoReader:
    def __init__(self, serato: Path):
        self._dir = serato
        self._root = drive_root(serato)
        db = serato / DATABASE
        self._tracks = database_tracks(db.read_bytes()) if db.is_file() else {}
        self.software = "Serato DJ"
        self.cue_names = CUE_NAMES

    def close(self) -> None:
        pass  # every file was read whole and closed

    def _crates(self) -> list[Path]:
        # Smart crates (SmartCrates/*.scrate) hold rules, not tracks, so they aren't listed.
        return sorted((self._dir / "Subcrates").glob("*.crate"))

    def playlists(self) -> list[Playlist]:
        found = []
        for crate in self._crates():
            # A subcrate's file name is its path, joined by "%%": "Gigs%%Friday.crate".
            # shortcut: the sidebar order (neworder.pref) isn't read, so "As in Serato" is the name order.
            path = tuple(crate.stem.split("%%"))
            found.append(Playlist(crate.stem, path, len(crate_paths(crate.read_bytes())), 0, crate.stat().st_mtime))
        found.sort(key=lambda p: [part.lower() for part in p.path])
        return [Playlist(p.id, p.path, p.count, i, p.changed) for i, p in enumerate(found)]

    def tracks(self, playlist_id: str) -> list[Track]:
        crate = self._dir / "Subcrates" / f"{playlist_id}.crate"
        return [self._track(p) for p in crate_paths(crate.read_bytes())]

    def _track(self, path: str) -> Track:
        info = self._tracks.get(path, {})
        relative = PurePath(path.replace("\\", "/"))
        file = Path(path) if path[1:2] == ":" else self._root.joinpath(*relative.parts)  # "C:…": already absolute
        bpm = info.get("tbpm", "")
        return Track(
            title=info.get("tsng") or relative.stem,
            artist=info.get("tart", ""),
            length=_length(info.get("tlen", "")),
            bpm=float(bpm) if bpm.replace(".", "", 1).isdigit() else 0.0,
            cues=tuple(sorted((Cue(f"Hot cue {i + 1}", at) for i, at in hot_cues(file) if i < 8), key=lambda c: c.at)),
            id=path,
        )


class SeratoKind(Kind):
    """Serato's library is the _Serato_ folder; the user points to it by choosing its "database V2" file."""

    id, name, sub = "serato", "Serato DJ", "Reads crates and the cues stored in your files"
    ready = True
    file_filter = "Serato library (*.*)"  # "database V2" has no extension for a filter to name
    cue_names = CUE_NAMES

    def _dir(self, path: str | None) -> Path | None:
        if path:
            return Path(path).parent
        return None if OS == "linux" else user_folder("Music") / "_Serato_"

    def setup_row(self, path: str | None) -> SetupRow:
        serato = self._dir(path)
        if serato and (serato / DATABASE).is_file():
            return SetupRow("found", home_short(serato), True)
        if OS == "linux":
            return SetupRow("not on Linux", "Choose _Serato_/database V2 on a drive", False)
        return SetupRow("not found", "Serato DJ isn't installed", False)

    def files(self, path: str | None) -> list[Path]:
        # Crates added after this was asked aren't watched; the check on the next window focus still finds them.
        serato = self._dir(path)
        return [serato / DATABASE, *(serato / "Subcrates").glob("*.crate")] if serato else []

    def open(self, path: str | None) -> SeratoReader:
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
        return DATABASE
