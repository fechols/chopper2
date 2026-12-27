//! Work spread over the cores (the start-up's: heights, sun, terrain): rayon's where there is `std`,
//! the platform's own CPUs where there is not (`chopper_nostd::for_each`). The results are the same
//! however the work is shared out.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// A buffer that many jobs write, each its own part of.
pub struct Shared<T>(*mut T);

unsafe impl<T: Send> Send for Shared<T> {}
unsafe impl<T: Send> Sync for Shared<T> {}

impl<T> Shared<T> {
    pub fn new(of: &mut [T]) -> Self {
        Shared(of.as_mut_ptr())
    }

    /// The `len` items from `first`.
    ///
    /// # Safety
    /// Within the buffer, which outlives the slice, and no other job reads or writes them.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn part(&self, first: usize, len: usize) -> &mut [T] {
        unsafe { core::slice::from_raw_parts_mut(self.0.add(first), len) }
    }
}

/// `f(k)` for every `k` below `n`, in order in the result.
#[cfg(feature = "std")]
pub fn map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    use rayon::prelude::*;
    (0..n).into_par_iter().map(f).collect()
}

/// `f(k)` for every `k` below `n`, in order in the result.
#[cfg(not(feature = "std"))]
pub fn map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(n);
    let to = Shared(out.as_mut_ptr());
    // Blocks small enough that the CPUs finish together, large enough that sharing them out costs nothing.
    let block = n.div_ceil(256).max(1);
    chopper_nostd::for_each(n.div_ceil(block), &|b| {
        for k in b * block..((b + 1) * block).min(n) {
            unsafe { to.part(k, 1).as_mut_ptr().write(f(k)) };
        }
    });
    unsafe { out.set_len(n) };
    out
}
