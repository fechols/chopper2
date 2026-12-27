//! Read-only acoustic observations from the same populations the camera sees.
//! One dominant emitter per family bounds mixer work, even over dense towns.
use super::*;
use chopper_audio::island::{Island, Level, Source};
use chopper2_render::Camera;

pub(super) struct Listener {
    pub eye: V,
    right: V,
    front: V,
    transmission: f32,
    pub(super) mix: Island,
}

impl Listener {
    pub(super) fn new(camera: Camera, cockpit: bool) -> Self {
        Self {
            eye: camera.eye,
            right: camera.to_world().transform_dir(V::new(1., 0., 0.)),
            front: camera.forward(),
            transmission: if cockpit { 0.76 } else { 1. },
            mix: Island::default(),
        }
    }
    pub fn hear(&mut self, source: Source, at: V, strength: f32, pace: f32) {
        use Source::*;
        let range = match source {
            Birds => 205.,
            Gulls => 325.,
            Hooves => 195.,
            Road => 245.,
            Boat => 340.,
            Fire => 415.,
            Surf => 220.,
            Battle => 850.,
        };
        let d = at - self.eye;
        let d2 = d.dot(d);
        if d2 >= range * range || strength <= 0. {
            return;
        }
        // A broad centre for a source very close to or directly below the ears.
        let dist = d2.sqrt();
        let dir = d * (1. / dist.max(6.));
        let behind = 1. + 0.28 * dir.dot(self.front).min(0.);
        let x = dist / range;
        let level = self.transmission * strength * behind * (1. - x * x) / (1. + 6. * x * x);
        let [l, r] = self.mix.level(source).ears;
        if level * level <= l * l + r * r {
            return;
        }
        let pan = 0.90 * dir.dot(self.right).clamp(-1., 1.);
        self.mix.set(
            source,
            Level {
                ears: [level * (0.5 - 0.5 * pan).sqrt(), level * (0.5 + 0.5 * pan).sqrt()],
                speed: pace.clamp(0., 1.),
            },
        );
    }

    fn coast(&mut self, h: &Heightfield) {
        if self.eye.y > 220. || !inside(h, self.eye) {
            return;
        }
        // Find the edge between water and land, from either side of the shore.
        let submerged = |at: V| h.grid_ground(at.x, at.z) < 0.;
        let water = submerged(self.eye);
        let mut toward = V::default();
        let mut weight = 0.;
        for along in [xz(1., 0.), xz(0., 1.), xz(0.707, 0.707), xz(0.707, -0.707)] {
            for dir in [along, along * -1.] {
                for r in [24., 72., 130., 200.] {
                    let p = self.eye + dir * r;
                    if !inside(h, p) {
                        break;
                    }
                    if submerged(p) != water {
                        toward = toward + dir * (1. / r);
                        weight += 1. / r;
                        break;
                    }
                }
            }
        }
        if weight > 0. {
            let p = flat(self.eye) + unit(toward) * (2. / weight).min(205.);
            self.hear(Source::Surf, p, 0.77, 0.);
        }
    }
}
impl Life {
    pub(crate) fn listen(&self, h: &Heightfield, tick: u32, camera: Camera, cockpit: bool) -> Island {
        let mut listener = Listener::new(camera, cockpit);
        listener.coast(h);
        self.wild.sounds(h, &mut listener);
        self.traffic.sounds(h, &mut listener);
        if let Some(p) = self.env.fires.threat(camera.eye, 415.) {
            listener.hear(Source::Fire, traffic::ground(h, p), 1., 0.);
        }
        self.env.battle.sounds(h, tick, &mut listener);
        listener.mix
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn listener(yaw: f32, y: f32, cockpit: bool) -> Listener {
        Listener::new(
            Camera { eye: V::new(940., y, 960.), yaw, pitch: 0., roll: 0., fov: 1., aspect: 1.6, near: 1., far: 9500. },
            cockpit,
        )
    }

    #[test]
    fn turning_the_head_swaps_ears_and_height_and_cabin_attenuate() {
        let at = V::new(1000., 8., 960.);
        let listen = |yaw, y, cabin| {
            let mut a = listener(yaw, y, cabin);
            a.hear(Source::Boat, at, 1., 0.6);
            a.mix.level(Source::Boat).ears
        };
        let [l, r] = listen(0., 8., false);
        let [turned_l, turned_r] = listen(core::f32::consts::PI, 8., false);
        assert!(r > 3. * l && turned_l > 3. * turned_r);
        assert!((turned_l - r).abs() < 1e-5);
        assert!(listen(0., 8., true)[1] < r);
        assert!(listen(0., 145., false)[1] < r);
        assert_eq!(listen(0., 370., false), [0., 0.]);
        let ahead = listen(core::f32::consts::FRAC_PI_2, 8., false);
        assert!((ahead[0] - ahead[1]).abs() < 1e-5);
        assert!(ahead[0] > listen(-core::f32::consts::FRAC_PI_2, 8., false)[0]);
    }

    #[test]
    fn surf_tracks_the_shore_and_is_quiet_inland() {
        let mut h = field();
        let mut a = listener(0., 15., false);
        a.coast(&h);
        assert!(a.mix.silent());
        for row in h.height.chunks_mut(h.grid) {
            row[125..].fill(-7.);
        }
        a.coast(&h);
        let [left, right] = a.mix.level(Source::Surf).ears;
        assert!(right > left && left > 0.);
        let mut offshore = listener(0., 15., false);
        offshore.eye.x = 1055.;
        offshore.coast(&h);
        let [left, right] = offshore.mix.level(Source::Surf).ears;
        assert!(left > right && right > 0.);
    }
}
