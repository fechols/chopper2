"""Bake the meshes' texture: `surface.rgba` from the tiles beside this file.

    python assets/surface/bake.py [--preview preview.png]

A seamless square PNG for each material a mesh's faces can be of (chopper2-render's surface.rs)
becomes a layer, as assets/ground/bake.py makes the ground's and with its code: a texel is half of
what the face's lit colour is scaled by, and a tile's average leaves the colour as it is. Needs
numpy and Pillow; the cartridge's build copies the file it wrote.
"""
import importlib.util
from pathlib import Path

# In layer order (surface::Surface::LAYERS), each with how far its brightness strays from its average.
LAYERS = [
    ("paint", 0.10), ("metal", 0.12), ("rubber", 0.20), ("panel", 0.06), ("fabric", 0.10), ("hide", 0.14), ("wood", 0.20),
    ("wall", 0.15), ("roof", 0.24), ("concrete", 0.10), ("bark", 0.24), ("leaf", 0.26), ("needle", 0.26), ("blade", 0.18),
    ("stone", 0.20),
]

if __name__ == "__main__":
    here = Path(__file__).resolve().parent
    spec = importlib.util.spec_from_file_location("ground_bake", here.parent / "ground" / "bake.py")
    ground = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(ground)
    ground.bake(here, "surface.rgba", LAYERS, __doc__)
