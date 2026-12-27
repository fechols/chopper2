//! What Chopper's crates take from `std`, for a build without it (the Zeus console: `no_std` with
//! `alloc`, over a C library). A crate built without its `std` feature has, in every file,
//! `use chopper_nostd::prelude::*`, and names maps and the once-cell through its `compat` module.
//!
//! The floats' methods (`Float`) are the C library's (`sinf`, ...), as `std`'s are on a hosted target.
//! Those that are exact by IEEE 754 (`sqrt`, `floor`, `ceil`, `round`, `trunc`) give `std`'s results bit
//! for bit; `powi` multiplies in the order of compiler-rt's `__powisf2`, which is what `std` calls. The
//! war uses nothing else of them (`warsim::fmath`), so it stays the same on every platform.
#![no_std]

extern crate alloc;

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU8, Ordering};

pub use hashbrown::{HashMap, HashSet};

/// In every file of a crate built without `std`: what `std`'s prelude has and `core`'s has not.
pub mod prelude {
    pub use crate::Float;
    pub use alloc::borrow::ToOwned;
    pub use alloc::boxed::Box;
    pub use alloc::format;
    pub use alloc::string::{String, ToString};
    pub use alloc::vec;
    pub use alloc::vec::Vec;
}

unsafe extern "C" {
    #[allow(dead_code)]
    safe fn sqrtf(x: f32) -> f32;
    safe fn floorf(x: f32) -> f32;
    safe fn ceilf(x: f32) -> f32;
    safe fn roundf(x: f32) -> f32;
    safe fn truncf(x: f32) -> f32;
    safe fn fmaf(x: f32, y: f32, z: f32) -> f32;
    safe fn powf(x: f32, y: f32) -> f32;
    safe fn hypotf(x: f32, y: f32) -> f32;
    safe fn expf(x: f32) -> f32;
    safe fn exp2f(x: f32) -> f32;
    safe fn logf(x: f32) -> f32;
    safe fn log2f(x: f32) -> f32;
    safe fn log10f(x: f32) -> f32;
    safe fn cbrtf(x: f32) -> f32;
    safe fn sinf(x: f32) -> f32;
    safe fn cosf(x: f32) -> f32;
    safe fn tanf(x: f32) -> f32;
    safe fn asinf(x: f32) -> f32;
    safe fn acosf(x: f32) -> f32;
    safe fn atanf(x: f32) -> f32;
    safe fn atan2f(x: f32, y: f32) -> f32;
    safe fn tanhf(x: f32) -> f32;

    #[allow(dead_code)]
    safe fn sqrt(x: f64) -> f64;
    safe fn floor(x: f64) -> f64;
    safe fn ceil(x: f64) -> f64;
    safe fn round(x: f64) -> f64;
    safe fn trunc(x: f64) -> f64;
    safe fn fma(x: f64, y: f64, z: f64) -> f64;
    safe fn pow(x: f64, y: f64) -> f64;
    safe fn hypot(x: f64, y: f64) -> f64;
    safe fn exp(x: f64) -> f64;
    safe fn exp2(x: f64) -> f64;
    safe fn log(x: f64) -> f64;
    safe fn log2(x: f64) -> f64;
    safe fn log10(x: f64) -> f64;
    safe fn cbrt(x: f64) -> f64;
    safe fn sin(x: f64) -> f64;
    safe fn cos(x: f64) -> f64;
    safe fn tan(x: f64) -> f64;
    safe fn asin(x: f64) -> f64;
    safe fn acos(x: f64) -> f64;
    safe fn atan(x: f64) -> f64;
    safe fn atan2(x: f64, y: f64) -> f64;
    safe fn tanh(x: f64) -> f64;
}

/// `std`'s methods of `f32` and `f64` that `core` has not.
pub trait Float: Sized {
    fn sqrt(self) -> Self;
    fn floor(self) -> Self;
    fn ceil(self) -> Self;
    fn round(self) -> Self;
    fn trunc(self) -> Self;
    fn fract(self) -> Self;
    fn mul_add(self, a: Self, b: Self) -> Self;
    fn powi(self, n: i32) -> Self;
    fn powf(self, n: Self) -> Self;
    fn rem_euclid(self, rhs: Self) -> Self;
    fn div_euclid(self, rhs: Self) -> Self;
    fn hypot(self, other: Self) -> Self;
    fn exp(self) -> Self;
    fn exp2(self) -> Self;
    fn ln(self) -> Self;
    fn log2(self) -> Self;
    fn log10(self) -> Self;
    fn cbrt(self) -> Self;
    fn sin(self) -> Self;
    fn cos(self) -> Self;
    fn tan(self) -> Self;
    fn asin(self) -> Self;
    fn acos(self) -> Self;
    fn atan(self) -> Self;
    fn atan2(self, other: Self) -> Self;
    fn tanh(self) -> Self;
    fn sin_cos(self) -> (Self, Self);
}

macro_rules! float {
    ($t:ty, $sfx:literal: $sqrt:ident $floor:ident $ceil:ident $round:ident $trunc:ident $fma:ident $pow:ident $hypot:ident $exp:ident $exp2:ident
     $ln:ident $log2:ident $log10:ident $cbrt:ident $sin:ident $cos:ident $tan:ident $asin:ident $acos:ident $atan:ident $atan2:ident $tanh:ident) => {
        impl Float for $t {
            #[inline]
            fn sqrt(self) -> Self {
                // The CPU's own (IEEE's square root, exact).
                #[cfg(target_arch = "riscv64")]
                {
                    let r: $t;
                    unsafe { core::arch::asm!(concat!("fsqrt.", $sfx, " {r}, {x}"), r = lateout(freg) r, x = in(freg) self, options(pure, nomem, nostack)) };
                    r
                }
                #[cfg(not(target_arch = "riscv64"))]
                $sqrt(self)
            }
            #[inline]
            fn floor(self) -> Self {
                $floor(self)
            }
            #[inline]
            fn ceil(self) -> Self {
                $ceil(self)
            }
            #[inline]
            fn round(self) -> Self {
                $round(self)
            }
            #[inline]
            fn trunc(self) -> Self {
                $trunc(self)
            }
            #[inline]
            fn fract(self) -> Self {
                self - $trunc(self)
            }
            #[inline]
            fn mul_add(self, a: Self, b: Self) -> Self {
                $fma(self, a, b)
            }
            /// compiler-rt's `__powisf2`: by squaring, the reciprocal for a negative power.
            #[inline]
            fn powi(self, n: i32) -> Self {
                let (mut a, mut r) = (self, 1.0);
                let mut k = n.unsigned_abs();
                loop {
                    if k & 1 != 0 {
                        r *= a;
                    }
                    k >>= 1;
                    if k == 0 {
                        break;
                    }
                    a *= a;
                }
                if n < 0 { 1.0 / r } else { r }
            }
            #[inline]
            fn powf(self, n: Self) -> Self {
                $pow(self, n)
            }
            #[inline]
            fn rem_euclid(self, rhs: Self) -> Self {
                let r = self % rhs;
                if r < 0.0 { r + rhs.abs() } else { r }
            }
            #[inline]
            fn div_euclid(self, rhs: Self) -> Self {
                let q = $trunc(self / rhs);
                if self % rhs < 0.0 {
                    return if rhs > 0.0 { q - 1.0 } else { q + 1.0 };
                }
                q
            }
            #[inline]
            fn hypot(self, other: Self) -> Self {
                $hypot(self, other)
            }
            #[inline]
            fn exp(self) -> Self {
                $exp(self)
            }
            #[inline]
            fn exp2(self) -> Self {
                $exp2(self)
            }
            #[inline]
            fn ln(self) -> Self {
                $ln(self)
            }
            #[inline]
            fn log2(self) -> Self {
                $log2(self)
            }
            #[inline]
            fn log10(self) -> Self {
                $log10(self)
            }
            #[inline]
            fn cbrt(self) -> Self {
                $cbrt(self)
            }
            #[inline]
            fn sin(self) -> Self {
                $sin(self)
            }
            #[inline]
            fn cos(self) -> Self {
                $cos(self)
            }
            #[inline]
            fn tan(self) -> Self {
                $tan(self)
            }
            #[inline]
            fn asin(self) -> Self {
                $asin(self)
            }
            #[inline]
            fn acos(self) -> Self {
                $acos(self)
            }
            #[inline]
            fn atan(self) -> Self {
                $atan(self)
            }
            #[inline]
            fn atan2(self, other: Self) -> Self {
                $atan2(self, other)
            }
            #[inline]
            fn tanh(self) -> Self {
                $tanh(self)
            }
            #[inline]
            fn sin_cos(self) -> (Self, Self) {
                ($sin(self), $cos(self))
            }
        }
    };
}
float!(f32, "s": sqrtf floorf ceilf roundf truncf fmaf powf hypotf expf exp2f logf log2f log10f cbrtf sinf cosf tanf asinf acosf atanf atan2f tanhf);
float!(f64, "d": sqrt floor ceil round trunc fma pow hypot exp exp2 log log2 log10 cbrt sin cos tan asin acos atan atan2 tanh);

/// Work for every CPU there is: `job(k)` for each `k` below `n`, in any order, on any CPU, all done on
/// return. The platform says how ([`set_parallel`]); until it has, one after another here.
pub fn for_each(n: usize, job: &(dyn Fn(usize) + Sync)) {
    let hook = PARALLEL.load(Ordering::Acquire);
    if hook.is_null() {
        (0..n).for_each(job);
    } else {
        let run: Parallel = unsafe { core::mem::transmute(hook) };
        run(n, job);
    }
}

/// How the platform spreads work over its CPUs (`for_each`'s contract).
pub type Parallel = fn(n: usize, job: &(dyn Fn(usize) + Sync));

static PARALLEL: core::sync::atomic::AtomicPtr<()> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

pub fn set_parallel(run: Parallel) {
    PARALLEL.store(run as *mut (), Ordering::Release);
}

/// `std::sync::OnceLock`, as far as Chopper uses it: a value made once, by whichever CPU asks first; the
/// others spin until it is there.
pub struct OnceLock<T> {
    state: AtomicU8,
    value: UnsafeCell<MaybeUninit<T>>,
}

const EMPTY: u8 = 0;
const BUSY: u8 = 1;
const FULL: u8 = 2;

unsafe impl<T: Send + Sync> Sync for OnceLock<T> {}
unsafe impl<T: Send> Send for OnceLock<T> {}

impl<T> OnceLock<T> {
    pub const fn new() -> Self {
        OnceLock { state: AtomicU8::new(EMPTY), value: UnsafeCell::new(MaybeUninit::uninit()) }
    }

    pub fn get(&self) -> Option<&T> {
        (self.state.load(Ordering::Acquire) == FULL).then(|| unsafe { (*self.value.get()).assume_init_ref() })
    }

    /// `Err(value)` if there was one already.
    pub fn set(&self, value: T) -> Result<(), T> {
        let mut value = Some(value);
        self.get_or_init(|| value.take().unwrap());
        value.map_or(Ok(()), Err)
    }

    pub fn into_inner(mut self) -> Option<T> {
        (core::mem::replace(self.state.get_mut(), EMPTY) == FULL).then(|| unsafe { self.value.get_mut().assume_init_read() })
    }

    pub fn get_or_init(&self, make: impl FnOnce() -> T) -> &T {
        let mut make = Some(make);
        loop {
            match self.state.compare_exchange(EMPTY, BUSY, Ordering::Acquire, Ordering::Acquire) {
                Ok(_) => {
                    unsafe { (*self.value.get()).write(make.take().unwrap()()) };
                    self.state.store(FULL, Ordering::Release);
                }
                Err(FULL) => return unsafe { (*self.value.get()).assume_init_ref() },
                Err(_) => core::hint::spin_loop(),
            }
        }
    }
}

impl<T> Default for OnceLock<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Drop for OnceLock<T> {
    fn drop(&mut self) {
        if *self.state.get_mut() == FULL {
            unsafe { self.value.get_mut().assume_init_drop() };
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::{Float, OnceLock};

    /// The methods give `std`'s results: bit for bit where IEEE 754 says what they are.
    #[test]
    fn the_floats_are_stds() {
        let mut x = 0x1234_5678u32;
        for _ in 0..20_000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let a = (x >> 8) as f32 / 4096.0 - 2000.0;
            let b = ((x & 0xFFFF) as f32 - 30000.0) / 97.0;
            assert_eq!(Float::floor(a).to_bits(), f32::floor(a).to_bits());
            assert_eq!(Float::ceil(a).to_bits(), f32::ceil(a).to_bits());
            assert_eq!(Float::round(a).to_bits(), f32::round(a).to_bits());
            assert_eq!(Float::trunc(a).to_bits(), f32::trunc(a).to_bits());
            assert_eq!(Float::fract(a).to_bits(), f32::fract(a).to_bits());
            assert_eq!(Float::sqrt(a.abs()).to_bits(), f32::sqrt(a.abs()).to_bits());
            assert_eq!(Float::rem_euclid(a, b).to_bits(), f32::rem_euclid(a, b).to_bits(), "{a} {b}");
            assert_eq!(Float::div_euclid(a, b).to_bits(), f32::div_euclid(a, b).to_bits(), "{a} {b}");
            // Compare the exact multiplication sequence. An unoptimised
            // Windows build calls a runtime powi that can round differently.
            let square = b * b;
            assert_eq!(Float::powi(b, 2).to_bits(), square.to_bits());
            assert_eq!(Float::powi(b, 3).to_bits(), (b * square).to_bits());
            assert_eq!(Float::powi(b, 4).to_bits(), (square * square).to_bits());
            let d = a as f64 * 1.000_000_1;
            assert_eq!(Float::floor(d).to_bits(), f64::floor(d).to_bits());
            assert_eq!(Float::round(d).to_bits(), f64::round(d).to_bits());
            assert_eq!(Float::sqrt(d.abs()).to_bits(), f64::sqrt(d.abs()).to_bits());
        }
    }

    #[test]
    fn once() {
        let c = OnceLock::new();
        assert!(c.get().is_none());
        assert_eq!(*c.get_or_init(|| 7), 7);
        assert_eq!(*c.get_or_init(|| 8), 7);
        assert_eq!(c.set(9), Err(9));
    }
}
