"""An invented library for the preview, screenshots and `set-o-meter --demo`. Every artist, title and number is made up
(the same demo tracks as the design mock-up)."""

from .readers.base import Cue, Kind, Playlist, Track

# artist, title, length in seconds, hot cues A–D (None: no cues; a None inside: that cue is missing)
SET = [
    ("Kalt & Weit", "Nebelbank", 401, (4, 36, 365, 397)),
    ("Mira Sol", "Glass Room", 386, (0, 32, 350, 382)),
    ("Ferro Lume", "Underpass (Dub)", 422, (8, 40, 384, 416)),
    ("Haldenfeld", "Pulse Garden", 359, (0, 24, 327, 355)),
    ("Junna Vey & Ostkreuz Ensemble", "Static Bloom", 395, (2, 34, 359, 391)),
    ("Tessel", "Moth Light", 344, None),
    ("Rhea Kant", "Ferngas", 410, (0, 32, 372, None)),
    ("Osk", "Low Orbit", 377, (6, 38, 341, 373)),
    ("Mira Sol", "Second Glass", 368, (0, 28, 336, 364)),
    ("Bruch", "Iron Tide", 433, (4, 36, 397, 429)),
    ("Lumen Archiv", "Driftwerk", 391, (0, 32, 355, 387)),
    ("Kalt & Weit", "Last Ferry Home", 420, (0, 32, 390, 420)),
]
SPARE = [
    ("Haldenfeld", "Spare Room", 362, (0, 24, 330, 358)),
    ("Osk", "Exit Song", 340, (0, 30, 310, 340)),
    ("Bruch", "Coda", 318, (0, 28, 290, 318)),
    ("Pia Lenz", "Hallway Echo", 384, (0, 32, 352, 384)),
    ("Ferro Lume", "Night Bus", 402, (4, 36, 366, 398)),
    ("Tessel", "Paper Lanterns", 371, (0, 28, 339, 367)),
    ("Rhea Kant", "Kältezone", 415, (0, 32, 379, 411)),
    ("Osk", "Polar Drift", 366, (2, 30, 334, 364)),
    ("Lumen Archiv", "Spool", 388, (0, 32, 352, 384)),
    ("Mira Sol", "Third Glass", 359, (0, 28, 327, 355)),
    ("Kalt & Weit", "Morning Ferry", 412, (0, 32, 380, 412)),
    ("Bruch", "Rust Choir", 427, (4, 36, 391, 423)),
]
END = ("", "-----", 0, None)
ODD = [  # one of each timing note
    ("Ferro Lume", "Underpass (Dub)", 422, (8, 40, 300, 250)),
    ("Osk", "Low Orbit", 377, (6, 38, 341, 373), "loop"),
    ("Bruch", "Iron Tide (stream)", 0, None),
]


def _track(row) -> Track:
    artist, title, length, cues, *extra = row
    marks = (
        ()
        if cues is None
        else tuple(
            Cue(f"Hot cue {letter}", at, letter == "C" and extra == ["loop"])
            for letter, at in zip("ABCD", cues, strict=True)
            if at is not None
        )
    )
    return Track(title, artist, float(length), 124.0, marks, id=f"{artist}/{title}")


PLAYLISTS = {
    "1": (("Sets", "Hörsaal, Dec 12"), [*SET, END, *SPARE]),
    "2": (("Sets", "Hörsaal warmup, Oct 3"), [*SPARE[:6], END, *SET[:5]]),
    "3": (("Sets", "Kantine b2b, Nov 28"), [*SPARE[3:], *SET[:7]]),
    "4": (("Sets", "Odd cues"), [*SET[:2], *ODD, *SET[7:], END, *SPARE[:4], END, *SPARE[4:]]),
    "5": (("Sets", "Ends before it starts"), [END, *SET[:3], *SPARE]),
    "6": (("Crates", "Warmup, slow"), [*SPARE, *SET]),
}

# Invented dates (days before a fixed day), so "Recently changed" reads differently from the name order.
CHANGED = {
    pid: 1_764_000_000 - days * 86_400 for pid, days in {"1": 1, "2": 9, "3": 4, "4": 30, "5": 21, "6": 0}.items()
}


class DemoReader:
    software = "rekordbox 7"
    cue_names = tuple(f"Hot cue {letter}" for letter in "ABCDEFGH")

    def playlists(self) -> list[Playlist]:
        return [
            Playlist(pid, path, len(rows), order, CHANGED[pid])
            for order, (pid, (path, rows)) in enumerate(PLAYLISTS.items())
        ]

    def tracks(self, playlist_id: str) -> list[Track]:
        return [_track(row) for row in PLAYLISTS[playlist_id][1]]

    def close(self) -> None:
        pass


class DemoKind(Kind):
    """Never listed in Setup and never watched: `--demo`, the preview and the tests choose it directly."""

    id, name, sub = "demo", "Demo library", "An invented library"
    ready = True
    cue_names = DemoReader.cue_names

    def open(self, path: str | None) -> DemoReader:
        return DemoReader()
