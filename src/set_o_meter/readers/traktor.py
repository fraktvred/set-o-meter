"""Traktor Pro 2–4: reads collection.nml, the XML file Traktor keeps its whole library in. Standard library only.

Checked against collection.nml files written by Traktor 2, 3 and 4 (traktor-nml-utils' test fixtures).
"""

import xml.etree.ElementTree as ET
from pathlib import Path

from .base import OS, Cue, Kind, LibraryMissing, LibraryUnreadable, Playlist, SetupRow, Track, home_short, user_folder

HOTCUES = 8
FADE_IN, FADE_OUT, GRID, LOOP = "1", "2", "4", "5"  # CUE_V2 TYPE; 0 is a plain cue, 3 a load marker
# A cue can be a hot cue and a Fade In / Fade Out marker at once, so it may come back under both names.
CUE_NAMES = (*(f"Hot cue {n}" for n in range(1, HOTCUES + 1)), "Fade In", "Fade Out")


def _float(value: str | None) -> float:
    try:
        return float(value) if value else 0.0
    except ValueError:
        return 0.0


def _key(entry: ET.Element) -> str:
    """The id playlists use for a track: its volume, folder and file, e.g. "Macintosh HD/:Users/:dj/:a.mp3"."""
    loc = entry.find("LOCATION")
    return "" if loc is None else loc.get("VOLUME", "") + loc.get("DIR", "") + loc.get("FILE", "")


def _cues(entry: ET.Element) -> list[Cue]:
    hot: dict[str, Cue] = {}
    cues = []
    # Grid markers last: older Traktor puts its AutoGrid marker on hot cue 1, and a real cue there wins the slot.
    for c in sorted(entry.findall("CUE_V2"), key=lambda c: c.get("TYPE") == GRID):
        at, kind = _float(c.get("START")) / 1000, c.get("TYPE")  # START is in milliseconds
        loop = kind == LOOP and _float(c.get("LEN")) > 0
        hotcue = int(_float(c.get("HOTCUE", "-1")))
        if 0 <= hotcue < HOTCUES:  # -1: a cue on no hot cue button
            hot.setdefault(f"Hot cue {hotcue + 1}", Cue(f"Hot cue {hotcue + 1}", at, loop))
        if kind == FADE_IN:
            cues.append(Cue("Fade In", at))
        elif kind == FADE_OUT:
            cues.append(Cue("Fade Out", at))
    return [*hot.values(), *cues]


def _track(entry: ET.Element) -> Track:
    info, tempo = entry.find("INFO"), entry.find("TEMPO")
    length = (info.get("PLAYTIME_FLOAT") or info.get("PLAYTIME")) if info is not None else None
    return Track(
        title=entry.get("TITLE", ""),
        artist=entry.get("ARTIST", ""),
        length=_float(length),
        bpm=_float(tempo.get("BPM")) if tempo is not None else 0.0,
        cues=tuple(sorted(_cues(entry), key=lambda c: (c.at, c.name))),
        id=_key(entry),
    )


class TraktorReader:
    def __init__(self, path: Path):
        root = ET.parse(path).getroot()
        head = root.find("HEAD")
        self.software = head.get("PROGRAM", "Traktor") if head is not None else "Traktor"
        self.cue_names = CUE_NAMES
        self._entries = {_key(e): e for e in root.findall("COLLECTION/ENTRY")}
        self._lists: dict[str, tuple[tuple[str, ...], ET.Element]] = {}
        top = root.find("PLAYLISTS/NODE")  # the "$ROOT" folder
        if top is not None:
            self._walk(top, ())

    def _walk(self, folder: ET.Element, path: tuple[str, ...]) -> None:
        # Smart playlists (TYPE="SMARTLIST") hold a search, not tracks, so they aren't listed.
        for node in folder.findall("SUBNODES/NODE"):
            node_path = (*path, node.get("NAME", ""))
            if node.get("TYPE") == "FOLDER":
                self._walk(node, node_path)
            elif node.get("TYPE") == "PLAYLIST" and (playlist := node.find("PLAYLIST")) is not None:
                key = playlist.get("UUID") or "\t".join(node_path)
                self._lists[key] = (node_path, playlist)

    def close(self) -> None:
        pass  # the file was read whole and closed in __init__

    def playlists(self) -> list[Playlist]:
        # Traktor keeps no date on a playlist, so `changed` stays None.
        found = [
            Playlist(k, path, len(p.findall("ENTRY")), order)
            for order, (k, (path, p)) in enumerate(self._lists.items())
        ]
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        _, playlist = self._lists[playlist_id]
        keys = [pk.get("KEY", "") for pk in playlist.findall("ENTRY/PRIMARYKEY")]  # TYPE "TRACK" or "STEM"
        return [_track(self._entries[k]) for k in keys if k in self._entries]


def find_collection(documents: Path) -> Path | None:
    """collection.nml of the Traktor used last: each version keeps its own folder, e.g. "Traktor 3.11.1"."""
    found = list((documents / "Native Instruments").glob("Traktor*/collection.nml"))
    return max(found, key=lambda p: p.stat().st_mtime) if found else None


class TraktorKind(Kind):
    id, name, sub = "traktor", "Traktor", "Reads collection.nml, including Fade In / Fade Out markers"
    ready = True
    file_filter = "Traktor collection (*.nml)"
    cue_names = CUE_NAMES

    def _path(self, path: str | None) -> Path | None:
        return Path(path) if path else None if OS == "linux" else find_collection(user_folder("Documents"))

    def setup_row(self, path: str | None) -> SetupRow:
        found = self._path(path)
        if found and found.is_file():
            return SetupRow("found", home_short(found), True)
        if OS == "linux":
            return SetupRow("not on Linux", "Choose a collection.nml from Traktor", False)
        return SetupRow("not found", "Traktor isn't installed", False)

    def files(self, path: str | None) -> list[Path]:
        found = self._path(path)
        return [found] if found else []

    def open(self, path: str | None) -> TraktorReader:
        found = self._path(path)
        if not found or not found.is_file():
            raise LibraryMissing
        try:
            return TraktorReader(found)
        except Exception as e:  # ElementTree.ParseError, or a file that isn't a Traktor collection
            raise LibraryUnreadable(str(e)) from e

    def source(self, path: str | None) -> str:
        return "collection.nml"
