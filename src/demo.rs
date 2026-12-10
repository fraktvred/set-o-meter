//! An invented library for the preview, screenshots and `set-o-meter --demo`. Every artist, title and number is made
//! up (the same demo tracks as the design mock-up). (demo.py)

use crate::readers::base::{Cue, Key, Kind, OpenError, Playlist, ReadError, Reader, Track};
use crate::readers::rekordbox;

/// Hot cues A–D; None for one means that cue is missing.
type Cues = [Option<f64>; 4];

/// artist, title, length in seconds, hot cues A–D (None: no cues), whether C is a loop.
type Row = (&'static str, &'static str, f64, Option<Cues>, bool);

const fn cues(a: f64, b: f64, c: f64, d: f64) -> Option<Cues> {
    Some([Some(a), Some(b), Some(c), Some(d)])
}

const SET: [Row; 12] = [
    ("Kalt & Weit", "Nebelbank", 401.0, cues(4.0, 36.0, 365.0, 397.0), false),
    ("Mira Sol", "Glass Room", 386.0, cues(0.0, 32.0, 350.0, 382.0), false),
    (
        "Ferro Lume",
        "Underpass (Dub)",
        422.0,
        cues(8.0, 40.0, 384.0, 416.0),
        false,
    ),
    (
        "Haldenfeld",
        "Pulse Garden",
        359.0,
        cues(0.0, 24.0, 327.0, 355.0),
        false,
    ),
    (
        "Junna Vey & Ostkreuz Ensemble",
        "Static Bloom",
        395.0,
        cues(2.0, 34.0, 359.0, 391.0),
        false,
    ),
    ("Tessel", "Moth Light", 344.0, None, false),
    (
        "Rhea Kant",
        "Ferngas",
        410.0,
        Some([Some(0.0), Some(32.0), Some(372.0), None]),
        false,
    ),
    ("Osk", "Low Orbit", 377.0, cues(6.0, 38.0, 341.0, 373.0), false),
    ("Mira Sol", "Second Glass", 368.0, cues(0.0, 28.0, 336.0, 364.0), false),
    ("Bruch", "Iron Tide", 433.0, cues(4.0, 36.0, 397.0, 429.0), false),
    ("Lumen Archiv", "Driftwerk", 391.0, cues(0.0, 32.0, 355.0, 387.0), false),
    (
        "Kalt & Weit",
        "Last Ferry Home",
        420.0,
        cues(0.0, 32.0, 390.0, 420.0),
        false,
    ),
];
const SPARE: [Row; 12] = [
    ("Haldenfeld", "Spare Room", 362.0, cues(0.0, 24.0, 330.0, 358.0), false),
    ("Osk", "Exit Song", 340.0, cues(0.0, 30.0, 310.0, 340.0), false),
    ("Bruch", "Coda", 318.0, cues(0.0, 28.0, 290.0, 318.0), false),
    ("Pia Lenz", "Hallway Echo", 384.0, cues(0.0, 32.0, 352.0, 384.0), false),
    ("Ferro Lume", "Night Bus", 402.0, cues(4.0, 36.0, 366.0, 398.0), false),
    ("Tessel", "Paper Lanterns", 371.0, cues(0.0, 28.0, 339.0, 367.0), false),
    ("Rhea Kant", "Kältezone", 415.0, cues(0.0, 32.0, 379.0, 411.0), false),
    ("Osk", "Polar Drift", 366.0, cues(2.0, 30.0, 334.0, 364.0), false),
    ("Lumen Archiv", "Spool", 388.0, cues(0.0, 32.0, 352.0, 384.0), false),
    ("Mira Sol", "Third Glass", 359.0, cues(0.0, 28.0, 327.0, 355.0), false),
    (
        "Kalt & Weit",
        "Morning Ferry",
        412.0,
        cues(0.0, 32.0, 380.0, 412.0),
        false,
    ),
    ("Bruch", "Rust Choir", 427.0, cues(4.0, 36.0, 391.0, 423.0), false),
];
const END: Row = ("", "-----", 0.0, None, false);
/// One of each timing note.
const ODD: [Row; 3] = [
    (
        "Ferro Lume",
        "Underpass (Dub)",
        422.0,
        cues(8.0, 40.0, 300.0, 250.0),
        false,
    ),
    ("Osk", "Low Orbit", 377.0, cues(6.0, 38.0, 341.0, 373.0), true),
    ("Bruch", "Iron Tide (stream)", 0.0, None, false),
];

/// id, folder, name, days before a fixed day it last changed (so "Recently changed" reads differently from the name
/// order), in sidebar order.
const PLAYLISTS: [(&str, &str, &str, i64); 6] = [
    ("1", "Sets", "Hörsaal, Dec 12", 1),
    ("2", "Sets", "Hörsaal warmup, Oct 3", 9),
    ("3", "Sets", "Kantine b2b, Nov 28", 4),
    ("4", "Sets", "Odd cues", 30),
    ("5", "Sets", "Ends before it starts", 21),
    ("6", "Crates", "Warmup, slow", 0),
];

fn rows(playlist_id: &str) -> Vec<Row> {
    let parts: Vec<&[Row]> = match playlist_id {
        "1" => vec![&SET, &[END], &SPARE],
        "2" => vec![&SPARE[..6], &[END], &SET[..5]],
        "3" => vec![&SPARE[3..], &SET[..7]],
        "4" => vec![&SET[..2], &ODD, &SET[7..], &[END], &SPARE[..4], &[END], &SPARE[4..]],
        "5" => vec![&[END], &SET[..3], &SPARE],
        "6" => vec![&SPARE, &SET],
        _ => vec![],
    };
    parts.concat()
}

fn track((artist, title, length, marks, loop_c): Row) -> Track {
    let cues = marks
        .unwrap_or([None; 4])
        .iter()
        .zip("ABCD".chars())
        .filter_map(|(at, letter)| at.map(|at| Cue::new(format!("Hot cue {letter}"), at, letter == 'C' && loop_c)))
        .collect();
    Track {
        title: title.into(),
        artist: artist.into(),
        length,
        bpm: 124.0, // one tempo: the golden replay's bar-length answers were made with it
        cues,
        id: format!("{artist}/{title}"),
        key: Key::parse(demo_key(title)),
    }
}

/// Keys that walk the Camelot wheel, with one stretch, one clash and one track not analysed, so the tracklist shows
/// every jump colour.
fn demo_key(title: &str) -> &'static str {
    match title {
        "Nebelbank" | "Glass Room" | "Morning Ferry" => "Am",
        "Underpass (Dub)" | "Spare Room" => "Em",
        "Pulse Garden" | "Exit Song" => "G",
        "Static Bloom" | "Coda" => "A",
        "Moth Light" | "Hallway Echo" => "F#m",
        "Ferngas" | "Night Bus" => "Fm",
        "Low Orbit" | "Paper Lanterns" | "Rust Choir" => "Cm",
        "Second Glass" | "Kältezone" => "Gm",
        "Iron Tide" | "Polar Drift" => "Dm",
        "Driftwerk" | "Spool" => "Am",
        "Third Glass" => "C",
        _ => "", // Last Ferry Home: not analysed
    }
}

pub struct DemoReader;

impl Reader for DemoReader {
    fn software(&self) -> String {
        "rekordbox 7".into()
    }
    fn cue_names(&self) -> &'static [&'static str] {
        rekordbox::CUE_NAMES
    }
    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        Ok(PLAYLISTS
            .iter()
            .enumerate()
            .map(|(order, &(id, folder, name, days))| Playlist {
                id: id.into(),
                path: vec![folder.into(), name.into()],
                count: rows(id).len(),
                order: order as i64,
                changed: Some((1_764_000_000 - days * 86_400) as f64),
            })
            .collect())
    }
    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        Ok(rows(playlist_id).into_iter().map(track).collect())
    }
}

/// Never listed in Setup and never watched: `--demo`, the preview and the tests choose it directly.
pub struct DemoKind;

impl DemoKind {
    pub const ID: &'static str = "demo";
}

impl Kind for DemoKind {
    fn id(&self) -> &str {
        Self::ID
    }
    fn name(&self) -> &str {
        "Demo library"
    }
    fn sub(&self) -> &str {
        "An invented library"
    }
    fn ready(&self) -> bool {
        true
    }
    fn cue_names(&self) -> &'static [&'static str] {
        rekordbox::CUE_NAMES
    }
    fn open(&self, _path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        Ok(Box::new(DemoReader))
    }
}
