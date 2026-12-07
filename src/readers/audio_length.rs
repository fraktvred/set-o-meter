//! How long an audio file plays, read from its headers, for libraries that don't always store a length: Serato 3's
//! database V2 lacks one for most tracks (`tlen` was missing from 77 % of a real one). (audio_length.py)
//!
//! - WAV / AIFF: the data size over the byte rate, or the frame count over the sample rate (AIFF's rate is an 80-bit
//!   float).
//! - FLAC: STREAMINFO's total samples over its sample rate. MP4 / M4A: `mvhd`'s duration over its time scale.
//! - MP3 (MPEG audio layer III): the frame count in a Xing / Info or VBRI header, else a constant bit rate's estimate
//!   from the audio's size.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Seek, SeekFrom};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use super::serato_tags::{
    be_u32, cached, chunks, damaged, file_key, find_atom, le_u32, read_at, read_up_to, suffix, syncsafe, FileKey,
};

/// MPEG layer III bit rates (kbit/s) by index, for MPEG 1 and for MPEG 2 / 2.5.
const BITRATES_1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const BITRATES_2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
/// Sample rates by index, for MPEG 1.
const RATES: [u32; 3] = [44100, 48000, 32000];

/// Python's `int.from_bytes(b[range], "big")`: a file cut short gives fewer bytes and a smaller number, not an error.
fn be_int(b: &[u8], range: std::ops::Range<usize>) -> u64 {
    let part = &b[range.start.min(b.len())..range.end.min(b.len())];
    part.iter().fold(0, |n, &byte| n << 8 | u64::from(byte))
}

fn riff(f: &mut File, big_endian: bool) -> io::Result<f64> {
    let (mut byte_rate, mut frames, mut rate, mut data) = (0u32, 0u32, 0.0f64, 0u32);
    for (kind, at) in chunks(f, big_endian)? {
        match &kind {
            b"fmt " => byte_rate = le_u32(read_at(f, at, 12)?.get(8..12))?,
            b"COMM" => {
                let comm = read_at(f, at, 18)?;
                frames = be_u32(comm.get(2..6))?;
                let exponent = u16::from_be_bytes(comm.get(8..10).ok_or_else(damaged)?.try_into().expect("two"));
                let mantissa = be_int(&comm, 10..18);
                rate = mantissa as f64 * 2f64.powi(i32::from(exponent & 0x7FFF) - 16383 - 63);
            }
            b"data" => data = le_u32(read_at(f, at - 4, 4)?.get(..4))?,
            _ => {}
        }
    }
    Ok(match big_endian {
        true if rate != 0.0 => f64::from(frames) / rate,
        false if byte_rate != 0 => f64::from(data) / f64::from(byte_rate),
        _ => 0.0,
    })
}

fn flac(f: &mut File) -> io::Result<f64> {
    // STREAMINFO always comes first
    let first = read_up_to(f, 4)?;
    let block = read_up_to(f, 4)?;
    if first != b"fLaC" || block.first().ok_or_else(damaged)? & 0x7F != 0 {
        return Ok(0.0);
    }
    let info = read_up_to(f, 18)?;
    let info = be_int(&info, 10..18);
    let (rate, samples) = (info >> 44, info & ((1 << 36) - 1));
    Ok(if rate != 0 { samples as f64 / rate as f64 } else { 0.0 })
}

fn mp4(f: &mut File) -> io::Result<f64> {
    let end = f.seek(SeekFrom::End(0))?;
    let Some((ms, me)) = find_atom(f, 0, end, b"moov")? else {
        return Ok(0.0);
    };
    let Some((start, _)) = find_atom(f, ms, me, b"mvhd")? else {
        return Ok(0.0);
    };
    let head = read_at(f, start, 32)?;
    let (scale, duration) = if *head.first().ok_or_else(damaged)? == 1 {
        // version 1: 64-bit times
        let wide = head.get(24..32).ok_or_else(damaged)?.try_into().expect("eight");
        (be_u32(head.get(20..24))?, u64::from_be_bytes(wide))
    } else {
        (be_u32(head.get(12..16))?, u64::from(be_u32(head.get(16..20))?))
    };
    Ok(if scale != 0 {
        duration as f64 / f64::from(scale)
    } else {
        0.0
    })
}

fn mp3(f: &mut File, size: u64) -> io::Result<f64> {
    let head = read_up_to(f, 10)?;
    let start = if head.starts_with(b"ID3") {
        10 + syncsafe(head.get(6..10))?
    } else {
        0
    };
    let window = read_at(f, start, 64 * 1024)?; // the first frame follows the tag, perhaps after some padding
    for i in 0..window.len().saturating_sub(4) {
        let b = &window[i..i + 4];
        if b[0] != 0xFF || b[1] & 0xE0 != 0xE0 {
            continue;
        }
        // version 3 MPEG 1, 2 MPEG 2, 0 MPEG 2.5; layer 1 is III
        let (version, layer) = ((b[1] >> 3) & 3, (b[1] >> 1) & 3);
        let (bitrate_index, rate_index, mono) = (usize::from(b[2] >> 4), usize::from((b[2] >> 2) & 3), b[3] >> 6 == 3);
        if version == 1 || layer != 1 || bitrate_index == 0 || bitrate_index == 15 || rate_index == 3 {
            continue;
        }
        let mpeg1 = version == 3;
        let rate = u64::from(
            RATES[rate_index]
                / if mpeg1 {
                    1
                } else if version == 2 {
                    2
                } else {
                    4
                },
        );
        let per_frame: u64 = if mpeg1 { 1152 } else { 576 };
        let frame = &window[i..];
        let side = match (mpeg1, mono) {
            (true, true) => 17,
            (true, false) => 32,
            (false, true) => 9,
            (false, false) => 17,
        };
        if matches!(frame.get(4 + side..8 + side), Some(b"Xing" | b"Info"))
            && frame.get(11 + side).ok_or_else(damaged)? & 1 != 0
        {
            let frames = u64::from(be_u32(frame.get(12 + side..16 + side))?);
            return Ok((frames * per_frame) as f64 / rate as f64);
        }
        if frame.get(36..40) == Some(b"VBRI") {
            let frames = u64::from(be_u32(frame.get(50..54))?);
            return Ok((frames * per_frame) as f64 / rate as f64);
        }
        let kbps = if mpeg1 { BITRATES_1 } else { BITRATES_2 }[bitrate_index];
        // constant bit rate
        return Ok((size as i64 - start as i64 - i as i64) as f64 * 8.0 / f64::from(kbps * 1000));
    }
    Ok(0.0)
}

fn read(path: &Path, size: u64) -> io::Result<f64> {
    let mut f = File::open(path)?;
    match suffix(path).as_str() {
        ".wav" | ".aif" | ".aiff" => {
            let big_endian = read_up_to(&mut f, 4)? == b"FORM";
            riff(&mut f, big_endian)
        }
        ".flac" => flac(&mut f),
        ".m4a" | ".mp4" | ".aac" | ".alac" => mp4(&mut f),
        ".mp3" => mp3(&mut f, size),
        _ => Ok(0.0), // shortcut: Ogg and other formats aren't measured; they get the "no length" note
    }
}

static LENGTHS: LazyLock<Mutex<HashMap<FileKey, f64>>> = LazyLock::new(Mutex::default);

/// Seconds, or 0 when the file is missing, unknown or damaged. Parsed again only once the file changed.
pub fn audio_length(path: &Path) -> f64 {
    let Ok(key) = file_key(path) else {
        return 0.0;
    };
    let size = key.2;
    cached(&LENGTHS, key, || read(path, size).unwrap_or(0.0))
}

#[cfg(test)]
pub(crate) mod tests {
    //! Lengths read from audio headers built here: no real audio is needed, only the headers each format is timed by.
    //! (test_audio_length.py)
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-audio-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A 16-bit WAV of silence, as Python's `wave` module writes it.
    pub(crate) fn wav(channels: u16, rate: u32, frames: u32) -> Vec<u8> {
        let block = channels * 2;
        let data = frames * u32::from(block);
        let mut out = b"RIFF".to_vec();
        out.extend((36 + data).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * u32::from(block)).to_le_bytes());
        out.extend(block.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        out
    }

    fn aiff(frames: u32) -> Vec<u8> {
        let rate = [0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]; // 44100 as an 80-bit float
        let mut comm = b"COMM".to_vec();
        comm.extend(18u32.to_be_bytes());
        comm.extend(2u16.to_be_bytes());
        comm.extend(frames.to_be_bytes());
        comm.extend(16u16.to_be_bytes());
        comm.extend(rate);
        let mut out = b"FORM".to_vec();
        out.extend((4 + comm.len() as u32).to_be_bytes());
        out.extend(b"AIFF");
        out.extend(comm);
        out
    }

    fn flac_file(rate: u64, samples: u64) -> Vec<u8> {
        let mut out = b"fLaC\x80".to_vec();
        out.extend(&34u32.to_be_bytes()[1..]);
        out.extend([0; 10]);
        out.extend(((rate << 44) | (1 << 41) | (15 << 36) | samples).to_be_bytes());
        out.extend([0; 16]);
        out
    }

    fn mp4_file(scale: u32, duration: u32) -> Vec<u8> {
        let mut mvhd = vec![0; 12];
        mvhd.extend(scale.to_be_bytes());
        mvhd.extend(duration.to_be_bytes());
        mvhd.extend([0; 80]);
        let mut out = 16u32.to_be_bytes().to_vec();
        out.extend(b"ftypM4A \0\0\0\0");
        out.extend((16 + mvhd.len() as u32).to_be_bytes());
        out.extend(b"moov");
        out.extend((8 + mvhd.len() as u32).to_be_bytes());
        out.extend(b"mvhd");
        out.extend(mvhd);
        out
    }

    /// MPEG 1 layer III, 128 kbit/s, 44.1 kHz, stereo.
    const MPEG1_128K_44100: &[u8] = b"\xff\xfb\x90\x00";

    fn mp3_xing(frames: u32) -> Vec<u8> {
        let mut out = b"ID3\x04\x00\x00\x00\x00\x00\x0a".to_vec();
        out.extend([0; 10]);
        out.extend(MPEG1_128K_44100);
        out.extend([0; 32]);
        out.extend(b"Xing");
        out.extend(1u32.to_be_bytes());
        out.extend(frames.to_be_bytes());
        out.extend([0; 400]);
        out
    }

    #[test]
    fn wav_length() {
        let dir = scratch("wav");
        std::fs::write(dir.join("a.wav"), wav(2, 44100, 44100 * 5 / 2)).unwrap();
        assert_eq!(audio_length(&dir.join("a.wav")), 2.5);
    }

    #[test]
    fn headers() {
        let dir = scratch("headers");
        let mut cbr = MPEG1_128K_44100.to_vec();
        cbr.resize(160_000, 0); // 160 000 bytes at 128 kbit/s
        let cases: [(&str, Vec<u8>, f64); 5] = [
            ("a.aiff", aiff(44100 * 3), 3.0),
            ("a.flac", flac_file(48000, 48000 * 7), 7.0),
            ("a.m4a", mp4_file(1000, 401_500), 401.5),
            ("a.mp3", mp3_xing(1000), 1000.0 * 1152.0 / 44100.0), // VBR: the Xing header's frame count
            ("cbr.mp3", cbr, 10.0),
        ];
        for (name, data, seconds) in cases {
            std::fs::write(dir.join(name), data).unwrap();
            let got = audio_length(&dir.join(name));
            assert!((got - seconds).abs() < 1e-9, "{name}: {got}");
        }
    }

    #[test]
    fn missing_damaged_or_unknown_files_have_no_length() {
        let dir = scratch("bad");
        std::fs::write(dir.join("cut.flac"), b"fLaC\x00").unwrap();
        std::fs::write(dir.join("a.ogg"), b"OggS").unwrap();
        for name in ["gone.mp3", "cut.flac", "a.ogg"] {
            assert_eq!(audio_length(&dir.join(name)), 0.0, "{name}");
        }
    }
}
