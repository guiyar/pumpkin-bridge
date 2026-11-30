"""Copy a curated subset of Mineclonia media under BridgeTest texture names."""

import argparse
import shutil
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("mapping", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()

    core = args.source / "mods/ITEMS/mcl_core"
    textures = args.output / "textures"
    textures.mkdir(parents=True)
    destinations = set()
    for line in args.mapping.read_text().splitlines():
        destination, filename = line.split()
        if destination in destinations:
            raise ValueError(f"duplicate mapping for {destination}")
        destinations.add(destination)
        output = textures / destination
        output.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(core / "textures" / filename, output)

    attribution = args.output / "attribution"
    attribution.mkdir()
    for name in ("LEGAL.md", "LICENSE.txt", "CREDITS.md"):
        shutil.copyfile(args.source / name, attribution / name)
    shutil.copyfile(core / "README.md", attribution / "mcl_core-README.md")
    shutil.copyfile(args.mapping, attribution / "texture-mapping.tsv")
    print(f"Mapped {len(destinations)} texture paths")


if __name__ == "__main__":
    main()
