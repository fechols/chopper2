//! One persistent, zero-gravity 2D world for the district. Route following
//! uses limited tyre impulses. Collision velocities survive the next decision.
use crate::physics::{Batch, dimensions};
use alloc::vec::Vec;
use chopper_world::math::Vec3 as V;
use chopper2_game::life::turbo::{Driver, Impact, RoadSolver};
use crate::rapier2d::*;

pub struct Roads {
    batch: Batch<2>,
    hits: Vec<Impact>,
    count: usize,
}
fn xz(v: V) -> [f32; 4] {
    [v.x, v.z, 0., 0.]
}
fn angle(v: V) -> [f32; 4] {
    [v.z.atan2(v.x), 0., 0., 0.]
}
fn body(i: usize) -> u32 {
    1 + 2 * i as u32
}
impl Roads {
    pub fn new() -> Self {
        let mut batch = Batch::new(30);
        batch.push(Command { op: op::GRAVITY, ..Default::default() });
        Self { batch, hits: Vec::new(), count: 0 }
    }
}
impl RoadSolver for Roads {
    fn impact(&mut self, h: Impact) {
        self.hits.push(h);
    }
    fn drive(&mut self, cars: &mut [Driver]) {
        let b = &mut self.batch;
        for (i, c) in cars.iter().enumerate() {
            let id = body(i);
            let [w, _, l] = dimensions(c.form);
            let density = 100.;
            let mass = 4. * l * w * density;
            if i >= self.count {
                b.push(Command {
                    op: op::BODY,
                    id,
                    p: xz(c.p),
                    q: angle(c.dir),
                    v: xz(c.velocity),
                    flags: flag::CCD,
                    ..Default::default()
                });
                b.push(Command {
                    op: op::COLLIDER,
                    id: id + 1,
                    a: id,
                    kind: kind::BOX,
                    params: [l, w, 0., 0.25, 0.12, density, 0., 0.],
                    ..Default::default()
                });
            } else if c.reset {
                b.push(Command { op: op::POSE, id, p: xz(c.p), q: angle(c.dir), ..Default::default() });
                b.push(Command { op: op::VELOCITY, id, ..Default::default() });
            }
            let (v, spin) = if i >= self.count || c.reset {
                (c.velocity, 0.)
            } else {
                let old = &b.bodies[i];
                assert_eq!(old.id, id);
                (V::new(old.v[0], 0., old.v[1]), old.w[0])
            };
            let turn = if c.target.length() > 0.01 {
                let d = angle(c.target)[0] - angle(c.dir)[0];
                d.sin().atan2(d.cos())
            } else {
                0.
            };
            let want = c.target.length() * turn.cos().max(0.);
            let along = v.dot(c.dir);
            let side = V::new(-c.dir.z, 0., c.dir.x);
            let dv = c.dir * (want - along).clamp(-1.2, 0.28) + side * (-v.dot(side)).clamp(-1.8, 1.8);
            let dw = ((turn * 5.).clamp(-2.2, 2.2) - spin).clamp(-1.5, 1.5);
            if dv.length() > 0.0001 {
                b.push(Command { op: op::IMPULSE, id, v: xz(dv * mass), ..Default::default() });
            }
            if dw.abs() > 0.0001 {
                b.push(Command {
                    op: op::TORQUE,
                    id,
                    a: 1,
                    w: [dw * mass * (l * l + w * w) / 3., 0., 0., 0.],
                    ..Default::default()
                });
            }
        }
        self.count = cars.len();
        for h in self.hits.drain(..) {
            b.push(Command { op: op::IMPULSE, id: body(h.id as usize), v: xz(h.impulse), ..Default::default() });
        }
        b.submit(3);
        b.finish();
        assert_eq!(b.bodies.len(), cars.len());
        for s in &b.bodies {
            let c = &mut cars[(s.id / 2) as usize];
            c.p = V::new(s.p[0], 0., s.p[1]);
            c.dir = V::new(s.q[0].cos(), 0., s.q[0].sin());
            c.velocity = V::new(s.v[0], 0., s.v[1]);
        }
        if option_env!("CHOPPER_PROFILE").is_some() && b.batches % 100 == 0 {
            crate::println!(
                "Rapier2D {} cars, {} steps, last substep mean {} us peak {} us",
                cars.len(),
                3 * b.batches,
                b.total_us / b.batches,
                b.peak_us
            );
        }
    }
}
