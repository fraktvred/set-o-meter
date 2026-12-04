"""Opt-in smoke test against the rekordbox library on this computer: SET_O_METER_REAL_LIBRARY=1 uv run pytest -s

Skipped by default and in CI. It checks invariants only and prints aggregate figures, never track or playlist names,
so its output is safe to paste. The library itself never enters the repo.
"""

import os

import pytest

from set_o_meter.engine import Settings, estimate, time_playlist, tracklist

pytestmark = pytest.mark.skipif(not os.environ.get("SET_O_METER_REAL_LIBRARY"), reason="opt-in: reads a real library")


def test_every_playlist_times_without_errors():
    from set_o_meter.readers.rekordbox import RekordboxReader

    reader = RekordboxReader()
    playlists = reader.playlists()
    assert playlists
    tracks_read = notes = 0
    for p in playlists:
        tracks = reader.tracks(p.id)
        assert len(tracks) == p.count
        entries, timed, timing = time_playlist(tracks, Settings())
        tracks_read += len(tracks)
        notes += sum(1 for t in timed[: entries.default_cut] if t.why)
        assert timing.total <= timing.upper_bound + 1e-6
        assert all(0 <= t.a <= t.b <= t.c <= t.d for t in timed)
        assert len(tracklist(timing).splitlines()) == len(timing.rows)
        estimate(timing, 60)
    print(f"\n{len(playlists)} playlists, {tracks_read} entries, {notes} timing notes inside the sets")
