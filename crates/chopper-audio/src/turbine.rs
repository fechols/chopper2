//! A two-blade utility helicopter from inside the cabin, 48 kHz stereo.
//! No recordings, tables of recorded cycles, allocation or wall clock. Interpolate
//! the instrument packet across each tick. Keep all phases alive between packets.

// tools/turbine.rs includes this module directly for standalone auditions.
#[cfg_attr(any(feature = "std", feature = "nostd"), derive(serde::Serialize, serde::Deserialize))]
#[derive(Default, Clone, Copy, Debug)]
pub struct Drive {
    pub engine: f32, // fractions of governed speed
    pub rotor: f32,
    pub torque: f32,
    pub knots: f32,
    pub agl: f32,        // feet
    pub sink: f32,       // feet/minute, positive down
    pub bank: f32,       // radians
    pub collective: f32, // signed lift demand relative to trim, -1..1
    pub pedal: f32,      // signed tail rotor demand, -1..1
}

/// The tachometers and the integral of rotor RPM in equivalent seconds at full speed.
/// The renderer can use its own anti-strobing rate without changing the audible beat.
pub struct RunUp {
    pub engine: f32,
    pub rotor: f64,
    pub full_speed_seconds: f64,
}

/// Rounded blade-pass measurements during the 80 s start, normalized to the
/// steady beat. The first few turns are masked by the starter and compressor.
/// Integrate the same monotone cubic that drives the rotor needle so that a
/// skipped frame, or starting a flight already hot, gives the same blade angle.
pub fn run_up(seconds: f64) -> RunUp {
    // Seconds, fraction of governed speed, slope per second.
    const CURVE: [(f64, f64, f64); 8] = [
        (0., 0., 0.),
        (12., 0.018, 0.003),
        (25., 0.145, 0.014),
        (35., 0.30, 0.018),
        (45., 0.50, 0.020),
        (60., 0.78, 0.014),
        (75., 0.96, 0.012),
        (80., 1., 0.),
    ];
    let mut area = 0.;
    for &[(t0, y, m0), (t1, end, m1)] in CURVE.array_windows() {
        let dt = t1 - t0;
        let x = ((seconds - t0) / dt).clamp(0., 1.);
        let b = m0 * dt;
        let c = 3. * (end - y) - 2. * b - m1 * dt;
        let d = b + m1 * dt - 2. * (end - y);
        area += dt * x * (y + x * (b / 2. + x * (c / 3. + x * d / 4.)));
        if seconds < t1 {
            let rotor = y + x * (b + x * (c + x * d));
            // The engine runs ahead of the heavy disc and the needles converge at lift.
            let s = (seconds / 40.).clamp(0., 1.);
            let lead = 0.67 * s * (1. + s * (1. - s));
            let engine = (rotor + (1. - rotor) * lead) as f32;
            return RunUp { engine, rotor, full_speed_seconds: area };
        }
    }
    RunUp { engine: 1., rotor: 1., full_speed_seconds: area + (seconds - 80.) }
}

#[derive(Default, Clone, Copy)]
struct Osc(f32);

impl Osc {
    // A turn, folded into two parabolas with a small curvature correction.
    // No trig calls or phase growth in the audio loop, including on wasm32.
    fn tick(&mut self, hz: f32) -> f32 {
        self.0 += hz * (1.0 / RATE);
        if self.0 >= 1.0 {
            self.0 -= 1.0;
        }
        let x = self.0 * 2.0 - 1.0;
        let y = 4.0 * x * (1.0 - x.abs());
        y * (0.775 + 0.225 * y.abs())
    }
}

#[derive(Default, Clone, Copy)]
struct Pole(f32);

impl Pole {
    fn lp(&mut self, x: f32, rate: f32) -> f32 {
        self.0 += rate * (x - self.0);
        self.0
    }
}

// State-variable band-pass. Constant peak gain, frequency in radians/sample.
#[derive(Default, Clone, Copy)]
struct Band {
    low: f32,
    band: f32,
}

impl Band {
    fn tick(&mut self, x: f32, f: f32, damping: f32) -> f32 {
        self.low += f * self.band;
        self.band += f * (x - self.low - damping * self.band);
        self.band * damping
    }
}

fn noise(seed: &mut u32) -> f32 {
    let mut x = *seed;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *seed = x;
    (x as i32 as f32) * (1.0 / 2147483648.0)
}

fn rise(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const RATE: f32 = 48_000.;
const TICK: usize = 800;
const BLADE_HZ: f32 = 10.8; // 324 rpm, two blades
const TAIL_HZ: f32 = 55.2;

impl Drive {
    fn towards(self, b: Self, t: f32) -> Self {
        let mix = |x, y| x + t * (y - x);
        Self {
            engine: mix(self.engine, b.engine),
            rotor: mix(self.rotor, b.rotor),
            torque: mix(self.torque, b.torque),
            knots: mix(self.knots, b.knots),
            agl: mix(self.agl, b.agl),
            sink: mix(self.sink, b.sink),
            bank: mix(self.bank, b.bank),
            collective: mix(self.collective, b.collective),
            pedal: mix(self.pedal, b.pedal),
        }
    }
}

#[derive(Default)]
struct Engine {
    starter: Osc,
    core: Osc,
    compressor: Osc,
    whistle: Osc,
    start_band: Band,
    intake: Band,
    fire: Pole,
    exhaust: Pole,
    rumble: Band,
}

impl Engine {
    fn sample(&mut self, e: f32, r: f32, load: f32, gust: f32, n: f32, b: f32) -> f32 {
        let crank = rise(e * 18.) * (1. - rise((e - 0.25) * 6.));
        let burn = rise((e - 0.073) * 42.);
        let light = burn * (1. - rise((e - 0.102) * 8.));
        let motor = self.starter.tick(190. + 1250. * e);
        let starter = self.start_band.tick(n, 0.045 + 0.19 * e, 0.19);
        // The high compressor line rises through the spectrum ahead of the
        // main shaft. Under load the gas generator speeds up even at fixed Nr.
        let gas = (0.056 + 0.87 * e + 0.092 * load) * (1. + 0.0025 * gust);
        let spool = self.core.tick(390. * gas);
        let whine = self.compressor.tick(1840. * gas + 5. * spool);
        let sweep = self.whistle.tick((9400. + 2070. * rise((e - 0.55) * 4.)) * gas + 14. * spool);
        let whistle = rise(e * 14.) * (1. - rise((e - 0.64) * 5.5));
        let hiss = self.intake.tick(b, 0.105 + 0.17 * gas, 0.56);
        let fire = self.fire.lp(n, 0.019);
        let exhaust = self.exhaust.lp(b, 0.039 + 0.034 * load);
        let power = 0.15 + 0.85 * rise((e - 0.08) * 1.4);
        let rumble = self.rumble.tick(n, 0.010, 0.95);
        crank * (0.006 * motor + 0.076 * starter)
            + whistle * (0.007 + 0.035 * rise((e - 0.2) * 3.)) * sweep
            + light * (0.057 * exhaust + 0.084 * fire)
            + burn * power * (0.29 + 0.34 * r * (1. - r)) * rumble
            + burn
                * power
                * (0.009 * spool
                    + (0.008 + 0.007 * load - 0.004 * r) * whine
                    + (0.030 + 0.033 * load) * hiss
                    + 0.21 * fire
                    + (0.16 + 0.15 * load) * exhaust)
    }
}

#[derive(Default)]
struct Disc {
    phase: f32,
    second: bool,
    strength: f32,
    wake: Pole,
    slap: Pole,
    thud: Band,
    ring: Band,
    skin: Band,
    wash: Pole,
    rebound: Band,
    wind: Pole,
    buffet: Band,
}

struct Blades {
    structure: f32,
    air: f32,
    width: f32,
}

impl Disc {
    fn sample(&mut self, d: Drive, r: f32, load: f32, gust: f32, n: f32, b: f32) -> Blades {
        // Keep passage timing tied to the governor. Blade tracking, vortex
        // strength and wake texture vary without random walks in RPM.
        self.phase += r * (BLADE_HZ / RATE);
        if self.phase >= 1. {
            self.phase -= 1.;
            self.second = !self.second;
            let tracking = if self.second { 1.055 } else { 0.945 };
            self.strength = tracking + 0.071 * b + 0.036 * gust;
        }
        let v = d.knots.clamp(0., 150.);
        // Around effective translational lift the disc crosses its own wake.
        let etl = rise((v - 12.) / 8.) * (1. - rise((v - 20.) / 8.));
        let descending = rise(d.sink / 1100.) * rise(v / 18.) * (1. - rise((v - 54.) / 32.));
        let bank = d.bank.abs().min(1.);
        let vortex = descending * (0.65 + 0.65 * bank);
        // Collective changes the pressure and sharpness of each front. Torque
        // follows more slowly. A pull to arrest a descent is heard immediately.
        let bite = (0.30 + 0.76 * load + 0.24 * d.collective + 0.08 * bank).clamp(0.12, 1.45);
        let near = 1. - rise(d.agl / 80.);
        let ground = near * r * r;
        let run_up = near * rise((r - 0.39) * 3.5) * (1. - rise((r - 0.79) * 4.8));
        let speed = v * v * 0.0001;
        let scale = self.strength
            * (r * r * (0.30 + 0.98 * bite + 0.22 * etl + 0.30 * vortex + 0.19 * speed)
                + 0.83 * near * r * rise((r - 0.14) * 3.) * (1. - rise((r - 0.54) * 2.45)));
        let u = self.phase * (24. + 8. * bite + 7. * vortex);
        let lobe = |x: f32| 1. / (1. + x * x);
        let front = rise(u * 3.3) * lobe(u - 0.37);
        let rear = 0.53 * lobe((u - 2.25) * 0.60);
        // A brief, sharper second pressure reversal in a descending turn.
        let crack = vortex * (lobe(5. * (u - 0.73)) - 0.72 * lobe(3. * (u - 1.13)));
        let pressure = scale * (front + (0.60 * crack - rear) * rise(u * 2.));
        let slap = self.slap.lp(pressure, 0.14 + 0.15 * bite);
        let thud = self.thud.tick(slap, 0.0072, 0.13);
        let ring = self.ring.tick(slap, 0.0142, 0.20);
        let skin = self.skin.tick(slap, 0.052, 0.24);
        let structure = 0.24 * slap + 0.81 * thud + 0.42 * ring + 0.21 * skin;

        let wake = scale * lobe(0.21 * (u - 1.)) * rise(u * 2.);
        let rush = self.wake.lp(n, 0.091) * (0.19 * wake + 0.048 * r * r);
        // Reflected downwash builds as the disc spins up. Turbulence
        // between the skids and the ground fills the space between beats.
        let rebound = self.rebound.tick(b, 0.008, 0.87);
        let wash = self.wash.lp(b, 0.014) * (0.41 * wake + 0.24 * ground * bite)
            + rebound * (ground * (0.32 + 0.26 * bite) + 1.98 * run_up);
        let ram = speed * (0.87 + 0.11 * gust);
        let wind = 0.22 * self.wind.lp(b, 0.030) + 0.11 * self.buffet.tick(n, 0.069, 0.65);
        let air = rush + wash + wind * (ram + r * r * etl * 0.6);
        Blades { structure, air, width: 0.040 * wake + 0.018 * ram + 0.010 * ground }
    }
}

#[derive(Default)]
struct Transmission {
    tail: Osc,
    gears: Osc,
    mesh: Osc,
    tail_air: Band,
}

impl Transmission {
    fn sample(&mut self, r: f32, pedal: f32, load: f32, n: f32) -> f32 {
        // Geared to the main shaft. Pedal changes tail blade pitch, with
        // more anti-torque required as the pilot pulls collective.
        let tail = self.tail.tick(TAIL_HZ * r);
        let pitch = (0.54 + 0.53 * load + 0.40 * pedal).clamp(0.1, 1.5);
        let tail_air = self.tail_air.tick(n, 0.077 * r, 0.20);
        let aft = pitch * (0.041 * tail + 0.023 * (1. + 0.42 * tail) * tail_air);
        let gears = self.gears.tick(406. * r);
        // The modulation stops with the shaft too. A frozen negative tail
        // sample must never drive the mesh phase backwards on a cold restart.
        let mesh = self.mesh.tick((721. + 3.1 * tail) * r);
        let harmonic = 2. * mesh * mesh - 1.;
        let gearbox = (0.45 + load) * (0.024 * gears + 0.011 * mesh + 0.004 * harmonic);
        r * r * (aft + gearbox * (1. + 0.12 * tail))
    }
}

struct Cabin {
    through_glass: Pole,
    panel: Band,
    floor: Band,
    dc: Pole,
    diffuse: Pole,
    reflection: [f32; 512],
    head: usize,
}

impl Cabin {
    fn sample(&mut self, air: f32, body: f32, side: f32) -> [f32; 2] {
        // The glazing softens the airborne sound. The mast and gearbox also
        // excite the floor and instrument panel directly, bypassing the glass.
        let inside = self.through_glass.lp(air, 0.19);
        let structure =
            body + 0.51 * self.floor.tick(body, 0.016, 0.25) + 0.52 * self.panel.tick(body, 0.037, 0.29);
        let shell = inside + structure;
        let mono = shell - self.dc.lp(shell, 0.0034);
        // Short staggered reflections of the brighter part only. Bass stays
        // centered, including when the two channels are folded down to mono.
        let i = self.head;
        let tap = |lag: usize| self.reflection[(i + 512 - lag) & 511];
        let l = 0.26 * tap(137) - 0.16 * tap(353);
        let r = 0.24 * tap(211) - 0.15 * tap(431);
        self.reflection[i] = mono - self.diffuse.lp(mono, 0.013);
        self.head = (i + 1) & 511;
        let limit = |x: f32| 1.16 * x / (1. + 0.60 * x.abs());
        [limit(mono + l + side), limit(mono + r - side)]
    }
}

pub struct Turbine {
    seed: u32,
    from: Drive,
    to: Drive,
    current: Drive,
    at: usize,
    switching: bool,
    engine: Engine,
    rotor: Disc,
    transmission: Transmission,
    cabin: Cabin,
    gust: Pole,
    side: Pole,
}

impl Default for Turbine {
    fn default() -> Self {
        Self {
            seed: 0xa983b529,
            from: Drive::default(),
            to: Drive::default(),
            current: Drive::default(),
            at: TICK,
            switching: false,
            engine: Engine::default(),
            rotor: Disc::default(),
            transmission: Transmission::default(),
            cabin: Cabin {
                through_glass: Pole::default(),
                panel: Band::default(),
                floor: Band::default(),
                dc: Pole::default(),
                diffuse: Pole::default(),
                reflection: [0.; 512],
                head: 0,
            },
            gust: Pole::default(),
            side: Pole::default(),
        }
    }
}

impl Turbine {
    pub fn set(&mut self, to: Drive) {
        self.from = self.current;
        self.to = to;
        self.at = 0;
        // Jumping into an already flying aircraft must never sweep through
        // starter/ignition RPM. Fade across the change in one audio tick.
        self.switching = (to.engine - self.from.engine).abs() > 0.4;
    }

    #[inline]
    pub fn sample(&mut self) -> [f32; 2] {
        let mut gain = 1.;
        if self.at < TICK {
            self.at += 1;
            let t = self.at as f32 / TICK as f32;
            if self.switching {
                gain = rise((2. * t - 1.).abs());
                if self.at == TICK / 2 {
                    self.current = self.to;
                    self.rotor.strength = 0.;
                }
            } else {
                self.current = if self.at == TICK { self.to } else { self.from.towards(self.to, t) };
            }
        }
        let d = self.current;
        let n = noise(&mut self.seed);
        let b = noise(&mut self.seed);
        let gust = self.gust.lp(n, 0.00028) * 28.;
        let load = d.torque.clamp(0., 1.2);
        let r = d.rotor * (1. + 0.0015 * gust);
        let engine = self.engine.sample(d.engine, r, load, gust, n, b);
        let blades = self.rotor.sample(d, r, load, gust, n, b);
        let gears = self.transmission.sample(r, d.pedal, load, n);
        let side = blades.width * self.side.lp(n - b, 0.09) + 0.06 * d.bank * blades.air;
        let [l, r] = self.cabin.sample(engine + blades.air, gears + blades.structure, side);
        [gain * l, gain * r]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tachometer_and_angle_follow_the_same_curve() {
        let mut previous = run_up(0.);
        assert_eq!((previous.rotor, previous.engine, previous.full_speed_seconds), (0., 0., 0.));
        for tick in 1..=5100 {
            let now = run_up(tick as f64 / 60.);
            assert!(now.rotor >= previous.rotor && now.rotor <= 1.);
            assert!(now.engine >= previous.engine && now.engine <= 1.);
            let turns = now.full_speed_seconds - previous.full_speed_seconds;
            assert!((turns - (previous.rotor + now.rotor) / 120.).abs() < 1e-8);
            previous = now;
        }
        for (second, rpm) in [(45., 0.50), (60., 0.78), (75., 0.96), (80., 1.)] {
            assert_eq!(run_up(second).rotor, rpm);
        }
    }

    #[test]
    fn deck_beat_and_dynamic_range() {
        let mut synth = Turbine::default();
        synth.set(Drive { engine: 1., rotor: 1., torque: 0.21, ..Drive::default() });
        for _ in 0..48000 {
            synth.sample();
        }
        // 10 ms stereo power windows, just as for the 20 s reference excerpt.
        let mut windows = [0.; 2000];
        let mut passes: i32 = 0;
        for power in &mut windows {
            for _ in 0..480 {
                let previous = synth.rotor.phase;
                let [l, r] = synth.sample();
                passes += (synth.rotor.phase < previous) as i32;
                *power += l * l + r * r;
            }
        }
        assert!((passes - 216).abs() <= 1);
        windows.sort_unstable_by(f32::total_cmp);
        let ratio = windows[1900] / windows[100];
        assert!((7.94..15.85).contains(&ratio), "expected 9-12 dB, power ratio {ratio}");
    }

    #[test]
    fn blade_pitch_changes_the_sound_at_fixed_rpm() {
        let hover = Drive { engine: 1., rotor: 1., torque: 0.6, agl: 200., ..Drive::default() };
        let render = |drive| {
            let mut synth = Turbine::default();
            synth.set(drive);
            let mut power = 0.;
            for _ in 0..48000 {
                let [l, r] = synth.sample();
                power += l * l + r * r;
            }
            (power, synth.rotor.phase, synth.transmission.tail.0)
        };
        let (up, phase, tail) = render(Drive { collective: 0.7, ..hover });
        let (down, other, _) = render(Drive { collective: -0.7, ..hover });
        assert_eq!(phase, other);
        assert!(up > down * 1.25, "{up} vs {down}");
        let (left, _, _) = render(Drive { pedal: -1., ..hover });
        let (right, _, aft) = render(Drive { pedal: 1., ..hover });
        assert_eq!(tail, aft);
        assert!(right > left);
    }

    #[test]
    fn cold_restart_from_flight_keeps_the_gearbox_in_phase() {
        let mut synth = Turbine::default();
        synth.set(Drive { engine: 1., rotor: 1., torque: 0.6, ..Drive::default() });
        // Stop with the tail tone in its negative half-cycle, then press G.
        for _ in 0..9 * TICK {
            synth.sample();
        }
        for tick in 0..480 {
            let start = run_up(tick as f64 / 60.);
            synth.set(Drive {
                engine: start.engine,
                rotor: start.rotor as f32,
                torque: 0.21 * start.engine,
                ..Drive::default()
            });
            for _ in 0..TICK {
                let [l, r] = synth.sample();
                assert!((0.0..1.0).contains(&synth.transmission.mesh.0));
                assert!(l.abs().max(r.abs()) < 1.);
            }
        }
    }

    #[test]
    fn hot_restarts_skip_ignition_and_damaged_flight_stays_bounded() {
        let mut synth = Turbine::default();
        let high = Drive {
            engine: 1.03,
            rotor: 1.035,
            torque: 1.18,
            knots: 122.,
            sink: 1800.,
            bank: 0.7,
            collective: 1.,
            pedal: 1.,
            agl: 5.,
        };
        for target in [high, Drive::default(), high] {
            synth.set(target);
            for _ in 0..TICK {
                synth.sample();
                assert!(synth.current.engine == 0. || synth.current.engine == high.engine);
            }
        }
        for tick in 0..240 {
            if tick == 60 {
                synth.set(Drive { engine: 0.80, rotor: 0.78, knots: 36., ..high });
            }
            for _ in 0..TICK {
                let [l, r] = synth.sample();
                assert!(l.abs() < 1. && r.abs() < 1.);
            }
        }
    }

    #[test]
    fn high_speed_blade_passes_stand_out_above_the_rush_of_air() {
        for knots in [0., 80., 122.] {
            let mut synth = Turbine::default();
            synth.set(Drive { engine: 1., rotor: 1., torque: 0.7, knots, agl: 200., ..Drive::default() });
            for _ in 0..48000 {
                synth.sample();
            }
            let mut front = 0.;
            let mut gap = 0.;
            for _ in 0..96000 {
                let [l, r] = synth.sample();
                let power = l * l + r * r;
                // Equal windows at the blade pass and halfway to the next.
                if synth.rotor.phase < 0.10 {
                    front += power;
                }
                if (0.5..0.6).contains(&synth.rotor.phase) {
                    gap += power;
                }
            }
            assert!(front > 10. * gap && gap > 0., "{knots} kt: front {front}, gap {gap}");
        }
    }

    #[test]
    fn cold_and_loaded() {
        let mut a = Turbine::default();
        assert_eq!(a.sample(), [0.0; 2]);
        let mut b = Turbine::default();
        b.sample();
        let mut levels = [0.0; 2];
        let mut width = 0.0;
        for (j, level) in levels.iter_mut().enumerate() {
            let d = Drive {
                engine: 1.,
                rotor: 1.,
                torque: 0.55,
                knots: j as f32 * 120.,
                agl: 200.,
                ..Drive::default()
            };
            a.set(d);
            b.set(d);
            for _ in 0..48000 {
                let [l, r] = a.sample();
                assert_eq!([l, r], b.sample());
                assert!(l.is_finite() && r.is_finite() && l.abs().max(r.abs()) < 1.0);
                *level += l * l;
                width += (l - r).abs();
            }
        }
        assert!(levels[0] > 30.0 && levels[1] > levels[0] * 1.3, "{levels:?}");
        assert!(width > 100.);
    }
}
