"""The Traktor reader on an invented collection.nml, written the way Traktor Pro 4 writes one."""

import os
import time

from set_o_meter.readers.traktor import TraktorReader, find_collection

COLLECTION = """<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="20"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor Pro 4"></HEAD>
<COLLECTION ENTRIES="3">
<ENTRY TITLE="Nebelbank" ARTIST="Kalt &amp; Weit">
  <LOCATION DIR="/:Users/:dj/:Music/:" FILE="nebelbank.mp3" VOLUME="Macintosh HD" VOLUMEID="Macintosh HD"></LOCATION>
  <INFO PLAYTIME="401" PLAYTIME_FLOAT="400.5"></INFO>
  <TEMPO BPM="124.000000" BPM_QUALITY="100.000000"></TEMPO>
  <CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="25.0" LEN="0.0" REPEATS="-1" HOTCUE="0"></CUE_V2>
  <CUE_V2 NAME="In" DISPL_ORDER="0" TYPE="0" START="4000.0" LEN="0.0" REPEATS="-1" HOTCUE="0"></CUE_V2>
  <CUE_V2 NAME="Mix in" DISPL_ORDER="0" TYPE="1" START="8000.0" LEN="0.0" REPEATS="-1" HOTCUE="1"></CUE_V2>
  <CUE_V2 NAME="Roll" DISPL_ORDER="0" TYPE="5" START="365000.0" LEN="8000.0" REPEATS="-1" HOTCUE="2"></CUE_V2>
  <CUE_V2 NAME="Mix out" DISPL_ORDER="0" TYPE="2" START="390000.0" LEN="0.0" REPEATS="-1" HOTCUE="-1"></CUE_V2>
</ENTRY>
<ENTRY TITLE="-----" ARTIST="">
  <LOCATION DIR="/:Users/:dj/:Music/:" FILE="end.mp3" VOLUME="Macintosh HD"></LOCATION>
</ENTRY>
<ENTRY TITLE="Glass Room" ARTIST="Mira Sol">
  <LOCATION DIR="/:Users/:dj/:Music/:" FILE="glass.m4a" VOLUME="Macintosh HD"></LOCATION>
  <INFO PLAYTIME="386"></INFO>
</ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="3">
  <NODE TYPE="FOLDER" NAME="Sets"><SUBNODES COUNT="1">
    <NODE TYPE="PLAYLIST" NAME="Hall, Dec 12"><PLAYLIST ENTRIES="4" TYPE="LIST" UUID="a1">
      <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:glass.m4a"></PRIMARYKEY></ENTRY>
      <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:end.mp3"></PRIMARYKEY></ENTRY>
      <ENTRY><PRIMARYKEY TYPE="STEM" KEY="Macintosh HD/:Users/:dj/:Music/:nebelbank.mp3"></PRIMARYKEY></ENTRY>
      <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:Music/:gone.mp3"></PRIMARYKEY></ENTRY>
    </PLAYLIST></NODE>
  </SUBNODES></NODE>
  <NODE TYPE="SMARTLIST" NAME="Techno"><SMARTLIST UUID="s1">
    <SEARCH_EXPRESSION VERSION="1" QUERY="$GENRE % &quot;Techno&quot;"></SEARCH_EXPRESSION>
  </SMARTLIST></NODE>
  <NODE TYPE="PLAYLIST" NAME="Warmup"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="b2"></PLAYLIST></NODE>
</SUBNODES></NODE></PLAYLISTS>
</NML>
"""


def reader(tmp_path):
    path = tmp_path / "collection.nml"
    path.write_text(COLLECTION, encoding="utf-8")
    return TraktorReader(path)


def test_lists_playlists_but_not_smart_playlists(tmp_path):
    r = reader(tmp_path)
    assert r.software == "Traktor Pro 4"
    assert [(p.id, p.path, p.count, p.order) for p in r.playlists()] == [
        ("a1", ("Sets", "Hall, Dec 12"), 4, 0),
        ("b2", ("Warmup",), 0, 1),
    ]


def test_reads_tracks_in_playlist_order_and_skips_missing_ones(tmp_path):
    r = reader(tmp_path)
    tracks = r.tracks("a1")
    assert [t.title for t in tracks] == ["Glass Room", "-----", "Nebelbank"]
    assert tracks[0].id == "Macintosh HD/:Users/:dj/:Music/:glass.m4a"


def test_reads_hot_cues_and_fade_markers_in_seconds(tmp_path):
    track = reader(tmp_path).tracks("a1")[2]
    assert (track.artist, track.length, track.bpm) == ("Kalt & Weit", 400.5, 124)
    assert [(c.name, c.at, c.loop) for c in track.cues] == [
        ("Hot cue 1", 4, False),  # the real cue wins hot cue 1 over the AutoGrid marker on it
        ("Fade In", 8, False),  # a cue that is a Fade In marker and hot cue 2 answers to both names
        ("Hot cue 2", 8, False),
        ("Hot cue 3", 365, True),
        ("Fade Out", 390, False),  # on no hot cue button, but still a Fade Out marker
    ]


def test_finds_the_collection_of_the_traktor_used_last(tmp_path):
    folder = tmp_path / "Native Instruments"
    for version, age in (("Traktor 3.11.1", 100), ("Traktor 4.0.2", 0), ("Traktor Kontrol S2", 50)):
        (folder / version).mkdir(parents=True)
        nml = folder / version / "collection.nml"
        nml.write_text("<NML/>")
        os.utime(nml, (time.time() - age, time.time() - age))
    assert find_collection(tmp_path) == folder / "Traktor 4.0.2" / "collection.nml"
    assert find_collection(tmp_path / "nowhere") is None
