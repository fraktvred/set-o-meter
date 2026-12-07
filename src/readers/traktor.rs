//! Traktor's collection.nml. (traktor.py; the reader itself is step 2.2 of the Rust plan)

use super::base::{FileFilter, Kind};

/// Eight hot cues, then the Fade In / Fade Out markers (a cue can be both).
pub const CUE_NAMES: &[&str] = &[
    "Hot cue 1",
    "Hot cue 2",
    "Hot cue 3",
    "Hot cue 4",
    "Hot cue 5",
    "Hot cue 6",
    "Hot cue 7",
    "Hot cue 8",
    "Fade In",
    "Fade Out",
];

pub struct TraktorKind;

impl Kind for TraktorKind {
    fn id(&self) -> &str {
        "traktor"
    }
    fn name(&self) -> &str {
        "Traktor"
    }
    fn sub(&self) -> &str {
        "Reads collection.nml, including Fade In / Fade Out markers"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "Traktor collection",
            extensions: &["nml"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
}
