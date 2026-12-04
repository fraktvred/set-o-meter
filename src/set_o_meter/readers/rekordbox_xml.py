"""A collection exported as XML from any rekordbox (File › Export Collection in xml format). Standard library only."""

import xml.etree.ElementTree as ET
from pathlib import Path

from .base import MEMORY_CUE_NAMES, Cue, Playlist, Track, memory_cues

LETTERS = "ABCDEFGH"  # POSITION_MARK Num 0–7; Num -1 is a memory cue
CUE_NAMES = (*(f"Hot cue {letter}" for letter in LETTERS), *MEMORY_CUE_NAMES)
FOLDER, PLAYLIST = "0", "1"  # NODE Type
LOOP = "4"  # POSITION_MARK Type; 0 is a plain cue


def _float(value: str | None) -> float:
    try:
        return float(value) if value else 0.0
    except ValueError:
        return 0.0


def _track(el: ET.Element) -> Track:
    cues, memory = [], []
    for pm in el.iter("POSITION_MARK"):
        num = int(pm.get("Num", "-1"))
        at, loop = _float(pm.get("Start")), pm.get("Type") == LOOP
        if 0 <= num < len(LETTERS):
            cues.append(Cue(f"Hot cue {LETTERS[num]}", at, loop))
        elif num == -1:
            memory.append(Cue("", at, loop))
    cues += memory_cues(memory)
    return Track(
        title=el.get("Name", ""),
        artist=el.get("Artist", ""),
        length=_float(el.get("TotalTime")),
        bpm=_float(el.get("AverageBpm")),
        cues=tuple(cues),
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
        # Playlist ids are the node's position path ("0.3.1"): XML nodes have no id of their own.
        self._nodes: dict[str, tuple[tuple[str, ...], ET.Element]] = {}
        top = root.find("PLAYLISTS/NODE")  # the unnamed ROOT folder
        if top is not None:
            self._walk(top, (), "")

    def _walk(self, folder: ET.Element, path: tuple[str, ...], key: str) -> None:
        for i, node in enumerate(folder.findall("NODE")):
            node_key = f"{key}.{i}" if key else str(i)
            node_path = (*path, node.get("Name", ""))
            if node.get("Type") == FOLDER:
                self._walk(node, node_path, node_key)
            elif node.get("Type") == PLAYLIST:
                self._nodes[node_key] = (node_path, node)

    def playlists(self) -> list[Playlist]:
        found = [Playlist(k, path, len(node.findall("TRACK"))) for k, (path, node) in self._nodes.items()]
        return sorted(found, key=lambda p: [part.lower() for part in p.path])

    def tracks(self, playlist_id: str) -> list[Track]:
        _, node = self._nodes[playlist_id]
        by_key = self._by_location if node.get("KeyType") == "1" else self._by_id
        return [_track(by_key[e.get("Key")]) for e in node.findall("TRACK") if e.get("Key") in by_key]
