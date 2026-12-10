//! Traktor Pro 2–4: reads collection.nml, the XML file Traktor keeps its whole library in. (traktor.py)
//!
//! Checked against collection.nml files written by Traktor 2, 3 and 4 (traktor-nml-utils' test fixtures). The file is
//! parsed whole when opened and kept as the raw attributes the reader needs.

use super::base::{
    chosen, sort_by_path, sort_cues, user_folder, Cue, FileFilter, Key, Kind, OpenError, Playlist, ReadError, Reader,
    SetupRow, Track, OS,
};
use roxmltree::Node;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const HOTCUES: i64 = 8;
/// CUE_V2 TYPE; 0 is a plain cue, 3 a load marker.
const FADE_IN: &str = "1";
const FADE_OUT: &str = "2";
const GRID: &str = "4";
const LOOP: &str = "5";
/// A cue can be a hot cue and a Fade In / Fade Out marker at once, so it may come back under both names.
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

/// Python's `float(value) if value else 0.0`, with a bad value also 0.
fn float(value: Option<&str>) -> f64 {
    value.and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
}

/// The first child with this tag, as ElementTree's `find`.
fn child<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(tag))
}

/// Every child with this tag, as ElementTree's `findall`.
fn all<'a, 'i>(node: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.has_tag_name(tag))
}

/// ElementTree's `findall("A/B")`: the B children of every A child.
fn all2<'a, 'i>(node: Node<'a, 'i>, a: &'static str, b: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    all(node, a).flat_map(move |n| all(n, b))
}

fn attr(node: Node, name: &str) -> Option<String> {
    node.attribute(name).map(String::from)
}

/// The id playlists use for a track: its volume, folder and file, e.g. "Macintosh HD/:Users/:dj/:a.mp3".
fn key(entry: Node) -> String {
    match child(entry, "LOCATION") {
        None => String::new(),
        Some(loc) => ["VOLUME", "DIR", "FILE"]
            .iter()
            .map(|a| loc.attribute(*a).unwrap_or(""))
            .collect(),
    }
}

/// A CUE_V2's START, TYPE, LEN and HOTCUE, as the file has them.
struct RawCue {
    start: Option<String>,
    kind: Option<String>,
    len: Option<String>,
    hotcue: Option<String>,
}

/// A COLLECTION ENTRY, as the file has it.
struct RawEntry {
    title: String,
    artist: String,
    length: Option<String>,
    bpm: Option<String>,
    cues: Vec<RawCue>,
    id: String,
    key: Option<Key>,
}

/// MUSICAL_KEY VALUE: 0–11 the major keys C to B by semitone, 12–23 the minor ones (checked against INFO KEY in
/// traktor-nml-utils' fixtures; Mixxx's importer counts from 1 and is off by one). INFO KEY, Open Key text, stands
/// in when it is missing.
fn musical_key(entry: Node, info: Option<Node>) -> Option<Key> {
    let value = child(entry, "MUSICAL_KEY").and_then(|k| attr(k, "VALUE"));
    match value.and_then(|v| v.trim().parse::<u8>().ok()).filter(|v| *v < 24) {
        Some(v) => Some(Key::from_pitch(v % 12, v >= 12)),
        None => info.and_then(|i| i.attribute("KEY")).and_then(Key::parse),
    }
}

impl RawEntry {
    fn new(entry: Node) -> Self {
        let info = child(entry, "INFO");
        // PLAYTIME_FLOAT, or PLAYTIME when it is missing or empty
        let length = info.and_then(|i| {
            i.attribute("PLAYTIME_FLOAT")
                .filter(|v| !v.is_empty())
                .or(i.attribute("PLAYTIME"))
                .map(String::from)
        });
        RawEntry {
            title: entry.attribute("TITLE").unwrap_or("").into(),
            artist: entry.attribute("ARTIST").unwrap_or("").into(),
            length,
            bpm: child(entry, "TEMPO").and_then(|t| attr(t, "BPM")),
            cues: all(entry, "CUE_V2")
                .map(|c| RawCue {
                    start: attr(c, "START"),
                    kind: attr(c, "TYPE"),
                    len: attr(c, "LEN"),
                    hotcue: attr(c, "HOTCUE"),
                })
                .collect(),
            id: key(entry),
            key: musical_key(entry, info),
        }
    }

    fn cues(&self) -> Vec<Cue> {
        let mut hot: Vec<Cue> = Vec::new();
        let mut markers = Vec::new();
        // Grid markers last: older Traktor puts its AutoGrid marker on hot cue 1, and a real cue there wins the slot.
        let mut order: Vec<&RawCue> = self.cues.iter().collect();
        order.sort_by_key(|c| c.kind.as_deref() == Some(GRID));
        for c in order {
            let at = float(c.start.as_deref()) / 1000.0; // START is in milliseconds
            let kind = c.kind.as_deref();
            let is_loop = kind == Some(LOOP) && float(c.len.as_deref()) > 0.0;
            // A missing HOTCUE is -1, an empty one 0, as Python's `int(_float(c.get("HOTCUE", "-1")))`.
            let hotcue = float(Some(c.hotcue.as_deref().unwrap_or("-1"))) as i64;
            if (0..HOTCUES).contains(&hotcue) {
                // -1: a cue on no hot cue button
                let name = format!("Hot cue {}", hotcue + 1);
                if !hot.iter().any(|h| h.name == name) {
                    hot.push(Cue::new(name, at, is_loop));
                }
            }
            match kind {
                Some(FADE_IN) => markers.push(Cue::new("Fade In", at, false)),
                Some(FADE_OUT) => markers.push(Cue::new("Fade Out", at, false)),
                _ => {}
            }
        }
        hot.extend(markers);
        hot
    }

    fn track(&self) -> Track {
        let mut cues = self.cues();
        sort_cues(&mut cues);
        Track {
            title: self.title.clone(),
            artist: self.artist.clone(),
            length: float(self.length.as_deref()),
            bpm: float(self.bpm.as_deref()),
            cues,
            id: self.id.clone(),
            key: self.key,
        }
    }
}

struct List {
    path: Vec<String>,
    /// Each ENTRY's PRIMARYKEY KEY (TYPE "TRACK" or "STEM"), in playlist order.
    keys: Vec<String>,
    count: usize,
}

pub struct TraktorReader {
    software: String,
    entries: HashMap<String, RawEntry>,
    /// In document order, which is Traktor's sidebar order.
    lists: Vec<(String, List)>,
}

impl TraktorReader {
    pub fn open(path: &Path) -> Result<Self, ReadError> {
        let text = String::from_utf8(std::fs::read(path)?)?;
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}'), options)?;
        let root = doc.root_element();
        let software =
            child(root, "HEAD").map_or("Traktor".into(), |h| h.attribute("PROGRAM").unwrap_or("Traktor").into());
        let entries = all2(root, "COLLECTION", "ENTRY")
            .map(|e| (key(e), RawEntry::new(e)))
            .collect();
        let mut reader = TraktorReader {
            software,
            entries,
            lists: Vec::new(),
        };
        // The "$ROOT" folder.
        if let Some(top) = all2(root, "PLAYLISTS", "NODE").next() {
            reader.walk(top, &[]);
        }
        Ok(reader)
    }

    fn walk(&mut self, folder: Node, path: &[String]) {
        // Smart playlists (TYPE="SMARTLIST") hold a search, not tracks, so they aren't listed.
        for node in all2(folder, "SUBNODES", "NODE") {
            let mut node_path = path.to_vec();
            node_path.push(node.attribute("NAME").unwrap_or("").into());
            match node.attribute("TYPE") {
                Some("FOLDER") => self.walk(node, &node_path),
                Some("PLAYLIST") => {
                    let Some(playlist) = child(node, "PLAYLIST") else {
                        continue;
                    };
                    let key = match playlist.attribute("UUID") {
                        Some(uuid) if !uuid.is_empty() => uuid.to_string(),
                        _ => node_path.join("\t"),
                    };
                    let keys = all2(playlist, "ENTRY", "PRIMARYKEY").map(|pk| pk.attribute("KEY").unwrap_or("").into());
                    let list = List {
                        path: node_path,
                        keys: keys.collect(),
                        count: all(playlist, "ENTRY").count(),
                    };
                    // A repeated key keeps its first place and takes the later playlist, as a Python dict does.
                    match self.lists.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, old)) => *old = list,
                        None => self.lists.push((key, list)),
                    }
                }
                _ => {}
            }
        }
    }
}

impl Reader for TraktorReader {
    fn software(&self) -> String {
        self.software.clone()
    }

    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }

    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        // Traktor keeps no date on a playlist, so `changed` stays None.
        let mut found: Vec<Playlist> = self
            .lists
            .iter()
            .enumerate()
            .map(|(order, (key, list))| Playlist {
                id: key.clone(),
                path: list.path.clone(),
                count: list.count,
                order: order as i64,
                changed: None,
            })
            .collect();
        sort_by_path(&mut found);
        Ok(found)
    }

    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let (_, list) = self
            .lists
            .iter()
            .find(|(k, _)| k == playlist_id)
            .ok_or("no such playlist")?;
        Ok(list
            .keys
            .iter()
            .filter_map(|k| self.entries.get(k))
            .map(RawEntry::track)
            .collect())
    }
}

/// collection.nml of the Traktor used last: each version keeps its own folder, e.g. "Traktor 3.11.1".
pub fn find_collection(documents: &Path) -> Option<PathBuf> {
    std::fs::read_dir(documents.join("Native Instruments"))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Traktor"))
        .map(|e| e.path().join("collection.nml"))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, p)| p)
}

pub struct TraktorKind;

impl TraktorKind {
    fn path(&self, path: Option<&str>) -> Option<PathBuf> {
        match chosen(path) {
            Some(p) => Some(p),
            None if OS == "linux" => None,
            None => find_collection(&user_folder("Documents")),
        }
    }
}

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
    fn setup_row(&self, path: Option<&str>) -> SetupRow {
        match self.path(path) {
            Some(found) if found.is_file() => SetupRow::found(&found),
            _ => SetupRow::missing("Traktor isn't installed", Some("Choose a collection.nml from Traktor")),
        }
    }
    fn files(&self, path: Option<&str>) -> Vec<PathBuf> {
        self.path(path).into_iter().collect()
    }
    fn open(&self, path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        let found = self.path(path).filter(|p| p.is_file()).ok_or(OpenError::Missing)?;
        // A parse error, or a file that isn't a Traktor collection.
        TraktorReader::open(&found)
            .map(|r| Box::new(r) as Box<dyn Reader>)
            .map_err(|e| OpenError::Unreadable(e.to_string()))
    }
    fn source(&self, _path: Option<&str>) -> String {
        "collection.nml".into()
    }
}

#[cfg(test)]
mod tests {
    //! The Traktor reader on an invented collection.nml, written the way Traktor Pro 4 writes one. (test_traktor.py)
    use super::*;
    use std::time::{Duration, SystemTime};

    const COLLECTION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="20"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor Pro 4"></HEAD>
<COLLECTION ENTRIES="3">
<ENTRY TITLE="Nebelbank" ARTIST="Kalt &amp; Weit">
  <LOCATION DIR="/:Users/:dj/:Music/:" FILE="nebelbank.mp3" VOLUME="Macintosh HD" VOLUMEID="Macintosh HD"></LOCATION>
  <INFO PLAYTIME="401" PLAYTIME_FLOAT="400.5" KEY="10m"></INFO>
  <TEMPO BPM="124.000000" BPM_QUALITY="100.000000"></TEMPO>
  <MUSICAL_KEY VALUE="12"></MUSICAL_KEY>
  <CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="25.0" LEN="0.0" REPEATS="-1" HOTCUE="0"></CUE_V2>
  <CUE_V2 NAME="In" DISPL_ORDER="0" TYPE="0" START="4000.0" LEN="0.0" REPEATS="-1" HOTCUE="0"></CUE_V2>
  <CUE_V2 NAME="Mix in" DISPL_ORDER="0" TYPE="1" START="8000.0" LEN="0.0" REPEATS="-1" HOTCUE="1"></CUE_V2>
  <CUE_V2 NAME="Roll" DISPL_ORDER="0" TYPE="5" START="365000.0" LEN="8000.0" REPEATS="-1" HOTCUE="2"></CUE_V2>
  <CUE_V2 NAME="Mix out" DISPL_ORDER="0" TYPE="2" START="390000.0" LEN="0.0" REPEATS="-1" HOTCUE="-1"></CUE_V2>
</ENTRY>
<ENTRY TITLE="-----" ARTIST="">
  <LOCATION DIR="/:Users/:dj/:Music/:" FILE="end.mp3" VOLUME="Macintosh HD"></LOCATION>
</ENTRY>
<ENTRY TITLE="Glass Room" ARTIST="Mira Sol">
  <LOCATION DIR="/:Users/:dj/:Music/:" FILE="glass.m4a" VOLUME="Macintosh HD"></LOCATION>
  <INFO PLAYTIME="386" KEY="5d"></INFO>
</ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="3">
  <NODE TYPE="FOLDER" NAME="Sets"><SUBNODES COUNT="1">
    <NODE TYPE="PLAYLIST" NAME="Hall, Dec 12"><PLAYLIST ENTRIES="4" TYPE="LIST" UUID="a1">
      <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:glass.m4a"></PRIMARYKEY></ENTRY>
      <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:end.mp3"></PRIMARYKEY></ENTRY>
      <ENTRY><PRIMARYKEY TYPE="STEM" KEY="Macintosh HD/:Users/:dj/:Music/:nebelbank.mp3"></PRIMARYKEY></ENTRY>
      <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:gone.mp3"></PRIMARYKEY></ENTRY>
    </PLAYLIST></NODE>
  </SUBNODES></NODE>
  <NODE TYPE="SMARTLIST" NAME="Techno"><SMARTLIST UUID="s1">
    <SEARCH_EXPRESSION VERSION="1" QUERY="$GENRE % &quot;Techno&quot;"></SEARCH_EXPRESSION>
  </SMARTLIST></NODE>
  <NODE TYPE="PLAYLIST" NAME="Warmup"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="b2"></PLAYLIST></NODE>
</SUBNODES></NODE></PLAYLISTS>
</NML>
"#;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("set-o-meter-traktor-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn reader(name: &str) -> TraktorReader {
        let path = scratch(name).join("collection.nml");
        std::fs::write(&path, COLLECTION).unwrap();
        TraktorReader::open(&path).unwrap()
    }

    #[test]
    fn lists_playlists_but_not_smart_playlists() {
        let mut r = reader("list");
        assert_eq!(r.software(), "Traktor Pro 4");
        let found: Vec<(String, Vec<String>, usize, i64)> = r
            .playlists()
            .unwrap()
            .into_iter()
            .map(|p| (p.id, p.path, p.count, p.order))
            .collect();
        assert_eq!(
            found,
            [
                ("a1".into(), vec!["Sets".into(), "Hall, Dec 12".into()], 4, 0),
                ("b2".into(), vec!["Warmup".into()], 0, 1)
            ]
        );
    }

    #[test]
    fn reads_tracks_in_playlist_order_and_skips_missing_ones() {
        let tracks = reader("order").tracks("a1").unwrap();
        let titles: Vec<&str> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Glass Room", "-----", "Nebelbank"]);
        assert_eq!(tracks[0].id, "Macintosh HD/:Users/:dj/:Music/:glass.m4a");
        // MUSICAL_KEY 12 is C minor; without it, INFO KEY's Open Key 5d is E major
        let keys: Vec<_> = tracks.iter().map(|t| t.key.map(|k| k.to_string())).collect();
        assert_eq!(keys, [Some("12B".into()), None, Some("5A".into())]);
    }

    #[test]
    fn reads_hot_cues_and_fade_markers_in_seconds() {
        let track = reader("cues").tracks("a1").unwrap().remove(2);
        assert_eq!(
            (track.artist.as_str(), track.length, track.bpm),
            ("Kalt & Weit", 400.5, 124.0)
        );
        let cues: Vec<(&str, f64, bool)> = track.cues.iter().map(|c| (c.name.as_str(), c.at, c.is_loop)).collect();
        assert_eq!(
            cues,
            [
                ("Hot cue 1", 4.0, false), // the real cue wins hot cue 1 over the AutoGrid marker on it
                ("Fade In", 8.0, false),   // a cue that is a Fade In marker and hot cue 2 answers to both names
                ("Hot cue 2", 8.0, false),
                ("Hot cue 3", 365.0, true),
                ("Fade Out", 390.0, false), // on no hot cue button, but still a Fade Out marker
            ]
        );
    }

    #[test]
    fn finds_the_collection_of_the_traktor_used_last() {
        let docs = scratch("find");
        let folder = docs.join("Native Instruments");
        for (version, age) in [
            ("Traktor 3.11.1", 100),
            ("Traktor 4.0.2", 0),
            ("Traktor Kontrol S2", 50),
        ] {
            std::fs::create_dir_all(folder.join(version)).unwrap();
            let nml = folder.join(version).join("collection.nml");
            std::fs::write(&nml, "<NML/>").unwrap();
            let file = std::fs::File::options().write(true).open(&nml).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        }
        assert_eq!(
            find_collection(&docs),
            Some(folder.join("Traktor 4.0.2").join("collection.nml"))
        );
        assert_eq!(find_collection(&docs.join("nowhere")), None);
    }
}
