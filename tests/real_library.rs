//! Opt-in smoke test against the rekordbox library on this computer:
//! `SET_O_METER_REAL_LIBRARY=1 cargo test --test real_library -- --nocapture`
//!
//! Skipped by default and in CI. It checks invariants only and prints aggregate figures, never track or playlist
//! names, so its output is safe to paste. The library itself never enters the repo. (test_real_library.py)

use set_o_meter::engine::{estimate, is_set_end, time_playlist, tracklist, Settings};
use set_o_meter::libraries;

#[test]
fn every_playlist_times_without_errors() {
    if std::env::var_os("SET_O_METER_REAL_LIBRARY").is_none() {
        return; // opt-in: reads a real library
    }
    let mut reader = libraries::kind("rekordbox")
        .open(None)
        .expect("no readable rekordbox library");
    let playlists = reader.playlists().unwrap();
    assert!(!playlists.is_empty());
    let (mut tracks_read, mut notes, mut unkeyed) = (0, 0, 0);
    for p in &playlists {
        let tracks = reader.tracks(&p.id).unwrap();
        assert_eq!(tracks.len(), p.count);
        // ----- markers have no key: leave them out of the count of tracks without one
        unkeyed += tracks
            .iter()
            .filter(|t| t.key.is_none() && !is_set_end(&t.title))
            .count();
        let (entries, timed, timing) = time_playlist(&tracks, &Settings::default(), None);
        tracks_read += tracks.len();
        notes += timed
            .iter()
            .take(entries.default_cut)
            .filter(|t| !t.why.is_empty())
            .count();
        assert!(timing.total <= timing.upper_bound + 1e-6);
        assert!(timed
            .iter()
            .all(|t| 0.0 <= t.a && t.a <= t.b && t.b <= t.c && t.c <= t.d));
        assert_eq!(tracklist(&timing, false).lines().count(), timing.rows.len());
        estimate(&timing, 60.0);
    }
    println!(
        "\n{} playlists, {tracks_read} entries ({unkeyed} tracks without a key), {notes} timing notes inside the sets",
        playlists.len()
    );
}
