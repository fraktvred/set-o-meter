//! The set-end line the user moved, and the row keys it is saved by. (app.py: occurrences, compare, the line in
//! `_saved_line` and `set_line`)
//!
//! A moved line is saved as the track it follows, not as a position, so it follows that track when the playlist is
//! reordered: `{"id": track key, "nth": which occurrence of it, "name": its title}` (a playlist may hold a track
//! twice). The line on the ----- default is never saved. Rows here are the playlist's tracks without its -----
//! markers (`engine::split_entries`), and a cut is how many of them the set holds.

use crate::engine::{split_entries, Entries};
use crate::readers::base::Track;
use serde_json::{json, Value};
use std::collections::HashMap;

/// Each row's key: (track id, which occurrence of that id). A track without an id is keyed by artist and title.
pub fn keys(rows: &[Track]) -> Vec<(String, u64)> {
    let mut seen = HashMap::new();
    rows.iter()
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

/// Rows of `after` whose cues changed since `before`, and rows that are new; both are a playlist's tracks as read.
/// Other edits (length, BPM, title) still change the numbers but aren't named: the note says "new cues on tracks …".
pub fn compare(before: &[Track], after: &[Track]) -> (Vec<usize>, Vec<usize>) {
    let (before, after) = (split_entries(before).tracks, split_entries(after).tracks);
    let by_key: HashMap<_, _> = keys(&before).into_iter().zip(&before).collect();
    let (mut changed, mut added) = (Vec::new(), Vec::new());
    for (i, (key, t)) in keys(&after).into_iter().zip(&after).enumerate() {
        match by_key.get(&key) {
            None => added.push(i),
            Some(old) if old.cues != t.cues => changed.push(i),
            Some(_) => {}
        }
    }
    (changed, added)
}

/// Where a saved line puts the set end in the playlist as it is now.
#[derive(Debug, PartialEq)]
pub enum Placed {
    /// After this many rows.
    Cut(i64),
    /// Its track left the playlist: the line goes back to the default, and the page names the track once.
    Gone(String),
}

/// A saved line in the playlist's rows. The file may be hand-edited, so `nth` is matched as a number of any form.
pub fn place(saved: &Value, rows: &[Track]) -> Placed {
    let found = keys(rows).iter().position(|(id, nth)| {
        saved.get("id").and_then(Value::as_str) == Some(id.as_str())
            && saved.get("nth").and_then(Value::as_f64) == Some(*nth as f64)
    });
    match found {
        Some(i) => Placed::Cut(i as i64 + 1),
        None => Placed::Gone(saved.get("name").map_or_else(String::new, py_str)),
    }
}

/// What to save for a line the user put at `cut`; None forgets the line: no cut, the ----- default, or a cut outside
/// the rows.
pub fn to_save(cut: Option<i64>, entries: &Entries) -> Option<Value> {
    let cut = cut.filter(|&c| c != entries.default_cut as i64 && 0 < c && c as usize <= entries.tracks.len())?;
    let i = cut as usize - 1;
    let (id, nth) = keys(&entries.tracks).swap_remove(i);
    Some(json!({"id": id, "nth": nth, "name": entries.tracks[i].title}))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, title: &str) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: "Invented".into(),
            ..Track::default()
        }
    }

    /// a, b, a again, -----, c
    fn rows() -> Vec<Track> {
        vec![
            track("1", "a"),
            track("2", "b"),
            track("1", "a"),
            track("", "-----"),
            track("", "c"),
        ]
    }

    #[test]
    fn a_repeated_track_is_told_apart_by_its_occurrence() {
        let entries = split_entries(&rows());
        let got = keys(&entries.tracks);
        let want = [("1", 1), ("2", 1), ("1", 2), ("Invented/c", 1)].map(|(k, n)| (k.to_string(), n));
        assert_eq!(got, want);
    }

    #[test]
    fn a_line_saved_after_a_track_finds_it_again_after_a_reorder() {
        let no_marker: Vec<Track> = rows().into_iter().filter(|t| t.title != "-----").collect();
        let entries = split_entries(&no_marker);
        let saved = to_save(Some(3), &entries).unwrap(); // after the second "a"
        assert_eq!(saved, json!({"id": "1", "nth": 2, "name": "a"}));
        let reordered = vec![track("1", "a"), track("1", "a"), track("2", "b"), track("", "c")];
        assert_eq!(place(&saved, &reordered), Placed::Cut(2));
    }

    #[test]
    fn the_default_and_cuts_outside_the_rows_are_never_saved() {
        let entries = split_entries(&rows()); // default cut 3: the -----
        for cut in [None, Some(3), Some(0), Some(-1), Some(5)] {
            assert_eq!(to_save(cut, &entries), None, "{cut:?}");
        }
        assert!(to_save(Some(4), &entries).is_some());
    }

    #[test]
    fn a_line_whose_track_left_is_gone_with_its_name() {
        let saved = json!({"id": "9", "nth": 1, "name": "Left"});
        assert_eq!(place(&saved, &rows()), Placed::Gone("Left".into()));
        let odd = json!({"id": "9", "nth": 1, "name": 7});
        assert_eq!(place(&odd, &rows()), Placed::Gone("7".into()));
    }

    #[test]
    fn a_hand_edited_nth_matches_as_a_number_only() {
        let rows = split_entries(&rows()).tracks;
        assert_eq!(place(&json!({"id": "2", "nth": 1.0}), &rows), Placed::Cut(2));
        assert_eq!(
            place(&json!({"id": "2", "nth": "1"}), &rows),
            Placed::Gone(String::new())
        );
    }

    #[test]
    fn a_reload_names_rows_with_new_cues_and_new_rows() {
        let before = vec![track("1", "a"), track("2", "b")];
        let mut after = vec![track("2", "b"), track("1", "a"), track("3", "new")];
        after[0].cues = vec![crate::readers::base::Cue::new("Hot cue A", 1.0, false)];
        assert_eq!(compare(&before, &after), (vec![0], vec![2]));
    }
}
