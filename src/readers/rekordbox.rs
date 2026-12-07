//! rekordbox 6 and 7, read from master.db where rekordbox keeps it, or from a master.db the user points to.
//! (rekordbox.py; the reader itself is step 2.7 of the Rust plan)

use super::base::{FileFilter, Kind};

/// `djmdCue.Kind` 1, 2, 3, 5, 6–9 are hot cues A–H.
pub const CUE_NAMES: &[&str] = &[
    "Hot cue A",
    "Hot cue B",
    "Hot cue C",
    "Hot cue D",
    "Hot cue E",
    "Hot cue F",
    "Hot cue G",
    "Hot cue H",
];

pub struct RekordboxKind;

impl Kind for RekordboxKind {
    fn id(&self) -> &str {
        "rekordbox"
    }
    fn name(&self) -> &str {
        "rekordbox 6 or 7"
    }
    fn sub(&self) -> &str {
        "Reads the library directly"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "rekordbox database",
            extensions: &["db"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
}
