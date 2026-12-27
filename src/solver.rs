//! Run the same Rapier solver synchronously inside its owning rank.
//! Two local slices take the place of addresses in another process.
use std::{cell::RefCell, sync::Arc};
pub use sues_rapier::abi::*;
use sues_rapier::{Dimension, Engine, Host, Memory};

struct Clock;
impl Host for Clock {
    fn clock(&self) -> u64 {
        crate::time_us()
    }
    fn process(&self, _: usize, _: u64, _: u64, _: u64, _: &mut Contact) -> bool {
        false
    }
}

#[derive(Default)]
struct Slices<'a> {
    input: [&'a [u8]; 2],
    output: RefCell<[&'a mut [u8]; 2]>,
}
impl Memory for Slices<'_> {
    fn owner(&self) -> usize {
        1
    }
    fn read(&self, index: u64, bytes: usize) -> Option<Vec<u8>> {
        Some(self.input.get(index as usize)?.get(..bytes)?.to_vec())
    }
    fn write(&self, index: u64, data: &[u8]) -> bool {
        let mut slices = self.output.borrow_mut();
        let Some(dest) = slices
            .get_mut(index as usize)
            .and_then(|s| s.get_mut(..data.len()))
        else {
            return false;
        };
        dest.copy_from_slice(data);
        true
    }
}
fn dim<const D: u32>() -> Dimension {
    if D == 2 {
        Dimension::Two
    } else {
        Dimension::Three
    }
}

pub struct World<const D: u32>(Arc<Engine>, u64);
pub struct Ticket<const D: u32>(Arc<Engine>, u64);

impl<const D: u32> World<D> {
    pub fn new() -> Result<Self, u32> {
        let e = Arc::new(Engine::new(Arc::new(Clock), true));
        let id = e.call(dim::<D>(), &Slices::default(), call::NEW, &[])?;
        Ok(Self(e, id as u64))
    }
    pub fn submit(&self, c: &[Command], data: &[f32], steps: u32) -> Result<Ticket<D>, u32> {
        let input = [bytemuck::cast_slice(c), bytemuck::cast_slice(data)];
        let id = self.0.call(
            dim::<D>(),
            &Slices {
                input,
                ..Default::default()
            },
            call::SUBMIT,
            &[
                self.1,
                0,
                c.len() as u64,
                1,
                data.len() as u64,
                steps as u64,
            ],
        )?;
        Ok(Ticket(self.0.clone(), id as u64))
    }
    pub fn read(&self, b: &mut [BodyState]) -> Result<(Frame, usize), u32> {
        let mut frame = Frame::default();
        let n = b.len() as u64;
        let output = RefCell::new([
            bytemuck::bytes_of_mut(&mut frame),
            bytemuck::cast_slice_mut(b),
        ]);
        let count = self.0.call(
            dim::<D>(),
            &Slices {
                output,
                ..Default::default()
            },
            call::READ,
            &[self.1, 0, 1, n],
        )?;
        Ok((frame, count as usize))
    }
    pub fn events(&self, out: &mut [Event]) -> Result<usize, u32> {
        output::<D, _>(&self.0, call::EVENTS, self.1, out)
    }
}
fn output<const D: u32, T: bytemuck::Pod>(
    e: &Engine,
    call: u32,
    id: u64,
    out: &mut [T],
) -> Result<usize, u32> {
    let n = out.len() as u64;
    let output = RefCell::new([bytemuck::cast_slice_mut(out), &mut []]);
    e.call(
        dim::<D>(),
        &Slices {
            output,
            ..Default::default()
        },
        call,
        &[id, 0, n],
    )
    .map(|k| k as usize)
}
impl<const D: u32> Ticket<D> {
    pub fn wait(&self) -> Result<(), u32> {
        loop {
            self.0.advance();
            match self
                .0
                .call(dim::<D>(), &Slices::default(), call::POLL, &[self.1])?
            {
                status::OK => return Ok(()),
                status::PENDING => (),
                e => return Err(e),
            }
        }
    }
    pub fn results(&self, out: &mut [ResultRecord]) -> Result<usize, u32> {
        output::<D, _>(&self.0, call::RESULTS, self.1, out)
    }
}
impl<const D: u32> Drop for Ticket<D> {
    fn drop(&mut self) {
        self.0
            .call(dim::<D>(), &Slices::default(), call::RELEASE, &[self.1])
            .unwrap();
    }
}
