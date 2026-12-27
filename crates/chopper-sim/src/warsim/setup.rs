//! How a war begins: who holds which site and what each is, and the forces each side starts with.
//!
//! The allies' HQ is the first slot (home), the enemy's the fifth (the C64's enemy HQ pad); `swap` changes
//! them over. The other slots are dealt by how much nearer they are to one HQ than the other (by the
//! ground, not as the crow flies): the nearest third to each side's, the middle third neutral villages.
//! Each side's sites take their roles nearest the HQ first: barracks, factory, depot, radar, ammunition,
//! airfield, then villages; a coastal one is a port; the allies' third is the field hospital.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use alloc::sync::Arc;

use super::entity::{ALLIED, ENEMY};
use super::fmath;
use super::kinds::Kind;
use super::nav::Move;
use super::site::{Site, SiteKind};
use super::war::{Map, Setup, War};

impl War {
    pub fn new(map: Arc<Map>, setup: Setup) -> War {
        War::scaled(map, setup, super::war::SCALE)
    }

    /// A war `scale` times the first one's size (`war::SCALE`).
    pub fn scaled(map: Arc<Map>, setup: Setup, scale: u32) -> War {
        let mut w = War::bare(map.clone(), setup.seed ^ if setup.swap { 0x5A5A_5A5A } else { 0 });
        assert!(matches!(scale, 1 | 2), "unsupported war scale");
        w.scale = scale;
        w.fleet = w.scale > 1;
        w.manpower = [super::economy::MANPOWER * w.scale; 2];
        let slots = &map.layout.slots;
        assert!(slots.len() >= 5, "a war needs at least five sites");
        let hq = if setup.swap { [0, 4] } else { [4, 0] };
        w.hq = hq;
        let nav = &map.nav;
        let far = |a: usize, b: usize| nav.journey(Move::Tracked, a, b).map_or(f32::MAX, |c| c as f32);
        let mut others: Vec<usize> = (0..slots.len()).filter(|&k| !hq.contains(&k)).collect();
        // Nearer the allies' first.
        others.sort_by(|&a, &b| {
            let lean = |k: usize| far(hq[ALLIED as usize], k) - far(hq[ENEMY as usize], k);
            lean(a).total_cmp(&lean(b)).then(a.cmp(&b))
        });
        let third = (others.len() as f32 * 0.35).round() as usize;
        let mut owner: Vec<Option<u8>> = vec![None; slots.len()];
        owner[hq[0]] = Some(ENEMY);
        owner[hq[1]] = Some(ALLIED);
        for &k in &others[..third] {
            owner[k] = Some(ALLIED);
        }
        for &k in &others[others.len() - third..] {
            owner[k] = Some(ENEMY);
        }
        let mut kind = vec![SiteKind::Village; slots.len()];
        kind[hq[0]] = SiteKind::Hq;
        kind[hq[1]] = SiteKind::Hq;
        for side in [ENEMY, ALLIED] {
            let mut mine: Vec<usize> = (0..slots.len()).filter(|&k| owner[k] == Some(side) && !hq.contains(&k)).collect();
            mine.sort_by(|&a, &b| far(hq[side as usize], a).total_cmp(&far(hq[side as usize], b)).then(a.cmp(&b)));
            let mut roles = vec![SiteKind::Barracks, SiteKind::Factory, SiteKind::Depot, SiteKind::Radar, SiteKind::AmmoDump, SiteKind::Airfield];
            if side == ALLIED {
                roles.insert(2, SiteKind::Hospital);
            }
            let mut r = 0;
            for &k in &mine {
                kind[k] = if slots[k].coastal && r >= 2 {
                    SiteKind::Port
                } else if r < roles.len() {
                    r += 1;
                    roles[r - 1]
                } else {
                    SiteKind::Village
                };
            }
        }
        for (k, s) in slots.iter().enumerate() {
            let mut site = Site { kind: kind[k], name: super::site::NAMES[k % super::site::NAMES.len()], u: s.u, v: s.v, radius: if kind[k] == SiteKind::Hq { 40.0 } else { 30.0 }, coastal: s.coastal, owner: owner[k], control: 0, build_at: 0, build: 0, flipped: 0, stock: kind[k].start_stock().map(|n| n * w.scale), wounded: 0, next_ship: 0 };
            site.control = match owner[k] {
                Some(ALLIED) => site.limit(),
                Some(_) => -site.limit(),
                None => 0,
            };
            if let Some((_, period)) = site.production() {
                site.build_at = ((period / w.scale) as f32 * (0.5 + 0.5 * w.rng.unit())) as u32;
            }
            // Its stores are on the books as brought in; a port's first ship comes within two minutes.
            for c in 0..2 {
                w.tally.ledger.imported[c] += site.stock[c] as u64;
            }
            if site.kind == SiteKind::Port {
                site.next_ship = (30.0 * 60.0 + 90.0 * 60.0 * w.rng.unit()) as u32;
            }
            w.sites.push(site);
        }
        // Forces: at each HQ, bunkers, armour, carriers and infantry; at each site held, a bunker and a
        // garrison; tanks at the factories, more infantry at the barracks.
        for side in [ENEMY, ALLIED] {
            for s in 0..w.sites.len() {
                if w.sites[s].owner != Some(side) {
                    continue;
                }
                let force: &[(Kind, usize)] = match w.sites[s].kind {
                    SiteKind::Hq => &[(Kind::Bunker, 2), (Kind::Tank, 3), (Kind::Apc, 3), (Kind::Aa, 1), (Kind::Infantry, 7), (Kind::Truck, 2)],
                    SiteKind::Factory => &[(Kind::Bunker, 1), (Kind::Tank, 2), (Kind::Infantry, 2)],
                    SiteKind::Barracks => &[(Kind::Bunker, 1), (Kind::Infantry, 4)],
                    _ => &[(Kind::Bunker, 1), (Kind::Infantry, 1)],
                };
                // A larger war: missile sites and a radar at the HQ and gunships with it, a missile site
                // at each factory.
                let more: &[(Kind, usize)] = match (w.fleet, w.sites[s].kind) {
                    (true, SiteKind::Hq) => &[(Kind::Sam, 2), (Kind::Radar, 1), (Kind::Gunship, 2)],
                    (true, SiteKind::Factory) => &[(Kind::Sam, 1)],
                    _ => &[],
                };
                let mut i = 0;
                for &(kind, n) in force.iter().chain(more) {
                    let times = if matches!(kind, Kind::Sam | Kind::Radar) { 1 } else { w.scale as usize };
                    for _ in 0..n * times {
                        let r = match kind {
                            Kind::Sam | Kind::Radar => 26.0,
                            Kind::Bunker => 18.0,
                            Kind::Infantry => 8.0,
                            _ => 30.0,
                        };
                        let (u, v) = w.slot(s, i, r, kind);
                        let yaw = fmath::wrap(i as f32 * 1.3);
                        w.spawn(kind, side, u, v, yaw);
                        i += 1;
                    }
                }
            }
        }
        w
    }
}
