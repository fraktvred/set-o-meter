//! Serato DJ: crates from _Serato_/Subcrates, track details from _Serato_/database V2, hot cues from the audio files.
//! (serato.py)
//!
//! Crates and the database share one binary format: a 4-byte ASCII tag, a 4-byte big-endian length, the value. Tags
//! that start with "o" hold more fields; "t…" and "p…" values are UTF-16 big-endian text. A crate's "otrk" holds
//! "ptrk", a track's path; the database's "otrk" holds "pfil" (the same path), "tsng" title, "tart" artist, "tlen"
//! length as "mm:ss.xx" and "tbpm". Paths have no leading slash or drive: they start at the root of the drive whose
//! _Serato_ folder lists them. Documented in github.com/Holzhaus/serato-tags; checked against crates and databases
//! from serato-tools' and cratetom3u's tests.
//!
//! Serato also shows the crates of every connected drive that has a _Serato_ folder of its own, so this reads those
//! too.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::audio_length::audio_length;
use super::base::{
    home_short, sort_by_path, user_folder, Cue, FileFilter, Kind, OpenError, Playlist, ReadError, Reader, SetupRow,
    Track, OS,
};
use super::serato_db::{master_db, SeratoDbReader};
use super::serato_tags::hot_cues;
use crate::engine::py_strip;

pub const CUE_NAMES: &[&str] = &[
    "Hot cue 1",
    "Hot cue 2",
    "Hot cue 3",
    "Hot cue 4",
    "Hot cue 5",
    "Hot cue 6",
    "Hot cue 7",
    "Hot cue 8",
];
const DATABASE: &str = "database V2";
/// The sidebar's crate order: UTF-16 big-endian lines, "[crate]Gigs%%Friday".
const ORDER: &str = "neworder.pref";

pub fn fields(data: &[u8]) -> Vec<(String, &[u8])> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + 8 <= data.len() {
        let tag = data[at..at + 4].iter().map(|&b| char::from(b)).collect(); // Latin-1
        let size = u32::from_be_bytes(data[at + 4..at + 8].try_into().expect("four bytes")) as usize;
        let end = (at + 8).saturating_add(size).min(data.len());
        found.push((tag, &data[at + 8..end]));
        at = (at + 8).saturating_add(size);
    }
    found
}

/// UTF-16 big-endian with errors replaced, as Python's `decode("utf-16-be", errors="replace")`.
fn utf16_be(value: &[u8]) -> String {
    let units = (0..value.len() / 2).map(|i| u16::from_be_bytes([value[2 * i], value[2 * i + 1]]));
    let mut text: String = char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    if value.len() % 2 == 1 {
        text.push(char::REPLACEMENT_CHARACTER); // the odd byte at the end
    }
    text
}

fn text(value: &[u8]) -> String {
    utf16_be(value).trim_end_matches('\0').to_string()
}

/// "05:23.45" or "1:05:23.45" in seconds; 0 when Serato hasn't analysed the file.
fn length(text: &str) -> f64 {
    let mut total = 0.0;
    let mut scale = 1.0;
    for part in text.rsplit(':') {
        let Ok(value) = py_strip(part).parse::<f64>() else {
            return 0.0;
        };
        total += value * scale;
        scale *= 60.0;
    }
    total
}

pub fn crate_paths(data: &[u8]) -> Vec<String> {
    let tracks = fields(data).into_iter().filter(|(tag, _)| tag == "otrk");
    tracks
        .flat_map(|(_, track)| {
            fields(track)
                .into_iter()
                .filter(|(t, _)| t == "ptrk")
                .map(|(_, v)| text(v))
        })
        .collect()
}

/// The database's tracks by path, each a {tag: text} of its text fields.
pub fn database_tracks(data: &[u8]) -> HashMap<String, HashMap<String, String>> {
    let mut tracks = HashMap::new();
    for (tag, value) in fields(data) {
        if tag == "otrk" {
            let track: HashMap<String, String> = fields(value)
                .into_iter()
                .filter(|(t, _)| t.starts_with(['t', 'p']))
                .map(|(t, v)| (t, text(v)))
                .collect();
            tracks.insert(track.get("pfil").cloned().unwrap_or_default(), track);
        }
    }
    tracks
}

/// Python's `str.splitlines()`: every line break Python knows, "\r\n" as one.
fn split_lines(text: &str) -> Vec<&str> {
    let breaks = [
        '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(breaks) {
        lines.push(&rest[..i]);
        let width = if rest[i..].starts_with("\r\n") {
            2
        } else {
            rest[i..].chars().next().map_or(1, char::len_utf8)
        };
        rest = &rest[i + width..];
    }
    if !rest.is_empty() {
        lines.push(rest);
    }
    lines
}

/// Crate names (as their files are named) in the order Serato's sidebar shows them. Checked against serato-tools' and
/// Track-Studio's readers of the same file; no real one was at hand.
pub fn sidebar_order(data: &[u8]) -> Vec<String> {
    let text = utf16_be(data);
    let lines = split_lines(text.trim_start_matches('\u{feff}'));
    lines
        .into_iter()
        .filter_map(|line| line.strip_prefix("[crate]"))
        .map(|name| py_strip(name).to_string())
        .collect()
}

/// Where the paths of this _Serato_ folder start. The one in the Music folder lists the system drive's files (paths
/// from / or C:\); one on another drive sits at its root.
fn drive_root(serato: &Path) -> PathBuf {
    if serato.strip_prefix(user_folder("Music")).is_ok() {
        serato.ancestors().last().unwrap_or(serato).to_path_buf()
    } else {
        serato.parent().unwrap_or(serato).to_path_buf()
    }
}

/// The folders a glob of `pattern/*` names, in the order the system lists them.
fn children(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

/// The _Serato_ folders at the roots of connected drives: USB sticks, external disks, SD cards. shortcut: a network
/// drive that has gone away may make this wait for the system's timeout; skip those if it bites.
pub fn drive_seratos() -> Vec<PathBuf> {
    let roots: Vec<PathBuf> = if OS == "mac" {
        // the startup disk is a link to /
        children(Path::new("/Volumes"))
            .into_iter()
            .filter(|p| !p.is_symlink())
            .collect()
    } else if OS == "win" {
        // Python's os.listdrives() named every drive letter in use; one without a _Serato_ is dropped below anyway.
        let system = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".into())
            .to_uppercase();
        ('A'..='Z')
            .map(|letter| format!("{letter}:\\"))
            .filter(|drive| !drive.starts_with(&system))
            .map(PathBuf::from)
            .collect()
    } else {
        // getpass.getuser(): the first of these that is set
        let user = ["LOGNAME", "USER", "LNAME", "USERNAME"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        let folders = [
            format!("/media/{user}"),
            format!("/run/media/{user}"),
            "/media".into(),
            "/mnt".into(),
        ];
        folders.iter().flat_map(|f| children(Path::new(f))).collect()
    };
    let mut seen = Vec::new();
    for root in roots {
        if !seen.contains(&root) {
            seen.push(root);
        }
    }
    seen.into_iter()
        .map(|r| r.join("_Serato_"))
        .filter(|s| s.join(DATABASE).is_file())
        .collect()
}

/// A _Serato_ folder's crate files, sorted. Smart crates (SmartCrates/*.scrate) hold rules, not tracks, so they aren't
/// listed. Python's glob matched the suffix case-sensitively except on Windows.
fn crates_in(serato: &Path) -> Vec<PathBuf> {
    let is_crate = |p: &PathBuf| {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if OS == "win" {
            name.to_lowercase().ends_with(".crate")
        } else {
            name.ends_with(".crate")
        }
    };
    let mut found: Vec<PathBuf> = children(&serato.join("Subcrates"))
        .into_iter()
        .filter(is_crate)
        .collect();
    found.sort();
    found
}

/// The time a file last changed, as Python's `st_mtime`: seconds plus nanoseconds × 1e-9, in that order, so the
/// float comes out bit for bit the same.
fn mtime(path: &Path) -> std::io::Result<f64> {
    let since = std::fs::metadata(path)?
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Ok(since.as_secs() as f64 + f64::from(since.subsec_nanos()) * 1e-9)
}

/// One _Serato_ folder: the library's own, or a connected drive's.
struct Folder {
    path: PathBuf,
    /// The drive's name, shown above its crates; None for the library's own folder.
    label: Option<String>,
    root: PathBuf,
    tracks: HashMap<String, HashMap<String, String>>,
}

impl Folder {
    fn new(path: PathBuf, label: Option<String>) -> std::io::Result<Self> {
        let db = path.join(DATABASE);
        let tracks = if db.is_file() {
            database_tracks(&std::fs::read(db)?)
        } else {
            HashMap::new()
        };
        Ok(Folder {
            root: drive_root(&path),
            path,
            label,
            tracks,
        })
    }

    fn order(&self) -> std::io::Result<Vec<String>> {
        let file = self.path.join(ORDER);
        Ok(if file.is_file() {
            sidebar_order(&std::fs::read(file)?)
        } else {
            Vec::new()
        })
    }

    fn crate_id(&self, stem: &str) -> String {
        // The library's own crates keep their bare name, so a saved set-end line survives drives coming and going.
        match &self.label {
            None => stem.to_string(),
            Some(label) => format!("{label}\t{stem}"),
        }
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub struct SeratoReader {
    folders: Vec<Folder>,
}

impl SeratoReader {
    /// `drives`: the connected drives' _Serato_ folders; None asks the system.
    pub fn new(serato: &Path, drives: Option<Vec<PathBuf>>) -> std::io::Result<Self> {
        let others = drives.unwrap_or_else(drive_seratos).into_iter().filter(|d| d != serato);
        let mut folders = vec![Folder::new(serato.to_path_buf(), None)?];
        for drive in others {
            let label = match drive.parent().and_then(Path::file_name) {
                Some(name) => name.to_string_lossy().into_owned(),
                None => drive
                    .ancestors()
                    .last()
                    .unwrap_or(&drive)
                    .to_string_lossy()
                    .into_owned(),
            };
            folders.push(Folder::new(drive, Some(label))?);
        }
        Ok(SeratoReader { folders })
    }

    fn track(folder: &Folder, path: &str) -> Track {
        let info = folder.tracks.get(path);
        let field = |tag: &str| info.and_then(|i| i.get(tag)).map_or("", String::as_str);
        let relative = PathBuf::from(path.replace('\\', "/"));
        // "C:…": already absolute
        let file = if path.get(1..2) == Some(":") {
            PathBuf::from(path)
        } else {
            folder.root.join(&relative)
        };
        let bpm = field("tbpm");
        let digits = bpm.replacen('.', "", 1);
        let tagged = length(field("tlen"));
        Track {
            title: match field("tsng") {
                "" => stem(&relative),
                title => title.to_string(),
            },
            artist: field("tart").to_string(),
            length: if tagged != 0.0 { tagged } else { audio_length(&file) }, // most records have no tlen
            bpm: if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                bpm.parse().unwrap_or(0.0)
            } else {
                0.0
            },
            cues: file_cues(&file),
            id: path.to_string(),
        }
    }
}

/// The eight hot cues an audio file's tags hold, sorted by time. Serato 4/5's reader uses it too.
pub(crate) fn file_cues(file: &Path) -> Vec<Cue> {
    let mut cues: Vec<Cue> = hot_cues(file)
        .into_iter()
        .filter(|&(i, _)| i < 8)
        .map(|(i, at)| Cue::new(format!("Hot cue {}", i + 1), at, false))
        .collect();
    cues.sort_by(|a, b| a.at.total_cmp(&b.at));
    cues
}

impl Reader for SeratoReader {
    fn software(&self) -> String {
        "Serato DJ".into()
    }

    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }

    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        let mut found = Vec::new();
        for folder in &self.folders {
            // Sidebar order: as neworder.pref lists them; crates it doesn't list follow, by name.
            let listed: HashMap<String, usize> = folder.order()?.into_iter().enumerate().map(|(i, n)| (n, i)).collect();
            let mut crates = crates_in(&folder.path);
            crates.sort_by_cached_key(|c| {
                let stem = stem(c);
                let place = listed.get(&stem).copied();
                (place.is_none(), place.unwrap_or(0), stem.to_lowercase())
            });
            for file in crates {
                let stem = stem(&file);
                // A subcrate's file name is its path, joined by "%%": "Gigs%%Friday.crate".
                let path = folder
                    .label
                    .iter()
                    .cloned()
                    .chain(stem.split("%%").map(String::from))
                    .collect();
                found.push(Playlist {
                    id: folder.crate_id(&stem),
                    path,
                    count: crate_paths(&std::fs::read(&file)?).len(),
                    order: found.len() as i64,
                    changed: Some(mtime(&file)?),
                });
            }
        }
        sort_by_path(&mut found);
        Ok(found)
    }

    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let (label, stem) = playlist_id.rsplit_once('\t').unwrap_or(("", playlist_id));
        let folder = self
            .folders
            .iter()
            .find(|f| f.label.as_deref().unwrap_or("") == label)
            .ok_or("no such drive")?;
        let data = std::fs::read(folder.path.join("Subcrates").join(format!("{stem}.crate")))?;
        Ok(crate_paths(&data).iter().map(|p| Self::track(folder, p)).collect())
    }
}

/// Serato 4 and 5 keep the library in master.sqlite (`serato_db`), which wins whenever it exists; Serato 3's is the
/// _Serato_ folder, which the user points to by choosing its "database V2" file.
pub struct SeratoKind;

impl SeratoKind {
    /// The Serato 4/5 library to read: the chosen file if it is one, else the default one if Serato made it.
    fn master(path: Option<&str>) -> Option<PathBuf> {
        match path {
            Some(p) if !p.is_empty() => Some(PathBuf::from(p)).filter(|p| p.extension().is_some_and(|e| e == "sqlite")),
            _ => master_db().filter(|m| m.is_file()),
        }
    }

    fn dir(path: Option<&str>) -> Option<PathBuf> {
        match path {
            // Python's Path("database V2").parent is ".", not ""
            Some(p) if !p.is_empty() => Some(match Path::new(p).parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                _ => PathBuf::from("."),
            }),
            _ if OS == "linux" => None,
            _ => Some(user_folder("Music").join("_Serato_")),
        }
    }
}

impl Kind for SeratoKind {
    fn id(&self) -> &str {
        "serato"
    }
    fn name(&self) -> &str {
        "Serato DJ"
    }
    fn sub(&self) -> &str {
        "Reads crates and the cues stored in your files"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        // "database V2" has no extension for a filter to name
        FileFilter {
            name: "Serato library",
            extensions: &["*"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
    fn setup_row(&self, path: Option<&str>) -> SetupRow {
        let row = |status: &str, path: String, found| SetupRow {
            status: status.into(),
            path,
            found,
        };
        if let Some(master) = Self::master(path).filter(|m| m.is_file()) {
            return row("found", home_short(master.parent().unwrap_or(&master)), true);
        }
        match Self::dir(path) {
            Some(serato) if serato.join(DATABASE).is_file() => row("found", home_short(&serato), true),
            _ if OS == "linux" => row("not on Linux", "Choose _Serato_/database V2 on a drive".into(), false),
            _ => row("not found", "Serato DJ isn't installed".into(), false),
        }
    }
    fn files(&self, path: Option<&str>) -> Vec<PathBuf> {
        if let Some(master) = Self::master(path) {
            let wal = master.with_file_name(format!(
                "{}-wal",
                master.file_name().unwrap_or_default().to_string_lossy()
            ));
            return vec![master, wal];
        }
        // Crates added, and drives plugged in, after this was asked aren't watched; the check on the next window focus
        // still finds them.
        let Some(serato) = Self::dir(path) else {
            return Vec::new();
        };
        let mut folders = vec![serato.clone()];
        folders.extend(drive_seratos().into_iter().filter(|d| *d != serato));
        let mut found = Vec::new();
        for folder in folders {
            found.extend([folder.join(DATABASE), folder.join(ORDER)]);
            found.extend(crates_in(&folder));
        }
        found
    }
    fn open(&self, path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        // A damaged database or crate, or a schema the reader doesn't know, fails here, not on the first playlist.
        let unreadable = |e: &dyn std::fmt::Display| OpenError::Unreadable(e.to_string());
        if let Some(master) = Self::master(path) {
            let mut reader = SeratoDbReader::open(&master)?;
            reader.playlists().map_err(|e| unreadable(&e))?;
            return Ok(Box::new(reader));
        }
        let serato = Self::dir(path)
            .filter(|s| s.join(DATABASE).is_file())
            .ok_or(OpenError::Missing)?;
        let mut reader = SeratoReader::new(&serato, None).map_err(|e| unreadable(&e))?;
        reader.playlists().map_err(|e| unreadable(&e))?;
        Ok(Box::new(reader))
    }
    fn source(&self, path: Option<&str>) -> String {
        match Self::master(path) {
            Some(master) => master.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            None => DATABASE.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    //! The Serato reader on an invented _Serato_ folder, with hot cues tagged into audio files the way Serato writes
    //! them: ID3 in MP3, WAV and AIFF, a freeform atom in M4A, a Vorbis comment in FLAC. (test_serato.py)
    use super::super::serato_tags::{cues_from_markers2, HEADER};
    use super::*;

    fn field(tag: &str, value: &[u8]) -> Vec<u8> {
        let mut out = tag.as_bytes().to_vec();
        out.extend((value.len() as u32).to_be_bytes());
        out.extend(value);
        out
    }

    fn text_field(tag: &str, value: &str) -> Vec<u8> {
        let bytes: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        field(tag, &bytes)
    }

    fn crate_file(paths: &[&str]) -> Vec<u8> {
        let mut out = text_field("vrsn", "1.0/Serato ScratchLive Crate");
        for p in paths {
            out.extend(field("otrk", &text_field("ptrk", p)));
        }
        out
    }

    fn database(tracks: &[&[(&str, &str)]]) -> Vec<u8> {
        let mut out = text_field("vrsn", "2.0/Serato Scratch LIVE Database");
        for t in tracks {
            let body: Vec<u8> = t.iter().flat_map(|(k, v)| text_field(k, v)).collect();
            out.extend(field("otrk", &body));
        }
        out
    }

    fn b64encode(data: &[u8]) -> Vec<u8> {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        for group in data.chunks(3) {
            let n = group
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= group.len() {
                    ALPHABET[(n >> (18 - 6 * i) & 63) as usize]
                } else {
                    b'='
                });
            }
        }
        out
    }

    /// GEOB content for hot cues given as (index, milliseconds), as Serato writes it: base64 in 72-character lines
    /// with its padding dropped, then zero bytes.
    fn markers2(cues: &[(u8, u32)]) -> Vec<u8> {
        let mut entries = Vec::new();
        for &(index, ms) in cues {
            let mut data = vec![0, index];
            data.extend(ms.to_be_bytes());
            data.extend(b"\x00\xcc\x00\x00\x00\x00Drop\x00");
            entries.extend(b"CUE\x00");
            entries.extend((data.len() as u32).to_be_bytes());
            entries.extend(data);
        }
        let mut payload = b"\x01\x01".to_vec();
        payload.extend(entries);
        payload.push(0);
        let mut encoded = b64encode(&payload);
        while encoded.last() == Some(&b'=') {
            encoded.pop();
        }
        let mut out = b"\x01\x01".to_vec();
        out.extend(encoded.chunks(72).collect::<Vec<_>>().join(&b'\n'));
        out.extend([0; 16]);
        out
    }

    fn syncsafe(n: usize) -> [u8; 4] {
        [
            (n >> 21) as u8 & 0x7F,
            (n >> 14) as u8 & 0x7F,
            (n >> 7) as u8 & 0x7F,
            n as u8 & 0x7F,
        ]
    }

    /// An ID3v2.4 tag with a text frame, then the Markers2 GEOB frame.
    fn id3(content: &[u8]) -> Vec<u8> {
        let title = b"\x03Invented\x00";
        let mut geob = b"\x00application/octet-stream\x00\x00Serato Markers2\x00".to_vec();
        geob.extend(content);
        let mut frames = b"TIT2".to_vec();
        frames.extend(syncsafe(title.len()));
        frames.extend(b"\x00\x00");
        frames.extend(title);
        frames.extend(b"GEOB");
        frames.extend(syncsafe(geob.len()));
        frames.extend(b"\x00\x00");
        frames.extend(geob);
        let mut out = b"ID3\x04\x00\x00".to_vec();
        out.extend(syncsafe(frames.len() + 32));
        out.extend(frames);
        out.extend([0; 32]);
        out
    }

    fn chunked(form: &[u8], kind: &[u8], tag: &[u8], big: bool) -> Vec<u8> {
        let size = |n: usize| {
            if big {
                (n as u32).to_be_bytes()
            } else {
                (n as u32).to_le_bytes()
            }
        };
        let mut chunks = b"fmt ".to_vec();
        chunks.extend(size(2));
        chunks.extend(b"\x00\x00");
        chunks.extend(kind);
        chunks.extend(size(tag.len()));
        chunks.extend(tag);
        chunks.extend(vec![0; tag.len() & 1]);
        let mut out = form.to_vec();
        out.extend(size(4 + chunks.len()));
        out.extend(if big { b"AIFF" } else { b"WAVE" });
        out.extend(chunks);
        out
    }

    fn atom(kind: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = ((8 + body.len()) as u32).to_be_bytes().to_vec();
        out.extend(kind);
        out.extend(body);
        out
    }

    fn wrapped(content: &[u8]) -> Vec<u8> {
        b64encode(&[HEADER, content].concat())
    }

    fn m4a(content: &[u8]) -> Vec<u8> {
        let mut freeform = atom(b"mean", b"\x00\x00\x00\x00com.serato.dj");
        freeform.extend(atom(b"name", b"\x00\x00\x00\x00markersv2"));
        freeform.extend(atom(
            b"data",
            &[b"\x00\x00\x00\x01\x00\x00\x00\x00".as_slice(), &wrapped(content)].concat(),
        ));
        let ilst = atom(b"ilst", &[atom(b"\xa9nam", b""), atom(b"----", &freeform)].concat());
        let meta = atom(b"meta", &[b"\x00\x00\x00\x00".as_slice(), &ilst].concat());
        [
            atom(b"ftyp", b"M4A \x00\x00\x00\x00"),
            atom(b"moov", &atom(b"udta", &meta)),
        ]
        .concat()
    }

    fn flac(content: &[u8]) -> Vec<u8> {
        let comment = [b"SERATO_MARKERS_V2=".as_slice(), &wrapped(content)].concat();
        let mut vorbis = 6u32.to_le_bytes().to_vec();
        vorbis.extend(b"vendor");
        vorbis.extend(1u32.to_le_bytes());
        vorbis.extend((comment.len() as u32).to_le_bytes());
        vorbis.extend(comment);
        let mut out = b"fLaC\x00".to_vec();
        out.extend(&34u32.to_be_bytes()[1..]);
        out.extend([0; 34]);
        out.push(0x84);
        out.extend(&(vorbis.len() as u32).to_be_bytes()[1..]);
        out.extend(vorbis);
        out
    }

    /// Hot cue 9 is beyond the 8 slots read.
    const CUES: &[(u8, u32)] = &[(0, 4000), (1, 36000), (3, 397000), (8, 500000)];
    const EXPECTED: &[(u8, f64)] = &[(0, 4.0), (1, 36.0), (3, 397.0), (8, 500.0)];

    fn files() -> Vec<(&'static str, Vec<u8>)> {
        let m = markers2(CUES);
        let mut mp3 = id3(&m);
        mp3.extend(b"\xff\xfb");
        mp3.extend([0; 100]);
        vec![
            ("nebelbank.mp3", mp3),
            ("glass.wav", chunked(b"RIFF", b"id3 ", &id3(&m), false)),
            ("loft.aiff", chunked(b"FORM", b"ID3 ", &id3(&m), true)),
            ("neon.m4a", m4a(&m)),
            ("kiln.flac", flac(&m)),
        ]
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-serato-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_hot_cues_from_every_kind_of_file() {
        let dir = scratch("tags");
        for (name, data) in files() {
            std::fs::write(dir.join(name), data).unwrap();
            assert_eq!(hot_cues(&dir.join(name)), EXPECTED, "{name}");
        }
    }

    #[test]
    fn a_file_without_cues_or_missing_has_none() {
        let dir = scratch("plain");
        std::fs::write(dir.join("plain.mp3"), [b"\xff\xfb".as_slice(), &[0; 100]].concat()).unwrap();
        assert!(hot_cues(&dir.join("plain.mp3")).is_empty());
        assert!(hot_cues(&dir.join("gone.mp3")).is_empty());
    }

    #[test]
    fn padding_serato_drops_is_put_back() {
        for ms in (0..2000).step_by(137) {
            // payload lengths of every size mod 4
            assert_eq!(
                cues_from_markers2(&markers2(&[(2, ms)])).unwrap(),
                [(2, f64::from(ms) / 1000.0)]
            );
        }
    }

    /// A _Serato_ folder on a drive: its paths start at the drive's root, here the scratch folder. No other drive is
    /// connected, whatever this machine has plugged in. Returns the scratch folder and the reader on it.
    fn library(name: &str) -> PathBuf {
        let root = scratch(name);
        let music = root.join("Music");
        std::fs::create_dir_all(&music).unwrap();
        for (name, data) in files() {
            std::fs::write(music.join(name), data).unwrap();
        }
        let serato = root.join("_Serato_");
        std::fs::create_dir_all(serato.join("Subcrates")).unwrap();
        let tracks: &[&[(&str, &str)]] = &[
            &[
                ("pfil", "Music/nebelbank.mp3"),
                ("tsng", "Nebelbank"),
                ("tart", "Kalt & Weit"),
                ("tlen", "06:41.50"),
                ("tbpm", "124.00"),
            ],
            &[("pfil", "Music/end.mp3"), ("tsng", "-----")],
            &[
                ("pfil", "Music/glass.wav"),
                ("tsng", "Glass Room"),
                ("tart", "Mira Sol"),
                ("tlen", "1:02:03.25"),
            ],
        ];
        std::fs::write(serato.join(DATABASE), database(tracks)).unwrap();
        let hall = [
            "Music/glass.wav",
            "Music/end.mp3",
            "Music/nebelbank.mp3",
            "Music/not in database.mp3",
        ];
        std::fs::write(serato.join("Subcrates/Sets%%Hall, Dec 12.crate"), crate_file(&hall)).unwrap();
        std::fs::write(serato.join("Subcrates/Warmup.crate"), crate_file(&[])).unwrap();
        root
    }

    fn reader(root: &Path) -> SeratoReader {
        SeratoReader::new(&root.join("_Serato_"), Some(vec![])).unwrap()
    }

    #[test]
    fn lists_crates_with_their_subcrate_path() {
        let root = library("crates");
        let found = reader(&root).playlists().unwrap();
        let got: Vec<_> = found
            .iter()
            .map(|p| (p.id.as_str(), p.path.clone(), p.count, p.order))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "Sets%%Hall, Dec 12",
                    vec!["Sets".to_string(), "Hall, Dec 12".into()],
                    4,
                    0
                ),
                ("Warmup", vec!["Warmup".to_string()], 0, 1),
            ]
        );
        // the crate file's time: when its track list last changed
        assert!(found.iter().all(|p| p.changed.is_some_and(|c| c > 0.0)));
    }

    #[test]
    fn reads_tracks_with_database_details_and_cues_from_the_files() {
        let root = library("tracks");
        let tracks = reader(&root).tracks("Sets%%Hall, Dec 12").unwrap();
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Glass Room", "-----", "Nebelbank", "not in database"]);
        let (glass, nebelbank, unknown) = (&tracks[0], &tracks[2], &tracks[3]);
        assert_eq!(
            (
                nebelbank.artist.as_str(),
                nebelbank.length,
                nebelbank.bpm,
                nebelbank.id.as_str()
            ),
            ("Kalt & Weit", 401.5, 124.0, "Music/nebelbank.mp3")
        );
        assert_eq!(glass.length, 3723.25);
        let cues: Vec<_> = nebelbank.cues.iter().map(|c| (c.name.as_str(), c.at)).collect();
        assert_eq!(cues, [("Hot cue 1", 4.0), ("Hot cue 2", 36.0), ("Hot cue 4", 397.0)]);
        // no file, no database entry: a length note, not an error
        assert_eq!((unknown.length, unknown.cues.len()), (0.0, 0));
    }

    #[test]
    fn a_track_without_tlen_is_timed_from_its_file() {
        let root = library("tlen");
        let wav = super::super::audio_length::tests::wav(1, 8000, 8000 * 3);
        std::fs::write(root.join("Music/dusk.wav"), wav).unwrap();
        std::fs::write(
            root.join("_Serato_/Subcrates/Dusk.crate"),
            crate_file(&["Music/dusk.wav"]),
        )
        .unwrap();
        let tracks = reader(&root).tracks("Dusk").unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].length, 3.0);
    }

    fn order_file(names: &[&str]) -> Vec<u8> {
        let mut lines = vec!["[begin record]".to_string()];
        lines.extend(names.iter().map(|n| format!("[crate]{n}")));
        lines.push("[end record]".into());
        lines.join("\n").encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    #[test]
    fn sidebar_order_follows_neworder_pref_and_unlisted_crates_follow() {
        let root = library("order");
        for name in ["Alpha", "Zulu"] {
            std::fs::write(root.join(format!("_Serato_/Subcrates/{name}.crate")), crate_file(&[])).unwrap();
        }
        let order = order_file(&["Warmup", "Sets", "Sets%%Hall, Dec 12", "Gone"]);
        std::fs::write(root.join("_Serato_").join(ORDER), order).unwrap();
        let mut found = reader(&root).playlists().unwrap();
        found.sort_by_key(|p| p.order);
        let ids: Vec<_> = found.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["Warmup", "Sets%%Hall, Dec 12", "Alpha", "Zulu"]);
    }

    #[test]
    fn reads_the_crates_of_a_connected_drive_under_its_name() {
        let root = library("drive");
        let stick = root.join("volumes/BOOTH USB");
        std::fs::create_dir_all(stick.join("_Serato_/Subcrates")).unwrap();
        std::fs::create_dir_all(stick.join("Tracks")).unwrap();
        let neon = files().into_iter().find(|(n, _)| *n == "neon.m4a").unwrap().1;
        std::fs::write(stick.join("Tracks/neon.m4a"), neon).unwrap();
        let db = database(&[&[("pfil", "Tracks/neon.m4a"), ("tsng", "Neon")]]);
        std::fs::write(stick.join("_Serato_").join(DATABASE), db).unwrap();
        std::fs::write(
            stick.join("_Serato_/Subcrates/Warmup.crate"),
            crate_file(&["Tracks/neon.m4a"]),
        )
        .unwrap();
        let mut reader = SeratoReader::new(&root.join("_Serato_"), Some(vec![stick.join("_Serato_")])).unwrap();
        let playlists = reader.playlists().unwrap();
        let drive_warmup = playlists.iter().find(|p| p.path == ["BOOTH USB", "Warmup"]).unwrap();
        assert_eq!((drive_warmup.id.as_str(), drive_warmup.count), ("BOOTH USB\tWarmup", 1));
        let tracks = reader.tracks(&drive_warmup.id).unwrap();
        let ats: Vec<_> = tracks[0].cues.iter().map(|c| c.at).collect();
        // the path starts at the stick's root
        assert_eq!((tracks[0].title.as_str(), ats), ("Neon", vec![4.0, 36.0, 397.0]));
        // the library's own crate of the same name stays its own
        assert!(reader.tracks("Warmup").unwrap().is_empty());
    }

    #[test]
    fn the_kind_opens_the_folder_of_the_chosen_database() {
        let root = library("kind");
        let chosen = root.join("_Serato_").join(DATABASE).to_string_lossy().into_owned();
        assert_eq!(SeratoKind.setup_row(Some(&chosen)).status, "found");
        assert!(SeratoKind.open(Some(&chosen)).is_ok());
        let gone = root.join("nothing").join(DATABASE).to_string_lossy().into_owned();
        assert_eq!(SeratoKind.open(Some(&gone)).err(), Some(OpenError::Missing));
    }
}
