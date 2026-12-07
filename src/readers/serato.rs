//! Serato DJ: crates and the cues stored in the audio files. (serato.py; the reader itself is step 2.5 of the Rust plan)

use super::base::{FileFilter, Kind};

pub const CUE_NAMES: &[&str] = &[
    "Hot cue 1",
    "Hot cue 2",
    "Hot cue 3",
    "Hot cue 4",
    "Hot cue 5",
    "Hot cue 6",
    "Hot cue 7",
    "Hot cue 8",
];

pub struct SeratoKind;

impl Kind for SeratoKind {
    fn id(&self) -> &str {
        "serato"
    }
    fn name(&self) -> &str {
        "Serato DJ"
    }
    fn sub(&self) -> &str {
        "Reads crates and the cues stored in your files"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        // "database V2" has no extension for a filter to name
        FileFilter {
            name: "Serato library",
            extensions: &["*"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
}
