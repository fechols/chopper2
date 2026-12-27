//! Zeus smoke. Only the renderer sees these sprites. Each plume keeps
//! the position, wind history and age supplied by the simulation.
use super::*;
use core::f32::consts::TAU;

const LIMIT: usize = 320;
const SMOKE_LIMIT: usize = 192;

struct Sprite {
    p: Vec3,
    radius: f32,
    angle: f32,
    layer: u8,
    alpha: f32,
    depth: f32,
}

#[derive(Default)]
pub(super) struct Batch {
    sprites: Vec<Sprite>,
    puff_count: usize,
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    uv: Vec<[u8; 4]>,
}

impl Batch {
    pub(super) fn add(&mut self, p: Vec3, radius: f32, seed: u32, age: f32, alpha: f32, shade: u8) {
        if self.puff_count >= SMOKE_LIMIT || self.sprites.len() >= LIMIT || radius < 0.08 || alpha < 0.01 {
            return;
        }
        // Keep the same texture for a parcel's lifetime. Adjacent plumes
        // tumble at slightly different rates instead of popping between tiles.
        self.puff_count += 1;
        let angle = TAU * hash(seed, 61) + age * (hash(seed, 62) - 0.5) * 2.5;
        let layer = shade * 2 + u8::from(hash(seed, 63) >= 0.5);
        self.sprites.push(Sprite { p, radius, angle, layer, alpha, depth: 0. });
    }

    pub(super) fn flame(&mut self, base: Vec3, height: f32, wind: Vec3, seed: u32, frame: u32) {
        if self.sprites.len() >= LIMIT || height < 0.2 {
            return;
        }
        let radius = height * 0.66;
        let p = base + Vec3::new(0., height * 0.49, 0.) + wind * (height * 0.025);
        let layer = 6 + (hash(seed, frame) * 4.) as u8;
        self.sprites.push(Sprite { p, radius, angle: 0., layer, alpha: 0.96, depth: 0. });
    }

    pub(super) fn draw(
        &mut self,
        list: &mut DrawList,
        camera: &Camera,
        light: crate::weather::Light,
        full: bool,
    ) -> usize {
        if self.sprites.is_empty() {
            return 0;
        }
        self.puff_count = 0;
        let forward = camera.forward();
        // Bound the pixel cost of overlapping translucent quads near
        // the camera. A lower detail tier also omits secondary plumes.
        let max_radius = (camera.fov * 0.5).tan() * if full { 0.46 } else { 0.235 };
        for s in &mut self.sprites {
            s.depth = (s.p - camera.eye).dot(forward);
        }
        self.sprites.sort_unstable_by(|a, b| b.depth.total_cmp(&a.depth));
        let view = camera.to_world();
        let right = view.transform_dir(Vec3::new(1., 0., 0.));
        let up = view.transform_dir(Vec3::new(0., 1., 0.));
        let brightness = (light.ambient + 0.45 * light.sun).min(1.);
        let byte = |v: f32| (255. * v.clamp(0., 1.) + 0.5) as u8;
        let [r, g, b] = light.tint.map(|x| byte(x * brightness));
        self.pos.clear();
        self.col.clear();
        self.uv.clear();
        for s in self.sprites.drain(..) {
            // Fade close to the pilot, before the near plane clips the
            // entire billboard. This also bounds overdraw flying into a fire.
            let fade = ((s.depth - camera.near) / s.radius - 0.45).clamp(0., 1.);
            let a = byte(fade * s.alpha);
            if a == 0 || list.pos.len() + self.pos.len() + 6 > 348_000 {
                continue;
            }
            let (sin, cos) = s.angle.sin_cos();
            let fire = s.layer >= 6;
            let colour = if fire { [255, 255, 255, a] } else { [r, g, b, a] };
            let radius = s.radius.min(s.depth * max_radius);
            // Anchor the foot of each flame to the terrain when banking.
            let mut centre = s.p;
            let (x, y) = if fire {
                centre.y -= (s.radius - radius) * (0.49 / 0.66);
                let horizontal = Vec3::new(-forward.z, 0., forward.x);
                let across = if horizontal.dot(horizontal) < 0.001 { right } else { horizontal.normalized() };
                (across * radius, Vec3::new(0., radius, 0.))
            } else {
                ((right * cos + up * sin) * radius, (up * cos - right * sin) * radius)
            };
            for (u, v) in [(0, 0), (255, 0), (0, 255), (0, 255), (255, 0), (255, 255)] {
                let dx = if u == 0 { -1. } else { 1. };
                let dy = if v == 0 { 1. } else { -1. };
                self.pos.push((centre + x * dx + y * dy).into());
                self.col.push(colour);
                self.uv.push([u, v, s.layer, if fire { 255 } else { 0 }]);
            }
        }
        list.plain_shaded(Kind::Smoke, &self.pos, &self.col, &self.uv);
        self.pos.len() / 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flames_stay_upright_and_share_the_smoke_draw() {
        let mut list = DrawList::default();
        let cam = Camera {
            eye: Vec3::default(),
            yaw: 0.,
            pitch: -0.15,
            roll: 0.6,
            fov: 1.,
            aspect: 1.77,
            near: 1.,
            far: 300.,
        };
        let mut batch = Batch::default();
        let light = crate::weather::Light::clear(&Look::default());
        batch.add(Vec3::new(0., 1., -50.), 3., 7, 0.5, 0.75, 1);
        batch.flame(Vec3::new(0., 0., -30.), 4., Vec3::default(), 123, 17);
        assert_eq!(batch.draw(&mut list, &cam, light, false), 4);
        assert_eq!(list.draws.len(), 1);
        assert_eq!(list.pos[6][1], list.pos[7][1]);
        assert!(list.pos[6][1] > list.pos[8][1]);
        assert!((6..10).contains(&list.shade[6][2]));
        assert_eq!(list.shade[6][3], 255);
    }

    #[test]
    fn smoke_is_one_depth_sorted_batch_with_no_leftovers() {
        let mut list = DrawList::default();
        let cam =
            Camera { eye: Vec3::default(), yaw: 0., pitch: 0., roll: 0., fov: 1., aspect: 1.77, near: 1., far: 300. };
        let mut batch = Batch::default();
        let light = crate::weather::Light::clear(&Look::default());
        for (z, shade) in [(-8., 0), (-26., 1), (9., 2), (-15., 2)] {
            batch.add(Vec3::new(0., 0., z), 3., 7, 0.5, 0.75, shade);
        }
        assert_eq!(batch.draw(&mut list, &cam, light, true), 6);
        assert_eq!(list.draws.len(), 1);
        assert_eq!(list.draws[0].kind, Kind::Smoke);
        for (i, (z, shade)) in [(-26., 1), (-15., 2), (-8., 0)].into_iter().enumerate() {
            for j in i * 6..i * 6 + 6 {
                assert_eq!(list.pos[j][2], z);
                assert_eq!(list.shade[j][2] / 2, shade);
                assert_eq!(list.col[j][3], 191);
            }
        }
        assert_eq!(batch.draw(&mut list, &cam, light, true), 0);
        assert_eq!(list.draws.len(), 1);
    }
}
