"""The Serato reader on an invented _Serato_ folder, with hot cues tagged into audio files the way Serato writes them:
ID3 in MP3, WAV and AIFF, a freeform atom in M4A, a Vorbis comment in FLAC."""

import base64
import struct
import wave

import pytest

from set_o_meter.readers import serato as serato_module
from set_o_meter.readers.serato import SeratoKind, SeratoReader
from set_o_meter.readers.serato_tags import HEADER, cues_from_markers2, hot_cues


def field(tag: str, value: bytes) -> bytes:
    return tag.encode() + struct.pack(">I", len(value)) + value


def text(tag: str, value: str) -> bytes:
    return field(tag, value.encode("utf-16-be"))


def crate(paths: list[str]) -> bytes:
    return text("vrsn", "1.0/Serato ScratchLive Crate") + b"".join(field("otrk", text("ptrk", p)) for p in paths)


def database(tracks: list[dict]) -> bytes:
    body = b"".join(field("otrk", b"".join(text(k, v) for k, v in t.items())) for t in tracks)
    return text("vrsn", "2.0/Serato Scratch LIVE Database") + body


def markers2(cues: list[tuple[int, int]]) -> bytes:
    """GEOB content for hot cues given as (index, milliseconds), as Serato writes it: base64 in 72-character lines with
    its padding dropped, then zero bytes."""
    entries = b""
    for index, ms in cues:
        data = b"\x00" + bytes([index]) + struct.pack(">I", ms) + b"\x00\xcc\x00\x00\x00\x00" + b"Drop\x00"
        entries += b"CUE\x00" + struct.pack(">I", len(data)) + data
    encoded = base64.b64encode(b"\x01\x01" + entries + b"\x00").rstrip(b"=")
    return b"\x01\x01" + b"\n".join(encoded[i : i + 72] for i in range(0, len(encoded), 72)) + b"\x00" * 16


def syncsafe(n: int) -> bytes:
    return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])


def id3(content: bytes) -> bytes:
    """An ID3v2.4 tag with a text frame, then the Markers2 GEOB frame."""
    title = b"\x03Invented\x00"
    geob = b"\x00application/octet-stream\x00\x00Serato Markers2\x00" + content
    frames = b"TIT2" + syncsafe(len(title)) + b"\x00\x00" + title + b"GEOB" + syncsafe(len(geob)) + b"\x00\x00" + geob
    return b"ID3\x04\x00\x00" + syncsafe(len(frames) + 32) + frames + b"\x00" * 32


def chunked(form: bytes, kind: bytes, tag: bytes, big: bool) -> bytes:
    size = ">I" if big else "<I"
    chunks = (
        b"fmt "
        + struct.pack(size, 2)
        + b"\x00\x00"
        + kind
        + struct.pack(size, len(tag))
        + tag
        + b"\x00" * (len(tag) & 1)
    )
    return form + struct.pack(size, 4 + len(chunks)) + (b"AIFF" if big else b"WAVE") + chunks


def atom(kind: bytes, body: bytes) -> bytes:
    return struct.pack(">I", 8 + len(body)) + kind + body


def m4a(content: bytes) -> bytes:
    value = base64.b64encode(HEADER + content)
    freeform = atom(b"mean", b"\x00" * 4 + b"com.serato.dj") + atom(b"name", b"\x00" * 4 + b"markersv2")
    freeform += atom(b"data", b"\x00\x00\x00\x01\x00\x00\x00\x00" + value)
    ilst = atom(b"ilst", atom(b"\xa9nam", b"") + atom(b"----", freeform))
    return atom(b"ftyp", b"M4A \x00\x00\x00\x00") + atom(b"moov", atom(b"udta", atom(b"meta", b"\x00" * 4 + ilst)))


def flac(content: bytes) -> bytes:
    comment = b"SERATO_MARKERS_V2=" + base64.b64encode(HEADER + content)
    vorbis = struct.pack("<I", 6) + b"vendor" + struct.pack("<I", 1) + struct.pack("<I", len(comment)) + comment
    streaminfo = b"\x00" + (34).to_bytes(3, "big") + b"\x00" * 34
    return b"fLaC" + streaminfo + bytes([0x84]) + len(vorbis).to_bytes(3, "big") + vorbis


CUES = [(0, 4000), (1, 36000), (3, 397000), (8, 500000)]  # hot cue 9 is beyond the 8 slots read
FILES = {
    "nebelbank.mp3": id3(markers2(CUES)) + b"\xff\xfb" + b"\x00" * 100,
    "glass.wav": chunked(b"RIFF", b"id3 ", id3(markers2(CUES)), big=False),
    "loft.aiff": chunked(b"FORM", b"ID3 ", id3(markers2(CUES)), big=True),
    "neon.m4a": m4a(markers2(CUES)),
    "kiln.flac": flac(markers2(CUES)),
}
EXPECTED = [(0, 4.0), (1, 36.0), (3, 397.0), (8, 500.0)]


@pytest.mark.parametrize("name", FILES)
def test_reads_hot_cues_from_every_kind_of_file(tmp_path, name):
    (tmp_path / name).write_bytes(FILES[name])
    assert hot_cues(tmp_path / name) == tuple(EXPECTED)


def test_a_file_without_cues_or_missing_has_none(tmp_path):
    (tmp_path / "plain.mp3").write_bytes(b"\xff\xfb" + b"\x00" * 100)
    assert hot_cues(tmp_path / "plain.mp3") == ()
    assert hot_cues(tmp_path / "gone.mp3") == ()


def test_padding_serato_drops_is_put_back():
    for ms in range(0, 2000, 137):  # payload lengths of every size mod 4
        assert cues_from_markers2(markers2([(2, ms)])) == [(2, ms / 1000)]


@pytest.fixture
def library(tmp_path, monkeypatch):
    """A _Serato_ folder on a drive: its paths start at the drive's root, here tmp_path. No other drive is connected,
    whatever this machine has plugged in."""
    monkeypatch.setattr(serato_module, "drive_seratos", lambda: [])
    music = tmp_path / "Music"
    music.mkdir()
    for name, data in FILES.items():
        (music / name).write_bytes(data)
    serato = tmp_path / "_Serato_"
    (serato / "Subcrates").mkdir(parents=True)
    (serato / "database V2").write_bytes(
        database(
            [
                {"pfil": "Music/nebelbank.mp3", "tsng": "Nebelbank", "tart": "Kalt & Weit", "tlen": "06:41.50",
                 "tbpm": "124.00"},
                {"pfil": "Music/end.mp3", "tsng": "-----"},
                {"pfil": "Music/glass.wav", "tsng": "Glass Room", "tart": "Mira Sol", "tlen": "1:02:03.25"},
            ]
        )
    )  # fmt: skip
    (serato / "Subcrates" / "Sets%%Hall, Dec 12.crate").write_bytes(
        crate(["Music/glass.wav", "Music/end.mp3", "Music/nebelbank.mp3", "Music/not in database.mp3"])
    )
    (serato / "Subcrates" / "Warmup.crate").write_bytes(crate([]))
    return str(serato / "database V2")


def test_lists_crates_with_their_subcrate_path(library):
    found = SeratoKind().open(library).playlists()
    assert [(p.id, p.path, p.count, p.order) for p in found] == [
        ("Sets%%Hall, Dec 12", ("Sets", "Hall, Dec 12"), 4, 0),
        ("Warmup", ("Warmup",), 0, 1),
    ]
    assert all(p.changed for p in found)  # the crate file's time: when its track list last changed


def test_reads_tracks_with_database_details_and_cues_from_the_files(library):
    tracks = SeratoKind().open(library).tracks("Sets%%Hall, Dec 12")
    assert [t.title for t in tracks] == ["Glass Room", "-----", "Nebelbank", "not in database"]
    glass, _, nebelbank, unknown = tracks
    assert (nebelbank.artist, nebelbank.length, nebelbank.bpm, nebelbank.id) == (
        "Kalt & Weit",
        401.5,
        124,
        "Music/nebelbank.mp3",
    )
    assert glass.length == 3723.25
    assert [(c.name, c.at) for c in nebelbank.cues] == [("Hot cue 1", 4), ("Hot cue 2", 36), ("Hot cue 4", 397)]
    assert (unknown.length, unknown.cues) == (0, ())  # no file, no database entry: a length note, not an error


def test_a_track_without_tlen_is_timed_from_its_file(library, tmp_path):
    with wave.open(str(tmp_path / "Music" / "dusk.wav"), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(8000)
        w.writeframes(b"\x00" * 8000 * 2 * 3)
    (tmp_path / "_Serato_" / "Subcrates" / "Dusk.crate").write_bytes(crate(["Music/dusk.wav"]))
    [dusk] = SeratoKind().open(library).tracks("Dusk")
    assert dusk.length == 3.0


def order_file(names: list[str]) -> bytes:
    lines = ["[begin record]", *(f"[crate]{n}" for n in names), "[end record]"]
    return "\n".join(lines).encode("utf-16-be")


def test_sidebar_order_follows_neworder_pref_and_unlisted_crates_follow(library, tmp_path):
    subcrates = tmp_path / "_Serato_" / "Subcrates"
    for name in ("Alpha", "Zulu"):
        (subcrates / f"{name}.crate").write_bytes(crate([]))
    (tmp_path / "_Serato_" / "neworder.pref").write_bytes(order_file(["Warmup", "Sets", "Sets%%Hall, Dec 12", "Gone"]))
    found = SeratoKind().open(library).playlists()
    assert [p.id for p in sorted(found, key=lambda p: p.order)] == ["Warmup", "Sets%%Hall, Dec 12", "Alpha", "Zulu"]


def test_reads_the_crates_of_a_connected_drive_under_its_name(library, tmp_path):
    stick = tmp_path / "volumes" / "BOOTH USB"
    (stick / "_Serato_" / "Subcrates").mkdir(parents=True)
    (stick / "Tracks").mkdir()
    (stick / "Tracks" / "neon.m4a").write_bytes(FILES["neon.m4a"])
    (stick / "_Serato_" / "database V2").write_bytes(database([{"pfil": "Tracks/neon.m4a", "tsng": "Neon"}]))
    (stick / "_Serato_" / "Subcrates" / "Warmup.crate").write_bytes(crate(["Tracks/neon.m4a"]))
    reader = SeratoReader(tmp_path / "_Serato_", drives=[stick / "_Serato_"])
    drive_warmup = next(p for p in reader.playlists() if p.path == ("BOOTH USB", "Warmup"))
    assert drive_warmup.id == "BOOTH USB\tWarmup" and drive_warmup.count == 1
    [neon] = reader.tracks(drive_warmup.id)
    assert (neon.title, [c.at for c in neon.cues]) == ("Neon", [4, 36, 397])  # the path starts at the stick's root
    assert reader.tracks("Warmup") == []  # the library's own crate of the same name stays its own
