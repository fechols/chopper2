//! Read just the immutable parts of the opening island. Zeus decompresses
//! each block natively. No copy of the compressed world enters WASM memory.
use crate::world_file::{FILE, GRID, Index, Section};
use alloc::{vec, vec::Vec};
use chopper::warsim::nav::{MOVES, NAV, Nav};
use chopper_world::{
    Heightfield, Island, Look, Terrain, World, heightfield,
    island::{Class, MAP, Mountain, Pad, TEXEL_M},
    layout::{Layout, Road, Slot},
    models,
    par::Shared,
};
use chopper2_game::Prepared;
use core::{
    fmt::Write,
    sync::atomic::{AtomicBool, Ordering},
};

unsafe extern "C" {
    fn file_open(name: *const u8, len: u32) -> i32;
    fn file_stat(file: u32, to: *mut u64) -> i32;
    fn file_read(file: u32, offset: u64, to: *mut u8, len: u32) -> i32;
    fn zstd_decompress_file(file: u32, offset: u64, len: u32, to: *mut u8, room: u32) -> i32;
}

struct Reader {
    file: u32,
    block_bytes: usize,
}

impl Reader {
    fn open(index: &Index) -> Self {
        // SAFETY: FILE is static and the Zeus file stat is 24 bytes.
        let file = unsafe { file_open(FILE.as_ptr(), FILE.len() as u32) };
        assert!(file >= 0, "missing {FILE}");
        let file = file as u32;
        let mut stat = [0u64; 3];
        assert_eq!(unsafe { file_stat(file, stat.as_mut_ptr()) }, 0);
        assert_eq!(stat[1], u64::from(index.stored), "wrong size for {FILE}");
        Self { file, block_bytes: index.block_bytes }
    }

    fn read<T: bytemuck::Pod + Default>(&self, section: &Section) -> Vec<T> {
        let mut result = vec![T::default(); section.bytes / size_of::<T>()];
        let bytes = bytemuck::cast_slice_mut::<_, u8>(&mut result);
        assert_eq!(bytes.len(), section.bytes);
        assert_eq!(section.blocks.len(), bytes.len().div_ceil(self.block_bytes));
        let dst = Shared::new(bytes);
        let failed = AtomicBool::new(false);
        chopper_nostd::for_each(section.blocks.len(), &|i| {
            let block = &section.blocks[i];
            let begin = i * self.block_bytes;
            let room = (section.bytes - begin).min(self.block_bytes);
            // SAFETY: the count above partitions the vector into disjoint
            // in-bounds blocks. All workers finish before it is used again.
            let to = unsafe { dst.part(begin, room) };
            let at = u64::from(block.offset);
            let mut checksum = [0; 4];
            // The native decoder verifies the Zstd checksum. Also compare
            // its trailer with this build's index to detect a stale asset.
            let ok = unsafe {
                zstd_decompress_file(self.file, at, block.len, to.as_mut_ptr(), room as u32) == room as i32
                    && file_read(self.file, at + u64::from(block.len) - 4, checksum.as_mut_ptr(), 4) == 4
                    && checksum == block.checksum
            };
            if !ok {
                failed.store(true, Ordering::Relaxed);
            }
        });
        assert!(!failed.load(Ordering::Relaxed), "damaged or stale {FILE}");
        result
    }

    fn classes(&self, section: &Section, cells: usize) -> Vec<Class> {
        assert_eq!(section.bytes, cells * cells);
        self.read::<u8>(section).into_iter().map(|c| Class::ALL[c as usize]).collect()
    }
}

pub fn load(clock: &dyn Fn() -> u64, out: &mut dyn Write) -> (World, Option<Prepared>) {
    let mut t = clock();
    let mut step = |label: &str| {
        let now = clock();
        let _ = writeln!(out, "start-up: {label} {} ms", (now - t) / 1000);
        crate::loaded(label);
        t = now;
    };
    let index: Index = postcard::from_bytes(include_bytes!(concat!(env!("OUT_DIR"), "/world.idx"))).unwrap();
    let reader = Reader::open(&index);
    let layout = Layout {
        slots: index.slots.into_iter().map(|(u, v, half, coastal)| Slot { u, v, half, coastal }).collect(),
        roads: index.roads.into_iter().map(|(a, b, path)| Road { a, b, path }).collect(),
    };
    let island = Island {
        elevation: reader.read(&index.elevation),
        class: reader.classes(&index.classes, MAP),
        pads: layout.slots.iter().map(|s| Pad { u: s.u, v: s.v, half: s.half }).collect(),
        mountains: index
            .mountains
            .into_iter()
            .map(|(u, v, radius, height, seed)| Mountain { u, v, radius, height, seed })
            .collect(),
        layout: Some(layout),
    };
    assert_eq!(island.elevation.len(), MAP * MAP);
    step("island");
    let mut heightfield = Heightfield {
        cell_m: TEXEL_M,
        cells: MAP,
        grid: GRID,
        height: reader.read(&index.heights),
        class: island.class.clone(),
        sun: vec![1.; GRID * GRID],
        max_height: index.max_height,
        detail: true,
    };
    assert_eq!(heightfield.height.len(), GRID * GRID);
    let n = heightfield::GRID;
    let draws = crate::cpu_id() == 1 || crate::cpu_count() == 1;
    let flight = crate::cpu_id() == 0;
    let war_field = Heightfield {
        cell_m: heightfield::CELL_M,
        cells: heightfield::CELLS,
        grid: n,
        height: if flight {
            chopper_world::par::map(n * n, |k| heightfield.height[2 * ((k / n) * GRID + k % n)])
        } else {
            Vec::new()
        },
        class: if flight { reader.classes(&index.coarse_classes, heightfield::CELLS) } else { Vec::new() },
        sun: Vec::new(),
        max_height: index.coarse_max,
        detail: false,
    };
    step("heights");
    let look = Look::default();
    if draws {
        crate::light_island(&mut heightfield, look.sun);
    }
    step("sun");
    let colours = if draws { reader.read(&index.colours) } else { Vec::new() };
    let bounds = if draws { reader.read(&index.bounds) } else { Vec::new() };
    step("terrain colours and bounds");
    let prepared = if flight {
        let ground = reader.read(&index.ground);
        step("flight ground");
        let routes = reader.read::<u8>(&index.routes);
        let mut chunks = routes.chunks_exact(NAV * NAV);
        assert!(chunks.remainder().is_empty());
        assert_eq!(index.has_field.len(), MOVES * index.sites.len());
        let mut next = || chunks.next().unwrap().to_vec();
        let nav = Nav {
            cell: index.cell,
            cost: core::array::from_fn(|_| next()),
            field: index.has_field.into_iter().map(|yes| if yes { next() } else { Vec::new() }).collect(),
            sites: index.sites,
            docks: index.docks,
            gates: index.gates,
            travel: index.travel,
        };
        assert!(chunks.next().is_none());
        drop(routes);
        step("navigation");
        let reu = reader.read(&index.reu);
        Some(Prepared { ground, reu, nav })
    } else {
        None
    };
    let models = models::Models::build();
    let scenery =
        if draws { models::place_scenery(&island, |x, z| heightfield.surface(x, z)) } else { Default::default() };
    step("models and scenery");
    step("simulation image");
    let terrain =
        if draws { Terrain::from_baked(&heightfield, look, colours, &bounds) } else { Terrain::simulation(look) };
    step("terrain geometry");
    let world = World { island, heightfield, war_field, terrain, models, scenery };

    (world, prepared)
}

pub fn district() -> (Heightfield, Layout) {
    let index: Index = postcard::from_bytes(include_bytes!(concat!(env!("OUT_DIR"), "/world.idx"))).unwrap();
    let reader = Reader::open(&index);
    let layout = Layout {
        slots: index.slots.into_iter().map(|(u, v, half, coastal)| Slot { u, v, half, coastal }).collect(),
        roads: index.roads.into_iter().map(|(a, b, path)| Road { a, b, path }).collect(),
    };
    (
        Heightfield {
            cell_m: TEXEL_M,
            cells: MAP,
            grid: GRID,
            height: reader.read(&index.heights),
            class: reader.classes(&index.classes, MAP),
            sun: Vec::new(),
            max_height: index.max_height,
            detail: true,
        },
        layout,
    )
}
