//! One civilian day lasts 30 flight minutes, beginning at 07:00. Walkers
//! keep their jobs, addresses and shopping through interruptions.
use super::*;

const HOUR: u32 = 750;
const DAY: u32 = HOUR * 24;

pub(in crate::life) fn morning(t: u32) -> bool {
    t % DAY < HOUR * 2
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
enum Job {
    #[default]
    Local,
    Student,
    Shopper,
    Vendor,
    Commuter,
    Night,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
enum Task {
    #[default]
    Roam,
    Home,
    Work,
    School,
    Recess,
    Market,
    Serve,
    Bus,
    Shelter,
}

#[derive(Clone, Copy, Default)]
struct Door {
    corner: usize,
    at: V,
    across: V,
}

#[derive(Default)]
pub(super) struct Routine {
    job: Job,
    home: Door,
    task: Task,
    door: Door,
    pub(super) present: bool,
    pub(super) bag: bool,
    checkout: u32,
    counter: f32,
    aisle: u8,
    // Stored on boarding, independent of any subsequent change of orders.
    pub(super) commuting: bool,
    pub(super) displaced: bool,
}

/// Workers own the timetables, including all the members of a given home.
/// Road crossings, seats and access to shop stock still have one writer.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(in crate::life) struct Resident {
    pub id: usize,
    pub home: usize,
    job: Job,
}
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(in crate::life) struct Intention {
    pub id: usize,
    task: Task,
    shopping: bool,
    emergency: bool,
}
impl Resident {
    pub(in crate::life) fn intention(self, t: u32) -> Intention {
        let id = self.id;
        let time = t % DAY;
        let lag = (id as u32 * 83) % 330;
        let shift = (lag..9 * HOUR + lag).contains(&time);
        let shopping = match self.job {
            Job::Vendor => false,
            Job::Shopper => (HOUR / 2 + lag..8 * HOUR + lag).contains(&time),
            Job::Local if shift => (4 * HOUR + lag..6 * HOUR + lag).contains(&time),
            _ => (9 * HOUR + lag..11 * HOUR + lag).contains(&time),
        };
        let task = match self.job {
            Job::Commuter if time >= lag && morning(t) => Task::Bus,
            Job::Vendor => Task::Serve,
            Job::Student if (3 * HOUR + lag..4 * HOUR + lag).contains(&time) => Task::Recess,
            Job::Student if (HOUR / 2 + lag..7 * HOUR + lag).contains(&time) => Task::School,
            Job::Local | Job::Commuter if shift => Task::Work,
            _ => Task::Home,
        };
        Intention { id, task, shopping, emergency: self.job == Job::Shopper }
    }
}
impl Community {
    pub(in crate::life) fn roster(&self) -> Vec<Resident> {
        self.people.iter().enumerate().map(|(id, w)| Resident { id, home: w.household, job: w.plan.job }).collect()
    }
}

impl Routine {
    pub(super) fn bus(&self) -> bool {
        self.task == Task::Bus
    }
    pub(super) fn goal(&self) -> Option<usize> {
        (!matches!(self.task, Task::Roam | Task::Bus)).then_some(self.door.corner)
    }
    pub(super) fn destination(&self, t: u32, id: usize) -> V {
        let front = right(self.door.across);
        let shift = ((id % 5) as f32 - 2.) * 0.91;
        let line = (id / 5 % 3) as f32 * 0.8;
        let (x, z) = match self.task {
            Task::Serve => match self.aisle {
                0 => (0., 0.),
                1 => (0., -4.9),
                _ => (self.counter, -4.9),
            },
            Task::Market => (shift * 1.8, line - 1.5),
            Task::Recess => {
                let turn = t / (47 + id as u32 % 22);
                let side = if (turn + id as u32).is_multiple_of(2) { 1. } else { -1. };
                (side * (3. + (id % 4) as f32), 1. + (id % 5) as f32 * 0.72)
            }
            _ => (shift, line),
        };
        self.door.at + self.door.across * x + front * z
    }
    pub(super) fn facing(&self) -> V {
        right(self.door.across) * if self.task == Task::Serve { 1. } else { -1. }
    }
    pub(super) fn playing(&self) -> bool {
        self.task == Task::Recess
    }
    pub(super) fn appearance(&self) -> Form {
        match self.job {
            Job::Student => Form::Pupil,
            _ if self.bag => Form::Shopper,
            _ => Form::Walker,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::life) enum Goods {
    Produce,
    Fish,
}

#[derive(Clone, Copy)]
pub(in crate::life) struct Cargo {
    pub kind: Goods,
    pub units: u8,
}

// Stocks at farms and landing sites, at stalls, and reserved on trucks.
// All changes happen at a physical visit, including local purchases.
#[derive(Clone, Copy, Default)]
pub(in crate::life) struct Stock {
    pub store: u8,
    pub shelf: u8,
    pub incoming: u8,
    pub capacity: u8,
}
impl Stock {
    pub(in crate::life) fn needed(&self) -> u8 {
        self.capacity.max(6).saturating_sub(self.shelf + self.incoming)
    }
    fn restock(&mut self) {
        if self.store > 0 && self.shelf < 2 && self.needed() > 0 {
            self.shelf += 1;
            self.store -= 1;
        }
    }
}

#[derive(Default)]
pub(super) struct Town {
    centre: V,
    school: Door,
    stall: Door,
    platform: Option<(V, V)>,
    work: Door,
    farm: bool,
    pub(super) port: Option<V>,
    host: Option<usize>,
    pub(super) stock: [Stock; 2],
    pub(super) open: bool,
    harvest_at: u32,
    staffed: bool,
}

impl Town {
    // Keep feet on the paving and the two steps leading up to it.
    pub(super) fn pavement(&self, mut p: V) -> V {
        if let Some((centre, forward)) = self.platform {
            let d = p - centre;
            let x = d.dot(right(forward)).abs();
            let z = d.dot(forward);
            if x <= 5.7 && (-3.9..=5.1).contains(&z) {
                let step = if z <= 3.9 {
                    0.
                } else if z <= 4.5 {
                    0.26
                } else {
                    0.52
                };
                p.y = p.y.max(centre.y + 0.15 - step);
            }
        }
        p
    }
}

#[derive(Default)]
pub(in crate::life) struct Totals {
    pub school: u32,
    pub work: u32,
    pub market: u32,
    pub sales: u32,
    pub commuters: u32,
    pub homecomings: u32,
    pub harvest: u32,
    pub catch: u32,
    pub delivered: [u32; 2],
}

impl Community {
    // Use existing building lots. The last few metres lead from a corner
    // to the door on that block. Keep approaches off the carriageway.
    pub(in crate::life) fn district(&mut self, h: &Heightfield, centre: V, lots: &[Pose], farm: bool) {
        let town = self.towns.len();
        let first = town * 36;
        let corners = &self.corners[first..first + 36];
        let door = |lot: &Pose| {
            let setback = match lot.form {
                Form::Market => 4.9,
                Form::School => 6.3,
                Form::Barn => 8.8,
                _ => 7.4,
            };
            let p = flat(lot.p) + lot.dir * setback;
            let i = corners
                .iter()
                .enumerate()
                .filter(|(_, c)| c.next[26] != EMPTY)
                .min_by_key(|(_, c)| dist2(c.p, p) as u32)
                .map_or(26, |(i, _)| i);
            let q = corners[i].p;
            let at = if dist2(q, p) < 21. * 21. && (0..=6).all(|k| traffic::safe(h, q + (p - q) * (k as f32 / 6.))) {
                p
            } else {
                q
            };
            Door { corner: first + i, at, across: right(lot.dir) * -1. }
        };
        let nearest = |form: Form| {
            lots.iter()
                .filter(|p| p.form == form && dist2(p.p, centre) < 110. * 110.)
                .min_by_key(|p| dist2(p.p, centre) as u32)
                .map(door)
        };
        let stall = nearest(Form::Market).unwrap_or(Door { corner: first + 14, at: corners[14].p, across: xz(1., 0.) });
        let school = nearest(Form::School).unwrap_or(stall);
        let work = nearest(Form::Barn).or_else(|| nearest(Form::House)).unwrap_or(stall);
        let homes: Vec<_> =
            lots.iter().filter(|p| p.form == Form::House && dist2(p.p, centre) < 110. * 110.).map(door).collect();
        for d in homes.iter().copied().chain([stall, school, work]) {
            let q = self.corners[d.corner].p;
            if dist2(q, d.at) > 1. {
                self.paths.push(Footpath { ends: [q, d.at], crossing: false });
            }
        }
        let first_home = self.homes.len();
        for (i, w) in self.people.iter_mut().filter(|w| w.home == town).enumerate() {
            if i % 3 == 0 {
                self.homes.push(turbo::Home::new(town));
            }
            w.household = first_home + i / 3;
            w.plan.home = homes.get((i / 3) % homes.len().max(1)).copied().unwrap_or(work);
            w.plan.counter = if i < 9 { -2.65 } else { 2.65 };
            w.plan.job = match i % 9 {
                2 if i < 18 => Job::Vendor,
                0 | 4 => Job::Student,
                1 | 5 | 7 => Job::Shopper,
                8 => Job::Night,
                _ => Job::Local,
            };
        }
        let platform = lots.iter().find(|p| p.form == Form::Market && p.variant as usize == town).map(|p| (p.p, p.dir));
        let mut district = Town { centre, school, stall, platform, work, farm, ..Default::default() };
        for s in &mut district.stock {
            s.capacity = (6 * self.population.max(100) / 100) as u8;
        }
        district.stock[0].shelf = 2;
        // Yesterday's harvest can ship while the morning crew walks in.
        if farm {
            district.stock[0].store = 8;
        }
        self.towns.push(district);
    }

    pub(in crate::life) fn landing_site(&mut self, at: V, village: Option<usize>) {
        let town = village
            .or_else(|| self.towns.iter().enumerate().min_by_key(|(_, s)| dist2(s.centre, at) as u32).map(|(j, _)| j));
        if let Some(j) = town {
            self.towns[j].port = Some(at);
        }
    }

    pub(in crate::life) fn link_shift(&mut self, home: usize, host: usize) {
        self.towns[home].host = Some(host);
        // Workers keep their original evacuation bay, even on a regular
        // morning service. Only the village coach (bay zero) runs this shift.
        for w in self
            .people
            .iter_mut()
            .filter(|w| w.home == home && w.bay == 0 && matches!(w.plan.job, Job::Local | Job::Shopper))
            .take(5)
        {
            w.plan.job = Job::Commuter;
        }
    }

    pub(in crate::life) fn shift_to(&self, home: usize) -> Option<usize> {
        self.towns[home].host
    }

    pub(in crate::life) fn queue(&self, home: usize, at: usize) -> usize {
        self.people.iter().filter(|w| w.home == home && w.village == at && w.riding.is_none() && w.plan.bus()).count()
    }

    pub(in crate::life) fn plan(&mut self, t: u32, night: f32, unsafe_at: impl Fn(usize) -> bool) {
        let time = t % DAY;
        let dark = night > 0.5 || (12 * HOUR..23 * HOUR).contains(&time);
        for (i, town) in self.towns.iter_mut().enumerate() {
            // A dawn shift opens the stall one hour early for an outstanding
            // shortage. A truck still has to reach the loading bay, vendors
            // walk to work and any evacuation order takes precedence.
            let dawn = night <= 0.5 && (22 * HOUR..23 * HOUR).contains(&time)
                && town.stock.iter().any(|s| s.incoming > 0 || s.shelf > 0)
                && self.homes.iter().any(|h| h.town == i && h.short);
            town.open = (!dark || dawn) && !unsafe_at(i);
            town.staffed = town.open
                && self
                    .people
                    .iter()
                    .any(|w| w.village == i && w.plan.task == Task::Serve && w.plan.present && w.riding.is_none());
            if town.open {
                for stock in &mut town.stock {
                    stock.restock();
                }
                if town.farm
                    && t >= town.harvest_at
                    && self
                        .people
                        .iter()
                        .any(|w| w.village == i && w.plan.task == Task::Work && w.plan.present && w.riding.is_none())
                {
                    town.harvest_at = t + 32000 / self.population.max(100);
                    if town.stock[0].store < town.stock[0].capacity.max(6) * 4 {
                        town.stock[0].store += 1;
                        self.totals.harvest += 1;
                    }
                }
            }
        }
        for home in &mut self.homes {
            home.assigned = home.carried;
        }
        for (id, w) in self.people.iter_mut().enumerate() {
            if w.riding.is_some() {
                continue;
            }
            let a = &self.towns[w.home];
            let b = &self.towns[w.village];
            let away = w.home != w.village;
            let lag = (id as u32 * 83) % 330;
            let (task, door) = if w.gather || unsafe_at(w.home) || w.plan.displaced {
                (Task::Shelter, if away { b.school } else { w.plan.home })
            } else if away {
                if !b.open || time >= 9 * HOUR + lag || time < lag { (Task::Bus, b.work) } else { (Task::Work, b.work) }
            } else if w.plan.job == Job::Night && dark {
                (Task::Work, a.work)
            } else if !a.open {
                (Task::Home, w.plan.home)
            } else {
                let plan = self
                    .intentions
                    .get(id)
                    .copied()
                    .unwrap_or_else(|| Resident { id, home: w.household, job: w.plan.job }.intention(t));
                let family = &mut self.homes[w.household];
                let seek = family.need && !family.assigned && (plan.shopping || family.short && plan.emergency);
                if w.plan.bag && t >= w.plan.checkout {
                    (Task::Home, w.plan.home)
                } else if w.plan.bag || seek {
                    family.assigned = true;
                    (Task::Market, a.stall)
                } else {
                    match plan.task {
                        Task::Bus if a.host.is_some_and(|i| self.towns[i].open) => (Task::Bus, a.work),
                        Task::Work | Task::Bus => (Task::Work, a.work),
                        Task::Serve => (Task::Serve, a.stall),
                        Task::Recess | Task::School => (plan.task, a.school),
                        _ => (Task::Home, w.plan.home),
                    }
                }
            };
            if task != w.plan.task || w.plan.door.corner != door.corner {
                w.plan.aisle = 0;
                w.plan.task = task;
                w.plan.door = door;
                w.plan.present = false;
                w.wait = 0;
            }
        }
    }

    pub(in crate::life) fn stock(&self, v: usize, kind: Goods) -> Stock {
        self.towns[v].stock[kind as usize]
    }
    pub(in crate::life) fn open(&self, v: usize) -> bool {
        self.towns[v].open
    }
    pub(in crate::life) fn producer(&self, v: usize) -> bool {
        self.towns[v].farm || self.towns[v].port.is_some()
    }
    pub(in crate::life) fn load(&mut self, from: usize, to: usize, kind: Goods, capacity: u8) -> Option<Cargo> {
        if from == to || !self.open(from) || !self.open(to) {
            return None;
        }
        let units = self.stock(from, kind).store.min(self.stock(to, kind).needed()).min(capacity);
        if units == 0 {
            return None;
        }
        self.towns[from].stock[kind as usize].store -= units;
        self.towns[to].stock[kind as usize].incoming += units;
        Some(Cargo { kind, units })
    }
    pub(in crate::life) fn unload(&mut self, at: usize, cargo: Cargo) {
        let slot = &mut self.towns[at].stock[cargo.kind as usize];
        slot.incoming -= cargo.units;
        slot.shelf += cargo.units;
        self.totals.delivered[cargo.kind as usize] += cargo.units as u32;
    }

    pub(in crate::life) fn focus(&self, name: &str) -> Option<(V, V)> {
        let task = match name {
            "school" => Task::School,
            "market" => Task::Market,
            "work" => Task::Work,
            _ => return None,
        };
        let (_, town) = self.towns.iter().enumerate().max_by_key(|(j, town)| {
            let trade = if task == Task::Market && town.staffed {
                8 + town.stock.iter().map(|s| s.shelf as usize * 2).sum::<usize>()
            } else {
                0
            };
            trade
                + self
                    .people
                    .iter()
                    .filter(|w| {
                        w.village == *j
                            && (w.plan.task == task || (task == Task::School && w.plan.playing()))
                            && w.riding.is_none()
                    })
                    .map(|w| if w.plan.present { 5 } else { 1 })
                    .sum::<usize>()
        })?;
        let door = match task {
            Task::School => town.school,
            Task::Market => town.stall,
            _ => town.work,
        };
        Some((door.at, right(door.across)))
    }

    #[cfg(feature = "std")]
    pub(in crate::life) fn report(&self) -> String {
        let totals = &self.totals;
        let underway = |kind: Goods| self.towns.iter().map(|v| v.stock[kind as usize].incoming as u32).sum::<u32>();
        format!(
            "school visits = {}, work arrivals = {}, market visits = {}, purchases = {}, shift arrivals = {}, rides home = {}, harvested = {}, delivered produce = {}, delivered fish = {}, in transit = {}",
            totals.school,
            totals.work,
            totals.market,
            totals.sales,
            totals.commuters,
            totals.homecomings,
            totals.harvest,
            totals.delivered[0],
            totals.delivered[1],
            underway(Goods::Produce) + underway(Goods::Fish)
        )
    }
}

impl Routine {
    pub(super) fn arrive(&mut self, t: u32, town: &mut Town, totals: &mut Totals) {
        // Walk through the central aisle to reach a counter.
        if self.task == Task::Serve && self.aisle < 2 {
            self.aisle += 1;
            return;
        }
        if !self.present {
            self.present = true;
            match self.task {
                Task::School => totals.school += 1,
                Task::Work | Task::Serve => totals.work += 1,
                Task::Market => totals.market += 1,
                Task::Home => self.bag = false,
                _ => (),
            }
        }
        // A customer at an empty stand waits for stock or closing time.
        if self.task == Task::Market && town.staffed && !self.bag {
            let kind = usize::from(town.stock[1].shelf > town.stock[0].shelf);
            if town.stock[kind].shelf > 0 {
                town.stock[kind].shelf -= 1;
                totals.sales += 1;
                self.bag = true;
                self.checkout = t + 85;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_stalls_require_food_and_need_and_obey_evacuation() {
        let mut c = Community::default();
        c.towns.push(Town::default());
        c.homes.push(turbo::Home::new(0));
        let dawn = 22 * HOUR;
        c.homes[0].short = true;
        c.plan(dawn, 0., |_| false);
        assert!(!c.open(0));
        c.towns[0].stock[0].incoming = 4;
        c.plan(dawn, 0., |_| true);
        assert!(!c.open(0));
        c.plan(dawn, 1., |_| false);
        assert!(!c.open(0));
        c.plan(dawn, 0., |_| false);
        assert!(c.open(0));
        c.homes[0].short = false;
        c.plan(dawn, 0., |_| false);
        assert!(!c.open(0));
    }

    #[test]
    fn a_full_bag_cannot_be_sold_another_meal_when_the_day_rolls_over() {
        let mut shopper = Routine { task: Task::Market, ..Default::default() };
        let mut town = Town { staffed: true, ..Default::default() };
        town.stock[0].shelf = 2;
        let mut totals = Totals::default();
        shopper.arrive(DAY - 1, &mut town, &mut totals);
        shopper.arrive(DAY, &mut town, &mut totals);
        assert!(shopper.bag);
        assert_eq!((totals.sales, town.stock[0].shelf), (1, 1));
    }

    #[test]
    fn lessons_and_shopping_resume_the_next_day_and_night_flights_keep_daytime_venues_closed() {
        let mut c = Community::default();
        let h = field();
        let centre = xz(750., 750.);
        let f = xz(1., 0.);
        c.village(&h, centre, f, 1., &mut Dice(3));
        let lots = [(Form::School, 18.), (Form::Market, -18.), (Form::House, 36.), (Form::Barn, 72.)]
            .map(|(kind, x)| Pose::new(kind, centre + xz(18., x), f * (-1.), 1));
        c.district(&h, centre, &lots, true);
        c.plan(HOUR * 2, 0., |_| false);
        assert!(c.people.iter().any(|w| w.plan.task == Task::School));
        let i = c.people.iter().position(|w| w.plan.task == Task::Market).unwrap();
        let person = &mut c.people[i];
        person.plan.arrive(HOUR * 2 - 1, &mut c.towns[0], &mut c.totals);
        assert_eq!(c.totals.sales, 0);
        c.towns[0].staffed = true;
        person.plan.arrive(HOUR * 2, &mut c.towns[0], &mut c.totals);
        person.plan.arrive(HOUR * 2 + 1, &mut c.towns[0], &mut c.totals);
        assert_eq!(c.totals.sales, 1);
        c.plan(HOUR * 3, 0., |_| false);
        assert_eq!(c.people[i].plan.task, Task::Home);
        // The shopper has to finish the walk back before going out again.
        assert!(c.people[i].plan.bag);
        c.people[i].plan.arrive(HOUR * 3, &mut c.towns[0], &mut c.totals);
        assert!(!c.people[i].plan.bag);
        for (time, night) in [(HOUR * 14, 0.), (DAY + 2 * HOUR, 1.)] {
            c.plan(time, night, |_| false);
            assert!(!c.open(0));
            assert!(c.people.iter().all(|w| matches!(w.plan.task, Task::Home | Task::Work)));
            assert!(c.people.iter().any(|w| w.plan.job == Job::Night && w.plan.task == Task::Work));
        }
        c.plan(DAY + HOUR * 2, 0., |_| false);
        assert!(c.open(0));
        assert_eq!(c.people[i].plan.task, Task::Market);
        assert!(c.people.iter().any(|w| w.plan.task == Task::School));
    }
}

impl Community {
    /// This fixture starts consumer towns with empty counters. Only trucks
    /// can replenish them. Never change a stock after reserving a load.
    pub(in crate::life) fn lean_morning(&mut self) {
        for i in 0..self.towns.len() {
            if !self.producer(i) {
                self.towns[i].stock[0].shelf = 0;
            }
        }
    }
}
