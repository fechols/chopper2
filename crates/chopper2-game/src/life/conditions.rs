//! Weather and disturbances shared by the island's residents. The war is read-only.
use super::*;
use chopper::warsim::{Event, kinds::Kind};
use chopper2_render::{
    environment::{Wake, Wash},
    life::Density,
};

#[derive(Default)]
pub(super) struct Conditions {
    pub battle: battle::Battle,
    pub fires: fire::Fires,
    pub wake: Wake,
    pub override_wind: Option<V>,
    pub remote: bool,
    pub ignitions: Vec<V>,
    last: Option<V>,
    last_blast: Option<u32>,
}

impl Conditions {
    pub fn observe(&mut self, h: &Heightfield, game: &Game, pilot: V, firing: bool, density: Density) {
        let Some(war) = &game.war else { return };
        let t = game.agent.t;
        self.battle.observe(war, t, pilot, firing);
        self.override_wind = (!game.weather_air).then(|| {
            let [x, z] = crate::weather::wind_override(game.agent.body.air);
            xz(x, z)
        });
        // This is a read-only slice for the current frame. The game still drains
        // the complete log for radio and story processing, including fast-forward.
        for ev in game.frame_events() {
            if let &Event::Destroyed { u, v, kind, .. } = ev {
                let p = xz(u, v) * TEXEL_M;
                self.battle.noise(p, t);
                if density.fire > 0.
                    && !matches!(kind, Kind::Infantry | Kind::Freighter | Kind::MissileBoat | Kind::Gunboat)
                {
                    if self.remote {
                        self.ignitions.push(p)
                    } else {
                        self.fires.ignite(h, p, &fire::sky(&war.weather, p, self.override_wind));
                    }
                }
            }
        }
        if density.fire > 0. && self.last_blast != Some(t) {
            self.last_blast = Some(t);
            for (u, v, y) in game.blasts() {
                let p = xz(u, v) * TEXEL_M;
                if y * TEXEL_M - h.grid_ground(p.x, p.z) < 12. {
                    if self.remote {
                        self.ignitions.push(p)
                    } else {
                        self.fires.ignite(h, p, &fire::sky(&war.weather, p, self.override_wind));
                    }
                }
            }
        }
    }

    pub fn weather(&mut self, h: &Heightfield, t: u32, war: &War, scale: f32) {
        if t.is_multiple_of(10) {
            let wind = self.override_wind;
            self.fires.step(h, t / 10, war.seed(), scale, |p| fire::sky(&war.weather, p, wind));
        }
    }
    pub fn wash(&mut self, h: &Heightfield, p: V, rpm: f32, wind: V, scale: f32) {
        let v = flat(p - self.last.replace(p).unwrap_or(p)) * 10.;
        let y = h.grid_ground(p.x, p.z).max(0.);
        let height = (p.y - y).max(0.);
        let power = scale * rpm.clamp(0., 1.).powi(2) * (1. - height / 24.).clamp(0., 1.) / (1. + v.length() * 0.024);
        let rings = &mut self.wake.rings;
        rings.rotate_right(1);
        for r in &mut rings[1..] {
            r.at = r.at + wind * 0.075;
            r.age += 0.1;
            r.power *= 0.78;
            r.radius += 0.85;
        }
        rings[0] = Wash { at: V::new(p.x, y, p.z) - v * 0.06, radius: 19. + height * 0.46, power, age: 0. };
    }
    pub fn threat(&self, p: V, r: f32) -> Option<V> {
        self.fires.threat(p, r.min(140.)).or_else(|| self.battle.threat(p, r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_needs_rotor_speed_and_low_altitude_and_decays_downwind() {
        let h = field();
        let mut env = Conditions::default();
        let p = V::new(512., 12., 512.);
        let wind = xz(6., 0.);
        let offset = p + xz(8., 0.);
        for (height, rpm) in [(12., 0.), (60., 1.)] {
            env.wash(&h, V::new(p.x, height, p.z), rpm, wind, 1.);
            assert_eq!(env.wake.push(offset), V::default());
        }
        env.wash(&h, p, 1., wind, 1.);
        let push = env.wake.push(offset);
        assert!(push.x > 0.3 && push.z == 0.);
        let power = env.wake.rings[0].power;
        env.wash(&h, p + xz(4., 0.), 1., wind, 1.);
        assert!(env.wake.rings[0].power < power && env.wake.rings[1].at.x > p.x);
        for _ in 0..9 {
            env.wash(&h, p, 0., wind, 1.);
        }
        assert_eq!(env.wake.push(offset), V::default());
        env.wash(&h, p, 1., wind, 0.);
        assert_eq!(env.wake.push(offset), V::default());
    }

    #[test]
    fn observing_fast_forward_keeps_the_games_event_queue_and_replay_identical() {
        use chopper::warsim::Climate;
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let advance = |observe: bool| {
            let (mut game, nav) = crate::boot(&world, None);
            let mut war = crate::war::start_with_nav(&world, 1983, crate::war::GAME_SCALE, nav);
            war.set_climate(Climate::Clear);
            let mut military = crate::life::military::Military::new(&war);
            game.set_war(Some(war));
            game.weather_air = true;
            let mut env = Conditions::default();
            let density = Density { fire: 1., ..Density::default() };
            let mut seen = 0;
            let mut drained = 0;
            let mut hud = 0u64;
            for clock in (2..=420 * 60).step_by(2) {
                game.frame(clock, 0);
                seen += game.frame_events().len();
                if observe {
                    let (x, z, y) = game.agent.pos();
                    let p = V::new(x, y, z) * TEXEL_M;
                    env.observe(&world.heightfield, &game, p, false, density);
                    let w = game.war.as_deref().unwrap();
                    military.observe(w);
                    if clock % 60 == 0 {
                        let mut frame = chopper2_render::life::Living::default();
                        military.show(w, &world.heightfield, p, &mut frame);
                        env.weather(&world.heightfield, clock / 6, w, 1.);
                        let mut listener = sound::Listener::new(
                            chopper2_render::Camera {
                                eye: p,
                                yaw: 0.,
                                pitch: 0.,
                                roll: 0.,
                                fov: 1.,
                                aspect: 1.6,
                                near: 1.,
                                far: 9500.,
                            },
                            true,
                        );
                        env.battle.sounds(&world.heightfield, clock, &mut listener);
                        env.fires.show(&world.heightfield, p, &mut frame.environment);
                    }
                }
                // The fast-forward accumulates the mission log. Normal
                // flight consumes it every frame.
                if clock >= 350 * 60 {
                    drained += game.take_war_events().len();
                }
                hud = hud.wrapping_mul(31).wrapping_add((game.targets.len() as u64) << 16 | game.seeker.vid as u64);
            }
            assert_eq!(seen, drained);
            assert!(drained > 0);
            if observe {
                assert!(env.fires.ignitions > 0 && env.fires.area > 0);
            }
            (game.war.as_ref().unwrap().checksum(), drained, hud)
        };
        assert_eq!(advance(true), advance(false));
    }
}
