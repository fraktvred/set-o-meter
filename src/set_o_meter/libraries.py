"""The DJ software Set-o-meter knows. Each kind of library answers for itself in a `Kind` beside its reader (where it
is, what Setup says, which files to watch, how to open it); this module only lists them and looks one up by id.

A new library: write its reader and its Kind (with its cue names), then list the Kind in SETUP.
"""

from .demo import DemoKind
from .readers.base import Kind
from .readers.engine_dj import EngineKind
from .readers.mixxx import MixxxKind
from .readers.rekordbox import RekordboxKind
from .readers.rekordbox_xml import RekordboxXmlKind
from .readers.serato import SeratoKind
from .readers.traktor import TraktorKind

# Setup's list, in Setup's order.
SETUP: list[Kind] = [RekordboxKind(), RekordboxXmlKind(), SeratoKind(), TraktorKind(), EngineKind(), MixxxKind()]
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
                "cueNames": list(k.cue_names),
            }
        )
    return rows
