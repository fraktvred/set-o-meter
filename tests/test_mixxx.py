"""The Mixxx reader on an invented mixxxdb.sqlite with the columns Mixxx 2.5 has (`res/schema.xml`)."""

import sqlite3
from pathlib import PureWindowsPath

import pytest

from set_o_meter.readers.base import LibraryUnreadable
from set_o_meter.readers.mixxx import MixxxKind, candidates

SCHEMA = """
CREATE TABLE library (id INTEGER PRIMARY KEY, artist TEXT, title TEXT, duration FLOAT, bpm FLOAT,
                      samplerate INTEGER, mixxx_deleted INTEGER);
CREATE TABLE Playlists (id INTEGER PRIMARY KEY, name TEXT, position INTEGER, hidden INTEGER DEFAULT 0 NOT NULL,
                        date_created DATETIME, date_modified DATETIME);
CREATE TABLE PlaylistTracks (id INTEGER PRIMARY KEY, playlist_id INTEGER, track_id INTEGER, position INTEGER,
                             pl_datetime_added);
CREATE TABLE cues (id INTEGER PRIMARY KEY, track_id INTEGER NOT NULL, type INTEGER DEFAULT 0 NOT NULL,
                   position INTEGER DEFAULT -1 NOT NULL, length INTEGER DEFAULT 0 NOT NULL,
                   hotcue INTEGER DEFAULT -1 NOT NULL, label TEXT DEFAULT '' NOT NULL);
"""
RATE = 44100
S = 2 * RATE  # one second in Mixxx's stereo samples


@pytest.fixture
def db(tmp_path):
    path = tmp_path / "mixxxdb.sqlite"
    c = sqlite3.connect(path)
    c.executescript(SCHEMA)
    c.executemany(
        "INSERT INTO library VALUES (?, ?, ?, ?, ?, ?, 0)",
        [
            (1, "Kalt & Weit", "Nebelbank", 400.5, 124.0, RATE),
            (2, "", "-----", 1.0, 0, RATE),
            (3, "Mira Sol", "Glass Room", 386.0, 0, 48000),
        ],
    )
    c.executemany(
        "INSERT INTO Playlists VALUES (?, ?, ?, ?, ?, ?)",
        [
            (1, "Auto DJ", 1, 1, "2026-09-01 10:00:00", "2026-09-01 10:00:00"),
            (2, "Warmup", 3, 0, "2026-09-01 10:00:00", "2026-09-01 10:00:00"),
            (3, "Hall, Dec 12", 2, 0, "2026-09-01 10:00:00", "2026-09-02 10:00:00"),
            (4, "2026-09-23", 4, 2, "2026-09-23 10:00:00", "2026-09-23 10:00:00"),
        ],
    )
    c.executemany(
        "INSERT INTO PlaylistTracks VALUES (?, 3, ?, ?, ?)",
        [(12, 3, 3, "2026-09-01 10:00:00"), (10, 1, 1, "2026-09-05 10:00:00"), (11, 2, 2, "2026-09-01 10:00:00")],
    )
    c.executemany(
        "INSERT INTO cues (track_id, type, position, length, hotcue) VALUES (?, ?, ?, ?, ?)",
        [
            (1, 6, 4 * S, 28 * S, -1),  # intro 0:04–0:32
            (1, 7, 365 * S, 32 * S, -1),  # outro 6:05–6:37
            (1, 1, 200 * S, 0, 0),  # hot cue 1
            (1, 1, 210 * S, 0, 12),  # hot cue 13: beyond the 8 the decks show
            (1, 2, 1 * S, 0, -1),  # the main cue: no slot
            (1, 4, 300 * S, 8 * S, 1),  # a saved loop on hot cue 2
            (3, 6, 0, 0, -1),  # an intro with only its start set
            (3, 7, -1, 380 * 2 * 48000, -1),  # an outro with only its end set
        ],
    )
    c.commit()
    c.close()
    return str(path)


def test_lists_visible_playlists_with_when_their_tracks_last_changed(db):
    r = MixxxKind().open(db)
    found = r.playlists()
    assert [(p.name, p.count, p.order) for p in found] == [("Hall, Dec 12", 3, 0), ("Warmup", 0, 1)]
    hall = found[0]
    assert hall.changed == 1788602400.0  # 2026-09-05 10:00 UTC: a track added after the playlist's own date


def test_reads_tracks_in_order_with_intro_outro_and_hot_cues(db):
    tracks = MixxxKind().open(db).tracks("3")
    assert [t.title for t in tracks] == ["Nebelbank", "-----", "Glass Room"]
    nebelbank, _, glass = tracks
    assert (nebelbank.artist, nebelbank.length, nebelbank.bpm, nebelbank.id) == ("Kalt & Weit", 400.5, 124, "1")
    assert [(c.name, c.at, c.loop) for c in nebelbank.cues] == [
        ("Intro start", 4, False),
        ("Intro end", 32, False),
        ("Hot cue 1", 200, False),
        ("Hot cue 2", 300, True),
        ("Outro start", 365, False),
        ("Outro end", 397, False),
    ]
    assert [(c.name, c.at) for c in glass.cues] == [("Intro start", 0), ("Outro end", 380)]


def test_a_database_that_isnt_mixxx_is_unreadable(tmp_path):
    path = tmp_path / "other.sqlite"
    sqlite3.connect(path).execute("CREATE TABLE t (x)").connection.close()
    with pytest.raises(LibraryUnreadable):
        MixxxKind().open(str(path))
    (tmp_path / "text.sqlite").write_text("not a database")
    with pytest.raises(LibraryUnreadable):
        MixxxKind().open(str(tmp_path / "text.sqlite"))


def test_looks_where_mixxx_keeps_its_library_on_each_os():
    win = candidates("win", PureWindowsPath("C:/Users/dj"), {"LOCALAPPDATA": r"D:\Local"})
    assert win == [PureWindowsPath(r"D:\Local\Mixxx")]
    assert candidates("win", PureWindowsPath("C:/Users/dj"), {}) == [
        PureWindowsPath(r"C:\Users\dj\AppData\Local\Mixxx")
    ]
    mac = [str(p) for p in candidates("mac", PureWindowsPath("/Users/dj"), {})]
    assert any("Library\\Application Support\\Mixxx" in p for p in mac)
    assert any("org.mixxx.mixxx" in p for p in mac)
    linux = [p.as_posix() for p in candidates("linux", PureWindowsPath("/home/dj"), {})]
    assert "/home/dj/.mixxx" in linux
