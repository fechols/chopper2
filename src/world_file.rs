//! The small index belongs to the executable. Only the checksummed Zstd
//! frames are cartridge files. Their bytes never determine allocation sizes,
//! worker ranges or the shape of the map.
use alloc::vec::Vec;
use chopper::warsim::nav::MOVES;
use serde::{Deserialize, Serialize};

pub const FILE: &str = "island-v1.zst";
pub const GRID: usize = chopper_world::island::MAP + 1;

#[derive(Serialize, Deserialize)]
pub struct Block {
    pub offset: u32,
    pub len: u32,
    pub checksum: [u8; 4],
}

#[derive(Serialize, Deserialize)]
pub struct Section {
    pub bytes: usize,
    pub blocks: Vec<Block>,
}

type Point = (f32, f32);

#[derive(Serialize, Deserialize)]
pub struct Index {
    pub block_bytes: usize,
    pub stored: u32,
    pub elevation: Section,
    pub classes: Section,
    pub heights: Section,
    pub coarse_classes: Section,
    pub colours: Section,
    pub bounds: Section,
    pub ground: Section,
    pub routes: Section,
    pub reu: Section,
    pub max_height: f32,
    pub coarse_max: f32,
    pub mountains: Vec<(f32, f32, f32, f32, u32)>,
    pub slots: Vec<(usize, usize, usize, bool)>,
    pub roads: Vec<(usize, usize, Vec<Point>)>,
    pub cell: f32,
    pub sites: Vec<Point>,
    pub docks: Vec<Option<Point>>,
    pub gates: Vec<Option<Point>>,
    pub travel: [Vec<u32>; MOVES],
    pub has_field: Vec<bool>,
}
