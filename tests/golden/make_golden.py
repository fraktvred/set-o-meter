"""Writes the Python app's answers on the invented demo library to tests/golden/, for the Rust port to reproduce
(docs/set-o-meter-rust-plan.md, step 0.1). Deleted at the cutover, with the rest of the Python app.

    uv run python tests/golden/make_golden.py

api.json: transcripts. Each replays on a fresh `Api`: optionally a starting state.json, then calls in order, each with
its answer. Answers that depend on the machine are trimmed (the OS, whether a program was found here, its path), and
`open_library`'s measured `seconds` is left out. `copy_tracklist` also records the text it would have copied.
engine.json: the engine's formatting on invented inputs the demo never reaches (half-second rounding, ß, final sigma,
fallback fades with many digits, the playlist sort key).
state-1.1.0.json: a state file as 1.1.0 writes it, for the Rust store to load unchanged.
"""

import json
import tempfile
from pathlib import Path

from set_o_meter import app, engine
from set_o_meter.app import Api
from set_o_meter.readers.base import Cue, Track

HERE = Path(__file__).parent
STABLE_LIBRARY_KEYS = ("id", "name", "sub", "ready", "picked", "cueNames")


def trim(method: str, answer):
    if method == "libraries":
        return [{k: row[k] for k in STABLE_LIBRARY_KEYS} for row in answer]
    if method == "start":
        return {"settings": answer["settings"], "libraries": trim("libraries", answer["libraries"])}
    if method == "open_library" and isinstance(answer, dict):
        return {k: v for k, v in answer.items() if k != "seconds"}
    return answer


class Recorder:
    def __init__(self, api: Api):
        self.api = api
        self.steps = []
        self.copied: list[str] = []

    def __call__(self, method: str, *args):
        answer = getattr(self.api, method)(*args)
        # Copied now: save_settings and start answer the live settings dict, which later calls change.
        step = {"method": method, "args": list(args), "answer": json.loads(json.dumps(trim(method, answer)))}
        if method == "copy_tracklist":
            step["copied"] = self.copied.pop()
        self.steps.append(step)
        return answer


def demo_transcript(name: str, steps) -> dict:
    api = Api(demo=True)
    rec = Recorder(api)
    app.copy_to_clipboard = rec.copied.append  # recorded, never the real clipboard
    steps(rec)
    return {"name": name, "demo": True, "steps": rec.steps}


def store_transcript(name: str, state: dict | None, steps) -> tuple[dict, dict]:
    """On a state file, as the real app runs: returns the transcript and the state file it left."""
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "state.json"
        if state is not None:
            path.write_text(json.dumps(state), encoding="utf-8")
        rec = Recorder(Api(store_path=path))
        app.copy_to_clipboard = rec.copied.append
        steps(rec)
        left = path.read_text(encoding="utf-8") if path.exists() else ""  # byte for byte as 1.1.0 writes it
    return {"name": name, "demo": False, "state": state, "steps": rec.steps}, left


MODES = [
    {"mode": "fade"},
    {"mode": "startEnd", "fadeBars": 16},
    {"mode": "startEnd", "fadeBars": 7.5},
    {"mode": "none", "overlapBars": 32},
    {"mode": "none", "overlapBars": 12},
]
TEMPOS = [
    {"tempo": "original"},
    {"tempo": "fixed", "fixedBpm": 128},
    {"tempo": "fixed", "fixedBpm": 119.5},
    {"tempo": "shift", "shiftPercent": 3},
    {"tempo": "shift", "shiftPercent": -6.5},
]
CUTS = [None, 1, 3, 12, 13, 24, 40]


def every_playlist(rec: Recorder) -> None:
    rec("start")
    rec("libraries")
    rec("first_read")
    lib = rec("open_library")
    for p in lib["playlists"]:
        rec("read_playlist", p["id"])
        rec("check")
        for cut in CUTS:
            rec("view", cut)
        rec("copy_tracklist", None)
    rec("read_playlist", "nope")  # gone
    rec("check")


def every_mode(rec: Recorder) -> None:
    rec("open_library")
    for mode in MODES:
        for tempo in TEMPOS:
            rec("save_settings", {**mode, **tempo})
            for pid in ("1", "4"):
                rec("read_playlist", pid)
                for cut in (None, 5, 18):
                    rec("view", cut)


def settings_and_targets(rec: Recorder) -> None:
    rec("open_library")
    rec("read_playlist", "1")
    for fade in (12.5, 0, 0.1, 12.3456789, 1234567, 1e-5):  # the fallback note's wording, Python's {:g}
        rec("save_settings", {"fallbackFade": fade})
        rec("view", None)
    rec("save_settings", {"fallbackFade": 30})
    for target in (30, 45, 60, 71.5, 90, 120, 600, 0, -5):
        rec("save_settings", {"target": target})
        for pid in ("1", "3", "5"):
            rec("read_playlist", pid)
            rec("view", 4)
    for numbered in (False, True):
        rec("save_settings", {"numbered": numbered})
        for pid in ("1", "4", "6"):
            rec("read_playlist", pid)
            rec("copy_tracklist", None)
            rec("copy_tracklist", 3)
            rec("copy_tracklist", 24)
    rec("save_settings", {"cueMap": ["Hot cue E", "Hot cue F", "Hot cue G", "Hot cue H"]})
    rec("read_playlist", "1")
    rec("save_settings", {"cueMap": ["Hot cue A", "Hot cue Z", "Hot cue C", "Hot cue D"]})  # not the demo's: reset
    rec("save_settings", {"onTop": True, "startupSequence": False, "playlistSort": "name"})


def moving_the_line(rec: Recorder) -> None:
    rec("first_read")
    rec("open_library")
    rec("first_read")
    rec("read_playlist", "1")
    rec("set_line", 5)
    rec("read_playlist", "1")
    rec("set_line", 12)  # the ----- default: forgotten
    rec("read_playlist", "1")
    rec("set_line", 20)
    rec("read_playlist", "6")  # a playlist where the same tracks sit elsewhere
    rec("set_line", 3)
    rec("read_playlist", "1")
    rec("set_line", None)
    rec("read_playlist", "1")
    rec("set_line", 0)  # out of range: forgotten
    rec("set_line", 99)
    rec("read_playlist", "5")
    rec("set_line", 1)
    rec("read_playlist", "5")
    rec("read_playlist", "4")
    rec("set_line", 7)
    rec("open_library")  # lastPlaylist is "4" now


LIBRARY = {"id": "demo", "path": None}


def line_reset_state() -> dict:
    """A saved line after a track that is not in the playlist (any more): the read says so once, then forgets it."""
    key = f"{LIBRARY['id']}:"
    return {
        "settings": {"library": LIBRARY, "setupDone": True},
        "libraries": {key: {"lastPlaylist": "1", "lines": {"1": {"id": "Gone/Track", "nth": 1, "name": "Driftwerk"},
                                                            "2": {"id": "Osk/Exit Song", "nth": 2, "name": "x"},
                                                            "3": {"id": "Osk/Low Orbit", "nth": 1, "name": "Low Orbit"},
                                                            "4": "not a line"}}},
    }  # fmt: skip


def line_reset(rec: Recorder) -> None:
    rec("first_read")
    rec("open_library")
    for pid in ("1", "1", "2", "2", "3", "4"):
        rec("read_playlist", pid)


def bad_settings(rec: Recorder) -> None:
    rec("start")


BAD_STATE = {
    "settings": {"target": "ninety", "mode": "loud", "cueMap": ["a", "b"], "numbered": 1, "fadeBars": True,
                 "library": {"id": 7}, "fixedBpm": 140, "colour": "red"},
    "libraries": [],
}  # fmt: skip


def engine_cases() -> dict:
    def g(fade: float) -> str:
        return engine._fallback(Track("x", "", 344.0), engine.Settings(fallback_fade=fade), "noCues").why

    rows = [engine.resolve(Track(f"Track {i}", "Osk", 400.0, 120.0, ()), engine.Settings()) for i in range(12)]
    artists = ["Mira Sol; Osk; mira sol", "Wind, Rain & Fire", "Straße; STRASSE", "ΟΔΟΣ, οδος", "ǅemal; ǆemal",
               " ; , ", "", "A,B;b, C ;a", "ﬁre; FIRE", "İpek; i̇pek"]  # fmt: skip
    paths = [("Sets", "Zebra"), ("sets", "apple"), ("Ärger",), ("ΟΔΟΣ",), ("οδος",), ("İst",), ("ist",), ("Sets",)]
    return {
        "fmt": {repr(s): engine.fmt(s) for s in (0, 0.49, 0.5, 1.5, 2.5, 59.5, 59.49, 3599.5, 3600, 4316, 86399.5)},
        "fallbackWhy": {repr(f): g(f) for f in (30.0, 12.5, 0.0, 0.1, 12.3456789, 1234567.0, 1e-5, 999999.5)},
        "formatArtist": {a: engine.format_artist(a) for a in artists},
        "tracklist": {
            "numbered": engine.tracklist(engine.time_set(rows), numbered=True),
            "plain": engine.tracklist(engine.time_set(rows[:3])),
            "empty": engine.tracklist(engine.time_set([])),
        },
        "sortKey": [list(p) for p in sorted(paths, key=lambda p: [part.lower() for part in p])],
        "isSetEnd": {t: engine.is_set_end(t) for t in ("-----", " – — ", "-", "", "  ", "--x", "—")},
        "cue": [Cue("Hot cue A", 1.0).name],
    }


def main() -> None:
    transcripts = [
        demo_transcript("every playlist", every_playlist),
        demo_transcript("every cue mode and tempo", every_mode),
        demo_transcript("settings and targets", settings_and_targets),
    ]
    moved, left = store_transcript("moving the line", {"settings": {"library": LIBRARY, "setupDone": True}},
                                   moving_the_line)  # fmt: skip
    transcripts.append(moved)
    transcripts.append(store_transcript("a saved line whose track is gone", line_reset_state(), line_reset)[0])
    transcripts.append(store_transcript("a hand-edited state file", BAD_STATE, bad_settings)[0])
    transcripts.append(store_transcript("no state file", None, bad_settings)[0])
    with (HERE / "api.json").open("w", encoding="utf-8") as f:
        # One line per call, so a diff names the call that changed.
        f.write("[\n")
        for i, t in enumerate(transcripts):
            head = {k: v for k, v in t.items() if k != "steps"}
            f.write(json.dumps(head, ensure_ascii=False)[:-1] + ', "steps": [\n')
            f.write(",\n".join(json.dumps(s, ensure_ascii=False) for s in t["steps"]))
            f.write("\n]}" + (",\n" if i < len(transcripts) - 1 else "\n"))
        f.write("]\n")
    (HERE / "engine.json").write_text(json.dumps(engine_cases(), ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    (HERE / "state-1.1.0.json").write_text(left, encoding="utf-8")


if __name__ == "__main__":
    main()
