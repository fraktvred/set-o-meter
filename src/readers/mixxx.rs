//! Mixxx's mixxxdb.sqlite. (mixxx.py; the reader itself is step 2.3 of the Rust plan)

use super::base::{FileFilter, Kind};

/// Mixxx's own intro and outro markers, then the 8 hot cues the decks show (Mixxx has 36 slots).
pub const CUE_NAMES: &[&str] = &[
    "Intro start",
    "Intro end",
    "Outro start",
    "Outro end",
    "Hot cue 1",
    "Hot cue 2",
    "Hot cue 3",
    "Hot cue 4",
    "Hot cue 5",
    "Hot cue 6",
    "Hot cue 7",
    "Hot cue 8",
];

pub struct MixxxKind;

impl Kind for MixxxKind {
    fn id(&self) -> &str {
        "mixxx"
    }
    fn name(&self) -> &str {
        "Mixxx"
    }
    fn sub(&self) -> &str {
        "Reads the Mixxx library and its hotcues"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "Mixxx library",
            extensions: &["sqlite"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
}
