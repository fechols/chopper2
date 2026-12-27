//! The Blender models (`assets/blender/build_models.py`, exported to `assets/export/chopper.glb`),
//! embedded in the program: the units, the scenery, the player's helicopter and the cockpit.
//!
//! glTF's axes are the port's: y up, metres. Units and scenery face +z (the simulation's +v at yaw 0),
//! as the placeholders did. The cockpit is in the eye's space (x right, y up, -z forward).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::HashMap;

use crate::math::{Mat4, Vec3};
use crate::models::{Model, Spinner, kind};

/// The exported models.
pub const GLB: &[u8] = include_bytes!("../../../assets/export/chopper.glb");

/// The sides' colours for faces with the `Side` material (enemy, allied).
pub const SIDES: [[f32; 3]; 2] = [[0.52, 0.24, 0.17], [0.40, 0.47, 0.33]];

/// A mesh with its node's placement, and whether each face is the side's colour.
#[derive(Clone, Debug)]
pub struct Part {
    pub model: Model,
    /// Node to the file's space (the eye's, for the cockpit).
    pub transform: Mat4,
    pub side: Vec<bool>,
    /// Whether each face is glass (the `Glass` material).
    pub glass: Vec<bool>,
}

impl Part {
    /// The mesh in the file's space, `Side` faces in `side_colour`.
    pub fn placed(&self, side_colour: [f32; 3]) -> Model {
        let mut m = self.model.clone();
        for t in m.tris.iter_mut() {
            *t = t.map(|v| self.transform.transform_point(v));
        }
        for (k, c) in m.albedo.iter_mut().enumerate() {
            if self.side[k] {
                *c = side_colour;
            }
        }
        m
    }
}

/// The models as the program has them: read from the file, or (without `std`, where nothing reads glTF)
/// from `PARTS`, the same already read.
pub fn parts() -> HashMap<String, Part> {
    #[cfg(feature = "std")]
    return load(GLB).expect("the embedded models load");
    #[cfg(not(feature = "std"))]
    unpack(PARTS).expect("the embedded models unpack")
}

/// `load(GLB)`, packed (`pack`): `assets/export/chopper.parts`, which a test keeps the same as the file
/// (`CHOPPER_BAKE=1 cargo test -p chopper-world parts` writes it again).
pub const PARTS: &[u8] = include_bytes!("../../../assets/export/chopper.parts");

/// The parts as bytes, by name in order: for each its name, its placement, and each face's corners,
/// colour and flags (bit 0 the side's colour, bit 1 glass). Little-endian.
pub fn pack(parts: &HashMap<String, Part>) -> Vec<u8> {
    let mut names: Vec<&String> = parts.keys().collect();
    names.sort();
    let mut out = Vec::new();
    out.extend((names.len() as u32).to_le_bytes());
    for name in names {
        let p = &parts[name];
        out.extend((name.len() as u32).to_le_bytes());
        out.extend(name.as_bytes());
        out.extend(p.transform.0.iter().flatten().flat_map(|f| f.to_le_bytes()));
        out.extend((p.model.tris.len() as u32).to_le_bytes());
        for (k, t) in p.model.tris.iter().enumerate() {
            out.extend(t.iter().flat_map(|v| [v.x, v.y, v.z]).chain(p.model.albedo[k]).flat_map(|f| f.to_le_bytes()));
            out.push(p.side[k] as u8 | (p.glass[k] as u8) << 1);
        }
    }
    out
}

/// What `pack` packed.
pub fn unpack(bytes: &[u8]) -> Result<HashMap<String, Part>, String> {
    let mut at = 0;
    let mut take = |n: usize| -> Result<&[u8], String> {
        let b = bytes.get(at..at + n).ok_or("the packed models end early")?;
        at += n;
        Ok(b)
    };
    fn word(b: &[u8]) -> u32 {
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
    fn float(b: &[u8], k: usize) -> f32 {
        f32::from_bits(word(&b[4 * k..]))
    }
    let mut out = HashMap::new();
    for _ in 0..word(take(4)?) {
        let n = word(take(4)?) as usize;
        let name = core::str::from_utf8(take(n)?).map_err(|e| e.to_string())?.to_string();
        let m = take(64)?;
        let transform = Mat4(core::array::from_fn(|c| core::array::from_fn(|r| float(m, 4 * c + r))));
        let faces = word(take(4)?) as usize;
        let mut part = Part { model: Model::default(), transform, side: Vec::new(), glass: Vec::new() };
        for _ in 0..faces {
            let f = take(49)?;
            part.model.tris.push(core::array::from_fn(|c| Vec3::new(float(f, 3 * c), float(f, 3 * c + 1), float(f, 3 * c + 2))));
            part.model.albedo.push([float(f, 9), float(f, 10), float(f, 11)]);
            part.side.push(f[48] & 1 != 0);
            part.glass.push(f[48] & 2 != 0);
        }
        out.insert(name, part);
    }
    Ok(out)
}

/// Every named mesh in the file.
#[cfg(feature = "std")]
pub fn load(bytes: &[u8]) -> Result<HashMap<String, Part>, String> {
    let g = gltf::Gltf::from_slice(bytes).map_err(|e| e.to_string())?;
    let blob = g.blob.as_deref().ok_or("the glb has no binary chunk")?;
    let mut out = HashMap::new();
    let scene = g.default_scene().or_else(|| g.scenes().next()).ok_or("no scene")?;
    let mut stack: Vec<(gltf::Node, Mat4)> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
    while let Some((node, parent)) = stack.pop() {
        let local = Mat4(node.transform().matrix());
        let transform = parent * local;
        for child in node.children() {
            stack.push((child, transform));
        }
        let Some(mesh) = node.mesh() else { continue };
        let mut part = Part { model: Model::default(), transform, side: Vec::new(), glass: Vec::new() };
        for prim in mesh.primitives() {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                return Err(format!("{}: not triangles", node.name().unwrap_or("?")));
            }
            let mat = prim.material();
            let c = mat.pbr_metallic_roughness().base_color_factor();
            let side = mat.name() == Some("Side");
            let glass = mat.name() == Some("Glass");
            let reader = prim.reader(|b| if b.index() == 0 { Some(blob) } else { None });
            let pos: Vec<Vec3> = reader.read_positions().ok_or("no positions")?.map(Vec3::from).collect();
            let idx: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..pos.len() as u32).collect(),
            };
            for t in idx.chunks_exact(3) {
                part.model.tris.push([pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]]);
                part.model.albedo.push([c[0], c[1], c[2]]);
                part.side.push(side);
                part.glass.push(glass);
            }
        }
        out.insert(node.name().unwrap_or_default().to_string(), part);
    }
    Ok(out)
}

/// The unit kinds' names in the file (`unit.<name>`), in `models::kind` order.
pub const UNIT_NAMES: [&str; kind::COUNT as usize] = [
    "truck", "apc", "tank", "aa", "sam", "radar", "gunboat", "missile_boat", "gunship", "depot", "bunker", "carrier", "destroyer",
    "tracer", "missile",
];

/// The scenery's names (`scenery.<name>`), in `models::scenery` order.
pub const SCENERY_NAMES: [&str; 5] = ["tree", "house", "hangar", "tower", "marker"];

/// A wreck of `m`: charred, slumped and leaning (ships settle low in the water).
pub fn wreck(m: &Model, ship: bool) -> Model {
    let floor = m.tris.iter().flatten().map(|v| v.y).fold(f32::MAX, f32::min);
    let top = m.tris.iter().flatten().map(|v| v.y).fold(f32::MIN, f32::max);
    let h = (top - floor).max(1.0);
    let slump = |v: Vec3| {
        let y = v.y - floor;
        if ship { Vec3::new(v.x, 0.8 * y - 0.3 * h + 0.02 * v.z, v.z) } else { Vec3::new(v.x + 0.25 * y, 0.5 * y + 0.03 * v.x.abs(), v.z) }
    };
    let tris = m.tris.iter().map(|t| t.map(slump)).collect();
    let albedo = (0..m.albedo.len()).map(|k| if k % 3 == 0 { [0.16, 0.13, 0.11] } else { [0.10, 0.09, 0.08] }).collect();
    Model { tris, albedo, spinners: Vec::new() }
}

/// The tail rotor's turns for each of the main rotor's (a UH-1's is about 5.4; less here, so that at the
/// game's rotor rate it does not alias to standing still).
pub const TAIL_RATIO: f32 = 4.3;

/// The model `name` with its rotors (`<name>.rotor_main`, `<name>.rotor_tail`, if there are any) as
/// spinners, `Side` faces in `side_colour`.
pub fn with_rotors(parts: &HashMap<String, Part>, name: &str, side_colour: [f32; 3]) -> Option<Model> {
    let mut m = parts.get(name)?.placed(side_colour);
    for (rotor, ratio) in [("rotor_main", 1.0), ("rotor_tail", TAIL_RATIO)] {
        if let Some(p) = parts.get(&format!("{name}.{rotor}")) {
            m.spinners.push(Spinner {
                blades: p.placed(side_colour),
                pivot: p.transform.transform_point(Vec3::default()),
                // The node's local y (Blender's local Z).
                axis: p.transform.transform_dir(Vec3::new(0.0, 1.0, 0.0)).normalized(),
                ratio,
                blur: parts.get(&format!("{name}.{rotor}_blur")).map(|b| b.placed(side_colour)),
            });
        }
    }
    Some(m)
}

/// The body of `name` without its glass and without its rotors, placed: what casts the cabin's roof,
/// doors, mast and cowling into the cockpit's own shadow (glass would darken the whole cockpit).
pub fn hull(parts: &HashMap<String, Part>, name: &str) -> Option<Model> {
    let p = parts.get(name)?;
    let m = p.placed(SIDES[1]);
    let keep: Vec<usize> = (0..m.tris.len()).filter(|&k| !p.glass[k]).collect();
    Some(Model { tris: keep.iter().map(|&k| m.tris[k]).collect(), albedo: keep.iter().map(|&k| m.albedo[k]).collect(), spinners: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packed models are the file's, face for face.
    #[test]
    fn the_packed_parts_are_the_files() {
        let parts = load(GLB).unwrap();
        let packed = pack(&parts);
        if std::env::var_os("CHOPPER_BAKE").is_some() {
            std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/export/chopper.parts"), &packed).unwrap();
        }
        assert!(packed == PARTS, "assets/export/chopper.parts is not chopper.glb's: CHOPPER_BAKE=1 writes it again");
        let back = unpack(PARTS).unwrap();
        assert_eq!(back.len(), parts.len());
        for (name, p) in &parts {
            let q = &back[name];
            assert!(p.model.tris == q.model.tris && p.model.albedo == q.model.albedo && p.side == q.side && p.glass == q.glass && p.transform == q.transform, "{name}");
        }
    }
}
