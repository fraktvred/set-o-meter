"""The rekordbox XML reader on an invented export, written the way rekordbox 7 writes one."""

from set_o_meter.readers.rekordbox_xml import RekordboxXmlReader

EXPORT = """<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <PRODUCT Name="rekordbox" Version="7.0.0" Company="AlphaTheta"/>
  <COLLECTION Entries="3">
    <TRACK TrackID="11" Name="Nebelbank" Artist="Kalt &amp; Weit" TotalTime="401" AverageBpm="124.00"
           Location="file://localhost/music/nebelbank.wav">
      <TEMPO Inizio="0.025" Bpm="124.00" Metro="4/4" Battito="1"/>
      <POSITION_MARK Name="" Type="0" Start="12.000" Num="-1"/>
      <POSITION_MARK Name="" Type="0" Start="4.000" Num="0"/>
      <POSITION_MARK Name="" Type="0" Start="36.000" Num="1"/>
      <POSITION_MARK Name="" Type="4" Start="365.000" End="373.000" Num="2"/>
      <POSITION_MARK Name="" Type="0" Start="397.000" Num="3"/>
      <POSITION_MARK Name="" Type="0" Start="200.000" Num="7"/>
      <POSITION_MARK Name="" Type="0" Start="2.000" Num="-1"/>
    </TRACK>
    <TRACK TrackID="12" Name="-----" Artist="" TotalTime="0" AverageBpm="0.00" Location="file://localhost/music/end.wav"/>
    <TRACK TrackID="13" Name="Glass Room" Artist="Mira Sol" TotalTime="386" AverageBpm="0.00"
           Location="file://localhost/music/glass.wav"/>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="2">
      <NODE Name="Sets" Type="0" Count="1">
        <NODE Name="Hall, Dec 12" Type="1" KeyType="0" Entries="3">
          <TRACK Key="13"/><TRACK Key="12"/><TRACK Key="11"/><TRACK Key="99"/>
        </NODE>
      </NODE>
      <NODE Name="By location" Type="1" KeyType="1" Entries="1">
        <TRACK Key="file://localhost/music/nebelbank.wav"/>
      </NODE>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>
"""


def reader(tmp_path):
    path = tmp_path / "export.xml"
    path.write_text(EXPORT, encoding="utf-8")
    return RekordboxXmlReader(path)


def test_lists_playlists_with_their_folder_path(tmp_path):
    r = reader(tmp_path)
    assert r.software == "rekordbox 7.0.0"
    assert [(p.path, p.count) for p in r.playlists()] == [(("By location",), 1), (("Sets", "Hall, Dec 12"), 4)]


def test_reads_tracks_in_playlist_order_and_skips_missing_keys(tmp_path):
    r = reader(tmp_path)
    sets = next(p for p in r.playlists() if p.name == "Hall, Dec 12")
    assert [t.title for t in r.tracks(sets.id)] == ["Glass Room", "-----", "Nebelbank"]


def test_reads_hot_cues_by_letter_and_memory_cues_by_position(tmp_path):
    r = reader(tmp_path)
    by_location = next(p for p in r.playlists() if p.name == "By location")
    [track] = r.tracks(by_location.id)
    assert (track.artist, track.length, track.bpm) == ("Kalt & Weit", 401, 124)
    assert [(c.name, c.at, c.loop) for c in track.cues] == [
        ("Hot cue A", 4, False),
        ("Hot cue B", 36, False),
        ("Hot cue C", 365, True),
        ("Hot cue D", 397, False),
        ("Hot cue H", 200, False),
        ("Memory cue 1", 2, False),
        ("Memory cue 2", 12, False),
        ("Last memory cue", 12, False),
    ]
