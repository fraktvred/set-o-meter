//! Spike S2: open master.db with rbox, read-only, and print what the Python reader would count. Counts only.
//!
//!     cargo run --release [-- <master.db>]
use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use diesel::{QueryableByName, RunQueryDsl};
use rbox::db::{ConnectionOptions, OpenMode};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(QueryableByName)]
struct PlaylistRow {
    #[diesel(sql_type = Nullable<Integer>)]
    attribute: Option<i32>,
    #[diesel(sql_type = BigInt)]
    songs: i64,
}

#[derive(QueryableByName)]
struct CueKind {
    #[diesel(sql_type = Nullable<Integer>)]
    kind: Option<i32>,
    #[diesel(sql_type = BigInt)]
    n: i64,
    #[diesel(sql_type = BigInt)]
    loops: i64,
}

#[derive(QueryableByName)]
struct Version {
    #[diesel(sql_type = Text)]
    v: String,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    std::fs::metadata(path).ok().map(|m| (m.modified().unwrap(), m.len()))
}

fn stamps(db: &Path) -> Vec<Option<(SystemTime, u64)>> {
    ["", "-wal", "-shm"]
        .iter()
        .map(|s| stamp(&PathBuf::from(format!("{}{s}", db.display()))))
        .collect()
}

fn main() {
    let programs = rbox::core::locate::find_programs().unwrap_or_default();
    let major = programs
        .iter()
        .filter_map(|p| p.version.first().copied())
        .find(|m| *m == 7 || *m == 6);
    println!(
        "software: {}",
        major.map_or("not found".into(), |m| format!("rekordbox {m}"))
    );

    let db = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| rbox::core::locate::master_db_path().unwrap());
    if std::env::var_os("SPIKE_CLOSE_COPY").is_some() {
        // Only ever on a copy: a read-write open and close checkpoints the copy and removes its -wal and -shm, the state
        // rekordbox leaves when it quits.
        assert!(
            !db.starts_with(std::env::var("HOME").unwrap() + "/Library"),
            "never the real library"
        );
        drop(rbox::masterdb::establish_connection(&db, &ConnectionOptions::default()).expect("open copy"));
        println!(
            "copy closed: -wal {}, -shm {}",
            stamps(&db)[1].is_some(),
            stamps(&db)[2].is_some()
        );
    }
    let before = stamps(&db);
    let options = ConnectionOptions {
        open_mode: OpenMode::ReadOnly,
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let mut conn = rbox::masterdb::establish_connection(&db, &options).expect("open");
    let lists: Vec<PlaylistRow> = diesel::sql_query(
        "SELECT p.Attribute AS attribute, (SELECT count(*) FROM djmdSongPlaylist s WHERE s.PlaylistID = p.ID) AS songs
         FROM djmdPlaylist p",
    )
    .load(&mut conn)
    .unwrap();
    let cues: Vec<CueKind> = diesel::sql_query(
        "SELECT Kind AS kind, count(*) AS n, sum(ifnull(OutMsec, -1) > 0) AS loops FROM djmdCue
         WHERE rb_local_deleted = 0 GROUP BY Kind ORDER BY Kind",
    )
    .load(&mut conn)
    .unwrap();
    let sqlite: Vec<Version> = diesel::sql_query("SELECT sqlite_version() AS v")
        .load(&mut conn)
        .unwrap();
    drop(conn);
    let elapsed = started.elapsed();
    let after = stamps(&db);

    let playlists = lists.iter().filter(|p| p.attribute != Some(1)).count();
    let smart = lists.iter().filter(|p| p.attribute == Some(4)).count();
    let entries: i64 = lists.iter().filter(|p| p.attribute == Some(0)).map(|p| p.songs).sum();
    println!("playlists: {playlists} (smart {smart}), entries in plain playlists: {entries}");
    for c in &cues {
        println!("cue kind {:?}: {} ({} loops)", c.kind, c.n, c.loops);
    }
    println!("read in {elapsed:?}; sqlite through rbox {}", sqlite[0].v);
    let names = ["master.db", "master.db-wal", "master.db-shm"];
    for ((name, b), a) in names.iter().zip(&before).zip(&after) {
        println!("{name}: {}", if b == a { "unchanged" } else { "CHANGED" });
    }

    let mem = rusqlite::Connection::open_in_memory().unwrap();
    let cipher: Option<String> = mem.query_row("PRAGMA cipher_version", [], |r| r.get(0)).ok();
    let version: String = mem.query_row("SELECT sqlite_version()", [], |r| r.get(0)).unwrap();
    println!("rusqlite: sqlite {version}, sqlcipher {cipher:?}");
}
