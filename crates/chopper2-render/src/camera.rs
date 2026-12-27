//! The eye: position and attitude, its matrices and its view frustum.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::math::{Mat4, Vec3};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Camera {
    pub eye: Vec3,
    /// Heading, radians: 0 looks north (-z), positive turns east (+x).
    pub yaw: f32,
    /// Radians up from level.
    pub pitch: f32,
    /// Radians, positive banks right.
    pub roll: f32,
    /// Vertical field of view, radians.
    pub fov: f32,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, -cy * cp)
    }

    pub fn view(&self) -> Mat4 {
        let look = Mat4::look_at(self.eye, self.eye + self.forward(), Vec3::new(0.0, 1.0, 0.0));
        Mat4::rotation_z(-self.roll) * look
    }

    /// The eye's space to the world: the inverse of `view` (the eye at the origin looking down -z, y up
    /// the screen).
    pub fn to_world(&self) -> Mat4 {
        Mat4::translation(self.eye.x, self.eye.y, self.eye.z)
            * Mat4::rotation_y(-self.yaw)
            * Mat4::rotation_x(self.pitch)
            * Mat4::rotation_z(self.roll)
    }

    pub fn projection(&self) -> Mat4 {
        Mat4::perspective(self.fov, self.aspect, self.near, self.far)
    }

    pub fn frustum(&self) -> Frustum {
        Frustum::from_clip(self.projection() * self.view())
    }
}

/// Six planes (a, b, c, d), inside where a x + b y + c z + d >= 0.
pub struct Frustum {
    planes: [[f32; 4]; 6],
}

impl Frustum {
    /// The planes of clip matrix `m` (projection * view), as Gribb and Hartmann extract them.
    pub fn from_clip(m: Mat4) -> Self {
        let r = [m.row(0), m.row(1), m.row(2), m.row(3)];
        let add = |a: [f32; 4], b: [f32; 4], s: f32| [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2], a[3] + s * b[3]];
        Self {
            planes: [
                add(r[3], r[0], 1.0),
                add(r[3], r[0], -1.0),
                add(r[3], r[1], 1.0),
                add(r[3], r[1], -1.0),
                add(r[3], r[2], 1.0),
                add(r[3], r[2], -1.0),
            ],
        }
    }

    /// Whether any of the box (lo, hi) may be inside.
    pub fn sees(&self, lo: Vec3, hi: Vec3) -> bool {
        self.planes.iter().all(|p| {
            let x = if p[0] >= 0.0 { hi.x } else { lo.x };
            let y = if p[1] >= 0.0 { hi.y } else { lo.y };
            let z = if p[2] >= 0.0 { hi.z } else { lo.z };
            p[0] * x + p[1] * y + p[2] * z + p[3] >= 0.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frustum_keeps_what_is_ahead() {
        let cam = Camera {
            eye: Vec3::new(0.0, 100.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            fov: 1.0,
            aspect: 16.0 / 9.0,
            near: 1.0,
            far: 1000.0,
        };
        let f = cam.frustum();
        let unit = Vec3::new(5.0, 5.0, 5.0);
        let ahead = Vec3::new(0.0, 100.0, -200.0);
        let behind = Vec3::new(0.0, 100.0, 200.0);
        assert!(f.sees(ahead - unit, ahead + unit));
        assert!(!f.sees(behind - unit, behind + unit));
        assert!(!f.sees(Vec3::new(0.0, 100.0, -2000.0) - unit, Vec3::new(0.0, 100.0, -2000.0) + unit));
    }

    /// `to_world` undoes `view` at any attitude, and the eye's forward is the camera's.
    #[test]
    fn to_world_inverts_the_view() {
        for (yaw, pitch, roll) in [(0.0f32, 0.0f32, 0.0f32), (0.7, -0.3, 0.4), (-2.5, 0.5, -0.5)] {
            let cam = Camera { eye: Vec3::new(10.0, 200.0, -30.0), yaw, pitch, roll, fov: 1.0, aspect: 1.5, near: 1.0, far: 100.0 };
            let m = cam.view() * cam.to_world();
            for v in [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(3.0, -2.0, 5.0)] {
                assert!((m.transform_point(v) - v).length() < 1e-3, "{yaw} {pitch} {roll}: {v:?}");
            }
            let fwd = cam.to_world().transform_dir(Vec3::new(0.0, 0.0, -1.0));
            assert!((fwd - cam.forward()).length() < 1e-4);
        }
    }
}
