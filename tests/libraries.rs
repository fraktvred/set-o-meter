//! The kinds of library Setup lists. Nothing here opens a real library: every path is a missing file.
//! (test_libraries.py; pywebview's "Name (*.ext)" parse check became a check that the filter names something,
//! as the Rust filter is a name and a list of extensions.)

use serde_json::json;
use set_o_meter::libraries;
use set_o_meter::readers::base::{OpenError, ALL_FILES};
use set_o_meter::settings::LibraryChoice;
use std::path::PathBuf;

#[test]
fn every_kind_answers_for_itself() {
    let dir = std::env::temp_dir().join(format!("set-o-meter-libraries-{}", std::process::id()));
    let missing = dir.join("library.file");
    let missing = missing.to_str().unwrap();
    for kind in libraries::setup() {
        assert_eq!(
            kind.open(Some(missing)).err(),
            Some(OpenError::Missing),
            "{}",
            kind.id()
        );
        if kind.ready() {
            // A kind that reads a library must also name the files to watch, or the window never notices a change.
            assert!(!kind.files(Some(missing)).is_empty(), "{}", kind.id());
            let filter = kind.file_filter();
            assert!(filter != ALL_FILES && !filter.name.is_empty() && !filter.extensions.is_empty());
        } else {
            assert_eq!(kind.files(Some(missing)), Vec::<PathBuf>::new());
        }
    }
}

#[test]
fn setup_lists_every_kind_but_the_demo_and_shows_a_picked_file() {
    let chosen = LibraryChoice {
        id: "rekordboxXml".into(),
        path: Some("/invented/rekordbox.xml".into()),
    };
    let rows = libraries::available(Some(&chosen));
    let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    let kinds: Vec<String> = libraries::setup().iter().map(|k| k.id().to_string()).collect();
    assert_eq!(ids, kinds);
    let xml = rows.iter().find(|r| r["id"] == "rekordboxXml").unwrap();
    // The path comes back in the OS's own form: backslashes on Windows.
    let want = if cfg!(windows) {
        r"\invented\rekordbox.xml"
    } else {
        "/invented/rekordbox.xml"
    };
    assert_eq!(
        (&xml["found"], &xml["picked"], &xml["path"]),
        (&json!(true), &json!(true), &json!(want))
    );
}

#[test]
fn an_unknown_library_opens_nothing() {
    assert_eq!(
        libraries::kind("fromTheFuture").open(None).err(),
        Some(OpenError::Missing)
    );
}
