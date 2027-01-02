# Read by dmgbuild; package.mjs passes the defines.
import os.path

app = defines["app"]
name = os.path.basename(app)

format = "UDZO"
files = [app]
symlinks = {"Applications": "/Applications"}
icon = defines["icon"]
background = defines["background"]

# The title bar takes about 28 points of the height; the picture is 420 tall.
window_rect = ((200, 160), (720, 444))
default_view = "icon-view"
show_toolbar = False
show_sidebar = False
show_pathbar = False
show_status_bar = False
icon_size = 128
text_size = 13
icon_locations = {name: (200, 232), "Applications": (520, 232)}
