//! The engine's formatting against the Python app's own answers (tests/golden/engine.json, made by make_golden.py):
//! half-second rounding, `%g`, case folding, the tracklist's alignment, the playlist sort key.

use serde_json::Value;
use set_o_meter::engine::{self, Settings};
use set_o_meter::readers::base::{sort_by_path, Playlist, Track};

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/engine.json")).unwrap()
}

fn cases<'a>(golden: &'a Value, name: &str) -> &'a serde_json::Map<String, Value> {
    golden[name].as_object().unwrap()
}

#[test]
fn fmt_matches() {
    for (seconds, want) in cases(&golden(), "fmt") {
        assert_eq!(
            engine::fmt(seconds.parse().unwrap()),
            want.as_str().unwrap(),
            "{seconds}"
        );
    }
}

#[test]
fn fallback_wording_matches() {
    let track = Track {
        title: "x".into(),
        length: 344.0,
        ..Track::default()
    };
    for (fade, want) in cases(&golden(), "fallbackWhy") {
        let s = Settings {
            fallback_fade: fade.parse().unwrap(),
            ..Settings::default()
        };
        assert_eq!(engine::resolve(&track, &s).why, want.as_str().unwrap(), "{fade}");
    }
}

#[test]
fn format_artist_matches() {
    for (name, want) in cases(&golden(), "formatArtist") {
        assert_eq!(engine::format_artist(name), want.as_str().unwrap(), "{name:?}");
    }
}

#[test]
fn tracklist_matches() {
    let rows: Vec<_> = (0..12)
        .map(|i| {
            let t = Track {
                title: format!("Track {i}"),
                artist: "Osk".into(),
                length: 400.0,
                bpm: 120.0,
                ..Track::default()
            };
            engine::resolve(&t, &Settings::default())
        })
        .collect();
    let golden = golden();
    let want = cases(&golden, "tracklist");
    assert_eq!(
        engine::tracklist(&engine::time_set(&rows), true),
        want["numbered"].as_str().unwrap()
    );
    assert_eq!(
        engine::tracklist(&engine::time_set(&rows[..3]), false),
        want["plain"].as_str().unwrap()
    );
    assert_eq!(
        engine::tracklist(&engine::time_set(&[]), false),
        want["empty"].as_str().unwrap()
    );
}

#[test]
fn is_set_end_matches() {
    for (title, want) in cases(&golden(), "isSetEnd") {
        assert_eq!(engine::is_set_end(title), want.as_bool().unwrap(), "{title:?}");
    }
}

#[test]
fn playlist_sort_key_matches() {
    let sorted: Vec<Vec<String>> = serde_json::from_value(golden()["sortKey"].clone()).unwrap();
    // make_golden.py's input, in its order: ΟΔΟΣ and οδος tie, and a stable sort keeps them as given.
    let input: [&[&str]; 8] = [
        &["Sets", "Zebra"],
        &["sets", "apple"],
        &["Ärger"],
        &["ΟΔΟΣ"],
        &["οδος"],
        &["İst"],
        &["ist"],
        &["Sets"],
    ];
    let mut playlists: Vec<Playlist> = input
        .iter()
        .map(|path| Playlist {
            id: String::new(),
            path: path.iter().map(|p| p.to_string()).collect(),
            count: 0,
            order: 0,
            changed: None,
        })
        .collect();
    sort_by_path(&mut playlists);
    assert_eq!(playlists.into_iter().map(|p| p.path).collect::<Vec<_>>(), sorted);
}
