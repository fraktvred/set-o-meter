//! The app-wide settings: one typed record, and the one place each setting's rule lives. (app.py: DEFAULTS, CHOICES,
//! valid_setting, engine_settings)
//!
//! The saved file may be hand-edited, so loading is lenient: a bad value falls back to its default. The page's changes
//! go through the same rules, but strictly: one bad value refuses the whole change and nothing is kept, so a bad value
//! can never reach the file and break every `view` after it.

use crate::engine::{self, CueMode, TempoMode};
use crate::readers::key::Notation;
use serde_json::{json, Map, Number, Value};

/// The chosen library: a kind's id, and the file the user pointed to (None: where the program keeps it).
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryChoice {
    pub id: String,
    pub path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaylistSort {
    /// By name.
    Name,
    /// The track list last changed first.
    Recent,
    /// The library's own sidebar order.
    Library,
}

/// Numbers are kept as they were sent or saved (90 stays 90, not 90.0), so the file and the page's answers read as
/// 1.x wrote them; `f64` getters give the engine its values.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub library: Option<LibraryChoice>,
    pub mode: CueMode,
    pub cue_map: [String; 4],
    pub fade_bars: Number,
    pub overlap_bars: Number,
    pub fallback_fade: Number,
    pub tempo: TempoMode,
    pub fixed_bpm: Number,
    pub shift_percent: Number,
    /// Minutes.
    pub target: Number,
    pub numbered: bool,
    pub startup_sequence: bool,
    /// The window floats above other apps, e.g. above rekordbox while building the set.
    pub on_top: bool,
    pub playlist_sort: PlaylistSort,
    /// Set when Setup's last step reads the library; until then every launch opens Setup.
    pub setup_done: bool,
    /// The tracklist's key, BPM and ± columns.
    pub show_key_bpm: bool,
    pub key_notation: Notation,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            library: None,
            mode: CueMode::Fade,
            cue_map: ["Hot cue A", "Hot cue B", "Hot cue C", "Hot cue D"].map(String::from),
            fade_bars: 16.into(),
            overlap_bars: 32.into(),
            fallback_fade: 30.into(),
            tempo: TempoMode::Original,
            fixed_bpm: 128.into(),
            shift_percent: 3.into(),
            target: 60.into(),
            numbered: false,
            startup_sequence: true,
            on_top: false,
            playlist_sort: PlaylistSort::Recent,
            setup_done: false,
            show_key_bpm: true,
            key_notation: Notation::Camelot,
        }
    }
}

/// Every key, in the order the page and the state file have always had them; ones 1.x didn't have come last.
const KEYS: [&str; 17] = [
    "library",
    "mode",
    "cueMap",
    "fadeBars",
    "overlapBars",
    "fallbackFade",
    "tempo",
    "fixedBpm",
    "shiftPercent",
    "target",
    "numbered",
    "startupSequence",
    "onTop",
    "playlistSort",
    "setupDone",
    "showKeyBpm",
    "keyNotation",
];

fn notation_name(notation: Notation) -> &'static str {
    match notation {
        Notation::Camelot => "camelot",
        Notation::Musical => "musical",
    }
}

fn mode_name(mode: CueMode) -> &'static str {
    match mode {
        CueMode::Fade => "fade",
        CueMode::StartEnd => "startEnd",
        CueMode::None => "none",
    }
}

fn tempo_name(tempo: TempoMode) -> &'static str {
    match tempo {
        TempoMode::Original => "original",
        TempoMode::Fixed => "fixed",
        TempoMode::Shift => "shift",
    }
}

fn sort_name(sort: PlaylistSort) -> &'static str {
    match sort {
        PlaylistSort::Name => "name",
        PlaylistSort::Recent => "recent",
        PlaylistSort::Library => "library",
    }
}

fn f64_of(n: &Number) -> f64 {
    n.as_f64()
        .expect("serde_json numbers without arbitrary_precision are always f64-able")
}

impl Settings {
    /// From the saved file's settings section: each value that breaks its rule keeps its default, keys this version
    /// doesn't know are ignored.
    pub fn load(saved: &Map<String, Value>) -> Self {
        let mut settings = Settings::default();
        for (key, value) in saved {
            let _ = settings.set(key, value);
        }
        settings
    }

    /// The page's changes: all of them, or none when one key is unknown or one value breaks its rule.
    pub fn apply(&mut self, changes: &Map<String, Value>) -> Result<(), String> {
        let mut unknown: Vec<&String> = changes.keys().filter(|k| !KEYS.contains(&k.as_str())).collect();
        if !unknown.is_empty() {
            unknown.sort();
            return Err(format!("unknown settings: {unknown:?}"));
        }
        let mut changed = self.clone();
        for (key, value) in changes {
            changed.set(key, value)?;
        }
        *self = changed;
        Ok(())
    }

    /// Each setting's rule (1.x's valid_setting): one of its choices, four cue names, a bool for the switches, a
    /// number (never a bool) for the rest.
    fn set(&mut self, key: &str, value: &Value) -> Result<(), String> {
        let bad = || format!("{key} can't be {value}");
        let number = || match value {
            Value::Number(n) => Ok(n.clone()),
            _ => Err(bad()),
        };
        let switch = || value.as_bool().ok_or_else(bad);
        match key {
            "library" => {
                self.library = match value {
                    Value::Null => None,
                    _ => Some(LibraryChoice {
                        id: value["id"].as_str().ok_or_else(bad)?.to_string(),
                        path: value["path"].as_str().map(String::from),
                    }),
                }
            }
            "mode" => {
                self.mode = [CueMode::Fade, CueMode::StartEnd, CueMode::None]
                    .into_iter()
                    .find(|m| value.as_str() == Some(mode_name(*m)))
                    .ok_or_else(bad)?
            }
            "tempo" => {
                self.tempo = [TempoMode::Original, TempoMode::Fixed, TempoMode::Shift]
                    .into_iter()
                    .find(|t| value.as_str() == Some(tempo_name(*t)))
                    .ok_or_else(bad)?
            }
            "playlistSort" => {
                self.playlist_sort = [PlaylistSort::Name, PlaylistSort::Recent, PlaylistSort::Library]
                    .into_iter()
                    .find(|s| value.as_str() == Some(sort_name(*s)))
                    .ok_or_else(bad)?
            }
            "cueMap" => {
                let names: Vec<String> = value
                    .as_array()
                    .ok_or_else(bad)?
                    .iter()
                    .map(|n| n.as_str().map(String::from).ok_or_else(bad))
                    .collect::<Result<_, _>>()?;
                self.cue_map = names.try_into().map_err(|_| bad())?;
            }
            "fadeBars" => self.fade_bars = number()?,
            "overlapBars" => self.overlap_bars = number()?,
            "fallbackFade" => self.fallback_fade = number()?,
            "fixedBpm" => self.fixed_bpm = number()?,
            "shiftPercent" => self.shift_percent = number()?,
            "target" => self.target = number()?,
            "numbered" => self.numbered = switch()?,
            "startupSequence" => self.startup_sequence = switch()?,
            "onTop" => self.on_top = switch()?,
            "setupDone" => self.setup_done = switch()?,
            "showKeyBpm" => self.show_key_bpm = switch()?,
            "keyNotation" => {
                self.key_notation = [Notation::Camelot, Notation::Musical]
                    .into_iter()
                    .find(|n| value.as_str() == Some(notation_name(*n)))
                    .ok_or_else(bad)?
            }
            _ => return Err(format!("unknown setting {key}")),
        }
        Ok(())
    }

    /// As the page gets them and the file keeps them.
    pub fn to_json(&self) -> Value {
        let library = self
            .library
            .as_ref()
            .map_or(Value::Null, |l| json!({"id": l.id, "path": l.path}));
        json!({
            "library": library,
            "mode": mode_name(self.mode),
            "cueMap": self.cue_map,
            "fadeBars": self.fade_bars,
            "overlapBars": self.overlap_bars,
            "fallbackFade": self.fallback_fade,
            "tempo": tempo_name(self.tempo),
            "fixedBpm": self.fixed_bpm,
            "shiftPercent": self.shift_percent,
            "target": self.target,
            "numbered": self.numbered,
            "startupSequence": self.startup_sequence,
            "onTop": self.on_top,
            "playlistSort": sort_name(self.playlist_sort),
            "setupDone": self.setup_done,
            "showKeyBpm": self.show_key_bpm,
            "keyNotation": notation_name(self.key_notation),
        })
    }

    pub fn engine(&self) -> engine::Settings {
        engine::Settings {
            mode: self.mode,
            cue_map: self.cue_map.clone(),
            fade_bars: f64_of(&self.fade_bars),
            overlap_bars: f64_of(&self.overlap_bars),
            fallback_fade: f64_of(&self.fallback_fade),
            tempo: self.tempo,
            fixed_bpm: f64_of(&self.fixed_bpm),
            shift_percent: f64_of(&self.shift_percent),
        }
    }

    /// The target set length in minutes.
    pub fn target(&self) -> f64 {
        f64_of(&self.target)
    }

    /// The chosen library's id ("" when none is chosen).
    pub fn library_id(&self) -> &str {
        self.library.as_ref().map_or("", |l| l.id.as_str())
    }

    pub fn library_path(&self) -> Option<&str> {
        self.library.as_ref().and_then(|l| l.path.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn the_keys_are_in_the_files_order() {
        let keys: Vec<String> = Settings::default()
            .to_json()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(keys, KEYS);
    }

    #[test]
    fn a_hand_edited_file_keeps_its_good_values_and_drops_the_rest() {
        let saved = map(json!({
            "target": "ninety", "mode": "loud", "cueMap": ["a", "b"], "numbered": 1, "fadeBars": true,
            "library": {"id": 7}, "fixedBpm": 140, "colour": "red", "onTop": true,
        }));
        let s = Settings::load(&saved);
        let defaults = Settings::default();
        assert_eq!(
            (
                s.target.clone(),
                s.mode,
                s.cue_map.clone(),
                s.numbered,
                s.fade_bars.clone(),
                s.library.clone()
            ),
            (
                defaults.target,
                defaults.mode,
                defaults.cue_map,
                false,
                defaults.fade_bars,
                None
            )
        );
        assert_eq!((s.fixed_bpm, s.on_top), (140.into(), true));
    }

    #[test]
    fn a_change_with_one_bad_value_changes_nothing() {
        let mut s = Settings::default();
        let before = s.clone();
        assert!(s.apply(&map(json!({"target": 90, "mode": "loud"}))).is_err());
        assert!(s.apply(&map(json!({"target": 90, "colour": "red"}))).is_err());
        assert!(s.apply(&map(json!({"onTop": 1}))).is_err());
        assert!(s.apply(&map(json!({"fadeBars": true}))).is_err());
        assert!(s.apply(&map(json!({"keyNotation": "solfege"}))).is_err());
        assert!(s.apply(&map(json!({"showKeyBpm": "yes"}))).is_err());
        assert_eq!(s, before);
        s.apply(&map(json!({"keyNotation": "musical", "showKeyBpm": false})))
            .unwrap();
        assert_eq!((s.key_notation, s.show_key_bpm), (Notation::Musical, false));
        s.apply(&map(
            json!({"target": 71.5, "mode": "none", "library": {"id": "mixxx", "path": null}}),
        ))
        .unwrap();
        assert_eq!((s.target(), s.mode, s.library_id()), (71.5, CueMode::None, "mixxx"));
    }

    #[test]
    fn numbers_keep_the_form_they_came_in() {
        let mut s = Settings::default();
        s.apply(&map(json!({"target": 90, "fixedBpm": 119.5}))).unwrap();
        assert_eq!(
            (&s.to_json()["target"], &s.to_json()["fixedBpm"]),
            (&json!(90), &json!(119.5))
        );
    }
}
