//! Replays every call the Python app answered in tests/golden/api.json (made by make_golden.py) and compares the
//! answers: numbers within 1e-9, everything else exactly, keys in the same order. The transcript that moves the line
//! must also leave the state file 1.1.0 left, byte for byte.

use serde_json::Value;
use set_o_meter::api::{dispatch, Api, Shell};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Records what would have been copied, as make_golden.py did.
struct Recorder(Arc<Mutex<Vec<String>>>);

impl Shell for Recorder {
    fn copy(&self, text: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(text.to_string());
        Ok(())
    }
}

/// What 1.x never answered, wherever it sits: the row fields for key, BPM, the jumps and the mixes between tracks (left
/// out of every `rows`), the settings for them, what a reload found gone or moved, and where the line would fill the target
/// (names nothing else uses).
fn without_new_fields(answer: &mut Value) {
    const NEW_ROW: [&str; 7] = ["key", "bpm", "keyJump", "tempoJump", "tempoStep", "jump", "mixIn"];
    const NEW_ANYWHERE: [&str; 5] = ["showKeyBpm", "keyNotation", "removed", "reordered", "fill"];
    match answer {
        Value::Object(map) => {
            if let Some(Value::Array(rows)) = map.get_mut("rows") {
                for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                    NEW_ROW.iter().for_each(|k| {
                        row.shift_remove(*k);
                    });
                }
            }
            NEW_ANYWHERE.iter().for_each(|k| {
                map.shift_remove(*k);
            });
            map.values_mut().for_each(without_new_fields);
        }
        Value::Array(items) => items.iter_mut().for_each(without_new_fields),
        _ => {}
    }
}

/// make_golden.py's `trim`: machine-dependent fields left out, and the fields 1.x didn't have.
fn trim(method: &str, mut answer: Value) -> Value {
    without_new_fields(&mut answer);
    const STABLE: [&str; 6] = ["id", "name", "sub", "ready", "picked", "cueNames"];
    let rows = |v: &Value| -> Value {
        v.as_array()
            .unwrap()
            .iter()
            .map(|row| Value::Object(STABLE.iter().map(|k| (k.to_string(), row[*k].clone())).collect()))
            .collect()
    };
    match method {
        "libraries" => rows(&answer),
        "start" => serde_json::json!({"settings": answer["settings"], "libraries": rows(&answer["libraries"])}),
        "open_library" => {
            let mut answer = answer;
            if let Some(map) = answer.as_object_mut() {
                map.shift_remove("seconds");
            }
            answer
        }
        _ => answer,
    }
}

fn same(got: &Value, want: &Value, at: &str) -> Result<(), String> {
    match (got, want) {
        (Value::Number(g), Value::Number(w)) => {
            let (g, w) = (g.as_f64().unwrap(), w.as_f64().unwrap());
            if (g - w).abs() <= 1e-9 * w.abs().max(1.0) {
                Ok(())
            } else {
                Err(format!("{at}: {g} != {w}"))
            }
        }
        (Value::Array(g), Value::Array(w)) => {
            if g.len() != w.len() {
                return Err(format!("{at}: {} items, want {}", g.len(), w.len()));
            }
            g.iter()
                .zip(w)
                .enumerate()
                .try_for_each(|(i, (g, w))| same(g, w, &format!("{at}[{i}]")))
        }
        (Value::Object(g), Value::Object(w)) => {
            if !g.keys().eq(w.keys()) {
                return Err(format!(
                    "{at}: keys {:?}, want {:?}",
                    g.keys().collect::<Vec<_>>(),
                    w.keys().collect::<Vec<_>>()
                ));
            }
            g.iter()
                .zip(w.values())
                .try_for_each(|((k, g), w)| same(g, w, &format!("{at}.{k}")))
        }
        _ if got == want => Ok(()),
        _ => Err(format!("{at}: {got} != {want}")),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "set-o-meter-golden-{}-{}",
        std::process::id(),
        name.replace(' ', "-")
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("state.json")
}

#[test]
fn every_answer_matches_the_python_app() {
    let transcripts: Vec<Value> = serde_json::from_str(include_str!("golden/api.json")).unwrap();
    assert_eq!(transcripts.len(), 7);
    let mut calls = 0;
    for t in &transcripts {
        let name = t["name"].as_str().unwrap();
        let copied = Arc::new(Mutex::new(Vec::new()));
        let shell = Box::new(Recorder(copied.clone()));
        let path = scratch(name);
        let api = if t["demo"] == true {
            Api::new(true, None, shell)
        } else {
            if !t["state"].is_null() {
                std::fs::write(&path, serde_json::to_string(&t["state"]).unwrap()).unwrap();
            }
            Api::new(false, Some(path.clone()), shell)
        };
        for (i, step) in t["steps"].as_array().unwrap().iter().enumerate() {
            let method = step["method"].as_str().unwrap();
            let args = step["args"].as_array().unwrap();
            let at = format!("{name} #{i} {method}({})", serde_json::to_string(args).unwrap());
            let answer = dispatch(&api, method, args).unwrap_or_else(|e| panic!("{at}: {e}"));
            same(&trim(method, answer), &step["answer"], &at).unwrap();
            if method == "copy_tracklist" {
                assert_eq!(
                    copied.lock().unwrap().pop().as_ref(),
                    step["copied"].as_str().map(String::from).as_ref(),
                    "{at}"
                );
            }
            calls += 1;
        }
        if name == "moving the line" {
            // line ends aside: \r\n on Windows, as Python wrote them there; git may check out either
            let left = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            assert_eq!(
                left,
                include_str!("golden/state-1.1.0.json").replace("\r\n", "\n"),
                "the state file it leaves"
            );
        }
    }
    assert_eq!(calls, 432);
}
