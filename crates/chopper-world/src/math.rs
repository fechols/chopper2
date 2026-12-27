//! Small vector and matrix types for driving fixed-function GL (column-major, as glLoadMatrixf takes).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use core::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Self) -> Self {
        Self::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn normalized(self) -> Self {
        self * (1.0 / self.length())
    }
}

impl From<[f32; 3]> for Vec3 {
    fn from(a: [f32; 3]) -> Self {
        Self::new(a[0], a[1], a[2])
    }
}
impl From<Vec3> for [f32; 3] {
    fn from(v: Vec3) -> Self {
        [v.x, v.y, v.z]
    }
}
impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }
}

/// A 4x4 matrix, column-major: `m[c][r]`.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Self = Self([[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]);

    pub fn as_ptr(&self) -> *const f32 {
        self.0.as_ptr().cast()
    }

    pub fn translation(x: f32, y: f32, z: f32) -> Self {
        let mut m = Self::IDENTITY;
        m.0[3] = [x, y, z, 1.0];
        m
    }

    pub fn rotation_x(a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self([[1., 0., 0., 0.], [0., c, s, 0.], [0., -s, c, 0.], [0., 0., 0., 1.]])
    }

    pub fn rotation_z(a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self([[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]])
    }

    /// Row `i` (as written on paper).
    pub fn row(&self, i: usize) -> [f32; 4] {
        [self.0[0][i], self.0[1][i], self.0[2][i], self.0[3][i]]
    }

    pub fn rotation_y(a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self([[c, 0., -s, 0.], [0., 1., 0., 0.], [s, 0., c, 0.], [0., 0., 0., 1.]])
    }

    /// A turn by `a` radians about the unit vector `axis` (anticlockwise looking down it, as the
    /// `rotation_*` above).
    pub fn rotation_axis(axis: Vec3, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        let t = 1.0 - c;
        let Vec3 { x, y, z } = axis;
        Self::from_rows([
            [c + x * x * t, x * y * t - z * s, x * z * t + y * s, 0.],
            [x * y * t + z * s, c + y * y * t, y * z * t - x * s, 0.],
            [x * z * t - y * s, y * z * t + x * s, c + z * z * t, 0.],
            [0., 0., 0., 1.],
        ])
    }

    /// OpenGL's perspective projection (as gluPerspective): vertical field of view in radians.
    pub fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (fovy / 2.0).tan();
        let d = near - far;
        Self([[f / aspect, 0., 0., 0.], [0., f, 0., 0.], [0., 0., (far + near) / d, -1.], [0., 0., 2. * far * near / d, 0.]])
    }

    /// A matrix from its rows (as written on paper), stored column-major.
    pub fn from_rows(r: [[f32; 4]; 4]) -> Self {
        let mut m = [[0f32; 4]; 4];
        for (row, vals) in r.iter().enumerate() {
            for (col, v) in vals.iter().enumerate() {
                m[col][row] = *v;
            }
        }
        Self(m)
    }

    /// OpenGL's orthographic projection (as glOrtho).
    pub fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> Self {
        Self::from_rows([
            [2. / (r - l), 0., 0., -(r + l) / (r - l)],
            [0., 2. / (t - b), 0., -(t + b) / (t - b)],
            [0., 0., -2. / (f - n), -(f + n) / (f - n)],
            [0., 0., 0., 1.],
        ])
    }

    /// A view matrix looking from `eye` towards `target` (as gluLookAt).
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalized();
        let s = f.cross(up).normalized();
        let u = s.cross(f);
        Self::from_rows([
            [s.x, s.y, s.z, -s.dot(eye)],
            [u.x, u.y, u.z, -u.dot(eye)],
            [-f.x, -f.y, -f.z, f.dot(eye)],
            [0., 0., 0., 1.],
        ])
    }

    /// The matrix applied to a point (w = 1), with the perspective divide.
    pub fn transform_point(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        let w = m[0][3] * v.x + m[1][3] * v.y + m[2][3] * v.z + m[3][3];
        Vec3::new(
            m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z + m[3][0],
            m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z + m[3][1],
            m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z + m[3][2],
        ) * (1.0 / w)
    }

    /// The matrix applied to a direction (w = 0).
    pub fn transform_dir(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z,
            m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z,
            m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z,
        )
    }
}

impl Mul for Mat4 {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        let mut r = [[0f32; 4]; 4];
        for (c, col) in r.iter_mut().enumerate() {
            for (row, out) in col.iter_mut().enumerate() {
                *out = (0..4).map(|k| self.0[k][row] * o.0[c][k]).sum();
            }
        }
        Self(r)
    }
}

/// Maths that comes out the same to the bit on every platform (plain IEEE adds, multiplies, divides and
/// square roots; no calls into the platform's maths library, whose `atan2`, `powf` and `hypot` differ in
/// the last bit between MSVC and glibc). For what the war's simulation is given (the ground's heights,
/// the layout), which must be identical on a PC and the board. The war's own copy is
/// `chopper::warsim::fmath`.
pub mod det {
    use core::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
    #[cfg(not(feature = "std"))]
    #[allow(unused_imports)]
    use chopper_nostd::prelude::*;

    /// The length of (x, y).
    pub fn length(x: f32, y: f32) -> f32 {
        (x * x + y * y).sqrt()
    }

    fn atan_unit(t: f32) -> f32 {
        let (base, t) = if t > 0.414_213_57 { (FRAC_PI_4, (t - 1.0) / (t + 1.0)) } else { (0.0, t) };
        let t2 = t * t;
        base + t * (1.0 + t2 * (-1.0 / 3.0 + t2 * (1.0 / 5.0 + t2 * (-1.0 / 7.0 + t2 * (1.0 / 9.0 + t2 * (-1.0 / 11.0))))))
    }

    /// As `f32::atan2(y, x)`, to about 1e-5.
    pub fn atan2(y: f32, x: f32) -> f32 {
        if x == 0.0 && y == 0.0 {
            return 0.0;
        }
        let (ax, ay) = (x.abs(), y.abs());
        let a = if ay <= ax { atan_unit(ay / ax) } else { FRAC_PI_2 - atan_unit(ax / ay) };
        let a = if x < 0.0 { PI - a } else { a };
        if y < 0.0 { -a } else { a }
    }

    /// (sin x, cos x), to about 1e-6.
    pub fn sin_cos(x: f32) -> (f32, f32) {
        let x = x - (x / TAU + 0.5).floor() * TAU;
        let q = (x / FRAC_PI_2 + 0.5).floor();
        let r = x - q * FRAC_PI_2;
        let r2 = r * r;
        let s = r * (1.0 + r2 * (-1.0 / 6.0 + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0 + r2 * (1.0 / 362_880.0)))));
        let c = 1.0 + r2 * (-0.5 + r2 * (1.0 / 24.0 + r2 * (-1.0 / 720.0 + r2 * (1.0 / 40_320.0 + r2 * (-1.0 / 3_628_800.0)))));
        match (q as i32).rem_euclid(4) {
            0 => (s, c),
            1 => (c, -s),
            2 => (-s, -c),
            _ => (-c, s),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_y_turns_x_towards_minus_z() {
        let v = Mat4::rotation_y(core::f32::consts::FRAC_PI_2).transform_dir(Vec3::new(1., 0., 0.));
        assert!((v - Vec3::new(0., 0., -1.)).length() < 1e-6);
    }

    #[test]
    fn look_at_puts_target_on_minus_z() {
        let v = Mat4::look_at(Vec3::new(5., 7., 9.), Vec3::new(1., 2., 3.), Vec3::new(0., 1., 0.));
        let p = v.transform_point(Vec3::new(1., 2., 3.));
        assert!(p.x.abs() < 1e-4 && p.y.abs() < 1e-4 && p.z < 0.0);
    }

    #[test]
    fn ortho_maps_box_to_unit_cube() {
        let m = Mat4::ortho(-2., 2., -1., 3., 1., 11.);
        let near_corner = m.transform_point(Vec3::new(-2., -1., -1.));
        let far_corner = m.transform_point(Vec3::new(2., 3., -11.));
        assert!((near_corner - Vec3::new(-1., -1., -1.)).length() < 1e-5);
        assert!((far_corner - Vec3::new(1., 1., 1.)).length() < 1e-5);
    }

    #[test]
    fn product_applies_right_then_left() {
        let m = Mat4::translation(1., 2., 3.) * Mat4::rotation_x(0.3);
        let v = m.transform_dir(Vec3::new(0., 1., 0.));
        assert!((v - Mat4::rotation_x(0.3).transform_dir(Vec3::new(0., 1., 0.))).length() < 1e-6);
        assert_eq!(m.0[3], [1., 2., 3., 1.]);
    }

    #[test]
    fn rotation_axis_agrees_with_the_axis_rotations() {
        let v = Vec3::new(0.3, -1.2, 2.5);
        for a in [0.4f32, -1.3, 2.9] {
            for (axis, m) in [(Vec3::new(1., 0., 0.), Mat4::rotation_x(a)), (Vec3::new(0., 1., 0.), Mat4::rotation_y(a)), (Vec3::new(0., 0., 1.), Mat4::rotation_z(a))] {
                let d = Mat4::rotation_axis(axis, a).transform_dir(v) - m.transform_dir(v);
                assert!(d.length() < 1e-5, "{axis:?} {a}");
            }
        }
    }

    #[test]
    fn det_matches_the_library() {
        for i in -30..=30 {
            for j in -30..=30 {
                let (y, x) = (i as f32 * 0.41, j as f32 * 0.33);
                if i != 0 || j != 0 {
                    assert!((det::atan2(y, x) - y.atan2(x)).abs() < 2e-5);
                }
                assert!((det::length(x, y) - x.hypot(y)).abs() < 1e-5);
            }
        }
        for k in -500..500 {
            let x = k as f32 * 0.031;
            let (s, c) = det::sin_cos(x);
            assert!((s - x.sin()).abs() < 2e-6 && (c - x.cos()).abs() < 2e-6);
        }
    }
}
