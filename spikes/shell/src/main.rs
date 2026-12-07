//! Spike S1: does the unchanged page run in a Tauri 2 window as it does in pywebview's? The answers come from the
//! golden files (the demo library), so this checks the shell only: page size, fonts, the bridge's speed, focus, keys.
//!
//! `SPIKE_REPORT=1 cargo run` prints the page's measurements after the startup sequence and exits.

use serde_json::{json, Value};
use std::sync::Mutex;
use tauri::{LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder};

const GOLDEN: &str = include_str!("../../../tests/golden/api.json");

/// pywebview's bridge, as the page calls it: window.pywebview.api.<method>(...args) becomes the `api` command.
const SHIM: &str = r#"
window.pywebview = {api: new Proxy({}, {get: (_, method) => (...args) =>
  window.__TAURI__.core.invoke('api', {method, args})})};
"#;

/// Measures the page once the startup sequence is over, then reports to Rust.
const REPORT: &str = r#"
window.__events = {focus: 0, blur: 0};
window.addEventListener('focus', () => __events.focus++);
window.addEventListener('blur', () => __events.blur++);
const wait = ms => new Promise(r => setTimeout(r, ms));
window.addEventListener('load', () => setTimeout(async () => {
  const inv = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
  await window.pywebview.api.save_settings({onTop: true});
  await inv('spike_resize', {w: 460, h: 700}); await wait(400);
  const resized = [innerWidth, innerHeight, document.getElementById('resetSize').hidden];
  await window.pywebview.api.reset_window_size(); await wait(400);
  const reset = [innerWidth, innerHeight, document.getElementById('resetSize').hidden];
  await inv('spike_focus_away'); await wait(2500);
  const times = [];
  for (let i = 0; i < 300; i++) {
    const t = performance.now();
    await window.pywebview.api.view(5 + (i % 7));
    times.push(performance.now() - t);
  }
  times.sort((a, b) => a - b);
  const fonts = [...document.fonts].map(f => f.family + ' ' + f.status);
  window.__TAURI__.core.invoke('report', {data: {
    inner: [innerWidth, innerHeight], pocketPage: S.pocketPage, dpr: devicePixelRatio,
    resetSizeHidden: document.getElementById('resetSize').hidden,
    fonts, interWidth: (() => { const c = document.createElement('canvas').getContext('2d');
      c.font = '12px Inter'; const a = c.measureText('Set-o-meter 1:11:56').width;
      c.font = '12px sans-serif'; return [a, c.measureText('Set-o-meter 1:11:56').width]; })(),
    viewMs: {p50: times[150], p95: times[285], max: times[299]},
    total: document.getElementById('total').textContent, focused: document.hasFocus(),
    resized, reset, events: __events,
  }});
}, 4000));
"#;

struct Golden {
    calls: Vec<Value>,
    settings: Mutex<Value>,
    playlist: Mutex<String>,
}

impl Golden {
    fn load() -> Self {
        let all: Vec<Value> = serde_json::from_str(GOLDEN).unwrap();
        let calls = all[0]["steps"].as_array().unwrap().clone();
        let settings = calls[0]["answer"]["settings"].clone();
        Golden {
            calls,
            settings: Mutex::new(settings),
            playlist: Mutex::new(String::new()),
        }
    }

    fn find(&self, method: &str, test: impl Fn(&Value) -> bool) -> Option<&Value> {
        self.calls
            .iter()
            .find(|c| c["method"] == method && test(&c["args"]))
            .map(|c| &c["answer"])
    }

    /// A drag asks for every set end; the golden file holds a few per playlist, so take the nearest and relabel it.
    fn view(&self, cut: &Value) -> Value {
        let pid = self.playlist.lock().unwrap().clone();
        let mut after_read = false;
        let mut best: Option<Value> = None;
        for c in &self.calls {
            if c["method"] == "read_playlist" {
                after_read = c["args"][0] == pid.as_str();
            } else if after_read && c["method"] == "view" {
                let want = cut.as_f64().unwrap_or(0.0);
                let have = c["args"][0].as_f64().unwrap_or(0.0);
                let better = best
                    .as_ref()
                    .is_none_or(|b| (b["cut"].as_f64().unwrap() - want).abs() > (have - want).abs());
                if better {
                    best = Some(c["answer"].clone());
                }
            }
        }
        let mut v = best.unwrap_or(Value::Null);
        if let Some(n) = cut.as_f64() {
            let n = n.min(v["count"].as_f64().unwrap_or(0.0));
            v["cut"] = json!(n);
        }
        v
    }
}

#[tauri::command(async)]
fn api(
    method: String,
    args: Vec<Value>,
    golden: tauri::State<Golden>,
    window: tauri::WebviewWindow,
) -> Result<Value, String> {
    let arg = args.first().cloned().unwrap_or(Value::Null);
    Ok(match method.as_str() {
        "start" => json!({"os": "mac", "settings": *golden.settings.lock().unwrap(),
                          "libraries": golden.find("libraries", |_| true).unwrap()}),
        "libraries" => golden.find("libraries", |_| true).unwrap().clone(),
        "first_read" => json!(true),
        "open_library" => {
            let mut v = golden.find("open_library", |_| true).unwrap().clone();
            v["seconds"] = json!(0.3);
            v
        }
        "read_playlist" => {
            *golden.playlist.lock().unwrap() = arg.as_str().unwrap_or("").to_string();
            golden
                .find("read_playlist", |a| a[0] == arg)
                .cloned()
                .unwrap_or(json!({"error": "gone"}))
        }
        "view" => golden.view(&arg),
        "check" => json!({"changed": false, "playlists": null}),
        "set_line" | "open_releases" | "choose_file" => Value::Null,
        "copy_tracklist" => json!(12),
        "save_settings" => {
            let mut s = golden.settings.lock().unwrap();
            for (k, v) in arg.as_object().ok_or("not an object")? {
                s[k] = v.clone();
            }
            if let Some(on) = arg.get("onTop").and_then(Value::as_bool) {
                window.set_always_on_top(on).map_err(|e| e.to_string())?;
            }
            s.clone()
        }
        "reset_window_size" => {
            window
                .set_size(LogicalSize::new(400.0, 820.0))
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        _ => return Err(format!("no such method: {method}")),
    })
}

#[tauri::command]
fn spike_resize(w: f64, h: f64, window: tauri::WebviewWindow) {
    window.set_size(LogicalSize::new(w, h)).unwrap();
}

/// Another app takes the focus, then this window takes it back: the page must see blur, then focus.
#[tauri::command(async)]
fn spike_focus_away(window: tauri::WebviewWindow) {
    std::process::Command::new("osascript")
        .args(["-e", "tell application \"Finder\" to activate"])
        .status()
        .ok();
    std::thread::sleep(std::time::Duration::from_millis(1000));
    window.set_focus().unwrap();
}

#[tauri::command]
fn report(data: Value, window: tauri::WebviewWindow) {
    let scale = window.scale_factor().unwrap();
    let inner = window.inner_size().unwrap().to_logical::<f64>(scale);
    let outer = window.outer_size().unwrap().to_logical::<f64>(scale);
    println!(
        "{}",
        json!({"onTop": window.is_always_on_top().unwrap(), "page": data, "window": {"inner": [inner.width, inner.height],
                                                   "outer": [outer.width, outer.height], "scale": scale}})
    );
    if std::env::var_os("SPIKE_EXIT").is_some() {
        window.app_handle().exit(0);
    }
}

fn main() {
    tauri::Builder::default()
        .manage(Golden::load())
        .invoke_handler(tauri::generate_handler![api, report, spike_resize, spike_focus_away])
        .setup(|app| {
            let mut script = SHIM.to_string();
            if std::env::var_os("SPIKE_REPORT").is_some() {
                script.push_str(REPORT);
            }
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Set-o-meter")
                .inner_size(400.0, 820.0)
                .min_inner_size(400.0, 532.0)
                .background_color(tauri::window::Color(0x14, 0x18, 0x1f, 0xff))
                .initialization_script(script)
                .disable_drag_drop_handler()
                .build()?;
            // Tauri builds every macOS window with a full-size content view (tauri#10225), so its inner size includes
            // the title bar and the page would get 788 of 820. Without the flag the page gets the full 400 × 820.
            #[cfg(target_os = "macos")]
            {
                use objc2_app_kit::{NSWindow, NSWindowStyleMask};
                let w = app.get_webview_window("main").unwrap();
                // SAFETY: Tauri's own NSWindow, on the main thread (setup runs there), alive while `w` is.
                let ns = unsafe { &*(w.ns_window()? as *const NSWindow) };
                ns.setStyleMask(ns.styleMask() & !NSWindowStyleMask::FullSizeContentView);
                w.set_size(LogicalSize::new(400.0, 820.0))?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the window failed");
}
