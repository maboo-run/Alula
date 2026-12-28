"""Write the installer Finder layout and recheck it on the read-only DMG."""
import os
from pathlib import Path
import sys

from ds_store import DSStore
from mac_alias import Alias


def layout(mount, version, mode):
    readonly = bool(os.statvfs(mount).f_flag & os.ST_RDONLY)
    if not mount.is_mount() or readonly != (mode == "read"):
        raise RuntimeError(f"Unexpected installer mount for {mode}: {mount}")
    background = mount / ".background/install.tiff"
    store = mount / ".DS_Store"
    bounds = "{{220, 170}, {640, 350}}"
    volume = f"Alula {version}"
    if mode == "write":
        alias = Alias.for_file(str(background))
        alias.volume.posix_path = "/Volumes/" + volume
        with DSStore.open(str(store), "w+") as ds:
            ds["."]["bwsp"] = dict(
                ContainerShowSidebar=False, ShowPathbar=False, ShowPreviewPane=False,
                ShowSidebar=False, ShowStatusBar=False, ShowTabView=False, ShowToolbar=False,
                SidebarWidth=0, WindowBounds=bounds,
            )
            ds["."]["icvp"] = dict(
                arrangeBy="none", backgroundColorBlue=1., backgroundColorGreen=.97,
                backgroundColorRed=.94, backgroundType=2, backgroundImageAlias=alias.to_bytes(),
                gridOffsetX=0., gridOffsetY=0., gridSpacing=100., iconSize=100., labelOnBottom=True,
                scrollPositionX=0., scrollPositionY=0., showIconPreview=True, showItemInfo=False,
                textSize=13., viewOptionsVersion=1,
            )
            ds["."]["vSrn"] = (b"long", 1)
            ds["."]["vstl"] = (b"type", b"icnv")
            ds["Alula.app"]["Iloc"] = (166, 188)
            ds["Applications"]["Iloc"] = (474, 188)

    with DSStore.open(str(store), "r") as ds:
        icons = ds["."]["icvp"]
        alias = Alias.from_bytes(icons["backgroundImageAlias"])
        if not (
            ds["."]["bwsp"]["WindowBounds"] == bounds
            and icons["iconSize"] == 100 and icons["backgroundType"] == 2
            and ds["Alula.app"]["Iloc"] == (166, 188)
            and ds["Applications"]["Iloc"] == (474, 188)
            and alias.volume.name == volume
            and alias.target.posix_path == "/.background/install.tiff"
            and alias.target.cnid == background.stat().st_ino
            and b"/Users/" not in store.read_bytes()
        ):
            raise RuntimeError("Unexpected installer layout or background link")


if __name__ == "__main__":
    layout(Path(sys.argv[1]), sys.argv[2], sys.argv[3])
