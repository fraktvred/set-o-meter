"""The DJ software Set-o-meter knows. Each kind of library answers for itself in a `Kind` beside its reader (where it
is, what Setup says, which files to watch, how to open it); this module only lists them and looks one up by id.

A new library: write its reader and its Kind, then list the Kind in SETUP in place of its placeholder.
"""

from .demo import DemoKind
from .readers.base import Kind
from .readers.rekordbox import RekordboxKind
from .readers.rekordbox_xml import RekordboxXmlKind

# Setup's list, in Setup's order. The plain Kinds have no reader yet: they arrive with step 5 of the build.
SETUP: list[Kind] = [
    RekordboxKind(),
    RekordboxXmlKind(),
    Kind("serato", "Serato DJ", "Reads crates and the cues stored in your files"),
    Kind("traktor", "Traktor", "Reads collection.nml, including Fade In / Fade Out markers"),
    Kind("engine", "Engine DJ", "Reads the Engine library on this computer or a drive"),
    Kind("mixxx", "Mixxx", "Reads the Mixxx library and its hotcues"),
]
KINDS: dict[str, Kind] = {k.id: k for k in [*SETUP, DemoKind()]}


def kind(lib_id: str) -> Kind:
    """An unknown id (a saved file from a newer version, say) gets a Kind that opens nothing: the No library screen."""
    return KINDS.get(lib_id) or Kind(lib_id)


def available(chosen: dict | None) -> list[dict]:
    """Setup's library list. `chosen` is the saved {id, path}, so a picked file shows its path."""
    rows = []
    for k in SETUP:
        row = k.setup_row(chosen.get("path") if chosen and chosen.get("id") == k.id else None)
        rows.append(
            {
                "id": k.id,
                "name": k.name,
                "sub": k.sub,
                "ready": k.ready,
                "picked": k.picked,
                "status": row.status,
                "found": row.found,
                "path": row.path,
            }
        )
    return rows
