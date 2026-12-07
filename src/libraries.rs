//! The DJ software Set-o-meter knows. Each kind of library answers for itself in a `Kind` beside its reader (where it
//! is, what Setup says, which files to watch, how to open it); this module only lists them and looks one up by id.
//! (libraries.py)
//!
//! A new library: write its reader and its Kind (with its cue names), then list the Kind in `setup`.

use crate::demo::DemoKind;
use crate::readers::base::Kind;
use crate::readers::{
    engine_dj::EngineKind, mixxx::MixxxKind, rekordbox::RekordboxKind, rekordbox_xml::RekordboxXmlKind,
    serato::SeratoKind, traktor::TraktorKind,
};
use serde_json::{json, Value};

/// Setup's list, in Setup's order.
pub fn setup() -> Vec<Box<dyn Kind>> {
    vec![
        Box::new(RekordboxKind),
        Box::new(RekordboxXmlKind),
        Box::new(SeratoKind),
        Box::new(TraktorKind),
        Box::new(EngineKind),
        Box::new(MixxxKind),
    ]
}

/// A kind with no reader: an id this version doesn't know (a saved file from a newer version, say).
struct Unknown(String);

impl Kind for Unknown {
    fn id(&self) -> &str {
        &self.0
    }
}

/// An unknown id gets a Kind that opens nothing: the No library screen.
pub fn kind(lib_id: &str) -> Box<dyn Kind> {
    if lib_id == DemoKind::ID {
        return Box::new(DemoKind);
    }
    setup()
        .into_iter()
        .find(|k| k.id() == lib_id)
        .unwrap_or_else(|| Box::new(Unknown(lib_id.into())))
}

/// Setup's library list. `chosen` is the saved {id, path}, so a picked file shows its path.
pub fn available(chosen: &Value) -> Vec<Value> {
    setup()
        .iter()
        .map(|k| {
            let path = if chosen["id"].as_str() == Some(k.id()) {
                chosen["path"].as_str()
            } else {
                None
            };
            let row = k.setup_row(path);
            json!({
                "id": k.id(),
                "name": k.name(),
                "sub": k.sub(),
                "ready": k.ready(),
                "picked": k.picked(),
                "status": row.status,
                "found": row.found,
                "path": row.path,
                "cueNames": k.cue_names(),
            })
        })
        .collect()
}
