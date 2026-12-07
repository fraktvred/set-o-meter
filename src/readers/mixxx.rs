//! Mixxx 2.x: reads mixxxdb.sqlite, read-only. (mixxx.py)
//!
//! Checked against a real Mixxx 2.5 database (schema version 39). Mixxx's own sources say how it stores things:
//! `res/schema.xml`, `src/library/dao/cuedao.cpp`, `src/track/cue.cpp`, `src/util/cmdlineargs.cpp`.

use super::base::{
    home_short, open_sqlite, sort_by_path, sql_number, sql_text, Cue, FileFilter, Kind, OpenError, Playlist, ReadError,
    Reader, SetupRow, Track, OS,
};
use rusqlite::types::ValueRef;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// cues.type; 2 is the main cue, 8 the audible range.
const HOTCUE: f64 = 1.0;
const LOOP: f64 = 4.0;
const INTRO: f64 = 6.0;
const OUTRO: f64 = 7.0;
/// Mixxx has 36 slots; the decks show 8.
const HOTCUES: f64 = 8.0;
/// Playlists.hidden; 1 is the Auto DJ queue, 2 a history (set log) entry.
const VISIBLE: i64 = 0;
/// Intro and outro are Mixxx's own fade markers, so they come first: they are the default A–D.
pub const CUE_NAMES: &[&str] = &[
    "Intro start",
    "Intro end",
    "Outro start",
    "Outro end",
    "Hot cue 1",
    "Hot cue 2",
    "Hot cue 3",
    "Hot cue 4",
    "Hot cue 5",
    "Hot cue 6",
    "Hot cue 7",
    "Hot cue 8",
];

fn seconds(samples: f64, samplerate: f64) -> f64 {
    samples / 2.0 / samplerate // positions count stereo samples: two per frame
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

/// Mixxx writes dates as "2026-09-23 12:22:19" in UTC. As Python's `datetime.fromisoformat(text)` read as UTC: a date,
/// then optionally " " or "T", hours, minutes, seconds and a fraction; a zone suffix is ignored (Python's
/// `.replace(tzinfo=UTC)` drops it too). Anything else is no date.
pub fn utc(text: &str) -> Option<f64> {
    let digits = |s: &str| s.len() >= 2 && s.bytes().all(|b| b.is_ascii_digit());
    let num = |s: &str| -> Option<i64> { digits(s).then(|| s.parse().ok()).flatten() };
    let (date, time) = match text.get(10..11) {
        None => (text, ""),
        Some(" " | "T") => (&text[..10], &text[11..]),
        Some(_) => return None,
    };
    let mut parts = date.splitn(3, '-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d) = (num(y)?, num(m)?, num(d)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || d < 1 || d > month_days[m as usize - 1] {
        return None;
    }
    let time = time.split(['Z', '+', '-']).next().unwrap_or("");
    let mut secs = 0.0;
    if !time.is_empty() {
        let (clock, fraction) = time.split_once(['.', ',']).unwrap_or((time, ""));
        let fields: Vec<&str> = clock.split(':').collect();
        if !(2..=3).contains(&fields.len()) || fields.iter().any(|f| f.len() != 2) {
            return None;
        }
        let (h, mi) = (num(fields[0])?, num(fields[1])?);
        let s = fields.get(2).map_or(Some(0), |s| num(s))?;
        if h > 23 || mi > 59 || s > 59 || (!fraction.is_empty() && !fraction.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        let micros: f64 = format!("{fraction:0<6}")[..6].parse().unwrap_or(0.0);
        secs = (h * 3600 + mi * 60 + s) as f64 + micros / 1e6;
    }
    Some(days_from_civil(y, m, d) as f64 * 86_400.0 + secs)
}

fn utc_column(row: &rusqlite::Row, column: &str) -> rusqlite::Result<Option<f64>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Text(t) => std::str::from_utf8(t).ok().and_then(utc),
        _ => None,
    })
}

/// One row of `cues` under the names it answers to. An intro or outro is a range: `position` is its start (-1 when
/// only the end is set) and the end is the start plus `length` (0 when only the start is set).
fn cues(row: &rusqlite::Row, samplerate: f64) -> rusqlite::Result<Vec<Cue>> {
    let (kind, hotcue) = (sql_number(row, "type")?, sql_number(row, "hotcue")?);
    let (start, length) = (sql_number(row, "position")?, sql_number(row, "length")?);
    if (kind == HOTCUE || kind == LOOP) && (0.0..HOTCUES).contains(&hotcue) && start >= 0.0 {
        // A saved loop on a hot cue button answers to that slot, marked as a loop, as rekordbox's loops are.
        let name = format!("Hot cue {}", hotcue as i64 + 1);
        return Ok(vec![Cue::new(name, seconds(start, samplerate), kind == LOOP)]);
    }
    if kind == INTRO || kind == OUTRO {
        let word = if kind == INTRO { "Intro" } else { "Outro" };
        let mut found = Vec::new();
        if start >= 0.0 {
            found.push(Cue::new(format!("{word} start"), seconds(start, samplerate), false));
        }
        if length != 0.0 {
            found.push(Cue::new(
                format!("{word} end"),
                seconds(start.max(0.0) + length, samplerate),
                false,
            ));
        }
        return Ok(found);
    }
    Ok(Vec::new())
}

pub struct MixxxReader {
    db: rusqlite::Connection,
}

impl MixxxReader {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        Ok(MixxxReader { db: open_sqlite(path)? })
    }
}

impl Reader for MixxxReader {
    fn software(&self) -> String {
        "Mixxx".into()
    }

    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }

    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        // Crates aren't listed: they have no track order, and a set needs one. Mixxx has no playlist folders.
        let mut stmt = self.db.prepare(
            "SELECT p.id, p.name, p.position, p.date_modified, count(t.id) AS n, max(t.pl_datetime_added) AS added
             FROM Playlists p LEFT JOIN PlaylistTracks t ON t.playlist_id = p.id
             WHERE p.hidden = ? GROUP BY p.id",
        )?;
        // id, name, position, count, changed
        let rows: Vec<(String, String, f64, f64, usize, Option<f64>)> = stmt
            .query_map([VISIBLE], |r| {
                let dates = [utc_column(r, "date_modified")?, utc_column(r, "added")?];
                // Python's max(filter(None, …)): no date, and a date of exactly 0, both count as none
                let changed = dates.into_iter().flatten().filter(|d| *d != 0.0).reduce(f64::max);
                Ok((
                    sql_text(r, "id")?,
                    sql_text(r, "name")?,
                    sql_number(r, "position")?,
                    sql_number(r, "id")?,
                    r.get::<_, i64>("n")? as usize,
                    changed,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut by_position: Vec<usize> = (0..rows.len()).collect();
        by_position.sort_by(|&a, &b| rows[a].2.total_cmp(&rows[b].2).then(rows[a].3.total_cmp(&rows[b].3)));
        let mut found: Vec<Playlist> = rows
            .iter()
            .enumerate()
            .map(|(i, (id, name, _, _, n, changed))| Playlist {
                id: id.clone(),
                path: vec![name.clone()],
                count: *n,
                order: by_position.iter().position(|&j| j == i).unwrap_or(0) as i64,
                changed: *changed,
            })
            .collect();
        sort_by_path(&mut found);
        Ok(found)
    }

    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let id: i64 = playlist_id.trim().parse()?;
        let mut stmt = self.db.prepare(
            "SELECT l.id, l.title, l.artist, l.duration, l.bpm, l.samplerate
             FROM PlaylistTracks t JOIN library l ON l.id = t.track_id
             WHERE t.playlist_id = ? ORDER BY t.position",
        )?;
        // id (as SQLite has it, for the cue lookup), track, sample rate
        let rows: Vec<(i64, Track, f64)> = stmt
            .query_map([id], |r| {
                let track = Track {
                    title: sql_text(r, "title")?,
                    artist: sql_text(r, "artist")?,
                    length: sql_number(r, "duration")?,
                    bpm: sql_number(r, "bpm")?,
                    cues: Vec::new(),
                    id: sql_text(r, "id")?,
                };
                Ok((r.get("id")?, track, sql_number(r, "samplerate")?))
            })?
            .collect::<Result<_, _>>()?;
        let rate: HashMap<i64, f64> = rows.iter().map(|(id, _, rate)| (*id, *rate)).collect();
        let ids: Vec<i64> = rate.keys().copied().collect();
        let marks = vec!["?"; ids.len()].join(",");
        let mut stmt = self
            .db
            .prepare(&format!("SELECT * FROM cues WHERE track_id IN ({marks})"))?;
        let mut by_track: HashMap<i64, Vec<Cue>> = HashMap::new();
        let mut cue_rows = stmt.query(rusqlite::params_from_iter(&ids))?;
        while let Some(c) = cue_rows.next()? {
            let track_id: i64 = c.get("track_id")?;
            // without a sample rate no position can be turned into seconds
            if let Some(&rate) = rate.get(&track_id).filter(|r| **r != 0.0) {
                by_track.entry(track_id).or_default().extend(cues(c, rate)?);
            }
        }
        Ok(rows
            .into_iter()
            .map(|(id, mut track, _)| {
                let mut cues = by_track.get(&id).cloned().unwrap_or_default();
                cues.sort_by(|a, b| a.at.total_cmp(&b.at).then_with(|| a.name.cmp(&b.name)));
                track.cues = cues;
                track
            })
            .collect())
    }
}

/// Where Mixxx keeps mixxxdb.sqlite (`cmdlineargs.cpp`): Qt's AppLocalDataLocation on macOS and Windows, ~/.mixxx on
/// Linux. The macOS App Store build is sandboxed; the Flatpak one may keep its own home.
pub fn candidates(os: &str, home: &Path, local_app_data: Option<&str>) -> Vec<PathBuf> {
    match os {
        "mac" => {
            let support = Path::new("Library").join("Application Support").join("Mixxx");
            vec![
                home.join(&support),
                home.join("Library/Containers/org.mixxx.mixxx/Data").join(&support),
            ]
        }
        "win" => vec![match local_app_data.filter(|l| !l.is_empty()) {
            Some(local) => Path::new(local).join("Mixxx"),
            None => home.join("AppData").join("Local").join("Mixxx"),
        }],
        _ => vec![home.join(".mixxx"), home.join(".var/app/org.mixxx.Mixxx/.mixxx")],
    }
}

pub fn find_db() -> Option<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let local = std::env::var("LOCALAPPDATA").ok();
    candidates(OS, &home, local.as_deref())
        .into_iter()
        .map(|c| c.join("mixxxdb.sqlite"))
        .filter(|p| p.is_file())
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, p)| p)
}

pub struct MixxxKind;

impl MixxxKind {
    fn path(&self, path: Option<&str>) -> Option<PathBuf> {
        match path {
            Some(p) if !p.is_empty() => Some(PathBuf::from(p)),
            _ => find_db(),
        }
    }
}

impl Kind for MixxxKind {
    fn id(&self) -> &str {
        "mixxx"
    }
    fn name(&self) -> &str {
        "Mixxx"
    }
    fn sub(&self) -> &str {
        "Reads the Mixxx library and its hotcues"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "Mixxx library",
            extensions: &["sqlite"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
    fn setup_row(&self, path: Option<&str>) -> SetupRow {
        match self.path(path) {
            Some(found) if found.is_file() => SetupRow {
                status: "found".into(),
                path: home_short(&found),
                found: true,
            },
            _ => SetupRow {
                status: "not found".into(),
                path: "Mixxx isn't installed".into(),
                found: false,
            },
        }
    }
    fn files(&self, path: Option<&str>) -> Vec<PathBuf> {
        match self.path(path) {
            Some(db) => {
                let wal = db.with_file_name(format!("{}-wal", db.file_name().unwrap_or_default().to_string_lossy()));
                vec![db, wal]
            }
            None => vec![],
        }
    }
    fn open(&self, path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        let db = self.path(path).ok_or(OpenError::Missing)?;
        let mut reader = MixxxReader::open(&db)?;
        // A database that isn't Mixxx's fails here, not on the first playlist.
        reader.playlists().map_err(|e| OpenError::Unreadable(e.to_string()))?;
        Ok(Box::new(reader))
    }
    fn source(&self, _path: Option<&str>) -> String {
        "mixxxdb.sqlite".into()
    }
}

#[cfg(test)]
mod tests {
    //! The Mixxx reader on an invented mixxxdb.sqlite with the columns Mixxx 2.5 has (`res/schema.xml`).
    //! (test_mixxx.py)
    use super::*;

    const SCHEMA: &str = "
CREATE TABLE library (id INTEGER PRIMARY KEY, artist TEXT, title TEXT, duration FLOAT, bpm FLOAT,
                      samplerate INTEGER, mixxx_deleted INTEGER);
CREATE TABLE Playlists (id INTEGER PRIMARY KEY, name TEXT, position INTEGER, hidden INTEGER DEFAULT 0 NOT NULL,
                        date_created DATETIME, date_modified DATETIME);
CREATE TABLE PlaylistTracks (id INTEGER PRIMARY KEY, playlist_id INTEGER, track_id INTEGER, position INTEGER,
                             pl_datetime_added);
CREATE TABLE cues (id INTEGER PRIMARY KEY, track_id INTEGER NOT NULL, type INTEGER DEFAULT 0 NOT NULL,
                   position INTEGER DEFAULT -1 NOT NULL, length INTEGER DEFAULT 0 NOT NULL,
                   hotcue INTEGER DEFAULT -1 NOT NULL, label TEXT DEFAULT '' NOT NULL);
";
    const RATE: i64 = 44100;
    const S: i64 = 2 * RATE; // one second in Mixxx's stereo samples

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-mixxx-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn db(name: &str) -> String {
        let path = scratch(name).join("mixxxdb.sqlite");
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        let library = [
            (1, "Kalt & Weit", "Nebelbank", 400.5, 124.0, RATE),
            (2, "", "-----", 1.0, 0.0, RATE),
            (3, "Mira Sol", "Glass Room", 386.0, 0.0, 48000),
        ];
        for row in library {
            c.execute("INSERT INTO library VALUES (?, ?, ?, ?, ?, ?, 0)", row)
                .unwrap();
        }
        let playlists = [
            (1, "Auto DJ", 1, 1, "2026-09-01 10:00:00", "2026-09-01 10:00:00"),
            (2, "Warmup", 3, 0, "2026-09-01 10:00:00", "2026-09-01 10:00:00"),
            (3, "Hall, Dec 12", 2, 0, "2026-09-01 10:00:00", "2026-09-02 10:00:00"),
            (4, "2026-09-23", 4, 2, "2026-09-23 10:00:00", "2026-09-23 10:00:00"),
        ];
        for row in playlists {
            c.execute("INSERT INTO Playlists VALUES (?, ?, ?, ?, ?, ?)", row)
                .unwrap();
        }
        let entries = [
            (12, 3, 3, "2026-09-01 10:00:00"),
            (10, 1, 1, "2026-09-05 10:00:00"),
            (11, 2, 2, "2026-09-01 10:00:00"),
        ];
        for row in entries {
            c.execute("INSERT INTO PlaylistTracks VALUES (?, 3, ?, ?, ?)", row)
                .unwrap();
        }
        let cue_rows = [
            (1, 6, 4 * S, 28 * S, -1),       // intro 0:04–0:32
            (1, 7, 365 * S, 32 * S, -1),     // outro 6:05–6:37
            (1, 1, 200 * S, 0, 0),           // hot cue 1
            (1, 1, 210 * S, 0, 12),          // hot cue 13: beyond the 8 the decks show
            (1, 2, S, 0, -1),                // the main cue: no slot
            (1, 4, 300 * S, 8 * S, 1),       // a saved loop on hot cue 2
            (3, 6, 0, 0, -1),                // an intro with only its start set
            (3, 7, -1, 380 * 2 * 48000, -1), // an outro with only its end set
        ];
        for row in cue_rows {
            c.execute(
                "INSERT INTO cues (track_id, type, position, length, hotcue) VALUES (?, ?, ?, ?, ?)",
                row,
            )
            .unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn lists_visible_playlists_with_when_their_tracks_last_changed() {
        let found = MixxxKind.open(Some(&db("list"))).unwrap().playlists().unwrap();
        let summary: Vec<(&str, usize, i64)> = found.iter().map(|p| (p.name(), p.count, p.order)).collect();
        assert_eq!(summary, [("Hall, Dec 12", 3, 0), ("Warmup", 0, 1)]);
        // 2026-09-05 10:00 UTC: a track added after the playlist's own date
        assert_eq!(found[0].changed, Some(1788602400.0));
    }

    #[test]
    fn reads_tracks_in_order_with_intro_outro_and_hot_cues() {
        let tracks = MixxxKind.open(Some(&db("tracks"))).unwrap().tracks("3").unwrap();
        let titles: Vec<&str> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Nebelbank", "-----", "Glass Room"]);
        let (nebelbank, glass) = (&tracks[0], &tracks[2]);
        let about = (
            nebelbank.artist.as_str(),
            nebelbank.length,
            nebelbank.bpm,
            nebelbank.id.as_str(),
        );
        assert_eq!(about, ("Kalt & Weit", 400.5, 124.0, "1"));
        let cues: Vec<(&str, f64, bool)> = nebelbank
            .cues
            .iter()
            .map(|c| (c.name.as_str(), c.at, c.is_loop))
            .collect();
        assert_eq!(
            cues,
            [
                ("Intro start", 4.0, false),
                ("Intro end", 32.0, false),
                ("Hot cue 1", 200.0, false),
                ("Hot cue 2", 300.0, true),
                ("Outro start", 365.0, false),
                ("Outro end", 397.0, false),
            ]
        );
        let glass: Vec<(&str, f64)> = glass.cues.iter().map(|c| (c.name.as_str(), c.at)).collect();
        assert_eq!(glass, [("Intro start", 0.0), ("Outro end", 380.0)]);
    }

    #[test]
    fn a_database_that_isnt_mixxx_is_unreadable() {
        let dir = scratch("other");
        let other = dir.join("other.sqlite");
        rusqlite::Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE t (x)")
            .unwrap();
        assert!(matches!(MixxxKind.open(other.to_str()), Err(OpenError::Unreadable(_))));
        std::fs::write(dir.join("text.sqlite"), "not a database").unwrap();
        assert!(matches!(
            MixxxKind.open(dir.join("text.sqlite").to_str()),
            Err(OpenError::Unreadable(_))
        ));
        assert!(matches!(
            MixxxKind.open(dir.join("none.sqlite").to_str()),
            Err(OpenError::Missing)
        ));
    }

    #[test]
    fn looks_where_mixxx_keeps_its_library_on_each_os() {
        let home = Path::new("/home/dj");
        assert_eq!(
            candidates("win", home, Some("/local")),
            [Path::new("/local").join("Mixxx")]
        );
        assert_eq!(
            candidates("win", home, None),
            [home.join("AppData").join("Local").join("Mixxx")]
        );
        let mac = candidates("mac", home, None);
        assert!(mac.contains(&home.join("Library").join("Application Support").join("Mixxx")));
        assert!(mac.iter().any(|p| p.to_string_lossy().contains("org.mixxx.mixxx")));
        assert!(candidates("linux", home, None).contains(&home.join(".mixxx")));
    }

    #[test]
    fn reads_dates_as_python_s_fromisoformat_does() {
        assert_eq!(utc("2026-09-05 10:00:00"), Some(1788602400.0));
        assert_eq!(utc("2026-09-05T10:00:00.5"), Some(1788602400.5));
        assert_eq!(utc("2026-09-05 10:00"), Some(1788602400.0));
        assert_eq!(utc("2026-09-05"), Some(1788566400.0));
        assert_eq!(utc("2026-09-05 10:00:00+02:00"), Some(1788602400.0)); // the zone is dropped, as there
        for bad in ["", "yesterday", "2026-13-01", "2026-02-30 10:00", "2026-09-05 25:00"] {
            assert_eq!(utc(bad), None, "{bad}");
        }
    }
}
