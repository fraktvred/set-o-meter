//! A collection exported as XML from any rekordbox (File › Export Collection in xml format). (rekordbox_xml.py)
//!
//! The file is parsed whole when opened and kept as the raw attributes the reader needs; tracks are built from them
//! on each read, so a malformed value fails that read, as in Python.

use super::base::{
    home_short, sort_by_path, Cue, FileFilter, Kind, OpenError, Playlist, ReadError, Reader, SetupRow, Track,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const LETTERS: &str = "ABCDEFGH";
/// `POSITION_MARK Num` 0–7; Num -1 is a memory cue, not addressable by name, so not read.
pub const CUE_NAMES: &[&str] = super::rekordbox::CUE_NAMES;
/// NODE Type.
const FOLDER: &str = "0";
const PLAYLIST: &str = "1";
/// POSITION_MARK Type; 0 is a plain cue.
const LOOP: &str = "4";

/// Python's `float(value) if value else 0.0`, with a bad value also 0.
fn float(value: Option<&str>) -> f64 {
    value.and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
}

fn attr(node: roxmltree::Node, name: &str) -> Option<String> {
    node.attribute(name).map(String::from)
}

fn children<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    tag: &'static str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    node.children().filter(move |n| n.has_tag_name(tag))
}

/// A COLLECTION TRACK's attributes and hot cues, as the file has them.
struct RawTrack {
    attrs: HashMap<String, String>,
    /// Num, Start, Type of each POSITION_MARK.
    marks: Vec<(Option<String>, Option<String>, Option<String>)>,
}

impl RawTrack {
    fn get(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }

    fn track(&self) -> Result<Track, ReadError> {
        let mut cues = Vec::new();
        for (num, start, kind) in &self.marks {
            let num: i64 = num.as_deref().unwrap_or("-1").trim().parse()?;
            if let Some(letter) = usize::try_from(num).ok().and_then(|n| LETTERS.chars().nth(n)) {
                cues.push(Cue::new(
                    format!("Hot cue {letter}"),
                    float(start.as_deref()),
                    kind.as_deref() == Some(LOOP),
                ));
            }
        }
        cues.sort_by(|a, b| a.at.total_cmp(&b.at).then_with(|| a.name.cmp(&b.name)));
        let text = |name| self.get(name).unwrap_or("").to_string();
        // The file's location, not TrackID: it is the one thing sure to stay the same in the next export.
        let id = match self.get("Location") {
            Some(location) if !location.is_empty() => location.to_string(),
            _ => text("TrackID"),
        };
        Ok(Track {
            title: text("Name"),
            artist: text("Artist"),
            length: float(self.get("TotalTime")),
            bpm: float(self.get("AverageBpm")),
            cues,
            id,
        })
    }
}

struct Node {
    path: Vec<String>,
    by_location: bool,
    /// Each TRACK's Key, in playlist order.
    keys: Vec<Option<String>>,
}

pub struct RekordboxXmlReader {
    software: String,
    tracks: Vec<RawTrack>,
    /// A missing TrackID or Location is a key too (None), as in Python's dicts; the later of two equal keys wins.
    by_id: HashMap<Option<String>, usize>,
    by_location: HashMap<Option<String>, usize>,
    /// In document order, which is rekordbox's sidebar order.
    nodes: Vec<(String, Node)>,
}

impl RekordboxXmlReader {
    pub fn open(path: &Path) -> Result<Self, ReadError> {
        let bytes = std::fs::read(path)?;
        let text = String::from_utf8(bytes)?;
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}'), options)?;
        let root = doc.root_element();
        let software = match children(root, "PRODUCT").next() {
            Some(product) => format!("rekordbox {}", product.attribute("Version").unwrap_or(""))
                .trim()
                .to_string(),
            None => "rekordbox".into(),
        };
        let mut reader = RekordboxXmlReader {
            software,
            tracks: Vec::new(),
            by_id: HashMap::new(),
            by_location: HashMap::new(),
            nodes: Vec::new(),
        };
        if let Some(collection) = children(root, "COLLECTION").next() {
            for (i, el) in children(collection, "TRACK").enumerate() {
                let attrs = el
                    .attributes()
                    .map(|a| (a.name().to_string(), a.value().to_string()))
                    .collect();
                let marks = el
                    .descendants()
                    .filter(|n| n.has_tag_name("POSITION_MARK"))
                    .map(|pm| (attr(pm, "Num"), attr(pm, "Start"), attr(pm, "Type")))
                    .collect();
                reader.by_id.insert(attr(el, "TrackID"), i);
                reader.by_location.insert(attr(el, "Location"), i);
                reader.tracks.push(RawTrack { attrs, marks });
            }
        }
        // The unnamed ROOT folder.
        if let Some(top) = children(root, "PLAYLISTS")
            .next()
            .and_then(|p| children(p, "NODE").next())
        {
            reader.walk(top, &[]);
        }
        Ok(reader)
    }

    /// XML nodes have no id of their own, so a playlist's id is its folder path and name: unlike its position, that
    /// survives a re-export with playlists added elsewhere. A repeated name in one folder gets " #2", " #3".
    fn walk(&mut self, folder: roxmltree::Node, path: &[String]) {
        for node in children(folder, "NODE") {
            let mut node_path = path.to_vec();
            node_path.push(node.attribute("Name").unwrap_or("").to_string());
            match node.attribute("Type") {
                Some(FOLDER) => self.walk(node, &node_path),
                Some(PLAYLIST) => {
                    let base = node_path.join("\t");
                    let (mut key, mut n) = (base.clone(), 1);
                    while self.nodes.iter().any(|(k, _)| *k == key) {
                        n += 1;
                        key = format!("{base} #{n}");
                    }
                    let keys = children(node, "TRACK").map(|t| attr(t, "Key")).collect();
                    let by_location = node.attribute("KeyType") == Some("1");
                    self.nodes.push((
                        key,
                        Node {
                            path: node_path,
                            by_location,
                            keys,
                        },
                    ));
                }
                _ => {}
            }
        }
    }
}

impl Reader for RekordboxXmlReader {
    fn software(&self) -> String {
        self.software.clone()
    }

    fn cue_names(&self) -> &'static [&'static str] {
        CUE_NAMES
    }

    fn playlists(&mut self) -> Result<Vec<Playlist>, ReadError> {
        // The export keeps rekordbox's sidebar order but no dates, so `changed` stays None.
        let mut found: Vec<Playlist> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(order, (key, node))| Playlist {
                id: key.clone(),
                path: node.path.clone(),
                count: node.keys.len(),
                order: order as i64,
                changed: None,
            })
            .collect();
        sort_by_path(&mut found);
        Ok(found)
    }

    fn tracks(&mut self, playlist_id: &str) -> Result<Vec<Track>, ReadError> {
        let (_, node) = self
            .nodes
            .iter()
            .find(|(k, _)| k == playlist_id)
            .ok_or("no such playlist")?;
        let by_key = if node.by_location {
            &self.by_location
        } else {
            &self.by_id
        };
        node.keys
            .iter()
            .filter_map(|key| by_key.get(key))
            .map(|&i| self.tracks[i].track())
            .collect()
    }
}

/// An XML export, read from the file the user picks.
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
    fn setup_row(&self, path: Option<&str>) -> SetupRow {
        match path {
            Some(path) if !path.is_empty() => SetupRow {
                status: "found".into(),
                path: home_short(Path::new(path)),
                found: true,
            },
            _ => SetupRow {
                status: "needs export".into(),
                path: "Choose rekordbox.xml…".into(),
                found: false,
            },
        }
    }
    fn files(&self, path: Option<&str>) -> Vec<PathBuf> {
        path.filter(|p| !p.is_empty()).map(PathBuf::from).into_iter().collect()
    }
    fn open(&self, path: Option<&str>) -> Result<Box<dyn Reader>, OpenError> {
        let path = match path {
            Some(p) if !p.is_empty() && Path::new(p).is_file() => Path::new(p),
            _ => return Err(OpenError::Missing),
        };
        // A parse error, or an XML that isn't a rekordbox export.
        RekordboxXmlReader::open(path)
            .map(|r| Box::new(r) as Box<dyn Reader>)
            .map_err(|e| OpenError::Unreadable(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    //! The rekordbox XML reader on an invented export, written the way rekordbox 7 writes one. (test_rekordbox_xml.py)
    use super::*;

    const EXPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <PRODUCT Name="rekordbox" Version="7.0.0" Company="AlphaTheta"/>
  <COLLECTION Entries="3">
    <TRACK TrackID="11" Name="Nebelbank" Artist="Kalt &amp; Weit" TotalTime="401" AverageBpm="124.00"
           Location="file://localhost/music/nebelbank.wav">
      <TEMPO Inizio="0.025" Bpm="124.00" Metro="4/4" Battito="1"/>
      <POSITION_MARK Name="" Type="0" Start="12.000" Num="-1"/>
      <POSITION_MARK Name="" Type="0" Start="4.000" Num="0"/>
      <POSITION_MARK Name="" Type="0" Start="36.000" Num="1"/>
      <POSITION_MARK Name="" Type="4" Start="365.000" End="373.000" Num="2"/>
      <POSITION_MARK Name="" Type="0" Start="397.000" Num="3"/>
      <POSITION_MARK Name="" Type="0" Start="200.000" Num="7"/>
    </TRACK>
    <TRACK TrackID="12" Name="-----" Artist="" TotalTime="0" AverageBpm="0.00" Location="file://localhost/music/end.wav"/>
    <TRACK TrackID="13" Name="Glass Room" Artist="Mira Sol" TotalTime="386" AverageBpm="0.00"
           Location="file://localhost/music/glass.wav"/>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="2">
      <NODE Name="Sets" Type="0" Count="1">
        <NODE Name="Hall, Dec 12" Type="1" KeyType="0" Entries="3">
          <TRACK Key="13"/><TRACK Key="12"/><TRACK Key="11"/><TRACK Key="99"/>
        </NODE>
      </NODE>
      <NODE Name="By location" Type="1" KeyType="1" Entries="1">
        <TRACK Key="file://localhost/music/nebelbank.wav"/>
      </NODE>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>
"#;

    fn reader(name: &str) -> RekordboxXmlReader {
        let dir = std::env::temp_dir().join(format!("set-o-meter-xml-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("export.xml");
        std::fs::write(&path, EXPORT).unwrap();
        RekordboxXmlReader::open(&path).unwrap()
    }

    fn find(r: &mut RekordboxXmlReader, name: &str) -> String {
        r.playlists()
            .unwrap()
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap()
            .id
    }

    #[test]
    fn lists_playlists_with_their_folder_path() {
        let mut r = reader("list");
        assert_eq!(r.software(), "rekordbox 7.0.0");
        let found: Vec<(Vec<String>, usize)> = r.playlists().unwrap().into_iter().map(|p| (p.path, p.count)).collect();
        assert_eq!(
            found,
            [
                (vec!["By location".to_string()], 1),
                (vec!["Sets".into(), "Hall, Dec 12".into()], 4)
            ]
        );
    }

    #[test]
    fn reads_tracks_in_playlist_order_and_skips_missing_keys() {
        let mut r = reader("order");
        let sets = find(&mut r, "Hall, Dec 12");
        let titles: Vec<String> = r.tracks(&sets).unwrap().into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["Glass Room", "-----", "Nebelbank"]);
    }

    #[test]
    fn reads_hot_cues_by_letter_and_skips_memory_cues() {
        let mut r = reader("cues");
        let by_location = find(&mut r, "By location");
        let [track] = r.tracks(&by_location).unwrap().try_into().unwrap();
        assert_eq!(
            (track.artist.as_str(), track.length, track.bpm),
            ("Kalt & Weit", 401.0, 124.0)
        );
        let cues: Vec<(&str, f64, bool)> = track.cues.iter().map(|c| (c.name.as_str(), c.at, c.is_loop)).collect();
        assert_eq!(
            cues,
            [
                ("Hot cue A", 4.0, false),
                ("Hot cue B", 36.0, false),
                ("Hot cue H", 200.0, false), // cues come sorted by time, whatever their letter
                ("Hot cue C", 365.0, true),
                ("Hot cue D", 397.0, false),
            ]
        );
    }

    #[test]
    fn a_file_that_is_not_xml_is_unreadable_and_a_missing_one_missing() {
        let dir = std::env::temp_dir().join(format!("set-o-meter-xml-{}-bad", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.xml");
        std::fs::write(&path, "<DJ_PLAYLISTS><COLLECTION>").unwrap();
        assert!(matches!(
            RekordboxXmlKind.open(path.to_str()),
            Err(OpenError::Unreadable(_))
        ));
        assert!(matches!(
            RekordboxXmlKind.open(dir.join("nope.xml").to_str()),
            Err(OpenError::Missing)
        ));
        assert!(matches!(RekordboxXmlKind.open(None), Err(OpenError::Missing)));
    }
}
