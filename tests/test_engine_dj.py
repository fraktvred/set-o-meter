"""The Engine DJ reader on invented m.db files with the tables of both schemas: 2.x (Engine DJ 2.0–4.0, a track's
blobs on Track) and 3.x (4.3 and newer, in PerformanceData). Blobs are encoded as libdjinterop encodes them."""

import sqlite3
import struct
import zlib

import pytest

from set_o_meter.readers.base import LibraryUnreadable
from set_o_meter.readers.engine_dj import EngineKind, linked_order

UUID = "6a1f0c2e-0000-4000-8000-000000000001"
TABLES = """
CREATE TABLE Information (id INTEGER PRIMARY KEY, uuid TEXT, schemaVersionMajor INTEGER, schemaVersionMinor INTEGER);
CREATE TABLE Playlist (id INTEGER PRIMARY KEY, title TEXT, parentListId INTEGER, isPersisted BOOLEAN,
                       nextListId INTEGER, lastEditTime DATETIME, isExplicitlyExported BOOLEAN);
CREATE TABLE PlaylistEntity (id INTEGER PRIMARY KEY, listId INTEGER, trackId INTEGER, databaseUuid TEXT,
                             nextEntityId INTEGER, membershipReference INTEGER);
"""
TRACK = "id INTEGER PRIMARY KEY, length INTEGER, bpm INTEGER, bpmAnalyzed REAL, title TEXT, artist TEXT, filename TEXT"


def qcompress(raw: bytes) -> bytes:
    return struct.pack(">I", len(raw)) + zlib.compress(raw)


def track_data(rate: float) -> bytes:
    return qcompress(struct.pack(">dqiddd", rate, int(rate * 300), 0, 0.5, 0.5, 0.5))


def quick_cues(seconds: list[float | None], rate: float) -> bytes:
    raw = struct.pack(">q", len(seconds))
    for n, s in enumerate(seconds):
        label = f"Cue {n + 1}".encode() if s is not None else b""
        raw += (
            bytes([len(label)]) + label + struct.pack(">d", s * rate if s is not None else -1.0) + b"\xff\x10\x20\x30"
        )
    return qcompress(raw + struct.pack(">dBd", 0.0, 0, 0.0))


def build(path, schema: int) -> str:
    c = sqlite3.connect(path)
    c.executescript(TABLES)
    c.execute("INSERT INTO Information VALUES (1, ?, ?, 0)", (UUID, schema))
    if schema == 2:
        c.execute(f"CREATE TABLE Track ({TRACK}, trackData BLOB, quickCues BLOB)")
    else:
        c.execute(f"CREATE TABLE Track ({TRACK})")
        c.execute("CREATE TABLE PerformanceData (trackId INTEGER PRIMARY KEY, trackData BLOB, quickCues BLOB)")
    rows = [
        (1, "Nebelbank", "Kalt & Weit", 401, 44100.0, [4, 36, None, 397, None, None, None, 200]),
        (2, "-----", "", 1, 0.0, None),
        (3, "Glass Room", "Mira Sol", 386, 48000.0, [None] * 8),
    ]
    for i, title, artist, length, rate, cues in rows:
        blobs = (track_data(rate), quick_cues(cues, rate)) if cues is not None else (b"", b"")
        c.execute("INSERT INTO Track (id, length, bpm, bpmAnalyzed, title, artist) VALUES (?, ?, 124, ?, ?, ?)",
                  (i, length, 123.9 if i == 1 else None, title, artist))  # fmt: skip
        if schema == 2:
            c.execute("UPDATE Track SET trackData = ?, quickCues = ? WHERE id = ?", (*blobs, i))
        else:
            c.execute("INSERT INTO PerformanceData VALUES (?, ?, ?)", (i, *blobs))
    # Sidebar: Sets (holding Friday), then Warmup; linked by nextListId, ids out of order on purpose.
    c.executemany(
        "INSERT INTO Playlist VALUES (?, ?, ?, 1, ?, ?, 0)",
        [(5, "Warmup", 0, 0, "2026-09-01 10:00:00"), (7, "Sets", 0, 5, "2026-09-02 10:00:00"),
         (9, "Friday", 7, 0, "2026-09-03 10:00:00")],
    )  # fmt: skip
    # Friday plays 3, then 2, then 1; entry 23 comes from another database (a drive) and names its own track 1.
    c.executemany(
        "INSERT INTO PlaylistEntity VALUES (?, 9, ?, ?, ?, 0)",
        [(20, 1, UUID, 0), (21, 3, UUID, 22), (22, 2, UUID, 20), (23, 1, "another-database", 0)],
    )
    c.commit()
    c.close()
    return str(path)


@pytest.fixture(params=[2, 3], ids=["schema 2", "schema 3"])
def db(request, tmp_path):
    return build(tmp_path / "m.db", request.param)


def test_lists_every_list_with_its_folder_path_and_sidebar_order(db):
    found = EngineKind().open(db).playlists()
    assert [(p.id, p.path, p.count, p.order) for p in found] == [
        ("7", ("Sets",), 0, 0),
        ("9", ("Sets", "Friday"), 3, 1),
        ("5", ("Warmup",), 0, 2),
    ]
    assert found[1].changed == 1788429600.0  # 2026-09-03 10:00 UTC


def test_reads_tracks_in_linked_order_with_hot_cues_in_seconds(db):
    tracks = EngineKind().open(db).tracks("9")
    assert [t.title for t in tracks] == ["Glass Room", "-----", "Nebelbank"]
    glass, end, nebelbank = tracks
    assert (nebelbank.artist, nebelbank.length, nebelbank.bpm, nebelbank.id) == ("Kalt & Weit", 401, 123.9, "1")
    assert [(c.name, c.at) for c in nebelbank.cues] == [
        ("Hot cue 1", 4),
        ("Hot cue 2", 36),
        ("Hot cue 8", 200),
        ("Hot cue 4", 397),
    ]
    assert glass.cues == () and end.cues == () and glass.bpm == 124  # no analysed BPM: the tag's


def test_a_damaged_cue_blob_plays_as_no_cues(tmp_path):
    path = build(tmp_path / "m.db", 2)
    c = sqlite3.connect(path)
    truncated = struct.pack(">q", 8) + b"\x05Drop"  # eight cues announced, the first cut off in its position
    c.execute("UPDATE Track SET quickCues = ? WHERE id = 1", (qcompress(truncated),))
    c.commit()
    c.close()
    assert EngineKind().open(path).tracks("9")[2].cues == ()


def test_an_unknown_schema_is_unreadable(tmp_path):
    path = build(tmp_path / "m.db", 2)
    c = sqlite3.connect(path)
    c.execute("UPDATE Information SET schemaVersionMajor = 9")
    c.commit()
    c.close()
    with pytest.raises(LibraryUnreadable):
        EngineKind().open(path)


def test_linked_order_survives_a_loop():
    rows = [{"id": 1, "next": 2}, {"id": 2, "next": 1}, {"id": 3, "next": 0}]
    assert [r["id"] for r in linked_order(rows, "next")] == [3, 1, 2]
