"""The Serato 4/5 reader on an invented master.sqlite: the tables and columns it reads, as Serato 5.1 names them."""

import sqlite3
from pathlib import Path

import pytest

from set_o_meter.readers import serato as serato_module
from set_o_meter.readers.base import LibraryUnreadable
from set_o_meter.readers.serato import SeratoKind
from set_o_meter.readers.serato_db import drive_root


def flac(rate: int, samples: int) -> bytes:
    """A FLAC file's STREAMINFO alone: enough for its length."""
    info = b"\x00" * 10 + ((rate << 44) | (1 << 41) | (15 << 36) | samples).to_bytes(8, "big") + b"\x00" * 16
    return b"fLaC" + b"\x80" + (34).to_bytes(3, "big") + info


SCHEMA = """
CREATE TABLE space (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE container (id INTEGER PRIMARY KEY, parent_id INTEGER, name TEXT NOT NULL, type INTEGER DEFAULT 1,
    list_order INTEGER NOT NULL, space_id INTEGER, time_added INTEGER NOT NULL DEFAULT 0);
CREATE TABLE location_container (id INTEGER PRIMARY KEY, container_id INTEGER NOT NULL, location_id INTEGER NOT NULL);
CREATE TABLE container_asset (id INTEGER PRIMARY KEY, asset_id INTEGER NOT NULL,
    location_container_id INTEGER NOT NULL, list_order INTEGER NOT NULL, time_added INTEGER NOT NULL DEFAULT 0);
CREATE TABLE asset (id INTEGER PRIMARY KEY, location_id INTEGER NOT NULL, portable_id TEXT NOT NULL DEFAULT '',
    artist TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '', bpm REAL, length_sec INTEGER, length_ms INTEGER);
CREATE TABLE connection (location_id INTEGER PRIMARY KEY NOT NULL, database_uri TEXT NOT NULL);
"""


@pytest.fixture
def master(tmp_path, monkeypatch):
    monkeypatch.setattr(serato_module, "drive_seratos", lambda: [])
    stick = tmp_path / "BOOTH USB"
    (stick / "Tracks").mkdir(parents=True)
    (stick / "Tracks" / "kiln.flac").write_bytes(flac(44100, 44100 * 300))  # no length in the database: read the file
    path = tmp_path / "master.sqlite"
    db = sqlite3.connect(path)
    db.executescript(SCHEMA)
    db.executemany("INSERT INTO space VALUES (?, ?)", [(1, "Serato Library"), (2, "Prepare")])
    db.executemany(
        "INSERT INTO container (id, parent_id, name, type, list_order, space_id, time_added) VALUES (?,?,?,?,?,?,?)",
        [
            (1, None, "root", 0, 0, 1, 0),
            (2, 1, "Warmup", 1, 1, 1, 100),
            (3, 1, "Sets", 1, 0, 1, 100),
            (4, 3, "Hall, Dec 12", 1, 0, None, 100),  # a subcrate may not name its space
            (5, 1, "New this week", 2, 2, 1, 100),  # a smart crate: rules, not tracks
            (6, None, "prepare", 0, 0, 2, 0),
            (7, 6, "Prepare", 1, 0, 2, 100),
        ],
    )
    db.executemany("INSERT INTO location_container VALUES (?, ?, ?)", [(1, 4, 3), (2, 4, 9), (3, 7, 3)])
    db.executemany(
        "INSERT INTO asset (id, location_id, portable_id, artist, name, bpm, length_sec, length_ms) "
        "VALUES (?,?,?,?,?,?,?,?)",
        [
            (1, 3, "Users/dj/Music/nebelbank.mp3", "Kalt & Weit", "Nebelbank", 124.0, 401, 401_500),
            (2, 3, "Users/dj/Music/end.mp3", "", "-----", None, None, None),
            (3, 9, "Tracks/kiln.flac", "Mira Sol", "Kiln", 122.5, None, None),
        ],
    )
    # One crate holds tracks from two locations: the computer's drive and the stick.
    db.executemany(
        "INSERT INTO container_asset (asset_id, location_container_id, list_order, time_added) VALUES (?,?,?,?)",
        [(3, 2, 0, 500), (2, 1, 2, 300), (1, 1, 1, 300), (1, 3, 0, 900)],
    )
    db.executemany(
        "INSERT INTO connection VALUES (?, ?)",
        [(3, "file:///Users/dj/Library/Application%20Support/Serato/Library/root.sqlite"),
         (9, (stick / "_Serato_" / "Library" / "location.sqlite").as_uri())],
    )  # fmt: skip
    db.commit()
    db.close()
    return str(path)


def test_lists_library_crates_with_their_path_in_sidebar_order(master):
    found = SeratoKind().open(master).playlists()
    assert [(p.id, p.path, p.count, p.order, p.changed) for p in found] == [
        ("Sets", ("Sets",), 0, 0, 100),
        ("Sets%%Hall, Dec 12", ("Sets", "Hall, Dec 12"), 3, 1, 500),
        ("Warmup", ("Warmup",), 0, 2, 100),
    ]


def test_reads_tracks_in_crate_order_with_lengths_and_drive_paths(master):
    tracks = SeratoKind().open(master).tracks("Sets%%Hall, Dec 12")
    assert [(t.title, t.artist, t.length, t.bpm, t.id) for t in tracks] == [
        ("Kiln", "Mira Sol", 300.0, 122.5, "Tracks/kiln.flac"),  # length from the file on the stick
        ("Nebelbank", "Kalt & Weit", 401.5, 124.0, "Users/dj/Music/nebelbank.mp3"),
        ("-----", "", 0.0, 0.0, "Users/dj/Music/end.mp3"),
    ]


def test_master_sqlite_is_the_watched_and_named_file(master):
    kind = SeratoKind()
    assert [p.name for p in kind.files(master)] == ["master.sqlite", "master.sqlite-wal"]
    assert kind.source(master) == "master.sqlite"


def test_a_database_that_is_not_seratos_is_unreadable(tmp_path):
    sqlite3.connect(tmp_path / "other.sqlite").execute("CREATE TABLE t (x)").connection.close()
    with pytest.raises(LibraryUnreadable):
        SeratoKind().open(str(tmp_path / "other.sqlite"))


@pytest.mark.parametrize(
    "uri, root",
    [
        ("file:///Volumes/BOOTH%20USB/_Serato_/Library/location.sqlite", "/Volumes/BOOTH USB"),
        ("file:///Users/dj/Library/Application%20Support/Serato/Library/root.sqlite", None),
    ],
)
def test_drive_root(uri, root):
    assert drive_root(uri) == (Path(root) if root else None)
