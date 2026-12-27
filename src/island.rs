//! Only simulation dependencies use a rendezvous. The flight CPU publishes
//! observations in order and the GPU consumes independently replaceable views.
use crate::{aircraft::Aircraft, messages::*, road::Roads};
use alloc::{boxed::Box, vec, vec::Vec};
use chopper_world::Heightfield;
use chopper2_game::{controls::Input, life::turbo::*, play::Play};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
enum Order {
    Start(Start),
    Step(Observation, Vec<Impact>),
}
#[derive(Serialize, Deserialize)]
enum Job {
    Start(Assignment),
    Step(Task),
}

// Worker replies often complete within microseconds of one another. Emit a
// single console write per measurement so their numbers stay on one line.
#[derive(Default)]
struct StepStats {
    count: u32,
    work: u64,
}

impl StepStats {
    fn start() -> u64 {
        if option_env!("CHOPPER_PROFILE").is_some() { crate::time_us() } else { 0 }
    }

    fn record(&mut self, start: u64) {
        if option_env!("CHOPPER_PROFILE").is_none() {
            return;
        }
        self.work += crate::time_us() - start;
        self.count += 1;
        if self.count == 100 {
            let cpu = crate::cpu_id();
            let role = if cpu == 3 { "districts" } else { "worker" };
            let line = alloc::format!("{role} {cpu}: {} us/step, {} bytes/step\n", self.work / 100, tx_bytes() / 100);
            let _ = core::fmt::Write::write_str(&mut crate::Console, &line);
            *self = Self::default();
        }
    }
}

pub fn actor() {
    let (h, _) = crate::baked::district();
    let mut worker = None;
    let mut stats = StepStats::default();
    let mut rx = Rx::new(3, TASK, LOCAL);
    let mut tx = Tx::new(3, RESULTS, VIEW);
    loop {
        match rx.wait::<Job>() {
            Job::Start(a) => {
                worker = Some(Worker::new(&h, &a, (crate::cpu_id() - 4) as usize, (crate::cpu_count() - 4) as usize))
            }
            Job::Step(input) => {
                let start = StepStats::start();
                let result = worker.as_mut().unwrap().step(&h, &input);
                tx.send(&result);
                stats.record(start);
            }
        }
    }
}
struct Team {
    local: Option<Worker>,
    peers: Vec<(Tx, Rx)>,
}
impl Team {
    fn new(h: &Heightfield, assignment: Assignment) -> Self {
        let mut peers: Vec<_> =
            (4..crate::cpu_count()).map(|id| (Tx::new(id, TASK, LOCAL), Rx::new(id, RESULTS, VIEW))).collect();
        let local = peers.is_empty().then(|| Worker::new(h, &assignment, 0, 1));
        let init = Job::Start(assignment);
        for (tx, _) in &mut peers {
            tx.send(&init)
        }
        Self { peers, local }
    }
    fn work(&mut self, h: &Heightfield, input: Task, own: &mut dyn FnMut()) -> Vec<ResultBatch> {
        if let Some(w) = &mut self.local {
            own();
            return vec![w.step(h, &input)];
        }
        let task = Job::Step(input);
        for (tx, _) in &mut self.peers {
            if !tx.offer(&task) {
                tx.send(&task)
            }
        }
        own();
        self.peers.iter_mut().map(|(_, rx)| rx.wait()).collect()
    }
}
struct Island {
    district: District,
    team: Team,
}
impl Island {
    fn new(h: &Heightfield, layout: &chopper_world::layout::Layout, start: Start) -> Self {
        let (district, assignment) = District::new(h, layout, start);
        let team = Team::new(h, assignment);
        Self { district, team }
    }
    fn install(&mut self) -> RoadScene {
        self.district.install_solver(Box::new(Roads::new()))
    }
    fn step(&mut self, h: &Heightfield, obs: Observation, hits: Vec<Impact>) -> (Snapshot, Report, RoadFrame) {
        let pilot = obs.pilot;
        self.district.impacts(hits);
        let (snapshot, report) = self.district.step(h, obs, |task, own| self.team.work(h, task, own));
        let roads = self.district.roads(pilot, &snapshot);
        (snapshot, report, roads)
    }
}
pub fn manager() {
    let (h, layout) = crate::baked::district();
    let mut rx = Rx::new(0, WEATHER, LOCAL);
    let mut gpu = Tx::new(1, DISTRICT, VIEW);
    let mut audio = Tx::new(0, REPORT, 4096);
    let mut roads = Tx::new(0, ROAD_FRAME, LOCAL);
    let mut state = None;
    let mut stats = StepStats::default();
    loop {
        match rx.wait::<Order>() {
            Order::Start(start) => {
                let mut island = Island::new(&h, &layout, start);
                Tx::new(0, ROAD_SCENE, VIEW).send(&island.install());
                state = Some(island);
                Tx::new(0, READY, 8).send(&true);
            }
            Order::Step(obs, hits) => {
                let start = StepStats::start();
                let (view, report, motion) = state.as_mut().unwrap().step(&h, obs, hits);
                roads.send(&motion);
                gpu.offer(&view);
                audio.offer(&report);
                stats.record(start);
            }
        }
    }
}

pub struct Link {
    local: Option<Box<Island>>,
    remote: Option<(Tx, Rx)>,
    pending: Option<Order>,
    roads: Option<Rx>,
    next: Option<RoadFrame>,
    expected: Option<u32>,
    view: Option<Snapshot>,
    pub report: Report,
    pub epoch: u32,
}
impl Link {
    pub fn new() -> Self {
        let remote = (crate::cpu_count() > 3).then(|| (Tx::new(3, WEATHER, LOCAL), Rx::new(3, REPORT, 4096)));
        let roads = remote.as_ref().map(|_| Rx::new(3, ROAD_FRAME, LOCAL));
        Self {
            local: None,
            remote,
            roads,
            next: None,
            expected: None,
            pending: None,
            view: None,
            report: Report::default(),
            epoch: 0,
        }
    }
    pub fn reset<'w>(&mut self, play: &mut Play<'w>) -> (u32, Aircraft<'w>) {
        self.receive();
        self.epoch += 1;
        self.view = None;
        self.report = Report::default();
        let start = play.life.delegate(play.game.war.as_deref().unwrap(), self.epoch, population(crate::cpu_count()));
        let scene = if let Some((tx, _)) = &mut self.remote {
            let mut buildings = Rx::new(3, ROAD_SCENE, VIEW);
            tx.send(&Order::Start(start));
            let scene = buildings.wait();
            Rx::acknowledge(3);
            scene
        } else {
            self.local =
                Some(Box::new(Island::new(&play.world.heightfield, play.world.island.layout.as_ref().unwrap(), start)));
            self.local.as_mut().unwrap().install()
        };
        let mut aircraft = Aircraft::new(play.world, scene);
        let clock = play.fast_forward_using(
            &mut aircraft,
            |air, game, tick| air.fly(game, tick, 0, None),
            |air, p| self.update(p, &Input::default(), air),
        );
        (clock, aircraft)
    }

    // Collision data is reliable and one civilian interval behind. Wait
    // only at the next dependency, never for a renderer or meter update.
    fn receive(&mut self) -> Option<RoadFrame> {
        let tick = self.expected.take()?;
        if let Some((tx, _)) = &mut self.remote {
            if let Some(order) = self.pending.take() {
                tx.send(&order);
            }
        }
        let frame = self.next.take().unwrap_or_else(|| self.roads.as_mut().unwrap().wait());
        assert_eq!((frame.epoch, frame.tick), (self.epoch, tick));
        Some(frame)
    }
    pub fn update(&mut self, play: &mut Play, input: &Input, aircraft: &mut Aircraft) {
        if let Some(s) = play.observe(input) {
            if let Some(frame) = self.receive() {
                aircraft.traffic(frame);
            }
            let hits = core::mem::take(&mut aircraft.hits);
            self.expected = Some(s.tick);
            if let Some(island) = &mut self.local {
                let (view, r, next) = island.step(&play.world.heightfield, s, hits);
                self.next = Some(next);
                self.view = Some(view);
                self.report = r;
            } else {
                self.pending = Some(Order::Step(s, hits));
            }
        }
        self.pump();
    }
    pub fn pump(&mut self) {
        if let Some((tx, rx)) = &mut self.remote {
            if let Some(report) = rx.poll::<Report>() {
                if report.epoch == self.epoch {
                    self.report = report;
                }
            }
            if self.pending.as_ref().is_some_and(|v| tx.offer(v)) {
                self.pending = None;
            }
        }
    }
    pub fn view(&self) -> Option<&Snapshot> {
        self.view.as_ref()
    }
}
