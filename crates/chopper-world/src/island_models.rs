//! Flat-shaded versions of the project's Chopper 3 models (tools/island_models.py).
//! Positions are signed sixteenths of a millimetre on a one-metre model.
//! Like the other Chopper 2 vehicles, these stand on y=0 facing +z.
use crate::{
    compat::{HashMap, OnceLock},
    gltf_models::{SIDES, UNIT_NAMES},
    math::Vec3,
    models::{Model, kind},
};

pub fn library() -> &'static HashMap<&'static str, Model> {
    static MODELS: OnceLock<HashMap<&str, Model>> = OnceLock::new();
    MODELS.get_or_init(|| {
        let mut src = &include_bytes!("../../../assets/export/island.mesh")[..];
        let mut result = HashMap::new();
        while !src.is_empty() {
            let name = core::str::from_utf8(&src[..16])
                .unwrap()
                .trim_end_matches('\0');
            let n = u16::from_le_bytes([src[16], src[17]]) as usize;
            let mut m = Model::default();
            for face in src[18..18 + 21 * n].chunks_exact(21) {
                let v = |i| i16::from_le_bytes([face[i], face[i + 1]]) as f32 / 16000.;
                m.tris
                    .push([0, 6, 12].map(|i| Vec3::new(-v(i), v(i + 2), -v(i + 4))));
                m.albedo.push([18, 19, 20].map(|k| face[k] as f32 / 255.));
            }
            let floor = m
                .tris
                .iter()
                .flatten()
                .map(|p| p.y)
                .fold(f32::MAX, f32::min);
            for p in m.tris.iter_mut().flatten() {
                p.y -= floor;
            }
            result.insert(name, m);
            src = &src[18 + 21 * n..];
        }
        result
    })
}

pub(crate) fn vehicles(unit: &mut [[Model; 2]]) {
    let library = library();
    for (k, sides) in unit.iter_mut().enumerate() {
        let Some(source) = library.get(UNIT_NAMES[k]) else {
            continue;
        };
        let span = |axis: fn(&Vec3) -> f32| {
            let points = || sides[0].tris.iter().flatten().map(axis);
            points().fold(f32::MIN, f32::max) - points().fold(f32::MAX, f32::min)
        };
        let length = span(|v| v.z).max(span(|v| v.x));
        // The new gunship has an exposed mast, with the rotor discs supplied
        // by Chopper 2. Keep their dimensions, shifting them onto the new hubs.
        let gunship = k == kind::GUNSHIP as usize;
        let length = if gunship { 16. } else { length };
        let nose = if k == kind::TANK as usize {
            length * 0.085
        } else if gunship {
            -2.
        } else {
            0.
        };
        for (old, colour) in sides.iter_mut().zip(SIDES) {
            let mut m = source.clone();
            for p in m.tris.iter_mut().flatten() {
                *p = *p * length;
                p.z += nose;
            }
            let mean = m.albedo.iter().map(|c| c[1]).sum::<f32>() / m.albedo.len() as f32;
            for c in &mut m.albedo {
                let tone = (c[0] + c[1] + c[2]) / (3. * mean.max(0.05));
                let paint = if k == kind::DESTROYER as usize {
                    [0.51, 0.56, 0.62]
                } else {
                    colour
                };
                *c = paint.map(|x| {
                    x * match tone {
                        t if t < 0.42 => 0.29,
                        t if t < 0.77 => 0.68,
                        t if t > 1.5 => 1.35,
                        _ => 1.,
                    }
                });
            }
            if gunship {
                m.spinners = core::mem::take(&mut old.spinners);
                for (spin, pivot) in m
                    .spinners
                    .iter_mut()
                    .zip([Vec3::new(0., 6.85, 0.), Vec3::new(-0.4, 5.45, -9.1)])
                {
                    let shift = pivot - spin.pivot;
                    for model in core::iter::once(&mut spin.blades).chain(spin.blur.iter_mut()) {
                        for v in model.tris.iter_mut().flatten() {
                            *v = *v + shift;
                        }
                    }
                    spin.pivot = pivot;
                }
            }
            *old = m;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn baked_faces_are_valid() {
        assert_eq!(library().len(), 27);
        for (name, model) in library() {
            assert!(model.albedo.iter().any(|c| c[1] > 0.), "{name}");
            assert_eq!(model.albedo.len(), model.tris.len());
            for i in 0..model.tris.len() {
                assert!(model.normal(i).length() > 0.99, "{name} {i}");
            }
        }
    }
}
