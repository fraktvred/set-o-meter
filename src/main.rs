//! `set-o-meter`: the window, its flags, and the bridge the page calls. (app.py: main, self_check)
//!
//! The page is unchanged from the Python app: it calls `window.pywebview.api.<method>(...args)`. The shim below
//! defines that as one Tauri command, `api`, which hands the call to `api::dispatch` on a worker thread.

// A release on Windows opens no console window beside its own; 1.x's windowed build didn't either.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::Value;
use set_o_meter::api::{dispatch, Api, Shell};
use set_o_meter::readers::base::FileFilter;
use set_o_meter::store::default_path;
use std::sync::Arc;
use tauri::{AppHandle, LogicalSize, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// The page's size, the design's pocket size; the title bar comes on top.
const POCKET: (f64, f64) = (400.0, 820.0);
/// pywebview's minimum, 400 × 560, included the 28 px title bar.
const MIN_PAGE: (f64, f64) = (400.0, 532.0);

/// pywebview's bridge, as the page calls it. invoke's promise rejects with the error's text, as a Python exception
/// rejected pywebview's.
const SHIM: &str = r#"
window.pywebview = {api: new Proxy({}, {get: (_, method) => (...args) =>
  window.__TAURI__.core.invoke('api', {method, args})})};
"#;

/// What pywebview's customize.js did to every page (text_select, zoomable and draggable off): no text cursor, no
/// pinch or ctrl-wheel zoom, no dragging images and links out.
const CUSTOMIZE: &str = r#"
window.addEventListener('DOMContentLoaded', () => {
  const css = document.createElement('style');
  css.textContent = 'body {-webkit-user-select: none; user-select: none; cursor: default;}';
  document.head.appendChild(css);
  document.body.addEventListener('touchstart', e => {
    if (e.touches.length > 1 || e.targetTouches.length > 1) {
      e.preventDefault(); e.stopPropagation(); e.stopImmediatePropagation();
    }
  }, {passive: false});
  window.addEventListener('wheel', e => { if (e.ctrlKey) e.preventDefault(); }, {passive: false});
  document.addEventListener('dragstart', e => {
    if (e.target.tagName === 'IMG' || e.target.tagName === 'A') e.preventDefault();
  });
});
"#;

/// pywebview showed no right-click menu outside `--debug` (an emptied menu on macOS, none on Windows and Qt).
const NO_CONTEXT_MENU: &str = "window.addEventListener('contextmenu', e => e.preventDefault());";

const USAGE: &str = "usage: set-o-meter [--demo] [--debug]

Shows how long a DJ playlist plays as a mixed set.

  --demo   open an invented library instead of yours
  --debug  allow the web inspector";

/// `async`: calls run on worker threads, as pywebview's did. On the main thread a read would freeze the startup
/// sequence and the file dialog would deadlock.
#[tauri::command(async)]
fn api(method: String, args: Vec<Value>, api: tauri::State<Arc<Api>>) -> Result<Value, String> {
    dispatch(&api, &method, &args)
}

/// What the window does for the API.
struct Window(AppHandle);

impl Window {
    fn main(&self) -> Option<WebviewWindow> {
        self.0.get_webview_window("main")
    }
}

impl Shell for Window {
    fn set_on_top(&self, on: bool) {
        if let Some(w) = self.main() {
            set_on_top(&w, on);
        }
    }

    fn reset_size(&self) {
        if let Some(w) = self.main() {
            let _ = w.set_size(LogicalSize::new(POCKET.0, POCKET.1));
        }
    }

    fn pick_file(&self, filters: &[FileFilter]) -> Option<String> {
        let mut dialog = self.0.dialog().file();
        for f in filters {
            dialog = dialog.add_filter(f.name, f.extensions);
        }
        let path = dialog.blocking_pick_file()?.into_path().ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    fn copy(&self, text: &str) -> Result<(), String> {
        self.0.clipboard().write_text(text).map_err(|e| e.to_string())
    }

    fn open_url(&self, url: &str) {
        let _ = self.0.opener().open_url(url, None::<&str>);
    }

    fn eval(&self, js: &str) {
        if let Some(w) = self.main() {
            let _ = w.eval(js);
        }
    }
}

/// pywebview kept an on-top window at macOS's status level, above other apps' floating panels; Tauri's is the
/// floating level, so macOS sets the level itself.
fn set_on_top(w: &WebviewWindow, on: bool) {
    #[cfg(target_os = "macos")]
    {
        let w2 = w.clone();
        let _ = w.run_on_main_thread(move || {
            use objc2_app_kit::{NSNormalWindowLevel, NSStatusWindowLevel, NSWindow};
            if let Ok(ns) = w2.ns_window() {
                // SAFETY: Tauri's own NSWindow, on the main thread, alive while `w2` is.
                let ns = unsafe { &*(ns as *const NSWindow) };
                ns.setLevel(if on { NSStatusWindowLevel } else { NSNormalWindowLevel });
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = w.set_always_on_top(on);
}

/// tauri.conf.json and the embedded page. The macro may expand only once in a binary (it defines a symbol).
fn context() -> tauri::Context {
    tauri::generate_context!()
}

/// `--check`, the release build's smoke test: the SQLCipher library is linked and the page is embedded. No window
/// opens.
fn self_check() -> Result<(), String> {
    let db = rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA key = 'check'; CREATE TABLE t (x); INSERT INTO t VALUES (1);")
        .map_err(|e| e.to_string())?;
    let cipher: String = db
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .map_err(|e| format!("no SQLCipher: {e}"))?;
    if cipher.is_empty() {
        return Err("no SQLCipher".into());
    }
    if context().assets().get(&"index.html".into()).is_none() {
        return Err("the page is missing".into());
    }
    Ok(())
}

/// The Drives menu (macOS): "Eject" for each mounted volume, forcing it past rekordbox (`eject.rs`). It sits in the
/// menu bar, not the page, so the page keeps the agreed design (user, 2026-12-10).
#[cfg(target_os = "macos")]
mod drives {
    use set_o_meter::eject;
    use std::path::{Path, PathBuf};
    use tauri::menu::{Menu, MenuEvent, MenuItem, Submenu};
    use tauri::AppHandle;
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    const EJECT: &str = "eject:";

    pub fn add(app: &AppHandle) -> tauri::Result<()> {
        use notify::Watcher as _;
        let menu = Menu::default(app)?;
        let drives = Submenu::new(app, "Drives", true)?;
        // before Window and Help, where macOS puts an app's own menus
        menu.insert(&drives, menu.items()?.len().saturating_sub(2))?;
        app.set_menu(menu)?;
        fill(app, &drives);
        let (app, drives) = (app.clone(), drives.clone());
        if let Ok(mut watcher) = notify::recommended_watcher(move |_| fill(&app, &drives)) {
            if watcher
                .watch(Path::new("/Volumes"), notify::RecursiveMode::NonRecursive)
                .is_ok()
            {
                std::mem::forget(watcher); // mounting a drive adds a folder there; watch for the app's whole life
            }
        }
        Ok(())
    }

    fn fill(app: &AppHandle, drives: &Submenu<tauri::Wry>) {
        for item in drives.items().unwrap_or_default() {
            let _ = drives.remove(&item);
        }
        let volumes = eject::volumes();
        if volumes.is_empty() {
            if let Ok(none) = MenuItem::new(app, "No drives", false, None::<&str>) {
                let _ = drives.append(&none);
            }
        }
        for volume in volumes {
            let text = format!("Eject “{}”", name(&volume));
            if let Ok(item) = MenuItem::with_id(app, format!("{EJECT}{}", volume.display()), text, true, None::<&str>) {
                let _ = drives.append(&item);
            }
        }
    }

    pub fn on_event(app: &AppHandle, event: MenuEvent) {
        if let Some(volume) = event.id().as_ref().strip_prefix(EJECT) {
            let (app, volume) = (app.clone(), PathBuf::from(volume));
            // diskutil and the dialogs block: off the main thread
            std::thread::spawn(move || eject_drive(&app, &volume));
        }
    }

    /// Ejects as Finder does; if programs hold the volume, forces it after asking, unless one is writing now.
    fn eject_drive(app: &AppHandle, volume: &Path) {
        let name = name(volume);
        let tell = |text: String| {
            app.dialog()
                .message(text)
                .title(format!("Can't eject “{name}”"))
                .kind(MessageDialogKind::Warning)
                .blocking_show();
        };
        let Err(reason) = eject::eject(volume) else {
            return;
        };
        let open = eject::open_files(volume);
        // held by something lsof can't see (another user's process): don't force past it
        if open.is_empty() {
            return tell(reason);
        }
        let busy = |open: &[eject::OpenFile]| {
            let writing = eject::being_written(open);
            (!writing.is_empty()).then(|| {
                format!(
                    "A program is writing to it. Wait until it's done, then try again.\n\n{}",
                    eject::describe(&writing)
                )
            })
        };
        if let Some(text) = busy(&open) {
            return tell(text);
        }
        // Lead with the reassurance: a file list made an idle rekordbox look busy (user, 2026-12-10).
        let who = eject::programs(&open);
        let (keeps, isnt) = if who.contains(" and ") {
            ("keep", "aren't")
        } else {
            ("keeps", "isn't")
        };
        let text = format!(
            "{who} {keeps} files open on it but {isnt} using them, so it's safe to eject. Nothing on it is lost.\n\n\
             A track from it that is still playing stops."
        );
        let go = app
            .dialog()
            .message(text)
            .title(format!("Eject “{name}”?"))
            .buttons(MessageDialogButtons::OkCancelCustom("Eject".into(), "Cancel".into()))
            .blocking_show();
        if go {
            // an export may have started while the dialog was open
            if let Some(text) = busy(&eject::open_files(volume)) {
                return tell(text);
            }
            if let Err(reason) = eject::force_eject(volume) {
                tell(reason);
            }
        }
    }

    fn name(volume: &Path) -> String {
        volume
            .file_name()
            .map_or_else(|| volume.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

fn run(demo: bool, debug: bool) {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.on_menu_event(drives::on_event);
    builder
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![api])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            drives::add(app.handle())?;
            // the demo never saves
            let store = if demo { None } else { Some(default_path()) };
            let api = Api::new(demo, store, Box::new(Window(app.handle().clone())));
            let on_top = api.settings().on_top;
            app.manage(api);
            let mut script = format!("{SHIM}{CUSTOMIZE}");
            if !debug {
                script.push_str(NO_CONTEXT_MENU);
            }
            let w = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Set-o-meter")
                .inner_size(POCKET.0, POCKET.1)
                .min_inner_size(MIN_PAGE.0, MIN_PAGE.1)
                .background_color(tauri::window::Color(0x14, 0x18, 0x1f, 0xff))
                .initialization_script(script)
                .disable_drag_drop_handler()
                .devtools(debug)
                // Windows: F5, Ctrl+R, Ctrl+F, Ctrl+P reach only the page, as pywebview set WebView2 up
                .browser_accelerator_keys(debug)
                .build()?;
            // Tauri builds every macOS window with a full-size content view (tauri#10225), so its inner size includes
            // the title bar and the page would get 788 of 820. Without the flag the page gets the full 400 × 820.
            #[cfg(target_os = "macos")]
            {
                use objc2_app_kit::{NSWindow, NSWindowStyleMask};
                // SAFETY: Tauri's own NSWindow, on the main thread (setup runs there), alive while `w` is.
                let ns = unsafe { &*(w.ns_window()? as *const NSWindow) };
                ns.setStyleMask(ns.styleMask() & !NSWindowStyleMask::FullSizeContentView);
                w.set_size(LogicalSize::new(POCKET.0, POCKET.1))?;
            }
            if on_top {
                set_on_top(&w, true);
            }
            Ok(())
        })
        .run(context())
        .expect("the window failed to open");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    if args.first().map(String::as_str) == Some("--preview") {
        let port = args.get(1).and_then(|p| p.parse().ok()).unwrap_or(8765);
        if let Err(e) = set_o_meter::preview::serve(port) {
            eprintln!("preview: {e}");
            std::process::exit(1);
        }
        return;
    }
    if flag("-h") || flag("--help") {
        println!("{USAGE}");
        return;
    }
    if let Some(bad) = args
        .iter()
        .find(|a| !["--demo", "--debug", "--check"].contains(&a.as_str()))
    {
        eprintln!("{USAGE}\n\nset-o-meter: unrecognized argument: {bad}");
        std::process::exit(2);
    }
    if flag("--check") {
        if let Err(e) = self_check() {
            eprintln!("check: {e}");
            std::process::exit(1);
        }
        return;
    }
    run(flag("--demo"), flag("--debug"));
}
