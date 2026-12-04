"""The watcher on a temporary file: a write is reported once it settles, reading and other files are not."""

import threading

from set_o_meter.watch import SETTLE, Watcher


def test_a_write_is_reported_once_and_other_files_are_ignored(tmp_path):
    export = tmp_path / "rekordbox.xml"
    export.write_text("<DJ_PLAYLISTS/>")
    calls = []
    fired = threading.Event()
    watcher = Watcher([export], lambda: (calls.append(1), fired.set()))
    try:
        # macOS replays the folder's last events (the file's creation above) when watching starts: let those pass
        fired.wait(SETTLE + 1)
        calls.clear()
        fired.clear()
        (tmp_path / "other.txt").write_text("not the library")
        export.read_text()
        assert not fired.wait(SETTLE + 1)
        for n in range(3):  # several quick writes settle into one change
            export.write_text(f"<DJ_PLAYLISTS v='{n}'/>")
        assert fired.wait(SETTLE + 3)
        assert calls == [1]
    finally:
        watcher.stop()
