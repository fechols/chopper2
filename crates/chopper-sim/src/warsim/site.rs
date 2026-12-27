//! Sites: the places the war is about. Each has an owner, a control count that infantry standing in it
//! move (only infantry take ground; armour clears the way), and a function. In W1 the HQ, factory and
//! barracks produce; the others are worth taking and come alive with the economy (W4).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::kinds::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
#[derive(serde::Serialize, serde::Deserialize)]
pub enum SiteKind {
    /// Lose it and the war is lost.
    Hq,
    /// Builds vehicles.
    Factory,
    /// Trains infantry.
    Barracks,
    Depot,
    AmmoDump,
    Radar,
    Airfield,
    Hospital,
    Port,
    /// Nothing but the ground: somewhere to hold.
    Village,
}

impl SiteKind {
    pub fn name(self) -> &'static str {
        ["HQ", "factory", "barracks", "depot", "ammo dump", "radar", "airfield", "hospital", "port", "village"][self as usize]
    }
    /// What it is worth to a commander.
    pub fn worth(self) -> f32 {
        match self {
            SiteKind::Hq => 4.0,
            SiteKind::Factory | SiteKind::Barracks => 2.5,
            SiteKind::Village => 1.0,
            _ => 1.5,
        }
    }
}

/// The sites' names, by slot (the radio says "DEPOT CEDAR").
pub const NAMES: [&str; 26] = [
    "ANVIL", "BRAMBLE", "CEDAR", "DUNE", "EMBER", "FALCON", "GRANITE", "HOLLY", "IRON", "JUNIPER", "KESTREL", "LANTERN", "MARLIN", "NETTLE",
    "ORCHARD", "PIKE", "QUARRY", "RAVEN", "SPARROW", "THISTLE", "UMBER", "VIPER", "WILLOW", "XENON", "YARROW", "ZEPHYR",
];

impl Site {
    pub fn caption(&self) -> chopper_text::Phrase {
        use chopper_text::{Key as K, Phrase as P};
        let kind = [K::Hq, K::Factory, K::Barracks, K::Depot, K::AmmoDump, K::Radar, K::Airfield, K::Hospital, K::Port, K::Village][self.kind as usize];
        P::new(K::Site, [kind.into(), P::Town(self.name)])
    }
    /// How the radio names it: "DEPOT CEDAR".
    pub fn called(&self) -> String {
        format!("{} {}", self.kind.name().to_uppercase(), self.name)
    }
}

/// Control runs from -LIMIT (the enemy's) to +LIMIT (the allies'), twice that at an HQ.
pub const LIMIT: i16 = 100;

#[derive(Clone, Debug)]
pub struct Site {
    pub kind: SiteKind,
    /// What the radio calls it (`NAMES`, by its slot).
    pub name: &'static str,
    pub u: f32,
    pub v: f32,
    /// Infantry within this many texels count towards its control.
    pub radius: f32,
    pub coastal: bool,
    pub owner: Option<u8>,
    /// Signed by side: the allies' way positive.
    pub control: i16,
    /// When it next produces, and the place in its production cycle.
    pub build_at: u32,
    pub build: u8,
    /// When it last changed hands.
    pub flipped: u32,
    /// Stock held: supply, ammunition (`entity::what`).
    pub stock: [u32; 2],
    /// Wounded men waiting here for the hospital.
    pub wounded: u32,
    /// A port's next ship (tick).
    pub next_ship: u32,
}

impl SiteKind {
    /// Stock a site of this kind starts with: (supply, ammunition).
    pub fn start_stock(self) -> [u32; 2] {
        match self {
            SiteKind::Hq => [150, 100],
            SiteKind::Depot => [200, 60],
            SiteKind::AmmoDump => [20, 200],
            SiteKind::Factory => [100, 0],
            SiteKind::Barracks => [40, 30],
            SiteKind::Port => [60, 40],
            SiteKind::Village => [0, 10],
            _ => [20, 20],
        }
    }

    /// What the quartermaster keeps here (`economy`): (supply, ammunition). Below it, trucks bring more;
    /// above it, the surplus can be taken elsewhere.
    pub fn keeps(self) -> [u32; 2] {
        match self {
            SiteKind::Hq => [50, 60],
            SiteKind::Factory => [140, 0],
            SiteKind::Barracks => [40, 30],
            // The stores: whatever they have is for others.
            SiteKind::Depot | SiteKind::Port => [0, 0],
            SiteKind::AmmoDump => [0, 0],
            // Outposts keep what they have; units rearm at the HQ, the barracks and the stores.
            _ => [0, 0],
        }
    }
}

impl Site {
    pub fn limit(&self) -> i16 {
        if self.kind == SiteKind::Hq { 2 * LIMIT } else { LIMIT }
    }

    /// What it builds next and how long that takes (ticks), if it builds at all.
    pub fn production(&self) -> Option<(Kind, u32)> {
        const FACTORY: [Kind; 5] = [Kind::Tank, Kind::Apc, Kind::Tank, Kind::Aa, Kind::Apc];
        let k = self.build as usize;
        match self.kind {
            SiteKind::Hq => Some(([Kind::Infantry, Kind::Apc, Kind::Infantry, Kind::Tank][k % 4], 50 * 60)),
            SiteKind::Factory => Some((FACTORY[k % FACTORY.len()], 45 * 60)),
            SiteKind::Barracks => Some((Kind::Infantry, 30 * 60)),
            _ => None,
        }
    }
}
