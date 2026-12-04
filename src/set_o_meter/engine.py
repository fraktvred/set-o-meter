"""How long a playlist plays as a mixed set. Pure functions over reader tracks; all times in seconds.

Ported from the original set_length.py CLI (the overlap maths, the ----- set end, the target estimate, the tracklist)
and from the agreed UI design (the 30 s fallback fades and the timing-note wording), which wins where they differ.
"""

import math
from dataclasses import dataclass, replace
from typing import Literal

from .readers.base import Track

BEATS_PER_BAR = 4
# Libraries store the length in whole seconds (rekordbox Length, XML TotalTime), so a cue in the file's last second can
# sit past it; without this slack such tracks were flagged as out of order.
LENGTH_SLACK = 1.0

CueMode = Literal["fade", "startEnd", "none"]
TempoMode = Literal["original", "fixed", "shift"]

# Timing notes. Code tests a note's kind, never its wording: the wording is free to change. The short label is the
# fold-out's one line per track; the full wording (`Timed.why`) is the row's hover text.
Note = Literal["noCues", "noEnd", "outOfOrder", "loop", "noLength", "noBpm", "secondEnd"]
SHORT_NOTE: dict[Note, str] = {
    "noCues": "no cues",
    "noEnd": "no end cue",
    "outOfOrder": "cues out of order",
    "loop": "has a loop",
    "noLength": "no length",
    "noBpm": "no BPM",
    "secondEnd": "ignored",
}
SECOND_END = "Second set end marker, ignored: the first one wins"  # a playlist note, not a track's: see Entries


@dataclass(frozen=True)
class Settings:
    mode: CueMode = "fade"
    # Cue names for fade in starts, fade in done, fade out starts, fade out done. Start-and-end mode uses the first
    # and last as track start and track end.
    cue_map: tuple[str, str, str, str] = ("Hot cue A", "Hot cue B", "Hot cue C", "Hot cue D")
    fade_bars: float = 16  # start-and-end mode: every fade lasts this long
    overlap_bars: float = 32  # no-cues mode: every transition overlaps this long
    fallback_fade: float = 30.0  # seconds, for tracks without usable cues in any mode; capped at half the track
    tempo: TempoMode = "original"
    fixed_bpm: float = 128.0
    shift_percent: float = 3.0


@dataclass(frozen=True)
class Timed:
    """A track resolved to its four fade times, already scaled to the played tempo."""

    track: Track
    a: float
    b: float
    c: float
    d: float
    why: str = ""  # the timing note's wording; empty when the cues were used as they are
    note: Note | None = None  # the timing note's kind


@dataclass(frozen=True)
class Row:
    timed: Timed
    start: float  # set-relative
    end: float  # set-relative, after the outgoing overlap
    playable: float
    overlap: float  # with the next track in the set


@dataclass(frozen=True)
class SetTiming:
    rows: list[Row]
    total: float
    upper_bound: float  # no overlaps at all

    @property
    def per_track(self) -> float:
        return self.total / len(self.rows) if self.rows else 0.0


@dataclass(frozen=True)
class Estimate:
    need: int | None  # tracks for the target; None when the set has no playable time
    crosses_at: float | None  # set-relative end of the track that reaches the target, when the set already does
    more: int  # tracks still to add when it doesn't (the dashed blocks in the bar)

    @property
    def approximate(self) -> bool:
        return self.crosses_at is None


@dataclass(frozen=True)
class Entries:
    """A playlist split at its set end. `-----` tracks are markers, never rows."""

    tracks: list[Track]
    default_cut: int  # tracks before the first -----, else all of them
    ignored_markers: list[int]  # for each later -----, the number of tracks before it


def fmt(seconds: float) -> str:
    total = math.floor(seconds + 0.5)  # rounds half up like the UI's Math.round; Python's round() goes to even
    h, rem = divmod(total, 3600)
    m, s = divmod(rem, 60)
    return f"{h}:{m:02d}:{s:02d}" if h else f"{m}:{s:02d}"


def is_set_end(title: str) -> bool:
    stripped = (title or "").strip()
    return bool(stripped) and set(stripped) <= set("-–—")


def split_entries(tracks: list[Track]) -> Entries:
    rows: list[Track] = []
    markers: list[int] = []
    for t in tracks:
        if is_set_end(t.title):
            markers.append(len(rows))
        else:
            rows.append(t)
    return Entries(rows, markers[0] if markers else len(rows), markers[1:])


def tempo_scale(track: Track, s: Settings) -> float:
    """Factor every time in the track is multiplied by at the played tempo."""
    if s.tempo == "fixed" and track.bpm > 0 and s.fixed_bpm > 0:
        return track.bpm / s.fixed_bpm
    if s.tempo == "shift" and s.shift_percent > -100:
        return 1 / (1 + s.shift_percent / 100)
    return 1.0  # shortcut: a track without BPM plays at its own length under fixed BPM; flag it if users trip on it


def _bars(bars: float, track: Track) -> float | None:
    return bars * BEATS_PER_BAR * 60 / track.bpm if track.bpm > 0 else None


def _whole_span(a: float, d: float, fade: float) -> tuple[float, float]:
    """B and C for fades of `fade` seconds inside A–D, each at most half of it."""
    fade = min(fade, (d - a) / 2)
    return a + fade, d - fade


# The wording of the notes that take no value; "noCues" and "loop" name one, so they are worded where they arise.
WHY: dict[Note, str] = {
    "noEnd": "to the track end",
    "outOfOrder": "cues out of order, used start and end",
    "noLength": "no length, counts as 0:00",
    "noBpm": "no BPM, used the fallback fades",
}


def _whole(track: Track, fade: float, why: str = "", note: Note | None = None) -> Timed:
    return Timed(track, 0.0, *_whole_span(0.0, track.length, fade), track.length, why, note)


def _fallback(track: Track, s: Settings, note: Note) -> Timed:
    why = f"whole track, {s.fallback_fade:g} s fades" if note == "noCues" else WHY[note]
    return _whole(track, s.fallback_fade, why, note)


def _resolve_fade(track: Track, s: Settings) -> Timed:
    cues = [track.cue(name) for name in s.cue_map]
    if not any(cues):
        return _fallback(track, s, "noCues")
    ka, kb, kc, kd = (c.at if c else None for c in cues)
    a = ka if ka is not None else 0.0
    d = kd if kd is not None else track.length
    b = kb if kb is not None else a
    c = kc if kc is not None else d
    if not (a <= b <= c <= d <= track.length + LENGTH_SLACK):
        return _fallback(track, s, "outOfOrder")
    if kd is None:
        return Timed(track, a, b, c, d, WHY["noEnd"], "noEnd")
    if cues[2] and cues[2].loop:
        return Timed(track, a, b, c, d, f"loop on {cues[2].name}, may play longer", "loop")
    return Timed(track, a, b, c, d)


def _resolve_start_end(track: Track, s: Settings) -> Timed:
    start, end = track.cue(s.cue_map[0]), track.cue(s.cue_map[3])
    if not start and not end:
        return _fallback(track, s, "noCues")
    a = start.at if start else 0.0
    d = end.at if end else track.length
    if not (a < d <= track.length + LENGTH_SLACK):
        return _fallback(track, s, "outOfOrder")
    fade = _bars(s.fade_bars, track)
    if fade is None:
        return Timed(track, a, *_whole_span(a, d, s.fallback_fade), d, WHY["noBpm"], "noBpm")
    if not end:
        return Timed(track, a, *_whole_span(a, d, fade), d, WHY["noEnd"], "noEnd")
    return Timed(track, a, *_whole_span(a, d, fade), d)


def _resolve_none(track: Track, s: Settings) -> Timed:
    overlap = _bars(s.overlap_bars, track)
    if overlap is None:
        return _fallback(track, s, "noBpm")
    return _whole(track, overlap)


def resolve(track: Track, s: Settings) -> Timed:
    if not track.length:
        return Timed(track, 0.0, 0.0, 0.0, 0.0, WHY["noLength"], "noLength")
    timed = {"fade": _resolve_fade, "startEnd": _resolve_start_end, "none": _resolve_none}[s.mode](track, s)
    k = tempo_scale(track, s)
    return replace(timed, a=timed.a * k, b=timed.b * k, c=timed.c * k, d=timed.d * k)


def time_set(timed: list[Timed]) -> SetTiming:
    """Overlap per transition = min(fade out of this track, fade in of the next); the last track has none."""
    rows: list[Row] = []
    elapsed = upper = 0.0
    for i, t in enumerate(timed):
        playable = max(t.d - t.a, 0.0)
        upper += playable
        nxt = timed[i + 1] if i + 1 < len(timed) else None
        overlap = max(min(t.d - t.c, nxt.b - nxt.a), 0.0) if nxt else 0.0
        start = elapsed
        elapsed += playable - overlap
        rows.append(Row(t, start, elapsed, playable, overlap))
    return SetTiming(rows, elapsed, upper)


def estimate(timing: SetTiming, target_minutes: float) -> Estimate:
    """Tracks it takes to fill the target: the crossing track if the set gets there, else extrapolated."""
    target = target_minutes * 60
    if target <= 0:
        return Estimate(0, 0.0, 0)
    for i, row in enumerate(timing.rows):
        if row.end >= target:
            return Estimate(i + 1, row.end, 0)
    if timing.per_track <= 0:
        return Estimate(None, None, 0)
    need = math.ceil(target / timing.per_track)
    return Estimate(need, None, need - len(timing.rows))


def time_playlist(tracks: list[Track], s: Settings, cut: int | None = None) -> tuple[Entries, list[Timed], SetTiming]:
    """The whole calculation for one playlist. `cut` is how many tracks the set holds; None means the ----- default."""
    entries = split_entries(tracks)
    n = entries.default_cut if cut is None else max(0, min(cut, len(entries.tracks)))
    timed = [resolve(t, s) for t in entries.tracks]
    return entries, timed, time_set(timed[:n])


def format_artist(name: str) -> str:
    """Render a multi-artist tag, dropping repeats of the same artist.

    Semicolons always separate artists. Commas usually do too, but can also sit inside a single name
    ("Earth, Wind & Fire"), so comma-joined groups keep their comma and are only deduped, never re-joined with "&".
    """
    seen: set[str] = set()
    groups = []
    for group in (name or "").split(";"):
        parts = []
        for part in group.split(","):
            part = part.strip()
            key = part.casefold()
            if part and key not in seen:
                seen.add(key)
                parts.append(part)
        if parts:
            groups.append(", ".join(parts))
    return " & ".join(groups) or (name or "").strip()


def display_name(track: Track) -> str:
    artist = format_artist(track.artist)
    return f"{artist} - {track.title}" if artist else track.title


def tracklist(timing: SetTiming, numbered: bool = False) -> str:
    """Pasteable tracklist: set-relative start time, then artist - title."""
    num_width = len(f"{len(timing.rows)}.")
    time_width = max((len(fmt(r.start)) for r in timing.rows), default=0)
    lines = []
    for i, row in enumerate(timing.rows, 1):
        prefix = f"{f'{i}.':<{num_width}}  " if numbered else ""
        lines.append(f"{prefix}{fmt(row.start):>{time_width}}  {display_name(row.timed.track)}")
    return "\n".join(lines)
