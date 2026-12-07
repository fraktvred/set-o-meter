//! Engine DJ's m.db, on this computer or a drive. (engine_dj.py; the reader itself is step 2.4 of the Rust plan)

use super::base::{FileFilter, Kind};

pub const CUE_NAMES: &[&str] = super::serato::CUE_NAMES;

pub struct EngineKind;

impl Kind for EngineKind {
    fn id(&self) -> &str {
        "engine"
    }
    fn name(&self) -> &str {
        "Engine DJ"
    }
    fn sub(&self) -> &str {
        "Reads the Engine library on this computer or a drive"
    }
    fn ready(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "Engine DJ library",
            extensions: &["db"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
}
