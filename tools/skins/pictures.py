#!/usr/bin/env python3
"""Make skin-pictures/: what the shipped skins and Reborn's own two looks look like, for the
player's Skins page without Wi-Fi. A shipped skin's picture is its published Now Playing; Reborn's
and those of a skin that is not in the store are rendered. `<id>.webp` is the whole screen, `<id>-small.webp` the same squeezed into the square
of a thumbnail (the player draws it back in the screen's shape)."""
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
STORE = ROOT / "site/skins/store"
OUT = ROOT / "skin-pictures"
SIDE = 128
STATE = "14-now-playing"


def published(skin: str) -> Path:
    """The newest published Now Playing (`<revision>-now-playing-<hash>.webp`)."""
    found = (STORE / skin).glob("*-now-playing-*.webp")
    return max(found, key=lambda file: int(file.name.split("-", 1)[0]))


def rendered(extra: list, folder: Path) -> Path:
    preview = ROOT / "target/debug/reborn-preview"
    subprocess.run([preview, *extra, "--only", STATE, folder], check=True, cwd=ROOT)
    render = ROOT / "tools/preview/render_previews.py"
    subprocess.run([sys.executable, render, folder, "--output", folder], check=True, stdout=subprocess.DEVNULL)
    return folder / f"{STATE}.png"


def keep(source: Path, name: str) -> None:
    picture = Image.open(source).convert("RGB")
    if source.suffix == ".webp":
        (OUT / f"{name}.webp").write_bytes(source.read_bytes())
    else:
        picture.save(OUT / f"{name}.webp", quality=82, method=6)
    small = picture.resize((SIDE, SIDE), Image.Resampling.LANCZOS)
    small.save(OUT / f"{name}-small.webp", quality=80, method=6)


def main() -> None:
    OUT.mkdir(exist_ok=True)
    looks = [("reborn", []), ("reborn-light", ["--light"])]
    for skin in sorted(path.name for path in (ROOT / "skins").iterdir() if path.is_dir()):
        if (STORE / skin).is_dir():
            keep(published(skin), skin)
        else:
            looks.append((skin, ["--skin", ROOT / "skins" / skin]))
    for name, extra in looks:
        with tempfile.TemporaryDirectory() as folder:
            keep(rendered(extra, Path(folder)), name)


if __name__ == "__main__":
    main()
