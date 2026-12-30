//! What a mesh's faces are made of, for their texture (`surface.glsl`, `texture.glsl`): a tile of the
//! material is laid on each face by the GPU, scaling its lit colour about 1. No mesh has texture
//! coordinates and none of the models keeps its materials' names, so a face's material is told from
//! what the thing is and from the face's colour and normal, once, where its mesh is made.

use chopper_world::math::Vec3;

/// A material: its number is its tile's place in `assets/surface/surface.ktx2`, plus 1 (0: none). It
/// goes to the GPU in the high four bits of a face's colour's fourth byte (`Lit::surfaced`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Surface {
    None = 0,
    /// Painted sheet metal: vehicles, aircraft, ships.
    Paint = 1,
    /// Bare, worn metal.
    Metal = 2,
    Rubber = 3,
    /// Moulded plastic and crackle paint (no mesh is of it now: the cockpit is drawn as it was).
    Panel = 4,
    /// Cloth: clothes, canvas, tents, seats.
    Fabric = 5,
    /// Fur and feathers.
    Hide = 6,
    Wood = 7,
    /// A plastered wall.
    Wall = 8,
    Roof = 9,
    Concrete = 10,
    Bark = 11,
    Leaf = 12,
    Needle = 13,
    /// Grass and reeds.
    Blade = 14,
    Stone = 15,
}

impl Surface {
    /// The tiles in the cartridge, in layer order (`assets/surface/bake.py` has the same list; a
    /// tile's side in metres is `surface.glsl`'s).
    pub const LAYERS: [&'static str; 15] = ["paint", "metal", "rubber", "panel", "fabric", "hide", "wood", "wall", "roof", "concrete", "bark", "leaf", "needle", "blade", "stone"];

    /// As the high four bits of a colour's fourth byte.
    pub const fn bits(self) -> u8 {
        (self as u8) << 4
    }
}

/// What kind of thing a face belongs to: what its colour is taken to mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    /// A vehicle, an aircraft or a ship.
    Machine,
    Building,
    /// A broadleaved tree or a shrub.
    Tree,
    Conifer,
    Rock,
    /// A person.
    Person,
    Animal,
    /// A stall, a tent, a crate: wood and cloth.
    Camp,
}

/// The material of a face of colour `c` in full sun whose normal is `n` (in its mesh: +y up).
pub fn guess(thing: Thing, c: [f32; 3], n: Vec3) -> Surface {
    let light = (c[0] + c[1] + c[2]) / 3.0;
    let (most, least) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let grey = most - least < 0.07;
    let green = c[1] > c[0] * 1.08 && c[1] > c[2] * 1.08;
    let brown = c[0] > c[1] && c[1] >= c[2] && c[0] - c[2] > 0.08 && light < 0.5;
    let red = c[0] > c[1] * 1.35 && c[0] > c[2] * 1.35;
    match thing {
        Thing::Machine if light < 0.1 => Surface::Rubber,
        Thing::Machine if grey && light < 0.3 => Surface::Metal,
        Thing::Machine => Surface::Paint,
        Thing::Building if n.y > 0.25 && n.y < 0.98 => Surface::Roof,
        Thing::Building if brown => Surface::Wood,
        Thing::Building if grey && light < 0.55 => Surface::Concrete,
        Thing::Building if red && n.y > 0.25 => Surface::Roof,
        Thing::Building => Surface::Wall,
        Thing::Tree if green => Surface::Leaf,
        Thing::Tree => Surface::Bark,
        Thing::Conifer if green => Surface::Needle,
        Thing::Conifer => Surface::Bark,
        Thing::Rock => Surface::Stone,
        Thing::Person => Surface::Fabric,
        Thing::Animal => Surface::Hide,
        Thing::Camp if brown => Surface::Wood,
        Thing::Camp => Surface::Fabric,
    }
}

/// The material of a face of something whose kind is not known (the base's scenery, by its colours):
/// greens are leaves, browns wood, and the rest a building's.
pub fn guess_scenery(c: [f32; 3], n: Vec3) -> Surface {
    if c[1] > c[0] * 1.08 && c[1] > c[2] * 1.08 {
        return Surface::Leaf;
    }
    guess(Thing::Building, c, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_material_fits_four_bits_and_has_a_tile() {
        assert_eq!(Surface::Stone as usize, Surface::LAYERS.len());
        assert_eq!(Surface::Stone.bits(), 0xf0);
        assert_eq!(guess(Thing::Machine, [0.02; 3], Vec3::new(0.0, 1.0, 0.0)), Surface::Rubber);
        assert_eq!(guess(Thing::Conifer, [0.1, 0.3, 0.1], Vec3::new(0.0, 1.0, 0.0)), Surface::Needle);
        assert_eq!(guess(Thing::Tree, [0.3, 0.2, 0.1], Vec3::new(1.0, 0.0, 0.0)), Surface::Bark);
    }
}
