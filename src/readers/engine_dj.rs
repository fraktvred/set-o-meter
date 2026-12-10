//! Engine DJ 2 and newer (Denon / Numark / Rane): reads Engine Library/Database2/m.db, read-only. (engine_dj.py)
//!
//! The format follows libdjinterop (github.com/xsco/libdjinterop), which reads and writes these databases: its schema
//! dumps for Engine DJ 2.0–5.0 and its blob codecs (`engine/v2/quick_cues_blob.cpp`, `track_data_blob.cpp`). The only
//! real m.db at hand was empty, so reading rows is checked against databases built on those schemas only. Untested on
//! a library Engine DJ itself filled.

use super::base::{
    checked, chosen, iso_utc, open_sqlite, sort_by_path, sort_cues, sql_number, sql_text, user_folder, with_wal, Cue,
    FileFilter, Key, Kind, OpenError, Playlist, ReadError, Reader, SetupRow, Track, OS,
};

/// `Track.key`, libdjinterop's `musical_key` (0–23, NULL none): round the circle of fifths from C major, each major
/// key followed by its relative minor (0 C, 1 Am, 2 G, 3 Em … 23 Dm), so a pair shares a Camelot number.
fn musical_key(value: i64) -> Option<Key> {
    if !(0..24).contains(&value) {
        return None;
    }
    Key::camelot((value / 2 + 7) % 12 + 1, value % 2 == 1)
}
use rusqlite::types::ValueRef;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const CUE_NAMES: &[&str] = super::serato::CUE_NAMES;
/// Information.schemaVersionMajor: 2 (Engine DJ 2.0–4.0) keeps a track's blobs on Track, 3 (4.3 and newer) moved them
/// into PerformanceData. Anything else is a format this reader doesn't know.
const SCHEMAS: [i64; 2] = [2, 3];

/// Engine's blobs are Qt's qCompress: the length unpacked, 4 bytes big-endian, then zlib. Empty means none.
fn uncompress(blob: &[u8]) -> std::io::Result<Vec<u8>> {
    if blob.len() < 4 || blob[..4] == [0, 0, 0, 0] {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(&blob[4..]).read_to_end(&mut out)?;
    Ok(out)
}

fn be_f64(data: &[u8], at: usize) -> Option<f64> {
    Some(f64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// trackData starts with the sample rate (a big-endian double), then the length in samples.
pub fn sample_rate(track_data: &[u8]) -> std::io::Result<f64> {
    Ok(be_f64(&uncompress(track_data)?, 0).unwrap_or(0.0))
}

/// quickCues: a big-endian int64 count, then per hot cue a label (1-byte length + bytes), its position in samples
/// (double, negative when the slot is empty) and an ARGB colour (4 bytes). The main cue follows; it isn't read.
/// None: a damaged blob.
pub fn quick_cues(blob: &[u8], rate: f64) -> Option<Vec<Cue>> {
    let data = uncompress(blob).ok()?;
    if data.len() < 8 || rate <= 0.0 {
        return Some(Vec::new());
    }
    let count = i64::from_be_bytes(data[..8].try_into().ok()?);
    let (mut at, mut cues) = (8, Vec::new());
    for n in 0..count.max(0) as usize {
        let label_length = *data.get(at)? as usize;
        let samples = be_f64(&data, at + 1 + label_length)?;
        at += 1 + label_length + 8 + 4;
        match CUE_NAMES.get(n) {
            Some(name) if samples >= 0.0 => cues.push(Cue::new(*name, samples / rate, false)),
            _ => {}
        }
    }
    Some(cues)
}

/// lastEditTime: libdjinterop writes "2026-09-23 12:22:19" in UTC; accept a Unix time too.
fn utc(value: ValueRef) -> Option<f64> {
    match value {
        ValueRef::Integer(i) => Some(i as f64),
        ValueRef::Real(f) => Some(f),
        ValueRef::Text(t) => std::str::from_utf8(t).ok().and_then(iso_utc),
        _ => None,
    }
}

/// Engine orders siblings as a linked list: each row names the id of the one after it (0 for the last). Rows the
/// chain doesn't reach (a broken or looping list) follow by id, so none are lost.
pub fn linked_order<T>(rows: Vec<T>, id: impl Fn(&T) -> i64, next: impl Fn(&T) -> Option<i64>) -> Vec<T> {
    let by_id: HashMap<i64, usize> = rows.iter().enumerate().map(|(i, r)| (id(r), i)).collect();
    let pointed_to: HashSet<Option<i64>> = rows.iter().map(&next).collect();
    let mut heads: Vec<usize> = (0..rows.len())
        .filter(|&i| !pointed_to.contains(&Some(id(&rows[i]))))
        .collect();
    heads.sort_by_key(|&i| id(&rows[i]));
    let (mut order, mut seen) = (Vec::new(), HashSet::new());
    for head in heads {
        let mut r = Some(head);
        while let Some(i) = r.filter(|&i| !seen.contains(&id(&rows[i]))) {
            seen.insert(id(&rows[i]));
            order.push(i);
            r = next(&rows[i]).and_then(|n| by_id.get(&n).copied());
        }
    }
    let mut rest: Vec<usize> = (0..rows.len()).filter(|&i| !seen.contains(&id(&rows[i]))).collect();
    rest.sort_by_key(|&i| id(&rows[i]));
    order.extend(rest);
    let mut slots: Vec<Option<T>> = rows.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

fn optional_int(row: &rusqlite::Row, column: &str) -> rusqlite::Result<Option<i64>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Integer(i) => Some(i),
        ValueRef::Real(f) if f.fract() == 0.0 => Some(f as i64),
        _ => None,
    })
}

fn blob(row: &rusqlite::Row, column: &str) -> rusqlite::Result<Vec<u8>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Blob(b) => b.to_vec(),
        _ => Vec::new(),
    })
}

struct ListRow {
    id: i64,
    title: String,
    parent: Option<i64>,
    next: Option<i64>,
    changed: Option<f64>,
}

pub struct EngineReader {
    db: rusqlite::Connection,
    uuid: Option<String>,
    /// The table holding trackData and quickCues, and its track id column.
    blobs: &'static str,
    blob_id: &'static str,
}

impl EngineReader {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let db = open_sqlite(path)?;
        let unreadable = |e: rusqlite::Error| OpenError::Unreadable(e.to_string());
        use rusqlite::types::Value;
        // The first row, or None for an empty table, as Python's fetchone.
        let mut stmt = db
            .prepare("SELECT uuid, schemaVersionMajor FROM Information")
            .map_err(unreadable)?;
        let info: Option<(Option<String>, Value)> = stmt
            .query_map([], |r| Ok((r.get("uuid")?, r.get("schemaVersionMajor")?)))
            .map_err(unreadable)?
            .next()
            .transpose()
            .map_err(unreadable)?;
        drop(stmt);
        let schema = info.as_ref().map(|(_, v)| v);
        // Python's `in (2, 3)`: an integer, or a real equal to one; never a text
        let known = match schema {
            Some(Value::Integer(v)) => SCHEMAS.contains(v),
            Some(Value::Real(v)) => SCHEMAS.iter().any(|s| *s as f64 == *v),
            _ => false,
        };
        if !known {
            let shown = match schema {
                None => "None".to_string(),
                Some(Value::Integer(v)) => v.to_string(),
                Some(other) => format!("{other:?}"),
            };
            return Err(OpenError::Unreadable(format!(
                "Engine DJ database schema {shown} isn't supported"
            )));
        }
        let has_performance_data: bool = db
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'PerformanceData'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map_err(unreadable)?
            > 0;
        let (blobs, blob_id) = if has_performance_data {
            ("PerformanceData", "trackId")
        } else {
            ("Track", "id")
        };
        Ok(EngineReader {
            db,
            uuid: info.and_then(|(uuid, _)| uuid),
            blobs,
            blob_id,
        })
    }

    /// A playlist's track ids in order. Only those of this database: an entry from another one (a drive's library
    /// merged in) names a track id that means a different track here.
    fn entries(&self, list_id: i64) -> Result<Vec<Option<i64>>, ReadError> {
        let mut stmt = self
            .db
            .prepare("SELECT id, trackId, nextEntityId, databaseUuid FROM PlaylistEntity WHERE listId = ?")?;
        // id, track id, next, database
        let rows: Vec<(i64, Option<i64>, Option<i64>, String)> = stmt
            .query_map([list_id], |r| {
                Ok((
                    r.get("id")?,
                    optional_int(r, "trackId")?,
                    optional_int(r, "nextEntityId")?,
                    sql_text(r, "databaseUuid")?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let own: Vec<_> = rows
            .into_iter()
            .filter(|r| r.3.is_empty() || Some(&r.3) == self.uuid.as_ref())
            .collect();
        Ok(linked_order(own, |r| r.0, |r| r.2).into_iter().map(|r| r.1).collect())
    }
}

impl Reader for EngineReader {
    fn software(&self) -> String {
        "Engine DJ".into()
    }

    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }

    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        let mut stmt = self
            .db
            .prepare("SELECT id, title, parentListId, nextListId, lastEditTime FROM Playlist")?;
        let rows: Vec<ListRow> = stmt
            .query_map([], |r| {
                Ok(ListRow {
                    id: r.get("id")?,
                    title: sql_text(r, "title")?,
                    parent: optional_int(r, "parentListId")?,
                    next: optional_int(r, "nextListId")?,
                    changed: utc(r.get_ref("lastEditTime")?),
                })
            })?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        let by_id: HashMap<i64, &ListRow> = rows.iter().map(|r| (r.id, r)).collect();
        let path = |r: &ListRow| {
            let (mut parts, mut seen, mut r) = (vec![r.title.clone()], HashSet::from([r.id]), r);
            while let Some(parent) = r.parent.and_then(|p| by_id.get(&p)).filter(|p| !seen.contains(&p.id)) {
                r = parent;
                seen.insert(r.id);
                parts.push(r.title.clone());
            }
            parts.reverse();
            parts
        };
        // The sidebar order: depth first, each list's children in their linked order. A list can hold tracks and
        // other lists at once, so every list is a playlist, folders included.
        let mut children: HashMap<i64, Vec<&ListRow>> = HashMap::new();
        for r in &rows {
            let parent = r.parent.filter(|p| by_id.contains_key(p)).unwrap_or(0);
            children.entry(parent).or_default().push(r);
        }
        let mut order: HashMap<i64, usize> = HashMap::new();
        fn walk(parent: i64, children: &HashMap<i64, Vec<&ListRow>>, order: &mut HashMap<i64, usize>) {
            let siblings = children.get(&parent).cloned().unwrap_or_default();
            for r in linked_order(siblings, |r| r.id, |r| r.next) {
                if !order.contains_key(&r.id) {
                    order.insert(r.id, order.len());
                    walk(r.id, children, order);
                }
            }
        }
        walk(0, &children, &mut order);
        let mut found = Vec::with_capacity(rows.len());
        for r in &rows {
            found.push(Playlist {
                id: r.id.to_string(),
                path: path(r),
                count: self.entries(r.id)?.len(),
                order: order.get(&r.id).copied().unwrap_or(rows.len()) as i64,
                changed: r.changed,
            });
        }
        sort_by_path(&mut found);
        Ok(found)
    }

    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let ids = self.entries(playlist_id.trim().parse()?)?;
        let marks = vec!["?"; ids.len()].join(",");
        let params = || rusqlite::params_from_iter(ids.iter());
        let mut stmt = self.db.prepare(&format!("SELECT * FROM Track WHERE id IN ({marks})"))?;
        let tracks: HashMap<i64, Track> = stmt
            .query_map(params(), |t| {
                let id: i64 = t.get("id")?;
                let title = match sql_text(t, "title")? {
                    title if title.is_empty() => sql_text(t, "filename")?,
                    title => title,
                };
                let bpm = match sql_number(t, "bpmAnalyzed")? {
                    0.0 => sql_number(t, "bpm")?,
                    bpm => bpm,
                };
                let track = Track {
                    title,
                    artist: sql_text(t, "artist")?,
                    length: sql_number(t, "length")?,
                    bpm,
                    cues: Vec::new(),
                    id: id.to_string(),
                    key: t.get::<_, Option<i64>>("key").ok().flatten().and_then(musical_key),
                };
                Ok((id, track))
            })?
            .collect::<Result<_, _>>()?;
        let (table, column) = (self.blobs, self.blob_id);
        let sql = format!("SELECT {column}, trackData, quickCues FROM {table} WHERE {column} IN ({marks})");
        let mut stmt = self.db.prepare(&sql)?;
        let blobs: HashMap<i64, (Vec<u8>, Vec<u8>)> = stmt
            .query_map(params(), |b| {
                Ok((b.get(column)?, (blob(b, "trackData")?, blob(b, "quickCues")?)))
            })?
            .collect::<Result<_, _>>()?;
        Ok(ids
            .iter()
            .filter_map(|i| i.and_then(|i| Some((i, tracks.get(&i)?))))
            .map(|(i, t)| {
                let cues = blobs.get(&i).map_or(Some(Vec::new()), |(data, cues)| {
                    sample_rate(data).ok().and_then(|rate| quick_cues(cues, rate))
                });
                // a damaged blob: the track plays as one without cues, with its timing note
                let mut cues = cues.unwrap_or_default();
                sort_cues(&mut cues);
                Track { cues, ..t.clone() }
            })
            .collect())
    }
}

pub fn default_db() -> PathBuf {
    user_folder("Music")
        .join("Engine Library")
        .join("Database2")
        .join("m.db")
}

pub struct EngineKind;

impl EngineKind {
    fn path(&self, path: Option<&str>) -> Option<PathBuf> {
        // Engine DJ Desktop has no Linux version, but a drive prepared for Engine hardware can still be chosen there.
        match chosen(path) {
            Some(p) => Some(p),
            None if OS == "linux" => None,
            None => Some(default_db()),
        }
    }
}

impl Kind for EngineKind {
    fn id(&self) -> &str {
        "engine"
    }
    fn name(&self) -> &str {
        "Engine DJ"
    }
    fn sub(&self) -> &str {
        "Reads the Engine library on this computer or a drive"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "Engine DJ library",
            extensions: &["db"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
    fn setup_row(&self, path: Option<&str>) -> SetupRow {
        match self.path(path) {
            Some(db) if db.is_file() => SetupRow::found(&db),
            _ => SetupRow::missing(
                "Engine DJ isn't installed",
                Some("Choose Engine Library/Database2/m.db on a drive"),
            ),
        }
    }
    fn files(&self, path: Option<&str>) -> Vec<PathBuf> {
        self.path(path).map(with_wal).unwrap_or_default()
    }
    fn open(&self, path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        let db = self.path(path).ok_or(OpenError::Missing)?;
        checked(EngineReader::open(&db)?)
    }
    fn source(&self, _path: Option<&str>) -> String {
        "m.db".into()
    }
}

#[cfg(test)]
mod tests {
    //! The Engine DJ reader on invented m.db files with the tables of both schemas: 2.x (Engine DJ 2.0–4.0, a track's
    //! blobs on Track) and 3.x (4.3 and newer, in PerformanceData). Blobs are encoded as libdjinterop encodes them.
    //! (test_engine_dj.py)
    use super::*;
    use std::io::Write;

    const UUID: &str = "6a1f0c2e-0000-4000-8000-000000000001";
    const TABLES: &str = "
CREATE TABLE Information (id INTEGER PRIMARY KEY, uuid TEXT, schemaVersionMajor INTEGER, schemaVersionMinor INTEGER);
CREATE TABLE Playlist (id INTEGER PRIMARY KEY, title TEXT, parentListId INTEGER, isPersisted BOOLEAN,
                       nextListId INTEGER, lastEditTime DATETIME, isExplicitlyExported BOOLEAN);
CREATE TABLE PlaylistEntity (id INTEGER PRIMARY KEY, listId INTEGER, trackId INTEGER, databaseUuid TEXT,
                             nextEntityId INTEGER, membershipReference INTEGER);
";
    const TRACK: &str =
        "id INTEGER PRIMARY KEY, length INTEGER, bpm INTEGER, bpmAnalyzed REAL, title TEXT, artist TEXT, filename TEXT, \
         key INTEGER";

    fn qcompress(raw: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(raw).unwrap();
        [(raw.len() as u32).to_be_bytes().to_vec(), z.finish().unwrap()].concat()
    }

    fn track_data(rate: f64) -> Vec<u8> {
        let mut raw = rate.to_be_bytes().to_vec();
        raw.extend(((rate * 300.0) as i64).to_be_bytes());
        raw.extend(0i32.to_be_bytes());
        for _ in 0..3 {
            raw.extend(0.5f64.to_be_bytes());
        }
        qcompress(&raw)
    }

    fn quick_cues_blob(seconds: &[Option<f64>], rate: f64) -> Vec<u8> {
        let mut raw = (seconds.len() as i64).to_be_bytes().to_vec();
        for (n, s) in seconds.iter().enumerate() {
            let label = if s.is_some() {
                format!("Cue {}", n + 1)
            } else {
                String::new()
            };
            raw.push(label.len() as u8);
            raw.extend(label.as_bytes());
            raw.extend(s.map_or(-1.0, |s| s * rate).to_be_bytes());
            raw.extend([0xff, 0x10, 0x20, 0x30]);
        }
        raw.extend(0.0f64.to_be_bytes());
        raw.push(0);
        raw.extend(0.0f64.to_be_bytes());
        qcompress(&raw)
    }

    fn build(name: &str, schema: i64) -> String {
        let dir = std::env::temp_dir().join(format!("set-o-meter-engine-{}-{name}-{schema}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(TABLES).unwrap();
        c.execute(
            "INSERT INTO Information VALUES (1, ?, ?, 0)",
            rusqlite::params![UUID, schema],
        )
        .unwrap();
        if schema == 2 {
            c.execute_batch(&format!("CREATE TABLE Track ({TRACK}, trackData BLOB, quickCues BLOB)"))
                .unwrap();
        } else {
            c.execute_batch(&format!("CREATE TABLE Track ({TRACK})")).unwrap();
            c.execute_batch(
                "CREATE TABLE PerformanceData (trackId INTEGER PRIMARY KEY, trackData BLOB, quickCues BLOB)",
            )
            .unwrap();
        }
        let n = None;
        type Row<'a> = (i64, &'a str, &'a str, i64, f64, Option<Vec<Option<f64>>>);
        let rows: [Row; 3] = [
            (
                1,
                "Nebelbank",
                "Kalt & Weit",
                401,
                44100.0,
                Some(vec![Some(4.0), Some(36.0), n, Some(397.0), n, n, n, Some(200.0)]),
            ),
            (2, "-----", "", 1, 0.0, None),
            (3, "Glass Room", "Mira Sol", 386, 48000.0, Some(vec![None; 8])),
        ];
        for (i, title, artist, length, rate, cues) in rows {
            let blobs = match &cues {
                Some(cues) => (track_data(rate), quick_cues_blob(cues, rate)),
                None => (vec![], vec![]),
            };
            let analysed = if i == 1 { Some(123.9) } else { None };
            let key = if i == 1 { Some(23) } else { None }; // D minor
            c.execute(
                "INSERT INTO Track (id, length, bpm, bpmAnalyzed, title, artist, key) VALUES (?, ?, 124, ?, ?, ?, ?)",
                rusqlite::params![i, length, analysed, title, artist, key],
            )
            .unwrap();
            if schema == 2 {
                c.execute(
                    "UPDATE Track SET trackData = ?, quickCues = ? WHERE id = ?",
                    rusqlite::params![blobs.0, blobs.1, i],
                )
                .unwrap();
            } else {
                c.execute(
                    "INSERT INTO PerformanceData VALUES (?, ?, ?)",
                    rusqlite::params![i, blobs.0, blobs.1],
                )
                .unwrap();
            }
        }
        // Sidebar: Sets (holding Friday), then Warmup; linked by nextListId, ids out of order on purpose.
        for row in [
            (5, "Warmup", 0, 0, "2026-09-01 10:00:00"),
            (7, "Sets", 0, 5, "2026-09-02 10:00:00"),
            (9, "Friday", 7, 0, "2026-09-03 10:00:00"),
        ] {
            c.execute("INSERT INTO Playlist VALUES (?, ?, ?, 1, ?, ?, 0)", row)
                .unwrap();
        }
        // Friday plays 3, then 2, then 1; entry 23 comes from another database (a drive) and names its own track 1.
        for row in [
            (20, 1, UUID, 0),
            (21, 3, UUID, 22),
            (22, 2, UUID, 20),
            (23, 1, "another-database", 0),
        ] {
            c.execute("INSERT INTO PlaylistEntity VALUES (?, 9, ?, ?, ?, 0)", row)
                .unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn lists_every_list_with_its_folder_path_and_sidebar_order() {
        for schema in [2, 3] {
            let found = EngineKind
                .open(Some(&build("list", schema)))
                .unwrap()
                .playlists()
                .unwrap();
            let summary: Vec<(String, Vec<String>, usize, i64)> = found
                .iter()
                .map(|p| (p.id.clone(), p.path.clone(), p.count, p.order))
                .collect();
            let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
            assert_eq!(
                summary,
                [
                    ("7".into(), s(&["Sets"]), 0, 0),
                    ("9".into(), s(&["Sets", "Friday"]), 3, 1),
                    ("5".into(), s(&["Warmup"]), 0, 2)
                ],
                "schema {schema}"
            );
            assert_eq!(found[1].changed, Some(1788429600.0)); // 2026-09-03 10:00 UTC
        }
    }

    #[test]
    fn reads_tracks_in_linked_order_with_hot_cues_in_seconds() {
        for schema in [2, 3] {
            let tracks = EngineKind
                .open(Some(&build("tracks", schema)))
                .unwrap()
                .tracks("9")
                .unwrap();
            let titles: Vec<&str> = tracks.iter().map(|t| t.title.as_str()).collect();
            assert_eq!(titles, ["Glass Room", "-----", "Nebelbank"], "schema {schema}");
            let (glass, end, nebelbank) = (&tracks[0], &tracks[1], &tracks[2]);
            let about = (
                nebelbank.artist.as_str(),
                nebelbank.length,
                nebelbank.bpm,
                nebelbank.id.as_str(),
            );
            assert_eq!(about, ("Kalt & Weit", 401.0, 123.9, "1"));
            assert_eq!(
                (nebelbank.key.map(|k| k.to_string()), glass.key),
                (Some("7A".into()), None)
            );
            let cues: Vec<(&str, f64)> = nebelbank.cues.iter().map(|c| (c.name.as_str(), c.at)).collect();
            assert_eq!(
                cues,
                [
                    ("Hot cue 1", 4.0),
                    ("Hot cue 2", 36.0),
                    ("Hot cue 8", 200.0),
                    ("Hot cue 4", 397.0)
                ]
            );
            // no analysed BPM: the tag's
            assert!(glass.cues.is_empty() && end.cues.is_empty() && glass.bpm == 124.0);
        }
    }

    #[test]
    fn keys_follow_libdjinterops_musical_key() {
        let names = [
            "C", "Am", "G", "Em", "D", "Bm", "A", "F#m", "E", "Dbm", "B", "Abm", "F#", "Ebm", "Db", "Bbm", "Ab", "Fm",
            "Eb", "Cm", "Bb", "Gm", "F", "Dm",
        ];
        for (value, name) in names.iter().enumerate() {
            assert_eq!(musical_key(value as i64), Key::parse(name), "{value}");
        }
        assert_eq!((musical_key(-1), musical_key(24)), (None, None));
    }

    #[test]
    fn a_damaged_cue_blob_plays_as_no_cues() {
        let path = build("damaged", 2);
        let c = rusqlite::Connection::open(&path).unwrap();
        // eight cues announced, the first cut off in its position
        let truncated = [8i64.to_be_bytes().as_slice(), b"\x05Drop"].concat();
        c.execute("UPDATE Track SET quickCues = ? WHERE id = 1", [qcompress(&truncated)])
            .unwrap();
        assert!(EngineKind.open(Some(&path)).unwrap().tracks("9").unwrap()[2]
            .cues
            .is_empty());
    }

    #[test]
    fn an_unknown_schema_is_unreadable() {
        let path = build("schema", 2);
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("UPDATE Information SET schemaVersionMajor = 9", [])
            .unwrap();
        assert!(matches!(EngineKind.open(Some(&path)), Err(OpenError::Unreadable(_))));
    }

    #[test]
    fn linked_order_survives_a_loop() {
        let rows = vec![(1, Some(2)), (2, Some(1)), (3, Some(0))];
        let ids: Vec<i64> = linked_order(rows, |r| r.0, |r| r.1).into_iter().map(|r| r.0).collect();
        assert_eq!(ids, [3, 1, 2]);
    }
}
