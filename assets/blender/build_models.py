"""Builds Chopper's models in Blender and exports them for the game.

Run inside Blender (Text Editor > Run Script, or `blender --background --python build_models.py`).
It clears the current scene, builds every model procedurally, saves `assets/blender/chopper.blend` and
exports `assets/export/chopper.glb`. Edit the numbers here and re-run, or edit the .blend by hand and
re-export (File > Export > glTF 2.0, GLB, +Y up) to the same path.
To work without the original Ludo meshes, open chopper.blend in background mode and pass
`-- --cockpit-only` after the script. This rebuilds the cockpit collection and keeps the rest.

Conventions (metres, Blender is Z up):
- Units and scenery: origin on the ground at the model's centre, front towards -Y (glTF +Z: the
  simulation's +v at yaw 0). Units are about 1.5x life size (the C64 drew them 2x; the war's formations
  are spaced for big vehicles). The carrier is built to the simulation's deck: 54 x 208 m, its top
  19.2 m over the sea (`world_sim::DECK_TOP`, `DECK_HALF`).
- Materials are flat colours (Principled base colour). Faces with material "Side" take the side's colour
  (enemy or allied) in the game.
- Object names: `unit.<kind>`, `scenery.<name>`, `player`, and the cockpit's `cockpit.*`. The
  helicopters' rotors are child objects, `<name>.rotor_main` and `<name>.rotor_tail`, their pivot at their
  origin and turning about their local Z.
- The cockpit is in the eye's space: the eye at the origin, +Y forward, Z up, X right (glTF: -Z forward,
  Y up). Moving parts are their own objects with their pivot at the origin: `cockpit.needle.<gauge>`
  turns about its local Z (towards the pilot), `cockpit.ball` (the attitude sphere) about its local X
  (pitch) and Y (roll), `cockpit.card` (the heading card) about its local Z; `cockpit.lamp.<name>` take
  the lamp's on or off colour.
"""
import importlib
import math
import os
import sys

import bmesh
import bpy
import numpy as np
from mathutils import Matrix, Vector
from mathutils.bvhtree import BVHTree

HERE = os.path.dirname(bpy.data.filepath) if bpy.data.filepath else None
ROOT = os.environ.get("CHOPPER_ROOT") or (os.path.abspath(os.path.join(HERE, "..", "..")) if HERE else None)

sys.path.insert(0, os.path.join(ROOT, "assets", "blender"))
import ludo_import  # noqa: E402  (beside this script)

importlib.reload(ludo_import)

# --- Materials --------------------------------------------------------------------------------------

COLOURS = {
    "Side": (0.5, 0.5, 0.5),  # replaced by the side's colour in the game
    "Dark": (0.10, 0.10, 0.10),
    "Metal": (0.42, 0.43, 0.44),
    "Track": (0.16, 0.15, 0.14),
    "Glass": (0.12, 0.17, 0.22),
    "Bright": (0.96, 0.94, 0.84),
    "Hull": (0.40, 0.42, 0.45),
    "DeckGrey": (0.30, 0.30, 0.31),
    "DeckLine": (0.90, 0.88, 0.70),
    "Foliage": (0.14, 0.33, 0.13),
    "Foliage2": (0.18, 0.40, 0.15),
    "Trunk": (0.30, 0.20, 0.12),
    "Wall": (0.82, 0.78, 0.68),
    "Roof": (0.58, 0.26, 0.18),
    "Concrete": (0.62, 0.62, 0.60),
    "HangarRoof": (0.45, 0.48, 0.46),
    "Marker": (0.96, 0.80, 0.16),
    "Fuel": (0.70, 0.70, 0.66),
    "Olive": (0.33, 0.37, 0.26),
    "Rotor": (0.12, 0.12, 0.12),
    "RotorBlur": (0.30, 0.31, 0.30),  # the blur discs: the blade and the sky behind it, averaged
    # Cockpit
    "Panel": (0.26, 0.29, 0.27),
    "Coaming": (0.06, 0.06, 0.06),
    "Frame": (0.24, 0.27, 0.21),
    "Bezel": (0.04, 0.04, 0.04),
    "Face": (0.11, 0.11, 0.12),
    "Needle": (0.95, 0.95, 0.90),
    "Tick": (0.85, 0.85, 0.80),
    "Sky": (0.25, 0.55, 0.85),
    "Earth": (0.45, 0.30, 0.15),
    "Card": (0.10, 0.10, 0.10),
    "Lamp": (0.20, 0.15, 0.05),
    "LampRed": (0.22, 0.05, 0.04),
    "ArcGreen": (0.12, 0.55, 0.18),
    "ArcYellow": (0.85, 0.68, 0.12),
    "ArcRed": (0.78, 0.12, 0.08),
}


def material(name):
    m = bpy.data.materials.get(name)
    if m is None:
        m = bpy.data.materials.new(name)
        rgb = COLOURS[name]
        m.diffuse_color = (*rgb, 1.0)
        m.use_nodes = True
        bsdf = m.node_tree.nodes.get("Principled BSDF")
        if bsdf is not None:
            bsdf.inputs["Base Color"].default_value = (*rgb, 1.0)
            bsdf.inputs["Roughness"].default_value = 1.0
    return m


# --- Mesh building ------------------------------------------------------------------------------------


class Builder:
    """Faces into one bmesh, each with a material; closed parts get outward normals."""

    def __init__(self):
        self.bm = bmesh.new()
        self.mats = []

    def _mi(self, name):
        if name not in self.mats:
            self.mats.append(name)
        return self.mats.index(name)

    def face(self, pts, mat):
        vs = [self.bm.verts.new(Vector(p)) for p in pts]
        f = self.bm.faces.new(vs)
        f.material_index = self._mi(mat)
        return f

    def box(self, lo, hi, mat, faces="all"):
        """An axis-aligned box. `faces` leaves out "bottom" (or anything listed in a set)."""
        (x0, y0, z0), (x1, y1, z1) = lo, hi
        c = [(x0, y0, z0), (x1, y0, z0), (x1, y1, z0), (x0, y1, z0), (x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)]
        sides = {
            "bottom": (0, 3, 2, 1),
            "top": (4, 5, 6, 7),
            "front": (0, 1, 5, 4),
            "back": (2, 3, 7, 6),
            "left": (3, 0, 4, 7),
            "right": (1, 2, 6, 5),
        }
        skip = {"bottom"} if faces == "all" else set(faces)
        for name, idx in sides.items():
            if name not in skip:
                self.face([c[i] for i in idx], mat)

    def frustum(self, centre, r0, r1, h, n, mat, top=True, bottom=False, top_mat=None, phase=0.0):
        """An n-sided frustum along +Z from `centre`, radius r0 at the bottom and r1 at the top (r1 0: a cone)."""
        cx, cy, cz = centre
        ang = [phase + 2 * math.pi * k / n for k in range(n)]
        lo = [(cx + r0 * math.cos(a), cy + r0 * math.sin(a), cz) for a in ang]
        if r1 <= 1e-6:
            tip = (cx, cy, cz + h)
            for k in range(n):
                self.face([lo[k], lo[(k + 1) % n], tip], mat)
        else:
            hi = [(cx + r1 * math.cos(a), cy + r1 * math.sin(a), cz + h) for a in ang]
            for k in range(n):
                self.face([lo[k], lo[(k + 1) % n], hi[(k + 1) % n], hi[k]], mat)
            if top:
                self.face(hi, top_mat or mat)
        if bottom:
            self.face(list(reversed(lo)), mat)

    def prism_x(self, profile, x0, x1, mat, caps=True):
        """A profile (y, z points, anticlockwise seen from +X) swept along X from x0 to x1."""
        n = len(profile)
        a = [(x0, y, z) for y, z in profile]
        b = [(x1, y, z) for y, z in profile]
        for k in range(n):
            self.face([a[k], a[(k + 1) % n], b[(k + 1) % n], b[k]], mat)
        if caps:
            self.face(list(reversed(a)), mat)
            self.face(b, mat)

    def prism_y(self, profile, y0, y1, mat, caps=True):
        """A profile (x, z points, anticlockwise seen from -Y) swept along Y from y0 to y1."""
        n = len(profile)
        a = [(x, y0, z) for x, z in profile]
        b = [(x, y1, z) for x, z in profile]
        for k in range(n):
            self.face([a[(k + 1) % n], a[k], b[k], b[(k + 1) % n]], mat)
        if caps:
            self.face(a, mat)
            self.face(list(reversed(b)), mat)

    def transform(self, m, start):
        """Moves the vertices added since `start` (a vertex count) by matrix `m`."""
        self.bm.verts.ensure_lookup_table()
        for v in self.bm.verts[start:]:
            v.co = m @ v.co

    def count(self):
        return len(self.bm.verts)

    def finish(self, name, collection, recalc=True, location=(0, 0, 0), face=None):
        """Makes the object. `recalc` turns closed parts' faces outward; `face` (a point) instead turns
        every face towards it (open surfaces seen from one place: the cockpit from the eye)."""
        bm = self.bm
        bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-5)
        if face is not None:
            eye = Vector(face)
            bm.normal_update()
            flip = [f for f in bm.faces if f.normal.dot(eye - f.calc_center_median()) < 0.0]
            bmesh.ops.reverse_faces(bm, faces=flip)
        elif recalc:
            bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        bmesh.ops.triangulate(bm, faces=bm.faces)
        me = bpy.data.meshes.new(name)
        bm.to_mesh(me)
        bm.free()
        for m in self.mats:
            me.materials.append(material(m))
        ob = bpy.data.objects.new(name, me)
        ob.location = location
        collection.objects.link(ob)
        return ob


def coll(name):
    c = bpy.data.collections.new(name)
    bpy.context.scene.collection.children.link(c)
    return c


def clear():
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o)
    for d in (bpy.data.meshes, bpy.data.materials, bpy.data.collections, bpy.data.cameras, bpy.data.lights):
        for x in list(d):
            d.remove(x)


# --- Units ----------------------------------------------------------------------------------------------
# Front towards -Y. Sizes about 1.5x life.


def wheels(b, xs, ys, r, w):
    for x in xs:
        for y in ys:
            b.box((x - w / 2, y - r, 0), (x + w / 2, y + r, 2 * r), "Track")


def truck(col):
    b = Builder()
    b.box((-1.6, -5.4, 1.0), (1.6, -2.8, 4.0), "Side")  # cab
    b.face([(-1.55, -5.41, 2.6), (1.55, -5.41, 2.6), (1.55, -5.41, 3.7), (-1.55, -5.41, 3.7)], "Glass")
    b.box((-1.8, -2.6, 1.2), (1.8, 5.4, 4.6), "Olive")  # covered load
    wheels(b, (-1.5, 1.5), (-4.2, 2.0, 4.2), 0.75, 0.6)
    return b.finish("unit.truck", col)


def apc(col):
    b = Builder()
    hull = [(-2.2, 0.8), (2.2, 0.8), (2.2, 2.6), (1.6, 3.4), (-1.6, 3.4), (-2.2, 2.6)]
    b.prism_y(hull, -5.0, 4.6, "Side")
    b.prism_x([(-5.0, 2.4), (-6.2, 1.2), (-5.0, 0.8)], -2.2, 2.2, "Side")  # sloped nose
    b.frustum((0.4, 0.4, 3.4), 0.9, 0.7, 0.7, 6, "Side")
    b.box((0.35, -2.6, 3.7), (0.55, 0.4, 3.9), "Metal")
    b.box((-2.4, -4.8, 0.0), (-1.9, 4.4, 1.2), "Track")
    b.box((1.9, -4.8, 0.0), (2.4, 4.4, 1.2), "Track")
    return b.finish("unit.apc", col)


def tank(col):
    b = Builder()
    hull = [(-2.4, 0.6), (2.4, 0.6), (2.6, 1.6), (2.2, 2.4), (-2.2, 2.4), (-2.6, 1.6)]
    b.prism_y(hull, -5.6, 5.2, "Side")
    b.box((-2.9, -5.8, 0.0), (-2.2, 5.4, 1.5), "Track")
    b.box((2.2, -5.8, 0.0), (2.9, 5.4, 1.5), "Track")
    b.frustum((0, 0.8, 2.4), 1.9, 1.5, 1.1, 8, "Side", phase=math.pi / 8)
    b.prism_y([(-0.15, 2.85), (0.15, 2.85), (0.15, 3.15), (-0.15, 3.15)], -8.2, -0.8, "Metal")
    return b.finish("unit.tank", col)


def aa(col):
    b = Builder()
    b.prism_y([(-2.2, 0.6), (2.2, 0.6), (2.2, 2.2), (-2.2, 2.2)], -4.8, 4.8, "Side")
    b.box((-2.6, -5.0, 0), (-2.1, 5.0, 1.2), "Track")
    b.box((2.1, -5.0, 0), (2.6, 5.0, 1.2), "Track")
    b.box((-1.4, -1.4, 2.2), (1.4, 1.6, 3.6), "Side")
    for x in (-0.7, 0.7):
        s = b.count()
        b.box((x - 0.12, -4.0, -0.12), (x + 0.12, 0.0, 0.12), "Metal", faces={"bottom"})
        b.transform(Matrix.Translation((0, -1.2, 3.0)) @ Matrix.Rotation(math.radians(40), 4, "X"), s)
    return b.finish("unit.aa", col)


def sam(col):
    b = Builder()
    b.box((-1.8, -5.0, 1.0), (1.8, -2.6, 3.6), "Side")
    b.box((-2.0, -2.4, 1.0), (2.0, 5.2, 2.2), "Side")
    wheels(b, (-1.7, 1.7), (-3.8, 0.8, 3.8), 0.7, 0.6)
    for x in (-1.0, 1.0):
        for z in (0.0, 0.7):
            s = b.count()
            b.box((x - 0.3, -3.6, z), (x + 0.3, 3.6, z + 0.6), "Bright")
            b.transform(Matrix.Translation((0, 1.2, 2.6)) @ Matrix.Rotation(math.radians(-25), 4, "X"), s)
    return b.finish("unit.sam", col)


def radar(col):
    b = Builder()
    b.box((-2.0, -2.0, 0), (2.0, 2.0, 2.4), "Side")
    b.box((-0.25, -0.25, 2.4), (0.25, 0.25, 8.0), "Metal")
    s = b.count()
    b.frustum((0, 0, -0.15), 3.2, 3.2, 0.3, 8, "Bright", bottom=True)
    b.transform(Matrix.Translation((0, 0.3, 9.6)) @ Matrix.Rotation(math.radians(70), 4, "X"), s)
    return b.finish("unit.radar", col)


def boat_hull(b, length, beam, height, mat="Side"):
    l, w = length / 2, beam / 2
    profile = [(-w, l * 0.55), (w, l * 0.55), (w * 0.9, -l * 0.7), (0, -l), (-w * 0.9, -l * 0.7)]
    # Plan-view outline swept up in Z: the deck at `height`.
    top = [(x, y, height) for x, y in profile]
    bot = [(x * 0.8, y * 0.92, 0) for x, y in profile]
    n = len(profile)
    for k in range(n):
        b.face([bot[(k + 1) % n], bot[k], top[k], top[(k + 1) % n]], mat)
    b.face(list(reversed(top)), "DeckGrey" if mat == "Hull" else mat)
    b.face(bot, mat)


def gunboat(col, missiles=False):
    b = Builder()
    boat_hull(b, 22, 6, 2.0)
    b.box((-1.8, -1.0, 2.0), (1.8, 4.0, 4.6), "Side")
    b.face([(-1.75, -1.01, 3.6), (1.75, -1.01, 3.6), (1.75, -1.01, 4.3), (-1.75, -1.01, 4.3)], "Glass")
    b.box((-0.2, 0.5, 4.6), (0.2, 0.9, 7.0), "Metal")
    if missiles:
        for x in (-2.0, 2.0):
            s = b.count()
            b.box((-0.5, -2.2, 0), (0.5, 2.2, 1.0), "Bright")
            b.transform(Matrix.Translation((x, 7.0, 2.2)) @ Matrix.Rotation(math.radians(-15), 4, "X"), s)
    else:
        b.frustum((0, -6.0, 2.0), 0.9, 0.7, 0.7, 6, "Side")
        b.box((-0.1, -9.0, 2.4), (0.1, -6.0, 2.6), "Metal")
    return b.finish("unit.missile_boat" if missiles else "unit.gunboat", col)


# --- Ludo models ------------------------------------------------------------------------------------------
# A unit, building or tree from a Ludo image-to-3D mesh (assets/ludo/units, assets/ludo/scenery): fitted
# to the procedural model it replaces (which stays, as `<name>_far`, drawn from afar and cast into the
# shadow atlas), decimated to a budget, and each face given the nearest of a few named colours. The
# model's own paint (the colour covering most of it) becomes `body`: `Side` for what takes its side's
# colour in the game.

LUDO_UNITS = os.path.join("assets", "ludo", "units")
LUDO_UNITS_ON = False
LUDO_SCENERY = os.path.join("assets", "ludo", "scenery")


def _linear(c):
    """sRGB (the texture's) to linear (the materials')."""
    c = np.clip(np.asarray(c, dtype=float), 0.0, 1.0)
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def _paint(ob):
    """The colour covering the most area of `ob` (linear), from its corner colours."""
    bm = bmesh.new()
    bm.from_mesh(ob.data)
    col = bm.loops.layers.float_color.get("ludo")
    bins = {}
    for f in bm.faces:
        rgb = _linear(np.mean([tuple(l[col])[:3] for l in f.loops], axis=0))
        key = tuple((rgb * 8).astype(int))
        a, s = bins.get(key, (0.0, np.zeros(3)))
        bins[key] = (a + f.calc_area(), s + rgb * f.calc_area())
    bm.free()
    a, s = max(bins.values(), key=lambda v: v[0])
    return s / a


def _deck_height(ob):
    """A ship's deck: the highest height with a large upward-facing area (at least a third of the
    largest such area; lower decks and the waterline have area too)."""
    hist = {}
    for p in ob.data.polygons:
        if p.normal.z > 0.9:
            k = round(p.center.z * 2.0) / 2.0
            hist[k] = hist.get(k, 0.0) + p.area
    big = max(hist.values())
    return max(k for k, a in hist.items() if a >= big / 3.0)


def _copy_faces(src, dst, keep):
    """Appends `src`'s faces whose material `keep` names (and their materials) to `dst`."""
    names = [m.name for m in src.data.materials]
    bm, bd = bmesh.new(), bmesh.new()
    bm.from_mesh(src.data)
    bd.from_mesh(dst.data)
    dnames = [m.name for m in dst.data.materials]
    for f in bm.faces:
        n = names[f.material_index]
        if n not in keep:
            continue
        if n not in dnames:
            dst.data.materials.append(material(n))
            dnames.append(n)
        g = bd.faces.new([bd.verts.new(v.co) for v in f.verts])
        g.material_index = dnames.index(n)
    bd.to_mesh(dst.data)
    bm.free()
    bd.free()


def fit_from_above(name, col, ob, grid, classify, cap=None):
    """A low-poly model fitted to the Ludo mesh `ob`, as the terrain is built: heights from rays cast
    straight down at a grid of (nx + 1) x (ny + 1) points over it, a faceted top through them (two
    triangles a cell, each the colour the ray at its centre finds), and vertical walls from its outline
    down to the ground (the colour a level ray finds there). Units are mostly seen from above (from the
    helicopter): the top carries the look, and the facets are even, at the scale of the land's.
    cap(x, y) -> the highest z allowed there (a carrier's deck), or None."""
    nx, ny = grid
    probe = ludo_import.Probe(ob)
    lo, hi = ludo_import.bounds(ob)
    inset = 0.02 * min(hi.x - lo.x, hi.y - lo.y)
    xs = np.linspace(lo.x + inset, hi.x - inset, nx + 1)
    ys = np.linspace(lo.y + inset, hi.y - inset, ny + 1)
    above = hi.z + 1.0
    floor = 0.04 * (hi.z - lo.z)

    def height(x, y):
        p, _ = probe.hit((x, y, above), (0, 0, -1), far=above + 1.0)
        if p is None or p.z < floor:
            return None
        z = p.z
        if cap is not None and cap(x, y) is not None:
            z = min(z, cap(x, y))
        return z

    h = [[height(x, y) for y in ys] for x in xs]
    kept = [[all(h[i + di][j + dj] is not None for di in (0, 1) for dj in (0, 1)) for j in range(ny)] for i in range(nx)]
    b = Builder()
    pt = lambda i, j: (float(xs[i]), float(ys[j]), float(h[i][j]))
    centre = Vector(((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, 0.0))
    for i in range(nx):
        for j in range(ny):
            if not kept[i][j]:
                continue
            cx, cy = (xs[i] + xs[i + 1]) / 2, (ys[j] + ys[j + 1]) / 2
            _, rgb = probe.hit((cx, cy, above), (0, 0, -1), far=above + 1.0)
            mat = classify(rgb if rgb is not None else np.full(3, 0.5), None, None)
            a, bb, c, d = pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1)
            # Split along the diagonal whose ends differ least in height (the flatter pair of facets).
            if abs(a[2] - c[2]) <= abs(bb[2] - d[2]):
                b.face([a, bb, c], mat)
                b.face([a, c, d], mat)
            else:
                b.face([a, bb, d], mat)
                b.face([bb, c, d], mat)
            # Walls where the next cell is not kept: down to the ground, facing out.
            for (ni, nj), (p0, p1) in (((i, j - 1), (a, bb)), ((i + 1, j), (bb, c)), ((i, j + 1), (c, d)), ((i - 1, j), (d, a))):
                if 0 <= ni < nx and 0 <= nj < ny and kept[ni][nj]:
                    continue
                mid = Vector(((p0[0] + p1[0]) / 2, (p0[1] + p1[1]) / 2, min(p0[2], p1[2]) / 2))
                out = Vector((mid.x - (cx), mid.y - (cy), 0.0)).normalized()
                _, wrgb = probe.hit(mid + out * 3.0, -out, far=6.0)
                wmat = classify(wrgb if wrgb is not None else np.full(3, 0.5), None, None)
                b.face([p0, (p0[0], p0[1], 0.0), (p1[0], p1[1], 0.0), p1], wmat)
    probe.free()
    ob_fit = b.finish(name, col, recalc=False)
    # Faces outward: tops up, walls away from their cell (built so; checked against the centre line).
    bm = bmesh.new()
    bm.from_mesh(ob_fit.data)
    bm.normal_update()
    flip = [f for f in bm.faces if (abs(f.normal.z) > 0.3 and f.normal.z < 0.0)]
    bmesh.ops.reverse_faces(bm, faces=flip)
    bm.to_mesh(ob_fit.data)
    bm.free()
    return ob_fit


def ludo_model(name, col, glb, far_builder, faces, palette, body="Side", fit="y", turn=0.0, cut=None, deck_z=None,
               voxel=0.035, thin=(), grid=None, cap=None, root=None):
    """`name` from the Ludo mesh `glb`, replacing `far_builder(col)`'s model, which becomes `<name>_far`.

    fit: "y" scales the mesh to the old model's length, "z" to its height (trees, towers). turn: degrees
    about Z after the mesh's long axis is laid along Y (to bring its front to -Y). cut(centre) -> bool
    drops the faces it is true for (after fitting). palette: the named colours faces may take besides
    `body`."""
    far = far_builder(col)
    path = os.path.join(root or ROOT, glb)
    if not os.path.exists(path):
        print(f"{name}: no Ludo mesh at {glb}, keeping the procedural model")
        return far
    flo, fhi = ludo_import.bounds(far)
    far.name = far.data.name = f"{name}_far"
    ob = ludo_import.load(path)
    if fit == "y":
        # Its long axis along Y: the principal axis of its vertices in plan (a model can come out lying
        # diagonally, as the concept's three-quarter view had it).
        xy = np.array([(v.co.x, v.co.y) for v in ob.data.vertices])
        xy -= xy.mean(axis=0)
        w, vec = np.linalg.eigh(xy.T @ xy)
        major = vec[:, np.argmax(w)]
        ob.data.transform(Matrix.Rotation(math.atan2(major[0], major[1]), 4, "Z"))
    if turn:
        ob.data.transform(Matrix.Rotation(math.radians(turn), 4, "Z"))
    lo, hi = ludo_import.bounds(ob)
    s = (fhi.z - flo.z) / (hi.z - lo.z) if fit == "z" else (fhi.y - flo.y) / (hi.y - lo.y)
    ob.data.transform(Matrix.Scale(s, 4))
    lo, hi = ludo_import.bounds(ob)
    ob.data.transform(Matrix.Translation(((flo.x + fhi.x - lo.x - hi.x) / 2, (flo.y + fhi.y - lo.y - hi.y) / 2, -lo.z)))
    if deck_z is not None:
        # Stretched up or down so its deck is at deck_z (the game's own deck sits on it).
        ob.data.transform(Matrix.Diagonal((1.0, 1.0, deck_z / _deck_height(ob), 1.0)))
    if cut is not None:
        ludo_import.delete_faces(ob, lambda c: not cut(c))
    paint = _paint(ob)
    choices = [(body, paint)] + [(m, np.asarray(COLOURS[m])) for m in palette]

    def classify(rgb, centre, normal):
        lin = _linear(rgb)
        return min(choices, key=lambda m: float(np.sum((lin - m[1]) ** 2)))[0]

    if grid is not None:
        # Fitted (fit_from_above): the Ludo mesh measured, not kept.
        fitted = fit_from_above(name + ".fit", col, ob, grid, classify, cap=cap)
        me = ob.data
        bpy.data.objects.remove(ob)
        bpy.data.meshes.remove(me)
        ob = fitted
        ob.name = ob.data.name = name
    else:
        # Rebuilt as one closed surface with voxels `voxel` of its size, then collapsed to the budget
        # (reads as lumpy rock at vehicle budgets: kept for larger ones).
        size = max(fhi.x - flo.x, fhi.y - flo.y, fhi.z - flo.z)
        ludo_import.decimate_recoloured(ob, faces, voxel * size)
        lo, _ = ludo_import.bounds(ob)
        ob.data.transform(Matrix.Translation((0.0, 0.0, -lo.z)))
        ludo_import.flatten(ob, classify, material, name)
    # Thin parts the voxels melt (barrels, guns, missiles, masts): the old model's, by material.
    if thin:
        _copy_faces(far, ob, set(thin))
    for c in list(ob.users_collection):
        c.objects.unlink(ob)
    col.objects.link(ob)
    return ob


class LudoRef:
    """A Ludo mesh laid where the procedural model `far` is (long axis along Y, scaled to its length,
    centred, on the ground; `turn` degrees more about Z to bring its front to -Y), to measure a fitted
    model from: heights from above, widths from the side, and colours, snapped to `body` (the mesh's own
    paint) or the nearest of `palette`."""

    def __init__(self, glb, far, palette, body="Side", turn=0.0, deck_z=None, fit="y", axis="y", root=None):
        """fit: scale to the old model's length along Y ("y"), its width along X ("x") or its height
        ("z"); axis: lay the mesh's long axis along Y ("y"), X ("x"), or leave it ("none": round
        things)."""
        flo, fhi = ludo_import.bounds(far)
        ob = ludo_import.load(os.path.join(root or ROOT, glb))
        if axis != "none":
            xy = np.array([(v.co.x, v.co.y) for v in ob.data.vertices])
            xy -= xy.mean(axis=0)
            w, vec = np.linalg.eigh(xy.T @ xy)
            major = vec[:, np.argmax(w)]
            ob.data.transform(Matrix.Rotation(math.atan2(major[0], major[1]) + (math.pi / 2 if axis == "x" else 0.0), 4, "Z"))
        if turn:
            ob.data.transform(Matrix.Rotation(math.radians(turn), 4, "Z"))
        lo, hi = ludo_import.bounds(ob)
        k = {"y": (fhi.y - flo.y) / (hi.y - lo.y), "x": (fhi.x - flo.x) / (hi.x - lo.x), "z": (fhi.z - flo.z) / (hi.z - lo.z)}[fit]
        ob.data.transform(Matrix.Scale(k, 4))
        lo, hi = ludo_import.bounds(ob)
        ob.data.transform(Matrix.Translation(((flo.x + fhi.x - lo.x - hi.x) / 2, (flo.y + fhi.y - lo.y - hi.y) / 2, -lo.z)))
        if deck_z is not None:
            # Stretched up or down so its deck is at deck_z (a carrier's, under the game's own deck).
            ob.data.transform(Matrix.Diagonal((1.0, 1.0, deck_z / _deck_height(ob), 1.0)))
        self.ob = ob
        self.lo, self.hi = ludo_import.bounds(ob)
        self.probe = ludo_import.Probe(ob)
        paint = _paint(ob)
        self.choices = [(body, paint)] + [(m, np.asarray(COLOURS[m])) for m in palette]

    def down(self, x, y):
        """The height of the mesh at (x, y), from above; None if a ray there misses."""
        top = self.hi.z + 1.0
        p, _ = self.probe.hit((x, y, top), (0, 0, -1), far=top + 1.0)
        return p.z if p is not None else None

    def inward(self, y, z, side=1):
        """|x| where a level ray from the side (+X for side 1) at (y, z) first meets the mesh."""
        x0 = (self.hi.x + 1.0) * side
        p, _ = self.probe.hit((x0, y, z), (-side, 0, 0), far=abs(x0) * 2)
        return abs(p.x) if p is not None else None

    def colour(self, point, direction):
        """The named colour the mesh has where a ray from `point` along `direction` meets it."""
        _, rgb = self.probe.hit(point, direction, far=200.0)
        lin = _linear(rgb if rgb is not None else np.full(3, 0.5))
        return min(self.choices, key=lambda m: float(np.sum((lin - m[1]) ** 2)))[0]

    def radius(self, z, n=8):
        """The mesh's mean radius at height z about the vertical through its centre (level rays in from
        n directions)."""
        cx, cy = (self.lo.x + self.hi.x) / 2, (self.lo.y + self.hi.y) / 2
        far = 2.0 * max(self.hi.x - self.lo.x, self.hi.y - self.lo.y) + 1.0
        rs = []
        for k in range(n):
            a = 2 * math.pi * k / n
            d = Vector((math.cos(a), math.sin(a), 0.0))
            p, _ = self.probe.hit(Vector((cx, cy, z)) + d * far, -d, far=far)
            if p is not None:
                rs.append(math.hypot(p.x - cx, p.y - cy))
        return float(np.mean(rs)) if rs else 0.0

    def heights(self, nx=24, ny=48):
        """Heights on a grid over the mesh: a list of (x, y, z) where rays hit."""
        out = []
        for x in np.linspace(self.lo.x, self.hi.x, nx):
            for y in np.linspace(self.lo.y, self.hi.y, ny):
                z = self.down(x, y)
                if z is not None:
                    out.append((x, y, z))
        return out

    def free(self):
        self.probe.free()
        me = self.ob.data
        bpy.data.objects.remove(self.ob)
        bpy.data.meshes.remove(me)


def _far(builder, col, name):
    """The procedural model, kept as `name`'s far model."""
    far = builder(col)
    far.name = far.data.name = f"{name}_far"
    return far


def tracked_body(b, r, hull_mat):
    """A tracked vehicle's hull (its side silhouette swept across its width) and tracks, measured off
    `r`; returns (deck height, hull half-width, front y, back y, the height grid)."""
    lo, hi = r.lo, r.hi
    pts = np.array(r.heights())
    half = (hi.x - lo.x) / 2
    outer = pts[np.abs(pts[:, 0]) > 0.8 * half]
    track_top = float(np.percentile(outer[:, 2], 60))
    mid = pts[np.abs(pts[:, 0]) < 0.45 * half]
    deck = float(np.percentile(mid[:, 2], 35))
    ws = [r.inward(y, deck - 0.15) for y in np.linspace(lo.y + 2, hi.y - 2, 5)]
    hull_half = float(np.median([w for w in ws if w])) if any(ws) else 0.75 * half
    hull_half = min(hull_half, 0.85 * half)
    line = [(y, r.down(0.5 * hull_half, y)) for y in np.linspace(lo.y, hi.y, 40)]
    body = [(y, z) for y, z in line if z is not None and z > 0.45 * deck]
    y_front, y_back = body[0][0], body[-1][0]
    nose = deck * 0.45
    b.prism_x([(y_front, nose), (y_front + 0.75 * (deck - nose), deck), (y_back - 0.4, deck), (y_back, deck * 0.7), (y_back, 0.5),
               (y_front + 0.8, 0.5)], -hull_half, hull_half, hull_mat)
    for sx in (-1, 1):
        x0, x1 = sorted((sx * hull_half, sx * half))
        b.prism_x([(y_front + 0.2, track_top * 0.55), (y_front + 0.9, 0.0), (y_back - 0.9, 0.0), (y_back - 0.1, track_top * 0.55),
                   (y_back - 0.4, track_top), (y_front + 0.5, track_top)], x0, x1, "Track")
    return deck, hull_half, y_front, y_back, pts


def raised(pts, above, xlim):
    """The grid points standing more than `above` high within |x| < xlim: (centre x, centre y, radius
    as a disc of their area, height near their top), or None."""
    sel = pts[(pts[:, 2] > above) & (np.abs(pts[:, 0]) < xlim)]
    if len(sel) < 3:
        return None
    xs, ys = np.unique(pts[:, 0]), np.unique(pts[:, 1])
    cell = (xs[1] - xs[0]) * (ys[1] - ys[0])
    return float(np.median(sel[:, 0])), float(np.median(sel[:, 1])), math.sqrt(len(sel) * cell / math.pi), float(np.percentile(sel[:, 2], 85))


def barrel(b, x, z, y0, y1, r=0.14, mat="Metal", pitch=0.0):
    """A square barrel along -Y from y0 (its root) to y1, raised `pitch` degrees."""
    s = b.count()
    b.prism_y([(x - r, z - r), (x + r, z - r), (x + r, z + r), (x - r, z + r)], y1 - y0, 0.0, mat)
    b.transform(Matrix.Translation((0, y0, 0)) @ Matrix.Translation((0, 0, z)) @ Matrix.Rotation(math.radians(pitch), 4, "X")
                @ Matrix.Translation((0, 0, -z)), s)


def apc_fit(col, root=None):
    """The APC: a tracked hull with its sloped front, a cupola where the mesh has one, its gun."""
    far = _far(apc, col, "unit.apc")
    r = LudoRef(os.path.join(LUDO_UNITS, "apc", "apc-1.glb"), far, ["Dark", "Track", "Metal"], root=root)
    b = Builder()
    deck, hull_half, y_front, y_back, pts = tracked_body(b, r, "Side")
    cup = raised(pts, deck + 0.25, 0.6 * hull_half)
    if cup:
        cx, cy, rad, top = cup
        rad = min(rad, 1.1)
        b.frustum((cx, cy, deck), rad, rad * 0.8, max(top - deck, 0.5), 6, "Side")
        barrel(b, cx, deck + 0.75 * (top - deck), cy - rad * 0.6, cy - rad - 2.2, r=0.09)
    r.free()
    return b.finish("unit.apc", col)


def aa_fit(col, root=None):
    """The AA gun: a tracked hull, its boxy turret where the mesh's is, four cannons up at 40 degrees."""
    far = _far(aa, col, "unit.aa")
    r = LudoRef(os.path.join(LUDO_UNITS, "aa", "aa-1.glb"), far, ["Dark", "Track", "Metal"], root=root)
    b = Builder()
    deck, hull_half, y_front, y_back, pts = tracked_body(b, r, "Side")
    tur = raised(pts, deck + 0.3, 0.8 * hull_half)
    cx, cy, rad, top = tur if tur else (0.0, 0.0, 1.5, deck + 1.4)
    side = min(rad, 0.8 * hull_half)
    b.box((cx - side, cy - side, deck), (cx + side, cy + side, top), "Side")
    for gx in (-0.45, -0.15, 0.15, 0.45):
        barrel(b, cx + gx * side * 1.6, top - 0.35, cy - side * 0.8, cy - side * 0.8 - 3.2, r=0.08, pitch=40.0)
    r.free()
    return b.finish("unit.aa", col)


def wheeled_body(b, r, cab_frac, cab_mat, bed_mat):
    """A wheeled vehicle's cab (the front `cab_frac` of its length, with a windscreen) and bed, on three
    axles, measured off `r`; returns (bed top, half-width, bed's front y, back y)."""
    lo, hi = r.lo, r.hi
    half = (hi.x - lo.x) / 2
    y_cab = lo.y + cab_frac * (hi.y - lo.y)
    cab_h = [z for z in (r.down(0.0, y) for y in np.linspace(lo.y + 0.3, y_cab - 0.3, 6)) if z]
    bed_h = [z for z in (r.down(0.0, y) for y in np.linspace(y_cab + 0.5, hi.y - 0.3, 8)) if z]
    cab_top = float(np.percentile(cab_h, 80)) if cab_h else 0.75 * hi.z
    bed_top = float(np.percentile(bed_h, 60)) if bed_h else 0.6 * hi.z
    wheel = 0.16 * hi.z + 0.35
    chassis = wheel * 1.2
    w = 0.92 * half
    # The cab, its windscreen sloped back, and the glass.
    b.prism_x([(lo.y, chassis), (lo.y + 0.2, cab_top * 0.62), (lo.y + 0.75, cab_top), (y_cab - 0.1, cab_top), (y_cab - 0.1, chassis)],
              -w * 0.92, w * 0.92, cab_mat)
    b.face([(-w * 0.85, lo.y + 0.23, cab_top * 0.66), (w * 0.85, lo.y + 0.23, cab_top * 0.66),
            (w * 0.8, lo.y + 0.7, cab_top * 0.96), (-w * 0.8, lo.y + 0.7, cab_top * 0.96)], "Glass")
    b.box((-w, y_cab + 0.1, chassis), (w, hi.y, bed_top), bed_mat)
    b.box((-0.6 * w, lo.y + 0.3, wheel * 0.7), (0.6 * w, hi.y - 0.2, chassis), "Dark", faces=set())
    for y in (lo.y + 1.2, hi.y - 2.6, hi.y - 1.0):
        for sx in (-1, 1):
            b.box((sx * w - (0.55 if sx > 0 else -0.0), y - wheel, 0.0), (sx * w + (0.0 if sx > 0 else 0.55), y + wheel, 2 * wheel), "Track")
    return bed_top, w, y_cab, hi.y


def truck_fit(col, root=None):
    """The truck: its cab and its covered load, the colours the mesh has there, on six wheels."""
    far = _far(truck, col, "unit.truck")
    r = LudoRef(os.path.join(LUDO_UNITS, "truck", "truck-1.glb"), far, ["Dark", "Track", "Metal", "Olive"], root=root)
    b = Builder()
    wheeled_body(b, r, 0.3, "Side", "Olive")
    r.free()
    return b.finish("unit.truck", col)


def sam_fit(col, root=None):
    """The SAM launcher: a cab, a flat bed, four missiles on a launcher raised 25 degrees."""
    far = _far(sam, col, "unit.sam")
    r = LudoRef(os.path.join(LUDO_UNITS, "sam", "sam-1.glb"), far, ["Dark", "Track", "Metal", "Bright"], root=root)
    b = Builder()
    lo, hi = r.lo, r.hi
    bed_top, w, y0, y1 = wheeled_body(b, r, 0.28, "Side", "Side")
    # The bed is low: the missiles (white, as the mesh's) above it, angled up towards the front.
    base = min(bed_top, 0.45 * hi.z)
    for x in (-0.45 * w, 0.45 * w):
        for dz in (0.0, 0.7):
            s = b.count()
            b.box((x - 0.28, -3.4, dz), (x + 0.28, 3.4, dz + 0.56), "Bright")
            b.transform(Matrix.Translation((0, (y0 + y1) / 2 + 0.4, base + 0.9)) @ Matrix.Rotation(math.radians(-25), 4, "X"), s)
    r.free()
    return b.finish("unit.sam", col)


def ship_fit(name, col, far_builder, glb, body="Side", turn=0.0, deck_cap=None, stations=12, island=None, root=None):
    """A ship fitted to its Ludo mesh: a hull lofted through its half-widths at `stations` stations
    (narrower at the waterline, a point at the bow), then the superstructure as blocks wherever the mesh
    stands above the deck (a block for each run of similar rows), and a mast at its highest point.
    deck_cap: the hull's deck there (a carrier's, under the game's own deck); island: a block region
    the x the superstructure (an island) is moved to, centred there."""
    far = _far(far_builder, col, name)
    r = LudoRef(glb, far, ["Dark", "Metal", "Glass", "DeckGrey"], body=body, turn=turn, deck_z=deck_cap, root=root)
    lo, hi = r.lo, r.hi
    b = Builder()
    pts = np.array(r.heights(24, 80))
    half = (hi.x - lo.x) / 2
    # The deck: the most common height over the middle third of the beam.
    mid = pts[np.abs(pts[:, 0]) < half / 3, 2]
    hist, edges = np.histogram(mid, bins=40)
    deck = float(edges[np.argmax(hist)] + (edges[1] - edges[0]) / 2) if deck_cap is None else deck_cap
    # The hull: half-widths just under the deck at each station; the bow (front, -Y) a point.
    ys = np.linspace(lo.y, hi.y, stations + 1)[1:]
    widths = []
    for y in ys:
        w = [r.inward(y, deck * 0.8, s) for s in (1, -1)]
        widths.append(max([v for v in w if v] or [0.3 * half]))
    hull_mat = body
    bow = (0.0, lo.y, deck)
    rings = [[(-w, y, deck), (w, y, deck), (0.75 * w, y + 0.0, 0.0), (-0.75 * w, y, 0.0)] for w, y in zip(widths, ys)]
    first = rings[0]
    b.face([bow, first[1], first[0]], "DeckGrey")
    b.face([bow, first[2], first[1]], hull_mat)
    b.face([bow, first[0], first[3]], hull_mat)
    b.face([bow, first[3], first[2]], hull_mat)
    for r0, r1 in zip(rings, rings[1:]):
        b.face([r0[0], r0[1], r1[1], r1[0]], "DeckGrey")
        b.face([r0[1], r0[2], r1[2], r1[1]], hull_mat)
        b.face([r0[3], r0[0], r1[0], r1[3]], hull_mat)
        b.face([r0[2], r0[3], r1[3], r1[2]], hull_mat)
    last = rings[-1]
    b.face([last[3], last[2], last[1], last[0]], hull_mat)
    # The superstructure: per row of the grid along the length, what stands over the deck.
    up = deck + max(0.6, 0.06 * (hi.z - deck))
    shift = 0.0
    if island is not None:
        # The island where the game's deck leaves room for it (centred at x = `island`, starboard): the
        # mesh's raised points moved across there.
        high = pts[pts[:, 2] > up]
        if len(high):
            shift = island - float(np.median(high[:, 0]))
            pts = pts + np.array([shift, 0.0, 0.0]) * (pts[:, 2:3] > up)
    rows = []
    for y in np.unique(pts[:, 1]):
        row = pts[(pts[:, 1] == y) & (pts[:, 2] > up)]
        if len(row) >= 2:
            rows.append((float(y), float(row[:, 0].min()), float(row[:, 0].max()), float(np.percentile(row[:, 2], 70))))
    blocks = []
    for y, x0, x1, z in rows:
        if blocks:
            by0, by1, bx0, bx1, bz, n = blocks[-1]
            if y - by1 < 1.5 * (hi.y - lo.y) / 79 and abs(z - bz) < 0.22 * (bz - deck) and abs(x0 - bx0) + abs(x1 - bx1) < 0.4 * half:
                blocks[-1] = (by0, y, min(bx0, x0), max(bx1, x1), (bz * n + z) / (n + 1), n + 1)
                continue
        blocks.append((y, y, x0, x1, z, 1))
    for y0, y1, x0, x1, z, n in blocks:
        dy = (hi.y - lo.y) / 79 / 2
        mat = r.colour(((x0 + x1) / 2 - shift, (y0 + y1) / 2, hi.z + 1), (0, 0, -1))
        mat = "Glass" if mat == "Glass" else ("Dark" if mat == "Dark" else body if mat in (body, "DeckGrey") else mat)
        b.box((x0, y0 - dy, deck), (x1, y1 + dy, z), mat)
    # The mast: the highest point, if well above the blocks.
    top = pts[np.argmax(pts[:, 2])]
    if blocks and top[2] > max(z for *_, z, _ in blocks) + 1.5:
        mx, my, mz = top
        base = max((z for y0, y1, x0, x1, z, n in blocks if y0 - 1 <= my <= y1 + 1), default=deck)
        b.box((mx - 0.15, my - 0.15, base), (mx + 0.15, my + 0.15, mz), "Metal")
    r.free()
    print(f"{name} fit: deck {deck:.2f}, {len(blocks)} blocks, hull {len(rings)} stations, island moved {shift:.1f} m")
    return b, deck, lo, hi


def gunboat_fit(col, root=None):
    b, deck, lo, hi = ship_fit("unit.gunboat", col, gunboat, os.path.join(LUDO_UNITS, "gunboat", "gunboat-1.glb"), root=root)
    # The bow gun: a small turret a quarter of the way back, its barrel forward.
    y = lo.y + 0.22 * (hi.y - lo.y)
    b.frustum((0, y, deck), 0.8, 0.6, 0.7, 6, "Side")
    barrel(b, 0.0, deck + 0.45, y - 0.5, y - 3.0, r=0.1)
    return b.finish("unit.gunboat", col)


def missile_boat_fit(col, root=None):
    b, deck, lo, hi = ship_fit("unit.missile_boat", col, lambda c: gunboat(c, missiles=True),
                               os.path.join(LUDO_UNITS, "missile_boat", "missile_boat-1.glb"), turn=180.0, root=root)
    return b.finish("unit.missile_boat", col)


def destroyer_fit(col, root=None):
    b, deck, lo, hi = ship_fit("unit.destroyer", col, destroyer, os.path.join(LUDO_UNITS, "destroyer", "destroyer-1.glb"),
                               body="Hull", stations=16, root=root)
    # The bow turret's gun.
    y = lo.y + 0.2 * (hi.y - lo.y)
    barrel(b, 0.0, deck + 1.6, y - 1.0, y - 7.0, r=0.2)
    return b.finish("unit.destroyer", col)


def carrier_fit(col, root=None):
    """The carrier's hull to the game's deck (`unit.deck` sits on it at 18.6 m) and its island."""
    b, deck, lo, hi = ship_fit("unit.carrier", col, carrier, os.path.join(LUDO_UNITS, "carrier", "carrier-1.glb"),
                               body="Hull", deck_cap=18.6, stations=14, island=27.0 - 6.5, root=root)
    return b.finish("unit.carrier", col)


def tank_fit(col, root=None):
    """The tank fitted to its Ludo mesh: a hull swept from its side silhouette, tracks, an eight-sided
    turret where the mesh's turret is, and the barrel to the mesh's front; the old tank is its far
    model."""
    far = tank(col)
    far.name = far.data.name = "unit.tank_far"
    r = LudoRef(os.path.join(LUDO_UNITS, "tank", "tank-1.glb"), far, ["Dark", "Track", "Metal"], root=root)
    lo, hi = r.lo, r.hi
    pts = np.array(r.heights())
    half = (hi.x - lo.x) / 2
    # The tracks: the outer fifth each side, as high as the mesh is there.
    outer = pts[np.abs(pts[:, 0]) > 0.8 * half]
    track_top = float(np.percentile(outer[:, 2], 60))
    # The hull's deck: the middle, below the turret (the lower 60% of its heights there).
    mid = pts[np.abs(pts[:, 0]) < 0.45 * half]
    deck = float(np.percentile(mid[:, 2], 35))
    # The turret: what stands well above the deck, but for the barrel's thin line.
    tur = pts[(pts[:, 2] > deck + 0.18 * (hi.z - deck)) & (np.abs(pts[:, 0]) < 0.6 * half)]
    cx, cy = float(np.median(tur[:, 0])), float(np.median(tur[:, 1]))
    cell = ((hi.x - lo.x) / 23) * ((hi.y - lo.y) / 47)
    radius = math.sqrt(len(tur) * cell / math.pi)
    tur_top = float(np.percentile(tur[:, 2], 85))
    # The hull's width at the deck, and its length from its side silhouette (off the barrel's line).
    hull_half = np.median([r.inward(y, deck - 0.15) for y in np.linspace(lo.y + 2, hi.y - 2, 5) if r.inward(y, deck - 0.15)])
    line = [(y, r.down(0.5 * hull_half, y)) for y in np.linspace(lo.y, hi.y, 40)]
    body = [(y, z) for y, z in line if z is not None and z > 0.45 * deck]
    y_front, y_back = body[0][0], body[-1][0]
    b = Builder()
    paint = r.colour((0, cy, hi.z + 1), (0, 0, -1))
    hull_mat = r.colour((0.5 * hull_half, (y_front + y_back) / 2, hi.z + 1), (0, 0, -1))
    track_mat = "Track"     # (the mesh's tracks are its baked shading's black: the game's track colour)
    # The hull: its side profile (glacis at the front, the deck, the rear), swept across its width.
    nose = deck * 0.45
    profile = [(y_front, nose), (y_front + 0.25 * (deck - nose) * 3, deck), (y_back - 0.4, deck), (y_back, deck * 0.7), (y_back, 0.5),
               (y_front + 0.8, 0.5)]
    b.prism_x([(y, z) for y, z in profile], -hull_half, hull_half, hull_mat)
    # The tracks: to the mesh's full width, sloped up at both ends.
    for sx in (-1, 1):
        x0, x1 = sorted((sx * hull_half, sx * half))
        b.prism_x([(y_front + 0.2, track_top * 0.55), (y_front + 0.9, 0.0), (y_back - 0.9, 0.0), (y_back - 0.1, track_top * 0.55),
                   (y_back - 0.4, track_top), (y_front + 0.5, track_top)], x0, x1, track_mat)
    # The turret, and the barrel from its front to the mesh's (the barrel the Ludo mesh had).
    b.frustum((cx, cy, deck), radius, radius * 0.78, tur_top - deck, 8, paint, phase=math.pi / 8)
    bz = deck + 0.55 * (tur_top - deck)
    b.prism_y([(cx - 0.14, bz - 0.14), (cx + 0.14, bz - 0.14), (cx + 0.14, bz + 0.14), (cx - 0.14, bz + 0.14)], lo.y, cy - radius * 0.7, "Metal")
    r.free()
    print(f"tank fit: deck {deck:.2f} track {track_top:.2f} turret ({cx:.2f}, {cy:.2f}) r {radius:.2f} top {tur_top:.2f} hull +-{hull_half:.2f} y {y_front:.2f}..{y_back:.2f}")
    return b.finish("unit.tank", col)


LUDO_SCENE = lambda k: os.path.join(LUDO_SCENERY, k, f"{k}-1.glb")


def tree_fit(col, root=None):
    """The tree (about 40 faces: trees are the most of the scenery): a trunk and three stacked cones,
    sized from the Ludo tree's crown at their heights."""
    far = tree(col)                                   # measured against, then dropped: the far tree is tree_far
    r = LudoRef(LUDO_SCENE("tree"), far, ["Foliage", "Foliage2", "Trunk"], body="Foliage", fit="z", axis="none", root=root)
    bpy.data.objects.remove(far)
    h = r.hi.z
    zs = np.linspace(0.02 * h, 0.98 * h, 40)
    rad = [r.radius(z) for z in zs]
    trunk_r = max(0.25, float(np.median([x for z, x in zip(zs, rad) if z < 0.15 * h and x > 0] or [0.4])))
    crown = next((z for z, x in zip(zs, rad) if x > 2.5 * trunk_r), 0.2 * h)
    b = Builder()
    b.frustum((0, 0, 0), trunk_r, trunk_r * 0.8, crown + 0.5, 5, "Trunk", top=False)
    span = h - crown
    for i, (z0, mat) in enumerate(((crown, "Foliage"), (crown + 0.3 * span, "Foliage"), (crown + 0.58 * span, "Foliage2"))):
        base = max((x for z, x in zip(zs, rad) if z0 <= z <= z0 + 0.15 * span), default=2.0 * trunk_r)
        b.frustum((0, 0, z0), base * 1.05, 0.0, h - z0 if i == 2 else 0.5 * span, 6, mat, bottom=(i == 0), phase=0.5 * i)
    r.free()
    return b.finish("scenery.tree", col)


def house_fit(col, root=None):
    """The house: walls to the Ludo house's eaves, a gabled roof to its ridge with an overhang, a door
    and two windows at the front (-Y)."""
    far = _far(house, col, "scenery.house")
    r = LudoRef(LUDO_SCENE("house"), far, ["Wall", "Roof", "Trunk", "Glass"], body="Wall", fit="x", axis="x", root=root)
    lo, hi = r.lo, r.hi
    ridge = hi.z
    # The eaves: the height at the front edge of the roof (a ray down just inside the wall line).
    eave = r.down(0.0, lo.y + 0.08 * (hi.y - lo.y)) or 0.6 * ridge
    wx, wy = 0.9 * (hi.x - lo.x) / 2, 0.85 * (hi.y - lo.y) / 2
    wall = min(eave, 0.75 * ridge)
    b = Builder()
    wall_mat = r.colour((0, lo.y - 5, 0.4 * wall), (0, 1, 0))
    roof_mat = r.colour((0, 0, ridge + 1), (0, 0, -1))
    b.box((-wx, -wy, 0), (wx, wy, wall), "Wall", faces={"bottom", "top"})   # (a level ray meets a window or the door)
    ox, oy = (hi.x - lo.x) / 2, (hi.y - lo.y) / 2
    b.prism_x([(-oy, wall - 0.3), (oy, wall - 0.3), (0.0, ridge)], -ox, ox, "Roof", caps=False)   # (its tiles read as Wall)
    b.face([(-wx, -wy, wall), (-wx, wy, wall), (-wx, 0.0, ridge - 0.4)], "Wall")
    b.face([(wx, wy, wall), (wx, -wy, wall), (wx, 0.0, ridge - 0.4)], "Wall")
    b.face([(-1.2, -wy - 0.01, 0.0), (1.2, -wy - 0.01, 0.0), (1.2, -wy - 0.01, 0.62 * wall), (-1.2, -wy - 0.01, 0.62 * wall)], "Trunk")
    for x in (-0.6 * wx, 0.6 * wx):
        b.face([(x - 1.1, -wy - 0.01, 0.42 * wall), (x + 1.1, -wy - 0.01, 0.42 * wall), (x + 1.1, -wy - 0.01, 0.72 * wall),
                (x - 1.1, -wy - 0.01, 0.72 * wall)], "Glass")
    r.free()
    return b.finish("scenery.house", col)


def hangar_fit(col, root=None):
    """The hangar, open at the front (-Y) and hollow: a shell of arched roof plates with a darker lining,
    a back wall, the front wall as two piers and a lintel round the doorway, a floor slab and ribs inside.
    The arch, the doorway and the slab are measured from the Ludo hangar (an open one), and laid out to
    the old model's width, length and height: it stands where that did."""
    far = _far(hangar, col, "scenery.hangar")
    flo, fhi = ludo_import.bounds(far)
    palette = ["HangarRoof", "Concrete", "Wall", "Dark"]
    r = LudoRef(LUDO_SCENE("hangar"), far, palette, body="HangarRoof", fit="y", axis="y", root=root)

    def depth(ref, end):
        """How far a level ray goes into the mesh from its end at `end` (-1: -Y), a third of the way up."""
        y0 = (ref.lo.y - 5.0) if end < 0 else (ref.hi.y + 5.0)
        p, _ = ref.probe.hit((0.0, y0, 0.3 * ref.hi.z), (0, -end, 0), far=400.0)
        return abs(p.y - y0) if p is not None else 400.0

    if depth(r, 1) > depth(r, -1):
        # Its doorway was at the back: turned round.
        r.free()
        r = LudoRef(LUDO_SCENE("hangar"), far, palette, body="HangarRoof", fit="y", axis="y", turn=180.0, root=root)
    lo, hi = r.lo, r.hi
    mid = (lo.y + hi.y) / 2
    # The slab's top (the mesh at its very edge), and where the arch stands on it.
    slab = min(max(r.down(lo.x + 0.01 * (hi.x - lo.x), mid) or 0.0, 0.0), 0.06 * hi.z)
    half = max(abs(lo.x), hi.x)
    foot = next((x for x in np.linspace(half, 0.5 * half, 60) if (r.down(float(x), mid) or 0.0) > slab + 0.08 * hi.z), 0.95 * half)
    n = 8
    arch = [(float(x), max(r.down(float(x), mid) or slab, slab)) for x in np.linspace(-foot, foot, n + 1)]
    # The doorway: how wide the front is open a quarter of the way up, and how high in the middle.
    front = lo.y - 5.0
    opened = lambda x, z: (lambda p: p is None or p.y - lo.y > 0.15 * (hi.y - lo.y))(r.probe.hit((x, front, z), (0, 1, 0), far=400.0)[0])
    door = max([float(x) for x in np.linspace(0.0, foot, 40) if opened(float(x), slab + 0.25 * hi.z)] or [0.6 * foot])
    top = max([float(z) for z in np.linspace(slab, hi.z, 40) if opened(0.0, float(z))] or [0.7 * hi.z])
    r.free()

    # Laid out to the old model's size (the Ludo one is squatter and wider for its length).
    kx, kz = fhi.x / half, fhi.z / hi.z
    y0, y1 = flo.y, fhi.y
    s = max(slab * kz, 0.4)
    W, H = foot * kx, max(z for _, z in arch) * kz
    arch = [(x * kx, max(z * kz, s)) for x, z in arch]
    arch[0], arch[-1] = (-W, s), (W, s)

    def inset(t):
        """The arch `t` metres inside itself."""
        return [(x * (W - t) / W, s + (z - s) * (H - s - t) / (H - s)) for x, z in arch]

    def at(profile, x):
        """The height of `profile` at x."""
        for (x0, z0), (x1, z1) in zip(profile, profile[1:]):
            if x0 <= x <= x1:
                return z0 + (z1 - z0) * (x - x0) / (x1 - x0)
        return s

    b = Builder()
    # (The slab goes down into the ground as a foundation: the game stands the hangar on the highest
    # ground under it, so that none comes up through its floor, and on a slope this is what is seen
    # below it. `hangar`, the far model, has the same.)
    b.box((-fhi.x, y0, -HANGAR_FOUNDATION), (fhi.x, y1, s - 0.02), "Concrete")
    # (Each part is closed and touches no other at a vertex: `finish` welds what does, and a part is
    # turned outward by itself.)
    shell, lining, wall = 0.8, 0.25, 0.6
    for outer, inner, mat, ya, yb in [(arch, inset(shell), "HangarRoof", y0 + 0.3, y1 - 0.3),
                                      (inset(shell + 0.03), inset(shell + lining), "DeckGrey", y0 + 0.35, y1 - 0.35)]:
        for k in range(n):
            b.prism_y([outer[k], inner[k], inner[k + 1], outer[k + 1]], ya, yb, mat)
    room = inset(shell + lining + 0.04)
    # (The doorway is at least seven tenths of the height: the ribs of the Ludo one hide its top from a
    # level ray. And no wider than leaves the wall over it under the roof.)
    top = min(max(top * kz, 0.7 * H), 0.78 * H)
    door = min(door * kx, max(float(x) for x in np.linspace(0.3 * W, 0.9 * W, 60) if at(room, float(x)) > top + 1.2))
    b.prism_y([(x, z) for x, z in room], y1 - 0.4 - wall, y1 - 0.4, "Concrete")
    # The front wall round the doorway: a pier each side, and the lintel over it.
    left = [p for p in room if p[0] < -door] + [(-door, at(room, -door)), (-door, s)]
    right = [(door, s), (door, at(room, door))] + [p for p in room if p[0] > door]
    over = [(-door, top), (-door, at(room, -door))] + [p for p in room if -door < p[0] < door] + [(door, at(room, door)), (door, top)]
    for profile in (left, right, over):
        b.prism_y(profile, y0 + 0.4, y0 + 0.4 + wall, "Concrete")
    # Ribs inside, proud of the lining.
    ro, ri = inset(shell + lining + 0.05), inset(shell + lining + 0.75)
    for y in np.linspace(y0 + 0.2 * (y1 - y0), y1 - 0.2 * (y1 - y0), 3):
        for k in range(n):
            b.prism_y([ro[k], ri[k], ri[k + 1], ro[k + 1]], float(y) - 0.4, float(y) + 0.4, "Metal")
    # The floor inside: darker than the apron, as a floor in shade is.
    b.box((-(W - shell - lining - 0.1), y0 + 0.5, s - 0.01), (W - shell - lining - 0.1, y1 - 0.5, s + 0.05), "DeckGrey")
    return b.finish("scenery.hangar", col)


def tower_fit(col, root=None):
    """The control tower: its shaft, the glass cab where the Ludo tower's radius jumps, a roof and an
    antenna."""
    far = _far(tower, col, "scenery.tower")
    r = LudoRef(LUDO_SCENE("tower"), far, ["Concrete", "Glass", "Roof", "Dark", "Metal"], body="Concrete", fit="z", axis="none",
                root=root)
    h = r.hi.z
    zs = np.linspace(0.05 * h, 0.95 * h, 36)
    rad = [r.radius(z, 4) for z in zs]
    shaft = float(np.median([x for z, x in zip(zs, rad) if z < 0.5 * h and x > 0] or [3.0]))
    cab0 = next((z for z, x in zip(zs, rad) if z > 0.4 * h and x > 1.3 * shaft), 0.75 * h)
    cab_r = max(rad[k] for k in range(len(zs)) if zs[k] >= cab0)
    roof0 = cab0 + 0.65 * (h - cab0)
    b = Builder()
    b.box((-shaft, -shaft, 0), (shaft, shaft, cab0), "Concrete")
    b.frustum((0, 0, cab0), cab_r * 0.85, cab_r, roof0 - cab0, 8, "Glass", top=False, bottom=True, phase=math.pi / 8)
    b.frustum((0, 0, roof0), cab_r * 1.08, cab_r * 0.5, 0.15 * (h - cab0), 8, "Dark", phase=math.pi / 8)
    b.box((-0.1, -0.1, roof0), (0.1, 0.1, h), "Metal")
    r.free()
    return b.finish("scenery.tower", col)


def marker_fit(col, root=None):
    """The landing beacon: a base, a red and white post in two bands, the light on top."""
    far = _far(marker, col, "scenery.marker")
    h = ludo_import.bounds(far)[1].z
    b = Builder()
    b.frustum((0, 0, 0), 0.9, 0.7, 0.3, 4, "Concrete", phase=math.pi / 4)
    b.frustum((0, 0, 0.3), 0.35, 0.33, 0.45 * h, 4, "Roof", top=False, phase=math.pi / 4)
    b.frustum((0, 0, 0.3 + 0.45 * h), 0.33, 0.3, 0.3 * h, 4, "Bright", top=False, phase=math.pi / 4)
    b.frustum((0, 0, 0.3 + 0.75 * h), 0.45, 0.0, 0.3, 4, "Marker", phase=math.pi / 4)
    return b.finish("scenery.marker", col)


def radar_fit(col, root=None):
    """The radar station: its hut, a tapered mast to the dish's height, and the dish (as the old one,
    tilted 70 degrees) at the radius the Ludo dish has."""
    far = _far(radar, col, "unit.radar")
    r = LudoRef(LUDO_SCENE("radar"), far, ["Dark", "Metal", "Bright"], fit="z", axis="none", root=root)
    h = r.hi.z
    zs = np.linspace(0.05 * h, 0.95 * h, 30)
    rad = [r.radius(z, 4) for z in zs]
    hut = next((z for z, x in zip(zs, rad) if x < 0.6 * rad[0]), 0.3 * h)
    dish_r = max(1.5, max(rad[len(zs) // 2:]))
    hw = rad[0]
    b = Builder()
    b.box((-hw, -hw, 0), (hw, hw, hut), "Side")
    b.frustum((0, 0, hut), 0.9, 0.3, 0.8 * h - hut, 4, "Metal", phase=math.pi / 4)
    s = b.count()
    b.frustum((0, 0, -0.15), dish_r, dish_r, 0.3, 8, "Bright", bottom=True)
    b.transform(Matrix.Translation((0, 0.3, 0.8 * h + 0.6 * dish_r)) @ Matrix.Rotation(math.radians(70), 4, "X"), s)
    r.free()
    return b.finish("unit.radar", col)


def depot_fit(col, root=None):
    """The fuel depot: its tanks (the Ludo depot's pale parts, as horizontal cylinders where they lie)
    and its shed (the rest, a box)."""
    far = _far(depot, col, "unit.depot")
    r = LudoRef(LUDO_SCENE("depot"), far, ["Olive", "Concrete", "Dark"], body="Fuel", fit="y", axis="y", root=root)
    pts = np.array(r.heights(28, 40))
    mats = [r.colour((x, y, r.hi.z + 1), (0, 0, -1)) for x, y, z in pts]
    fuel = np.array([p for p, m in zip(pts, mats) if m == "Fuel" and p[2] > 0.3])
    shed = np.array([p for p, m in zip(pts, mats) if m == "Olive" and p[2] > 0.3])
    b = Builder()
    if len(fuel) >= 4:
        # Two tanks side by side along Y: split the fuel points at their middle in x.
        xm = float(np.median(fuel[:, 0]))
        for part in (fuel[fuel[:, 0] < xm], fuel[fuel[:, 0] >= xm]):
            if len(part) < 2:
                continue
            x, rad = float(part[:, 0].mean()), max(1.0, float(part[:, 2].max()) / 2)
            s = b.count()
            b.frustum((0, 0, 0), rad, rad, float(np.ptp(part[:, 1])) + 1.0, 8, "Fuel", bottom=True)
            b.transform(Matrix.Translation((x, float(part[:, 1].min()) - 0.5, rad)) @ Matrix.Rotation(math.radians(-90), 4, "X"), s)
    if len(shed) >= 2:
        b.box((float(shed[:, 0].min()), float(shed[:, 1].min()), 0), (float(shed[:, 0].max()), float(shed[:, 1].max()),
              float(np.percentile(shed[:, 2], 80))), "Side")
    r.free()
    return b.finish("unit.depot", col)


def bunker_fit(col, root=None):
    """The pillbox: octagonal walls to the Ludo bunker's slit, the dark slit, and its roof."""
    far = _far(bunker, col, "unit.bunker")
    r = LudoRef(LUDO_SCENE("bunker"), far, ["Concrete", "Dark"], body="Side", fit="x", axis="none", root=root)
    h = r.hi.z
    zs = np.linspace(0.05 * h, 0.95 * h, 24)
    rad = [r.radius(z) for z in zs]
    base = rad[0]
    slit = next((z for z, x in zip(zs, rad) if x < 0.85 * base and z > 0.3 * h), 0.55 * h)
    b = Builder()
    b.frustum((0, 0, 0), base, base * 0.95, slit, 8, "Concrete", top=False, phase=math.pi / 8)
    b.frustum((0, 0, slit), base * 0.85, base * 0.85, 0.12 * h, 8, "Dark", top=False, phase=math.pi / 8)
    b.frustum((0, 0, slit + 0.12 * h), base * 1.02, base * 0.5, h - slit - 0.12 * h, 8, "Side", phase=math.pi / 8)
    r.free()
    return b.finish("unit.bunker", col)


LAND = ["Dark", "Track", "Metal", "Glass", "Bright"]
SEA = ["Dark", "Metal", "Glass", "DeckGrey", "Bright"]


def carrier_deck_cut(centre):
    """The Ludo carrier's own flight deck (the game's is `unit.deck`, at 19.2 m, on the hull's 18.6):
    every face from just under it up, but the island to starboard (+X)."""
    return centre.z > 18.3 and centre.x < 27.0 - 13.0


def ludo_units(col, root):
    """The units remade with Ludo (`LUDO_UNITS/<kind>/<kind>-1.glb`), fitted from above
    (`fit_from_above`): a grid of nx x ny cells is about 2 nx ny + 4 (nx + ny) faces, plus the thin parts
    copied from the old model (a barrel 10 faces, a missile 12)."""
    g = lambda k: os.path.join(LUDO_UNITS, k, f"{k}-1.glb")
    ludo_model("unit.truck", col, g("truck"), truck, 250, LAND, grid=(5, 12), root=root)
    ludo_model("unit.apc", col, g("apc"), apc, 300, LAND, grid=(6, 12), thin=["Metal"], root=root)
    ludo_model("unit.tank", col, g("tank"), tank, 350, LAND, grid=(7, 13), thin=["Metal"], root=root)
    ludo_model("unit.aa", col, g("aa"), aa, 300, LAND, grid=(6, 11), thin=["Metal"], root=root)
    ludo_model("unit.sam", col, g("sam"), sam, 300, LAND, grid=(5, 11), thin=["Bright"], root=root)
    ludo_model("unit.gunboat", col, g("gunboat"), gunboat, 350, SEA, grid=(6, 14), thin=["Metal"], root=root)
    ludo_model("unit.missile_boat", col, g("missile_boat"), lambda c: gunboat(c, missiles=True), 350, SEA,
               grid=(5, 14), turn=180.0, thin=["Metal", "Bright"], root=root)
    ludo_model("unit.destroyer", col, g("destroyer"), destroyer, 700, SEA + ["Side"], body="Hull", grid=(7, 32),
               thin=["Metal"], root=root)
    # The carrier's own deck is the game's (`unit.deck`, on the hull's 18.6 m): its heights are capped
    # there, but the island's to starboard (+X).
    ludo_model("unit.carrier", col, g("carrier"), carrier, 800, SEA + ["Side"], body="Hull", deck_z=18.6,
               grid=(9, 30), cap=lambda x, y: 18.6 if x < 27.0 - 13.0 else None, thin=["Metal"], root=root)


# --- The helicopter -------------------------------------------------------------------------------------
# A Huey-like utility helicopter, shaped after a Ludo.ai image-to-3D mesh (assets/ludo/heli): its skin is
# re-lofted (rays out from the fuselage's axis at fixed stations, mirrored), so the flat-shaded faces come
# out regular, and each face takes the texture's colour there, snapped to the body, glass or dark. The fin,
# stabiliser, skids, mast and rotors are built here, measured off the same mesh. The rotors are child
# objects `<name>.rotor_main` and `<name>.rotor_tail`, their pivot at their origin, turning about their
# local Z.

LUDO_HELI = os.path.join("assets", "ludo", "heli", "heli_hero-1.glb")
HELI_LENGTH = 14.6  # nose to fin, metres (about 1.15x a UH-1's 12.8 m: units are big)

# Stations (metres along the Ludo mesh, nose at -7.3) and sides of the loft: the player's casts a sharp
# shadow; the gunships are units, drawn often.
HELI_DETAIL = {
    "player": dict(sides=16, stations=[-7.22, -7.0, -6.65, -6.2, -5.6, -4.9, -4.1, -3.3, -2.5, -1.7, -0.9, -0.2, 0.5, 1.2, 1.9,
                                       2.8, 3.8, 4.8, 5.5], tube=6),
    "gunship": dict(sides=10, stations=[-7.2, -6.8, -6.1, -5.0, -3.6, -2.2, -0.8, 0.5, 1.4, 2.8, 4.4, 5.5], tube=4),
}


def ludo_reference(root):
    """The Ludo helicopter, HELI_LENGTH long, centred on x, its skids on z = 0 (still in its own y)."""
    ob = ludo_import.load(os.path.join(root, LUDO_HELI))
    lo, hi = ludo_import.bounds(ob)
    ob.data.transform(Matrix.Scale(HELI_LENGTH / (hi.y - lo.y), 4))
    lo, hi = ludo_import.bounds(ob)
    ob.data.transform(Matrix.Translation((-(lo.x + hi.x) / 2, 0.0, -lo.z)))
    return ob


def heli_colour(rgb, body):
    lum = 0.3 * rgb[0] + 0.59 * rgb[1] + 0.11 * rgb[2]
    if lum < 0.085:
        return "Dark"
    if rgb[0] - rgb[2] < 0.025 and lum < 0.42:
        return "Glass"
    return body


def tube(b, pts, r, n, mat):
    """A tube of n sides through the points (a polyline), capped."""
    rings = []
    for i, p in enumerate(pts):
        p = Vector(p)
        d = (Vector(pts[min(i + 1, len(pts) - 1)]) - Vector(pts[max(i - 1, 0)])).normalized()
        u = d.orthogonal().normalized()
        v = d.cross(u)
        rings.append([p + r * (math.cos(2 * math.pi * (k + 0.5) / n) * u + math.sin(2 * math.pi * (k + 0.5) / n) * v) for k in range(n)])
    for a, c in zip(rings, rings[1:]):
        for k in range(n):
            b.face([a[k], a[(k + 1) % n], c[(k + 1) % n], c[k]], mat)
    b.face(list(reversed(rings[0])), mat)
    b.face(rings[-1], mat)


def blade(b, sx, r0, r1, c0, c1, th, mat):
    """A rotor blade along +X (sx 1) or -X from radius r0 to r1, chord c0 to c1, th thick, in the XY
    plane under z = 0: a closed, tapered slab."""
    top = [(r0 * sx, -c0 / 2, 0.0), (r1 * sx, -c1 / 2, 0.0), (r1 * sx, c1 / 2, 0.0), (r0 * sx, c0 / 2, 0.0)]
    bot = [(x, y, -th) for x, y, _ in top]
    for i in range(4):
        j = (i + 1) % 4
        b.face([top[i], top[j], bot[j], bot[i]], mat)
    b.face(top, mat)
    b.face(list(reversed(bot)), mat)


def blur_wedges(b, r0, r1, z, th, mat, half=math.radians(13.0), segs=2):
    """A rotor's blur at speed: for each blade (along +X and -X), a flat sector of the disc from radius
    r0 to r1, `half` either side of the blade (26 degrees in all: one frame's sweep at 4.4 rev/s and
    60 fps), th thick under z. Opaque, as everything on this GPU."""
    for base in (0.0, math.pi):
        angles = [base - half + 2 * half * k / segs for k in range(segs + 1)]
        ring = lambda r, a: (r * math.cos(a), r * math.sin(a))
        for a0, a1 in zip(angles, angles[1:]):
            (x0, y0), (x1, y1) = ring(r0, a0), ring(r0, a1)
            (x2, y2), (x3, y3) = ring(r1, a1), ring(r1, a0)
            b.face([(x0, y0, z), (x3, y3, z), (x2, y2, z), (x1, y1, z)], mat)
            b.face([(x0, y0, z - th), (x1, y1, z - th), (x2, y2, z - th), (x3, y3, z - th)], mat)


def helicopter(name, col, body="Side", root=None, detail="gunship"):
    """The helicopter (see above): about 14.6 m long, 16 m across the rotor; front towards -Y; the skids
    on z = 0, the origin at their middle."""
    d = HELI_DETAIL[detail]
    ref = ludo_reference(root or ROOT)
    probe = ludo_import.Probe(ref)
    b = Builder()
    # The skin: rings at the stations, a point at the nose; the boom carried on past the last station,
    # narrowing, into the fin.
    secs = [ludo_import.Section(probe, y, d["sides"]) for y in d["stations"]]
    last = secs[-1]
    for y, k in ((6.3, 0.92), (7.05, 0.8)):
        s = ludo_import.Section.__new__(ludo_import.Section)
        s.y, s.angle, s.colour = y, last.angle, last.colour
        s.centre = Vector((0.0, y, last.centre.z + 0.15 * (y - last.y)))
        s.radius = [r * k for r in last.radius]
        secs.append(s)
    n = d["sides"]
    for s0, s1 in zip(secs, secs[1:]):
        for k in range(n):
            mat = heli_colour(ludo_import.quad_colour(probe, s0, s1, k) if s1.y <= last.y else s0.colour[k], body)
            b.face([s0.point(k), s0.point(k + 1), s1.point(k + 1), s1.point(k)], mat)
    tip, _ = probe.hit(secs[0].centre, (0, -1, 0))
    tip = tip or secs[0].centre - Vector((0, 0.1, 0))
    for k in range(n):
        b.face([tip, secs[0].point(k + 1), secs[0].point(k)], heli_colour(secs[0].colour[k], body))
    b.face([secs[-1].point(k) for k in range(n)], body)
    # The fin (and the ventral fin under it), measured off the Ludo mesh's tail.
    fin = [(5.4, 3.2), (6.55, 5.45), (7.3, 5.5), (7.2, 3.1), (7.05, 2.25), (6.55, 2.3), (6.1, 2.75)]
    b.prism_x(fin, -0.13, 0.13, body)
    # The stabiliser: where rays from above find something wider than the boom.
    hits = []
    for y in np.arange(1.5, 7.3, 0.1):
        p, _ = probe.hit((0.75, y, 10.0), (0, 0, -1))
        if p is not None and 2.0 < p.z < 4.0:
            hits.append((y, p.z))
    if hits:
        y0, y1 = hits[0][0], hits[-1][0]
        z = sum(h[1] for h in hits) / len(hits)
        span = 0.75
        for x in np.arange(0.8, 3.0, 0.05):
            p, _ = probe.hit((x, (y0 + y1) / 2, 10.0), (0, 0, -1))
            if p is None or not 2.0 < p.z < 4.0:
                break
            span = x
        c0, c1 = y1 - y0, (y1 - y0) * 0.7
        b.face([(-span, y0 + (c0 - c1) / 2, z), (span, y0 + (c0 - c1) / 2, z), (span, y0 + c0 - (c0 - c1) / 2, z), (-span, y0 + c0 - (c0 - c1) / 2, z)], body)
        b.face([(-0.3, y0, z - 0.06), (0.3, y0, z - 0.06), (span, y0 + (c0 - c1) / 2, z), (-span, y0 + (c0 - c1) / 2, z)], body)
        b.face([(-span, y1 - (c0 - c1) / 2, z), (span, y1 - (c0 - c1) / 2, z), (0.3, y1, z - 0.06), (-0.3, y1, z - 0.06)], body)
    # Mast and swashplate.
    b.frustum((0.0, -1.8, 3.9), 0.2, 0.16, 1.1, 6, "Metal")
    b.frustum((0.0, -1.8, 4.65), 0.42, 0.36, 0.18, 8 if detail == "player" else 6, "Metal", bottom=True)
    # Skids: runners turned up at the front, two bowed cross tubes.
    t = d["tube"]
    for sx in (-1, 1):
        x = 2.25 * sx
        tube(b, [(x, 0.35, 0.09), (x, -4.5, 0.09), (x, -5.05, 0.2), (x, -5.35, 0.55)], 0.09, t, "Metal")
        for y in (-2.8, -0.55):
            tube(b, [(x, y, 0.09), (1.95 * sx, y, 0.55), (1.35 * sx, y, 0.95), (0.9 * sx, y, 1.05)], 0.07, t, "Metal")
    probe.free()
    bpy.data.objects.remove(ref)
    # From the Ludo mesh's y to ours: the skids' middle at the origin.
    shift = Matrix.Translation((0.0, 2.4, 0.0))
    b.transform(shift, 0)
    ob = b.finish(name, col)
    # The main rotor: two tapered blades, the hub and the stabiliser bar with its weights.
    rb = Builder()
    for sx in (-1, 1):
        blade(rb, sx, 0.3, 8.0, 0.6, 0.5, 0.07, "Rotor")
    rb.box((-0.45, -0.18, -0.15), (0.45, 0.18, 0.12), "Dark", faces=set())
    rb.box((-0.04, -1.5, 0.15), (0.04, 1.5, 0.2), "Dark", faces=set())
    for sy in (-1, 1):
        rb.box((-0.08, 1.3 * sy - 0.2, 0.12), (0.08, 1.3 * sy + 0.2, 0.24), "Dark", faces=set())
    rotor = rb.finish(f"{name}.rotor_main", col)
    rotor.parent = ob
    rotor.location = shift @ Vector((0.0, -1.8, 5.2))
    # Its blur at speed (`<name>.rotor_main_blur`, same pivot): the sectors and the same hub and bar.
    bb = Builder()
    blur_wedges(bb, 0.3, 8.0, 0.0, 0.05, "RotorBlur")
    bb.box((-0.45, -0.18, -0.15), (0.45, 0.18, 0.12), "Dark", faces=set())
    bb.box((-0.04, -1.5, 0.15), (0.04, 1.5, 0.2), "Dark", faces=set())
    blur = bb.finish(f"{name}.rotor_main_blur", col, recalc=False)
    blur.parent = ob
    blur.location = rotor.location
    # The tail rotor, on the fin's left (+X), turning about X.
    tb = Builder()
    for sx in (-1, 1):
        blade(tb, sx, 0.12, 1.5, 0.26, 0.2, 0.04, "Rotor")
    tb.box((-0.12, -0.12, -0.1), (0.12, 0.12, 0.1), "Dark", faces=set())
    tail = tb.finish(f"{name}.rotor_tail", col)
    tail.parent = ob
    tail.location = shift @ Vector((0.32, 7.0, 4.45))
    tail.rotation_euler = (0.0, math.radians(90), 0.0)
    # The tail's blur: its sector is wider (the tail turns 4.3 times as fast: 114 degrees a frame), so it
    # is almost a disc; three segments a side keep it round.
    tbb = Builder()
    blur_wedges(tbb, 0.12, 1.5, 0.0, 0.03, "RotorBlur", half=math.radians(57.0), segs=3)
    tbb.box((-0.12, -0.12, -0.1), (0.12, 0.12, 0.1), "Dark", faces=set())
    tail_blur = tbb.finish(f"{name}.rotor_tail_blur", col, recalc=False)
    tail_blur.parent = ob
    tail_blur.location = tail.location
    tail_blur.rotation_euler = tail.rotation_euler
    return ob


def destroyer(col):
    b = Builder()
    boat_hull(b, 90, 11, 6.0, mat="Hull")
    b.box((-3.5, -6.0, 6.0), (3.5, 14.0, 13.0), "Hull")
    b.face([(-3.45, -6.01, 11.5), (3.45, -6.01, 11.5), (3.45, -6.01, 12.6), (-3.45, -6.01, 12.6)], "Glass")
    b.frustum((0, 18.0, 6.0), 1.6, 1.3, 7.0, 8, "Hull")
    b.box((-0.3, 4.0, 13.0), (0.3, 4.6, 22.0), "Metal")
    b.frustum((0, -20.0, 6.0), 2.4, 2.0, 1.8, 8, "Side")
    b.box((-0.25, -30.0, 6.9), (0.25, -20.0, 7.4), "Metal")
    b.box((-3.0, 26.0, 6.0), (3.0, 34.0, 9.0), "Side")
    return b.finish("unit.destroyer", col)


def carrier(col):
    """The hull to just under the flight deck (the deck is `unit.deck`): 54 x 208 m, deck top 19.2 m."""
    b = Builder()
    l, w, h = 104.0, 27.0, 18.6
    plan = [(-w, l), (w, l), (w, -l * 0.8), (w * 0.4, -l), (-w * 0.4, -l), (-w, -l * 0.8)]
    top = [(x, y, h) for x, y in plan]
    bot = [(x * 0.65, y * 0.9, 0) for x, y in plan]
    n = len(plan)
    for k in range(n):
        b.face([bot[(k + 1) % n], bot[k], top[k], top[(k + 1) % n]], "Hull")
    b.face(bot, "Hull")
    # The island to starboard (+X).
    b.box((w - 11.0, -10.0, 19.2), (w - 2.0, 24.0, 34.0), "Hull")
    b.face([(w - 11.01, -10.0, 31.0), (w - 11.01, 24.0, 31.0), (w - 11.01, 24.0, 33.0), (w - 11.01, -10.0, 33.0)], "Glass")
    b.box((w - 7.0, 4.0, 34.0), (w - 6.0, 5.0, 46.0), "Metal")
    return b.finish("unit.carrier", col)


def deck(col):
    """The carrier's flight deck: a slab whose top is the deck (19.2 m), with a centre line."""
    b = Builder()
    l, w = 104.0, 27.0
    b.box((-w, -l, 18.6), (w, l, 19.2), "DeckGrey", faces={"bottom"})
    for k in range(10):
        y0 = -l + 8 + k * 20
        b.face([(-0.6, y0, 19.22), (0.6, y0, 19.22), (0.6, y0 + 10, 19.22), (-0.6, y0 + 10, 19.22)], "DeckLine")
    b.face([(-w + 2, -l + 4, 19.22), (w - 2, -l + 4, 19.22), (w - 2, -l + 5, 19.22), (-w + 2, -l + 5, 19.22)], "DeckLine")
    return b.finish("unit.deck", col, recalc=False)


def depot(col):
    b = Builder()
    for x in (-4.0, 4.0):
        s = b.count()
        b.frustum((0, 0, 0), 2.4, 2.4, 12.0, 8, "Fuel", bottom=False)
        b.transform(Matrix.Translation((x, -2.0, 2.4)) @ Matrix.Rotation(math.radians(90), 4, "X") @ Matrix.Translation((0, 0, -6.0)), s)
    b.box((-6.0, 5.0, 0), (6.0, 11.0, 4.5), "Side")
    return b.finish("unit.depot", col)


def bunker(col):
    b = Builder()
    b.frustum((0, 0, 0), 6.0, 5.0, 2.0, 8, "Concrete", top=False, phase=math.pi / 8)
    b.frustum((0, 0, 2.0), 5.0, 5.0, 0.6, 8, "Dark", top=False, phase=math.pi / 8)
    b.frustum((0, 0, 2.6), 5.0, 0.0, 1.6, 8, "Side", phase=math.pi / 8)
    return b.finish("unit.bunker", col)


def tracer(col):
    b = Builder()
    b.box((-0.25, -4.0, -0.25), (0.25, 4.0, 0.25), "Bright", faces=set())
    return b.finish("unit.tracer", col)


def missile(col):
    b = Builder()
    b.frustum((0, 0, 0), 0.22, 0.22, 2.6, 6, "Bright")
    b.frustum((0, 0, 2.6), 0.22, 0.0, 0.6, 6, "Bright")
    s = b.count()
    b.box((-0.6, -0.03, 0.0), (0.6, 0.03, 0.6), "Metal", faces=set())
    b.box((-0.03, -0.6, 0.0), (0.03, 0.6, 0.6), "Metal", faces=set())
    # Built along +Z; the missile flies -Y.
    b.transform(Matrix.Rotation(math.radians(90), 4, "X"), 0)
    _ = s
    return b.finish("unit.missile", col)


# --- Scenery --------------------------------------------------------------------------------------------


def tree(col):
    b = Builder()
    b.frustum((0, 0, 0), 0.6, 0.5, 4.0, 5, "Trunk", top=False)
    b.frustum((0, 0, 3.0), 5.0, 0.0, 9.0, 6, "Foliage")
    b.frustum((0, 0, 9.0), 3.8, 0.0, 9.0, 6, "Foliage2", phase=0.5)
    b.frustum((0, 0, 3.0), 5.0, 5.0, 0.01, 6, "Foliage", top=False, bottom=True)
    return b.finish("scenery.tree", col)


def tree_far(col):
    """The tree beyond the scenery's near range: one four-sided cone (4 faces)."""
    b = Builder()
    b.frustum((0, 0, 0.5), 4.6, 0.0, 17.5, 4, "Foliage", phase=math.pi / 4)
    return b.finish("scenery.tree_far", col)


def house(col):
    b = Builder()
    b.box((-8.0, -6.0, 0), (8.0, 6.0, 6.0), "Wall", faces={"bottom", "top"})
    b.prism_x([(-6.6, 5.6), (6.6, 5.6), (0.0, 10.5)], -8.8, 8.8, "Roof", caps=False)
    b.face([(-8.0, -6.0, 6.0), (-8.0, 6.0, 6.0), (-8.0, 0.0, 10.0)], "Wall")
    b.face([(8.0, 6.0, 6.0), (8.0, -6.0, 6.0), (8.0, 0.0, 10.0)], "Wall")
    b.face([(-1.4, -6.01, 0.0), (1.4, -6.01, 0.0), (1.4, -6.01, 3.8), (-1.4, -6.01, 3.8)], "Trunk")
    for x in (-5.0, 5.0):
        b.face([(x - 1.2, -6.01, 2.5), (x + 1.2, -6.01, 2.5), (x + 1.2, -6.01, 4.3), (x - 1.2, -6.01, 4.3)], "Glass")
    return b.finish("scenery.house", col)


# How far the hangar's slab goes down below its floor, metres (`models::HANGAR_FOUNDATION` in the game).
HANGAR_FOUNDATION = 16.0


def hangar(col):
    b = Builder()
    w, l, h = 24.0, 40.0, 20.0
    arc = [(w * math.cos(a), h * math.sin(a)) for a in [math.pi * k / 6 for k in range(7)]]
    for k in range(6):
        (x0, z0), (x1, z1) = arc[k], arc[k + 1]
        b.face([(x0, -l, z0), (x1, -l, z1), (x1, l, z1), (x0, l, z0)], "HangarRoof")
    b.face([(x, l, z) for x, z in arc], "Wall")
    b.face([(x, -l, z) for x, z in reversed(arc)], "Wall")
    b.box((-w, -l, -HANGAR_FOUNDATION), (w, l, -0.02), "Concrete")
    # (The doorway from afar: a dark block proud of the wall. A plate a few centimetres off it flickered.)
    b.box((-9.0, -l - 0.6, 0.0), (9.0, -l + 0.2, 13.0), "Dark")
    return b.finish("scenery.hangar", col)


def tower(col):
    b = Builder()
    b.box((-3.0, -3.0, 0), (3.0, 3.0, 32.0), "Concrete")
    b.frustum((0, 0, 32.0), 5.0, 6.0, 6.0, 8, "Glass", top=False, phase=math.pi / 8)
    b.frustum((0, 0, 38.0), 6.4, 4.0, 1.5, 8, "Roof", phase=math.pi / 8)
    return b.finish("scenery.tower", col)


def marker(col):
    b = Builder()
    b.frustum((0, 0, 0), 2.0, 0.0, 3.2, 4, "Marker")
    return b.finish("scenery.marker", col)


# --- The cockpit ----------------------------------------------------------------------------------------
# The eye at the origin, +Y forward, Z up, X right. The pilot sits in the left seat, SEAT_X left of the
# cabin's middle (as `SEAT_X` in crates/chopper-app/src/play.rs): the windscreen's centre post and the
# compass are off to the right. After a Ludo.ai concept (assets/ludo/concept/cockpit_concept-v1.png): the
# instruments in a pod under a black glare-shield hood, the windscreen all round it.
#
# Depth: the cockpit has the front of the depth range (D16 on the board) from 0.25 m (cockpit.rs), so
# layers on the panel stand at least 4 mm apart (LIFT).
#
# The shell (hood, windscreen frame, roof) casts the cabin's shadows and receives them; the fixed panel
# receives them; `cockpit.detail.*` are lit without. Shell and panel are one receiver draw per colour, so
# they keep to a few colours.

SEAT_X = 0.6
PANEL_TOP = Vector((0.0, 0.64, -0.078))
PANEL_BOTTOM = Vector((0.0, 0.72, -0.44))
PANEL_X = (-0.30, 0.74)  # the pod's face, its left and right edges
GAUGE_R = 0.05
# Heights over the panel's face, metres.
LIFT = dict(face=0.004, mark=0.008, needle=0.012, needle2=0.016, hub=0.020, bezel=0.024)

GAUGES = {
    # name: (x, down) on the panel
    "asi": (-0.20, 0.08),
    "att": (-0.06, 0.08),
    "alt": (0.08, 0.08),
    "rpm": (-0.20, 0.215),
    "hdg": (-0.06, 0.215),
    "vsi": (0.08, 0.215),
}
# The green arcs, degrees clockwise from 12 o'clock. The runtime calibrates the needles to these.
SWITCHES = ["starter", "generator", "ap", "cruise", "lock", "nv"]
# The windscreen's sill beside the pod, as the eye sees it: SILL metres down for each metre ahead (12
# degrees; crates/chopper-render/src/cockpit.rs `SILL`). The world is drawn above it only.
SILL = 0.2126
# The caution lamps across the panel's top: (name or None, colour off), from x 0.2, 0.046 apart. The last
# three are the new war's (docs/war.md): cargo aboard, under fire, the radio.
LAMPS = [("rpm", "Lamp"), ("low_alt", "LampRed"), ("ap", "Lamp"), ("sea", "Lamp"), ("cargo", "Lamp"), ("threat", "LampRed"), ("radio", "Lamp")]
LAMP_X, LAMP_DOWN, LAMP_STEP = 0.205, 0.03, 0.046


def panel_frame():
    """The panel's axes: X right, Y up the panel, Z out of it towards the pilot; origin at the top centre."""
    up = (PANEL_TOP - PANEL_BOTTOM).normalized()
    right = Vector((1, 0, 0))
    out = right.cross(up)  # points back towards the pilot (-Y, a little +Z)
    m = Matrix.Identity(4)
    m.col[0][:3] = right
    m.col[1][:3] = up
    m.col[2][:3] = out
    m.col[3][:3] = PANEL_TOP
    return m


def at_panel(x, down, lift=0.0):
    """A matrix at (x right, `down` metres down the panel from its top), `lift` out of it."""
    return panel_frame() @ Matrix.Translation((x, -down, lift))


def disc(b, r, n, z, mat, phase=0.0):
    b.face([(r * math.cos(phase + 2 * math.pi * k / n), r * math.sin(phase + 2 * math.pi * k / n), z) for k in range(n)], mat)


def ring(b, r0, r1, n, z1, mat):
    """A flat ring at z1 between radii r0 and r1."""
    for k in range(n):
        a0, a1 = 2 * math.pi * k / n, 2 * math.pi * (k + 1) / n
        p = lambda r, a, z: (r * math.cos(a), r * math.sin(a), z)
        b.face([p(r0, a0, z1), p(r1, a0, z1), p(r1, a1, z1), p(r0, a1, z1)], mat)


def wall(b, r, n, z0, z1, mat):
    """A bezel's inside wall: a cylinder of radius r from z0 up to z1 (turned to the eye later)."""
    for k in range(n):
        a0, a1 = 2 * math.pi * k / n, 2 * math.pi * (k + 1) / n
        p = lambda a, z: (r * math.cos(a), r * math.sin(a), z)
        b.face([p(a0, z0), p(a1, z0), p(a1, z1), p(a0, z1)], mat)


def dial(a):
    """A dial's direction at `a` degrees clockwise from 12 o'clock."""
    t = math.radians(a)
    return math.sin(t), math.cos(t)


def tick(b, a, r0, r1, w, z, mat):
    s, c = dial(a)
    b.face([(r0 * s - w * c, r0 * c + w * s, z), (r1 * s - w * c, r1 * c + w * s, z),
            (r1 * s + w * c, r1 * c - w * s, z), (r0 * s + w * c, r0 * c - w * s, z)], mat)


def arc(b, r0, r1, a0, a1, z, mat):
    """A band of the dial from a0 to a1 degrees (clockwise from 12 o'clock)."""
    n = max(1, int(abs(a1 - a0) / 12) + 1)
    for k in range(n):
        u, v = a0 + (a1 - a0) * k / n, a0 + (a1 - a0) * (k + 1) / n
        (su, cu), (sv, cv) = dial(u), dial(v)
        b.face([(r0 * su, r0 * cu, z), (r1 * su, r1 * cu, z), (r1 * sv, r1 * cv, z), (r0 * sv, r0 * cv, z)], mat)


def gauge(b, name, x, down):
    """A main gauge's fixed parts (bezel, its wall, face, marks, hub), on the panel at (x, down)."""
    R = GAUGE_R
    s = b.count()
    top = LIFT["bezel"] + (0.012 if name == "att" else 0.0)
    ring(b, R, R + 0.009, 16, top, "Bezel")
    wall(b, R, 16, LIFT["face"] if name != "att" else 0.0, top, "Bezel")
    if name not in ("att", "hdg"):
        disc(b, R, 16, LIFT["face"], "Face")
        disc(b, 0.006, 6, LIFT["hub"], "Bezel")
    m = LIFT["mark"]
    if name == "asi":
        # 0 to 160 kt over 300 degrees: green 50-110, yellow 110-130, the red line at 130.
        k = 300.0 / 160.0
        arc(b, R * 0.80, R * 0.88, 50 * k, 110 * k, m, "ArcGreen")
        arc(b, R * 0.80, R * 0.88, 110 * k, 130 * k, m, "ArcYellow")
        tick(b, 130 * k, R * 0.70, R * 0.95, 0.002, m, "ArcRed")
        for kt in range(0, 161, 20):
            tick(b, kt * k, R * 0.88, R * 0.96, 0.0016, m, "Tick")
    elif name == "alt":
        for i in range(10):
            tick(b, 36 * i, R * 0.78 if i % 5 == 0 else R * 0.84, R * 0.95, 0.0018, m, "Tick")
    elif name == "vsi":
        for i in range(-4, 5):
            tick(b, -90 + 42.5 * i, R * 0.78 if i % 2 == 0 else R * 0.86, R * 0.95, 0.0016, m, "Tick")
    elif name == "rpm":
        # 0 to 110% over 270 degrees from -135: green 95-103%, the red line at 104%.
        f = lambda p: -135 + 270 * p / 1.1
        arc(b, R * 0.80, R * 0.88, f(0.95), f(1.03), m, "ArcGreen")
        tick(b, f(1.04), R * 0.70, R * 0.95, 0.002, m, "ArcRed")
        for i in range(12):
            tick(b, f(i / 10), R * 0.88, R * 0.96, 0.0016, m, "Tick")
    b.transform(at_panel(x, down), s)


def hood_front(x):
    """The glare shield's front edge at x: (y, z)."""
    t = (x - 0.2) / 0.6
    return 0.60 + 0.03 * t ** 4, -0.035 - 0.035 * ((x - 0.15) / 0.6) ** 2


def cockpit(col):
    eye = (0.0, 0.0, 0.0)
    shell = Builder()
    b = Builder()
    # --- The panel: the pod's face, chamfered, with a bevelled rim round it going back into the pod.
    length = (PANEL_TOP - PANEL_BOTTOM).length
    (x0, x1), ch = PANEL_X, 0.04
    outline = [(x0, -ch), (x0 + ch, 0.0), (x1 - ch, 0.0), (x1, -ch), (x1, -length + ch), (x1 - ch, -length), (x0 + ch, -length), (x0, -length + ch)]
    s = b.count()
    b.face([(px, py, 0.0) for px, py in outline], "Panel")
    n = len(outline)
    centre = Vector(((x0 + x1) / 2, -length / 2, 0.0))
    for k in range(n):
        p, q = Vector((*outline[k], 0.0)), Vector((*outline[(k + 1) % n], 0.0))
        out_p, out_q = (p - centre).normalized() * 0.015, (q - centre).normalized() * 0.015
        b.face([p, q, q + out_q + Vector((0, 0, -0.02)), p + out_p + Vector((0, 0, -0.02))], "Panel")
    b.transform(panel_frame(), s)
    for name, (x, down) in GAUGES.items():
        gauge(b, name, x, down)
    # Avionics module. Its local XY origin is the top left of the active
    # glass, with +Y up. The in-game symbology uses this exported transform.
    screen = Builder()
    width, height = 0.390, 0.220
    screen.box((-0.017, -height - 0.017, -0.006), (width + 0.017, 0.017, 0.0), "Bezel")
    for a, z in ((-0.016, -0.002), (width + 0.002, width + 0.016)):
        screen.box((a, -height, 0), (z, 0, 0.009), "Coaming")
    for a, z in ((-height - 0.016, -height), (0, 0.016)):
        screen.box((-0.016, a, 0), (width + 0.016, z, 0.009), "Coaming")
    for k in range(6):
        x = 0.040 + k * 0.062
        screen.box((x-0.014, -height-0.014, 0.010), (x+0.014, -height-0.003, 0.014), "Bezel")
        screen.box((x-0.005, -height-0.010, 0.014), (x+0.005, -height-0.008, 0.016), "Tick")
    glass = screen.finish("cockpit.detail.mfd", col)
    glass.matrix_world = at_panel(0.180, 0.073, 0.008)
    # Lamp housings (the lamps themselves move: below), and a row of toggle switches under the gauges.
    for k, (lamp, colour) in enumerate(LAMPS):
        s = b.count()
        ring(b, 0.016, 0.021, 10, LIFT["mark"], "Bezel")
        wall(b, 0.016, 10, 0.0, LIFT["mark"], "Bezel")
        if lamp is None:
            disc(b, 0.016, 10, LIFT["face"], colour)
        b.transform(at_panel(LAMP_X + LAMP_STEP * k, LAMP_DOWN), s)
    for k, name in enumerate(SWITCHES):
        x, down = -0.25 + 0.04 * k, 0.306
        s = b.count()
        b.box((-0.009, -0.006, 0.0), (0.009, 0.006, LIFT["face"]), "Bezel", faces={"bottom"})
        b.transform(at_panel(x, down), s)
        # Closed levers pivot about X. Both sides are visible as they flip.
        lever = Builder()
        lever.box((-0.003, -0.003, 0.0), (0.003, 0.003, 0.019), "Tick", faces=set())
        ob = lever.finish("cockpit.switch." + name, col)
        ob.matrix_world = at_panel(x, down, LIFT["face"])
    fixed = b.finish("cockpit.fixed", col, recalc=False, face=eye)

    # --- The shell. The glare shield: a hood over the panel, its front edge curved, a lip hanging from it.
    xs = [-0.36 + (0.80 + 0.36) * i / 14 for i in range(15)]
    lip = 0.045
    for xa, xb in zip(xs, xs[1:]):
        (ya, za), (yb, zb) = hood_front(xa), hood_front(xb)
        shell.face([(xa, ya, za), (xb, yb, zb), (xb, 0.86, zb + 0.005), (xa, 0.86, za + 0.005)], "Coaming")
        shell.face([(xa, ya, za - lip), (xb, yb, zb - lip), (xb, yb, zb), (xa, ya, za)], "Coaming")
        shell.face([(xa, ya, za - lip), (xb, yb, zb - lip), (xb, PANEL_TOP.y + 0.01, PANEL_TOP.z + 0.004), (xa, PANEL_TOP.y + 0.01, PANEL_TOP.z + 0.004)], "Coaming")
    for xe in (xs[0], xs[-1]):
        ye, ze = hood_front(xe)
        shell.face([(xe, ye, ze - lip), (xe, ye, ze), (xe, 0.86, ze + 0.005), (xe, PANEL_TOP.y + 0.01, PANEL_TOP.z + 0.004)], "Coaming")
    # The windscreen's frame: the centre post (curving back over the cabin), the corner pillars, the bar
    # along the top; the roof over the cabin with its two green overhead windows; the door posts.
    cx = SEAT_X
    tube(shell, [(cx, 0.88, -0.55), (cx, 0.70, -0.12), (cx, 0.60, 0.2), (cx, 0.44, 0.50)], 0.028, 6, "Frame")
    for x in (-0.72, 2 * cx + 0.72):
        tube(shell, [(x, 0.95, -0.6), (x * 0.98, 0.70, -0.05), (x * 0.92, 0.42, 0.48)], 0.045, 6, "Frame")
    tube(shell, [(-0.66, 0.42, 0.48), (cx, 0.44, 0.50), (2 * cx + 0.66, 0.42, 0.48)], 0.03, 6, "Frame")
    roof = [(-0.8, 2 * cx + 0.8), (-1.2, 0.44)]
    holes = [(-0.55, cx - 0.12), (cx + 0.12, 2 * cx + 0.55)]
    (rx0, rx1), (ry0, ry1) = roof
    z = 0.52
    shell.face([(rx0, ry0, z), (rx1, ry0, z), (rx1, -0.2, z), (rx0, -0.2, z)], "Frame")
    shell.face([(rx0, 0.36, z), (rx1, 0.36, z), (rx1, ry1, z), (rx0, ry1, z)], "Frame")
    edges = [rx0] + [v for h in holes for v in h] + [rx1]
    for xa, xb in zip(edges[::2], edges[1::2]):
        shell.face([(xa, -0.2, z), (xb, -0.2, z), (xb, 0.36, z), (xa, 0.36, z)], "Frame")
    left_post = (-0.80, -0.05)
    for x, y in (left_post, (2 * cx - left_post[0], left_post[1])):
        tube(shell, [(x, y, -0.6), (x, y, 0.5)], 0.04, 4, "Frame")
    shell.finish("cockpit.shell", col, recalc=False, face=eye)

    # --- Details, lit without shadows: the standby compass hanging from the windscreen's top bar, the
    # wiper on the pilot's half of the windscreen.
    cb = Builder()
    cb.frustum((0.0, 0.0, -0.05), 0.042, 0.045, 0.05, 12, "Bezel", top=False, bottom=True)
    disc(cb, 0.034, 12, 0.0005, "Face")
    ring(cb, 0.034, 0.045, 12, 0.0, "Bezel")
    cb.face([(-0.012, 0.0, 0.001), (0.012, 0.0, 0.001), (0.0, 0.0, 0.0012)], "Marker")
    for k in range(4):
        tick(cb, 90 * k, 0.018, 0.03, 0.0025, 0.001, "Tick")
    cb.face([(-0.002, 0.03, 0.003), (0.002, 0.03, 0.003), (0.002, -0.03, 0.003), (-0.002, -0.03, 0.003)], "Marker")  # lubber line
    cb.box((-0.006, 0.04, -0.03), (0.006, 0.16, -0.018), "Frame", faces=set())  # bracket to the top bar
    compass = cb.finish("cockpit.detail.compass", col, recalc=False)
    at = Vector((0.40, 0.55, 0.24))
    face_dir = (Vector(eye) - at).normalized()
    compass.matrix_world = Matrix.Translation(at) @ face_dir.to_track_quat("Z", "Y").to_matrix().to_4x4()
    bpy.context.view_layer.update()
    fix_facing(compass, eye)
    wb = Builder()
    glass = lambda x, z: (x, 0.69 - 0.52 * z - 0.012, z)
    # Parked: hanging from its pivot under the top bar, down beside the left pillar.
    tube(wb, [glass(-0.46, 0.46), glass(-0.53, 0.14)], 0.004, 4, "Coaming")
    tube(wb, [glass(-0.50, 0.32), glass(-0.57, 0.02)], 0.006, 4, "Coaming")
    wb.finish("cockpit.detail.wiper", col, recalc=False, face=eye)
    # The lower cabin beside the pod, under the windscreen's sill (a line the eye sees level, z = -SILL y),
    # with the Huey's chin windows cut in it: a frame round a chamfered opening on each side, through which
    # the ground shows. (Where the GPU has no mark bit, the world is scissored at the sill and the openings
    # show the haze.) The copilot's pedals stand in front of the right-hand one.
    lw = Builder()
    sill = lambda x, y: (x, y, -SILL * y)
    left_corner, left_pod = (-1.30, 0.95), (-0.22, 0.80)
    foot = -0.90
    for (xa, ya), (xb, yb) in ((left_corner, left_pod), ((0.66, 0.80), (1.60, 0.95))):
        def at(u, v):
            # u across the panel (0 at xa), v down it (0 at the sill, 1 at its foot, z = -0.9).
            x, y = xa + (xb - xa) * u, ya + (yb - ya) * u
            top = -SILL * y
            return (x, y, top + (foot - top) * v)
        outer = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)]
        # The opening: inset from the frame's edges, wider at the top, its corners chamfered.
        u0, u1, v0, v1, c = 0.16, 0.86, 0.30, 0.90, 0.08
        inner = [at(u0 + c, v0), at(u1 - c, v0), at(u1, v0 + c), at(u1 - 0.06, v1 - c),
                 at(u1 - 0.06 - c, v1), at(u0 + 0.06 + c, v1), at(u0 + 0.06, v1 - c), at(u0, v0 + c)]
        for k in range(4):
            o0, o1 = outer[k], outer[(k + 1) % 4]
            i0, i1, i2 = inner[2 * k], inner[2 * k + 1], inner[(2 * k + 2) % 8]
            lw.face([o0, o1, i1, i0], "Frame")      # the band along this side
            lw.face([o1, i2, i1], "Frame")          # the chamfered corner
        # A lip round the opening, standing towards the eye, so the frame reads as a frame.
        for k in range(8):
            p, q = inner[k], inner[(k + 1) % 8]
            lw.face([p, q, (q[0], q[1] - 0.025, q[2]), (p[0], p[1] - 0.025, p[2])], "Coaming")
    # Continue the pilot's sill past the edge of a 4:1 view at 60 degrees vertical,
    # then turn back to the door post at a constant height. Keep the chin window intact.
    bend = sill(-1.40, 0.55)
    rim = [sill(*left_corner), bend, (*left_post, bend[2])]
    for p, q in zip(rim, rim[1:]):
        lw.face([p, q, (q[0], q[1], foot), (p[0], p[1], foot)], "Frame")
    # Looking across the cabin exposes the underside of the corner. Close the pilot's footwell.
    lw.face([(*left_post, foot), (*bend[:2], foot), (*left_corner, foot), (*left_pod, foot)], "Frame")
    tube(lw, [sill(-0.74, 0.93), sill(-0.24, 0.79)], 0.02, 4, "Frame")
    # The copilot's pedals: two pads on arms from under the panel.
    for px in (1.02, 1.30):
        tube(lw, [(px, 0.70, -0.62), (px, 0.78, -0.80)], 0.012, 4, "Dark")
        lw.box((px - 0.05, 0.76, -0.86), (px + 0.05, 0.80, -0.78), "Dark")
    lw.finish("cockpit.detail.lower", col, recalc=False, face=eye)

    # --- Moving parts. Needles: a pointer up the dial (+Y) with a short tail, pivot at the origin.
    def needle(name, length, width, at, lift):
        nb = Builder()
        nb.face([(-width, -0.014, 0.0), (width, -0.014, 0.0), (width * 0.7, length * 0.82, 0.0), (0.0, length, 0.0), (-width * 0.7, length * 0.82, 0.0)], "Needle")
        ob = nb.finish(name, col, recalc=False)
        ob.matrix_world = at_panel(*at, lift)
        return ob

    needle("cockpit.needle.asi", GAUGE_R * 0.85, 0.003, GAUGES["asi"], LIFT["needle"])
    needle("cockpit.needle.alt_long", GAUGE_R * 0.9, 0.0028, GAUGES["alt"], LIFT["needle2"])
    needle("cockpit.needle.alt_short", GAUGE_R * 0.55, 0.0045, GAUGES["alt"], LIFT["needle"])
    needle("cockpit.needle.rpm_engine", GAUGE_R * 0.85, 0.003, GAUGES["rpm"], LIFT["needle"])
    needle("cockpit.needle.rpm_rotor", GAUGE_R * 0.62, 0.004, GAUGES["rpm"], LIFT["needle2"])
    needle("cockpit.needle.vsi", GAUGE_R * 0.85, 0.003, GAUGES["vsi"], LIFT["needle"])
    # The heading card: a disc with the cardinal points and 30-degree marks, turning about Z.
    cb = Builder()
    disc(cb, GAUGE_R * 0.98, 16, 0.0, "Card")
    cb.face([(-0.007, GAUGE_R * 0.55, 0.004), (0.007, GAUGE_R * 0.55, 0.004), (0.0, GAUGE_R * 0.9, 0.004)], "Bright")
    for k in range(12):
        if k == 0:
            continue
        tick(cb, 30 * k, GAUGE_R * (0.6 if k % 3 == 0 else 0.74), GAUGE_R * 0.9, 0.0025 if k % 3 == 0 else 0.0015, 0.004, "Tick")
    card = cb.finish("cockpit.card", col, recalc=False)
    card.matrix_world = at_panel(*GAUGES["hdg"], LIFT["face"])
    # The fixed lubber line over the card.
    lb = Builder()
    lb.face([(-0.0035, GAUGE_R * 0.95, 0.0), (0.0035, GAUGE_R * 0.95, 0.0), (0.0, GAUGE_R * 0.72, 0.0)], "Marker")
    lub = lb.finish("cockpit.lubber", col, recalc=False)
    lub.matrix_world = at_panel(*GAUGES["hdg"], LIFT["needle2"])

    # The attitude ball: earth below its equator, sky above, a white horizon band and pitch lines; turned
    # about X (pitch) and Y (roll, along the view). Its centre sits behind the panel so a cap shows in the
    # bezel, and the miniature aircraft in front of it.
    bb = Builder()
    r = 0.058
    lats = [-90, -40, -18, -8, -1.5, 1.5, 8, 18, 40, 90]
    cols = 12
    for i in range(len(lats) - 1):
        t0, t1 = math.radians(lats[i]), math.radians(lats[i + 1])
        mid = (lats[i] + lats[i + 1]) / 2
        mat = "Bright" if abs(mid) < 2 else ("Earth" if mid < 0 else "Sky")
        for j in range(cols):
            p0, p1 = 2 * math.pi * j / cols, 2 * math.pi * (j + 1) / cols
            q = lambda t, p: (r * math.cos(t) * math.cos(p), r * math.cos(t) * math.sin(p), r * math.sin(t))
            pts = [q(t0, p0), q(t0, p1), q(t1, p1), q(t1, p0)]
            if i == 0:
                pts = [q(t0, p0), q(t1, p1), q(t1, p0)]
            elif i == len(lats) - 2:
                pts = [q(t0, p0), q(t0, p1), q(t1, p1)]
            bb.face(pts, mat)
    ball = bb.finish("cockpit.ball", col)
    # Ball axes: X right, Y forward (into the panel), Z up the panel.
    ball.matrix_world = at_panel(*GAUGES["att"], -0.03) @ Matrix.Rotation(math.radians(-90), 4, "X")
    ab = Builder()
    ab.face([(-0.034, -0.0022, 0.0), (-0.009, -0.0022, 0.0), (-0.009, 0.0022, 0.0), (-0.034, 0.0022, 0.0)], "Marker")
    ab.face([(0.009, -0.0022, 0.0), (0.034, -0.0022, 0.0), (0.034, 0.0022, 0.0), (0.009, 0.0022, 0.0)], "Marker")
    ab.face([(-0.005, -0.004, 0.0), (0.005, -0.004, 0.0), (0.0, 0.005, 0.0)], "Marker")
    plane = ab.finish("cockpit.aircraft", col, recalc=False)
    plane.matrix_world = at_panel(*GAUGES["att"], 0.033)

    # The caution lamps: round, in their housings across the top of the panel.
    for k, (lamp, colour) in enumerate(LAMPS):
        if lamp is None:
            continue
        lb = Builder()
        disc(lb, 0.016, 10, 0.0, colour)
        ob = lb.finish("cockpit.lamp." + lamp, col, recalc=False)
        ob.matrix_world = at_panel(LAMP_X + LAMP_STEP * k, LAMP_DOWN, LIFT["face"])
    # Every flat part placed on the panel faces the eye (the renderer culls back faces).
    for ob in col.objects:
        if ob.name not in ("cockpit.shell", "cockpit.fixed", "cockpit.ball") and not ob.name.startswith("cockpit.switch."):
            fix_facing(ob, eye)
    # Ambient occlusion baked into the static pieces' colours: the shadowed draws (shell, fixed) have one
    # draw per colour, so they get a darker variant of their most occluded colours only (fixed: within
    # its 12); the details, two levels of every colour.
    static = [o for o in col.objects if o.name in ("cockpit.shell", "cockpit.fixed") or o.name.startswith("cockpit.detail.")]
    bake_ao(static, {"cockpit.fixed": 2, "cockpit.shell": 2})
    return fixed


def _hemisphere(n):
    """n directions over the +Z hemisphere, cosine-weighted (a fixed spiral: the bake is repeatable)."""
    out = []
    for k in range(n):
        u, v = (k + 0.5) / n, (k * 0.618034) % 1.0
        r, a = math.sqrt(u), 2 * math.pi * v
        out.append(Vector((r * math.cos(a), r * math.sin(a), math.sqrt(max(0.0, 1 - u)))))
    return out


def bake_ao(objects, limits, rays=32, reach=0.35):
    """Darkens the faces of `objects` (placed; each other's occluders) that are hemmed in: a face whose
    hemisphere rays (`rays`, out to `reach` metres) hit something takes the variant `<colour>_ao` (0.72 of
    the colour; with no limit, also `<colour>_ao2`, 0.55, past 60%). `limits[name]`: how many of that
    object's colours may have a variant (the most occluded first): the shadowed pieces draw once a colour."""
    bm_all = bmesh.new()
    for o in objects:
        me = o.data.copy()
        me.transform(o.matrix_world)
        bm_all.from_mesh(me)
        bpy.data.meshes.remove(me)
    tree = BVHTree.FromBMesh(bm_all)
    bm_all.free()
    dirs = _hemisphere(rays)
    for o in objects:
        mw = o.matrix_world
        rot = mw.to_3x3().normalized()
        occ = []
        for p in o.data.polygons:
            n = (rot @ p.normal).normalized()
            c = mw @ p.center + n * 1e-3
            basis = n.to_track_quat("Z", "Y").to_matrix()
            hits = sum(1 for d in dirs if tree.ray_cast(c, basis @ d, reach)[0] is not None)
            occ.append(hits / rays)
        names = [m.name for m in o.data.materials]
        limit = limits.get(o.name)
        # Which colours get a variant: the ones with the most occluded faces (all, without a limit).
        weight = {}
        for p, f in zip(o.data.polygons, occ):
            if f > 0.35:
                weight[names[p.material_index]] = weight.get(names[p.material_index], 0.0) + p.area * f
        chosen = sorted(weight, key=weight.get, reverse=True)[:limit] if limit is not None else list(weight)
        index = {}
        for p, f in zip(o.data.polygons, occ):
            base = names[p.material_index]
            if base not in chosen or f <= 0.35:
                continue
            variant = f"{base}_ao2" if limit is None and f > 0.6 else f"{base}_ao"
            if variant not in COLOURS:
                k = 0.55 if variant.endswith("_ao2") else 0.72
                COLOURS[variant] = tuple(c * k for c in COLOURS[base])
            if variant not in index:
                if variant not in [m.name for m in o.data.materials]:
                    o.data.materials.append(material(variant))
                index[variant] = [m.name for m in o.data.materials].index(variant)
            p.material_index = index[variant]
        print(f"ao {o.name}: {sum(1 for f in occ if f > 0.35)} of {len(occ)} faces hemmed in, variants of {chosen}")


def fix_facing(ob, eye):
    """Turns the faces of `ob` (placed) that face away from `eye` round, in its own mesh."""
    inv = ob.matrix_world.inverted()
    e = inv @ Vector(eye)
    bm = bmesh.new()
    bm.from_mesh(ob.data)
    bm.normal_update()
    flip = [f for f in bm.faces if f.normal.dot(e - f.calc_center_median()) < 0.0]
    bmesh.ops.reverse_faces(bm, faces=flip)
    bm.to_mesh(ob.data)
    bm.free()


def build():
    clear()
    units = coll("units")
    # The vehicles from Ludo meshes, each with today's procedural model as its far model. Off: remeshed
    # and collapsed to these budgets they read as lumpy rocks (docs/models.md); the procedural ones stay.
    if LUDO_UNITS_ON:
        ludo_units(units, ROOT)
    else:
        # Fitted by hand to their Ludo meshes: clean pieces measured off each (the procedural model is
        # each one's far model).
        for fit in (truck_fit, apc_fit, tank_fit, aa_fit, sam_fit, gunboat_fit, missile_boat_fit, carrier_fit, destroyer_fit):
            fit(units)
    radar_fit(units)
    helicopter("unit.gunship", units)
    depot_fit(units)
    bunker_fit(units)
    tracer(units)
    missile(units)
    deck(units)
    scenery = coll("scenery")
    tree_fit(scenery)
    tree_far(scenery)
    house_fit(scenery)
    hangar_fit(scenery)
    tower_fit(scenery)
    marker_fit(scenery)
    player = coll("player")
    helicopter("player", player, body="Olive", detail="player")
    cockpit(coll("cockpit"))
    # Lay the units and scenery out in a row for viewing (positions are not exported as placement: the
    # game reads each object's mesh in its own space).
    x = 0.0
    for c in (units, scenery, player):
        for ob in c.objects:
            if ob.parent is not None:  # placed on its parent
                continue
            ob.location = (x, 0.0, 0.0)
            x += 40.0 if "carrier" not in ob.name and "deck" not in ob.name else 0.0
    tris = {ob.name: len(ob.data.polygons) for ob in bpy.data.objects if ob.type == "MESH"}
    return tris


def export(root):
    os.makedirs(os.path.join(root, "assets", "export"), exist_ok=True)
    os.makedirs(os.path.join(root, "assets", "blender"), exist_ok=True)
    # Placement for export: everything at its own origin (units, scenery) or in the eye's space (cockpit).
    saved = {}
    for ob in bpy.data.objects:
        if not ob.name.startswith("cockpit") and ob.parent is None:
            saved[ob.name] = ob.location.copy()
            ob.location = (0.0, 0.0, 0.0)
    glb = os.path.join(root, "assets", "export", "chopper.glb")
    bpy.ops.export_scene.gltf(
        filepath=glb,
        export_format="GLB",
        export_yup=True,
        export_apply=True,
        export_texcoords=False,
        export_normals=False,
        export_materials="EXPORT",
        export_cameras=False,
        export_lights=False,
        export_animations=False,
    )
    for name, loc in saved.items():
        bpy.data.objects[name].location = loc
    bpy.ops.wm.save_as_mainfile(filepath=os.path.join(root, "assets", "blender", "chopper.blend"))
    return glb


def rebuild_cockpit():
    col = bpy.data.collections["cockpit"]
    if not bpy.app.background or not all(ob.name.startswith("cockpit.") and ob.users == 1 for ob in col.objects):
        raise RuntimeError("Run in background mode on the generated chopper.blend")
    for ob in list(col.objects):
        mesh = ob.data
        bpy.data.objects.remove(ob, do_unlink=True)
        if not mesh.users:
            bpy.data.meshes.remove(mesh)
    cockpit(col)


if "--cockpit-only" in sys.argv:
    rebuild_cockpit()
else:
    build()
if ROOT:
    export(ROOT)
