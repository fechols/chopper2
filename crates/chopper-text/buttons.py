"""Add the controller button names that the font pack lacks.

The catalog's generator bakes whole shaped runs. This adds, to every language:
"L" and "Options" from Latin letters already in the pack (no kerning), the
PlayStation shapes drawn into a new strip under the atlas, and a left-to-right
mark of no width. Run it from anywhere; a second run changes nothing.
"""
from collections import Counter
from pathlib import Path
import math
import re
import struct

src = Path(__file__).resolve().parent / "src"
WIDTH, CELL, GAP, STROKE, SPAN = 2048, 34, 4, 3.3, 29.0
SHAPES = "\u2715\u25cb\u25a1\u25b3"  # cross, circle, square, triangle
LRM = "\u200e"
LINE = re.compile(r'^\("((?:[^"\\]|\\.)*)",(\d+),(\d+),(\d+)\),$')


def text(literal):
    literal = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m[1], 16)), literal)
    return literal.replace('\\"', '"').replace("\\\\", "\\")


def segment(px, py, ax, ay, bx, by):
    dx, dy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - ax - t * dx, py - ay - t * dy)


def outline(shape, x, y):
    """Distance from a point of the cell to the shape's centre line."""
    c, r = CELL / 2, (SPAN - STROKE) / 2
    lo, hi = c - r, c + r
    if shape == "\u25cb":
        return abs(math.hypot(x - c, y - c) - r)
    if shape == "\u2715":
        return min(segment(x, y, lo, lo, hi, hi), segment(x, y, lo, hi, hi, lo))
    corners = [(lo, lo), (hi, lo), (hi, hi), (lo, hi)] if shape == "\u25a1" else [(c, lo), (hi, hi), (lo, hi)]
    return min(segment(x, y, *a, *b) for a, b in zip(corners, corners[1:] + corners[:1]))


def draw(shape):
    cell = bytearray(CELL * CELL)
    for j in range(CELL):
        for i in range(CELL):
            # Sixteen samples a pixel.
            inside = sum(outline(shape, i + (a + .5) / 4, j + (b + .5) / 4) <= STROKE / 2
                         for a in range(4) for b in range(4))
            cell[j * CELL + i] = min(255, inside * 16)
    return cell


def main():
    catalog = (src / "catalog.rs").read_text(encoding="utf8")
    if f'("{SHAPES[0]}",' in catalog:
        print("The button names are already baked")
        return
    glyphs = bytearray((src / "glyphs.bin").read_bytes())
    mask = bytearray((src / "mask.bin").read_bytes())
    lines = catalog.split("\n")
    start = next(i for i, line in enumerate(lines) if line.startswith("pub static RUNS"))

    # A Latin letter's glyph, its bearing where it leads a run and its usual advance.
    words = []
    for line in lines[start:]:
        if m := LINE.match(line):
            word, a, b, total = text(m[1]), int(m[2]), int(m[3]), int(m[4])
            shaped = [struct.unpack("<6h", glyphs[i:i + 12]) for i in range(a, b, 12)]
            if word.isascii() and word.isalpha() and len(shaped) == len(word):
                words.append((word, shaped, total))
    glyph = {c: g for word, shaped, _ in words for c, g in zip(word, shaped)}
    bearing = {word[0]: shaped[0][4] for word, shaped, _ in words}
    advances = {}
    for word, shaped, total in words:
        for i, c in enumerate(word[:-1]):
            if c in bearing and word[i + 1] in bearing:
                step = (shaped[i + 1][4] - bearing[word[i + 1]]) - (shaped[i][4] - bearing[c])
                advances.setdefault(c, Counter())[step * 64] += 1
        if len(word) == 1:
            advances.setdefault(word, Counter())[total] += 1000  # Its own measure.

    def compose(word):
        pen, out = 0, bytearray()
        for c in word:
            if c not in bearing or c not in advances:
                raise SystemExit(f"No measure of {c!r} in the font pack")
            x, y, w, h, _, up = glyph[c]
            out += struct.pack("<6h", x, y, w, h, round(pen / 64) + bearing[c], up)
            pen += advances[c].most_common(1)[0][0]
        return out, pen

    new = {LRM: (b"", 0)}
    for word in ("L", "Options"):
        new[word] = compose(word)
    top = len(mask) // WIDTH
    mask += bytes(WIDTH * (CELL + 2 * GAP))
    for n, shape in enumerate(SHAPES):
        x, y = GAP + n * (CELL + GAP), top + GAP
        cell = draw(shape)
        for j in range(CELL):
            at = (y + j) * WIDTH + x
            mask[at:at + CELL] = cell[j * CELL:(j + 1) * CELL]
        # Centred on the capitals (30 pixels high) and as high, a little air on either side.
        new[shape] = (struct.pack("<6h", x, y, CELL, CELL, 1, -15 - CELL // 2), (CELL + 2) * 64)

    entries = {}
    for word, (records, advance) in new.items():
        literal = "\\u{200e}" if word == LRM else word
        entries[word] = f'("{literal}",{len(glyphs)},{len(glyphs) + len(records)},{advance}),'
        glyphs += records

    # Each language's runs stay in the order `lettering::lookup` searches them: by UTF-8 bytes.
    out, table = lines[:start + 1], None
    for line in lines[start + 1:]:
        if line == "&[":
            table = []
        elif line == "]," and table is not None:
            have = {text(LINE.match(row)[1]) for row in table}
            table += [row for word, row in entries.items() if word not in have]
            table.sort(key=lambda row: text(LINE.match(row)[1]).encode("utf8"))
            out += ["&[", *table, "],"]
            table = None
        elif table is not None:
            table.append(line)
        else:
            out.append(line)
    out[0] = out[0].split(", with")[0] + ", with the button names of crates/chopper-text/buttons.py"
    (src / "catalog.rs").write_text("\n".join(out), encoding="utf8", newline="\n")
    (src / "glyphs.bin").write_bytes(glyphs)
    (src / "mask.bin").write_bytes(mask)
    print(f"Baked {len(entries)} runs; the atlas is {len(mask) // WIDTH} rows")


if __name__ == "__main__":
    main()
