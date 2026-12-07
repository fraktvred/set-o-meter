"""Serato's hot cues, read from the audio file's tags, where Serato keeps them ("Serato Markers2"). Standard library
only: it works, has tests, and keeps the app free of a tag library.

The format is documented in github.com/Holzhaus/serato-tags and implemented in Mixxx (`src/track/serato/`). It was
checked against Mixxx's test dumps (MP3, MP4, FLAC) and two MP3s Serato tagged.

- MP3, WAV, AIFF: an ID3v2 GEOB frame described "Serato Markers2" (in WAV and AIFF, inside an "id3 " chunk).
- MP4 / M4A: a freeform atom "----:com.serato.dj:markersv2". FLAC: a Vorbis comment SERATO_MARKERS_V2. Both hold
  the GEOB frame's content, base64-encoded, behind a "application/octet-stream\\0\\0Serato Markers2\\0" header.
- Ogg and Opus aren't read (shortcut: Serato's own Ogg support is rare in DJ libraries; add it if someone asks).

The frame's content: b"\\x01\\x01", then base64 (with line breaks, sometimes without padding) up to a zero byte.
That decodes to b"\\x01\\x01" and entries: a name ending in a zero byte, a 4-byte big-endian length, the entry's data.
A "CUE" entry's data: a zero byte, the hot cue's index (0 = hot cue 1), its position in milliseconds (4 bytes), then
colour and label, which aren't read. Saved loops ("LOOP") aren't read either.
"""

import base64
import struct
from functools import lru_cache
from pathlib import Path

MARKERS2 = b"Serato Markers2\x00"
HEADER = b"application/octet-stream\x00\x00" + MARKERS2  # in front of the GEOB content in MP4 and FLAC


def _b64(text: bytes) -> bytes:
    text = text.replace(b"\n", b"").strip(b"\x00")
    # Serato drops base64 padding; a length of 1 mod 4 is a trailing "A" (Mixxx and serato-tags do the same).
    text += b"A==" if len(text) % 4 == 1 else b"=" * (-len(text) % 4)
    return base64.b64decode(text)


def cues_from_markers2(content: bytes) -> list[tuple[int, float]]:
    """(hot cue index, seconds) from the GEOB frame's content."""
    if not content.startswith(b"\x01\x01"):
        return []
    end = content.find(b"\x00", 2)
    payload = _b64(content[2 : end if end >= 0 else None])
    cues, at = [], 2  # the payload starts with its own b"\x01\x01"
    while at < len(payload):
        name_end = payload.find(b"\x00", at)
        if name_end <= at:
            break  # the zero-byte name that ends the list
        (size,) = struct.unpack(">I", payload[name_end + 1 : name_end + 5])
        data = payload[name_end + 5 : name_end + 5 + size]
        if payload[at:name_end] == b"CUE" and len(data) >= 6:
            cues.append((data[1], struct.unpack(">I", data[2:6])[0] / 1000))
        at = name_end + 5 + size
    return cues


def _from_wrapped(value: bytes) -> bytes:
    """MP4 and FLAC: base64 of the header and the GEOB content."""
    raw = _b64(value)
    return raw[len(HEADER) :] if raw.startswith(HEADER) else b""


# --- ID3v2 ---------------------------------------------------------------------------------------------------------


def _syncsafe(b: bytes) -> int:
    return (b[0] << 21) | (b[1] << 14) | (b[2] << 7) | b[3]


def _id3_geob(tag: bytes) -> bytes:
    """The Markers2 GEOB content in an ID3v2.3 or 2.4 tag (header included), or b"". shortcut: a tag with
    whole-tag unsynchronisation is not undone; Serato doesn't write those."""
    if len(tag) < 10 or not tag.startswith(b"ID3") or tag[3] not in (3, 4):
        return b""
    version, flags, end = tag[3], tag[5], 10 + _syncsafe(tag[6:10])
    at = 10
    if flags & 0x40:  # an extended header: its size counts itself in 2.4, not in 2.3
        at += _syncsafe(tag[10:14]) if version == 4 else 4 + struct.unpack(">I", tag[10:14])[0]
    while at + 10 <= min(end, len(tag)) and tag[at] != 0:
        frame_id, size_bytes = tag[at : at + 4], tag[at + 4 : at + 8]
        size = _syncsafe(size_bytes) if version == 4 else struct.unpack(">I", size_bytes)[0]
        body = tag[at + 10 : at + 10 + size]
        if frame_id == b"GEOB":
            i = body.find(MARKERS2)
            # GEOB: encoding, MIME type, file name, description, data. Serato writes them in Latin-1, so the
            # description is found as bytes and the data follows it.
            if i >= 0:
                return body[i + len(MARKERS2) :]
        at += 10 + size
    return b""


def _read_id3_at(f, offset: int) -> bytes:
    f.seek(offset)
    head = f.read(10)
    if len(head) < 10 or not head.startswith(b"ID3"):
        return b""
    return head + f.read(_syncsafe(head[6:10]))


def _chunks(f, big_endian: bool):
    """RIFF (WAV, little-endian sizes) or IFF (AIFF, big-endian) chunks after the 12-byte file header."""
    at = 12
    f.seek(at)
    while len(head := f.read(8)) == 8:
        size = struct.unpack(">I" if big_endian else "<I", head[4:])[0]
        yield head[:4], at + 8
        at += 8 + size + (size & 1)  # chunks are padded to an even size
        f.seek(at)  # absolute: the caller may have read from the chunk meanwhile


# --- MP4 -----------------------------------------------------------------------------------------------------------


def _atoms(f, start: int, end: int):
    at = start
    while at + 8 <= end:
        f.seek(at)
        head = f.read(8)
        size, kind = struct.unpack(">I", head[:4])[0], head[4:]
        header = 8
        if size == 1:  # a 64-bit size follows
            size, header = struct.unpack(">Q", f.read(8))[0], 16
        elif size == 0:  # to the end of the file
            size = end - at
        if size < header:
            return
        yield kind, at + header, at + size
        at += size


def _mp4_markers2(f) -> bytes:
    f.seek(0, 2)
    path = [b"moov", b"udta", b"meta", b"ilst"]
    start, end = 0, f.tell()
    for name in path:
        found = next(((s, e) for kind, s, e in _atoms(f, start, end) if kind == name), None)
        if not found:
            return b""
        start, end = found
        if name == b"meta":
            start += 4  # meta is a full atom: version and flags come first
    for kind, s, e in _atoms(f, start, end):
        if kind != b"----":
            continue
        parts = {k: (cs, ce) for k, cs, ce in _atoms(f, s, e)}
        if {b"name", b"data"} <= parts.keys():
            f.seek(parts[b"name"][0] + 4)  # name: version and flags, then the name
            if f.read(parts[b"name"][1] - parts[b"name"][0] - 4) == b"markersv2":
                f.seek(parts[b"data"][0] + 8)  # data: type and locale, then the value
                return _from_wrapped(f.read(parts[b"data"][1] - parts[b"data"][0] - 8))
    return b""


# --- FLAC ----------------------------------------------------------------------------------------------------------


def _flac_markers2(f) -> bytes:
    if f.read(4) != b"fLaC":
        return b""
    last = False
    while not last and len(head := f.read(4)) == 4:
        last, kind, size = bool(head[0] & 0x80), head[0] & 0x7F, int.from_bytes(head[1:], "big")
        if kind != 4:  # VORBIS_COMMENT
            f.seek(size, 1)
            continue
        block = f.read(size)
        at = 4 + struct.unpack("<I", block[:4])[0]  # skip the vendor string
        (count,), at = struct.unpack("<I", block[at : at + 4]), at + 4
        for _ in range(count):
            (length,) = struct.unpack("<I", block[at : at + 4])
            key, _, value = block[at + 4 : at + 4 + length].partition(b"=")
            if key.upper() == b"SERATO_MARKERS_V2":
                return _from_wrapped(value)
            at += 4 + length
    return b""


# --- one file ------------------------------------------------------------------------------------------------------


def markers2(path: Path) -> bytes:
    """The Markers2 GEOB content of an audio file, or b"" when it has none or the file can't be read."""
    suffix = path.suffix.lower()
    try:
        with path.open("rb") as f:  # read-only: Serato's tags are never written
            if suffix in (".m4a", ".mp4", ".aac", ".alac"):
                return _mp4_markers2(f)
            if suffix == ".flac":
                return _flac_markers2(f)
            if suffix in (".wav", ".aif", ".aiff"):
                first = f.read(4)
                for kind, at in _chunks(f, big_endian=first == b"FORM"):
                    if kind in (b"id3 ", b"ID3 "):
                        return _id3_geob(_read_id3_at(f, at))
                return b""
            return _id3_geob(_read_id3_at(f, 0))  # MP3, and anything else that starts with an ID3 tag
    except (OSError, struct.error, ValueError):
        return b""  # a missing, offline or damaged file plays as one without cues


@lru_cache(maxsize=4096)
def _cached(path: Path, mtime_ns: int, size: int) -> tuple[tuple[int, float], ...]:
    return tuple(cues_from_markers2(markers2(path)))


def hot_cues(path: Path) -> tuple[tuple[int, float], ...]:
    """(hot cue index, seconds) for one audio file. Every read of a playlist reads its files' tags, so a file is only
    parsed again once it changed (Serato writes the cues into it)."""
    try:
        st = path.stat()
    except OSError:
        return ()
    try:
        return _cached(path, st.st_mtime_ns, st.st_size)
    except (struct.error, ValueError, IndexError):  # binascii.Error is a ValueError
        return ()
