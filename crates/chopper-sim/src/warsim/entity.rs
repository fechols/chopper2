//! The war's entities: a vehicle, a bunker or an infantry squad each, in a pool of `MAX`.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::goap::Plan;
use super::kinds::Kind;

/// The most entities at once (below `PLAYER`'s slot).
pub const MAX: usize = 1000;
/// A slot is not reused until its wreck has stood this long (ticks).
pub const WRECK_TICKS: u32 = 30 * 60;
/// No group.
pub const NO_GROUP: u16 = u16::MAX;
pub const ENEMY: u8 = 0;
pub const ALLIED: u8 = 1;

/// An entity's id: its slot (10 bits) and the slot's generation (6 bits), so a stale id names nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Vid(pub u16);

impl Vid {
    pub const NONE: Vid = Vid(0xFFFF);
    /// The player's helicopter, as a target or the one who fired.
    pub const PLAYER: Vid = Vid(0xFFFE);
    pub fn new(index: usize, generation: u8) -> Self {
        Vid(index as u16 | (generation as u16 & 63) << 10)
    }
    pub fn index(self) -> usize {
        (self.0 & 0x3FF) as usize
    }
    pub fn is_none(self) -> bool {
        self == Vid::NONE
    }
}

/// What its group wants of it: go to a point (by way of a site's flow field), take or hold a site, or
/// fall back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    None,
    Go { site: u8, u: f32, v: f32 },
    Assault { site: u8, u: f32, v: f32 },
    Hold { site: u8, u: f32, v: f32 },
    Withdraw { site: u8, u: f32, v: f32 },
}

impl Order {
    /// The point it is to be at and the site whose field leads there.
    pub fn point(self) -> Option<(u8, f32, f32)> {
        match self {
            Order::None => None,
            Order::Go { site, u, v } | Order::Assault { site, u, v } | Order::Hold { site, u, v } | Order::Withdraw { site, u, v } => Some((site, u, v)),
        }
    }
}

/// What a hauler carries (`Entity::cargo`) or is asked to move.
pub mod what {
    pub const SUPPLY: u8 = 0;
    pub const AMMO: u8 = 1;
    /// Wounded men, to the hospital.
    pub const WOUNDED: u8 = 2;
    pub const NONE: u8 = 0xFF;
}

/// A hauler's errand (`economy`): a truck's from one site to another with a load, a ship's to its port.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    None,
    Haul { from: u8, to: u8, what: u8 },
    Ship { port: u8, docked: u32 },
    Patrol { home: u8, to: u8 },
}

/// Its own mind: the goal it chose, the plan to it, and where it is in the plan.
#[derive(Clone, Copy, Debug, Default)]
pub struct Brain {
    pub goal: u32,
    pub plan: Plan,
    pub step: u8,
    pub facts: u32,
    pub planned_at: u32,
    /// Think again next tick (hit, ordered, its carrier lost).
    pub dirty: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Entity {
    pub kind: Kind,
    pub side: u8,
    pub alive: bool,
    pub generation: u8,
    pub u: f32,
    pub v: f32,
    pub yaw: f32,
    /// Texels moved last tick.
    pub moved: f32,
    pub hp: u16,
    /// Ticks until it can fire again.
    pub cool: u16,
    pub target: Vid,
    pub group: u16,
    pub order: Order,
    /// The carrier it is riding in, and the one it is to board.
    pub carrier: Vid,
    pub ride: Vid,
    /// Squads aboard (a carrier).
    pub aboard: u8,
    /// Shots left (`Stats::ammo` when full).
    pub ammo: u8,
    /// A hauler's errand and load: what (`what`), how much.
    pub job: Job,
    pub cargo: (u8, u16),
    /// When it was last hit (ticks).
    pub hit_at: u32,
    /// The site it is falling back to.
    pub fall_to: u8,
    pub brain: Brain,
    pub died: u32,
    pub kills: u16,
    /// When it last moved (the war's tick): infantry that have stood a while are dug in, a vehicle
    /// that has stopped can be hull down.
    pub still: u32,
    /// Where it is making for on its own account (woods to take cover in, a gun's new position).
    pub spot: (f32, f32),
    /// The way it is going (radians, as `yaw`): its heading, but on snow and mud a vehicle slides on
    /// the way it was going while its nose comes round.
    pub course: f32,
    /// Learning (`doctrine`): its nerve for these ten seconds, the choices it has faced in them (a bit
    /// each), and the damage it has done and taken in them.
    pub nerve: u8,
    pub tried: u8,
    pub dealt: u16,
    pub taken: u16,
}

impl Entity {
    pub fn new(kind: Kind, side: u8, u: f32, v: f32, yaw: f32) -> Self {
        Entity {
            kind,
            side,
            alive: true,
            generation: 0,
            u,
            v,
            yaw,
            moved: 0.0,
            hp: kind.stats().hp,
            cool: 0,
            target: Vid::NONE,
            group: NO_GROUP,
            order: Order::None,
            carrier: Vid::NONE,
            ride: Vid::NONE,
            aboard: 0,
            ammo: kind.stats().ammo,
            job: Job::None,
            cargo: (what::NONE, 0),
            hit_at: 0,
            fall_to: 0,
            brain: Brain { dirty: true, ..Default::default() },
            died: 0,
            kills: 0,
            still: 0,
            spot: (u, v),
            course: yaw,
            nerve: 128,
            tried: 0,
            dealt: 0,
            taken: 0,
        }
    }
    pub fn vid(&self, index: usize) -> Vid {
        Vid::new(index, self.generation)
    }
    pub fn mounted(&self) -> bool {
        !self.carrier.is_none()
    }
    /// Infantry: men left in the squad.
    pub fn men(&self) -> u8 {
        if self.kind == Kind::Infantry { self.hp.div_ceil(3) as u8 } else { 0 }
    }
    /// Worth in a fight, by what is left of it.
    pub fn value(&self) -> f32 {
        let s = self.kind.stats();
        s.value as f32 * if self.kind == Kind::Infantry { self.hp as f32 / s.hp as f32 } else { 1.0 }
    }
    /// Whether it can fire (a bunker never runs out).
    pub fn armed(&self) -> bool {
        self.kind.stats().ammo == 0 || self.ammo > 0
    }
    /// Short of ammunition: under a quarter left.
    pub fn short(&self) -> bool {
        let full = self.kind.stats().ammo;
        full > 0 && (self.ammo as u32) * 4 < full as u32
    }
    pub fn suppressed(&self, now: u32) -> bool {
        self.hit_at != 0 && now.wrapping_sub(self.hit_at) < 120
    }
}
