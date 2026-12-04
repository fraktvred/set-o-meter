"""The API the window calls, on the invented demo library. Every answer must survive JSON: that is all pywebview's
bridge carries."""

import json

from set_o_meter.app import Api


def demo() -> Api:
    api = Api(demo=True)
    api._copies = False
    return api


def roundtrip(value):
    return json.loads(json.dumps(value))


def test_every_answer_is_json():
    api = demo()
    roundtrip(api.start())
    lib = roundtrip(api.open_library())
    for p in lib["playlists"]:
        roundtrip(api.read_playlist(p["id"]))
        roundtrip(api.view(1))
    roundtrip(api.save_settings({"target": 90}))
    assert api.copy_tracklist(None) > 0


def test_reading_lands_on_the_dash_track():
    api = demo()
    view = api.read_playlist("1")
    assert (view["defaultCut"], view["cut"], view["count"], view["hasMarker"]) == (12, 12, 24, True)
    assert view["log"][-1] == ["total", "1:11:56"]
    assert all(r["start"] is not None for r in view["rows"])  # every row has a start, so a drag shows times at once
    assert view["rows"][12]["end"] is None


def test_notes_include_the_ignored_second_dash_track():
    api = demo()
    view = api.read_playlist("4")
    shorts = [n["short"] for n in view["notes"]]
    assert shorts == ["cues out of order", "has a loop", "no length", "ignored"]


def test_dash_track_first_gives_an_empty_set():
    view = demo().read_playlist("5")
    assert (view["cut"], view["total"], view["need"]) == (0, 0, None)


def test_a_missing_playlist_reports_gone():
    assert demo().read_playlist("nope") == {"error": "gone"}


def test_unknown_settings_are_refused():
    try:
        demo().save_settings({"colour": "red"})
    except ValueError:
        return
    raise AssertionError("an unknown setting was accepted")
