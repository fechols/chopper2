//! As in Chopper 3, rising reload timers reveal actual shots without adding
//! events to the war. Keep the endpoints even if one unit dies in flight.
use super::*;
use chopper::warsim::entity::Vid;
use chopper2_render::effects::kind;

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Shot {
    from: V,
    to: V,
    born: u32,
    flight: u32,
}
#[derive(Default, serde::Serialize, serde::Deserialize, Clone)]
pub(super) struct Battle {
    #[serde(skip)]
    reload: Vec<(u8, u16)>,
    shots: Vec<Shot>,
    last: u32,
    danger: Vec<(V, u32)>,
}

impl Battle {
    pub(super) fn noise(&mut self, p: V, t: u32) {
        if let Some(d) = self.danger.iter_mut().find(|d| dist2(d.0, p) < 80. * 80.) {
            d.1 = t;
            return;
        }
        if self.danger.len() < 128 {
            self.danger.push((p, t));
        }
    }
    pub(super) fn threat(&self, p: V, r: f32) -> Option<V> {
        self.danger.iter().find(|d| dist2(d.0, p) < r * r).map(|d| d.0)
    }
    pub(super) fn observe(&mut self, w: &War, t: u32, pilot: V, firing: bool) {
        if w.now < self.last {
            *self = Self::default();
        }
        self.last = w.now;
        // Keep a report long enough to cross the audible 850 m at 343 m/s.
        self.shots.retain(|s| t - s.born < s.flight + 180);
        self.danger.retain(|d| t - d.1 < 8 * 60);
        if firing {
            self.noise(pilot, t);
        }
        self.reload.resize(w.ents.len(), (0, 0));
        for (i, e) in w.ents.iter().enumerate() {
            let old = core::mem::replace(&mut self.reload[i], (e.generation, e.cool));
            if !e.alive || old.0 != e.generation || e.cool <= old.1 {
                continue;
            }
            let endpoint = |u, v, k: chopper::warsim::kinds::Kind| V::new(u, k.altitude(), v) * TEXEL_M;
            let from = endpoint(e.u, e.v, e.kind);
            self.noise(from, t);
            // Fire at the pilot, explosions and smoking wrecks already have their own effects.
            if e.target == Vid::PLAYER {
                continue;
            }
            let Some(target) = w.get(e.target) else { continue };
            let to = endpoint(target.u, target.v, target.kind);
            self.noise(to, t);
            let flight = 4 + ((from - to).length() / 80.) as u32;
            if self.shots.len() < 256 {
                self.shots.push(Shot { from, to, born: t, flight });
            }
        }
    }
    pub(super) fn sounds(&self, h: &Heightfield, t: u32, ear: &mut sound::Listener) {
        for shot in &self.shots {
            let age = (t - shot.born) as f32;
            for (p, start, tail) in [(shot.from, 0., 13.), (shot.to, shot.flight as f32, 28.)] {
                if age < start || dist2(p, ear.eye) > 850. * 850. {
                    continue;
                }
                let at = p + V::new(0., h.surface(p.x, p.z), 0.);
                let since = age - start - (at - ear.eye).length() * (60. / 343.);
                if (0.0..tail).contains(&since) {
                    ear.hear(
                        chopper_audio::island::Source::Battle,
                        at,
                        (1. - since / tail).powi(2),
                        (1. - since / 4.).max(0.),
                    );
                }
            }
        }
    }
    pub(super) fn effects(&self, h: &Heightfield, t: u32, eye: V, out: &mut Vec<Fx>) {
        for s in &self.shots {
            if t - s.born >= s.flight + 24 || dist2(eye, s.from) > 2000. * 2000. {
                continue;
            }
            let age = t - s.born;
            let at = |p: V, up: f32| p + V::new(0., h.surface(p.x, p.z) + up, 0.);
            let (from, to) = (at(s.from, 2.), at(s.to, 1.));
            if age < 5 {
                out.push(Fx { kind: kind::MUZZLE, age: age as f32 * 3., pos: from });
            }
            if age < s.flight {
                for back in [0., 0.55] {
                    let f = (age as f32 - back).max(0.) / s.flight as f32;
                    out.push(Fx { kind: kind::MUZZLE, age: 8. + back * 6., pos: from + (to - from) * f });
                }
            } else if s.to.y == 0. {
                let k = if to.y <= 1. { kind::SPLASH } else { kind::IMPACT };
                out.push(Fx { kind: k, age: (age - s.flight) as f32, pos: to });
            }
        }
    }
}

#[cfg(feature = "std")]
impl Battle {
    pub(super) fn focus(&self) -> Option<V> {
        self.shots.last().map(|s| (s.from + s.to) * 0.5).or_else(|| self.danger.last().map(|d| d.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper::warsim::kinds::Kind;

    #[test]
    fn gunfire_reaches_the_listener_after_the_flash_and_from_the_right_side() {
        use chopper_audio::island::Source;
        let h = field();
        let camera = chopper2_render::Camera {
            eye: V::new(740., 8., 750.),
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            fov: 1.,
            aspect: 1.6,
            near: 1.,
            far: 9500.,
        };
        let mut battle = Battle::default();
        let at = flat(camera.eye);
        battle.shots.push(Shot { from: at + xz(343., 0.), to: at - xz(343., 0.), born: 0, flight: 20 });
        let report = |tick| {
            let mut ear = sound::Listener::new(camera, true);
            battle.sounds(&h, tick, &mut ear);
            ear.mix.level(Source::Battle).ears
        };
        let mut fx = Vec::new();
        battle.effects(&h, 0, camera.eye, &mut fx);
        assert!(!fx.is_empty());
        assert_eq!(report(59), [0.; 2]);
        let [l, r] = report(61);
        assert!(r > l && l > 0.);
        fx.clear();
        battle.effects(&h, 61, camera.eye, &mut fx);
        assert!(fx.is_empty());
        let [l, r] = report(81);
        assert!(l > r && r > 0.);
        assert_eq!(report(110), [0.; 2]);
    }

    #[test]
    fn firefights_come_from_real_units_and_only_draw_nearby() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let mut war = crate::war::start(&world, 1983);
        for kind in [Kind::Gunship, Kind::Radar, Kind::Sam] {
            assert!(war.ents.iter().any(|e| e.alive && e.kind == kind));
        }
        let mut battle = Battle::default();
        for _ in 0..420 * 60 {
            war.step();
            battle.observe(&war, war.now, V::default(), false);
            if !battle.shots.is_empty() {
                break;
            }
        }
        let shot = battle.shots.first().expect("units should engage on the island");
        assert!(battle.threat(shot.from, 81.).is_some());
        let mut fx = Vec::new();
        battle.effects(h, war.now, xz(-3000., -3000.), &mut fx);
        assert!(fx.is_empty());
        battle.effects(h, war.now, shot.from, &mut fx);
        assert!(fx.iter().any(|f| f.kind == kind::MUZZLE));

        // With the war held still, observing the same cooldown creates no
        // extra shots. Both flashes and the longer-lived alarm time out.
        battle.observe(&war, war.now + 60 * 9, V::default(), false);
        assert!(battle.shots.is_empty());
        assert!(battle.danger.is_empty());
    }
}
