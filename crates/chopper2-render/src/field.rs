//! Ground activity at working military sites, composed in the island batch.
//! +z points forwards. Nearby soldiers stand on the terrain individually.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Freight {
    Empty,
    Supplies,
    Ammo,
    Medical,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Field {
    Tent { medical: bool },
    Generator,
    Stores,
    Checkpoint { guarded: bool },
    Truck { load: Freight, retreat: bool },
    Landing { load: Freight },
    Handling { load: Freight, loading: bool },
    Workshop { wide: bool },
    Squad { men: u8, dug: bool, cover: bool },
    Debris { load: Freight },
}

const KHAKI: Colour = [0.57, 0.51, 0.32];
const CANVAS: Colour = [0.39, 0.46, 0.25];
const OLIVE: Colour = [0.25, 0.31, 0.17];
const METAL: Colour = [0.22, 0.25, 0.23];
const GOLD: Colour = [1., 0.7, 0.13];
const RED: Colour = [0.86, 0.19, 0.09];

fn stripe(side: u32) -> Colour {
    if side == 0 { RED } else { [0.15, 0.51, 0.94] }
}

#[derive(Clone, Copy)]
enum Role {
    Rifle,
    Mechanic,
    Porter(Freight),
}

impl Body<'_> {
    fn feet(&self, h: &Heightfield, p: V) -> V {
        let at = self.pos(p);
        p + UP * (h.surface(at.x, at.z) - at.y + 0.1)
    }

    fn case(&mut self, p: V, load: Freight, near: bool) {
        let (paint, band) = match load {
            Freight::Ammo => (OLIVE, GOLD),
            Freight::Supplies => ([0.62, 0.38, 0.19], KHAKI),
            Freight::Medical => (WHITE, RED),
            Freight::Empty => return,
        };
        self.boxy(p, v(0.63, 0.83, 0.49), paint);
        if near {
            for x in [-0.39, 0.39] {
                self.boxy(p + v(x, 0., 0.), v(0.049, 0.85, 0.51), band);
            }
            self.boxy(p + v(0., 0.39, 0.), v(0.16, 0.09, 0.511), DARK);
        }
    }

    fn tent(&mut self, a: Pose, medical: bool, near: bool) {
        let wall = if medical { [0.76, 0.72, 0.55] } else { CANVAS };
        let roof = if medical { WHITE } else { OLIVE };
        self.boxy(UP * (-1.25), v(4.25, 4.25, 5.7), wall);
        let high = 4.95;
        for s in [-1., 1.] {
            let edge = v(4.6 * s, 2.9, 0.);
            let ridge = UP * high;
            let end = v(0., 0., 6. * s);
            self.quad([ridge + end, edge + end, edge - end, ridge - end], roof);
            let g = v(0., 0., 5.7 * s);
            self.tri([g - v(s * 4.25, -3., 0.), g + v(s * 4.25, 3., 0.), g + ridge], wall);
            if near {
                for z in [-5.55, 0., 5.55] {
                    self.taper(edge + v(0., 0., z), v(5.72 * s, -0.2, z), 0.047, 0.042, KHAKI);
                    self.taper(v(s * 4.25, -0.4, z), edge + v(0., 0., z), 0.075, 0.075, OLIVE);
                }
                for z in [-2.7, 2.7] {
                    self.boxy(v(4.26 * s, 1.23, z), v(0.025, 1.12, 1.5), DARK);
                    self.boxy(v(4.3 * s, 2.2, z), v(0.2, 0.18, 1.7), KHAKI);
                }
            }
        }
        self.boxy(v(0., -0.24, 5.71), v(1.36, 3.24, 0.04), DARK);
        self.boxy(v(0., 2.95, 5.87), v(1.57, 0.31, 0.23), KHAKI);
        self.boxy(v(0., 3.52, 5.72), v(1.17, 0.38, 0.035), stripe(a.variant));
        if medical {
            for s in [-1., 1.] {
                self.boxy(v(s * 2.82, 1.9, 5.77), v(0.98, 0.38, 0.035), RED);
                self.boxy(v(s * 2.82, 1.1, 5.78), v(0.21, 1.97, 0.035), RED);
            }
            if near {
                for n in 0..a.passengers {
                    let c = v(2.8, 0.18, 6.42 + n as f32 * 0.92);
                    self.boxy(c, v(1.24, 0.14, 0.39), WHITE);
                    self.oval(c + UP * 0.22, v(0.95, 0.24, 0.37), KHAKI);
                    self.oval(c + v(-0.99, 0.28, 0.), v(0.21, 0.19, 0.19), [0.72, 0.45, 0.32]);
                }
            }
        }
    }

    fn generator(&mut self, near: bool, night: f32) {
        self.boxy(v(0., -0.38, 0.), v(2.7, 0.79, 1.63), METAL);
        self.boxy(v(0., 0.41, 0.), v(2.36, 1.97, 1.42), OLIVE);
        self.boxy(v(1.64, 2.38, -0.3), v(0.2, 1.55, 0.2), DARK);
        self.boxy(v(-1.54, 0.91, 1.43), v(0.5, 1., 0.03), DARK);
        if near {
            for n in 0..5 {
                self.boxy(v(0.55, 0.7 + n as f32 * 0.31, 1.44), v(1.22, 0.09, 0.04), METAL);
            }
            self.taper(v(-2., 2.3, -1.), v(-2., 9., -1.), 0.087, 0.035, METAL);
            for k in 0..3 {
                self.oval(
                    v(-1.85 + k as f32 * 0.32, 1.57, 1.49),
                    v(0.08, 0.08, 0.08),
                    if night > 0.3 { [2.; 3] } else { GOLD },
                );
            }
        }
    }

    fn stores(&mut self, a: Pose, near: bool) {
        for s in [-1., 1.] {
            for z in [-3., 3.] {
                self.boxy(v(4.5 * s, -0.6, z), v(0.10, 5., 0.10), METAL);
            }
        }
        // A sagging camouflage net, with alternating patches and open mesh.
        let (nx, nz) = if near { (10, 7) } else { (2, 1) };
        let corner = |i: i32, j: i32| {
            let x = i as f32 / nx as f32 - 0.5;
            let z = j as f32 / nz as f32 - 0.5;
            v(x * 10., 3.47 + 2.1 * (x * x + z * z), z * 7.)
        };
        for i in 0..nx {
            for j in 0..nz {
                let r = hash((i * 11 + j) as u32, 98);
                if near && r < 0.08 {
                    continue;
                }
                let c = if r < 0.3 {
                    KHAKI
                } else if r < 0.72 {
                    OLIVE
                } else {
                    CANVAS
                };
                let q = corner(i, j);
                self.quad([q, corner(i, j + 1), corner(i + 1, j + 1), corner(i + 1, j)], c);
            }
        }
        for (i, (count, load)) in a.stock.into_iter().zip([Freight::Supplies, Freight::Ammo]).enumerate() {
            let stack = v(-2.12 + i as f32 * 4.24, 0., 1.74);
            self.boxy(stack - UP * 0.36, v(1.64, 0.54, 1.23), KHAKI);
            for n in 0..count {
                self.case(
                    stack
                        + v(
                            (n % 2) as f32 * 1.43 - 0.71,
                            0.18 + (n / 4) as f32 * 0.86,
                            0.58 - ((n / 2) % 2) as f32 * 1.16,
                        ),
                    load,
                    near,
                );
            }
        }
    }

    // Articulated limbs in each person's own forward/right frame.
    #[allow(clippy::too_many_arguments)]
    fn person(&mut self, p: V, d: V, side: u32, role: Role, gait: f32, crouch: bool, near: bool) {
        let x = UP.cross(d);
        let low = if crouch { 0.48 } else { 0. };
        let hip = p + UP * (0.89 - low * 0.7);
        let chest = p + UP * (1.48 - low + gait.abs() * 0.06) + d * (low * 0.46);
        let coat = if side == 0 { [0.48, 0.34, 0.22] } else { [0.23, 0.39, 0.29] };
        let paint = stripe(side);
        let helmet = match role {
            Role::Rifle => coat,
            _ => GOLD,
        };
        if !near {
            self.taper(p, chest, 0.21, 0.29, coat);
            self.oval(chest + UP * 0.21, v(0.24, 0.25, 0.24), helmet);
            return;
        }
        self.taper(hip, chest, 0.24, 0.30, coat);
        self.oval(chest + UP * 0.24, v(0.18, 0.23, 0.18), [0.68, 0.44, 0.31]);
        self.taper(chest + UP * 0.32, chest + UP * 0.48, 0.244, 0.195, helmet);
        self.oval(chest + UP * 0.48, v(0.195, 0.055, 0.195), helmet);
        self.oval(chest + UP * 0.33 + d * 0.09, v(0.23, 0.066, 0.26), DARK);
        for s in [-1., 1.] {
            let foot =
                p + x * (s * 0.155) + d * (s * gait * 0.39 + s * low * 0.55) + UP * (0.09 + (s * gait).max(0.) * 0.09);
            let knee = (foot + hip + x * (0.125 * s)) * 0.5 + d * (0.07 + low * 0.71);
            self.taper(hip + x * (s * 0.13), knee, 0.14, 0.11, coat);
            self.taper(knee, foot, 0.119, 0.09, METAL);
            self.taper(foot - d * 0.08, foot + d * 0.22, 0.105, 0.108, DARK);
            let shoulder = chest + x * (s * 0.23) - UP * 0.07;
            let hand = match role {
                Role::Rifle => chest - UP * (0.24 - low * 0.35) + d * (0.42 - s * 0.20) + x * (s * 0.065),
                Role::Mechanic => shoulder + d * (0.47 + gait * 0.15 * s) - UP * 0.31,
                Role::Porter(Freight::Empty) => shoulder - UP * 0.53 - d * (gait * s * 0.25),
                Role::Porter(_) => shoulder + x * (s * 0.12) + d * 0.42 - UP * 0.43,
            };
            let elbow = (shoulder + hand) * 0.5 - UP * 0.15 + x * (s * 0.09);
            self.taper(shoulder, elbow, 0.126, 0.104, coat);
            self.oval(shoulder, v(0.137, 0.113, 0.137), paint);
            self.taper(elbow, hand, 0.099, 0.073, KHAKI);
        }
        match role {
            Role::Rifle => {
                let gun = chest - UP * (0.23 - low * 0.35) + d * 0.21;
                self.taper(gun - d * 0.22 + x * 0.15, gun + d * 0.56, 0.095, 0.066, DARK);
                self.taper(gun + d * 0.56, gun + d * 0.94, 0.043, 0.033, METAL);
                self.taper(gun + d * 0.17, gun + d * 0.21 - UP * 0.24, 0.065, 0.073, DARK);
                self.boxy(hip - d * 0.26, v(0.21, 0.51, 0.19), OLIVE);
            }
            Role::Mechanic => {
                let hand = chest + d * (0.56 + gait * 0.15) - UP * 0.36;
                self.taper(hand - UP * 0.07, hand + UP * 0.25, 0.04, 0.046, WHITE);
            }
            Role::Porter(Freight::Empty) => (),
            Role::Porter(load) => {
                let c = chest + d * 0.55 - UP * 0.57;
                self.boxy(
                    c,
                    v(0.38, 0.45, 0.32),
                    match load {
                        Freight::Ammo => OLIVE,
                        Freight::Medical => WHITE,
                        _ => KHAKI,
                    },
                );
                self.boxy(c + UP * 0.45, v(0.061, 0.021, 0.33), if load == Freight::Medical { RED } else { GOLD });
            }
        }
    }

    fn wall(&mut self, at: V, near: bool) {
        if near {
            for j in 0..2 {
                for i in 0..5 {
                    let p = at + v((i as f32 - 2.) * 1.01 + j as f32 * 0.24, j as f32 * 0.41, 0.);
                    self.boxy(p, v(0.49, 0.39, 0.35), if (i + j) % 3 == 0 { CANVAS } else { KHAKI });
                }
            }
        } else {
            self.boxy(at, v(2.5, 0.82, 0.37), KHAKI);
        }
    }

    fn squad(&mut self, a: Pose, h: &Heightfield, men: u8, dug: bool, cover: bool, d2: f32) {
        let near = d2 < 94. * 94.;
        if dug {
            let wall = self.feet(h, v(0., 0., 5.27));
            self.wall(wall - UP * 0.16, near);
        }
        for k in 0..men {
            let phase = a.phase + k as f32 * 1.7;
            let side = if k % 2 == 0 { 1. } else { -1. };
            let mut d = v(0., 0., 1.);
            let row = k.div_ceil(2) as f32;
            let mut p = v(side * row * 1.38, 0., 3.8 - row * 2.15);
            let mut gait = (phase * 7.).sin() * a.action;
            // Two sentries walk the flanks of a dug-in position. When
            // attacked they drop to a knee and cover the same sector.
            if dug && k >= men.saturating_sub(2) && men > 3 {
                let t = phase * 0.40;
                p = v(side * 6.48, 0., t.sin() * 5.5);
                d = v(0., 0., t.cos().signum());
                gait = (phase * 6.1).sin() * t.cos().abs();
            }
            if cover {
                if dug && k >= men.saturating_sub(2) && men > 3 {
                    p.z = -1.8;
                }
                gait = 0.;
                d = v(0., 0., 1.);
            }
            let p = self.feet(h, p);
            self.person(p, d, a.variant, Role::Rifle, gait, cover || (dug && k == 0), near);
        }
    }

    fn checkpoint(&mut self, a: Pose, h: &Heightfield, guarded: bool, near: bool) {
        self.wall(v(-3.9, -0.12, 0.), near);
        self.wall(v(4.35, -0.12, 0.), near);
        self.boxy(v(-2.4, -0.12, 0.), v(0.24, 2., 0.24), OLIVE);
        for i in 0..8 {
            self.boxy(
                v(-2.3 + i as f32 * 0.62, 1.23, 0.),
                v(0.31, 0.28, 0.12),
                if i % 2 == 0 { WHITE } else { stripe(a.variant) },
            );
        }
        self.boxy(v(5.85, -0.2, 0.), v(0.09, 4.4, 0.09), METAL);
        self.boxy(v(5.85, 3.96, 0.), v(0.56, 0.53, 0.22), KHAKI);
        self.boxy(v(5.85, 4.01, 0.23), v(0.48, 0.41, 0.045), WHITE);
        if guarded {
            let t = a.phase * 0.39;
            self.person(self.feet(h, v(-3.36, 0., -0.94)), v(0., 0., 1.), a.variant, Role::Rifle, 0., false, near);
            self.person(
                self.feet(h, v(5.2 + 3.4 * t.sin(), 0., -1.8)),
                v(t.cos().signum(), 0., 0.),
                a.variant,
                Role::Rifle,
                (a.phase * 6.).sin(),
                false,
                near,
            );
        }
    }

    fn truck(&mut self, a: Pose, load: Freight, retreat: bool, near: bool) {
        // The truck has a closed canvas body. The rear rack and canvas
        // markings make the current load readable from a low pass.
        if load != Freight::Empty {
            let colour = match load {
                Freight::Medical => WHITE,
                Freight::Ammo => GOLD,
                _ => KHAKI,
            };
            self.boxy(v(0., 2.35, -5.58), v(0.32, 1.83, 0.063), colour);
            self.boxy(v(0., 1.37, -5.68), v(1.64, 0.15, 0.61), METAL);
            for s in [-1., 1.] {
                self.case(v(s * 0.72, 1.52, -5.68), load, near);
                self.boxy(v(s * 1.982, 2.29, -1.73), v(0.026, 1.52, 1.12), colour);
                if load == Freight::Medical {
                    self.boxy(v(s * 2.012, 2.83, -1.73), v(0.03, 0.33, 0.86), RED);
                    self.boxy(v(s * 2.012, 2.32, -1.73), v(0.03, 1.31, 0.17), RED);
                }
            }
        }
        if retreat {
            for s in [-1., 1.] {
                let on = (a.phase * 14.).sin() * s > 0.;
                self.oval(v(s * 1.62, 1.4, -5.65), v(0.26, 0.21, 0.21), if on { [2.; 3] } else { RED });
            }
        }
    }

    fn handling(&mut self, a: Pose, h: &Heightfield, load: Freight, loading: bool, near: bool) {
        let start = self.feet(h, v(-5., 0., -7.15));
        self.boxy(start - UP * 0.22, v(1.17, 0.35, 1.58), METAL);
        self.case(start + v(0., 0.13, 0.7), load, near);
        // The war transfers the load immediately. Begin with the last
        // case at the tailgate, then walk back to the stack on foot.
        let t = ((a.phase - 0.28) / 3.45).clamp(0., 1.);
        let p = self.feet(h, v(-0.7 - 2.6 * t, 0., -7.15));
        let at_truck = a.phase < 0.28 && a.action < 1.2;
        let facing = if at_truck { v(0., 0., 1.) } else { v(-1., 0., 0.) };
        let role = if (loading && at_truck) || (!loading && t < 1.) {
            Role::Porter(load)
        } else {
            Role::Porter(Freight::Empty)
        };
        self.person(p, facing, a.variant, role, if t > 0. && t < 1. { (a.phase * 7.).sin() } else { 0. }, false, near);
        self.person(
            self.feet(h, v(1.2, 0., -7.45)),
            v(0., 0., 1.),
            a.variant,
            Role::Mechanic,
            (a.phase * 5.).sin(),
            true,
            near,
        );
    }

    fn workshop(&mut self, a: Pose, h: &Heightfield, wide: bool, near: bool) {
        let r = if wide { 4.24 } else { 3.36 };
        let p = self.feet(h, v(r, 0., -0.56));
        let cycle = (a.phase * 10.).sin();
        self.person(p, v(-1., 0., 0.), a.variant, Role::Mechanic, cycle, true, near);
        self.person(self.feet(h, v(r + 0.3, 0., 1.27)), v(-1., 0., 0.), a.variant, Role::Mechanic, -cycle, false, near);
        let cart = self.feet(h, v(r + 1.76, 0., -0.51));
        self.boxy(cart, v(0.68, 0.92, 1.05), RED);
        self.boxy(cart + UP * 0.92, v(0.73, 0.12, 1.08), METAL);
        if near {
            for j in 0..3 {
                self.boxy(cart + v(0.69, j as f32 * 0.24 + 0.25, 0.), v(0.023, 0.052, 0.81), WHITE);
            }
            self.taper(cart + UP * 1.04, p + UP * 0.83, 0.043, 0.031, DARK);
            for n in 0..6 {
                let t = (a.phase * 3.8 + n as f32 * 0.173).fract();
                let from = p + v(-0.77, 0.68, 0.);
                let delta = v(0.45 + t, 0.91 - t * 2.42, (n as f32 - 3.) * 0.26);
                if t < 0.8 {
                    self.taper(from + delta * t, from + delta * (t + 0.094), 0.03, 0.013, [2.; 3]);
                }
            }
        }
    }

    fn landing(&mut self, a: Pose, load: Freight, near: bool) {
        // Sling on the stern of the freighter during its ten-second layover.
        let top = v(0., 11., -4.);
        self.taper(v(0., 1., -4.), top, 0.33, 0.18, KHAKI);
        let hook = v(3.5 + 3.1 * (a.phase * 0.52).sin(), 9.1, -4.);
        self.taper(v(0., 4., -4.), hook, 0.24, 0.14, GOLD);
        self.taper(top, hook, 0.055, 0.042, DARK);
        let at = hook - UP * (4.5 + 1.71 * (a.phase * 1.17).cos());
        self.taper(hook, at, 0.048, 0.043, DARK);
        self.boxy(at - UP * 1.15, v(1.56, 0.21, 0.73), METAL);
        for s in [-1., 1.] {
            self.case(at + v(s * 0.7, -0.94, 0.), load, near);
            self.taper(at + v(1.44 * s, -1.04, 0.), at, 0.05, 0.05, DARK);
        }
    }

    pub(super) fn field(&mut self, f: Field, a: Pose, h: &Heightfield, d2: f32, night: f32) {
        let near = d2 < 195. * 195.;
        match f {
            Field::Tent { medical } => self.tent(a, medical, near),
            Field::Generator => self.generator(near, night),
            Field::Stores => self.stores(a, near),
            Field::Checkpoint { guarded } => self.checkpoint(a, h, guarded, near),
            Field::Squad { men, dug, cover } => self.squad(a, h, men, dug, cover, d2),
            Field::Truck { load, retreat } => self.truck(a, load, retreat, near),
            Field::Handling { load, loading } => self.handling(a, h, load, loading, near),
            Field::Workshop { wide } => self.workshop(a, h, wide, near),
            Field::Landing { load } => self.landing(a, load, near),
            Field::Debris { load } => {
                let p = self.feet(h, v(-4.45, 0., 1.2));
                self.taper(p, p + UP * 0.34, 0.84, 0.87, DARK);
                self.boxy(self.feet(h, v(4.36, -0.2, -3.7)), v(0.51, 0.32, 1.27), METAL);
                self.case(self.feet(h, v(-1.2, 0., -7.44)), load, near);
            }
        }
    }
}
