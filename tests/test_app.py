"""The API the window calls, on the invented demo library. Every answer must survive JSON: that is all pywebview's
bridge carries."""

import json

from set_o_meter import libraries
from set_o_meter.app import Api, linux_copy_command
from set_o_meter.readers.base import Cue, Kind, LibraryMissing, LibraryUnreadable, Playlist, Track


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


class FakeLibrary:
    """A library whose one playlist the test edits between reads, as a DJ would in their software."""

    software, cue_names = "rekordbox 7", ("Hot cue A",)

    def __init__(self, titles):
        self.titles = titles
        self.other = 5  # tracks in a second playlist the window doesn't show

    def playlists(self):
        return [Playlist("p", ("Sets", "Invented"), len(self.titles)), Playlist("q", ("Crates",), self.other)]

    def tracks(self, playlist_id):
        cue = (Cue("Hot cue A", 1.0, False),)
        return [
            Track(t.rstrip("*"), "Artist", 300.0, 124.0, cue if t.endswith("*") else (), id=t.rstrip("*"))
            for t in self.titles
        ]

    def close(self):
        pass


def fake(monkeypatch, tmp_path, titles):
    lib = FakeLibrary(titles)
    kind = Kind("fake")
    monkeypatch.setattr(kind, "open", lambda path: lib)
    monkeypatch.setitem(libraries.KINDS, "fake", kind)
    api = Api(store_path=tmp_path / "state.json")
    api.save_settings({"library": {"id": "fake", "path": None}, "setupDone": True})
    return api, lib


def test_settings_survive_a_restart_and_a_broken_file_starts_over(tmp_path):
    path = tmp_path / "state.json"
    Api(store_path=path).save_settings({"target": 90, "mode": "none"})
    assert Api(store_path=path)._settings["target"] == 90
    path.write_text('{"settings": {"target": "ninety", "mode": "fade"}}')
    assert (Api(store_path=path)._settings["target"], Api(store_path=path)._settings["mode"]) == (60, "fade")
    path.write_text("not json")
    assert Api(store_path=path)._settings == Api()._settings


def test_the_line_follows_its_track_and_resets_when_it_is_removed(monkeypatch, tmp_path):
    api, lib = fake(monkeypatch, tmp_path, ["a", "b", "c", "d"])
    assert api.first_read() is True
    api.open_library()
    assert api.first_read() is False
    api.read_playlist("p")
    api.set_line(2)  # after "b"
    lib.titles = ["c", "a", "d", "b"]
    api2 = Api(store_path=tmp_path / "state.json")  # a restart: the line comes from the file
    assert api2.open_library()["lastPlaylist"] == "p"
    assert api2.read_playlist("p")["cut"] == 4
    lib.titles = ["c", "a", "d"]
    view = api2.read_playlist("p")
    assert (view["cut"], view["lineReset"]) == (3, "b")
    assert api2.read_playlist("p")["lineReset"] is None  # said once, then forgotten


def test_a_reload_names_the_changed_and_added_rows(monkeypatch, tmp_path):
    api, lib = fake(monkeypatch, tmp_path, ["a", "b", "c"])
    api.open_library()
    api.read_playlist("p")
    assert api.check()["changed"] is False
    lib.other = 6  # another playlist changed: the list updates, this playlist didn't change
    found = api.check()
    assert (found["changed"], found["playlists"][1]["count"]) == (False, 6)
    lib.titles = ["a", "b*", "c", "x"]
    assert api.check()["changed"] is True
    view = api.read_playlist("p")
    assert (view["changed"], view["added"]) == ([1], [3])
    assert api.check()["changed"] is False


def test_a_library_that_fails_gives_an_error_screen_and_never_a_change(monkeypatch, tmp_path):
    api, lib = fake(monkeypatch, tmp_path, ["a", "b"])
    api.read_playlist("p")
    kind = libraries.KINDS["fake"]
    for error, answer in [
        (LibraryMissing(), {"error": "noLibrary"}),
        (LibraryUnreadable("new key"), {"error": "dbChanged", "detail": "new key"}),
    ]:

        def fail(path, error=error):
            raise error

        monkeypatch.setattr(kind, "open", fail)
        assert api.open_library() == answer
        assert api.read_playlist("p") == answer
        assert api.check() == {"changed": False, "playlists": None}
    monkeypatch.setattr(kind, "open", lambda path: lib)
    monkeypatch.setattr(lib, "playlists", lambda: 1 / 0)  # a read that breaks halfway, e.g. a locked database
    assert api.check() == {"changed": False, "playlists": None}


def test_switching_library_resets_a_cue_map_naming_slots_it_lacks(tmp_path):
    path = tmp_path / "state.json"
    api = Api(store_path=path)
    api.save_settings(
        {"library": {"id": "rekordbox", "path": None}, "cueMap": ["Hot cue A", "Hot cue C", "Hot cue B", "Hot cue H"]}
    )
    assert api._settings["cueMap"] == ["Hot cue A", "Hot cue C", "Hot cue B", "Hot cue H"]  # the user's own map stays
    api.save_settings({"library": {"id": "mixxx", "path": None}})
    assert api._settings["cueMap"] == ["Intro start", "Intro end", "Outro start", "Outro end"]
    api.save_settings(
        {"library": {"id": "serato", "path": None}, "cueMap": ["Hot cue 1", "Hot cue 2", "Hot cue 7", "Hot cue 8"]}
    )
    api.save_settings({"library": {"id": "engine", "path": None}})  # Engine names its slots as Serato does
    assert api._settings["cueMap"] == ["Hot cue 1", "Hot cue 2", "Hot cue 7", "Hot cue 8"]
    path.write_text(
        '{"settings": {"library": {"id": "traktor"}, "cueMap": ["Hot cue A", "Hot cue B", "Hot cue C", "Hot cue D"]}}'
    )
    assert Api(store_path=path)._settings["cueMap"] == ["Hot cue 1", "Hot cue 2", "Hot cue 3", "Hot cue 4"]


def test_setup_lists_each_librarys_cue_names():
    rows = {r["id"]: r for r in demo().libraries()}
    assert rows["rekordbox"]["cueNames"][:2] == ["Hot cue A", "Hot cue B"]
    assert rows["traktor"]["cueNames"][-2:] == ["Fade In", "Fade Out"]


def test_linux_copies_with_what_is_installed_for_its_display():
    installed = {"xclip", "wl-copy"}.__contains__
    assert linux_copy_command({"WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"}, installed) == ["wl-copy"]
    assert linux_copy_command({"DISPLAY": ":0"}, installed)[0] == "xclip"
    assert linux_copy_command({"DISPLAY": ":0"}, {"xsel"}.__contains__)[0] == "xsel"
    try:
        linux_copy_command({}, installed)
    except RuntimeError:
        return
    raise AssertionError("copying without a display claimed a command")


def test_unknown_settings_are_refused():
    try:
        demo().save_settings({"colour": "red"})
    except ValueError:
        return
    raise AssertionError("an unknown setting was accepted")
