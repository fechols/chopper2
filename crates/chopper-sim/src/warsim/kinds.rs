//! What the war's entities are: per kind, toughness, speed, how they move, armour, weapon, seats, sight,
//! the ammunition carried and what rearming costs, and the supply it takes to build.
//!
//! Hit points are the C64 war's: the player's gun (2 a hit) and missiles (40)
//! are tuned to them. An infantry squad is one entity of eight men, three hit points each.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::nav::Move;
use crate::actors::kind as mesh;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    Infantry,
    Truck,
    Apc,
    Tank,
    Aa,
    Bunker,
    /// A supply ship: sails in from the sea to a port and unloads (W4).
    Freighter,
    // What a war larger than the first has besides (`War::fleet`, W13): air, air defence and the sea.
    /// A helicopter gunship: flies over the ground, with the attacks.
    Gunship,
    /// A missile site: shoots only at what flies.
    Sam,
    /// A radar: its side's guns and missile sites near it see aircraft further.
    Radar,
    /// Armed boats: out of a port and along the coast, at ships, boats and what stands near the shore.
    Gunboat,
    MissileBoat,
}
pub const KINDS: usize = 12;

/// What a weapon's damage depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Armour {
    Soft,
    Light,
    Heavy,
    Air,
    Structure,
}

#[derive(Clone, Copy, Debug)]
pub struct Weapon {
    /// Texels.
    pub range: f32,
    /// Ticks between shots.
    pub reload: u16,
    /// The chance of a hit at point-blank range (half that at full range).
    pub hit: f32,
    /// Damage a hit by the target's armour (0: cannot hurt it, so never aims at it).
    pub damage: [u8; 5],
}

#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub name: &'static str,
    pub hp: u16,
    /// Texels a tick on good going (a road, or open ground on foot).
    pub speed: f32,
    /// Radians a tick.
    pub turn: f32,
    pub moves: Option<Move>,
    pub armour: Armour,
    pub weapon: Option<Weapon>,
    /// Squads it carries.
    pub seats: u8,
    /// How far it looks for something to shoot, texels.
    pub sight: f32,
    /// The old war's mesh kind (`actors::kind`), if it has a model yet.
    pub mesh: Option<u8>,
    /// Its worth in a fight, for the commander's sums (an infantry squad's at full strength).
    pub value: u16,
    /// Men in a full squad (infantry); else 0.
    pub men: u8,
    /// Shots carried when full (0: none, or never runs out: a bunker's).
    pub ammo: u8,
    /// A full rearm's cost in ammunition (a site's stock), and the supply it takes to build one.
    pub rearm: u16,
    pub cost: u16,
}

const STATS: [Stats; KINDS] = [
    Stats {
        name: "infantry",
        hp: 24,
        speed: 0.022,
        turn: 0.3,
        moves: Some(Move::Tracked),
        armour: Armour::Soft,
        weapon: Some(Weapon { range: 30.0, reload: 60, hit: 0.5, damage: [3, 2, 2, 1, 1] }),
        seats: 0,
        sight: 80.0,
        mesh: None,
        value: 2,
        men: 8,
        ammo: 100,
        rearm: 3,
        cost: 8,
    },
    Stats {
        name: "truck",
        hp: 8,
        speed: 0.125,
        turn: 0.05,
        moves: Some(Move::Wheeled),
        armour: Armour::Soft,
        weapon: None,
        seats: 0,
        sight: 60.0,
        mesh: Some(mesh::TRUCK),
        value: 0,
        men: 0,
        ammo: 0,
        rearm: 0,
        cost: 10,
    },
    Stats {
        name: "apc",
        hp: 20,
        speed: 0.11,
        turn: 0.05,
        moves: Some(Move::Tracked),
        armour: Armour::Light,
        weapon: Some(Weapon { range: 38.0, reload: 45, hit: 0.5, damage: [3, 1, 0, 1, 0] }),
        seats: 2,
        sight: 80.0,
        mesh: Some(mesh::APC),
        value: 2,
        men: 0,
        ammo: 150,
        rearm: 4,
        cost: 20,
    },
    Stats {
        name: "tank",
        hp: 40,
        speed: 0.07,
        turn: 0.035,
        moves: Some(Move::Tracked),
        armour: Armour::Heavy,
        weapon: Some(Weapon { range: 62.0, reload: 180, hit: 0.55, damage: [6, 10, 9, 0, 8] }),
        seats: 0,
        sight: 100.0,
        mesh: Some(mesh::TANK),
        value: 4,
        men: 0,
        ammo: 30,
        rearm: 6,
        cost: 40,
    },
    Stats {
        name: "aa",
        hp: 16,
        speed: 0.07,
        turn: 0.04,
        moves: Some(Move::Tracked),
        armour: Armour::Light,
        weapon: Some(Weapon { range: 70.0, reload: 30, hit: 0.45, damage: [2, 1, 0, 4, 0] }),
        seats: 0,
        sight: 110.0,
        mesh: Some(mesh::AA),
        value: 2,
        men: 0,
        ammo: 200,
        rearm: 5,
        cost: 25,
    },
    Stats {
        name: "bunker",
        hp: 60,
        speed: 0.0,
        turn: 0.0,
        moves: None,
        armour: Armour::Structure,
        weapon: Some(Weapon { range: 50.0, reload: 60, hit: 0.5, damage: [4, 4, 3, 2, 0] }),
        seats: 0,
        sight: 60.0,
        mesh: Some(mesh::BUNKER),
        value: 3,
        men: 0,
        ammo: 0,
        rearm: 0,
        cost: 30,
    },
    Stats {
        name: "freighter",
        hp: 30,
        speed: 0.1,
        turn: 0.02,
        moves: Some(Move::Boat),
        armour: Armour::Light,
        weapon: None,
        seats: 0,
        sight: 60.0,
        mesh: Some(mesh::GUNBOAT),
        value: 0,
        men: 0,
        ammo: 0,
        rearm: 0,
        cost: 0,
    },
    Stats {
        name: "gunship",
        hp: 34,
        speed: 0.2,
        turn: 0.06,
        moves: Some(Move::Tracked),
        armour: Armour::Air,
        weapon: Some(Weapon { range: 55.0, reload: 50, hit: 0.55, damage: [5, 6, 6, 2, 4] }),
        seats: 0,
        sight: 130.0,
        mesh: Some(mesh::GUNSHIP),
        value: 5,
        men: 0,
        ammo: 40,
        rearm: 8,
        cost: 60,
    },
    Stats {
        name: "sam",
        hp: 30,
        speed: 0.0,
        turn: 0.0,
        moves: None,
        armour: Armour::Structure,
        weapon: Some(Weapon { range: 150.0, reload: 300, hit: 0.6, damage: [0, 0, 0, 8, 0] }),
        seats: 0,
        sight: 170.0,
        mesh: Some(mesh::SAM),
        value: 2,
        men: 0,
        ammo: 0,
        rearm: 0,
        cost: 40,
    },
    Stats {
        name: "radar",
        hp: 20,
        speed: 0.0,
        turn: 0.0,
        moves: None,
        armour: Armour::Structure,
        weapon: None,
        seats: 0,
        sight: 200.0,
        mesh: Some(mesh::RADAR),
        value: 1,
        men: 0,
        ammo: 0,
        rearm: 0,
        cost: 30,
    },
    Stats {
        name: "gunboat",
        hp: 30,
        speed: 0.12,
        turn: 0.03,
        moves: Some(Move::Boat),
        armour: Armour::Light,
        weapon: Some(Weapon { range: 45.0, reload: 40, hit: 0.5, damage: [4, 4, 1, 1, 2] }),
        seats: 0,
        sight: 100.0,
        mesh: Some(mesh::GUNBOAT),
        value: 0,
        men: 0,
        ammo: 0,
        rearm: 0,
        cost: 30,
    },
    Stats {
        name: "missile-boat",
        hp: 26,
        speed: 0.14,
        turn: 0.03,
        moves: Some(Move::Boat),
        armour: Armour::Light,
        weapon: Some(Weapon { range: 90.0, reload: 200, hit: 0.55, damage: [2, 10, 10, 0, 8] }),
        seats: 0,
        sight: 120.0,
        mesh: Some(mesh::MISSILE_BOAT),
        value: 0,
        men: 0,
        ammo: 0,
        rearm: 0,
        cost: 45,
    },
];

impl Kind {
    pub const ALL: [Kind; KINDS] = [Kind::Infantry, Kind::Truck, Kind::Apc, Kind::Tank, Kind::Aa, Kind::Bunker, Kind::Freighter, Kind::Gunship, Kind::Sam, Kind::Radar, Kind::Gunboat, Kind::MissileBoat];

    pub fn stats(self) -> &'static Stats {
        &STATS[self as usize]
    }
    pub fn name(self) -> &'static str {
        self.stats().name
    }
    /// Hauls stock (a truck, a ship): never sent to fight.
    pub fn hauler(self) -> bool {
        matches!(self, Kind::Truck | Kind::Freighter)
    }
    /// Height above the surface, in map texels (45 m for a gunship).
    pub fn altitude(self) -> f32 {
        if self.flies() { 45.0 / 8.0 } else { 0.0 }
    }

    pub fn flies(self) -> bool {
        self == Kind::Gunship
    }
    /// An armed boat: on patrol from its port, not the commander's to send.
    pub fn naval(self) -> bool {
        matches!(self, Kind::Gunboat | Kind::MissileBoat)
    }
    /// The commander's to send to a fight: what moves, and is neither a hauler nor a boat.
    pub fn drafted(self) -> bool {
        self.stats().moves.is_some() && !self.hauler() && !self.naval()
    }
    /// Shoots at aircraft with a radar's help (`War::radar_near`).
    pub fn air_defence(self) -> bool {
        matches!(self, Kind::Aa | Kind::Sam)
    }
}
