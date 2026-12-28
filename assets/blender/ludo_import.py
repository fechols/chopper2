"""Ludo.ai meshes (textured image-to-3D .glb files under `assets/ludo/`) to the game's models: flat
triangles, each with one named material from `build_models.COLOURS`.

The GPU has no texturing, so each face's colour is sampled from the Ludo texture (before decimation, into
a corner attribute that the decimation carries along), then snapped to a small palette by a function the
caller gives. The texture's baked shading is thrown away with that: the game lights faces itself.
"""
import math

import bmesh
import bpy
import numpy as np
from mathutils import Matrix, Vector
from mathutils.bvhtree import BVHTree


def _texture(ob):
    """The base colour image of `ob`'s first material, as an (h, w, 3) array of sRGB values."""
    for mat in ob.data.materials:
        if mat and mat.use_nodes:
            for n in mat.node_tree.nodes:
                if n.type == "TEX_IMAGE" and n.image is not None:
                    w, h = n.image.size
                    px = np.array(n.image.pixels[:], dtype=np.float32).reshape(h, w, 4)
                    return px[:, :, :3]
    return None


def _sample(px, uvs):
    """The mean texel over a face: its centre and three points towards its corners."""
    h, w, _ = px.shape
    c = sum(uvs, Vector((0.0, 0.0))) / len(uvs)
    acc = np.zeros(3)
    pts = [c] + [c.lerp(u, 0.6) for u in uvs]
    for p in pts:
        x = min(w - 1, max(0, int(p.x * w)))
        y = min(h - 1, max(0, int(p.y * h)))
        acc += px[y, x]
    return acc / len(pts)


def load(path):
    """Imports `path` and returns one mesh object (world transform applied) with a corner colour
    attribute "ludo" holding each face's texture colour. The imported empties, materials and images are
    removed."""
    before_obs = set(bpy.data.objects)
    before_mats = set(bpy.data.materials)
    before_imgs = set(bpy.data.images)
    bpy.ops.import_scene.gltf(filepath=path)
    new = [o for o in bpy.data.objects if o not in before_obs]
    meshes = [o for o in new if o.type == "MESH"]
    if len(meshes) != 1:
        raise RuntimeError(f"{path}: expected one mesh, found {len(meshes)}")
    ob = meshes[0]
    px = _texture(ob)
    ob.data.transform(ob.matrix_world)
    ob.parent = None
    ob.matrix_world = Matrix.Identity(4)
    for o in new:
        if o is not ob:
            bpy.data.objects.remove(o)
    bm = bmesh.new()
    bm.from_mesh(ob.data)
    uv = bm.loops.layers.uv.active
    col = bm.loops.layers.float_color.new("ludo")
    for f in bm.faces:
        rgb = _sample(px, [l[uv].uv.copy() for l in f.loops]) if px is not None and uv is not None else np.full(3, 0.5)
        for l in f.loops:
            l[col] = (*rgb, 1.0)
    # The glb is split along its UV seams: join it up again (the colours stay with the corners).
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-4)
    bm.to_mesh(ob.data)
    bm.free()
    ob.data.materials.clear()
    for m in set(bpy.data.materials) - before_mats:
        bpy.data.materials.remove(m)
    for i in set(bpy.data.images) - before_imgs:
        bpy.data.images.remove(i)
    return ob


class Probe:
    """Rays against a loaded Ludo mesh: where they hit it and the texture's colour there."""

    def __init__(self, ob):
        self.bm = bmesh.new()
        self.bm.from_mesh(ob.data)
        self.bm.faces.ensure_lookup_table()
        self.tree = BVHTree.FromBMesh(self.bm)
        col = self.bm.loops.layers.float_color.get("ludo")
        self.cols = [np.mean([tuple(l[col])[:3] for l in f.loops], axis=0) for f in self.bm.faces]

    def hit(self, origin, direction, far=100.0):
        """(point, colour) of the first hit along the ray, or (None, None)."""
        loc, _, i, _ = self.tree.ray_cast(Vector(origin), Vector(direction).normalized(), far)
        return (loc, self.cols[i]) if loc is not None else (None, None)

    def free(self):
        self.bm.free()


class Section:
    """A ring round the fuselage at station `y`: `sides` points, the first on top, going round
    through +X (mirrored, so left and right agree), each with the texture's colour there."""

    def __init__(self, probe, y, sides, mid=None):
        lo, _ = probe.hit((0.0, y, -20.0), (0, 0, 1))
        if lo is None:
            raise RuntimeError(f"no fuselage under station {y}")
        hi, _ = probe.hit((0.0, y, lo.z + 0.02), (0, 0, 1))
        self.y = y
        self.centre = Vector((0.0, y, (lo.z + hi.z) / 2 if mid is None else mid))
        self.angle = [2 * math.pi * k / sides for k in range(sides)]
        radius, colour = [], []
        for a in self.angle:
            loc, c = probe.hit(self.centre, (math.sin(a), 0.0, math.cos(a)))
            radius.append((loc - self.centre).length if loc is not None else None)
            colour.append(c)
        # Mirror: angle a and 2pi - a.
        r2, c2 = [], []
        for k in range(sides):
            m = (sides - k) % sides
            rs = [r for r in (radius[k], radius[m]) if r is not None]
            r2.append(sum(rs) / len(rs) if rs else 0.0)
            cs = [c for c in (colour[k], colour[m]) if c is not None]
            c2.append(np.mean(cs, axis=0) if cs else np.full(3, 0.5))
        self.radius, self.colour = r2, c2

    def point(self, k):
        a = self.angle[k % len(self.angle)]
        r = self.radius[k % len(self.angle)]
        return self.centre + Vector((r * math.sin(a), 0.0, r * math.cos(a)))


def quad_colour(probe, s0, s1, k):
    """The texture's colour in the middle of the quad between sections s0 and s1, sides k and k+1
    (mirrored)."""
    n = len(s0.angle)
    out = []
    for kk in (k, (n - 1 - k) % n):
        a = 2 * math.pi * (kk + 0.5) / n
        centre = (s0.centre + s1.centre) / 2
        _, c = probe.hit(centre, (math.sin(a), 0.0, math.cos(a)))
        if c is not None:
            out.append(c)
    return np.mean(out, axis=0) if out else np.mean([s0.colour[k], s1.colour[k]], axis=0)


def bounds(ob):
    vs = [v.co for v in ob.data.vertices]
    lo = Vector((min(v.x for v in vs), min(v.y for v in vs), min(v.z for v in vs)))
    hi = Vector((max(v.x for v in vs), max(v.y for v in vs), max(v.z for v in vs)))
    return lo, hi


def delete_faces(ob, keep):
    """Removes the faces whose centre fails `keep(centre)` (and the vertices left loose)."""
    bm = bmesh.new()
    bm.from_mesh(ob.data)
    gone = [f for f in bm.faces if not keep(f.calc_center_median())]
    bmesh.ops.delete(bm, geom=gone, context="FACES")
    loose = [v for v in bm.verts if not v.link_faces]
    bmesh.ops.delete(bm, geom=loose, context="VERTS")
    bm.to_mesh(ob.data)
    bm.free()


def decimate(ob, faces):
    """Collapses `ob` to about `faces` triangles (the corner colours are interpolated along)."""
    n = sum(len(p.vertices) - 2 for p in ob.data.polygons)      # triangles, as the result is
    if n <= faces:
        return
    mod = ob.modifiers.new("decimate", "DECIMATE")
    mod.decimate_type = "COLLAPSE"
    mod.ratio = faces / n
    mod.use_collapse_triangulate = True
    with bpy.context.temp_override(object=ob, active_object=ob, selected_objects=[ob]):
        bpy.ops.object.modifier_apply(modifier=mod.name)


def decimate_recoloured(ob, faces, voxel):
    """As `decimate`, but able to go far down. Ludo's meshes are many pieces with open and non-manifold
    edges, where collapsing stops (at 400 to 600 faces for a vehicle), so the mesh is first rebuilt as
    one closed surface (a voxel remesh, `voxel` metres: it evens the facets out too), then collapsed;
    each face of the result takes the colour of the original face nearest its centre."""
    src = bpy.data.objects.new(ob.name + ".src", ob.data.copy())
    bpy.context.scene.collection.objects.link(src)
    attr = ob.data.attributes.get("ludo")
    if attr is not None:
        ob.data.attributes.remove(attr)
    # Thin open plates (a hull's sides, a deck) are given a voxel's thickness first: the remesh only
    # wraps what has volume.
    thick = ob.modifiers.new("solidify", "SOLIDIFY")
    thick.thickness = voxel
    thick.offset = 0.0
    mod = ob.modifiers.new("remesh", "REMESH")
    mod.mode = "VOXEL"
    mod.voxel_size = voxel
    with bpy.context.temp_override(object=ob, active_object=ob, selected_objects=[ob]):
        bpy.ops.object.modifier_apply(modifier=thick.name)
        bpy.ops.object.modifier_apply(modifier=mod.name)
    for _ in range(6):
        n = len(ob.data.polygons)
        if n <= faces * 1.05:
            break
        decimate(ob, faces)
        if len(ob.data.polygons) >= n * 0.98:
            break
    bm_src = bmesh.new()
    bm_src.from_mesh(src.data)
    bm_src.faces.ensure_lookup_table()
    tree = BVHTree.FromBMesh(bm_src)
    scol = bm_src.loops.layers.float_color.get("ludo")
    bm = bmesh.new()
    bm.from_mesh(ob.data)
    col = bm.loops.layers.float_color.new("ludo")
    for f in bm.faces:
        _, _, i, _ = tree.find_nearest(f.calc_center_median())
        rgb = tuple(bm_src.faces[i].loops[0][scol]) if i is not None and scol is not None else (0.5, 0.5, 0.5, 1.0)
        for l in f.loops:
            l[col] = rgb
    bm.to_mesh(ob.data)
    bm.free()
    bm_src.free()
    me = src.data
    bpy.data.objects.remove(src)
    bpy.data.meshes.remove(me)


def flatten(ob, classify, material, name, recalc=True):
    """Gives each face of `ob` the material `classify(rgb, centre, normal)` names (`material(name)` makes
    it), drops the colour attribute, makes the normals point out and triangulates; renames `ob` `name`."""
    bm = bmesh.new()
    bm.from_mesh(ob.data)
    col = bm.loops.layers.float_color.get("ludo")
    if recalc:
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    names = []
    for f in bm.faces:
        rgb = np.mean([tuple(l[col])[:3] for l in f.loops], axis=0) if col is not None else np.full(3, 0.5)
        m = classify(rgb, f.calc_center_median(), f.normal)
        if m not in names:
            names.append(m)
        f.material_index = names.index(m)
    bmesh.ops.triangulate(bm, faces=bm.faces)
    if col is not None:
        bm.loops.layers.float_color.remove(col)
    bm.to_mesh(ob.data)
    bm.free()
    for m in names:
        ob.data.materials.append(material(m))
    ob.name = name
    ob.data.name = name
    return ob
