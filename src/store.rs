//! What Set-o-meter keeps between launches, in one JSON file in the OS's settings folder. (store.py)
//!
//! Never anything from the library itself beyond ids and a display name for the set-end line's notice. The file is
//! kept as a JSON tree in its own key order (serde_json's `preserve_order`), so a hand-edited or newer file keeps the
//! keys this version doesn't know, and a 1.x file is written back byte for byte as 1.x wrote it.

use serde_json::{Map, Value};
use std::io;
use std::path::PathBuf;

/// The same file as 1.x, not Tauri's identifier-based folder: settings and saved lines survive the update.
pub fn default_path() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_default();
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else if cfg!(windows) {
        env("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"))
    } else {
        env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"))
    };
    base.join("Set-o-meter").join("state.json")
}

/// `path` None keeps everything in memory: the demo, the preview and the tests never touch the real file.
pub struct Store {
    path: Option<PathBuf>,
    pub data: Map<String, Value>,
}

impl Store {
    pub fn new(path: Option<PathBuf>) -> Self {
        // A broken file starts over; the next save replaces it.
        let data = match path.as_deref().map(std::fs::read_to_string) {
            Some(Ok(text)) => match serde_json::from_str(&text) {
                Ok(Value::Object(map)) => map,
                _ => Map::new(),
            },
            _ => Map::new(),
        };
        Store { path, data }
    }

    pub fn section(&mut self, name: &str) -> &mut Map<String, Value> {
        let value = self.data.entry(name).or_insert(Value::Null);
        if !value.is_object() {
            *value = Value::Object(Map::new());
        }
        value.as_object_mut().expect("just made an object")
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let tmp = path.with_extension("tmp");
        let text = to_text(&self.data);
        // Python wrote the file in text mode, so on Windows each line ended in \r\n (JSON strings hold no raw newline)
        #[cfg(windows)]
        let text = String::from_utf8(text)
            .expect("serde_json writes UTF-8")
            .replace('\n', "\r\n");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path) // atomic: a crash mid-write never leaves half a file
    }
}

/// As Python's `json.dumps(data, indent=1, ensure_ascii=False)`.
fn to_text(data: &Map<String, Value>) -> Vec<u8> {
    use serde::Serialize;
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut out, serde_json::ser::PrettyFormatter::with_indent(b" "));
    data.serialize(&mut ser).expect("a JSON tree always serializes");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("Set-o-meter").join("state.json")
    }

    #[test]
    fn a_1_1_0_state_file_is_written_back_byte_for_byte() {
        // as the Python app wrote it on macOS; git may check it out with \r\n on Windows
        let golden = include_str!("../tests/golden/state-1.1.0.json").replace("\r\n", "\n");
        let path = scratch("golden");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &golden).unwrap();
        let store = Store::new(Some(path.clone()));
        assert_eq!(store.data["libraries"]["demo:"]["lastPlaylist"], "4");
        store.save().unwrap();
        let written = if cfg!(windows) {
            golden.replace('\n', "\r\n")
        } else {
            golden
        };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn a_broken_or_odd_file_starts_over() {
        let path = scratch("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for text in ["{not json", "[1, 2]", "\"text\""] {
            std::fs::write(&path, text).unwrap();
            assert!(Store::new(Some(path.clone())).data.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_section_that_is_not_an_object_becomes_one_in_place() {
        let mut store = Store::new(None);
        store.data.insert("settings".into(), Value::from(7));
        store.data.insert("libraries".into(), Value::Null);
        store.section("settings").insert("target".into(), Value::from(90));
        let keys: Vec<&String> = store.data.keys().collect();
        assert_eq!(keys, ["settings", "libraries"]);
        assert_eq!(store.data["settings"]["target"], 90);
        store.save().unwrap(); // no path: nothing written
    }
}
