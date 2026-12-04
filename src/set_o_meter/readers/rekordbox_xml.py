"""A collection exported as XML from any rekordbox (File › Export Collection in xml format). Standard library only."""

import xml.etree.ElementTree as ET
from pathlib import Path

from .base import Cue, Kind, LibraryMissing, LibraryUnreadable, Playlist, SetupRow, Track, home_short

LETTERS = "ABCDEFGH"  # POSITION_MARK Num 0–7; Num -1 is a memory cue, not addressable by name, so not read
CUE_NAMES = tuple(f"Hot cue {letter}" for letter in LETTERS)
FOLDER, PLAYLIST = "0", "1"  # NODE Type
LOOP = "4"  # POSITION_MARK Type; 0 is a plain cue


def _float(value: str | None) -> float:
    try:
        return float(value) if value else 0.0
    except ValueError:
        return 0.0


def _track(el: ET.Element) -> Track:
    cues = []
    for pm in el.iter("POSITION_MARK"):
        num = int(pm.get("Num", "-1"))
        if 0 <= num < len(LETTERS):
            cues.append(Cue(f"Hot cue {LETTERS[num]}", _float(pm.get("Start")), pm.get("Type") == LOOP))
    return Track(
        title=el.get("Name", ""),
        artist=el.get("Artist", ""),
        length=_float(el.get("TotalTime")),
        bpm=_float(el.get("AverageBpm")),
        cues=tuple(sorted(cues, key=lambda c: (c.at, c.name))),
        # The file's location, not TrackID: it is the one thing sure to stay the same in the next export.
        id=el.get("Location", "") or el.get("TrackID", ""),
    )


class RekordboxXmlReader:
    def __init__(self, path: Path):
        root = ET.parse(path).getroot()
        product = root.find("PRODUCT")
        self.software = f"rekordbox {product.get('Version', '')}".strip() if product is not None else "rekordbox"
        self.cue_names = CUE_NAMES
        collection = root.find("COLLECTION")
        tracks = collection.findall("TRACK") if collection is not None else []
        self._by_id = {el.get("TrackID"): el for el in tracks}
        self._by_location = {el.get("Location"): el for el in tracks}
        # XML nodes have no id of their own, so a playlist's id is its folder path and name: unlike its position, that
        # survives a re-export with playlists added elsewhere. A repeated name in one folder gets " #2", " #3".
        self._nodes: dict[str, tuple[tuple[str, ...], ET.Element]] = {}
        top = root.find("PLAYLISTS/NODE")  # the unnamed ROOT folder
        if top is not None:
            self._walk(top, ())

    def _walk(self, folder: ET.Element, path: tuple[str, ...]) -> None:
        for node in folder.findall("NODE"):
            node_path = (*path, node.get("Name", ""))
            if node.get("Type") == FOLDER:
                self._walk(node, node_path)
            elif node.get("Type") == PLAYLIST:
                key, n = "\t".join(node_path), 1
                while key in self._nodes:
                    n += 1
                    key = "\t".join(node_path) + f" #{n}"
                self._nodes[key] = (node_path, node)

    def close(self) -> None:
        pass  # the file was read whole and closed in __init__

    def playlists(self) -> list[Playlist]:
        # The export keeps rekordbox's sidebar order but no dates, so `changed` stays None.
        found = [
            Playlist(k, path, len(node.findall("TRACK")), order)
            for order, (k, (path, node)) in enumerate(self._nodes.items())
        ]
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        _, node = self._nodes[playlist_id]
        by_key = self._by_location if node.get("KeyType") == "1" else self._by_id
        return [_track(by_key[e.get("Key")]) for e in node.findall("TRACK") if e.get("Key") in by_key]


class RekordboxXmlKind(Kind):
    """An XML export, read from the file the user picks."""

    id, name, sub = "rekordboxXml", "rekordbox XML", "Reads a collection exported as XML from any rekordbox"
    ready = True
    file_filter = "rekordbox XML (*.xml)"
    picked = True
    cue_names = CUE_NAMES

    def setup_row(self, path: str | None) -> SetupRow:
        if path:
            return SetupRow("found", home_short(Path(path)), True)
        return SetupRow("needs export", "Choose rekordbox.xml…", False)

    def files(self, path: str | None) -> list[Path]:
        return [Path(path)] if path else []

    def open(self, path: str | None) -> RekordboxXmlReader:
        if not path or not Path(path).is_file():
            raise LibraryMissing
        try:
            return RekordboxXmlReader(Path(path))
        except Exception as e:  # ElementTree.ParseError, or an XML that isn't a rekordbox export
            raise LibraryUnreadable(str(e)) from e
