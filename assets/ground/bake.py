"""Bake the ground tiles beside this file into `ground.ktx2`.

    python assets/ground/bake.py [--preview preview.png]

Each tile (a seamless square PNG, one for each class of ground that has one) becomes a layer of
SIDE x SIDE texels with every mip. A texel stores half of what the face's lit colour
is scaled by (texture.glsl), so 127.5 leaves the colour as it is. A tile's average is brought to
exactly that, so a class's colour stays the one it is baked and lit with, and its small mips fade
to no texture at all. Rebuilding the file needs NumPy, Pillow and the KTX-Software CLI.
"""
import argparse
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from PIL import Image

SIDE = 256
# In layer order (chopper2-render's weather::Texture::LAYERS), each with how far its brightness
# strays from its average (the standard deviation of the scale it gives).
LAYERS = [
    ("grass", 0.16), ("meadow", 0.17), ("forest", 0.20), ("field_a", 0.15), ("field_b", 0.17), ("rock", 0.19),
    ("scree", 0.18), ("sand", 0.09), ("road", 0.11), ("pad", 0.07), ("snow", 0.05), ("alpine", 0.18),
]
# How much of a tile's slow drift across itself is taken out: what repeats visibly from the air.
FLATTEN = 0.4
CHROMA = 0.6
LUMA = np.array([0.299, 0.587, 0.114])


def halve(a):
    """A box filter over 2 x 2: exact for a tile that repeats."""
    return (a[0::2, 0::2] + a[1::2, 0::2] + a[0::2, 1::2] + a[1::2, 1::2]) / 4


def blurred(a, sigma):
    """A Gaussian blur that wraps round the tile's edges."""
    f = np.fft.fftfreq(a.shape[0])
    g = np.exp(-2 * (np.pi * sigma) ** 2 * (f[:, None] ** 2 + f[None, :] ** 2))
    return np.real(np.fft.ifft2(np.fft.fft2(a, axes=(0, 1)) * g[:, :, None], axes=(0, 1)))


def scale(path, spread):
    """What the tile scales a colour by, about 1, at SIDE texels a side."""
    a = np.asarray(Image.open(path).convert("RGB"), dtype=np.float64) / 255
    assert a.shape[0] == a.shape[1] and a.shape[0] % SIDE == 0, f"{path}: {a.shape}"
    while a.shape[0] > SIDE:
        a = halve(a)
    a = np.maximum(a, 1 / 255)
    slow = blurred(a, SIDE / 6)
    a = a / (FLATTEN * slow / slow.mean(axis=(0, 1)) + 1 - FLATTEN)
    r = a / a.mean(axis=(0, 1))
    # Less of its hue than of its brightness: the class's own colour is not the tile's.
    grey = (r @ LUMA)[:, :, None]
    r = grey + CHROMA * (r - grey)
    # To the class's spread, keeping its hues' share of it; then exactly 1 on average, in range.
    r = 1 + (r - 1) * spread / (r @ LUMA).std()
    for _ in range(4):
        r = np.clip(r, 0.05, 1.95)
        r = r / r.mean(axis=(0, 1))
    return np.clip(r, 0, 2)


def encode(path, layers):
    """Give ktx each mip's layers in order, keeping the linear, floating-point box filter."""
    levels = SIDE.bit_length()
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        inputs = []
        for mip in range(levels):
            for layer, r in enumerate(layers):
                name = f"{mip}-{layer}.rgb"
                rgb = np.clip(np.rint(r * 127.5), 0, 255).astype(np.uint8)
                (Path(tmp) / name).write_bytes(rgb.tobytes())
                inputs.append(name)
            if mip + 1 < levels:
                layers = [halve(r) for r in layers]
        subprocess.run([
            "ktx", "create", "--raw", "--format", "R8G8B8_UNORM",
            "--width", str(SIDE), "--height", str(SIDE),
            "--levels", str(levels), "--layers", str(len(layers)),
            "--encode", "uastc", "--uastc-quality", "4", *inputs, path.name,
        ], cwd=tmp, check=True)
        subprocess.run(["ktx", "validate", path.name], cwd=tmp, check=True)
        (Path(tmp) / path.name).replace(path)


def bake(here, file, tiles, doc):
    """`file` in folder `here` from its `tiles` (each a name and a spread): this script, and
    assets/surface/bake.py with the meshes' materials."""
    parser = argparse.ArgumentParser(description=doc.splitlines()[0])
    parser.add_argument("--preview", type=Path, help="also write the layers side by side, as they scale mid grey")
    args = parser.parse_args()
    layers = [scale(here / f"{name}.png", spread) for name, spread in tiles]
    encode(here / file, layers)
    print(f"{file}: {len(tiles)} layers of {SIDE}x{SIDE}, {(here / file).stat().st_size} bytes")
    if args.preview:
        cols = 4
        rows = -(-len(layers) // cols)
        sheet = np.zeros((rows * SIDE * 2, cols * SIDE * 2, 3))
        for k, r in enumerate(layers):
            y, x = k // cols * SIDE * 2, k % cols * SIDE * 2
            sheet[y:y + 2 * SIDE, x:x + 2 * SIDE] = np.tile(r, (2, 2, 1)) * 0.5
        Image.fromarray(np.clip(np.rint(sheet * 255), 0, 255).astype(np.uint8)).save(args.preview)


if __name__ == "__main__":
    bake(Path(__file__).resolve().parent, "ground.ktx2", LAYERS, __doc__)
