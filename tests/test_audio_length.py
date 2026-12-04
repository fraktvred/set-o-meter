"""Lengths read from audio headers built here: no real audio is needed, only the headers each format is timed by."""

import struct
import wave

import pytest

from set_o_meter.readers.audio_length import audio_length


def wav(path, seconds: float) -> None:
    with wave.open(str(path), "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(44100)
        w.writeframes(b"\x00" * int(44100 * seconds) * 4)


def aiff(frames: int) -> bytes:
    rate = b"\x40\x0e\xac\x44" + b"\x00" * 6  # 44100 as an 80-bit float
    comm = b"COMM" + struct.pack(">IhIh", 18, 2, frames, 16) + rate
    return b"FORM" + struct.pack(">I", 4 + len(comm)) + b"AIFF" + comm


def flac(rate: int, samples: int) -> bytes:
    info = b"\x00" * 10 + ((rate << 44) | (1 << 41) | (15 << 36) | samples).to_bytes(8, "big") + b"\x00" * 16
    return b"fLaC" + b"\x80" + (34).to_bytes(3, "big") + info


def mp4(scale: int, duration: int) -> bytes:
    mvhd = b"\x00" * 12 + struct.pack(">II", scale, duration) + b"\x00" * 80
    moov = struct.pack(">I", 16 + len(mvhd)) + b"moov" + struct.pack(">I", 8 + len(mvhd)) + b"mvhd" + mvhd
    return struct.pack(">I", 16) + b"ftypM4A " + b"\x00" * 4 + moov


MPEG1_128K_44100 = b"\xff\xfb\x90\x00"  # MPEG 1 layer III, 128 kbit/s, 44.1 kHz, stereo


def mp3_xing(frames: int) -> bytes:
    frame = MPEG1_128K_44100 + b"\x00" * 32 + b"Xing" + struct.pack(">II", 1, frames)
    return b"ID3\x04\x00\x00\x00\x00\x00\x0a" + b"\x00" * 10 + frame + b"\x00" * 400


def test_wav(tmp_path):
    wav(tmp_path / "a.wav", 2.5)
    assert audio_length(tmp_path / "a.wav") == 2.5


@pytest.mark.parametrize(
    "name, data, seconds",
    [
        ("a.aiff", aiff(44100 * 3), 3.0),
        ("a.flac", flac(48000, 48000 * 7), 7.0),
        ("a.m4a", mp4(1000, 401_500), 401.5),
        ("a.mp3", mp3_xing(1000), 1000 * 1152 / 44100),  # VBR: the Xing header's frame count
        ("cbr.mp3", MPEG1_128K_44100 + b"\x00" * 159_996, 10.0),  # 160 000 bytes at 128 kbit/s
    ],
)
def test_headers(tmp_path, name, data, seconds):
    (tmp_path / name).write_bytes(data)
    assert audio_length(tmp_path / name) == pytest.approx(seconds)


def test_missing_damaged_or_unknown_files_have_no_length(tmp_path):
    (tmp_path / "cut.flac").write_bytes(b"fLaC\x00")
    (tmp_path / "a.ogg").write_bytes(b"OggS")
    for name in ("gone.mp3", "cut.flac", "a.ogg"):
        assert audio_length(tmp_path / name) == 0
