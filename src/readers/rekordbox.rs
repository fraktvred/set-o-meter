//! rekordbox 6 and 7, read from master.db where rekordbox keeps it, or from a master.db the user points to.
//! (rekordbox.py)
//!
//! rbox finds the library and unlocks it with the key it carries; this module only runs SQL on the connection it
//! gives, the queries pyrekordbox's ORM ran for the Python app. Opened read-only (`?mode=ro`, `query_only`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{Duration, Local, TimeZone};
use diesel::sql_types::{BigInt, Double, Nullable, Text};
use diesel::{QueryableByName, RunQueryDsl};

use super::base::{
    checked, chosen, iso_datetime, sort_by_path, sort_cues, with_wal, Cue, FileFilter, Key, Kind, OpenError, Playlist,
    ReadError, Reader, SetupRow, Track, OS,
};
use super::rekordbox_smart::{local_to_utc, where_clause};

/// `djmdCue.Kind` → hot cue letter. Kind 0 is a memory cue (not addressable by name, so not read); 4 never appears.
/// Checked against a rekordbox 7 library and its XML export, where POSITION_MARK Num 0–7 are A–H.
const KIND_TO_LETTER: [(i64, &str); 8] = [
    (1, "A"),
    (2, "B"),
    (3, "C"),
    (5, "D"),
    (6, "E"),
    (7, "F"),
    (8, "G"),
    (9, "H"),
];
pub const CUE_NAMES: &[&str] = &[
    "Hot cue A",
    "Hot cue B",
    "Hot cue C",
    "Hot cue D",
    "Hot cue E",
    "Hot cue F",
    "Hot cue G",
    "Hot cue H",
];
/// djmdPlaylist.Attribute; 0 is a plain playlist.
const FOLDER: i64 = 1;
const SMART: i64 = 4;

/// A rekordbox date ("2026-09-23 12:22:19.274 +00:00") as the Python app got it: pyrekordbox's `string_to_datetime`
/// (Python's `fromisoformat`, else the first 23 characters plus the zone after them, as local time without a zone),
/// then `.timestamp()` of that naive local time: whole seconds plus microseconds / 10⁶, as CPython adds them. Python's
/// round trip through local time is kept: in the hour clocks go back it reads an hour early, and so does this.
pub fn rekordbox_date(value: &str) -> Option<f64> {
    let normalized = match value.strip_suffix('Z') {
        Some(rest) => format!("{rest}+00:00"),
        None => value.to_string(),
    };
    let parsed = iso_datetime(&normalized).or_else(|| {
        if py_strip(value).chars().count() > 23 {
            let date: String = value.chars().take(23).collect();
            let zone: String = value.chars().skip(23).take(7).collect();
            let zone = match py_strip(&zone) {
                "Z" => "+00:00".to_string(),
                zone => zone.to_string(),
            };
            // pyrekordbox asserts the zone looks like ^[+-]?\d{1,2}:\d{2}; fromisoformat then needs +HH:MM anyway.
            iso_datetime(&format!("{}{zone}", py_strip(&date)))
        } else {
            iso_datetime(py_strip(value))
        }
    })?;
    let (secs, micros, offset) = parsed;
    let naive = chrono::DateTime::from_timestamp(secs, 0)?.naive_utc();
    let utc = match offset {
        Some(offset) => naive - Duration::seconds(offset),
        None => local_to_utc(naive), // no zone: Python's astimezone() takes it as local time
    };
    // .astimezone() to local, the zone dropped, then .timestamp() reads that naive time as local again.
    let local = Local.from_utc_datetime(&utc).naive_local();
    Some(local_to_utc(local).and_utc().timestamp() as f64 + micros as f64 / 1e6)
}

fn py_strip(text: &str) -> &str {
    crate::engine::py_strip(text)
}

#[derive(QueryableByName)]
struct PlaylistRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    seq: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    attribute: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    parent_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    smart_list: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    updated_at: Option<String>,
}

#[derive(QueryableByName)]
struct SongRow {
    #[diesel(sql_type = Nullable<Text>)]
    playlist_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    updated_at: Option<String>,
}

#[derive(QueryableByName)]
struct EntryRow {
    #[diesel(sql_type = Nullable<Text>)]
    content_id: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    track_no: Option<i64>,
}

#[derive(QueryableByName)]
struct ContentRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Nullable<Text>)]
    title: Option<String>,
    #[diesel(sql_type = Nullable<Double>)]
    length: Option<f64>,
    #[diesel(sql_type = Nullable<Double>)]
    bpm: Option<f64>,
    #[diesel(sql_type = Nullable<Text>)]
    artist: Option<String>,
    /// `djmdKey.ScaleName`, e.g. "Am" or "F#m".
    #[diesel(sql_type = Nullable<Text>)]
    scale: Option<String>,
}

#[derive(QueryableByName)]
struct CueRow {
    #[diesel(sql_type = Nullable<Text>)]
    content_id: Option<String>,
    #[diesel(sql_type = BigInt)]
    kind: i64,
    #[diesel(sql_type = Double)]
    in_msec: f64,
    #[diesel(sql_type = Nullable<BigInt>)]
    out_msec: Option<i64>,
}

#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type = BigInt)]
    n: i64,
}

/// A smart list's WHERE clause, or "1" when it selects every track.
fn smart_filter(xml: Option<&str>) -> Result<String, ReadError> {
    Ok(where_clause(xml.unwrap_or_default())?.unwrap_or_else(|| "1".into()))
}

pub struct RekordboxReader {
    conn: rbox::db::DbConn,
    software: String,
}

impl RekordboxReader {
    /// `key`: None for rekordbox's own (rbox supplies it); tests pass the one they made their database with.
    pub fn open(path: &Path, software: &str, key: Option<String>) -> Result<Self, ReadError> {
        let options = rbox::db::ConnectionOptions {
            open_mode: rbox::db::OpenMode::ReadOnly,
            key,
            ..Default::default()
        };
        let conn = rbox::masterdb::establish_connection(path, &options)?;
        Ok(RekordboxReader {
            conn,
            software: software.to_string(),
        })
    }
}

impl Reader for RekordboxReader {
    fn software(&self) -> String {
        self.software.clone()
    }

    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }

    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        let nodes: Vec<PlaylistRow> = diesel::sql_query(
            "SELECT ID AS id, Seq AS seq, Name AS name, Attribute AS attribute, ParentID AS parent_id, \
             SmartList AS smart_list, updated_at FROM djmdPlaylist",
        )
        .load(&mut self.conn)?;
        let songs: Vec<SongRow> =
            diesel::sql_query("SELECT PlaylistID AS playlist_id, updated_at FROM djmdSongPlaylist")
                .load(&mut self.conn)?;
        let by_id: HashMap<&str, &PlaylistRow> = nodes.iter().map(|p| (p.id.as_str(), p)).collect();
        let mut songs_of: HashMap<&str, Vec<&SongRow>> = HashMap::new();
        for song in &songs {
            if let Some(playlist) = &song.playlist_id {
                songs_of.entry(playlist.as_str()).or_default().push(song);
            }
        }
        fn parent_of<'a>(p: &'a PlaylistRow, by_id: &HashMap<&str, &PlaylistRow>) -> Option<&'a str> {
            p.parent_id.as_deref().filter(|id| by_id.contains_key(id))
        }

        let path = |p: &PlaylistRow| {
            let mut parts = vec![p.name.clone().unwrap_or_default()];
            let mut at = p;
            let mut seen = vec![p.id.as_str()];
            while let Some(up) = parent_of(at, &by_id).and_then(|id| by_id.get(id)) {
                if seen.contains(&up.id.as_str()) {
                    break; // a loop in a damaged database, where Python would hang
                }
                seen.push(up.id.as_str());
                parts.push(up.name.clone().unwrap_or_default());
                at = up;
            }
            parts.reverse();
            parts
        };

        // The sidebar order: depth first, each folder's children by Seq.
        let mut children: HashMap<Option<&str>, Vec<&PlaylistRow>> = HashMap::new();
        for p in &nodes {
            children.entry(parent_of(p, &by_id)).or_default().push(p);
        }
        for level in children.values_mut() {
            level.sort_by_key(|p| p.seq.unwrap_or(0));
        }
        let mut order: HashMap<&str, i64> = HashMap::new();
        let mut stack: Vec<&PlaylistRow> = children.get(&None).into_iter().flatten().rev().copied().collect();
        while let Some(p) = stack.pop() {
            if order.contains_key(p.id.as_str()) {
                continue;
            }
            order.insert(p.id.as_str(), order.len() as i64);
            stack.extend(children.get(&Some(p.id.as_str())).into_iter().flatten().rev());
        }

        let mut found = Vec::new();
        for p in nodes.iter().filter(|p| p.attribute != Some(FOLDER)) {
            let own = songs_of.get(p.id.as_str()).map_or(&[][..], Vec::as_slice);
            let count = if p.attribute == Some(SMART) {
                let sql = format!(
                    "SELECT count(*) AS n FROM djmdContent WHERE {}",
                    smart_filter(p.smart_list.as_deref())?
                );
                diesel::sql_query(sql).get_result::<Count>(&mut self.conn)?.n as usize
            } else {
                own.len()
            };
            // Adding or reordering tracks stamps the song rows, not always the playlist row: take the newest.
            // shortcut: a removed track leaves no row behind, so a removal alone may not count as a change.
            let mut changed = f64::NEG_INFINITY;
            for date in std::iter::once(&p.updated_at).chain(own.iter().map(|s| &s.updated_at)) {
                // Python's max() over a missing date raised; so does this.
                let date = date
                    .as_deref()
                    .and_then(rekordbox_date)
                    .ok_or("a playlist without a valid date")?;
                changed = changed.max(date);
            }
            found.push(Playlist {
                id: p.id.clone(),
                path: path(p),
                count,
                // A playlist whose parent chain loops is never reached from the top, where Python raised.
                order: *order.get(p.id.as_str()).ok_or("a playlist outside the sidebar")?,
                changed: Some(changed),
            });
        }
        sort_by_path(&mut found);
        Ok(found)
    }

    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let playlist: PlaylistRow = diesel::sql_query(
            "SELECT ID AS id, Seq AS seq, Name AS name, Attribute AS attribute, ParentID AS parent_id, \
             SmartList AS smart_list, updated_at FROM djmdPlaylist WHERE ID = ?",
        )
        .bind::<Text, _>(playlist_id)
        .get_result(&mut self.conn)?;
        let details = "SELECT djmdContent.ID AS id, djmdContent.Title AS title, djmdContent.Length AS length, \
                       djmdContent.BPM AS bpm, \
                       (SELECT Name FROM djmdArtist WHERE djmdArtist.ID = djmdContent.ArtistID) AS artist, \
                       (SELECT ScaleName FROM djmdKey WHERE djmdKey.ID = djmdContent.KeyID) AS scale \
                       FROM djmdContent";
        // The ids the cue query looks up, as a subquery.
        let (contents, ids): (Vec<ContentRow>, String) = if playlist.attribute == Some(SMART) {
            // Untested: no smart playlist was at hand. Python's order was SQLite's own for this query, and so is this.
            let filter = smart_filter(playlist.smart_list.as_deref())?;
            let rows = diesel::sql_query(format!("{details} WHERE {filter}")).load(&mut self.conn)?;
            (rows, format!("SELECT djmdContent.ID FROM djmdContent WHERE {filter}"))
        } else {
            // Python sorted the playlist's song rows (in table order) by TrackNo, a stable sort, then took each one's track.
            let mut entries: Vec<EntryRow> = diesel::sql_query(
                "SELECT ContentID AS content_id, TrackNo AS track_no FROM djmdSongPlaylist WHERE PlaylistID = ? \
                 ORDER BY rowid",
            )
            .bind::<Text, _>(playlist_id)
            .load(&mut self.conn)?;
            entries.sort_by_key(|e| e.track_no);
            let rows: Vec<ContentRow> = diesel::sql_query(format!(
                "{details} WHERE djmdContent.ID IN (SELECT ContentID FROM djmdSongPlaylist WHERE PlaylistID = ?)"
            ))
            .bind::<Text, _>(playlist_id)
            .load(&mut self.conn)?;
            let mut by_id: HashMap<String, ContentRow> = rows.into_iter().map(|r| (r.id.clone(), r)).collect();
            let mut ordered = Vec::new();
            for entry in &entries {
                let id = entry.content_id.as_deref().unwrap_or_default();
                // A song row whose track is gone: Python failed on it (None has no ID).
                let row = by_id.get(id).ok_or("a playlist entry without its track")?;
                ordered.push(ContentRow {
                    id: row.id.clone(),
                    title: row.title.clone(),
                    length: row.length,
                    bpm: row.bpm,
                    artist: row.artist.clone(),
                    scale: row.scale.clone(),
                });
            }
            by_id.clear();
            let ids = "SELECT ContentID FROM djmdSongPlaylist WHERE PlaylistID = ?".to_string();
            (ordered, ids)
        };

        let kinds: Vec<String> = KIND_TO_LETTER.iter().map(|(k, _)| k.to_string()).collect();
        let cue_sql = format!(
            "SELECT ContentID AS content_id, Kind AS kind, InMsec AS in_msec, OutMsec AS out_msec FROM djmdCue \
             WHERE ContentID IN ({ids}) AND rb_local_deleted = 0 AND Kind IN ({})",
            kinds.join(", ")
        );
        let cue_rows: Vec<CueRow> = if playlist.attribute == Some(SMART) {
            diesel::sql_query(cue_sql).load(&mut self.conn)?
        } else {
            diesel::sql_query(cue_sql)
                .bind::<Text, _>(playlist_id)
                .load(&mut self.conn)?
        };
        let mut cues: HashMap<String, Vec<Cue>> = HashMap::new();
        for r in cue_rows {
            let letter = KIND_TO_LETTER
                .iter()
                .find(|(k, _)| *k == r.kind)
                .map(|(_, l)| *l)
                .expect("filtered");
            let is_loop = r.out_msec.filter(|&o| o != 0).unwrap_or(-1) > 0; // OutMsec is -1 on a plain cue
            let cue = Cue::new(format!("Hot cue {letter}"), r.in_msec / 1000.0, is_loop);
            cues.entry(r.content_id.unwrap_or_default()).or_default().push(cue);
        }
        Ok(contents
            .into_iter()
            .map(|c| {
                let mut own = cues.get(&c.id).cloned().unwrap_or_default();
                sort_cues(&mut own);
                Track {
                    title: c.title.unwrap_or_default(),
                    artist: c.artist.unwrap_or_default(),
                    length: c.length.unwrap_or(0.0),
                    bpm: c.bpm.unwrap_or(0.0) / 100.0, // stored as BPM × 100
                    cues: own,
                    id: c.id,
                    key: c.scale.as_deref().and_then(Key::parse),
                }
            })
            .collect())
    }
}

/// master.db of the newest rekordbox installed, and that rekordbox's name. pyrekordbox read the database path from
/// rekordbox's own settings per installed version (7 first, then 6); rbox reads the same settings, and names the
/// version by the newest installed program of major 7 or 6.
fn find_db() -> Option<(PathBuf, String)> {
    if OS == "linux" {
        return None;
    }
    let path = rbox::core::locate::master_db_path().ok()?;
    let programs = rbox::core::locate::find_programs().ok()?;
    let major = programs
        .iter()
        .filter_map(|p| p.version.first().copied())
        .find(|m| *m == 7 || *m == 6)?;
    path.is_file().then(|| (path, format!("rekordbox {major}")))
}

pub struct RekordboxKind;

impl Kind for RekordboxKind {
    fn id(&self) -> &str {
        "rekordbox"
    }
    fn name(&self) -> &str {
        "rekordbox 6 or 7"
    }
    fn sub(&self) -> &str {
        "Reads the library directly"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "rekordbox database",
            extensions: &["db"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
    /// Setup shows the installed rekordbox's database even when the user chose another file, as 1.x did.
    fn setup_row(&self, _path: Option<&str>) -> SetupRow {
        match find_db() {
            Some((path, _)) => SetupRow::found(&path),
            None => SetupRow::missing(
                "rekordbox 6 or 7 isn't installed",
                Some("Use an XML export from rekordbox 6 or 7"),
            ),
        }
    }
    fn files(&self, path: Option<&str>) -> Vec<PathBuf> {
        chosen(path)
            .or_else(|| find_db().map(|(db, _)| db))
            .map(with_wal)
            .unwrap_or_default()
    }
    fn open(&self, path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        let (db, software) = match chosen(path) {
            Some(db) => (db, "rekordbox".to_string()),
            None => find_db().ok_or(OpenError::Missing)?,
        };
        if !db.is_file() {
            return Err(OpenError::Missing);
        }
        let reader = RekordboxReader::open(&db, &software, None).map_err(|e| OpenError::Unreadable(e.to_string()))?;
        checked(reader) // decrypting happens lazily: the check makes it fail here
    }
    fn source(&self, path: Option<&str>) -> String {
        match chosen(path) {
            Some(p) => p
                .file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned()),
            None => "master.db".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    //! The reader on an invented master.db, encrypted with an invented key and opened through rbox as rekordbox's own
    //! is. Only the tables and columns the reader asks for exist.
    use super::*;

    const KEY: &str = "an invented key for tests";
    const SCHEMA: &str = "
CREATE TABLE djmdPlaylist (ID VARCHAR(255) PRIMARY KEY, Seq INTEGER, Name VARCHAR(255), Attribute INTEGER,
    ParentID VARCHAR(255), SmartList TEXT, updated_at TEXT);
CREATE TABLE djmdSongPlaylist (ID VARCHAR(255) PRIMARY KEY, PlaylistID VARCHAR(255), ContentID VARCHAR(255),
    TrackNo INTEGER, updated_at TEXT);
CREATE TABLE djmdContent (ID VARCHAR(255) PRIMARY KEY, Title VARCHAR(255), ArtistID VARCHAR(255), Length INTEGER,
    BPM INTEGER, KeyID VARCHAR(255));
CREATE TABLE djmdArtist (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255));
CREATE TABLE djmdKey (ID VARCHAR(255) PRIMARY KEY, ScaleName VARCHAR(255));
CREATE TABLE djmdCue (ID VARCHAR(255) PRIMARY KEY, ContentID VARCHAR(255), Kind INTEGER, InMsec INTEGER,
    OutMsec INTEGER, rb_local_deleted INTEGER);
";
    const SMART: &str = r#"<NODE Id="-12345" LogicalOperator="1" AutomaticUpdate="0"><CONDITION PropertyName="bpm" Operator="3" ValueUnit="" ValueLeft="12500" ValueRight=""/></NODE>"#;

    fn master(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-rekordbox-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("master.db");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.pragma_update(None, "key", KEY).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let date = "2026-09-23 12:22:19.274 +00:00";
        let later = "2026-10-01 08:00:00.500 +02:00";
        db.execute_batch(&format!(
            "INSERT INTO djmdPlaylist VALUES
               ('10', 1, 'Gigs', 1, 'root', NULL, '{date}'),
               ('11', 0, 'Warmup', 0, 'root', NULL, '{date}'),
               ('12', 2, 'Friday', 0, '10', NULL, '{date}'),
               ('13', 1, 'Fast', 4, 'root', '{SMART}', '{date}');
             INSERT INTO djmdArtist VALUES ('1', 'Kalt & Weit'), ('2', 'Mira Sol');
             INSERT INTO djmdKey VALUES ('1', 'Am'), ('2', 'F#m');
             INSERT INTO djmdContent VALUES
               ('101', 'Nebelbank', '1', 401, 12400, '1'),
               ('102', 'Glass Room', '2', 300, 12800, '2'),
               ('103', '-----', NULL, 0, 0, NULL),
               ('104', 'Kiln', '9', NULL, NULL, '7');
             INSERT INTO djmdSongPlaylist VALUES
               ('s1', '12', '102', 2, '{date}'),
               ('s2', '12', '103', 3, '{later}'),
               ('s3', '12', '101', 1, '{date}'),
               ('s4', '11', '104', 1, '{date}');
             INSERT INTO djmdCue VALUES
               ('c1', '101', 2, 36000, -1, 0),
               ('c2', '101', 1, 4000, -1, 0),
               ('c3', '101', 0, 1000, -1, 0),
               ('c4', '101', 5, 397000, 405000, 0),
               ('c5', '101', 3, 200000, -1, 1),
               ('c6', '102', 9, 1500, 0, 0);"
        ))
        .unwrap();
        path
    }

    fn open(path: &Path) -> RekordboxReader {
        RekordboxReader::open(path, "rekordbox 7", Some(KEY.into())).unwrap()
    }

    #[test]
    fn lists_playlists_with_folders_dates_and_smart_counts() {
        let path = master("playlists");
        let found = open(&path).playlists().unwrap();
        let got: Vec<_> = found
            .iter()
            .map(|p| (p.id.as_str(), p.path.join("/"), p.count, p.order))
            .collect();
        // Sidebar order: depth first by Seq (Warmup 0, Gigs 1 with Friday inside, Fast 1 after Gigs by table order).
        assert_eq!(
            got,
            [
                ("13", "Fast".into(), 1, 3),
                ("12", "Gigs/Friday".into(), 3, 2),
                ("11", "Warmup".into(), 1, 0)
            ]
        );
        // The newest of the playlist row and its song rows.
        assert_eq!(found[1].changed, rekordbox_date("2026-10-01 08:00:00.500 +02:00"));
        assert_eq!(found[2].changed, Some(1_790_166_139.274));
    }

    #[test]
    fn reads_tracks_in_track_number_order_with_hot_cues_and_loops() {
        let path = master("tracks");
        let mut reader = open(&path);
        let tracks = reader.tracks("12").unwrap();
        let got: Vec<_> = tracks
            .iter()
            .map(|t| (t.id.as_str(), t.title.as_str(), t.artist.as_str(), t.length, t.bpm))
            .collect();
        assert_eq!(
            got,
            [
                ("101", "Nebelbank", "Kalt & Weit", 401.0, 124.0),
                ("102", "Glass Room", "Mira Sol", 300.0, 128.0),
                ("103", "-----", "", 0.0, 0.0),
            ]
        );
        // Memory cues (kind 0) and deleted cues are left out; OutMsec > 0 is a loop, 0 and -1 aren't.
        let cues: Vec<_> = tracks[0]
            .cues
            .iter()
            .map(|c| (c.name.as_str(), c.at, c.is_loop))
            .collect();
        assert_eq!(
            cues,
            [
                ("Hot cue A", 4.0, false),
                ("Hot cue B", 36.0, false),
                ("Hot cue D", 397.0, true)
            ]
        );
        assert_eq!(tracks[1].cues, [Cue::new("Hot cue H", 1.5, false)]);
        let keys: Vec<_> = tracks.iter().map(|t| t.key.map(|k| k.to_string())).collect();
        assert_eq!(keys, [Some("8A".into()), Some("11A".into()), None]);
        // A track whose artist and key rows are gone, and no length or BPM.
        let kiln = &reader.tracks("11").unwrap()[0];
        assert_eq!(
            (kiln.artist.as_str(), kiln.length, kiln.bpm, kiln.key),
            ("", 0.0, 0.0, None)
        );
        // The smart playlist: BPM above 12500 as stored (pyrekordbox compared the stored BPM × 100).
        let fast: Vec<_> = reader.tracks("13").unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(fast, ["102"]);
    }

    #[test]
    fn a_wrong_key_or_a_missing_file_does_not_open() {
        let path = master("key");
        assert!(RekordboxReader::open(&path, "rekordbox", Some("not the key".into()))
            .and_then(|mut r| r.playlists())
            .is_err());
        let gone = path.with_file_name("gone.db");
        assert_eq!(
            RekordboxKind.open(Some(&gone.to_string_lossy())).err(),
            Some(OpenError::Missing)
        );
    }

    #[test]
    fn dates_read_as_pyrekordbox_read_them() {
        // rekordbox's own form, which fromisoformat refuses: the first 23 characters plus the zone after them.
        assert_eq!(
            rekordbox_date("2026-09-23 12:22:19.274 +00:00"),
            Some(1_790_166_139.274)
        );
        assert_eq!(
            rekordbox_date("2026-09-23 14:22:19.274 +02:00"),
            Some(1_790_166_139.274)
        );
        assert_eq!(rekordbox_date("2026-09-23T12:22:19Z"), Some(1_790_166_139.0));
        assert_eq!(rekordbox_date("not a date"), None);
    }

    #[test]
    fn the_kind_names_its_files() {
        let files = RekordboxKind.files(Some("/x/master.db"));
        assert_eq!(files, [Path::new("/x/master.db"), Path::new("/x/master.db-wal")]);
        assert_eq!(RekordboxKind.source(Some("/x/master.db")), "master.db");
        assert_eq!(RekordboxKind.source(None), "master.db");
    }
}
