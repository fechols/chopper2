//! One owned, reusable allocation per endpoint. A posted buffer is inaccessible
//! until completion, including during flight reset or a slow GPU frame.
use alloc::vec::Vec;
use serde::{Serialize, de::DeserializeOwned};
unsafe extern "C" {
    fn msg_send(cpu: u32, port: u32, p: *const u8, n: u32) -> i32;
    fn msg_offer(cpu: u32, port: u32, p: *const u8, n: u32) -> i32;
    fn msg_receive(cpu: u32, port: u32, p: *mut u8, n: u32) -> i32;
    fn msg_complete(request: i32, wait: i32) -> i32;
    fn msg_cancel(request: i32) -> i32;
}

// Each rank has a private module. These counters are local to that rank.
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
static BYTES: AtomicU64 = AtomicU64::new(0);
pub fn tx_bytes() -> u64 {
    BYTES.swap(0, Relaxed)
}
pub const FRAME: u32 = 1;
pub const MIX: u32 = 2;
pub const DISPLAY: u32 = 3;
pub const WEATHER: u32 = 4;
pub const DISTRICT: u32 = 5;
pub const REPORT: u32 = 6;
pub const TASK: u32 = 7;
pub const RESULTS: u32 = 8;
pub const READY: u32 = 9;
pub const METER: u32 = 10;
pub const ROAD_SCENE: u32 = 11;
pub const ROAD_FRAME: u32 = 12;
pub const VIEW: usize = 1024 * 1024;
pub const LOCAL: usize = 128 * 1024;

struct Buffer {
    bytes: Vec<u8>,
    peer: u32,
    port: u32,
    request: i32,
}
impl Buffer {
    fn new(peer: u32, port: u32, limit: usize) -> Self {
        Self { bytes: alloc::vec![0;limit], peer, port, request: 0 }
    }
    fn complete(&mut self, wait: bool) -> Option<usize> {
        if self.request == 0 {
            return Some(0);
        }
        // SAFETY: The live request owns the data until the host acknowledges it.
        let rc = unsafe { msg_complete(self.request, wait as i32) };
        if rc == -1 && !wait {
            return None;
        }
        self.request = 0;
        assert!(rc >= 0, "CPU {} port {} completion {}", self.peer, self.port, rc);
        Some(rc as usize)
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        if self.request > 0 {
            unsafe {
                msg_cancel(self.request);
            }
        }
    }
}

pub struct Tx(Buffer);
impl Tx {
    pub fn new(peer: u32, port: u32, limit: usize) -> Self {
        Self(Buffer::new(peer, port, limit))
    }
    pub fn ready(&mut self) -> bool {
        self.0.complete(false).is_some()
    }
    pub fn join(&mut self) {
        self.0.complete(true);
    }
    /// Only replaceable visual and meter snapshots may be skipped.
    pub fn offer(&mut self, value: &impl Serialize) -> bool {
        if !self.ready() {
            return false;
        }
        let b = &mut self.0;
        let slice = postcard::to_slice(value, &mut b.bytes).expect("snapshot exceeds port budget");
        b.request = unsafe { msg_offer(b.peer, b.port, slice.as_ptr(), slice.len() as u32) };
        if b.request == -1 || b.request == -5 {
            b.request = 0;
            return false;
        }
        if option_env!("CHOPPER_PROFILE").is_some() {
            BYTES.fetch_add(slice.len() as u64, Relaxed);
        }
        assert!(b.request > 0, "post port {} error {}", b.port, b.request);
        true
    }
    pub fn send(&mut self, value: &impl Serialize) {
        self.join();
        let b = &mut self.0;
        let slice = postcard::to_slice(value, &mut b.bytes).expect("message exceeds port budget");
        let rc = unsafe { msg_send(b.peer, b.port, slice.as_ptr(), slice.len() as u32) };
        if option_env!("CHOPPER_PROFILE").is_some() {
            BYTES.fetch_add(slice.len() as u64, Relaxed);
        }
        assert_eq!(rc, 0, "send port {}", b.port);
    }
}
pub struct Rx(Buffer);
impl Rx {
    pub fn new(peer: u32, port: u32, limit: usize) -> Self {
        let mut rx = Self(Buffer::new(peer, port, limit));
        rx.post();
        rx
    }
    fn post(&mut self) {
        let b = &mut self.0;
        b.request = unsafe { msg_receive(b.peer, b.port, b.bytes.as_mut_ptr(), b.bytes.len() as u32) };
        assert!(b.request > 0, "receive port {} error {}", b.port, b.request);
    }
    fn read<T: DeserializeOwned>(&mut self, wait: bool) -> Option<T> {
        let n = self.0.complete(wait)?;
        let parsed = postcard::from_bytes(&self.0.bytes[..n]).expect("invalid Turbo message");
        self.post();
        Some(parsed)
    }
    // Setup and shutdown acknowledgments are one-shot. Reposting the
    // receive could race the peer closing its end of the channel.
    pub fn acknowledge(peer: u32) {
        let mut rx = Self::new(peer, READY, 8);
        let n = rx.0.complete(true).unwrap();
        assert_eq!(postcard::from_bytes::<bool>(&rx.0.bytes[..n]), Ok(true));
    }
    pub fn poll<T: DeserializeOwned>(&mut self) -> Option<T> {
        self.read(false)
    }
    pub fn wait<T: DeserializeOwned>(&mut self) -> T {
        self.read(true).unwrap()
    }
}
