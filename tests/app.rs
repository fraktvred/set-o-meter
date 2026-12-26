//! The API the window calls, on the invented demo library and on an invented library the tests edit between reads.
//! (test_app.py; its "every answer is JSON" is the golden replay, and its Linux copy-command test went with the
//! command: Tauri's clipboard plugin copies.)

use serde_json::{json, Value};
use set_o_meter::api::{Api, KindLookup, NoShell, Shell};
use set_o_meter::libraries;
use set_o_meter::readers::base::{Cue, Kind, OpenError, Playlist, ReadError, Reader, Track};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn demo() -> Arc<Api> {
    Api::new(true, None, Box::new(NoShell))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("set-o-meter-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("state.json")
}

#[test]
fn reading_lands_on_the_dash_track() {
    let view = demo().read_playlist(&json!("1")).unwrap();
    let key = (&view["defaultCut"], &view["cut"], &view["count"], &view["hasMarker"]);
    assert_eq!(key, (&json!(12), &json!(12), &json!(24), &json!(true)));
    assert_eq!(
        view["log"].as_array().unwrap().last().unwrap(),
        &json!(["total", "1:11:56"])
    );
    // every row has a start, so a drag shows times at once
    assert!(view["rows"].as_array().unwrap().iter().all(|r| r["start"].is_number()));
    assert!(view["rows"][12]["end"].is_null());
}

#[test]
fn every_row_carries_its_key_bpm_and_the_jump_in_from_the_row_above() {
    let view = demo().read_playlist(&json!("1")).unwrap();
    let rows = view["rows"].as_array().unwrap();
    let column = |field: &str| -> Vec<Value> { rows[..12].iter().map(|r| r[field].clone()).collect() };
    assert_eq!(
        column("key"),
        json!(["8A", "8A", "9A", "9B", "11B", "11A", "4A", "5A", "6A", "7A", "8A", ""])
            .as_array()
            .unwrap()
            .clone()
    );
    // the first row has nothing to jump from, the last no key
    let (s, w, c) = (json!("smooth"), json!("stretch"), json!("clash"));
    let n = Value::Null;
    assert_eq!(
        column("keyJump"),
        [&n, &s, &s, &s, &w, &s, &c, &s, &s, &s, &s, &n].map(Value::clone)
    );
    // one demo tempo: every step is ±0 and smooth
    assert!(rows[1..]
        .iter()
        .all(|r| r["tempoJump"] == s && r["tempoStep"] == json!(0.0)));
    assert_eq!(rows[0]["jump"], "");
    assert_eq!(rows[6]["jump"], "124 → 124 BPM, +0.0 % · 11A → 4A, clashes");
    // the mix in: the shorter of the 32 s fade out above and the fade in here (32 s, then 24 s for the fourth row)
    assert_eq!(column("mixIn")[..4], [n, json!(32.0), json!(32.0), json!(24.0)]);
}

#[test]
fn fill_is_where_the_line_ends_the_set_at_the_target() {
    let api = demo(); // 24 tracks, 2:21 in all; the ----- ends the set after 12, at 1:11:56
    api.read_playlist(&json!("1")).unwrap();
    let mut fills = vec![];
    for minutes in 1..=150 {
        api.save_settings(&json!({ "target": minutes })).unwrap();
        let view = api.view(None).unwrap();
        let Some(fill) = view["fill"].as_i64() else {
            assert!(api.view(Some(24)).unwrap()["total"].as_f64().unwrap() < minutes as f64 * 60.0);
            continue;
        };
        // moving the line there reaches the target on the last track, and leaves nothing more to offer
        let there = api.view(Some(fill)).unwrap();
        assert!(there["total"].as_f64().unwrap() >= minutes as f64 * 60.0, "{minutes}");
        assert_eq!(
            (&there["need"], &there["fill"]),
            (&json!(fill), &json!(fill)),
            "{minutes}"
        );
        fills.push(fill);
    }
    assert!(fills.is_sorted() && fills[0] == 1 && fills.last() == Some(&24));
}

#[test]
fn musical_notation_names_keys_by_their_notes() {
    let api = demo();
    api.save_settings(&json!({"keyNotation": "musical"})).unwrap();
    let view = api.read_playlist(&json!("1")).unwrap();
    let keys: Vec<&Value> = view["rows"].as_array().unwrap()[..4]
        .iter()
        .map(|r| &r["key"])
        .collect();
    assert_eq!(keys, ["Am", "Am", "Em", "G"]);
    assert_eq!(view["rows"][6]["jump"], "124 → 124 BPM, +0.0 % · F#m → Fm, clashes");
}

#[test]
fn notes_include_the_ignored_second_dash_track() {
    let view = demo().read_playlist(&json!("4")).unwrap();
    let shorts: Vec<&Value> = view["notes"].as_array().unwrap().iter().map(|n| &n["short"]).collect();
    assert_eq!(shorts, ["cues out of order", "has a loop", "no length", "ignored"]);
}

#[test]
fn dash_track_first_gives_an_empty_set() {
    let view = demo().read_playlist(&json!("5")).unwrap();
    assert_eq!(
        (&view["cut"], view["total"].as_f64(), &view["need"]),
        (&json!(0), Some(0.0), &Value::Null)
    );
}

#[test]
fn a_missing_playlist_reports_gone() {
    assert_eq!(demo().read_playlist(&json!("nope")).unwrap(), json!({"error": "gone"}));
}

/// A library whose one playlist the test edits between reads, as a DJ would in their software. A title ending in *
/// has a cue.
struct FakeLibrary {
    titles: Vec<&'static str>,
    /// Tracks in a second playlist the window doesn't show.
    other: usize,
    /// What opening it fails with, or a read that breaks halfway (e.g. a locked database).
    fail: Option<OpenError>,
    break_reading: bool,
}

type Shared = Arc<Mutex<FakeLibrary>>;

struct FakeReader(Shared);

impl Reader for FakeReader {
    fn software(&self) -> String {
        "rekordbox 7".into()
    }
    fn cue_names(&self) -> &'static [&'static str] {
        &["Hot cue A"]
    }
    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        let lib = self.0.lock().unwrap();
        if lib.break_reading {
            return Err("locked".into());
        }
        let list = |id: &str, path: &[&str], count| Playlist {
            id: id.into(),
            path: path.iter().map(|p| p.to_string()).collect(),
            count,
            order: 0,
            changed: None,
        };
        Ok(vec![
            list("p", &["Sets", "Invented"], lib.titles.len()),
            list("q", &["Crates"], lib.other),
        ])
    }
    fn tracks(&mut self, _playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let lib = self.0.lock().unwrap();
        Ok(lib
            .titles
            .iter()
            .map(|t| {
                let title = t.trim_end_matches('*');
                let cues = if t.ends_with('*') {
                    vec![Cue::new("Hot cue A", 1.0, false)]
                } else {
                    vec![]
                };
                Track {
                    title: title.into(),
                    artist: "Artist".into(),
                    length: 300.0,
                    bpm: 124.0,
                    cues,
                    id: title.into(),
                    key: None,
                }
            })
            .collect())
    }
}

struct FakeKind(Shared);

impl Kind for FakeKind {
    fn id(&self) -> &str {
        "fake"
    }
    fn open(&self, _path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        let lib = self.0.lock().unwrap();
        match &lib.fail {
            Some(OpenError::Missing) => Err(OpenError::Missing),
            Some(OpenError::Unreadable(detail)) => Err(OpenError::Unreadable(detail.clone())),
            None => Ok(Box::new(FakeReader(self.0.clone()))),
        }
    }
}

fn lookup(lib: &Shared) -> KindLookup {
    let lib = lib.clone();
    Arc::new(move |id: &str| {
        if id == "fake" {
            Box::new(FakeKind(lib.clone())) as Box<dyn Kind>
        } else {
            libraries::kind(id)
        }
    })
}

fn fake(name: &str, titles: &[&'static str]) -> (Arc<Api>, Shared, PathBuf, KindLookup) {
    let lib = Arc::new(Mutex::new(FakeLibrary {
        titles: titles.to_vec(),
        other: 5,
        fail: None,
        break_reading: false,
    }));
    let path = scratch(name);
    let kinds = lookup(&lib);
    let api = Api::with_kinds(false, Some(path.clone()), Box::new(NoShell), kinds.clone());
    api.save_settings(&json!({"library": {"id": "fake", "path": null}, "setupDone": true}))
        .unwrap();
    (api, lib, path, kinds)
}

#[test]
fn settings_survive_a_restart_and_a_broken_file_starts_over() {
    let path = scratch("restart");
    let fresh = |path: &PathBuf| {
        Api::new(false, Some(path.clone()), Box::new(NoShell))
            .settings()
            .to_json()
    };
    Api::new(false, Some(path.clone()), Box::new(NoShell))
        .save_settings(&json!({"target": 90, "mode": "none"}))
        .unwrap();
    assert_eq!(fresh(&path)["target"], 90);
    std::fs::write(&path, r#"{"settings": {"target": "ninety", "mode": "fade"}}"#).unwrap();
    assert_eq!(
        (&fresh(&path)["target"], &fresh(&path)["mode"]),
        (&json!(60), &json!("fade"))
    );
    std::fs::write(&path, "not json").unwrap();
    assert_eq!(
        fresh(&path),
        Api::new(false, None, Box::new(NoShell)).settings().to_json()
    );
}

#[test]
fn the_line_follows_its_track_and_resets_when_it_is_removed() {
    let (api, lib, path, kinds) = fake("line", &["a", "b", "c", "d"]);
    assert_eq!(api.first_read().unwrap(), true);
    api.open_library().unwrap();
    assert_eq!(api.first_read().unwrap(), false);
    api.read_playlist(&json!("p")).unwrap();
    api.set_line(Some(2)).unwrap(); // after "b"
    lib.lock().unwrap().titles = vec!["c", "a", "d", "b"];
    let api2 = Api::with_kinds(false, Some(path), Box::new(NoShell), kinds); // a restart: the line comes from the file
    assert_eq!(api2.open_library().unwrap()["lastPlaylist"], "p");
    assert_eq!(api2.read_playlist(&json!("p")).unwrap()["cut"], 4);
    lib.lock().unwrap().titles = vec!["c", "a", "d"];
    let view = api2.read_playlist(&json!("p")).unwrap();
    assert_eq!((&view["cut"], &view["lineReset"]), (&json!(3), &json!("b")));
    assert!(api2.read_playlist(&json!("p")).unwrap()["lineReset"].is_null()); // said once, then forgotten
}

#[test]
fn a_reload_names_the_changed_and_added_rows() {
    let (api, lib, _, _) = fake("reload", &["a", "b", "c"]);
    api.open_library().unwrap();
    api.read_playlist(&json!("p")).unwrap();
    assert_eq!(api.check().unwrap()["changed"], false);
    lib.lock().unwrap().other = 6; // another playlist changed: the list updates, this playlist didn't change
    let found = api.check().unwrap();
    assert_eq!(
        (&found["changed"], &found["playlists"][1]["count"]),
        (&json!(false), &json!(6))
    );
    lib.lock().unwrap().titles = vec!["a", "b*", "c", "x"];
    assert_eq!(api.check().unwrap()["changed"], true);
    let view = api.read_playlist(&json!("p")).unwrap();
    assert_eq!((&view["changed"], &view["added"]), (&json!([1]), &json!([3])));
    assert_eq!(api.check().unwrap()["changed"], false);
    lib.lock().unwrap().titles = vec!["x", "a", "c"];
    let view = api.read_playlist(&json!("p")).unwrap();
    assert_eq!(view["removed"].as_array().unwrap().len(), 1);
    assert_eq!(view["reordered"], true);
}

#[test]
fn a_library_that_fails_gives_an_error_screen_and_never_a_change() {
    let (api, lib, _, _) = fake("fails", &["a", "b"]);
    api.read_playlist(&json!("p")).unwrap();
    let nothing = json!({"changed": false, "playlists": null});
    for (error, answer) in [
        (OpenError::Missing, json!({"error": "noLibrary"})),
        (
            OpenError::Unreadable("new key".into()),
            json!({"error": "dbChanged", "detail": "new key"}),
        ),
    ] {
        lib.lock().unwrap().fail = Some(error);
        assert_eq!(api.open_library().unwrap(), answer);
        assert_eq!(api.read_playlist(&json!("p")).unwrap(), answer);
        assert_eq!(api.check().unwrap(), nothing);
    }
    let mut l = lib.lock().unwrap();
    (l.fail, l.break_reading) = (None, true);
    drop(l);
    assert_eq!(api.check().unwrap(), nothing);
    assert!(api.open_library().is_err()); // a read that breaks halfway rejects the call, as Python's exception did
}

#[test]
fn switching_library_resets_a_cue_map_naming_slots_it_lacks() {
    let path = scratch("cuemap");
    let api = Api::new(false, Some(path.clone()), Box::new(NoShell));
    let own = json!(["Hot cue A", "Hot cue C", "Hot cue B", "Hot cue H"]);
    api.save_settings(&json!({"library": {"id": "rekordbox", "path": null}, "cueMap": own}))
        .unwrap();
    assert_eq!(api.settings().to_json()["cueMap"], own); // the user's own map stays
    api.save_settings(&json!({"library": {"id": "mixxx", "path": null}}))
        .unwrap();
    assert_eq!(
        api.settings().to_json()["cueMap"],
        json!(["Intro start", "Intro end", "Outro start", "Outro end"])
    );
    let serato = json!(["Hot cue 1", "Hot cue 2", "Hot cue 7", "Hot cue 8"]);
    api.save_settings(&json!({"library": {"id": "serato", "path": null}, "cueMap": serato}))
        .unwrap();
    api.save_settings(&json!({"library": {"id": "engine", "path": null}}))
        .unwrap(); // Engine names slots as Serato
    assert_eq!(api.settings().to_json()["cueMap"], serato);
    std::fs::write(
        &path,
        r#"{"settings": {"library": {"id": "traktor"}, "cueMap": ["Hot cue A", "Hot cue B", "Hot cue C", "Hot cue D"]}}"#,
    )
    .unwrap();
    let reopened = Api::new(false, Some(path), Box::new(NoShell));
    assert_eq!(
        reopened.settings().to_json()["cueMap"],
        json!(["Hot cue 1", "Hot cue 2", "Hot cue 3", "Hot cue 4"])
    );
}

#[test]
fn setup_lists_each_librarys_cue_names() {
    let rows = demo().libraries().unwrap();
    let row = |id: &str| rows.as_array().unwrap().iter().find(|r| r["id"] == id).unwrap().clone();
    assert_eq!(
        row("rekordbox")["cueNames"].as_array().unwrap()[..2],
        [json!("Hot cue A"), json!("Hot cue B")]
    );
    let traktor = row("traktor")["cueNames"].as_array().unwrap().clone();
    assert_eq!(traktor[traktor.len() - 2..], [json!("Fade In"), json!("Fade Out")]);
}

#[test]
fn unknown_settings_are_refused() {
    assert!(demo().save_settings(&json!({"colour": "red"})).is_err());
}

/// Hands each script the window would run in the page to the test.
struct Page(Mutex<std::sync::mpsc::Sender<String>>);
impl Shell for Page {
    fn eval(&self, js: &str) {
        let _ = self.0.lock().unwrap().send(js.into());
    }
}

fn export(titles: &[&str]) -> String {
    let tracks: String = titles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            format!(r#"<TRACK TrackID="{i}" Name="{t}" TotalTime="300" Location="file://localhost/{i}.wav"/>"#)
        })
        .collect();
    let keys: String = (0..titles.len()).map(|i| format!(r#"<TRACK Key="{i}"/>"#)).collect();
    format!(
        r#"<DJ_PLAYLISTS><COLLECTION>{tracks}</COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT">
           <NODE Name="Set" Type="1" KeyType="0">{keys}</NODE></NODE></PLAYLISTS></DJ_PLAYLISTS>"#
    )
}

#[test]
fn an_edit_on_disk_reaches_the_page_by_itself() {
    let xml = scratch("watched").with_file_name("rekordbox.xml");
    std::fs::write(&xml, export(&["One", "Two"])).unwrap();
    let (tx, page) = std::sync::mpsc::channel();
    let api = Api::new(false, None, Box::new(Page(Mutex::new(tx))));
    api.save_settings(&json!({"library": {"id": "rekordboxXml", "path": xml.to_str().unwrap()}}))
        .unwrap();
    let id = api.open_library().unwrap()["playlists"][0]["id"].clone();
    api.read_playlist(&id).unwrap();
    // events within SETTLE + 1 s of our own read are taken for its own
    std::thread::sleep(std::time::Duration::from_millis(1600));
    std::fs::write(&xml, export(&["One", "Two", "Three"])).unwrap();
    let js = page.recv_timeout(std::time::Duration::from_secs(4));
    assert_eq!(js.as_deref(), Ok("libraryChanged()"));
}
