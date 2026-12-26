//! The API the page calls (`window.pywebview.api.<method>` in ui/app.js), without the window. (app.py: Api)
//!
//! Every number the page shows comes from `engine`; the page only formats and draws. Calls arrive on worker threads,
//! possibly at the same time, so all state sits behind one lock. `dispatch` is the one place a method name becomes a
//! call: the Tauri command and the preview server both go through it. Answers are JSON trees in the key order the
//! Python app gave them.
//!
//! What persists (store.rs): the settings (settings.rs), and per library the last playlist and each playlist's moved
//! set-end line (line.rs says how a line is saved).

use crate::demo::DemoKind;
use crate::eject::{self, Drive};
use crate::engine::{self, Jump, Note};
use crate::libraries;
use crate::line::{self, Placed};
use crate::readers::base::{FileFilter, Kind, OpenError, Playlist, Reader, Track, ALL_FILES, OS};
use crate::settings::{LibraryChoice, Settings};
use crate::store::Store;
use crate::watch::{Watcher, SETTLE};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

pub const RELEASES: &str = "https://github.com/fraktvred/set-o-meter/releases";

/// What a call can fail with: the page's promise is rejected with this text. For `open_library` and `read_playlist`
/// app.js shows it on its "couldn't be read" screens; no code reads the wording.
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
    /// Eject a drive, asking and telling in dialogs (`drives` in main.rs). Called without the API's lock held. The
    /// preview and the tests never eject: the preview is an open port on the computer.
    fn eject(&self, _drive: &Drive) {}
}

pub struct NoShell;
impl Shell for NoShell {}

fn playlist_json(p: &Playlist) -> Value {
    json!({"id": p.id, "path": p.path, "count": p.count, "order": p.order, "changed": p.changed})
}

fn playlists_json(playlists: &[Playlist]) -> Value {
    Value::Array(playlists.iter().map(playlist_json).collect())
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

/// Answers are typed, and become JSON only on their way to the page (`answer`). Field order is the key order the
/// golden replay checks: Python's.
fn answer(value: impl serde::Serialize) -> ApiResult {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct ViewRow {
    name: String,
    start: f64,
    end: Option<f64>,
    why: String,
    note: Option<&'static str>,
    short: &'static str,
    // Not in 1.x's answers, so last: the golden replay leaves them out (`trim` in tests/golden_api.rs).
    /// In the `keyNotation` setting's spelling ("8A" or "Am"), "" when unknown.
    key: String,
    /// The library's BPM, 0 when unknown.
    bpm: f64,
    /// The jump in from the row above (`Jump::key`): None for the first row and wherever either side is unknown.
    #[serde(rename = "keyJump")]
    key_jump: Option<&'static str>,
    #[serde(rename = "tempoJump")]
    tempo_jump: Option<&'static str>,
    /// The BPM change in, against half or double time when closer (`TempoJump::step`).
    #[serde(rename = "tempoStep")]
    tempo_step: Option<f64>,
    /// The jump's hover text (`engine::jump_why`).
    jump: String,
    /// Seconds this track overlaps the row above; None for the first row.
    #[serde(rename = "mixIn")]
    mix_in: Option<f64>,
}

/// A row of the timing-notes fold-out.
#[derive(Serialize)]
struct NoteRow {
    num: String,
    name: String,
    why: String,
    note: &'static str,
    short: &'static str,
}

/// Everything the main screen draws for a set end.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    rows: Vec<ViewRow>,
    count: usize,
    cut: usize,
    default_cut: usize,
    has_marker: bool,
    total: f64,
    upper: f64,
    per: f64,
    target: f64,
    need: Option<i64>,
    crosses_at: Option<f64>,
    more: i64,
    notes: Vec<NoteRow>,
    // Not in 1.x's answers, so last, as in `ViewRow`.
    /// Where the line would go to end the set at the target; None when the whole playlist doesn't reach it.
    fill: Option<i64>,
}

/// `read_playlist`'s answer: the view, then what only a fresh read knows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistRead {
    #[serde(flatten)]
    view: View,
    playlists: Value,
    changed: Vec<usize>,
    added: Vec<usize>,
    line_reset: Option<String>,
    /// The status log: (label, value) lines.
    log: [[String; 2]; 7],
    // Not in 1.x's answers, so last, as in `ViewRow`.
    /// The names of the tracks that left, and whether those that stayed changed order (`line::Changes`).
    removed: Vec<String>,
    reordered: bool,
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
    settings: Settings,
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
    fn library_path(&self) -> Option<String> {
        self.settings.library_path().map(String::from)
    }

    fn library_key(&self) -> String {
        format!(
            "{}:{}",
            self.settings.library_id(),
            self.settings.library_path().unwrap_or("")
        )
    }

    fn kind(&self) -> Box<dyn Kind> {
        (self.kinds)(self.settings.library_id())
    }

    /// Each program names its cue slots its own way ("Hot cue A" in rekordbox, "Intro start" in Mixxx). A map naming
    /// slots the chosen library lacks would time every track as cueless, so it becomes the library's default.
    fn fit_cue_map(&mut self) {
        let names = self.kind().cue_names();
        let fits = self.settings.cue_map.iter().all(|n| names.contains(&n.as_str()));
        if !names.is_empty() && !fits {
            self.settings.cue_map = std::array::from_fn(|i| names[i].to_string());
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
        let rows = engine::split_entries(&self.tracks).tracks;
        let lines = self.lines();
        // a hand-edited line that isn't an object is left alone, as 1.x did
        let Some(saved) = lines.get(playlist_id).filter(|v| v.is_object()) else {
            return (None, None);
        };
        match line::place(saved, &rows) {
            Placed::Cut(cut) => (Some(cut), None),
            Placed::Gone(name) => {
                lines.shift_remove(playlist_id); // shift, not swap: the file keeps the other lines in their order
                (None, Some(name))
            }
        }
    }

    /// Everything the main screen draws for a set end; `cut` None means the ----- default.
    fn view(&self, cut: Option<i64>) -> View {
        let (entries, timed, timing) = engine::time_playlist(&self.tracks, &self.settings.engine(), cut);
        let target = self.settings.target();
        let est = engine::estimate(&timing, target);
        let in_set = timing.rows.len();
        // A row's start doesn't depend on where the set ends, so every row gets one: the page can show the times of
        // rows a drag brings into the set before this call answers. `end` (after the outgoing overlap) is in-set only.
        let everything = engine::time_set(&timed);
        // The set's own crossing track when it has one, so `fill` agrees with `need`; else the tracks below the line.
        let fill = [&est, &engine::estimate(&everything, target)]
            .into_iter()
            .find(|e| !e.approximate())
            .and_then(|e| e.need);
        let notation = self.settings.key_notation;
        let rows: Vec<ViewRow> = timed
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let before = i.checked_sub(1).map(|b| &timed[b].track);
                let tempo = before.and_then(|b| engine::tempo_jump(b.bpm, t.track.bpm));
                ViewRow {
                    name: engine::display_name(&t.track),
                    start: everything.rows[i].start,
                    end: timing.rows.get(i).map(|r| r.end),
                    why: t.why.clone(),
                    note: t.note.map(Note::key),
                    short: t.note.map_or("", Note::short),
                    key: t.track.key.map_or(String::new(), |k| k.name(notation)),
                    bpm: t.track.bpm,
                    key_jump: before
                        .and_then(|b| Some(engine::key_jump(b.key?, t.track.key?)))
                        .map(Jump::key),
                    tempo_jump: tempo.map(|j| j.jump.key()),
                    tempo_step: tempo.map(|j| j.step),
                    jump: before.map_or(String::new(), |b| engine::jump_why(b, &t.track, notation)),
                    mix_in: i.checked_sub(1).map(|b| everything.rows[b].overlap),
                }
            })
            .collect();
        let mut notes: Vec<NoteRow> = rows[..in_set]
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                Some(NoteRow {
                    num: (i + 1).to_string(),
                    name: r.name.clone(),
                    why: r.why.clone(),
                    note: r.note?,
                    short: r.short,
                })
            })
            .collect();
        notes.extend(entries.ignored_markers.iter().map(|n| NoteRow {
            num: "–".into(),
            name: format!("Second ----- after track {n}"),
            why: engine::SECOND_END.into(),
            note: Note::SecondEnd.key(),
            short: Note::SecondEnd.short(),
        }));
        View {
            rows,
            count: entries.tracks.len(),
            cut: in_set,
            default_cut: entries.default_cut,
            has_marker: self.tracks.iter().any(|t| engine::is_set_end(&t.title)),
            total: timing.total,
            upper: timing.upper_bound,
            per: timing.per_track(),
            target,
            need: est.need,
            crosses_at: est.crosses_at,
            more: est.more,
            notes,
            fill,
        }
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
        let mut settings = Settings::load(store.section("settings"));
        if demo {
            settings.library = Some(LibraryChoice {
                id: DemoKind::ID.into(),
                path: None,
            });
            settings.setup_done = true;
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

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    // --- setup and settings ------------------------------------------------------------------------------------------

    /// What the page needs to draw its first screen.
    pub fn start(&self) -> ApiResult {
        let state = self.lock();
        let libraries = libraries::available(state.settings.library.as_ref());
        let version = env!("CARGO_PKG_VERSION");
        Ok(json!({"os": OS, "settings": state.settings.to_json(), "libraries": libraries, "version": version}))
    }

    pub fn libraries(&self) -> ApiResult {
        Ok(Value::Array(libraries::available(
            self.lock().settings.library.as_ref(),
        )))
    }

    /// Only this writes the file's settings section: until the first change, a file keeps the section it had.
    pub fn save_settings(&self, changes: &Value) -> ApiResult {
        let changes = changes.as_object().ok_or("settings must be an object")?;
        let mut state = self.lock();
        state.settings.apply(changes)?;
        state.fit_cue_map();
        let settings = state.settings.to_json();
        state.store.data.insert("settings".into(), settings.clone());
        state.save()?;
        let on_top = state.settings.on_top;
        drop(state);
        if changes.contains_key("onTop") {
            self.shell.set_on_top(on_top);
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

    /// The Drives dropdown's list (user, 2026-12-10: left of Settings), read each time it opens.
    pub fn drives(&self) -> ApiResult {
        answer(eject::drives())
    }

    /// Ejects one of the listed drives; any other path is refused, as it came from the page.
    pub fn eject_drive(&self, path: &str) -> ApiResult {
        let drive = eject::drives().into_iter().find(|d| d.path.as_os_str() == path);
        self.shell.eject(&drive.ok_or_else(|| format!("no drive {path}"))?);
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
        let changes = if state.playlist_id.as_deref() == Some(id) {
            line::compare(&state.tracks, &tracks)
        } else {
            line::Changes::default()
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
        let view = state.view(cut);
        let set_ends = if view.has_marker {
            format!("after {}", view.default_cut)
        } else {
            "at the end".into()
        };
        let log = [
            ["library".into(), snap.software],
            [source, "open".into()],
            ["playlist".into(), name],
            ["tracks".into(), view.count.to_string()],
            ["timing notes".into(), view.notes.len().to_string()],
            ["set ends".into(), set_ends],
            ["total".into(), engine::fmt(view.total)],
        ];
        answer(PlaylistRead {
            view,
            playlists: playlists_json(&snap.playlists),
            changed: changes.changed,
            added: changes.added,
            line_reset: reset,
            log,
            removed: changes.removed,
            reordered: changes.reordered,
        })
    }

    // --- the set-end line --------------------------------------------------------------------------------------------

    /// Remember where the user put the line in the current playlist; null or the ----- default forgets it.
    pub fn set_line(&self, cut: Option<i64>) -> ApiResult {
        let mut state = self.lock();
        let Some(playlist_id) = state.playlist_id.clone() else {
            return Ok(Value::Null); // nothing shown yet: nothing to remember
        };
        let line = line::to_save(cut, &engine::split_entries(&state.tracks));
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
        answer(self.lock().view(cut))
    }

    /// Copy the set's tracklist and return how many lines it has.
    pub fn copy_tracklist(&self, cut: Option<i64>) -> ApiResult {
        let state = self.lock();
        let (_, _, timing) = engine::time_playlist(&state.tracks, &state.settings.engine(), cut);
        let text = engine::tracklist(&timing, state.settings.numbered);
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
        "start" | "libraries" | "reset_window_size" | "open_releases" | "first_read" | "open_library" | "check"
        | "drives" => 0,
        "save_settings" | "choose_file" | "read_playlist" | "set_line" | "view" | "copy_tracklist" | "eject_drive" => 1,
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
        "drives" => api.drives(),
        "eject_drive" => api.eject_drive(arg.as_str().ok_or("eject_drive needs a drive's path")?),
        _ => unreachable!("every name with an arity has a call"),
    }
}
