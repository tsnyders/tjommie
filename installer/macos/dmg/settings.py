# dmgbuild's settings for the Mac disk image (bundle-app.sh): Finder opens it as a fixed window with no toolbar or
# sidebar, the app on the left and a link to Applications on the right, as large icons over background.png (and its
# @2x, which dmgbuild joins into one HiDPI TIFF), whose arrow sits between them. dmgbuild writes the .DS_Store itself,
# without Finder, so it works on GitHub's headless Mac runners. smoke-bundle.sh reads the positions back.
#
#   dmgbuild -s settings.py -D app=<the .app> -D background=<background.png> <volume name> <the .dmg>
#
# dmgbuild runs this with exec(), without __file__, so the paths come in as defines.
import os.path

app = defines["app"]  # noqa: F821 (dmgbuild provides `defines`)

format = "UDZO"
files = [app]
symlinks = {"Applications": "/Applications"}
background = defines["background"]  # noqa: F821

window_rect = ((200, 120), (660, 400))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
icon_size = 128
text_size = 13
# The icons' centres, as make-background.py draws the arrow between them.
icon_locations = {
    os.path.basename(app): (165, 190),
    "Applications": (495, 190),
}
