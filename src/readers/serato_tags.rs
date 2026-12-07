//! Serato's hot cues, read from the audio file's tags, where Serato keeps them ("Serato Markers2"). Our own parser:
//! it works, has tests, and keeps the app free of a tag library. (serato_tags.py)
//!
//! The format is documented in github.com/Holzhaus/serato-tags and implemented in Mixxx (`src/track/serato/`). It was
//! checked against Mixxx's test dumps (MP3, MP4, FLAC) and two MP3s Serato tagged.
//!
//! - MP3, WAV, AIFF: an ID3v2 GEOB frame described "Serato Markers2" (in WAV and AIFF, inside an "id3 " chunk).
//! - MP4 / M4A: a freeform atom "----:com.serato.dj:markersv2". FLAC: a Vorbis comment SERATO_MARKERS_V2. Both hold
//!   the GEOB frame's content, base64-encoded, behind a "application/octet-stream\0\0Serato Markers2\0" header.
//! - Ogg and Opus aren't read (shortcut: Serato's own Ogg support is rare in DJ libraries; add it if someone asks).
//!
//! The frame's content: b"\x01\x01", then base64 (with line breaks, sometimes without padding) up to a zero byte.
//! That decodes to b"\x01\x01" and entries: a name ending in a zero byte, a 4-byte big-endian length, the entry's data.
//! A "CUE" entry's data: a zero byte, the hot cue's index (0 = hot cue 1), its position in milliseconds (4 bytes), then
//! colour and label, which aren't read. Saved loops ("LOOP") aren't read either.
//!
//! Any damage anywhere makes a file one without cues, as Python's caught `struct.error` did: no partial lists.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

const MARKERS2: &[u8] = b"Serato Markers2\x00";
/// In front of the GEOB content in MP4 and FLAC.
pub const HEADER: &[u8] = b"application/octet-stream\x00\x00Serato Markers2\x00";

/// A file too short or too odd for what its headers say: Python's `struct.error`.
pub(crate) fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "damaged")
}

/// Up to `n` bytes from where the file stands, fewer at its end: Python's `f.read(n)`.
pub(crate) fn read_up_to(f: &mut File, n: u64) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    f.by_ref().take(n).read_to_end(&mut out)?;
    Ok(out)
}

pub(crate) fn read_at(f: &mut File, at: u64, n: u64) -> io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(at))?;
    read_up_to(f, n)
}

/// `struct.unpack(">I", b)`: exactly four bytes, or the file is damaged.
pub(crate) fn be_u32(b: Option<&[u8]>) -> io::Result<u32> {
    let b: [u8; 4] = b.and_then(|b| b.try_into().ok()).ok_or_else(damaged)?;
    Ok(u32::from_be_bytes(b))
}

pub(crate) fn le_u32(b: Option<&[u8]>) -> io::Result<u32> {
    let b: [u8; 4] = b.and_then(|b| b.try_into().ok()).ok_or_else(damaged)?;
    Ok(u32::from_le_bytes(b))
}

/// Python's lenient `base64.b64decode`: characters outside the alphabet are skipped, a complete padding ends the
/// input, and data that stops one character past a group of four, or unpadded, is an error.
fn b64decode(text: &[u8]) -> io::Result<Vec<u8>> {
    let (mut out, mut acc, mut bits, mut quad, mut pads) = (Vec::new(), 0u32, 0, 0, 0);
    for &c in text {
        if c == b'=' {
            if quad >= 2 {
                pads += 1;
                if quad + pads >= 4 {
                    return Ok(out);
                }
            }
            continue;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        quad = (quad + 1) % 4;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if quad == 0 {
        Ok(out)
    } else {
        Err(damaged())
    }
}

fn b64(text: &[u8]) -> io::Result<Vec<u8>> {
    let mut text: Vec<u8> = text.iter().copied().filter(|&c| c != b'\n').collect();
    let start = text.iter().position(|&c| c != 0).unwrap_or(text.len());
    let end = text.iter().rposition(|&c| c != 0).map_or(start, |i| i + 1);
    text = text[start..end].to_vec();
    // Serato drops base64 padding; a length of 1 mod 4 is a trailing "A" (Mixxx and serato-tags do the same).
    match text.len() % 4 {
        1 => text.extend_from_slice(b"A=="),
        r => text.extend(std::iter::repeat_n(b'=', (4 - r) % 4)),
    }
    b64decode(&text)
}

/// (hot cue index, seconds) from the GEOB frame's content.
pub fn cues_from_markers2(content: &[u8]) -> io::Result<Vec<(u8, f64)>> {
    if !content.starts_with(b"\x01\x01") {
        return Ok(Vec::new());
    }
    let end = content[2..]
        .iter()
        .position(|&c| c == 0)
        .map_or(content.len(), |i| i + 2);
    let payload = b64(&content[2..end])?;
    let mut cues = Vec::new();
    let mut at = 2; // the payload starts with its own b"\x01\x01"
    while at < payload.len() {
        let name_end = match payload[at..].iter().position(|&c| c == 0) {
            Some(i) if i > 0 => at + i,
            _ => break, // the zero-byte name that ends the list
        };
        let size = be_u32(payload.get(name_end + 1..name_end + 5))? as usize;
        let data_start = name_end + 5;
        let data = &payload[data_start.min(payload.len())..(data_start + size).min(payload.len())];
        if &payload[at..name_end] == b"CUE" && data.len() >= 6 {
            cues.push((data[1], f64::from(be_u32(data.get(2..6))?) / 1000.0));
        }
        at = data_start + size;
    }
    Ok(cues)
}

/// MP4 and FLAC: base64 of the header and the GEOB content.
fn from_wrapped(value: &[u8]) -> io::Result<Vec<u8>> {
    let raw = b64(value)?;
    Ok(raw.strip_prefix(HEADER).map(<[u8]>::to_vec).unwrap_or_default())
}

// --- ID3v2 ---------------------------------------------------------------------------------------------------------

pub(crate) fn syncsafe(b: Option<&[u8]>) -> io::Result<u64> {
    match b {
        Some(&[a, b, c, d, ..]) => Ok(u64::from(a) << 21 | u64::from(b) << 14 | u64::from(c) << 7 | u64::from(d)),
        _ => Err(damaged()),
    }
}

/// The Markers2 GEOB content in an ID3v2.3 or 2.4 tag (header included), or nothing. shortcut: a tag with whole-tag
/// unsynchronisation is not undone; Serato doesn't write those.
fn id3_geob(tag: &[u8]) -> io::Result<Vec<u8>> {
    if tag.len() < 10 || !tag.starts_with(b"ID3") || !matches!(tag[3], 3 | 4) {
        return Ok(Vec::new());
    }
    let (version, flags) = (tag[3], tag[5]);
    let end = (10 + syncsafe(tag.get(6..10))? as usize).min(tag.len());
    let mut at = 10;
    if flags & 0x40 != 0 {
        // an extended header: its size counts itself in 2.4, not in 2.3
        at += if version == 4 {
            syncsafe(tag.get(10..14))? as usize
        } else {
            4 + be_u32(tag.get(10..14))? as usize
        };
    }
    while at + 10 <= end && tag[at] != 0 {
        let (frame_id, size_bytes) = (&tag[at..at + 4], tag.get(at + 4..at + 8));
        let size = if version == 4 {
            syncsafe(size_bytes)? as usize
        } else {
            be_u32(size_bytes)? as usize
        };
        let body = &tag[(at + 10).min(tag.len())..(at + 10 + size).min(tag.len())];
        if frame_id == b"GEOB" {
            // GEOB: encoding, MIME type, file name, description, data. Serato writes them in Latin-1, so the
            // description is found as bytes and the data follows it.
            if let Some(i) = body.windows(MARKERS2.len()).position(|w| w == MARKERS2) {
                return Ok(body[i + MARKERS2.len()..].to_vec());
            }
        }
        at += 10 + size;
    }
    Ok(Vec::new())
}

fn read_id3_at(f: &mut File, offset: u64) -> io::Result<Vec<u8>> {
    let mut head = read_at(f, offset, 10)?;
    if head.len() < 10 || !head.starts_with(b"ID3") {
        return Ok(Vec::new());
    }
    let size = syncsafe(head.get(6..10))?;
    head.extend(read_up_to(f, size)?);
    Ok(head)
}

/// RIFF (WAV, little-endian sizes) or IFF (AIFF, big-endian) chunks after the 12-byte file header: each chunk's kind
/// and where its data starts.
pub(crate) fn chunks(f: &mut File, big_endian: bool) -> io::Result<Vec<([u8; 4], u64)>> {
    let mut found = Vec::new();
    let mut at = 12;
    loop {
        let head = read_at(f, at, 8)?;
        if head.len() != 8 {
            return Ok(found);
        }
        let size: [u8; 4] = head[4..8].try_into().expect("four bytes");
        let size = u64::from(if big_endian {
            u32::from_be_bytes(size)
        } else {
            u32::from_le_bytes(size)
        });
        found.push((head[..4].try_into().expect("four bytes"), at + 8));
        at += 8 + size + (size & 1); // chunks are padded to an even size
    }
}

// --- MP4 -----------------------------------------------------------------------------------------------------------

/// The next atom between `*at` and `end`: its kind, where its body starts and where it ends. Python walked these with
/// a generator and stopped at the first match; this keeps that, so damage after a match goes unread.
pub(crate) fn next_atom(f: &mut File, at: &mut u64, end: u64) -> io::Result<Option<([u8; 4], u64, u64)>> {
    if *at + 8 > end {
        return Ok(None);
    }
    let head = read_at(f, *at, 8)?;
    let (mut size, kind) = (u64::from(be_u32(head.get(..4))?), head.get(4..8).ok_or_else(damaged)?);
    let kind: [u8; 4] = kind.try_into().expect("four bytes");
    let mut header = 8;
    if size == 1 {
        // a 64-bit size follows
        let wide: [u8; 8] = read_up_to(f, 8)?.try_into().map_err(|_| damaged())?;
        (size, header) = (u64::from_be_bytes(wide), 16);
    } else if size == 0 {
        // to the end of the file
        size = end - *at;
    }
    if size < header {
        return Ok(None);
    }
    let found = (kind, *at + header, *at + size);
    *at += size;
    Ok(Some(found))
}

pub(crate) fn find_atom(f: &mut File, start: u64, end: u64, name: &[u8; 4]) -> io::Result<Option<(u64, u64)>> {
    let mut at = start;
    while let Some((kind, s, e)) = next_atom(f, &mut at, end)? {
        if &kind == name {
            return Ok(Some((s, e)));
        }
    }
    Ok(None)
}

fn mp4_markers2(f: &mut File) -> io::Result<Vec<u8>> {
    let (mut start, mut end) = (0, f.seek(SeekFrom::End(0))?);
    for name in [b"moov", b"udta", b"meta", b"ilst"] {
        let Some(found) = find_atom(f, start, end, name)? else {
            return Ok(Vec::new());
        };
        (start, end) = found;
        if name == b"meta" {
            start += 4; // meta is a full atom: version and flags come first
        }
    }
    let mut at = start;
    while let Some((kind, s, e)) = next_atom(f, &mut at, end)? {
        if &kind != b"----" {
            continue;
        }
        let mut parts = HashMap::new();
        let mut inner = s;
        while let Some((k, cs, ce)) = next_atom(f, &mut inner, e)? {
            parts.insert(k, (cs, ce)); // a repeated kind: the last one, as Python's dict
        }
        if let (Some(&(ns, ne)), Some(&(ds, de))) = (parts.get(b"name"), parts.get(b"data")) {
            // name: version and flags, then the name; data: type and locale, then the value
            if read_at(f, ns + 4, ne.saturating_sub(ns + 4))? == b"markersv2" {
                return from_wrapped(&read_at(f, ds + 8, de.saturating_sub(ds + 8))?);
            }
        }
    }
    Ok(Vec::new())
}

// --- FLAC ----------------------------------------------------------------------------------------------------------

fn flac_markers2(f: &mut File) -> io::Result<Vec<u8>> {
    if read_up_to(f, 4)? != b"fLaC" {
        return Ok(Vec::new());
    }
    let mut last = false;
    while !last {
        let head = read_up_to(f, 4)?;
        if head.len() != 4 {
            break;
        }
        let (kind, size) = (
            head[0] & 0x7F,
            u64::from(head[1]) << 16 | u64::from(head[2]) << 8 | u64::from(head[3]),
        );
        last = head[0] & 0x80 != 0;
        if kind != 4 {
            // not VORBIS_COMMENT
            f.seek(SeekFrom::Current(size as i64))?;
            continue;
        }
        let block = read_up_to(f, size)?;
        let mut at = 4 + le_u32(block.get(..4))? as usize; // skip the vendor string
        let count = le_u32(block.get(at..at + 4))?;
        at += 4;
        for _ in 0..count {
            let length = le_u32(block.get(at..at + 4))? as usize;
            let comment = &block[(at + 4).min(block.len())..(at + 4 + length).min(block.len())];
            let eq = comment.iter().position(|&c| c == b'=');
            let (key, value) = match eq {
                Some(i) => (&comment[..i], &comment[i + 1..]),
                None => (comment, &[][..]),
            };
            if key.eq_ignore_ascii_case(b"SERATO_MARKERS_V2") {
                return from_wrapped(value);
            }
            at += 4 + length;
        }
    }
    Ok(Vec::new())
}

// --- one file ------------------------------------------------------------------------------------------------------

/// The file's suffix, lowercased, with its dot: Python's `path.suffix.lower()`.
pub(crate) fn suffix(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

/// The Markers2 GEOB content of an audio file, or nothing when it has none.
fn markers2(path: &Path) -> io::Result<Vec<u8>> {
    let mut f = File::open(path)?; // read-only: Serato's tags are never written
    match suffix(path).as_str() {
        ".m4a" | ".mp4" | ".aac" | ".alac" => mp4_markers2(&mut f),
        ".flac" => flac_markers2(&mut f),
        ".wav" | ".aif" | ".aiff" => {
            let big_endian = read_up_to(&mut f, 4)? == b"FORM";
            for (kind, at) in chunks(&mut f, big_endian)? {
                if &kind == b"id3 " || &kind == b"ID3 " {
                    return id3_geob(&read_id3_at(&mut f, at)?);
                }
            }
            Ok(Vec::new())
        }
        _ => id3_geob(&read_id3_at(&mut f, 0)?), // MP3, and anything else that starts with an ID3 tag
    }
}

/// A file's identity for the caches: it is parsed again only once it changed.
pub(crate) type FileKey = (PathBuf, Option<SystemTime>, u64);

pub(crate) fn file_key(path: &Path) -> io::Result<FileKey> {
    let meta = std::fs::metadata(path)?;
    Ok((path.to_path_buf(), meta.modified().ok(), meta.len()))
}

/// The caches hold at most this many files, as Python's `lru_cache(maxsize=4096)`.
pub(crate) const CACHE_SIZE: usize = 4096;

/// A value from `cache`, or `make` run and remembered. shortcut: a full cache is emptied rather than trimmed by
/// least recent use; a library of over 4096 changed files reparses some, which only costs time.
pub(crate) fn cached<T: Clone>(cache: &Mutex<HashMap<FileKey, T>>, key: FileKey, make: impl FnOnce() -> T) -> T {
    if let Some(found) = cache.lock().expect("cache").get(&key) {
        return found.clone();
    }
    let made = make();
    let mut cache = cache.lock().expect("cache");
    if cache.len() >= CACHE_SIZE {
        cache.clear();
    }
    cache.insert(key, made.clone());
    made
}

/// Parsed files by their identity, shared by every reader on any thread.
pub(crate) type Cache<T> = LazyLock<Mutex<HashMap<FileKey, T>>>;

static HOT_CUES: Cache<Vec<(u8, f64)>> = LazyLock::new(Mutex::default);

/// (hot cue index, seconds) for one audio file; none when it is missing, damaged or untagged. Every read of a playlist
/// reads its files' tags, so a file is only parsed again once it changed (Serato writes the cues into it).
pub fn hot_cues(path: &Path) -> Vec<(u8, f64)> {
    let Ok(key) = file_key(path) else {
        return Vec::new();
    };
    cached(&HOT_CUES, key, || {
        markers2(path).and_then(|m| cues_from_markers2(&m)).unwrap_or_default()
    })
}
