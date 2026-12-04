# dmgbuild's settings for the release DMG; make-dmg.sh passes app, icon and background as -D.
# dmgbuild writes Finder's layout file itself; create-dmg would script Finder, which needs an Automation permission
# and is unreliable on CI runners.
import os.path

app = defines["app"]  # noqa: F821 (given by dmgbuild)
name = os.path.basename(app)

format = "ULFO"  # lzfse: macOS 10.11 and later, smaller and faster than zlib
files = [app]
symlinks = {"Applications": "/Applications"}
# no hide_extensions: its Finder info mark on the app fails `codesign --verify --strict`, and Finder hides ".app"
icon = defines["icon"]  # noqa: F821  the mounted volume's icon

# The window's content is background.tiff's top 400 under macOS 26's 32 pt title bar (the picture runs on 20 more
# for shorter ones), and the icons sit in its two panels.
background = defines["background"]  # noqa: F821
window_rect = ((200, 160), (640, 432))
icon_locations = {name: (160, 180), "Applications": (480, 180)}
icon_size = 128
text_size = 12
default_view = "icon-view"
show_icon_preview = False
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
