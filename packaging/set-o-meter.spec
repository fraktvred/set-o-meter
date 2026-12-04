# PyInstaller's recipe for the release builds (.github/workflows/build.yml), run from the repo root:
#
#   uv run --group build pyinstaller --noconfirm packaging/set-o-meter.spec
#
# It makes dist/Set-o-meter/ (a folder with the program and its libraries: Windows and Linux) and, on macOS,
# dist/Set-o-meter.app. A folder rather than one file: a one-file build unpacks itself into a temporary folder at
# every start. Builds for the machine's own architecture (numpy has no universal2 wheel); macOS ships for Apple Silicon
# only. Icons are PNGs that PyInstaller converts with Pillow (.ico, .icns).
import os
import sys
import tomllib

from PyInstaller.utils.hooks import collect_data_files

root = os.path.dirname(SPECPATH)  # noqa: F821 (given by PyInstaller)
with open(os.path.join(root, "pyproject.toml"), "rb") as f:
    version = tomllib.load(f)["project"]["version"]
icon = os.path.join(SPECPATH, "icon-macos.png" if sys.platform == "darwin" else "icon.png")  # noqa: F821

a = Analysis(  # noqa: F821
    [os.path.join(SPECPATH, "launch.py")],  # noqa: F821
    pathex=[os.path.join(root, "src")],
    datas=collect_data_files("set_o_meter"),  # the page, its fonts and their licences
    # Linux: pywebview's Qt window needs Widgets and WebEngine only. These pull in Qt's whole QML tree (Quick 3D,
    # control styles, …), hundreds of MB the window never loads.
    excludes=["PySide6.QtQml", "PySide6.QtQuick", "PySide6.QtQuickWidgets", "PySide6.QtDataVisualization"],
)
pyz = PYZ(a.pure)  # noqa: F821
exe = EXE(  # noqa: F821
    pyz,
    a.scripts,
    exclude_binaries=True,
    name="Set-o-meter",
    console=False,
    icon=icon,
)
coll = COLLECT(exe, a.binaries, a.datas, name="Set-o-meter")  # noqa: F821

if sys.platform == "darwin":
    # Signed ad hoc here; make-dmg.sh signs it again with the project's certificate when there is one.
    app = BUNDLE(  # noqa: F821
        coll,
        name="Set-o-meter.app",
        icon=icon,
        bundle_identifier="com.fraktvred.set-o-meter",
        version=version,
        info_plist={
            "CFBundleDisplayName": "Set-o-meter",
            "CFBundleVersion": version,
            "NSHighResolutionCapable": True,
            # macOS asks before the app reads these folders; libraries live there (Traktor, an XML export, a drive)
            "NSDocumentsFolderUsageDescription": "Set-o-meter reads your DJ library to time your playlists.",
            "NSDesktopFolderUsageDescription": "Set-o-meter reads your DJ library to time your playlists.",
            "NSDownloadsFolderUsageDescription": "Set-o-meter reads your DJ library to time your playlists.",
            "NSRemovableVolumesUsageDescription": "Set-o-meter reads DJ libraries on connected drives.",
            "NSNetworkVolumesUsageDescription": "Set-o-meter reads DJ libraries on network drives.",
        },
    )
