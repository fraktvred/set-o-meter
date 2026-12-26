//! How long a playlist plays as a mixed set. Pure functions over reader tracks; all times in seconds. (engine.py)
//!
//! Ported from the original set_length.py CLI (the overlap maths, the ----- set end, the target estimate, the
//! tracklist) and from the agreed UI design (the 30 s fallback fades and the timing-note wording), which wins where
//! they differ.

use crate::readers::base::{Key, Track};
use crate::readers::key::Notation;

pub const BEATS_PER_BAR: f64 = 4.0;
/// Libraries store the length in whole seconds (rekordbox Length, XML TotalTime), so a cue in the file's last second
/// can sit past it; without this slack such tracks were flagged as out of order.
pub const LENGTH_SLACK: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CueMode {
    Fade,
    StartEnd,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TempoMode {
    Original,
    Fixed,
    Shift,
}

/// Timing notes. Code tests a note's kind, never its wording: the wording is free to change. The short label is the
/// fold-out's one line per track; the full wording (`Timed::why`) is the row's hover text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    NoCues,
    NoEnd,
    OutOfOrder,
    Loop,
    NoLength,
    NoBpm,
    SecondEnd,
}

impl Note {
    pub const ALL: [Note; 7] = [
        Note::NoCues,
        Note::NoEnd,
        Note::OutOfOrder,
        Note::Loop,
        Note::NoLength,
        Note::NoBpm,
        Note::SecondEnd,
    ];

    /// The kind as the page knows it.
    pub fn key(self) -> &'static str {
        match self {
            Note::NoCues => "noCues",
            Note::NoEnd => "noEnd",
            Note::OutOfOrder => "outOfOrder",
            Note::Loop => "loop",
            Note::NoLength => "noLength",
            Note::NoBpm => "noBpm",
            Note::SecondEnd => "secondEnd",
        }
    }

    /// The fold-out's label (Python's SHORT_NOTE).
    pub fn short(self) -> &'static str {
        match self {
            Note::NoCues => "no cues",
            Note::NoEnd => "no end cue",
            Note::OutOfOrder => "cues out of order",
            Note::Loop => "has a loop",
            Note::NoLength => "no length",
            Note::NoBpm => "no BPM",
            Note::SecondEnd => "ignored",
        }
    }

    /// The wording of the notes that take no value; NoCues and Loop name one, so they are worded where they arise.
    fn why(self) -> &'static str {
        match self {
            Note::NoEnd => "to the track end",
            Note::OutOfOrder => "cues out of order, used start and end",
            Note::NoLength => "no length, counts as 0:00",
            Note::NoBpm => "no BPM, used the fallback fades",
            Note::NoCues | Note::Loop | Note::SecondEnd => "",
        }
    }
}

/// Added to a track's note when the fixed BPM can't apply to it.
const OWN_TEMPO: &str = "no BPM, plays at its own tempo";

/// A playlist note, not a track's: see `Entries`.
pub const SECOND_END: &str = "Second set end marker, ignored: the first one wins";

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub mode: CueMode,
    /// Cue names for fade in starts, fade in done, fade out starts, fade out done. Start-and-end mode uses the first
    /// and last as track start and track end.
    pub cue_map: [String; 4],
    /// Start-and-end mode: every fade lasts this long.
    pub fade_bars: f64,
    /// No-cues mode: every transition overlaps this long.
    pub overlap_bars: f64,
    /// Seconds, for tracks without usable cues in any mode; capped at half the track.
    pub fallback_fade: f64,
    pub tempo: TempoMode,
    pub fixed_bpm: f64,
    pub shift_percent: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: CueMode::Fade,
            cue_map: ["Hot cue A", "Hot cue B", "Hot cue C", "Hot cue D"].map(String::from),
            fade_bars: 16.0,
            overlap_bars: 32.0,
            fallback_fade: 30.0,
            tempo: TempoMode::Original,
            fixed_bpm: 128.0,
            shift_percent: 3.0,
        }
    }
}

/// A track resolved to its four fade times, already scaled to the played tempo.
#[derive(Clone, Debug, PartialEq)]
pub struct Timed {
    pub track: Track,
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    /// The timing note's wording; empty when the cues were used as they are.
    pub why: String,
    pub note: Option<Note>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub timed: Timed,
    /// Set-relative.
    pub start: f64,
    /// Set-relative, after the outgoing overlap.
    pub end: f64,
    pub playable: f64,
    /// With the next track in the set.
    pub overlap: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SetTiming {
    pub rows: Vec<Row>,
    pub total: f64,
    /// No overlaps at all.
    pub upper_bound: f64,
}

impl SetTiming {
    pub fn per_track(&self) -> f64 {
        if self.rows.is_empty() {
            0.0
        } else {
            self.total / self.rows.len() as f64
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    /// Tracks for the target; None when the set has no playable time.
    pub need: Option<i64>,
    /// Set-relative end of the track that reaches the target, when the set already does.
    pub crosses_at: Option<f64>,
    /// Tracks still to add when it doesn't (the dashed blocks in the bar).
    pub more: i64,
}

impl Estimate {
    pub fn approximate(&self) -> bool {
        self.crosses_at.is_none()
    }
}

/// A playlist split at its set end. `-----` tracks are markers, never rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Entries {
    pub tracks: Vec<Track>,
    /// Tracks before the first -----, else all of them.
    pub default_cut: usize,
    /// For each later -----, the number of tracks before it.
    pub ignored_markers: Vec<usize>,
}

pub fn fmt(seconds: f64) -> String {
    // Rounds half up like the UI's Math.round; Rust's round() goes away from zero. div_euclid is Python's divmod.
    let total = (seconds + 0.5).floor() as i64;
    let (h, rem) = (total.div_euclid(3600), total.rem_euclid(3600));
    let (m, s) = (rem / 60, rem % 60);
    if h != 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Python's `str.strip()`: Rust's whitespace plus the four ASCII separators Python also counts as space.
pub fn py_strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

pub fn is_set_end(title: &str) -> bool {
    let stripped = py_strip(title);
    !stripped.is_empty() && stripped.chars().all(|c| matches!(c, '-' | '–' | '—'))
}

pub fn split_entries(tracks: &[Track]) -> Entries {
    let mut rows = Vec::new();
    let mut markers = Vec::new();
    for t in tracks {
        if is_set_end(&t.title) {
            markers.push(rows.len());
        } else {
            rows.push(t.clone());
        }
    }
    let default_cut = markers.first().copied().unwrap_or(rows.len());
    Entries {
        tracks: rows,
        default_cut,
        ignored_markers: markers.into_iter().skip(1).collect(),
    }
}

/// Factor every time in the track is multiplied by at the played tempo.
pub fn tempo_scale(track: &Track, s: &Settings) -> f64 {
    if s.tempo == TempoMode::Fixed && track.bpm > 0.0 && s.fixed_bpm > 0.0 {
        return track.bpm / s.fixed_bpm;
    }
    if s.tempo == TempoMode::Shift && s.shift_percent > -100.0 {
        return 1.0 / (1.0 + s.shift_percent / 100.0);
    }
    1.0 // original tempo, or a fixed BPM on a track without one, which `resolve` notes
}

fn bars(bars: f64, track: &Track) -> Option<f64> {
    (track.bpm > 0.0).then_some(bars * BEATS_PER_BAR * 60.0 / track.bpm)
}

/// B and C for fades of `fade` seconds inside A–D, each at most half of it.
fn whole_span(a: f64, d: f64, fade: f64) -> (f64, f64) {
    let fade = fade.min((d - a) / 2.0);
    (a + fade, d - fade)
}

/// Python's `f"{x:g}"`: six significant digits, trailing zeros dropped, an exponent below 1e-4 and from 1e6 on.
pub fn format_g(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return if x == 0.0 {
            "0".into()
        } else {
            format!("{x}").to_lowercase()
        };
    }
    // `{:.5e}` rounds to six significant digits exactly as printf does, and tells where the point falls after rounding.
    let sci = format!("{x:.5e}");
    let (mantissa, exp) = sci.split_once('e').expect("{:e} always has an exponent");
    let exp: i32 = exp.parse().expect("{:e}'s exponent is an integer");
    let trim = |s: &str| s.trim_end_matches('0').trim_end_matches('.').to_string();
    if (-4..6).contains(&exp) {
        trim(&format!("{x:.*}", (5 - exp) as usize))
    } else {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{}e{sign}{:02}", trim(mantissa), exp.abs())
    }
}

fn timed(track: &Track, (a, b, c, d): (f64, f64, f64, f64), why: String, note: Option<Note>) -> Timed {
    Timed {
        track: track.clone(),
        a,
        b,
        c,
        d,
        why,
        note,
    }
}

fn whole(track: &Track, fade: f64, why: String, note: Option<Note>) -> Timed {
    let (b, c) = whole_span(0.0, track.length, fade);
    timed(track, (0.0, b, c, track.length), why, note)
}

fn fallback(track: &Track, s: &Settings, note: Note) -> Timed {
    let why = match note {
        Note::NoCues => format!("whole track, {} s fades", format_g(s.fallback_fade)),
        _ => note.why().to_string(),
    };
    whole(track, s.fallback_fade, why, Some(note))
}

fn resolve_fade(track: &Track, s: &Settings) -> Timed {
    let cues = s.cue_map.each_ref().map(|name| track.cue(name));
    if cues.iter().all(Option::is_none) {
        return fallback(track, s, Note::NoCues);
    }
    let [ka, kb, kc, kd] = cues.map(|c| c.map(|c| c.at));
    let a = ka.unwrap_or(0.0);
    let d = kd.unwrap_or(track.length);
    let b = kb.unwrap_or(a);
    let c = kc.unwrap_or(d);
    if !(a <= b && b <= c && c <= d && d <= track.length + LENGTH_SLACK) {
        return fallback(track, s, Note::OutOfOrder);
    }
    if kd.is_none() {
        return timed(track, (a, b, c, d), Note::NoEnd.why().into(), Some(Note::NoEnd));
    }
    if let Some(out) = cues[2].filter(|c| c.is_loop) {
        return timed(
            track,
            (a, b, c, d),
            format!("loop on {}, may play longer", out.name),
            Some(Note::Loop),
        );
    }
    timed(track, (a, b, c, d), String::new(), None)
}

fn resolve_start_end(track: &Track, s: &Settings) -> Timed {
    let (start, end) = (track.cue(&s.cue_map[0]), track.cue(&s.cue_map[3]));
    if start.is_none() && end.is_none() {
        return fallback(track, s, Note::NoCues);
    }
    let a = start.map_or(0.0, |c| c.at);
    let d = end.map_or(track.length, |c| c.at);
    if !(a < d && d <= track.length + LENGTH_SLACK) {
        return fallback(track, s, Note::OutOfOrder);
    }
    let Some(fade) = bars(s.fade_bars, track) else {
        let (b, c) = whole_span(a, d, s.fallback_fade);
        return timed(track, (a, b, c, d), Note::NoBpm.why().into(), Some(Note::NoBpm));
    };
    let (b, c) = whole_span(a, d, fade);
    if end.is_none() {
        return timed(track, (a, b, c, d), Note::NoEnd.why().into(), Some(Note::NoEnd));
    }
    timed(track, (a, b, c, d), String::new(), None)
}

fn resolve_none(track: &Track, s: &Settings) -> Timed {
    match bars(s.overlap_bars, track) {
        None => fallback(track, s, Note::NoBpm),
        Some(overlap) => whole(track, overlap, String::new(), None),
    }
}

pub fn resolve(track: &Track, s: &Settings) -> Timed {
    if track.length == 0.0 {
        return timed(
            track,
            (0.0, 0.0, 0.0, 0.0),
            Note::NoLength.why().into(),
            Some(Note::NoLength),
        );
    }
    let mut t = match s.mode {
        CueMode::Fade => resolve_fade(track, s),
        CueMode::StartEnd => resolve_start_end(track, s),
        CueMode::None => resolve_none(track, s),
    };
    if s.tempo == TempoMode::Fixed && track.bpm <= 0.0 {
        // A track with a note already keeps its kind: a row has one.
        t.note.get_or_insert(Note::NoBpm);
        if !t.why.is_empty() {
            t.why.push_str("; ");
        }
        t.why.push_str(OWN_TEMPO);
    }
    let k = tempo_scale(track, s);
    (t.a, t.b, t.c, t.d) = (t.a * k, t.b * k, t.c * k, t.d * k);
    t
}

/// Overlap per transition = min(fade out of this track, fade in of the next); the last track has none.
pub fn time_set(timed: &[Timed]) -> SetTiming {
    let mut rows = Vec::with_capacity(timed.len());
    let (mut elapsed, mut upper) = (0.0, 0.0);
    for (i, t) in timed.iter().enumerate() {
        let playable = (t.d - t.a).max(0.0);
        upper += playable;
        let overlap = timed
            .get(i + 1)
            .map_or(0.0, |next| (t.d - t.c).min(next.b - next.a).max(0.0));
        let start = elapsed;
        elapsed += playable - overlap;
        rows.push(Row {
            timed: t.clone(),
            start,
            end: elapsed,
            playable,
            overlap,
        });
    }
    SetTiming {
        rows,
        total: elapsed,
        upper_bound: upper,
    }
}

/// Tracks it takes to fill the target: the crossing track if the set gets there, else extrapolated.
pub fn estimate(timing: &SetTiming, target_minutes: f64) -> Estimate {
    let target = target_minutes * 60.0;
    if target <= 0.0 {
        return Estimate {
            need: Some(0),
            crosses_at: Some(0.0),
            more: 0,
        };
    }
    if let Some((i, row)) = timing.rows.iter().enumerate().find(|(_, row)| row.end >= target) {
        return Estimate {
            need: Some(i as i64 + 1),
            crosses_at: Some(row.end),
            more: 0,
        };
    }
    if timing.per_track() <= 0.0 {
        return Estimate {
            need: None,
            crosses_at: None,
            more: 0,
        };
    }
    let need = (target / timing.per_track()).ceil() as i64;
    Estimate {
        need: Some(need),
        crosses_at: None,
        more: need - timing.rows.len() as i64,
    }
}

/// The whole calculation for one playlist. `cut` is how many tracks the set holds; None means the ----- default.
pub fn time_playlist(tracks: &[Track], s: &Settings, cut: Option<i64>) -> (Entries, Vec<Timed>, SetTiming) {
    let entries = split_entries(tracks);
    let n = match cut {
        None => entries.default_cut,
        Some(cut) => cut.clamp(0, entries.tracks.len() as i64) as usize,
    };
    let timed: Vec<Timed> = entries.tracks.iter().map(|t| resolve(t, s)).collect();
    let timing = time_set(&timed[..n]);
    (entries, timed, timing)
}

/// Render a multi-artist tag, dropping repeats of the same artist.
///
/// Semicolons always separate artists. Commas usually do too, but can also sit inside a single name
/// ("Earth, Wind & Fire"), so comma-joined groups keep their comma and are only deduped, never re-joined with "&".
pub fn format_artist(name: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut groups = Vec::new();
    for group in name.split(';') {
        let mut parts = Vec::new();
        for part in group.split(',') {
            let part = py_strip(part);
            // Full case folding, as Python's casefold: "Straße" and "STRASSE" are one artist.
            if !part.is_empty() && seen.insert(caseless::default_case_fold_str(part)) {
                parts.push(part);
            }
        }
        if !parts.is_empty() {
            groups.push(parts.join(", "));
        }
    }
    if groups.is_empty() {
        py_strip(name).to_string()
    } else {
        groups.join(" & ")
    }
}

pub fn display_name(track: &Track) -> String {
    let artist = format_artist(&track.artist);
    if artist.is_empty() {
        track.title.clone()
    } else {
        format!("{artist} - {}", track.title)
    }
}

/// Pasteable tracklist: set-relative start time, then artist - title.
pub fn tracklist(timing: &SetTiming, numbered: bool) -> String {
    let num_width = format!("{}.", timing.rows.len()).len();
    let time_width = timing.rows.iter().map(|r| fmt(r.start).len()).max().unwrap_or(0);
    let lines: Vec<String> = timing
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let prefix = if numbered {
                format!("{:<num_width$}  ", format!("{}.", i + 1))
            } else {
                String::new()
            };
            format!(
                "{prefix}{:>time_width$}  {}",
                fmt(row.start),
                display_name(&row.timed.track)
            )
        })
        .collect();
    lines.join("\n")
}

/// How well a track follows the one before it, in tempo or in key: the tracklist colours each by it. Code tests the
/// kind; `key` is how the page knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jump {
    Smooth,
    Stretch,
    Clash,
}

impl Jump {
    pub fn key(self) -> &'static str {
        match self {
            Jump::Smooth => "smooth",
            Jump::Stretch => "stretch",
            Jump::Clash => "clash",
        }
    }
}

/// Tempo jumps are measured relative to the tempo, so a pitch-fader move counts the same at 90 and at 174 BPM
/// (user, 2026-12-10: 172 → 174 smooth, 165 → 175 a stretch, 135 → 175 a clash).
pub const SMOOTH_TEMPO: f64 = 0.025;
pub const STRETCH_TEMPO: f64 = 0.065;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TempoJump {
    pub jump: Jump,
    /// The change in BPM, against the next track played at half or double time when that is closer.
    pub step: f64,
    /// 1, or 0.5 / 2 when the next track mixes in at half / double its tempo.
    pub ratio: f64,
}

/// The jump from one track's library BPM to the next's (the tempo setting plays no part); None when either has none.
pub fn tempo_jump(from: f64, to: f64) -> Option<TempoJump> {
    if from <= 0.0 || to <= 0.0 {
        return None;
    }
    // 1 first: on a tie the plain tempo wins
    let ratio = [1.0, 0.5, 2.0]
        .into_iter()
        .min_by(|a, b| (to * a - from).abs().total_cmp(&(to * b - from).abs()))
        .expect("three ratios");
    let step = to * ratio - from;
    let change = step.abs() / from;
    let jump = if change <= SMOOTH_TEMPO {
        Jump::Smooth
    } else if change <= STRETCH_TEMPO {
        Jump::Stretch
    } else {
        Jump::Clash
    };
    Some(TempoJump { jump, step, ratio })
}

/// On the Camelot wheel: the same key, a neighbour, or the other ring on the same number mix smoothly; two steps, or
/// one step and the other ring, are a stretch; anything further clashes.
pub fn key_jump(from: Key, to: Key) -> Jump {
    let apart = (from.number as i32 - to.number as i32).rem_euclid(12);
    let steps = apart.min(12 - apart);
    match (from.minor == to.minor, steps) {
        (true, 0 | 1) | (false, 0) => Jump::Smooth,
        (true, 2) | (false, 1) => Jump::Stretch,
        _ => Jump::Clash,
    }
}

/// A row's hover text for its jump in: "145 → 172 BPM, +18.6 % · 5A → 5A, same key". Empty when nothing is known.
pub fn jump_why(from: &Track, to: &Track, notation: Notation) -> String {
    let mut parts = Vec::new();
    if let Some(t) = tempo_jump(from.bpm, to.bpm) {
        let change = format!("{:+.1} %", t.step / from.bpm * 100.0);
        let how = match t.ratio {
            r if r < 1.0 => format!("double time, {change}"),
            r if r > 1.0 => format!("half time, {change}"),
            _ => change,
        };
        parts.push(format!("{} → {} BPM, {how}", format_g(from.bpm), format_g(to.bpm)));
    }
    if let (Some(a), Some(b)) = (from.key, to.key) {
        let how = match key_jump(a, b) {
            Jump::Smooth if a == b => "same key",
            Jump::Smooth => "in key",
            Jump::Stretch => "a stretch",
            Jump::Clash => "clashes",
        };
        parts.push(format!("{} → {}, {how}", a.name(notation), b.name(notation)));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    //! The calculation engine on invented tracks. Every name and number here is made up. (test_engine.py)
    use super::*;
    use crate::readers::base::Cue;

    fn fade() -> Settings {
        Settings::default()
    }

    fn track(title: &str, artist: &str, length: f64, bpm: f64) -> Track {
        Track {
            title: title.into(),
            artist: artist.into(),
            length,
            bpm,
            ..Track::default()
        }
    }

    /// Python's `cued`: hot cues A–D where given, artist Osk, 120 BPM.
    fn cued_with(title: &str, length: f64, abcd: [Option<f64>; 4], bpm: f64, loop_c: bool) -> Track {
        let cues = abcd
            .iter()
            .zip("ABCD".chars())
            .filter_map(|(at, letter)| at.map(|at| Cue::new(format!("Hot cue {letter}"), at, loop_c && letter == 'C')))
            .collect();
        Track {
            cues,
            ..track(title, "Osk", length, bpm)
        }
    }

    fn cued(title: &str, length: f64, a: f64, b: f64, c: f64, d: f64) -> Track {
        cued_with(title, length, [Some(a), Some(b), Some(c), Some(d)], 120.0, false)
    }

    fn abcd(t: &Timed) -> (f64, f64, f64, f64) {
        (t.a, t.b, t.c, t.d)
    }

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-6 * b.abs().max(1e-12)
    }

    #[test]
    fn overlap_is_the_shorter_of_fade_out_and_next_fade_in() {
        let one = cued("Nebelbank", 400.0, 0.0, 30.0, 360.0, 400.0); // fade out 40 s
        let two = cued("Glass Room", 380.0, 10.0, 30.0, 350.0, 380.0); // fade in 20 s
        let timing = time_set(&[resolve(&one, &fade()), resolve(&two, &fade())]);
        assert_eq!(timing.rows.iter().map(|r| r.overlap).collect::<Vec<_>>(), [20.0, 0.0]);
        assert_eq!(timing.total, 400.0 - 20.0 + 370.0);
        assert_eq!(timing.upper_bound, 400.0 + 370.0);
        assert_eq!(timing.rows[1].start, 380.0);
    }

    #[test]
    fn fully_cued_track_has_no_note() {
        assert_eq!(
            resolve(&cued("Nebelbank", 400.0, 4.0, 36.0, 365.0, 397.0), &fade()).why,
            ""
        );
    }

    #[test]
    fn no_cues_falls_back_to_whole_track_with_30s_fades() {
        let t = resolve(&track("Moth Light", "Tessel", 344.0, 0.0), &fade());
        assert_eq!(abcd(&t), (0.0, 30.0, 314.0, 344.0));
        assert_eq!(t.why, "whole track, 30 s fades");
    }

    #[test]
    fn fallback_fade_is_capped_at_half_a_short_track() {
        let t = resolve(&track("Sting", "Tessel", 40.0, 0.0), &fade());
        assert_eq!((t.b, t.c), (20.0, 20.0));
    }

    #[test]
    fn cues_out_of_order_fall_back() {
        let t = resolve(&cued("Underpass", 422.0, 8.0, 40.0, 300.0, 250.0), &fade());
        assert_eq!((t.a, t.d), (0.0, 422.0));
        assert_eq!(t.why, "cues out of order, used start and end");
    }

    #[test]
    fn cue_past_the_track_end_counts_as_out_of_order() {
        assert!(resolve(&cued("Underpass", 300.0, 0.0, 30.0, 280.0, 310.0), &fade())
            .why
            .starts_with("cues out of order"));
    }

    #[test]
    fn cue_in_the_last_second_is_fine_though_lengths_are_whole_seconds() {
        let t = resolve(&cued("Underpass", 300.0, 0.0, 30.0, 280.0, 300.6), &fade());
        assert_eq!((t.d, t.why.as_str()), (300.6, ""));
        let start_end = Settings {
            mode: CueMode::StartEnd,
            ..fade()
        };
        let a_d = cued_with("Underpass", 300.0, [Some(2.0), None, None, Some(300.6)], 120.0, false);
        assert_eq!(resolve(&a_d, &start_end).why, "");
    }

    #[test]
    fn missing_d_plays_to_the_track_end() {
        let t = resolve(
            &cued_with(
                "Ferngas",
                410.0,
                [Some(0.0), Some(32.0), Some(372.0), None],
                120.0,
                false,
            ),
            &fade(),
        );
        assert_eq!(t.d, 410.0);
        assert_eq!(t.why, "to the track end");
    }

    #[test]
    fn missing_b_and_c_mean_no_fade_on_that_side() {
        let t = resolve(
            &cued_with(
                "Pulse Garden",
                359.0,
                [Some(10.0), None, None, Some(350.0)],
                120.0,
                false,
            ),
            &fade(),
        );
        assert_eq!((t.b, t.c), (10.0, 350.0));
    }

    #[test]
    fn loop_on_the_fade_out_cue_is_noted() {
        let t = cued_with(
            "Low Orbit",
            377.0,
            [Some(6.0), Some(38.0), Some(341.0), Some(373.0)],
            120.0,
            true,
        );
        assert_eq!(resolve(&t, &fade()).why, "loop on Hot cue C, may play longer");
    }

    #[test]
    fn track_without_length_counts_as_zero() {
        let t = resolve(&track("Iron Tide (stream)", "Bruch", 0.0, 0.0), &fade());
        assert_eq!((t.a, t.d, t.why.as_str()), (0.0, 0.0, "no length, counts as 0:00"));
    }

    #[test]
    fn cue_mapping_follows_the_settings() {
        let s = Settings {
            cue_map: ["Hot cue E", "Hot cue F", "Hot cue G", "Hot cue H"].map(String::from),
            ..fade()
        };
        let cues = "EFGH"
            .chars()
            .zip([2.0, 30.0, 350.0, 380.0])
            .map(|(x, t)| Cue::new(format!("Hot cue {x}"), t, false));
        let t = Track {
            cues: cues.collect(),
            ..track("Spool", "Lumen Archiv", 388.0, 120.0)
        };
        assert_eq!(resolve(&t, &s).why, "");
        assert_eq!(resolve(&t, &fade()).why, "whole track, 30 s fades"); // A–D absent counts as no cues
    }

    #[test]
    fn start_and_end_mode_uses_one_fade_length_in_bars() {
        let s = Settings {
            mode: CueMode::StartEnd,
            fade_bars: 16.0,
            ..fade()
        }; // 16 bars at 120 BPM = 32 s
        let t = resolve(
            &cued_with("Night Bus", 400.0, [Some(4.0), None, None, Some(396.0)], 120.0, false),
            &s,
        );
        assert_eq!((abcd(&t), t.why.as_str()), ((4.0, 36.0, 364.0, 396.0), ""));
    }

    #[test]
    fn start_and_end_mode_without_end_cue_plays_to_the_end() {
        let s = Settings {
            mode: CueMode::StartEnd,
            ..fade()
        };
        let t = resolve(
            &cued_with("Night Bus", 400.0, [Some(4.0), None, None, None], 120.0, false),
            &s,
        );
        assert_eq!((t.d, t.why.as_str()), (400.0, "to the track end"));
    }

    #[test]
    fn no_cues_mode_overlaps_every_transition_by_the_set_length() {
        let s = Settings {
            mode: CueMode::None,
            overlap_bars: 32.0,
            ..fade()
        }; // 32 bars at 120 BPM = 64 s
        let one = resolve(&cued("Spare Room", 300.0, 10.0, 20.0, 280.0, 290.0), &s);
        let two = resolve(&cued("Exit Song", 300.0, 10.0, 20.0, 280.0, 290.0), &s);
        assert_eq!((one.a, one.d, one.why.as_str()), (0.0, 300.0, ""));
        assert_eq!(time_set(&[one, two]).rows[0].overlap, 64.0);
    }

    #[test]
    fn bar_lengths_need_a_bpm() {
        let t = resolve(
            &track("Coda", "Bruch", 318.0, 0.0),
            &Settings {
                mode: CueMode::None,
                ..fade()
            },
        );
        assert_eq!((t.b, t.why.as_str()), (30.0, "no BPM, used the fallback fades"));
    }

    #[test]
    fn every_timing_note_carries_its_kind_and_every_kind_has_a_label() {
        // The page and the Api act on the kind, never the wording: a note without its kind would lose its label.
        let none = Settings {
            mode: CueMode::None,
            ..fade()
        };
        let cases = [
            (Note::NoCues, track("Moth Light", "Tessel", 344.0, 0.0), fade()),
            (
                Note::NoEnd,
                cued_with(
                    "Ferngas",
                    410.0,
                    [Some(0.0), Some(32.0), Some(372.0), None],
                    120.0,
                    false,
                ),
                fade(),
            ),
            (
                Note::OutOfOrder,
                cued("Underpass", 422.0, 8.0, 40.0, 300.0, 250.0),
                fade(),
            ),
            (
                Note::Loop,
                cued_with(
                    "Low Orbit",
                    377.0,
                    [Some(6.0), Some(38.0), Some(341.0), Some(373.0)],
                    120.0,
                    true,
                ),
                fade(),
            ),
            (Note::NoLength, track("Iron Tide (stream)", "Bruch", 0.0, 0.0), fade()),
            (Note::NoBpm, track("Coda", "Bruch", 318.0, 0.0), none),
        ];
        for (kind, t, s) in &cases {
            let t = resolve(t, s);
            assert_eq!((t.note, !t.why.is_empty()), (Some(*kind), true), "{kind:?}");
        }
        assert_eq!(
            resolve(&cued("Nebelbank", 400.0, 4.0, 36.0, 365.0, 397.0), &fade()).note,
            None
        );
        let tested: Vec<Note> = cases.iter().map(|c| c.0).chain([Note::SecondEnd]).collect();
        assert_eq!(tested, Note::ALL);
        assert!(Note::ALL.iter().all(|n| !n.short().is_empty()));
    }

    #[test]
    fn fixed_bpm_scales_every_time() {
        let s = Settings {
            tempo: TempoMode::Fixed,
            fixed_bpm: 128.0,
            ..fade()
        };
        let t = resolve(
            &cued_with(
                "Rust Choir",
                420.0,
                [Some(0.0), Some(32.0), Some(384.0), Some(416.0)],
                124.0,
                false,
            ),
            &s,
        );
        assert!(approx(t.d, 416.0 * 124.0 / 128.0));
        assert!(approx(t.b, 32.0 * 124.0 / 128.0));
    }

    #[test]
    fn fixed_bpm_notes_a_track_it_cannot_apply_to() {
        let fixed = Settings {
            tempo: TempoMode::Fixed,
            ..fade()
        };
        let marks = [Some(0.0), Some(32.0), Some(384.0), Some(416.0)];
        let no_bpm = cued_with("Rust Choir", 420.0, marks, 0.0, false);
        let t = resolve(&no_bpm, &fixed);
        assert_eq!(
            (t.d, t.note, t.why.as_str()),
            (416.0, Some(Note::NoBpm), "no BPM, plays at its own tempo")
        );
        assert_eq!(resolve(&no_bpm, &fade()).note, None); // the other tempos don't need a BPM
        assert_eq!(
            resolve(&cued_with("Rust Choir", 420.0, marks, 124.0, false), &fixed).note,
            None
        );
        // a note it already has keeps its kind and gains the wording
        let t = resolve(&track("Moth Light", "Tessel", 344.0, 0.0), &fixed);
        assert_eq!(
            (t.note, t.why.as_str()),
            (
                Some(Note::NoCues),
                "whole track, 30 s fades; no BPM, plays at its own tempo"
            )
        );
    }

    #[test]
    fn shift_percent_scales_every_time() {
        let s = Settings {
            tempo: TempoMode::Shift,
            shift_percent: 3.0,
            ..fade()
        };
        assert!(approx(
            resolve(&cued("Rust Choir", 412.0, 0.0, 32.0, 380.0, 412.0), &s).d,
            400.0
        ));
    }

    fn plain(title: &str) -> Track {
        cued_with(title, 300.0, [None; 4], 120.0, false)
    }

    #[test]
    fn first_dash_track_ends_the_set_and_is_never_a_row() {
        let tracks = [
            plain("One"),
            track("-----", "", 0.0, 0.0),
            plain("Two"),
            track("–––", "", 0.0, 0.0),
            plain("Three"),
        ];
        let entries = split_entries(&tracks);
        assert_eq!(
            entries.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            ["One", "Two", "Three"]
        );
        assert_eq!(entries.default_cut, 1);
        assert_eq!(entries.ignored_markers, [2]);
    }

    #[test]
    fn no_dash_track_means_the_whole_playlist() {
        assert_eq!(split_entries(&[plain("One"), plain("Two")]).default_cut, 2);
    }

    #[test]
    fn dash_track_first_means_an_empty_set() {
        let (entries, _, timing) = time_playlist(&[track("-----", "", 0.0, 0.0), plain("One")], &fade(), None);
        assert_eq!(entries.default_cut, 0);
        assert!(timing.rows.is_empty() && timing.total == 0.0 && timing.per_track() == 0.0);
        assert_eq!(estimate(&timing, 60.0).need, None);
    }

    #[test]
    fn moved_line_overrides_the_dash_track_and_is_clamped() {
        let one = cued("One", 300.0, 0.0, 30.0, 270.0, 300.0);
        let tracks = [
            one.clone(),
            track("-----", "", 0.0, 0.0),
            Track {
                title: "Two".into(),
                ..one
            },
        ];
        assert_eq!(time_playlist(&tracks, &fade(), Some(2)).2.rows.len(), 2);
        assert_eq!(time_playlist(&tracks, &fade(), Some(9)).2.rows.len(), 2);
    }

    #[test]
    fn last_track_in_the_set_has_no_outgoing_overlap_even_if_more_follow() {
        let tracks = [
            cued("One", 300.0, 0.0, 30.0, 270.0, 300.0),
            cued("Two", 300.0, 0.0, 30.0, 270.0, 300.0),
        ];
        assert_eq!(time_playlist(&tracks, &fade(), Some(1)).2.total, 300.0);
    }

    fn even_set(n: usize) -> SetTiming {
        let timed: Vec<Timed> = (0..n)
            .map(|i| resolve(&cued(&format!("T{i}"), 600.0, 0.0, 30.0, 570.0, 600.0), &fade()))
            .collect();
        time_set(&timed)
    }

    #[test]
    fn estimate_reports_the_crossing_track() {
        let est = estimate(&even_set(8), 60.0); // ends at 570, 1140, 1710, 2280, 2850, 3420, 3990
        assert_eq!(
            (est.need, est.crosses_at, est.approximate(), est.more),
            (Some(7), Some(3990.0), false, 0)
        );
    }

    #[test]
    fn estimate_extrapolates_from_the_average_track() {
        let est = estimate(&even_set(3), 60.0); // 1740 s, 580 each
        assert_eq!((est.need, est.more, est.approximate()), (Some(7), 4, true));
        // ceil(3600 / 580)
    }

    #[test]
    fn fmt_rounds_half_up_and_shows_hours() {
        assert_eq!(fmt(59.5), "1:00");
        assert_eq!(fmt(3600.0), "1:00:00");
        assert_eq!(fmt(4316.0), "1:11:56");
    }

    #[test]
    fn format_artist_dedupes_and_keeps_commas_inside_names() {
        assert_eq!(format_artist("Mira Sol; Osk; mira sol"), "Mira Sol & Osk");
        assert_eq!(format_artist("Wind, Rain & Fire"), "Wind, Rain & Fire");
    }

    #[test]
    fn tracklist_aligns_times_and_numbers() {
        let rows: Vec<Timed> = (0..10)
            .map(|i| resolve(&cued(&format!("Track {i}"), 400.0, 0.0, 30.0, 370.0, 400.0), &fade()))
            .collect();
        let text = tracklist(&time_set(&rows), true);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "1.    0:00  Osk - Track 0");
        assert_eq!(lines[9], "10.  55:30  Osk - Track 9");
        assert_eq!(
            tracklist(&time_set(&rows[..2]), false),
            "0:00  Osk - Track 0\n6:10  Osk - Track 1"
        );
    }

    fn tempo(from: f64, to: f64) -> Option<Jump> {
        tempo_jump(from, to).map(|t| t.jump)
    }

    #[test]
    fn tempo_jumps_as_the_user_put_them() {
        assert_eq!(tempo(172.0, 174.0), Some(Jump::Smooth));
        assert_eq!(tempo(165.0, 175.0), Some(Jump::Stretch));
        assert_eq!(tempo(135.0, 175.0), Some(Jump::Clash));
        // relative: the same 2 BPM is smooth at 128, a stretch at 70
        assert_eq!(tempo(128.0, 126.0), Some(Jump::Smooth));
        assert_eq!(tempo(70.0, 72.0), Some(Jump::Stretch));
        assert_eq!(tempo(0.0, 128.0), None);
        assert_eq!(tempo(128.0, 0.0), None);
    }

    #[test]
    fn half_and_double_time_count_as_the_same_tempo() {
        let into_double = tempo_jump(87.0, 174.0).unwrap();
        assert_eq!(
            (into_double.jump, into_double.step, into_double.ratio),
            (Jump::Smooth, 0.0, 0.5)
        );
        let into_half = tempo_jump(174.0, 86.0).unwrap();
        assert_eq!(
            (into_half.jump, into_half.step, into_half.ratio),
            (Jump::Smooth, -2.0, 2.0)
        );
        assert_eq!(tempo_jump(128.0, 130.0).unwrap().step, 2.0);
    }

    #[test]
    fn key_jumps_follow_the_camelot_wheel() {
        let k = |text| Key::parse(text).unwrap();
        assert_eq!(key_jump(k("8A"), k("8A")), Jump::Smooth);
        assert_eq!(key_jump(k("8A"), k("9A")), Jump::Smooth);
        assert_eq!(key_jump(k("12A"), k("1A")), Jump::Smooth); // the wheel wraps
        assert_eq!(key_jump(k("8A"), k("8B")), Jump::Smooth);
        assert_eq!(key_jump(k("8A"), k("10A")), Jump::Stretch);
        assert_eq!(key_jump(k("8A"), k("9B")), Jump::Stretch);
        assert_eq!(key_jump(k("8A"), k("3A")), Jump::Clash);
        assert_eq!(key_jump(k("8A"), k("10B")), Jump::Clash);
    }

    #[test]
    fn a_rows_jump_is_worded_for_its_hover_text() {
        let with = |bpm, key: &str| Track {
            bpm,
            key: Key::parse(key),
            ..Track::default()
        };
        let camelot = |from: Track, to: Track| jump_why(&from, &to, Notation::Camelot);
        assert_eq!(
            camelot(with(145.0, "Cm"), with(172.0, "5A")),
            "145 → 172 BPM, +18.6 % · 5A → 5A, same key"
        );
        assert_eq!(
            camelot(with(87.0, ""), with(174.0, "8A")),
            "87 → 174 BPM, double time, +0.0 %"
        );
        assert_eq!(camelot(with(0.0, "8A"), with(124.0, "3B")), "8A → 3B, clashes");
        assert_eq!(camelot(with(0.0, ""), with(124.0, "")), "");
        assert_eq!(
            jump_why(&with(0.0, "8A"), &with(124.0, "3B"), Notation::Musical),
            "Am → Db, clashes"
        );
    }
}
