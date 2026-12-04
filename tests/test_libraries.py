"""The kinds of library Setup lists. Nothing here opens a real library: every path is a missing file."""

from pathlib import Path

import pytest
from webview.util import parse_file_type

from set_o_meter import libraries
from set_o_meter.readers.base import Kind, LibraryMissing


@pytest.mark.parametrize("kind", libraries.SETUP, ids=lambda k: k.id)
def test_every_kind_answers_for_itself(kind, tmp_path):
    missing = str(tmp_path / "library.file")
    with pytest.raises(LibraryMissing):
        kind.open(missing)
    if kind.ready:
        # A kind that reads a library must also name the files to watch, or the window never notices a change.
        assert kind.files(missing)
        assert kind.file_filter != Kind.file_filter
        parse_file_type(kind.file_filter)  # the file dialog refuses any other shape: "Name (*.ext)"
    else:
        assert kind.files(missing) == []


def test_setup_lists_every_kind_but_the_demo_and_shows_a_picked_file():
    rows = libraries.available({"id": "rekordboxXml", "path": "/invented/rekordbox.xml"})
    assert [r["id"] for r in rows] == [k.id for k in libraries.SETUP]
    xml = next(r for r in rows if r["id"] == "rekordboxXml")
    # The path comes back in the OS's own form: backslashes on Windows.
    assert (xml["found"], xml["picked"], xml["path"]) == (True, True, str(Path("/invented/rekordbox.xml")))


def test_an_unknown_library_opens_nothing():
    with pytest.raises(LibraryMissing):
        libraries.kind("fromTheFuture").open(None)
