"""The calculation engine on invented tracks. Every name and number here is made up."""

from typing import get_args

import pytest

from set_o_meter.engine import (
    SHORT_NOTE,
    Note,
    Settings,
    estimate,
    fmt,
    format_artist,
    resolve,
    split_entries,
    time_playlist,
    time_set,
    tracklist,
)
from set_o_meter.readers.base import Cue, Track

FADE = Settings()


def cued(title: str, length: float, a=None, b=None, c=None, d=None, *, artist="Osk", bpm=120.0, loop_c=False):
    cues = [
        Cue(f"Hot cue {letter}", at, loop_c and letter == "C")
        for letter, at in zip("ABCD", (a, b, c, d), strict=True)
        if at is not None
    ]
    return Track(title, artist, length, bpm, tuple(cues))


def test_overlap_is_the_shorter_of_fade_out_and_next_fade_in():
    one = cued("Nebelbank", 400, 0, 30, 360, 400)  # fade out 40 s
    two = cued("Glass Room", 380, 10, 30, 350, 380)  # fade in 20 s
    timing = time_set([resolve(one, FADE), resolve(two, FADE)])
    assert [r.overlap for r in timing.rows] == [20, 0]
    assert timing.total == 400 - 20 + 370
    assert timing.upper_bound == 400 + 370
    assert timing.rows[1].start == 380


def test_fully_cued_track_has_no_note():
    assert resolve(cued("Nebelbank", 400, 4, 36, 365, 397), FADE).why == ""


def test_no_cues_falls_back_to_whole_track_with_30s_fades():
    t = resolve(Track("Moth Light", "Tessel", 344), FADE)
    assert (t.a, t.b, t.c, t.d) == (0, 30, 314, 344)
    assert t.why == "whole track, 30 s fades"


def test_fallback_fade_is_capped_at_half_a_short_track():
    t = resolve(Track("Sting", "Tessel", 40), FADE)
    assert (t.b, t.c) == (20, 20)


def test_cues_out_of_order_fall_back():
    t = resolve(cued("Underpass", 422, 8, 40, 300, 250), FADE)
    assert (t.a, t.d) == (0, 422)
    assert t.why == "cues out of order, used start and end"


def test_cue_past_the_track_end_counts_as_out_of_order():
    assert resolve(cued("Underpass", 300, 0, 30, 280, 310), FADE).why.startswith("cues out of order")


def test_cue_in_the_last_second_is_fine_though_lengths_are_whole_seconds():
    t = resolve(cued("Underpass", 300, 0, 30, 280, 300.6), FADE)
    assert (t.d, t.why) == (300.6, "")
    assert resolve(cued("Underpass", 300, a=2, d=300.6), Settings(mode="startEnd")).why == ""


def test_missing_d_plays_to_the_track_end():
    t = resolve(cued("Ferngas", 410, 0, 32, 372), FADE)
    assert t.d == 410
    assert t.why == "to the track end"


def test_missing_b_and_c_mean_no_fade_on_that_side():
    t = resolve(cued("Pulse Garden", 359, a=10, d=350), FADE)
    assert (t.b, t.c) == (10, 350)


def test_loop_on_the_fade_out_cue_is_noted():
    assert (
        resolve(cued("Low Orbit", 377, 6, 38, 341, 373, loop_c=True), FADE).why == "loop on Hot cue C, may play longer"
    )


def test_track_without_length_counts_as_zero():
    t = resolve(Track("Iron Tide (stream)", "Bruch", 0), FADE)
    assert (t.a, t.d, t.why) == (0, 0, "no length, counts as 0:00")


def test_cue_mapping_follows_the_settings():
    s = Settings(cue_map=("Hot cue E", "Hot cue F", "Hot cue G", "Hot cue H"))
    cues = tuple(Cue(f"Hot cue {x}", t) for x, t in zip("EFGH", (2, 30, 350, 380), strict=True))
    track = Track("Spool", "Lumen Archiv", 388, 120, cues)
    assert resolve(track, s).why == ""
    assert resolve(track, FADE).why == "whole track, 30 s fades"  # A–D absent counts as no cues


def test_start_and_end_mode_uses_one_fade_length_in_bars():
    s = Settings(mode="startEnd", fade_bars=16)  # 16 bars at 120 BPM = 32 s
    t = resolve(cued("Night Bus", 400, a=4, d=396), s)
    assert (t.a, t.b, t.c, t.d, t.why) == (4, 36, 364, 396, "")


def test_start_and_end_mode_without_end_cue_plays_to_the_end():
    t = resolve(cued("Night Bus", 400, a=4), Settings(mode="startEnd"))
    assert (t.d, t.why) == (400, "to the track end")


def test_no_cues_mode_overlaps_every_transition_by_the_set_length():
    s = Settings(mode="none", overlap_bars=32)  # 32 bars at 120 BPM = 64 s
    one, two = (resolve(cued(n, 300, 10, 20, 280, 290), s) for n in ("Spare Room", "Exit Song"))
    assert (one.a, one.d, one.why) == (0, 300, "")
    assert time_set([one, two]).rows[0].overlap == 64


def test_bar_lengths_need_a_bpm():
    t = resolve(Track("Coda", "Bruch", 318, 0), Settings(mode="none"))
    assert (t.b, t.why) == (30, "no BPM, used the fallback fades")


def test_every_timing_note_carries_its_kind_and_every_kind_has_a_label():
    # The page and app.py act on the kind, never the wording: a note without its kind would lose its label.
    cases = {
        "noCues": (Track("Moth Light", "Tessel", 344), FADE),
        "noEnd": (cued("Ferngas", 410, 0, 32, 372), FADE),
        "outOfOrder": (cued("Underpass", 422, 8, 40, 300, 250), FADE),
        "loop": (cued("Low Orbit", 377, 6, 38, 341, 373, loop_c=True), FADE),
        "noLength": (Track("Iron Tide (stream)", "Bruch", 0), FADE),
        "noBpm": (Track("Coda", "Bruch", 318, 0), Settings(mode="none")),
    }
    for kind, (track, s) in cases.items():
        t = resolve(track, s)
        assert (t.note, bool(t.why)) == (kind, True), kind
    assert resolve(cued("Nebelbank", 400, 4, 36, 365, 397), FADE).note is None
    assert set(SHORT_NOTE) == set(get_args(Note)) == {*cases, "secondEnd"}


def test_fixed_bpm_scales_every_time():
    s = Settings(tempo="fixed", fixed_bpm=128)
    t = resolve(cued("Rust Choir", 420, 0, 32, 384, 416, bpm=124), s)
    assert t.d == pytest.approx(416 * 124 / 128)
    assert t.b == pytest.approx(32 * 124 / 128)


def test_shift_percent_scales_every_time():
    t = resolve(cued("Rust Choir", 412, 0, 32, 380, 412), Settings(tempo="shift", shift_percent=3))
    assert t.d == pytest.approx(400)


def test_first_dash_track_ends_the_set_and_is_never_a_row():
    tracks = [cued("One", 300), Track("-----"), cued("Two", 300), Track("–––"), cued("Three", 300)]
    entries = split_entries(tracks)
    assert [t.title for t in entries.tracks] == ["One", "Two", "Three"]
    assert entries.default_cut == 1
    assert entries.ignored_markers == [2]


def test_no_dash_track_means_the_whole_playlist():
    assert split_entries([cued("One", 300), cued("Two", 300)]).default_cut == 2


def test_dash_track_first_means_an_empty_set():
    entries, _, timing = time_playlist([Track("-----"), cued("One", 300)], FADE)
    assert entries.default_cut == 0
    assert timing.rows == [] and timing.total == 0 and timing.per_track == 0
    assert estimate(timing, 60).need is None


def test_moved_line_overrides_the_dash_track_and_is_clamped():
    tracks = [cued("One", 300, 0, 30, 270, 300), Track("-----"), cued("Two", 300, 0, 30, 270, 300)]
    assert len(time_playlist(tracks, FADE, cut=2)[2].rows) == 2
    assert len(time_playlist(tracks, FADE, cut=9)[2].rows) == 2


def test_last_track_in_the_set_has_no_outgoing_overlap_even_if_more_follow():
    tracks = [cued("One", 300, 0, 30, 270, 300), cued("Two", 300, 0, 30, 270, 300)]
    assert time_playlist(tracks, FADE, cut=1)[2].total == 300


def test_estimate_reports_the_crossing_track():
    timing = time_set([resolve(cued(f"T{i}", 600, 0, 30, 570, 600), FADE) for i in range(8)])
    est = estimate(timing, 60)  # ends at 570, 1140, 1710, 2280, 2850, 3420, 3990
    assert (est.need, est.crosses_at, est.approximate, est.more) == (7, 3990, False, 0)


def test_estimate_extrapolates_from_the_average_track():
    timing = time_set([resolve(cued(f"T{i}", 600, 0, 30, 570, 600), FADE) for i in range(3)])  # 1740 s, 580 each
    est = estimate(timing, 60)
    assert (est.need, est.more, est.approximate) == (7, 4, True)  # ceil(3600 / 580)


def test_fmt_rounds_half_up_and_shows_hours():
    assert fmt(59.5) == "1:00"
    assert fmt(3600) == "1:00:00"
    assert fmt(4316) == "1:11:56"


def test_format_artist_dedupes_and_keeps_commas_inside_names():
    assert format_artist("Mira Sol; Osk; mira sol") == "Mira Sol & Osk"
    assert format_artist("Wind, Rain & Fire") == "Wind, Rain & Fire"


def test_tracklist_aligns_times_and_numbers():
    rows = [resolve(cued(f"Track {i}", 400, 0, 30, 370, 400, artist="Osk"), FADE) for i in range(10)]
    text = tracklist(time_set(rows), numbered=True)
    lines = text.splitlines()
    assert lines[0] == "1.    0:00  Osk - Track 0"
    assert lines[9] == "10.  55:30  Osk - Track 9"
    assert tracklist(time_set(rows[:2])) == "0:00  Osk - Track 0\n6:10  Osk - Track 1"
