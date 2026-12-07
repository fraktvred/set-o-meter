//! The API the page calls (`window.pywebview.api.<method>` in ui/app.js), without the window. (app.py: Api)
//!
//! Every number the page shows comes from `engine`; the page only formats and draws. Calls arrive on worker threads,
//! possibly at the same time, so all state sits behind one lock. `dispatch` is the one place a method name becomes a
//! call: the Tauri command and the preview server both go through it. Answers are JSON trees in the key order the
//! Python app gave them.
//!
//! What persists (store.rs): the settings, and per library the last playlist and each playlist's moved set-end line.
//! The line is saved as the track it follows (its id, and which occurrence of it), not as a position, so it follows
//! the track when the playlist is reordered.

use crate::demo::DemoKind;
use crate::engine::{self, CueMode, Note, TempoMode};
use crate::libraries;
use crate::readers::base::{FileFilter, Kind, OpenError, Playlist, Reader, Track, ALL_FILES, OS};
use crate::store::Store;
use crate::watch::{Watcher, SETTLE};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

pub const RELEASES: &str = "https://github.com/fraktvred/set-o-meter/releases";

/// What a call can fail with: the page's promise is rejected with this text. app.js has no `catch`, so nothing reads
/// the wording.
pub type ApiResult = Result<Value, String>;

/// What the window does for the API. The preview and the tests have no window: `NoShell` does nothing, and never
/// writes the clipboard.
pub trait Shell: Send + Sync {
    fn set_on_top(&self, _on: bool) {}
    /// Back to the design's pocket size: the page 400 × 820.
    fn reset_size(&self) {}
    /// The file dialog; None when cancelled. Called without the API's lock held.
    fn pick_file(&self, _filters: &[FileFilter]) -> Option<String> {
        None
    }
    fn copy(&self, _text: &str) -> Result<(), String> {
        Ok(())
    }
    fn open_url(&self, _url: &str) {}
    /// Run a script in the page: the watcher's `libraryChanged()`.
    fn eval(&self, _js: &str) {}
}

pub struct NoShell;
impl Shell for NoShell {}

/// The settings and their defaults, in the order the page and the state file have always had them.
fn defaults() -> Map<String, Value> {
    let Value::Object(map) = json!({
        "library": null, // {"id": ..., "path": ...}
        "mode": "fade",
        "cueMap": ["Hot cue A", "Hot cue B", "Hot cue C", "Hot cue D"],
        "fadeBars": 16,
        "overlapBars": 32,
        "fallbackFade": 30,
        "tempo": "original",
        "fixedBpm": 128,
        "shiftPercent": 3,
        "target": 60,
        "numbered": false,
        "startupSequence": true,
        "onTop": false, // the window floats above other apps, e.g. above rekordbox while building the set
        "playlistSort": "recent", // the picker's order: name, recent (track list last changed) or library (sidebar)
        "setupDone": false, // set when Setup's last step reads the library; until then every launch opens Setup
    }) else {
        unreachable!("a JSON object literal")
    };
    map
}

fn choices(key: &str) -> Option<&'static [&'static str]> {
    match key {
        "mode" => Some(&["fade", "startEnd", "none"]),
        "tempo" => Some(&["original", "fixed", "shift"]),
        "playlistSort" => Some(&["name", "recent", "library"]),
        _ => None,
    }
}

/// For the saved file, which a person may have edited: a bad value falls back to its default.
pub fn valid_setting(key: &str, value: &Value, default: &Value) -> bool {
    if key == "library" {
        return value.is_null() || value["id"].is_string();
    }
    if let Some(allowed) = choices(key) {
        return value.as_str().is_some_and(|v| allowed.contains(&v));
    }
    if key == "cueMap" {
        return value
            .as_array()
            .is_some_and(|v| v.len() == 4 && v.iter().all(Value::is_string));
    }
    if default.is_boolean() {
        return value.is_boolean();
    }
    value.is_number()
}

/// Python's `float(x)` on a saved or sent setting (a bool counts as 0 or 1, as there).
fn number(value: &Value, key: &str) -> Result<f64, String> {
    match value {
        Value::Bool(b) => Ok(f64::from(u8::from(*b))),
        _ => value.as_f64().ok_or_else(|| format!("{key} is not a number")),
    }
}

/// Python's truthiness, for `bool(changes["onTop"])` and `bool(settings["numbered"])`.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python's `str(x)` on a saved line's name: a hand-edited file may hold anything there.
fn py_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => other.to_string(),
    }
}

pub fn engine_settings(s: &Map<String, Value>) -> Result<engine::Settings, String> {
    let mode = match s["mode"].as_str() {
        Some("fade") => CueMode::Fade,
        Some("startEnd") => CueMode::StartEnd,
        Some("none") => CueMode::None,
        _ => return Err(format!("unknown cue mode {}", s["mode"])),
    };
    let tempo = match s["tempo"].as_str() {
        Some("original") => TempoMode::Original,
        Some("fixed") => TempoMode::Fixed,
        Some("shift") => TempoMode::Shift,
        _ => return Err(format!("unknown tempo {}", s["tempo"])),
    };
    let names: Vec<String> = s["cueMap"]
        .as_array()
        .map(|v| v.iter().filter_map(|n| n.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let cue_map: [String; 4] = names
        .try_into()
        .map_err(|_| "cueMap needs four cue names".to_string())?;
    Ok(engine::Settings {
        mode,
        cue_map,
        fade_bars: number(&s["fadeBars"], "fadeBars")?,
        overlap_bars: number(&s["overlapBars"], "overlapBars")?,
        fallback_fade: number(&s["fallbackFade"], "fallbackFade")?,
        tempo,
        fixed_bpm: number(&s["fixedBpm"], "fixedBpm")?,
        shift_percent: number(&s["shiftPercent"], "shiftPercent")?,
    })
}

fn playlist_json(p: &Playlist) -> Value {
    json!({"id": p.id, "path": p.path, "count": p.count, "order": p.order, "changed": p.changed})
}

fn playlists_json(playlists: &[Playlist]) -> Value {
    Value::Array(playlists.iter().map(playlist_json).collect())
}

/// Each track as (id, which occurrence of that id): a playlist may hold the same track twice.
pub fn occurrences(tracks: &[Track]) -> Vec<(String, u64)> {
    let mut seen = std::collections::HashMap::new();
    tracks
        .iter()
        .map(|t| {
            let key = if t.id.is_empty() {
                format!("{}/{}", t.artist, t.title)
            } else {
                t.id.clone()
            };
            let nth = seen.entry(key.clone()).or_insert(0);
            *nth += 1;
            (key, *nth)
        })
        .collect()
}

/// Rows (indexes into `after`'s set rows) whose cues changed since `before`, and rows that are new. Other edits
/// (length, BPM, title) still change the numbers but aren't named: the note says "new cues on tracks …".
pub fn compare(before: &[Track], after: &[Track]) -> (Vec<usize>, Vec<usize>) {
    let old = engine::split_entries(before).tracks;
    let new = engine::split_entries(after).tracks;
    let by_key: std::collections::HashMap<_, _> = occurrences(&old).into_iter().zip(&old).collect();
    let (mut changed, mut added) = (Vec::new(), Vec::new());
    for (i, (key, t)) in occurrences(&new).into_iter().zip(&new).enumerate() {
        match by_key.get(&key) {
            None => added.push(i),
            Some(old) if old.cues != t.cues => changed.push(i),
            Some(_) => {}
        }
    }
    (changed, added)
}

/// A cut as the page sends it: null for the ----- default, else a whole number.
fn cut_arg(value: &Value) -> Result<Option<i64>, String> {
    match value {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(i64::from(*b))),
        _ => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("cut must be a whole number, not {value}")),
    }
}

/// One read of the library (`Api::read`).
struct Snapshot {
    software: String,
    cue_names: &'static [&'static str],
    playlists: Vec<Playlist>,
    /// The asked-for playlist's tracks; None when none was asked for or it is gone.
    tracks: Option<Vec<Track>>,
}

/// Takes the reader so it is closed (dropped) when the read ends, whether or not it failed.
fn read_all(mut reader: Box<dyn Reader>, playlist_id: Option<&str>) -> Result<Snapshot, String> {
    let playlists = reader.playlists().map_err(|e| e.to_string())?;
    let tracks = match playlist_id {
        Some(id) if playlists.iter().any(|p| p.id == id) => Some(reader.tracks(id).map_err(|e| e.to_string())?),
        _ => None,
    };
    Ok(Snapshot {
        software: reader.software(),
        cue_names: reader.cue_names(),
        playlists,
        tracks,
    })
}

/// How a library id becomes its Kind: `libraries::kind`, or a test's invented library.
pub type KindLookup = Arc<dyn Fn(&str) -> Box<dyn Kind> + Send + Sync>;

/// Everything behind the lock.
struct State {
    kinds: KindLookup,
    store: Store,
    settings: Map<String, Value>,
    /// The shown playlist as last read: `check` compares a new read against it.
    tracks: Vec<Track>,
    playlist_id: Option<String>,
    watcher: Option<Watcher>,
    /// The library key the watcher is for.
    watched: Option<String>,
    /// When our own last read ended: the file events it caused are not a change.
    read_done: Option<Instant>,
}

impl State {
    fn library(&self) -> &Value {
        &self.settings["library"]
    }

    fn library_path(&self) -> Option<String> {
        self.library()["path"].as_str().map(String::from)
    }

    fn library_key(&self) -> String {
        let lib = self.library();
        format!(
            "{}:{}",
            lib["id"].as_str().unwrap_or(""),
            lib["path"].as_str().unwrap_or("")
        )
    }

    fn kind(&self) -> Box<dyn Kind> {
        (self.kinds)(self.library()["id"].as_str().unwrap_or(""))
    }

    /// Each program names its cue slots its own way ("Hot cue A" in rekordbox, "Intro start" in Mixxx). A map naming
    /// slots the chosen library lacks would time every track as cueless, so it becomes the library's default.
    fn fit_cue_map(&mut self) {
        let names = self.kind().cue_names();
        let fits = self.settings["cueMap"]
            .as_array()
            .is_some_and(|map| map.iter().all(|n| n.as_str().is_some_and(|n| names.contains(&n))));
        if !names.is_empty() && !fits {
            self.settings.insert("cueMap".into(), json!(names[..4]));
        }
    }

    /// What is remembered for the current library: {"lastPlaylist": id, "lines": {playlist id: line}}.
    fn memory(&mut self) -> &mut Map<String, Value> {
        let key = self.library_key();
        let libs = self.store.section("libraries");
        let mem = libs.entry(key).or_insert(Value::Null);
        if !mem.is_object() {
            *mem = json!({});
        }
        let mem = mem.as_object_mut().expect("just made an object");
        if !mem.get("lines").is_some_and(Value::is_object) {
            mem.insert("lines".into(), json!({}));
        }
        mem
    }

    fn lines(&mut self) -> &mut Map<String, Value> {
        self.memory()["lines"]
            .as_object_mut()
            .expect("memory() makes lines an object")
    }

    fn save(&self) -> Result<(), String> {
        self.store
            .save()
            .map_err(|e| format!("could not save the settings: {e}"))
    }

    /// Open the library afresh, read it, close it. Every read goes through here: a long-lived session would keep its
    /// old snapshot, and the close time tells `library_written` which file events were our own. A library that can't
    /// be opened comes back as the page's error answer (Err); an error while reading is the outer Err.
    fn read(&mut self, playlist_id: Option<&str>) -> Result<Result<Snapshot, Value>, String> {
        let reader = match self.kind().open(self.library_path().as_deref()) {
            Ok(reader) => reader,
            Err(OpenError::Missing) => return Ok(Err(json!({"error": "noLibrary"}))),
            Err(OpenError::Unreadable(detail)) => return Ok(Err(json!({"error": "dbChanged", "detail": detail}))),
        };
        let snap = read_all(reader, playlist_id); // the reader is closed when this returns
        self.read_done = Some(Instant::now());
        Ok(Ok(snap?))
    }

    /// Watch the chosen library's files, unless they are watched already.
    fn watch(&mut self, api: Weak<Api>) {
        let key = self.library_key();
        if self.watched.as_ref() == Some(&key) {
            return;
        }
        if let Some(old) = self.watcher.take() {
            old.stop();
        }
        let files = self.kind().files(self.library_path().as_deref());
        self.watcher = (!files.is_empty()).then(|| {
            Watcher::new(&files, move || {
                if let Some(api) = api.upgrade() {
                    api.library_written();
                }
            })
        });
        self.watched = Some(key);
    }

    /// The saved line as a set end, or (None, the name of its track) when that track has left the playlist.
    fn saved_line(&mut self, playlist_id: &str) -> (Option<i64>, Option<String>) {
        let keys = occurrences(&engine::split_entries(&self.tracks).tracks);
        let lines = self.lines();
        let Some(saved) = lines.get(playlist_id).and_then(Value::as_object) else {
            return (None, None);
        };
        let found = keys.iter().position(|(id, nth)| {
            saved.get("id").and_then(Value::as_str) == Some(id.as_str())
                && saved.get("nth").and_then(Value::as_f64) == Some(*nth as f64)
        });
        if let Some(i) = found {
            return (Some(i as i64 + 1), None);
        }
        let name = saved.get("name").map_or_else(String::new, py_str);
        lines.shift_remove(playlist_id); // shift, not swap: the file keeps the other lines in their order
        (None, Some(name))
    }

    /// Everything the main screen draws for a set end; `cut` None means the ----- default.
    fn view(&self, cut: Option<i64>) -> ApiResult {
        let s = &self.settings;
        let (entries, timed, timing) = engine::time_playlist(&self.tracks, &engine_settings(s)?, cut);
        let target = number(&s["target"], "target")?;
        let est = engine::estimate(&timing, target);
        let in_set = timing.rows.len();
        // A row's start doesn't depend on where the set ends, so every row gets one: the page can show the times of
        // rows a drag brings into the set before this call answers. `end` (after the outgoing overlap) is in-set only.
        let everything = engine::time_set(&timed);
        let row = |i: usize, t: &engine::Timed| {
            json!({
                "name": engine::display_name(&t.track),
                "start": everything.rows[i].start,
                "end": timing.rows.get(i).map(|r| r.end),
                "why": t.why,
                "note": t.note.map(Note::key),
                "short": t.note.map_or("", Note::short),
            })
        };
        let rows: Vec<Value> = timed.iter().enumerate().map(|(i, t)| row(i, t)).collect();
        let mut notes: Vec<Value> = rows[..in_set]
            .iter()
            .enumerate()
            .filter(|(_, r)| !r["note"].is_null())
            .map(|(i, r)| {
                json!({"num": (i + 1).to_string(), "name": r["name"], "why": r["why"], "note": r["note"], "short": r["short"]})
            })
            .collect();
        notes.extend(entries.ignored_markers.iter().map(|n| {
            json!({
                "num": "–",
                "name": format!("Second ----- after track {n}"),
                "why": engine::SECOND_END,
                "note": Note::SecondEnd.key(),
                "short": Note::SecondEnd.short(),
            })
        }));
        Ok(json!({
            "rows": rows,
            "count": entries.tracks.len(),
            "cut": in_set,
            "defaultCut": entries.default_cut,
            "hasMarker": self.tracks.iter().any(|t| engine::is_set_end(&t.title)),
            "total": timing.total,
            "upper": timing.upper_bound,
            "per": timing.per_track(),
            "target": target,
            "need": est.need,
            "crossesAt": est.crosses_at,
            "more": est.more,
            "notes": notes,
        }))
    }
}

pub struct Api {
    /// Itself, for the watcher's callback; Weak, so dropping the Api stops its watcher.
    me: Weak<Api>,
    shell: Box<dyn Shell>,
    state: Mutex<State>,
}

impl Api {
    /// `store_path` None keeps the state in memory (the demo, the preview, the tests).
    pub fn new(demo: bool, store_path: Option<PathBuf>, shell: Box<dyn Shell>) -> Arc<Self> {
        Self::with_kinds(demo, store_path, shell, Arc::new(libraries::kind))
    }

    /// As `new`, with library ids looked up by `kinds`: the tests' seam for an invented library they edit.
    pub fn with_kinds(demo: bool, store_path: Option<PathBuf>, shell: Box<dyn Shell>, kinds: KindLookup) -> Arc<Self> {
        let mut store = Store::new(store_path);
        let saved = store.section("settings").clone();
        let mut settings = defaults();
        for (key, value) in settings.iter_mut() {
            if let Some(v) = saved.get(key).filter(|v| valid_setting(key, v, value)) {
                *value = v.clone();
            }
        }
        if demo {
            settings.insert("library".into(), json!({"id": DemoKind::ID, "path": null}));
            settings.insert("setupDone".into(), json!(true));
        }
        let mut state = State {
            kinds,
            store,
            settings,
            tracks: Vec::new(),
            playlist_id: None,
            watcher: None,
            watched: None,
            read_done: None,
        };
        state.fit_cue_map();
        Arc::new_cyclic(|me| Api {
            me: me.clone(),
            shell,
            state: Mutex::new(state),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic mid-call leaves the state as it was between two statements; the next call may still go on.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The saved settings, as the page gets them.
    pub fn settings(&self) -> Map<String, Value> {
        self.lock().settings.clone()
    }

    // --- setup and settings ------------------------------------------------------------------------------------------

    /// What the page needs to draw its first screen.
    pub fn start(&self) -> ApiResult {
        let state = self.lock();
        Ok(json!({"os": OS, "settings": state.settings, "libraries": libraries::available(state.library())}))
    }

    pub fn libraries(&self) -> ApiResult {
        Ok(Value::Array(libraries::available(self.lock().library())))
    }

    pub fn save_settings(&self, changes: &Value) -> ApiResult {
        let changes = changes.as_object().ok_or("settings must be an object")?;
        let mut state = self.lock();
        let mut unknown: Vec<&String> = changes.keys().filter(|k| !state.settings.contains_key(*k)).collect();
        if !unknown.is_empty() {
            unknown.sort();
            return Err(format!("unknown settings: {unknown:?}"));
        }
        for (key, value) in changes {
            state.settings.insert(key.clone(), value.clone());
        }
        state.fit_cue_map();
        let settings = Value::Object(state.settings.clone());
        state.store.data.insert("settings".into(), settings.clone());
        state.save()?;
        drop(state);
        if let Some(on) = changes.get("onTop") {
            self.shell.set_on_top(truthy(on));
        }
        Ok(settings)
    }

    /// The file dialog for a library's file. Returns the path, or null when cancelled.
    pub fn choose_file(&self, lib_id: &str) -> ApiResult {
        let own = (self.lock().kinds)(lib_id).file_filter();
        let filters: Vec<FileFilter> = if own == ALL_FILES {
            vec![own]
        } else {
            vec![own, ALL_FILES]
        };
        Ok(self.shell.pick_file(&filters).map_or(Value::Null, Value::String))
    }

    /// Back to the design's pocket size (user, 2026-12-04: a button left of Settings).
    pub fn reset_window_size(&self) -> ApiResult {
        self.shell.reset_size();
        Ok(Value::Null)
    }

    pub fn open_releases(&self) -> ApiResult {
        self.shell.open_url(RELEASES);
        Ok(Value::Null)
    }

    // --- reading -----------------------------------------------------------------------------------------------------

    /// Whether the chosen library was never read: the startup sequence plays only then. Opens nothing, so the page can
    /// pick its loading screen at once (a first open can take longer than the plain screen's 500 ms delay).
    pub fn first_read(&self) -> ApiResult {
        let mut state = self.lock();
        let key = state.library_key();
        Ok(json!(!state.store.section("libraries").contains_key(&key)))
    }

    /// Open the chosen library and list its playlists. Errors come back as a screen name, never raised.
    pub fn open_library(&self) -> ApiResult {
        let started = std::time::Instant::now();
        let mut state = self.lock();
        let snap = match state.read(None)? {
            Ok(snap) => snap,
            Err(screen) => return Ok(screen),
        };
        let last = state.memory().get("lastPlaylist").cloned().unwrap_or(Value::Null);
        state.save()?;
        state.watch(self.me.clone());
        Ok(json!({
            "software": snap.software,
            "cueNames": snap.cue_names,
            "playlists": playlists_json(&snap.playlists),
            "lastPlaylist": last,
            "seconds": started.elapsed().as_secs_f64(),
        }))
    }

    /// Read one playlist afresh (the library may have changed since) and return its view at its saved set end.
    ///
    /// Also: the playlist list (it may have changed too), the rows that changed since this playlist's last read, and
    /// `lineReset`, the name of the track a saved line followed when that track is gone from the playlist.
    pub fn read_playlist(&self, playlist_id: &Value) -> ApiResult {
        let mut state = self.lock();
        let id = playlist_id.as_str();
        let snap = match state.read(id)? {
            Ok(snap) => snap,
            Err(screen) => return Ok(screen),
        };
        let (Some(id), Some(tracks)) = (id, snap.tracks) else {
            return Ok(json!({"error": "gone"}));
        };
        let (changed, added) = if state.playlist_id.as_deref() == Some(id) {
            compare(&state.tracks, &tracks)
        } else {
            (vec![], vec![])
        };
        state.tracks = tracks;
        state.playlist_id = Some(id.to_string());
        state.memory().insert("lastPlaylist".into(), json!(id));
        let (cut, reset) = state.saved_line(id);
        state.save()?;
        let name = snap
            .playlists
            .iter()
            .find(|p| p.id == id)
            .map_or("", |p| p.name())
            .to_string();
        let source = state.kind().source(state.library_path().as_deref());
        let mut view = state.view(cut)?;
        let v = view.as_object_mut().expect("view() answers an object");
        v.insert("playlists".into(), playlists_json(&snap.playlists));
        v.insert("changed".into(), json!(changed));
        v.insert("added".into(), json!(added));
        v.insert("lineReset".into(), json!(reset));
        let set_ends = if v["hasMarker"] == true {
            format!("after {}", v["defaultCut"])
        } else {
            "at the end".into()
        };
        let log = json!([
            ["library", snap.software],
            [source, "open"],
            ["playlist", name],
            ["tracks", v["count"].to_string()],
            ["timing notes", v["notes"].as_array().map_or(0, Vec::len).to_string()],
            ["set ends", set_ends],
            ["total", engine::fmt(v["total"].as_f64().unwrap_or(0.0))],
        ]);
        v.insert("log".into(), log);
        Ok(view)
    }

    // --- the set-end line --------------------------------------------------------------------------------------------

    /// Remember where the user put the line in the current playlist; null or the ----- default forgets it.
    pub fn set_line(&self, cut: Option<i64>) -> ApiResult {
        let mut state = self.lock();
        let Some(playlist_id) = state.playlist_id.clone() else {
            return Ok(Value::Null); // nothing shown yet: nothing to remember
        };
        let entries = engine::split_entries(&state.tracks);
        let line = match cut {
            Some(cut) if cut != entries.default_cut as i64 && 0 < cut && cut as usize <= entries.tracks.len() => {
                let i = cut as usize - 1;
                let (key, nth) = occurrences(&entries.tracks).swap_remove(i);
                Some(json!({"id": key, "nth": nth, "name": entries.tracks[i].title}))
            }
            _ => None,
        };
        let lines = state.lines();
        match line {
            Some(line) => {
                lines.insert(playlist_id, line);
            }
            None => {
                lines.shift_remove(&playlist_id);
            }
        }
        state.save()?;
        Ok(Value::Null)
    }

    // --- noticing changes --------------------------------------------------------------------------------------------

    /// Whether the shown playlist's tracks changed (or it was deleted), and the playlist list as it is now, which the
    /// page takes quietly: a change elsewhere in the library is not "this playlist changed". The page asks on every
    /// focus; the watcher asks after a write. A failed read counts as no change: the next reload shows the error.
    pub fn check(&self) -> ApiResult {
        let mut state = self.lock();
        let nothing = json!({"changed": false, "playlists": null});
        let Some(id) = state.playlist_id.clone() else {
            return Ok(nothing);
        };
        let Ok(Ok(snap)) = state.read(Some(&id)) else {
            return Ok(nothing);
        };
        // tracks None: the playlist is gone, which is a change too
        let changed = snap.tracks.as_ref() != Some(&state.tracks);
        Ok(json!({"changed": changed, "playlists": playlists_json(&snap.playlists)}))
    }

    /// The watcher's callback. Opening master.db makes SQLite create and remove its -wal file: events that end with
    /// our own read are ours.
    fn library_written(&self) {
        // shortcut: a real write in the same SETTLE + 1 s is missed too, until the next write or focus.
        let ours = self
            .lock()
            .read_done
            .is_some_and(|t| t.elapsed() < SETTLE + Duration::from_secs(1));
        if ours {
            return;
        }
        if self.check().is_ok_and(|answer| answer["changed"] == true) {
            self.shell.eval("libraryChanged()");
        }
    }

    pub fn view(&self, cut: Option<i64>) -> ApiResult {
        self.lock().view(cut)
    }

    /// Copy the set's tracklist and return how many lines it has.
    pub fn copy_tracklist(&self, cut: Option<i64>) -> ApiResult {
        let state = self.lock();
        let (_, _, timing) = engine::time_playlist(&state.tracks, &engine_settings(&state.settings)?, cut);
        let text = engine::tracklist(&timing, truthy(&state.settings["numbered"]));
        drop(state);
        self.shell.copy(&text)?;
        Ok(json!(timing.rows.len()))
    }
}

/// The methods the preview server refuses: it has no window for a file dialog, and opens no browser tab.
pub const NOT_IN_PREVIEW: [&str; 2] = ["choose_file", "open_releases"];

/// A call from the page: the method's name and its positional arguments, as `window.pywebview.api.<method>(...args)`
/// sends them. An unknown name or a wrong number of arguments is refused, as Python's `getattr` and call would.
pub fn dispatch(api: &Api, method: &str, args: &[Value]) -> ApiResult {
    let arity = match method {
        "start" | "libraries" | "reset_window_size" | "open_releases" | "first_read" | "open_library" | "check" => 0,
        "save_settings" | "choose_file" | "read_playlist" | "set_line" | "view" | "copy_tracklist" => 1,
        _ => return Err(format!("no method {method}")),
    };
    if args.len() != arity {
        return Err(format!("{method} takes {arity} arguments, got {}", args.len()));
    }
    let arg = args.first().unwrap_or(&Value::Null);
    match method {
        "start" => api.start(),
        "libraries" => api.libraries(),
        "save_settings" => api.save_settings(arg),
        "choose_file" => api.choose_file(arg.as_str().ok_or("choose_file needs a library id")?),
        "reset_window_size" => api.reset_window_size(),
        "open_releases" => api.open_releases(),
        "first_read" => api.first_read(),
        "open_library" => api.open_library(),
        "read_playlist" => api.read_playlist(arg),
        "set_line" => api.set_line(cut_arg(arg)?),
        "check" => api.check(),
        "view" => api.view(cut_arg(arg)?),
        "copy_tracklist" => api.copy_tracklist(cut_arg(arg)?),
        _ => unreachable!("every name with an arity has a call"),
    }
}
