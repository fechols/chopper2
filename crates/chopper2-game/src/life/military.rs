//! Military activity observed from the war. All clocks here use the war's
//! 60 Hz ticks. A reused slot is a new unit, never a repair or a delivery.
use super::*;
use chopper::warsim::{
    entity::{ALLIED, Entity, Vid, WRECK_TICKS, what},
    goap::Act,
    kinds::Kind,
    site::SiteKind,
};

use chopper2_render::life::{Field, Freight};
use chopper2_render::quality::reach;

/// How far from the eye camps and troops are handed to the renderer: as far as it ever draws them
/// (`quality::reach`; it draws what the frame has time for).
const CAMPS: f32 = reach::CAMP;
const TROOPS: f32 = reach::PERSON;

fn position(e: &Entity) -> V {
    xz(e.u, e.v) * TEXEL_M
}
fn heading(yaw: f32) -> V {
    let (x, z) = yaw.sin_cos();
    xz(x, z)
}

#[derive(Default, Clone, Copy)]
struct Previous {
    generation: u8,
    alive: bool,
    hp: u16,
    cargo: (u8, u16),
    retreating: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Load,
    Unload,
    Repair,
    Land,
}

struct Visit {
    unit: Vid,
    at: V,
    dir: V,
    start: u32,
    work: Work,
    what: u8,
    side: u8,
}

struct Wreck {
    at: V,
    yaw: f32,
    mesh: u8,
    died: u32,
    lost: u8,
}

#[derive(Default)]
struct Totals {
    loaded: u32,
    unloaded: u32,
    repaired: u32,
    retreats: u32,
    ships: u32,
}

#[derive(Default)]
pub(crate) struct Military {
    last: u32,
    seed: u32,
    camps: Vec<Camp>,
    view: Option<View>,
    previous: Vec<Previous>,
    visits: Vec<Visit>,
    wrecks: Vec<Wreck>,
    totals: Totals,
}

fn ground_vehicle(kind: Kind) -> bool {
    matches!(kind, Kind::Truck | Kind::Tank | Kind::Apc | Kind::Aa)
}

fn withdrawing(w: &War, i: usize) -> bool {
    w.act_of(i) == Act::FallBack
}

impl Military {
    pub(super) fn new(w: &War) -> Self {
        let mut m = Self { seed: w.seed(), last: w.now, ..Self::default() };
        m.sample(w);
        m
    }

    pub(crate) fn observe(&mut self, w: &War) {
        if let Some(view) = &mut self.view
            && let Some(e) = view.unit.and_then(|id| w.get(id))
        {
            view.shot.0 = position(e);
        }
        if w.now < self.last || w.seed() != self.seed {
            let camps = core::mem::take(&mut self.camps);
            *self = Self::new(w);
            self.camps = camps;
        } else if w.now - self.last >= 6 {
            self.last = w.now;
            self.sample(w);
        }
    }

    fn sample(&mut self, w: &War) {
        self.visits.retain(|v| {
            w.now - v.start
                < match v.work {
                    Work::Repair => 125,
                    Work::Land => 590,
                    _ => 300,
                }
                && w.get(v.unit).is_some_and(|e| v.work != Work::Repair || dist2(v.at, position(e)) < 1.)
        });
        self.previous.resize(w.ents.len(), Previous::default());
        for (i, e) in w.ents.iter().enumerate() {
            if !ground_vehicle(e.kind) && e.kind != Kind::Freighter {
                self.previous[i].alive = false;
                continue;
            }
            let retreating = e.alive && e.kind == Kind::Truck && withdrawing(w, i);
            let old = core::mem::replace(
                &mut self.previous[i],
                Previous { generation: e.generation, alive: e.alive, hp: e.hp, cargo: e.cargo, retreating },
            );
            if !old.alive || old.generation != e.generation {
                continue;
            }
            if !e.alive {
                // Ships also retire on reaching their port. Keep only land wrecks.
                if ground_vehicle(e.kind) && w.now.wrapping_sub(e.died) < WRECK_TICKS {
                    self.wrecks.push(Wreck {
                        at: position(e),
                        yaw: e.yaw,
                        mesh: chopper::actors::wreck_of(e.kind.stats().mesh.unwrap()),
                        died: e.died,
                        lost: old.cargo.0,
                    });
                }
                continue;
            }
            let unit = w.vid(i);
            let visit = |work, what| Visit {
                unit,
                at: position(e),
                dir: heading(e.yaw) * if work == Work::Repair { -1. } else { 1. },
                start: w.now,
                work,
                what,
                side: e.side,
            };
            if retreating && !old.retreating {
                self.totals.retreats += 1;
            }
            if e.hp > old.hp && ground_vehicle(e.kind) {
                self.totals.repaired += u32::from(e.hp - old.hp);
                // One crew per repair job, even when the site spends several
                // consecutive seconds servicing the same vehicle.
                self.visits.retain(|v| v.unit != unit || v.work != Work::Repair);
                // Service can also happen as a vehicle drives through.
                // Only set up the workbench beside a stopped vehicle.
                if w.now.wrapping_sub(e.still) > 12 {
                    self.visits.push(visit(Work::Repair, what::NONE));
                }
            }
            if old.cargo.1 == 0 && e.cargo.1 != 0 && e.kind == Kind::Truck {
                self.totals.loaded += 1;
                self.visits.push(visit(Work::Load, e.cargo.0));
            } else if old.cargo.1 != 0 && e.cargo.1 == 0 {
                let work = if e.kind == Kind::Freighter {
                    self.totals.ships += 1;
                    Work::Land
                } else {
                    self.totals.unloaded += 1;
                    Work::Unload
                };
                self.visits.push(visit(work, old.cargo.0));
            }
        }
    }

    #[cfg(feature = "std")]
    pub(super) fn report(&self) -> String {
        let t = &self.totals;
        format!(
            "truck loads = {}, truck deliveries = {}, ship arrivals = {}, fallbacks = {}, points repaired = {}, vehicle wrecks = {}",
            t.loaded,
            t.unloaded,
            t.ships,
            t.retreats,
            t.repaired,
            self.wrecks.len()
        )
    }
}

fn cargo(c: u8) -> Freight {
    match c {
        what::SUPPLY => Freight::Supplies,
        what::AMMO => Freight::Ammo,
        what::WOUNDED => Freight::Medical,
        _ => Freight::Empty,
    }
}

struct Camp {
    site: usize,
    at: V,
    front: V,
}

impl Camp {
    // Find a gently sloping shoulder off the landing pad, with a clear
    // entrance and room for the whole camp. Survey once per island.
    fn survey(h: &Heightfield, traffic: &traffic::Traffic, w: &War) -> Vec<Self> {
        let mut camps = Vec::new();
        for (site, slot) in w.map.layout.slots.iter().enumerate() {
            let centre = xz(slot.u, slot.v) * TEXEL_M;
            let mut best = None;
            let mut cost = f32::MAX;
            for distance in [30., 54., 78.] {
                for i in 0..32 {
                    let front = dir(i as f32 * core::f32::consts::TAU / 32.);
                    let at = centre - front * (slot.half * TEXEL_M + distance);
                    if !traffic::safe(h, at) || traffic.in_town(at) {
                        continue;
                    }
                    let y = h.surface(at.x, at.z);
                    let mut score = distance * 0.009;
                    for x in [-18., -9., 0., 9., 18.] {
                        for z in [-14., -7., 0., 7., 14.] {
                            let p = at + right(front) * x + front * z;
                            if !traffic::safe(h, p)
                                || traffic.in_town(p)
                                || matches!(
                                    class(h, p),
                                    Class::Road | Class::Pad | Class::PadMark | Class::Forest | Class::Rock
                                )
                            {
                                score = f32::MAX;
                                break;
                            }
                            score += (h.surface(p.x, p.z) - y).abs();
                        }
                        if score >= cost {
                            break;
                        }
                    }
                    if score < cost {
                        best = Some(Self { site, at, front });
                        cost = score;
                    }
                }
            }
            camps.extend(best);
        }
        camps
    }
    fn show(&self, h: &Heightfield, w: &War, eye: V, poses: &mut Vec<Pose>) {
        let Some(site) = w.sites.get(self.site) else { return };
        if dist2(self.at, eye) > CAMPS * CAMPS {
            return;
        }
        let Some(side) = site.owner else { return };
        let front = self.front;
        let at = |x: f32, z: f32| traffic::ground(h, self.at - right(front) * x + front * z);
        let put = |form, x, z| Pose::new(Form::Military(form), at(x, z), front, side as u32);
        let medical = site.kind == SiteKind::Hospital;
        let mut tent = put(Field::Tent { medical }, -9., -6.);
        tent.passengers = site.wounded.min(4) as u8;
        poses.push(tent);
        poses.push(put(Field::Tent { medical: false }, 2.5, -6.));
        let mut stock = put(Field::Stores, 11., 3.);
        // One visible case per part-load on hand, capped by rack space.
        stock.stock = site.stock.map(|n| n.div_ceil(20).min(8) as u8);
        poses.push(stock);
        poses.push(put(Field::Generator, 12., -9.));
        let guarded = w.ents.iter().any(|e| {
            e.kind == Kind::Infantry
                && e.alive
                && !e.mounted()
                && e.side == side
                && dist2(position(e), xz(site.u, site.v) * TEXEL_M) < (site.radius * TEXEL_M).powi(2)
        });
        let mut gate = put(Field::Checkpoint { guarded }, -6., 9.);
        gate.phase = w.now as f32 / 60.;
        poses.push(gate);
    }
}

// Select one subject when the requested flight time is reached. If a
// vehicle is destroyed the camera stays at its last position.
struct View {
    unit: Option<Vid>,
    shot: (V, V, f32, f32),
}

pub(super) fn scene(name: &str) -> bool {
    matches!(
        name,
        "camp"
            | "patrol"
            | "logistics"
            | "column"
            | "loading"
            | "unloading"
            | "repairs"
            | "ambush"
            | "aftermath"
            | "dock"
    )
}

impl Military {
    pub(super) fn survey(&mut self, h: &Heightfield, traffic: &traffic::Traffic, w: &War) {
        self.camps = Camp::survey(h, traffic, w);
    }

    // Use the actual wreck model after the war releases its entity slot.
    // These are plain objects without a side, weapon lock or hitbox.
    pub(crate) fn remains(&self, w: &War, h: &Heightfield, centre: (f32, f32), out: &mut Vec<chopper::port::Object>) {
        let eye = xz(centre.0, centre.1) * TEXEL_M;
        let mut local = Vec::new();
        for s in &self.wrecks {
            let d = dist2(s.at, eye);
            if w.now.wrapping_sub(s.died) >= WRECK_TICKS && d < 1200. * 1200. {
                local.push((d, s));
            }
        }
        local.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for (_, s) in local.into_iter().take(16) {
            out.push(chopper::port::Object {
                mesh: s.mesh,
                yaw: s.yaw,
                u: s.at.x / TEXEL_M,
                v: s.at.z / TEXEL_M,
                h: h.surface(s.at.x, s.at.z) / TEXEL_M,
            });
        }
    }

    pub(crate) fn show(&self, w: &War, h: &Heightfield, eye: V, live: &mut Living) {
        let poses = &mut live.poses;
        for camp in &self.camps {
            if w.sites.get(camp.site).is_some_and(|s| s.kind != SiteKind::Village) {
                live.clearings.push((camp.at, 23.));
                camp.show(h, w, eye, poses);
            }
        }
        for (i, e) in w.ents.iter().enumerate() {
            if !e.alive || e.mounted() || !matches!(e.kind, Kind::Infantry | Kind::Truck) {
                continue;
            }
            let p = position(e);
            if dist2(p, eye) > TROOPS * TROOPS {
                continue;
            }
            let form = if e.kind == Kind::Truck {
                let retreat = withdrawing(w, i);
                if e.cargo.1 == 0 && !retreat {
                    continue;
                }
                Field::Truck { load: cargo(e.cargo.0), retreat }
            } else {
                let cover = (e.hit_at != 0 && w.now.wrapping_sub(e.hit_at) < 360) || w.act_of(i) == Act::Cover;
                Field::Squad { men: e.hp.div_ceil(3).min(8) as u8, dug: w.now.wrapping_sub(e.still) >= 1200, cover }
            };
            let mut a = Pose::new(Form::Military(form), traffic::ground(h, p), heading(e.yaw), e.side as u32);
            a.phase = w.now as f32 / 60. + i as f32 * 0.37;
            a.action = (e.moved * TEXEL_M * 60.).min(1.);
            poses.push(a);
        }
        for visit in &self.visits {
            if dist2(visit.at, eye) > 420. * 420. {
                continue;
            }
            let Some(e) = w.get(visit.unit) else { continue };
            if visit.work == Work::Repair && dist2(visit.at, position(e)) >= 1. {
                continue;
            }
            let load = cargo(visit.what);
            let form = match visit.work {
                Work::Repair => Field::Workshop { wide: matches!(e.kind, Kind::Tank | Kind::Apc) },
                Work::Land => Field::Landing { load },
                Work::Load | Work::Unload => Field::Handling { load, loading: visit.work == Work::Load },
            };
            // The crew stays where the transfer occurred. A truck pulling
            // away never drags people or equipment down the road.
            let mut a = Pose::new(Form::Military(form), traffic::ground(h, visit.at), visit.dir, visit.side as u32);
            a.phase = if visit.work == Work::Repair { w.now } else { w.now.saturating_sub(visit.start) } as f32 / 60.;
            a.action = dist2(visit.at, position(e)).sqrt();
            poses.push(a);
        }
        for s in &self.wrecks {
            if dist2(s.at, eye) < 270. * 270. {
                poses.push(Pose::new(
                    Form::Military(Field::Debris { load: cargo(s.lost) }),
                    traffic::ground(h, s.at),
                    heading(s.yaw),
                    0,
                ));
            }
        }
    }

    pub(super) fn aim(&mut self, name: &str, w: &War) {
        let mut unit = None;
        self.view = self.select(name, w, &mut unit).map(|shot| View { unit, shot });
    }

    pub(super) fn view(&self) -> Option<(V, V, f32, f32)> {
        self.view.as_ref().map(|v| v.shot)
    }

    fn select(&self, name: &str, w: &War, track: &mut Option<Vid>) -> Option<(V, V, f32, f32)> {
        let rear = |d: V| unit(right(d) * 0.73 - d);
        match name {
            "camp" => {
                let c = self
                    .camps
                    .iter()
                    .filter(|c| w.sites[c.site].owner.is_some() && w.sites[c.site].kind != SiteKind::Village)
                    .max_by_key(|c| {
                        let s = &w.sites[c.site];
                        (s.kind == SiteKind::Depot, s.owner == Some(ALLIED), s.stock[0])
                    })?;
                Some((c.at, unit(c.front - right(c.front) * 0.32), 43., 18.))
            }
            "aftermath" => {
                let s = self.wrecks.iter().rev().find(|s| w.now.wrapping_sub(s.died) >= WRECK_TICKS)?;
                Some((s.at, rear(heading(s.yaw)), 20., 9.))
            }
            "column" => {
                // The commander assigns individual trips. Only frame a column
                // when two loaded trucks actually share a stretch of road.
                let hauling = |e: &Entity| e.kind == Kind::Truck && e.alive && e.moved > 0. && e.cargo.1 > 0;
                for (i, a) in w.ents.iter().enumerate().filter(|(_, a)| hauling(a)) {
                    let front = heading(a.yaw);
                    for b in w.ents[i + 1..].iter().filter(|b| hauling(b) && a.side == b.side) {
                        let delta = position(b) - position(a);
                        let gap = delta.dot(front).abs();
                        if (13.0..95.).contains(&gap)
                            && delta.dot(right(front)).abs() < 12.
                            && front.dot(heading(b.yaw)) > 0.85
                        {
                            let range = gap.max(29.);
                            return Some((
                                position(a) + delta * 0.5,
                                unit(right(front) * 1.65 - front),
                                range,
                                range * 0.68,
                            ));
                        }
                    }
                }
                None
            }
            "logistics" | "ambush" | "patrol" => {
                let (i, e) = w.ents.iter().enumerate().find(|(i, e)| {
                    e.alive
                        && !e.mounted()
                        && match name {
                            "patrol" => e.kind == Kind::Infantry && e.hp >= 15 && w.now.wrapping_sub(e.still) >= 1200,
                            "ambush" => e.kind == Kind::Truck && withdrawing(w, *i),
                            _ => e.kind == Kind::Truck && e.cargo.1 > 0 && e.moved > 0.,
                        }
                })?;
                *track = Some(w.vid(i));
                let d = heading(e.yaw);
                Some(if name == "patrol" {
                    (position(e), unit(d + right(d) * 0.48), 21., 7.)
                } else if name == "ambush" {
                    (position(e), unit(right(d) * (-1.) - d), 18., 16.)
                } else {
                    (position(e), rear(d), 23., 11.)
                })
            }
            _ => {
                let activity = match name {
                    "loading" => Work::Load,
                    "unloading" => Work::Unload,
                    "repairs" => Work::Repair,
                    "dock" => Work::Land,
                    _ => return None,
                };
                let v = self.visits.iter().find(|v| v.work == activity)?;
                Some(match activity {
                    Work::Land => (v.at, rear(v.dir), 32., 17.),
                    Work::Repair => (v.at, unit(v.dir * (-0.48) - right(v.dir)), 15., 8.),
                    _ => (v.at - v.dir * 4., rear(v.dir), 16., 7.),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_load_never_arrives_and_its_wreck_outlives_the_slot() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let mut w = crate::war::start(&world, 1983);
        let i = w.ents.iter().position(|e| e.kind == Kind::Truck).unwrap();
        let van = w.vid(i);
        let p = position(&w.ents[i]);
        let centre = (w.ents[i].u, w.ents[i].v);
        let mut m = Military::new(&w);
        w.now = 6;
        w.ents[i].cargo = (what::AMMO, 20);
        m.observe(&w);
        m.observe(&w);
        assert_eq!(m.totals.loaded, 1);
        let mut live = Living::default();
        m.show(&w, h, p, &mut live);
        assert!(live.poses.iter().any(|a| matches!(a.form, Form::Military(Field::Truck { load: Freight::Ammo, .. }))));
        assert!(w.hurt(van, 100));
        w.now += 6;
        m.observe(&w);
        assert_eq!(m.totals.unloaded, 0);
        assert!(m.visits.is_empty());
        assert_eq!(m.wrecks.len(), 1);
        assert_eq!(m.wrecks[0].lost, what::AMMO);
        let mut objects = Vec::new();
        m.remains(&w, h, centre, &mut objects);
        assert!(objects.is_empty(), "the war still draws this wreck");
        w.now += WRECK_TICKS;
        let next = w.spawn(Kind::Tank, ALLIED, centre.0 + 10., centre.1, 0.).unwrap();
        assert_eq!(van.index(), next.index());
        assert_ne!(van, next);
        m.observe(&w);
        assert_eq!(m.totals.repaired, 0);
        m.remains(&w, h, centre, &mut objects);
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].mesh, chopper::actors::wreck_of(chopper::actors::kind::TRUCK));
        assert_eq!((objects[0].u, objects[0].v), centre);
        assert!(w.get(van).is_none());
        assert!(
            w.take_events()
                .iter()
                .any(|e| matches!(e, chopper::warsim::Event::CargoLost { what: what::AMMO, amount: 20, .. }))
        );
        w.now = 0;
        m.observe(&w);
        assert!(m.wrecks.is_empty() && m.visits.is_empty());
    }

    #[test]
    fn a_crew_services_one_stopped_vehicle_and_packs_up_when_it_moves() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let mut w = crate::war::start(&world, 1983);
        let i = w.ents.iter().position(|e| e.kind == Kind::Tank).unwrap();
        w.ents[i].hp -= 5;
        let mut m = Military::new(&w);
        for step in 1..=2 {
            w.now = step * 60;
            w.ents[i].hp += 1;
            m.observe(&w);
            assert_eq!(m.visits.len(), 1);
            assert_eq!(m.visits[0].unit, w.vid(i));
        }
        assert_eq!(m.totals.repaired, 2);
        w.now += 6;
        w.ents[i].u += 1.;
        w.ents[i].still = w.now - 1;
        w.ents[i].hp += 1;
        m.observe(&w);
        assert!(m.visits.is_empty());
        assert_eq!(m.totals.repaired, 3);
    }

    #[test]
    fn the_depot_changes_hands_and_draws_only_its_current_stores() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let mut w = crate::war::start(&world, 1983);
        let h = &world.heightfield;
        let mut m = Military::new(&w);
        let traffic = traffic::Traffic::new(&world, &w, chopper2_render::life::Density::default());
        m.survey(h, &traffic, &w);
        let c = m.camps.iter().find(|c| w.sites[c.site].kind == SiteKind::Depot).unwrap();
        assert!(!traffic.in_town(c.at));
        assert!(traffic::safe(h, c.at));
        let i = c.site;
        for (side, stock, expected) in [(0, [80, 0], [4, 0]), (1, [0, 250], [0, 8])] {
            w.sites[i].stock = stock;
            w.sites[i].owner = Some(side);
            let mut poses = Vec::new();
            c.show(h, &w, c.at, &mut poses);
            let rack = poses.iter().find(|a| matches!(a.form, Form::Military(Field::Stores))).unwrap();
            assert_eq!(rack.stock, expected);
            assert!(poses.iter().all(|a| a.variant == side as u32));
        }
        w.sites[i].owner = None;
        let mut poses = Vec::new();
        c.show(h, &w, c.at, &mut poses);
        assert!(poses.is_empty());
    }

    #[test]
    fn a_column_requires_two_moving_loaded_trucks_on_the_same_side() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let mut w = crate::war::start(&world, 1983);
        let mut m = Military::new(&w);
        let mut a = Entity::new(Kind::Truck, ALLIED, 128., 128., 0.);
        a.moved = 0.02;
        a.cargo = (what::SUPPLY, 60);
        let mut b = a;
        b.v += 4.;
        w.ents = vec![a, b];
        m.aim("column", &w);
        assert!(m.view().is_some());
        for i in 0..4 {
            let mut c = b;
            match i {
                0 => c.side = 0,
                1 => c.moved = 0.,
                2 => c.yaw = core::f32::consts::PI,
                _ => c.cargo = (what::NONE, 0),
            }
            w.ents[1] = c;
            m.aim("column", &w);
            assert!(m.view().is_none());
        }
    }
}
