"""Writes THIRD-PARTY-LICENSES.txt for a release build: the licence of every package the frozen app bundles (the
runtime dependencies of set-o-meter for this system, found from its metadata) and of Python itself. Most of these
licences ask for their text to travel with every copy. Run in the build environment after PyInstaller:

    uv run python packaging/third_party_licenses.py <out.txt>

A package that ships no licence file is listed with the licence its metadata names.
"""

import importlib.metadata as md
import sys
import sysconfig
from pathlib import Path

from packaging.requirements import Requirement

LICENSE_WORDS = ("LICEN", "COPYING", "NOTICE")

HEAD = """Set-o-meter bundles the software below, each under its own licence, given in full after its name.
Set-o-meter itself is under the MIT licence (the LICENSE file).

The Linux build bundles Qt through PySide6, under the GNU LGPL version 3. Qt's libraries are separate files in the
app's _internal/PySide6/Qt folder: replace them with your own build of the same Qt version to run the app with it.
Qt's and PySide6's sources: https://download.qt.io/official_releases/
"""


def bundled(root: str = "set-o-meter") -> list[md.Distribution]:
    """`root`'s runtime dependencies for this system, recursively; extras only where a requirement asks for them."""
    seen: dict[str, md.Distribution] = {}
    todo = [(root, ())]
    while todo:
        name, extras = todo.pop()
        dist = md.distribution(name)
        key = dist.metadata["Name"].lower()
        if key in seen and not extras:
            continue
        seen[key] = dist
        for line in dist.requires or []:
            req = Requirement(line)
            if any(req.marker is None or req.marker.evaluate({"extra": e}) for e in (*extras, "")):
                todo.append((req.name, tuple(req.extras)))
    seen.pop(root)
    return sorted(seen.values(), key=lambda d: d.metadata["Name"].lower())


def section(title: str, body: str) -> str:
    return f"\n{'=' * 100}\n{title}\n{'=' * 100}\n\n{body.strip()}\n"


def licence_text(dist: md.Distribution) -> str:
    files = [f for f in dist.files or [] if any(w in f.name.upper() for w in LICENSE_WORDS)]
    texts = [f"--- {f.name}\n\n{f.read_binary().decode('utf-8', 'replace').strip()}" for f in files]
    if texts:
        return "\n\n".join(texts)
    meta = dist.metadata
    named = meta.get("License-Expression") or meta.get("License") or "not stated"
    return (
        f"Licence (from the package's metadata): {named}\nHome page: {meta.get('Home-page') or meta.get('Project-URL')}"
    )


def main(out: str) -> None:
    parts = [HEAD]
    # beside the standard library on macOS and Linux, beside python.exe on Windows
    places = [Path(sysconfig.get_paths()["stdlib"]), Path(sys.base_prefix)]
    python_licence = next(p / "LICENSE.txt" for p in places if (p / "LICENSE.txt").exists())
    parts.append(section(f"Python {sys.version.split()[0]}", python_licence.read_text(encoding="utf-8")))
    dists = bundled()
    for dist in dists:
        parts.append(section(f"{dist.metadata['Name']} {dist.version}", licence_text(dist)))
    # PySide6's wheels name the LGPL in their metadata but ship no text; the LGPL v3 builds on the GPL v3, so both go in
    if any("LGPL" in (d.metadata.get("License-Expression") or d.metadata.get("License") or "") for d in dists):
        for name in ("LGPL-3.0", "GPL-3.0"):
            text = (Path(__file__).parent / "licenses" / f"{name}.txt").read_text(encoding="utf-8")
            parts.append(section(f"{name} (the licence named above)", text))
    Path(out).write_text("".join(parts), encoding="utf-8")


if __name__ == "__main__":
    main(sys.argv[1])
