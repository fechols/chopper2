"""Bake the mesh material tiles beside this file into `surface.ktx2`.

    python assets/surface/bake.py [--preview preview.png]

A seamless square PNG for each material a mesh's faces can be of (chopper2-render's surface.rs)
becomes a layer. The shared ground baker scales each tile so its average leaves the face's lit
colour unchanged. Rebuilding the file needs NumPy, Pillow and the KTX-Software CLI.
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
    ground.bake(here, "surface.ktx2", LAYERS, __doc__)
