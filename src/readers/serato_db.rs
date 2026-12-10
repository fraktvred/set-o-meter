//! Serato DJ 4 and 5: the library is master.sqlite (read-only), no longer the _Serato_ folder's files. (serato_db.py)
//!
//! Serato 4 moved its library into SQLite: `master.sqlite` in Serato's application data folder is what its sidebar
//! shows, the crates of connected drives included. It ignores `Subcrates/*.crate`, so a crate made in Serato 4 may
//! never reach those files; `database V2` is still written on quit. Hot cues stay in the audio files' tags.
//!
//! Tables read: `container` (crates: `type` 0 a space's root, 1 a crate, 2 a smart crate; `parent_id`, `list_order`),
//! `space` (only "Serato Library"; "Prepare" is the prepare list), `location_container` and `container_asset` (a
//! crate's tracks, by `list_order`), `asset` (`name`, `artist`, `bpm`, `length_ms`, `portable_id`, `location_id`), and
//! `connection` (each drive's database, which places its files). Written from the schema of a real Serato 5.1
//! master.sqlite (crateCraft's `tests/data/serato510/master.schema.sql`) and how crateCraft and serato-crates-sync
//! read it. **Untested on a library Serato filled.**

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use rusqlite::types::ValueRef;

use super::audio_length::audio_length;
use super::base::{
    open_sqlite, sort_by_path, sql_number, sql_text, Key, OpenError, Playlist, ReadError, Reader, Track, OS,
};
use super::serato::{file_cues, CUE_NAMES};

const LIBRARY_SPACE: &str = "Serato Library";
/// container.type; smart crates (2) hold rules and aren't listed.
const ROOT: i64 = 0;
const CRATE: i64 = 1;
const TABLES: [&str; 5] = ["asset", "container", "container_asset", "location_container", "space"];

pub fn master_db() -> Option<PathBuf> {
    match OS {
        "mac" => dirs::home_dir().map(|h| h.join("Library/Application Support/Serato/Library/master.sqlite")),
        "win" => std::env::var_os("LOCALAPPDATA")
            .filter(|l| !l.is_empty())
            .map(|l| PathBuf::from(l).join("Serato").join("Library").join("master.sqlite")),
        _ => None, // Serato has no Linux version
    }
}

/// Python's `urllib.parse.unquote`: %XX sequences decoded as UTF-8 with errors replaced; a bad sequence stays as is.
fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match hex.filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) {
            Some(h) if bytes[i] == b'%' => {
                out.push(u8::from_str_radix(h, 16).expect("hex digits"));
                i += 3;
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path of a URI, as Python's `urlparse(uri).path`: after the scheme and any "//host", before "?" or "#", and
/// without the last segment's ";params".
fn uri_path(uri: &str) -> &str {
    let rest = &uri[uri.find(':').map_or(0, |i| i + 1)..];
    let rest = rest.split(['#', '?']).next().unwrap_or("");
    let rest = match rest.strip_prefix("//") {
        Some(after) => &after[after.find('/').unwrap_or(after.len())..],
        None => rest,
    };
    let last = rest.rfind('/').map_or(0, |i| i + 1);
    match rest[last..].find(';') {
        Some(i) => &rest[..last + i],
        None => rest,
    }
}

/// A drive's root from its database's location (`connection.database_uri`, a file URI): the folder that holds its
/// _Serato_ folder. None when the database isn't in one, as for the computer's own drive.
pub fn drive_root(database_uri: &str) -> Option<PathBuf> {
    let mut path = if database_uri.starts_with("file:") {
        unquote(uri_path(database_uri))
    } else {
        database_uri.to_string()
    };
    let b = path.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[2] == b':' {
        path.remove(0); // "/C:/…" from a Windows file URI
    }
    // Python's PurePath(path).parts drops "." parts; Rust keeps only a leading one.
    let parts: Vec<Component> = Path::new(&path)
        .components()
        .filter(|c| *c != Component::CurDir)
        .collect();
    let at = parts.iter().position(|c| c.as_os_str() == "_Serato_")?;
    let root: PathBuf = parts[..at].iter().collect();
    Some(if root.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        root
    })
}

/// An integer column, or None for NULL or anything else.
fn int(row: &rusqlite::Row, column: &str) -> rusqlite::Result<Option<i64>> {
    Ok(match row.get_ref(column)? {
        ValueRef::Integer(i) => Some(i),
        _ => None,
    })
}

/// `asset.key`, text in mixed notations, read first; else `asset.key_value`: 0–11 Camelot 1A–12A, 12–23 1B–12B,
/// -1 none (from crateCraft's and curfew.vip's readings of Serato 5, not from Serato). Either column may be missing
/// from an older schema, which is no key.
fn asset_key(r: &rusqlite::Row) -> Option<Key> {
    let text = sql_text(r, "key").ok().as_deref().and_then(Key::parse);
    let value = || int(r, "key_value").ok().flatten().filter(|v| (0..24).contains(v));
    text.or_else(|| value().and_then(|v| Key::camelot(v % 12 + 1, v < 12)))
}

/// A container row as the crate walk needs it.
struct Container {
    id: i64,
    name: String,
    kind: Option<i64>,
    list_order: f64,
}

pub struct SeratoDbReader {
    db: rusqlite::Connection,
    /// Each location's drive root; None for the computer's own drive.
    roots: HashMap<i64, Option<PathBuf>>,
}

impl SeratoDbReader {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let db = open_sqlite(path)?;
        let unreadable = |e: rusqlite::Error| OpenError::Unreadable(e.to_string());
        let tables: HashSet<String> = db
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(unreadable)?;
        let missing: BTreeSet<&str> = TABLES.into_iter().filter(|t| !tables.contains(*t)).collect();
        if !missing.is_empty() {
            let names: Vec<&str> = missing.into_iter().collect();
            return Err(OpenError::Unreadable(format!(
                "not a Serato library: no {}",
                names.join(", ")
            )));
        }
        let mut roots = HashMap::new();
        if tables.contains("connection") {
            let rows: Vec<(Option<i64>, String)> = db
                .prepare("SELECT location_id, database_uri FROM connection")
                .and_then(|mut s| {
                    s.query_map([], |r| Ok((int(r, "location_id")?, sql_text(r, "database_uri")?)))?
                        .collect()
                })
                .map_err(unreadable)?;
            for (location, uri) in rows {
                if let Some(location) = location {
                    roots.insert(location, drive_root(&uri));
                }
            }
        }
        Ok(SeratoDbReader { db, roots })
    }

    /// Every crate as (container id, path), in sidebar order: depth first, each level by list_order. Only top-level
    /// containers are picked by space: whether a subcrate carries its space_id too isn't known.
    fn crates(&self) -> rusqlite::Result<Vec<(i64, Vec<String>)>> {
        let library: HashSet<i64> = self
            .db
            .prepare(
                "SELECT c.id FROM container c JOIN space s ON s.id = c.space_id \
                 WHERE s.name = ? AND ifnull(c.parent_id, 0) = 0",
            )?
            .query_map([LIBRARY_SPACE], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut children: HashMap<Option<i64>, Vec<Container>> = HashMap::new();
        let mut stmt = self
            .db
            .prepare("SELECT id, parent_id, name, type, list_order FROM container")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            // a top-level container's parent is NULL, or 0 in some writers' rows
            let parent = int(r, "parent_id")?.filter(|&p| p != 0);
            let row = Container {
                id: r.get("id")?,
                name: sql_text(r, "name")?,
                kind: int(r, "type")?,
                list_order: sql_number(r, "list_order")?,
            };
            if parent.is_some() || library.contains(&row.id) {
                children.entry(parent).or_default().push(row);
            }
        }
        for level in children.values_mut() {
            level.sort_by(|a, b| a.list_order.total_cmp(&b.list_order).then(a.id.cmp(&b.id)));
        }
        let mut found = Vec::new();
        walk(&children, None, &[], &mut HashSet::new(), &mut found);
        Ok(found)
    }
}

/// `children`: each level sorted by list_order, then id.
fn walk(
    children: &HashMap<Option<i64>, Vec<Container>>,
    parent: Option<i64>,
    path: &[String],
    seen: &mut HashSet<i64>,
    found: &mut Vec<(i64, Vec<String>)>,
) {
    for row in children.get(&parent).into_iter().flatten() {
        if seen.contains(&row.id) {
            continue; // a loop in a damaged database
        }
        let mut own = path.to_vec();
        if row.kind != Some(ROOT) {
            own.push(row.name.clone());
        }
        if row.kind == Some(CRATE) {
            found.push((row.id, own.clone()));
        }
        seen.insert(row.id);
        walk(children, Some(row.id), &own, seen, found);
        seen.remove(&row.id);
    }
}

impl Reader for SeratoDbReader {
    fn software(&self) -> String {
        "Serato DJ".into()
    }

    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }

    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        // A date of 0 or none counts as no date, as Python's filter(None, …).
        let date = |r: &rusqlite::Row, column: &str| -> rusqlite::Result<Option<f64>> {
            Ok(Some(sql_number(r, column)?).filter(|&d| d != 0.0))
        };
        let stats: HashMap<Option<i64>, (usize, Option<f64>)> = self
            .db
            .prepare(
                "SELECT lc.container_id, count(*) AS n, max(ca.time_added) AS added FROM container_asset ca \
                 JOIN location_container lc ON lc.id = ca.location_container_id GROUP BY lc.container_id",
            )?
            .query_map([], |r| {
                Ok((
                    int(r, "container_id")?,
                    (r.get::<_, i64>("n")? as usize, date(r, "added")?),
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let created: HashMap<i64, Option<f64>> = self
            .db
            .prepare("SELECT id, time_added FROM container")?
            .query_map([], |r| Ok((r.get("id")?, date(r, "time_added")?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut found = Vec::new();
        for (order, (cid, path)) in self.crates()?.into_iter().enumerate() {
            let (n, added) = stats.get(&Some(cid)).copied().unwrap_or((0, None));
            let changed = [added, created.get(&cid).copied().flatten()]
                .into_iter()
                .flatten()
                .reduce(f64::max);
            // The id is the path joined as Serato 3's crate files name it, so lines saved there carry over.
            found.push(Playlist {
                id: path.join("%%"),
                path,
                count: n,
                order: order as i64,
                changed,
            });
        }
        sort_by_path(&mut found);
        Ok(found)
    }

    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let cid = self
            .crates()?
            .into_iter()
            .find(|(_, path)| path.join("%%") == playlist_id)
            .ok_or("no such crate")?
            .0;
        let mut stmt = self.db.prepare(
            "SELECT a.* FROM container_asset ca \
             JOIN location_container lc ON lc.id = ca.location_container_id \
             JOIN asset a ON a.id = ca.asset_id \
             WHERE lc.container_id = ? ORDER BY ca.list_order, ca.id",
        )?;
        let mut rows = stmt.query([cid])?;
        let mut tracks = Vec::new();
        while let Some(r) = rows.next()? {
            tracks.push(self.track(r)?);
        }
        Ok(tracks)
    }
}

impl SeratoDbReader {
    /// Paths are stored without their drive: from the drive's root on a connected drive, from / (or C:\) on the
    /// computer's own drive.
    fn file(&self, portable_id: &str, location_id: Option<i64>) -> PathBuf {
        let path = portable_id.replace('\\', "/");
        if path.starts_with('/') || path.get(1..2) == Some(":") {
            return PathBuf::from(path);
        }
        let root = location_id
            .and_then(|l| self.roots.get(&l).cloned().flatten())
            .unwrap_or_else(|| {
                let home = dirs::home_dir().unwrap_or_default();
                home.ancestors().last().unwrap_or(&home).to_path_buf()
            });
        root.join(path)
    }

    fn track(&self, r: &rusqlite::Row) -> rusqlite::Result<Track> {
        let portable_id = sql_text(r, "portable_id")?;
        let file = self.file(&portable_id, int(r, "location_id")?);
        let (ms, sec) = (sql_number(r, "length_ms")?, sql_number(r, "length_sec")?);
        let length = if ms != 0.0 {
            ms / 1000.0
        } else if sec != 0.0 {
            sec
        } else {
            audio_length(&file)
        };
        let title = match sql_text(r, "name")? {
            name if name.is_empty() => Path::new(&portable_id.replace('\\', "/"))
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            name => name,
        };
        Ok(Track {
            title,
            artist: sql_text(r, "artist")?,
            length,
            bpm: sql_number(r, "bpm")?,
            cues: file_cues(&file),
            // the path, as Serato 3's reader names tracks
            id: if portable_id.is_empty() {
                sql_text(r, "id")?
            } else {
                portable_id
            },
            key: asset_key(r),
        })
    }
}

#[cfg(test)]
mod tests {
    //! The Serato 4/5 reader on an invented master.sqlite: the tables and columns it reads, as Serato 5.1 names them.
    //! (test_serato_db.py)
    use super::*;
    use crate::readers::base::Kind;
    use crate::readers::serato::SeratoKind;

    /// A FLAC file's STREAMINFO alone: enough for its length.
    fn flac(rate: u64, samples: u64) -> Vec<u8> {
        let mut out = b"fLaC\x80".to_vec();
        out.extend(&34u32.to_be_bytes()[1..]);
        out.extend([0; 10]);
        out.extend(((rate << 44) | (1 << 41) | (15 << 36) | samples).to_be_bytes());
        out.extend([0; 16]);
        out
    }

    const SCHEMA: &str = "
CREATE TABLE space (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE container (id INTEGER PRIMARY KEY, parent_id INTEGER, name TEXT NOT NULL, type INTEGER DEFAULT 1,
    list_order INTEGER NOT NULL, space_id INTEGER, time_added INTEGER NOT NULL DEFAULT 0);
CREATE TABLE location_container (id INTEGER PRIMARY KEY, container_id INTEGER NOT NULL, location_id INTEGER NOT NULL);
CREATE TABLE container_asset (id INTEGER PRIMARY KEY, asset_id INTEGER NOT NULL,
    location_container_id INTEGER NOT NULL, list_order INTEGER NOT NULL, time_added INTEGER NOT NULL DEFAULT 0);
CREATE TABLE asset (id INTEGER PRIMARY KEY, location_id INTEGER NOT NULL, portable_id TEXT NOT NULL DEFAULT '',
    artist TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '', bpm REAL, length_sec INTEGER, length_ms INTEGER,
    key TEXT NOT NULL DEFAULT '', key_value INTEGER NOT NULL DEFAULT -1);
CREATE TABLE connection (location_id INTEGER PRIMARY KEY NOT NULL, database_uri TEXT NOT NULL);
";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-serato-db-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// id, parent_id, name, type, list_order, space_id, time_added
    type ContainerRow = (i64, Option<i64>, &'static str, i64, i64, Option<i64>, i64);
    /// id, location_id, portable_id, artist, name, bpm, length_sec, length_ms
    type AssetRow = (
        i64,
        i64,
        &'static str,
        &'static str,
        &'static str,
        Option<f64>,
        Option<i64>,
        Option<i64>,
    );

    fn master(name: &str) -> String {
        use rusqlite::params;
        let root = scratch(name);
        let stick = root.join("BOOTH USB");
        std::fs::create_dir_all(stick.join("Tracks")).unwrap();
        // no length in the database: read the file
        std::fs::write(stick.join("Tracks/kiln.flac"), flac(44100, 44100 * 300)).unwrap();
        let path = root.join("master.sqlite");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        for (id, space) in [(1, "Serato Library"), (2, "Prepare")] {
            db.execute("INSERT INTO space VALUES (?, ?)", params![id, space])
                .unwrap();
        }
        let containers: [ContainerRow; 7] = [
            (1, None, "root", 0, 0, Some(1), 0),
            (2, Some(1), "Warmup", 1, 1, Some(1), 100),
            (3, Some(1), "Sets", 1, 0, Some(1), 100),
            (4, Some(3), "Hall, Dec 12", 1, 0, None, 100), // a subcrate may not name its space
            (5, Some(1), "New this week", 2, 2, Some(1), 100), // a smart crate: rules, not tracks
            (6, None, "prepare", 0, 0, Some(2), 0),
            (7, Some(6), "Prepare", 1, 0, Some(2), 100),
        ];
        for c in containers {
            db.execute(
                "INSERT INTO container (id, parent_id, name, type, list_order, space_id, time_added) \
                 VALUES (?,?,?,?,?,?,?)",
                params![c.0, c.1, c.2, c.3, c.4, c.5, c.6],
            )
            .unwrap();
        }
        for (id, container, location) in [(1, 4, 3), (2, 4, 9), (3, 7, 3)] {
            db.execute(
                "INSERT INTO location_container VALUES (?, ?, ?)",
                params![id, container, location],
            )
            .unwrap();
        }
        let assets: [AssetRow; 3] = [
            (
                1,
                3,
                "Users/dj/Music/nebelbank.mp3",
                "Kalt & Weit",
                "Nebelbank",
                Some(124.0),
                Some(401),
                Some(401_500),
            ),
            (2, 3, "Users/dj/Music/end.mp3", "", "-----", None, None, None),
            (3, 9, "Tracks/kiln.flac", "Mira Sol", "Kiln", Some(122.5), None, None),
        ];
        for a in assets {
            db.execute(
                "INSERT INTO asset (id, location_id, portable_id, artist, name, bpm, length_sec, length_ms) \
                 VALUES (?,?,?,?,?,?,?,?)",
                params![a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7],
            )
            .unwrap();
        }
        // Nebelbank's key as text, Kiln's only as a number (16 is 5B)
        db.execute_batch("UPDATE asset SET key = 'Ebm' WHERE id = 1; UPDATE asset SET key_value = 16 WHERE id = 3;")
            .unwrap();
        // One crate holds tracks from two locations: the computer's drive and the stick.
        for (asset, lc, order, added) in [(3, 2, 0, 500), (2, 1, 2, 300), (1, 1, 1, 300), (1, 3, 0, 900)] {
            db.execute(
                "INSERT INTO container_asset (asset_id, location_container_id, list_order, time_added) \
                 VALUES (?,?,?,?)",
                params![asset, lc, order, added],
            )
            .unwrap();
        }
        // as Python's Path.as_uri(): file:///C:/… on Windows
        let stick_path = stick
            .join("_Serato_/Library/location.sqlite")
            .to_string_lossy()
            .replace('\\', "/");
        let stick_uri = format!(
            "file://{}{}",
            if stick_path.starts_with('/') { "" } else { "/" },
            stick_path.replace(' ', "%20")
        );
        for (location, uri) in [
            (
                3,
                "file:///Users/dj/Library/Application%20Support/Serato/Library/root.sqlite".to_string(),
            ),
            (9, stick_uri),
        ] {
            db.execute("INSERT INTO connection VALUES (?, ?)", params![location, uri])
                .unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn lists_library_crates_with_their_path_in_sidebar_order() {
        let path = master("crates");
        let found = SeratoKind.open(Some(&path)).unwrap().playlists().unwrap();
        let got: Vec<_> = found
            .iter()
            .map(|p| (p.id.as_str(), p.path.join("/"), p.count, p.order, p.changed))
            .collect();
        assert_eq!(
            got,
            [
                ("Sets", "Sets".to_string(), 0, 0, Some(100.0)),
                ("Sets%%Hall, Dec 12", "Sets/Hall, Dec 12".to_string(), 3, 1, Some(500.0)),
                ("Warmup", "Warmup".to_string(), 0, 2, Some(100.0)),
            ]
        );
    }

    #[test]
    fn reads_tracks_in_crate_order_with_lengths_and_drive_paths() {
        let path = master("tracks");
        let tracks = SeratoKind
            .open(Some(&path))
            .unwrap()
            .tracks("Sets%%Hall, Dec 12")
            .unwrap();
        let got: Vec<_> = tracks
            .iter()
            .map(|t| (t.title.as_str(), t.artist.as_str(), t.length, t.bpm, t.id.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("Kiln", "Mira Sol", 300.0, 122.5, "Tracks/kiln.flac"), // length from the file on the stick
                ("Nebelbank", "Kalt & Weit", 401.5, 124.0, "Users/dj/Music/nebelbank.mp3"),
                ("-----", "", 0.0, 0.0, "Users/dj/Music/end.mp3"),
            ]
        );
        let keys: Vec<_> = tracks.iter().map(|t| t.key.map(|k| k.to_string())).collect();
        assert_eq!(keys, [Some("5B".into()), Some("2A".into()), None]);
    }

    #[test]
    fn master_sqlite_is_the_watched_and_named_file() {
        let path = master("files");
        let names: Vec<_> = SeratoKind
            .files(Some(&path))
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["master.sqlite", "master.sqlite-wal"]);
        assert_eq!(SeratoKind.source(Some(&path)), "master.sqlite");
    }

    #[test]
    fn a_database_that_is_not_seratos_is_unreadable() {
        let other = scratch("other").join("other.sqlite");
        rusqlite::Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE t (x)")
            .unwrap();
        let opened = SeratoKind.open(Some(&other.to_string_lossy()));
        assert!(matches!(opened, Err(OpenError::Unreadable(_))));
    }

    #[test]
    fn drive_root_from_a_file_uri() {
        assert_eq!(
            drive_root("file:///Volumes/BOOTH%20USB/_Serato_/Library/location.sqlite"),
            Some(PathBuf::from("/Volumes/BOOTH USB"))
        );
        assert_eq!(
            drive_root("file:///Users/dj/Library/Application%20Support/Serato/Library/root.sqlite"),
            None
        );
    }
}
