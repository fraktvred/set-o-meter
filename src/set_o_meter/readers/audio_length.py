"""How long an audio file plays, read from its headers with the standard library, for libraries that don't always
store a length: Serato 3's database V2 lacks one for most tracks (`tlen` was missing from 77 % of a real one).

- WAV / AIFF: the data size over the byte rate, or the frame count over the sample rate (AIFF's rate is an 80-bit
  float).
- FLAC: STREAMINFO's total samples over its sample rate. MP4 / M4A: `mvhd`'s duration over its time scale.
- MP3 (MPEG audio layer III): the frame count in a Xing / Info or VBRI header, else a constant bit rate's estimate
  from the audio's size.
"""

import struct
from functools import lru_cache
from pathlib import Path

from .serato_tags import _atoms, _chunks, _syncsafe

# MPEG layer III: bit rates (kbit/s) by index, for MPEG 1 and for MPEG 2 / 2.5; sample rates by index, for MPEG 1.
BITRATES = {
    1: (0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320),
    2: (0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160),
}
RATES = (44100, 48000, 32000)


def _riff(f, big_endian: bool) -> float:
    byte_rate = frames = rate = data = 0
    for kind, at in _chunks(f, big_endian):
        f.seek(at)
        if kind == b"fmt ":
            byte_rate = struct.unpack("<I", f.read(12)[8:12])[0]
        elif kind == b"COMM":
            comm = f.read(18)
            frames = struct.unpack(">I", comm[2:6])[0]
            exponent, mantissa = struct.unpack(">H", comm[8:10])[0] & 0x7FFF, int.from_bytes(comm[10:18], "big")
            rate = mantissa * 2.0 ** (exponent - 16383 - 63)
        elif kind == b"data":
            f.seek(at - 4)
            data = struct.unpack("<I", f.read(4))[0]
    if big_endian:
        return frames / rate if rate else 0.0
    return data / byte_rate if byte_rate else 0.0


def _flac(f) -> float:
    if f.read(4) != b"fLaC" or f.read(4)[0] & 0x7F != 0:  # STREAMINFO always comes first
        return 0.0
    info = int.from_bytes(f.read(18)[10:18], "big")
    rate, samples = info >> 44, info & ((1 << 36) - 1)
    return samples / rate if rate else 0.0


def _mp4(f) -> float:
    f.seek(0, 2)
    end = f.tell()
    moov = next(((s, e) for kind, s, e in _atoms(f, 0, end) if kind == b"moov"), None)
    mvhd = moov and next(((s, e) for kind, s, e in _atoms(f, *moov) if kind == b"mvhd"), None)
    if not mvhd:
        return 0.0
    f.seek(mvhd[0])
    head = f.read(32)
    if head[0] == 1:  # version 1: 64-bit times
        scale, duration = struct.unpack(">IQ", head[20:32])
    else:
        scale, duration = struct.unpack(">II", head[12:20])
    return duration / scale if scale else 0.0


def _mp3(f, size: int) -> float:
    head = f.read(10)
    start = 10 + _syncsafe(head[6:10]) if head.startswith(b"ID3") else 0
    f.seek(start)
    window = f.read(64 * 1024)  # the first frame follows the tag, perhaps after some padding
    for i in range(len(window) - 4):
        b = window[i : i + 4]
        if b[0] != 0xFF or b[1] & 0xE0 != 0xE0:
            continue
        version, layer = (b[1] >> 3) & 3, (b[1] >> 1) & 3  # version 3 MPEG 1, 2 MPEG 2, 0 MPEG 2.5; layer 1 is III
        bitrate_index, rate_index, mono = b[2] >> 4, (b[2] >> 2) & 3, (b[3] >> 6) == 3
        if version == 1 or layer != 1 or bitrate_index in (0, 15) or rate_index == 3:
            continue
        mpeg1 = version == 3
        rate = RATES[rate_index] // (1 if mpeg1 else 2 if version == 2 else 4)
        per_frame = 1152 if mpeg1 else 576
        frame = window[i:]
        side = (17 if mono else 32) if mpeg1 else (9 if mono else 17)
        if frame[4 + side : 8 + side] in (b"Xing", b"Info") and frame[11 + side] & 1:
            return struct.unpack(">I", frame[12 + side : 16 + side])[0] * per_frame / rate
        if frame[36:40] == b"VBRI":
            return struct.unpack(">I", frame[50:54])[0] * per_frame / rate
        kbps = BITRATES[1 if mpeg1 else 2][bitrate_index]
        return (size - start - i) * 8 / (kbps * 1000)  # constant bit rate
    return 0.0


def _read(path: Path, size: int) -> float:
    suffix = path.suffix.lower()
    with path.open("rb") as f:
        if suffix in (".wav", ".aif", ".aiff"):
            return _riff(f, big_endian=f.read(4) == b"FORM")
        if suffix == ".flac":
            return _flac(f)
        if suffix in (".m4a", ".mp4", ".aac", ".alac"):
            return _mp4(f)
        if suffix == ".mp3":
            return _mp3(f, size)
    return 0.0  # shortcut: Ogg and other formats aren't measured; they get the "no length" note


@lru_cache(maxsize=4096)
def _cached(path: Path, mtime_ns: int, size: int) -> float:
    return _read(path, size)


def audio_length(path: Path) -> float:
    """Seconds, or 0 when the file is missing, unknown or damaged. Parsed again only once the file changed."""
    try:
        st = path.stat()
        return _cached(path, st.st_mtime_ns, st.st_size)
    except (OSError, struct.error, ValueError, IndexError, ZeroDivisionError):
        return 0.0
