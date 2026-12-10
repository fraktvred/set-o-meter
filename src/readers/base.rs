//! What every library reader returns, and what every kind of library answers. Readers only read: none of them ever
//! writes to a library. (base.py)

use std::error::Error;
use std::path::{Path, PathBuf};

pub use super::key::Key;

/// The `os` the page gets from `start`: it picks ⌘ or Ctrl by it.
pub const OS: &str = if cfg!(target_os = "macos") {
    "mac"
} else if cfg!(windows) {
    "win"
} else {
    "linux"
};

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    /// The DJ software's own name for the slot, e.g. "Hot cue A", so the Setup mapping speaks its words.
    pub name: String,
    /// Seconds from the start of the file.
    pub at: f64,
    pub is_loop: bool,
}

impl Cue {
    pub fn new(name: impl Into<String>, at: f64, is_loop: bool) -> Self {
        Cue {
            name: name.into(),
            at,
            is_loop,
        }
    }
}

/// The one order of a track's cues: by time, then by name. Every reader sorts with it, so two reads of an unchanged
/// track compare equal however the library stores them.
pub fn sort_cues(cues: &mut [Cue]) {
    cues.sort_by(|a, b| a.at.total_cmp(&b.at).then_with(|| a.name.cmp(&b.name)));
}

/// `PartialEq` is what `Api::check` compares two reads with, so readers return cues in `sort_cues` order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    /// Seconds; 0 when the library doesn't know it (streams, broken files).
    pub length: f64,
    /// 0 when not analysed.
    pub bpm: f64,
    pub cues: Vec<Cue>,
    /// The library's own id for the track: the saved set-end line follows it, not a position.
    pub id: String,
    /// None when not analysed, or spelled in a way `Key::parse` doesn't know.
    pub key: Option<Key>,
}

impl Track {
    pub fn cue(&self, name: &str) -> Option<&Cue> {
        self.cues.iter().find(|c| c.name == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Playlist {
    /// Stable within one library: what the per-playlist set-end line is saved under.
    pub id: String,
    /// Folders, then the playlist's own name.
    pub path: Vec<String>,
    pub count: usize,
    /// Position in the DJ software's own sidebar, for the "As in rekordbox" playlist order.
    pub order: i64,
    /// Unix time its track list last changed; None where the software keeps no date.
    pub changed: Option<f64>,
}

impl Playlist {
    pub fn name(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }
}

/// The readers' playlist order: by path, each part lowercased (Python's `str.lower`, which Rust's `to_lowercase`
/// matches; Vec<String> compares as Python's lists of str do, by code point). A stable sort, as Python's.
pub fn sort_by_path(playlists: &mut [Playlist]) {
    playlists.sort_by_cached_key(|p| p.path.iter().map(|part| part.to_lowercase()).collect::<Vec<_>>());
}

/// An error while reading an opened library. Nothing reads its wording: the page gets no detail for it.
pub type ReadError = Box<dyn Error + Send + Sync>;

pub trait Reader {
    /// Shown in the status strip, e.g. "rekordbox 7".
    fn software(&self) -> String;
    /// Every cue slot this software has, in its own order; the first four are the default A–D.
    fn cue_names(&self) -> &'static [&'static str];
    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError>;
    /// The playlist's entries in playlist order, `-----` set-end tracks included. Cues sorted by time, so two reads of
    /// an unchanged playlist compare equal. A reader closes its library when dropped.
    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError>;
}

/// Why a library could not be opened: the page's No library and "can't read" screens.
#[derive(Debug, PartialEq)]
pub enum OpenError {
    /// The chosen library file isn't there.
    Missing,
    /// The file is there but can't be read, e.g. a rekordbox update rbox can't decrypt yet.
    Unreadable(String),
}

/// A path as Setup shows it, with ~ for the home folder.
pub fn home_short(path: &Path) -> String {
    let home = dirs::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = path.to_string_lossy();
    // Python's Path turns / into \ on Windows, so a path shows in the OS's own form
    #[cfg(windows)]
    let text = std::borrow::Cow::<str>::Owned(text.replace('/', "\\"));
    // Python compares the strings, not path components: kept, so "~" means the same as in 1.x.
    match text.strip_prefix(home.as_str()) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => text.into_owned(),
    }
}

/// The user's Music or Documents folder, where Serato, Engine DJ and Traktor keep their libraries.
pub fn user_folder(name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let known = match name {
            "Music" => dirs::audio_dir(),
            "Documents" => dirs::document_dir(),
            _ => None,
        };
        if let Some(folder) = known {
            return folder;
        }
    }
    dirs::home_dir().unwrap_or_default().join(name)
}

/// A library database opened read-only, so no reader can ever write to it. Fails as `Kind::open` does.
pub fn open_sqlite(path: &Path) -> Result<rusqlite::Connection, OpenError> {
    use rusqlite::OpenFlags;
    if !path.is_file() {
        return Err(OpenError::Missing);
    }
    let unreadable = |e: rusqlite::Error| OpenError::Unreadable(e.to_string());
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = rusqlite::Connection::open_with_flags(path, flags).map_err(unreadable)?;
    // A file that isn't SQLite fails here, not on opening.
    db.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .map_err(unreadable)?;
    Ok(db)
}

/// A column as Python's sqlite3 gives it to `float(x or 0)`: a number, a numeric text, or 0 for anything else.
pub fn sql_number(row: &rusqlite::Row, column: &str) -> rusqlite::Result<f64> {
    use rusqlite::types::ValueRef;
    Ok(match row.get_ref(column)? {
        ValueRef::Integer(i) => i as f64,
        ValueRef::Real(f) => f,
        ValueRef::Text(t) => std::str::from_utf8(t)
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0.0),
        ValueRef::Null | ValueRef::Blob(_) => 0.0,
    })
}

/// A column as Python's `x or ""`: text, a number written out, or "" for NULL.
pub fn sql_text(row: &rusqlite::Row, column: &str) -> rusqlite::Result<String> {
    use rusqlite::types::ValueRef;
    Ok(match row.get_ref(column)? {
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Null => String::new(),
    })
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A date and time as Python's `datetime.fromisoformat` reads them: a date, then optionally " " or "T", hours,
/// optionally minutes, seconds and a fraction (of any length, cut to microseconds), then optionally a zone ("Z",
/// "+HH", "+HHMM", "+HH:MM", "+HH:MM:SS"). Returns the time read as UTC in whole seconds, its microseconds, and the
/// zone's offset in seconds east of UTC. shortcut: the compact forms ("20260905", "T101500") and week dates aren't
/// read; no library writes them.
pub fn iso_datetime(text: &str) -> Option<(i64, i64, Option<i64>)> {
    let num = |s: &str, len: usize| -> Option<i64> {
        (s.len() == len && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let (date, time) = match text.get(10..11) {
        None => (text, ""),
        Some(" " | "T") => (&text[..10], &text[11..]),
        Some(_) => return None,
    };
    let mut parts = date.splitn(3, '-');
    let (y, m, d) = (num(parts.next()?, 4)?, num(parts.next()?, 2)?, num(parts.next()?, 2)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || d < 1 || d > month_days[m as usize - 1] {
        return None;
    }
    let days = days_from_civil(y, m, d) * 86_400;
    if time.is_empty() {
        return (date.len() == text.len()).then_some((days, 0, None));
    }
    // h, m, s and the fraction: (seconds into the day, microseconds), or None.
    let clock = |text: &str, fraction_allowed: bool| -> Option<(i64, i64)> {
        let (hms, fraction) = match text.split_once(['.', ',']) {
            Some((hms, f)) if fraction_allowed => (hms, Some(f)),
            Some(_) => return None,
            None => (text, None),
        };
        let fields: Vec<&str> = hms.split(':').collect();
        if fields.len() > 3 || (fraction.is_some() && fields.len() != 3) {
            return None;
        }
        let h = num(fields[0], 2)?;
        let mi = fields.get(1).map_or(Some(0), |f| num(f, 2))?;
        let s = fields.get(2).map_or(Some(0), |f| num(f, 2))?;
        if h > 23 || mi > 59 || s > 59 {
            return None;
        }
        let micros = match fraction {
            None => 0,
            Some(f) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) => {
                format!("{f:0<6}")[..6].parse().ok()?
            }
            Some(_) => return None,
        };
        Some((h * 3600 + mi * 60 + s, micros))
    };
    let zone_at = time.find(['Z', '+', '-']);
    let (local, zone) = match zone_at {
        Some(i) => (&time[..i], Some(&time[i..])),
        None => (time, None),
    };
    let (secs, micros) = clock(local, true)?;
    let offset = match zone {
        None => None,
        Some("Z") => Some(0),
        Some(zone) => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let rest = &zone[1..];
            // "+HHMM" is "+HH:MM" without its colon
            let rest = if rest.len() == 4 && !rest.contains(':') {
                format!("{}:{}", &rest[..2], &rest[2..])
            } else {
                rest.into()
            };
            let (offset, offset_micros) = clock(&rest, true)?;
            if offset_micros != 0 {
                return None; // shortcut: Python takes microseconds in an offset; no library writes them
            }
            Some(sign * offset)
        }
    };
    Some((days + secs, micros, offset))
}

/// A date as Python's `datetime.fromisoformat(text).replace(tzinfo=UTC).timestamp()` (Mixxx and Engine DJ write
/// "2026-09-23 12:22:19" in UTC): a zone in the text is dropped, as `.replace` drops it. The float is Python's
/// `timedelta.total_seconds()`, microseconds over 10⁶, so it matches to the last bit. Anything else is no date.
pub fn iso_utc(text: &str) -> Option<f64> {
    let (secs, micros, _) = iso_datetime(text)?;
    Some((secs * 1_000_000 + micros) as f64 / 1e6)
}

/// What Setup says about a kind of library.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetupRow {
    /// The small word beside the name: "found", "not found", "needs export", …
    pub status: String,
    /// Where it is, or what to do instead.
    pub path: String,
    /// Whether it can be read as it is.
    pub found: bool,
}

impl SetupRow {
    /// The library is there; `at` is shown with ~ for the home folder.
    pub fn found(at: &Path) -> Self {
        SetupRow {
            status: "found".into(),
            path: home_short(at),
            found: true,
        }
    }

    /// Not where its program keeps it. `on_linux` is what to choose instead on Linux, where the program has no version
    /// (None: it has one, so "not found" there too).
    pub fn missing(not_installed: &str, on_linux: Option<&str>) -> Self {
        let (status, path) = match on_linux {
            Some(hint) if OS == "linux" => ("not on Linux", hint),
            _ => ("not found", not_installed),
        };
        SetupRow {
            status: status.into(),
            path: path.into(),
            found: false,
        }
    }
}

/// The file the user chose for a library, if any; an empty path counts as none.
pub fn chosen(path: Option<&str>) -> Option<PathBuf> {
    path.filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// A SQLite database and its write-ahead file, which the program writes first and folds into the database later:
/// the watcher watches both.
pub fn with_wal(db: PathBuf) -> Vec<PathBuf> {
    let wal = db.with_file_name(format!("{}-wal", db.file_name().unwrap_or_default().to_string_lossy()));
    vec![db, wal]
}

/// A just-opened reader, checked by listing its playlists once: a file that isn't the program's library (or one it
/// can't decrypt) fails at open, as the "can't read" screen, not on the first playlist.
pub fn checked(mut reader: impl Reader + 'static) -> Result<Box<dyn Reader>, OpenError> {
    reader.playlists().map_err(|e| OpenError::Unreadable(e.to_string()))?;
    Ok(Box::new(reader))
}

/// The file dialog's filter when the user points to a library's file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileFilter {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
}

pub const ALL_FILES: FileFilter = FileFilter {
    name: "All files",
    extensions: &["*"],
};

/// One kind of library: everything the app knows about it lives in its implementation, beside its reader.
/// `libraries` lists them. The defaults are those of a kind without a reader: Setup shows it, nothing opens it.
pub trait Kind: Send + Sync {
    fn id(&self) -> &str;
    /// Setup's name for it.
    fn name(&self) -> &str {
        ""
    }
    /// Setup's line under the name.
    fn sub(&self) -> &str {
        ""
    }
    /// Whether a reader exists.
    fn ready(&self) -> bool {
        false
    }
    /// Read only from a file the user picks (Setup asks for it), never found by the app itself.
    fn picked(&self) -> bool {
        false
    }
    fn file_filter(&self) -> FileFilter {
        ALL_FILES
    }
    /// Every cue slot its reader names, in the software's own order: Setup's cue step needs them before the first
    /// read, and the first four are the cue map's default when the user switches to this library.
    fn cue_names(&self) -> &'static [&'static str] {
        &[]
    }
    /// What Setup says about it; `path` is the one saved for this kind, if it is the chosen library.
    fn setup_row(&self, _path: Option<&str>) -> SetupRow {
        SetupRow::default()
    }
    /// The files whose writes mean the library may have changed: the watcher watches these. Empty: never watched.
    fn files(&self, _path: Option<&str>) -> Vec<PathBuf> {
        Vec::new()
    }
    /// A reader on the library.
    fn open(&self, _path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        Err(OpenError::Missing)
    }
    /// The library's file as the status log names it.
    fn source(&self, path: Option<&str>) -> String {
        match path.and_then(|p| Path::new(p).file_name()) {
            Some(name) => name.to_string_lossy().into_owned(),
            None => "library".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_chosen_path_is_none() {
        assert_eq!(chosen(Some("")), None);
        assert_eq!(chosen(None), None);
        assert_eq!(chosen(Some("m.db")), Some(PathBuf::from("m.db")));
    }

    #[test]
    fn a_database_is_watched_with_its_write_ahead_file() {
        let folder = Path::new("Library");
        assert_eq!(
            with_wal(folder.join("master.db")),
            [folder.join("master.db"), folder.join("master.db-wal")]
        );
    }

    #[test]
    fn a_missing_library_says_not_on_linux_only_there_and_only_with_a_hint() {
        let row = SetupRow::missing("X isn't installed", Some("Choose a file"));
        let want = if OS == "linux" {
            ("not on Linux", "Choose a file")
        } else {
            ("not found", "X isn't installed")
        };
        assert_eq!(
            (row.status.as_str(), row.path.as_str(), row.found),
            (want.0, want.1, false)
        );
        let row = SetupRow::missing("X isn't installed", None);
        assert_eq!(
            (row.status.as_str(), row.path.as_str()),
            ("not found", "X isn't installed")
        );
    }

    struct Broken;
    impl Reader for Broken {
        fn software(&self) -> String {
            String::new()
        }
        fn cue_names(&self) -> &'static [&'static str] {
            &[]
        }
        fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
            Err("not this program's library".into())
        }
        fn tracks(&mut self, _playlist_id: &str) -> Result<Vec<Track>, ReadError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn a_reader_that_cant_list_its_playlists_fails_at_open() {
        assert_eq!(
            checked(Broken).err(),
            Some(OpenError::Unreadable("not this program's library".into()))
        );
    }
}
