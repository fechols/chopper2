//! Both worlds are manually clocked. Only the CPU owning the world touches
//! its tickets. Graphics and audio consume ordinary game snapshots.
use alloc::vec::Vec;
use chopper_world::math::Vec3;
use chopper2_render::life::Form;
use crate::solver::*;

pub fn xyz(v: Vec3) -> [f32; 4] {
    [v.x, v.y, v.z, 0.]
}

pub fn dimensions(form: Form) -> [f32; 3] {
    // Half extents, local X across, Y up, Z along the road.
    match form {
        Form::Bus => [1.33, 1.575, 5.3],
        Form::Van => [1.09, 1.125, 2.75],
        Form::Tractor => [1.16, 1.42, 2.2],
        Form::Pickup => [1.05, 0.935, 2.65],
        Form::Bike => [0.33, 0.82, 1.],
        _ => [0.97, 0.75, 2.3],
    }
}

pub struct Batch<const D: u32> {
    pub world: World<D>,
    commands: Vec<Command>,
    geometry: Vec<f32>,
    results: Vec<ResultRecord>,
    pub bodies: Vec<BodyState>,
    pending: Option<Ticket<D>>,
    tick: u64,
    pub peak_us: u64,
    pub total_us: u64,
    pub batches: u64,
}

impl<const D: u32> Batch<D> {
    pub fn new(hz: u32) -> Self {
        let mut b = Self {
            world: World::new().expect("Rapier world"),
            commands: Vec::new(),
            geometry: Vec::new(),
            results: Vec::new(),
            bodies: Vec::new(),
            pending: None,
            tick: 0,
            peak_us: 0,
            total_us: 0,
            batches: 0,
        };
        let mut c = Command { op: op::TIMESTEP, ..Default::default() };
        c.params[0] = 1. / hz as f32;
        b.commands.push(c);
        b
    }
    fn reserve_command(&mut self, floats: usize) {
        if self.commands.len() == MAX_COMMANDS || self.geometry.len() + floats > MAX_FLOATS {
            self.submit(0);
            self.finish();
        }
    }
    /// Reserve the mesh and its command together, so splitting a large
    /// scenery update never leaves the mesh pointing into the previous batch.
    pub fn mesh(&mut self, floats: usize) -> &mut Vec<f32> {
        self.reserve_command(floats);
        &mut self.geometry
    }
    pub fn push(&mut self, c: Command) {
        self.reserve_command(0);
        self.commands.push(c)
    }
    pub fn submit(&mut self, steps: u32) {
        assert!(self.pending.is_none());
        self.results.resize(self.commands.len(), ResultRecord::default());
        self.pending = Some(self.world.submit(&self.commands, &self.geometry, steps).expect("physics queue"));
        self.tick += steps as u64;
        self.commands.clear();
        self.geometry.clear();
    }
    pub fn in_flight(&self) -> bool {
        self.pending.is_some()
    }
    pub fn steps(&self) -> u64 {
        self.tick
    }
    pub fn finish(&mut self) {
        let t = self.pending.take().expect("physics sample");
        t.wait().expect("physics step");
        assert_eq!(t.results(&mut self.results).unwrap(), self.results.len());
        for (i, r) in self.results.iter().enumerate() {
            assert_eq!(r.status, 0, "Rapier{D}D command {i} id {} tick {}", r.id, self.tick);
        }
        let (f, n) = self.world.read(&mut self.bodies).unwrap();
        assert_eq!((f.error, f.lost_events, f.tick), (0, 0, self.tick));
        if f.count as usize > n {
            self.bodies.resize(f.count as usize, BodyState::default());
            assert_eq!(self.world.read(&mut self.bodies).unwrap().1, self.bodies.len());
        } else {
            self.bodies.truncate(n);
        }
        self.peak_us = self.peak_us.max(f.step_us);
        self.total_us += f.step_us;
        self.batches += 1;
    }
}
