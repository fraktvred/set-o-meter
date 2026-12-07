//! A rekordbox XML export, read from the file the user picks. (rekordbox_xml.py; the reader itself is step 2.1 of the
//! Rust plan)

use super::base::{FileFilter, Kind};

/// `POSITION_MARK Num` 0–7; Num -1 is a memory cue, not addressable by name, so not read.
pub const CUE_NAMES: &[&str] = super::rekordbox::CUE_NAMES;

pub struct RekordboxXmlKind;

impl Kind for RekordboxXmlKind {
    fn id(&self) -> &str {
        "rekordboxXml"
    }
    fn name(&self) -> &str {
        "rekordbox XML"
    }
    fn sub(&self) -> &str {
        "Reads a collection exported as XML from any rekordbox"
    }
    fn ready(&self) -> bool {
        true
    }
    fn picked(&self) -> bool {
        true
    }
    fn file_filter(&self) -> FileFilter {
        FileFilter {
            name: "rekordbox XML",
            extensions: &["xml"],
        }
    }
    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }
}
