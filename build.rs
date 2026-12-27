//! Bake the fixed map with the cartridge's own no_std math and game logic.
extern crate alloc;
#[path = "src/world_file.rs"]
mod world_file;

fn main() {
    println!("cargo:rerun-if-changed={}", file!());
    // Check the actual phrases the radio can request, including all site names,
    // separately from the packer's check of the files on disk.
    println!("cargo:rerun-if-changed=assets/voice/index.txt");
    let mut expected: Vec<_> = chopper::speech::all().into_iter()
        .map(|(tone, part)| chopper::speech::file(tone, &part)).collect();
    expected.sort();
    let index = std::fs::read_to_string("assets/voice/index.txt").unwrap();
    let mut clips: Vec<_> = index.lines().filter(|line| line.starts_with("voice/"))
        .map(|line| line.split('\t').next().unwrap()).collect();
    clips.sort();
    assert_eq!(expected, clips, "speech index does not match the radio vocabulary");
    bake();
}

fn bake() {
    use chopper::warsim::{Map, nav::NAV};
    use chopper_world::{Heightfield, Look, Terrain, heightfield, island};
    use chopper2_game::{GROUND_Q, war};
    use std::{env, fs, path::PathBuf};
    use world_file::{Block, FILE, GRID, Index, Section};

    assert!(cfg!(target_endian = "little"), "the world file uses little-endian samples");
    let index_source = std::path::Path::new(file!()).with_file_name("src").join("world_file.rs");
    println!("cargo:rerun-if-changed={}", index_source.display());
    for name in ["CHOPPER_WORLD_DIR", "CHOPPER_BLOCK_KB", "CHOPPER_LEVEL"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let dir = match env::var_os("CHOPPER_WORLD_DIR") {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            // Make updates this input when its copy of the world is missing.
            println!("cargo:rerun-if-changed={}", dir.with_extension("stamp").display());
            dir
        }
        None => out.clone(),
    };
    let file = dir.join(FILE);
    // Of the tested settings, level 12 with 2 MiB frames gave the
    // shortest cold load on the Pi 5's SD card.
    let block_kb: usize = env::var("CHOPPER_BLOCK_KB").map_or(2048, |v| v.parse().unwrap());
    assert!((64..=16384).contains(&block_kb));
    let block_bytes = block_kb * 1024;
    let level = env::var("CHOPPER_LEVEL").map_or(12, |v| v.parse().unwrap());
    let mut z = zstd::bulk::Compressor::new(level).unwrap();
    z.set_parameter(zstd::zstd_safe::CParameter::ChecksumFlag(true)).unwrap();
    let mut data = Vec::new();
    let mut pack = |bytes: &[u8]| {
        let mut blocks = Vec::new();
        for chunk in bytes.chunks(block_bytes) {
            let frame = z.compress(chunk).unwrap();
            blocks.push(Block {
                offset: u32::try_from(data.len()).unwrap(),
                len: u32::try_from(frame.len()).unwrap(),
                checksum: frame[frame.len() - 4..].try_into().unwrap(),
            });
            data.extend_from_slice(&frame);
        }
        Section { bytes: bytes.len(), blocks }
    };

    let island = island::generate_war(island::WAR_SEED);
    let mut fine = Heightfield::build_fine(&island);
    let coarse = Heightfield::build(&island);
    assert!(fine.detail && fine.grid == GRID && fine.class == island.class);
    // The war uses every other point of the fine grid. Fail the bake if
    // the two generators ever diverge, including in the sign of zero.
    for (k, h) in coarse.height.iter().enumerate() {
        let i = k % heightfield::GRID;
        let j = k / heightfield::GRID;
        assert_eq!(h.to_bits(), fine.height[2 * (j * GRID + i)].to_bits());
    }
    let look = Look::default();
    let shadows = fine.shadow_mask(look.sun);
    fine.apply_shadow_mask(&shadows);
    let terrain = Terrain::build(&fine, look);
    assert!(terrain.col.iter().zip(&terrain.class).all(|(c, k)| c[3] == *k));
    let nav = Map::new(war::terrain(&coarse), war::layout(&island)).nav;
    let mut routes = Vec::new();
    for field in nav.cost.iter().chain(&nav.field) {
        assert!(field.is_empty() || field.len() == NAV * NAV);
        routes.extend_from_slice(field);
    }
    let classes = |field: &Heightfield| field.class.iter().map(|&c| c as u8).collect::<Vec<_>>();
    let bounds: Vec<_> = terrain.nodes.iter().map(|n| [n.min_y, n.max_y, u8::from(n.sea) as f32]).collect();
    let reu = chopper::port::image(&chopper2_game::c64_world(&island));
    let layout = island.layout.unwrap();
    assert!(island.pads.iter().map(|p| (p.u, p.v, p.half)).eq(layout.slots.iter().map(|s| (s.u, s.v, s.half))));
    assert!(nav.cost.iter().all(|c| c.len() == NAV * NAV));
    let index = Index {
        block_bytes,
        elevation: pack(bytemuck::cast_slice(&island.elevation)),
        classes: pack(&classes(&fine)),
        heights: pack(bytemuck::cast_slice(&fine.height)),
        coarse_classes: pack(&classes(&coarse)),
        colours: pack(bytemuck::cast_slice(&terrain.col)),
        bounds: pack(bytemuck::cast_slice(&bounds)),
        ground: pack(bytemuck::cast_slice(&fine.detail_grid(GROUND_Q))),
        routes: pack(&routes),
        reu: pack(&reu),
        stored: u32::try_from(data.len()).unwrap(),
        max_height: fine.max_height,
        coarse_max: coarse.max_height,
        mountains: island.mountains.iter().map(|m| (m.u, m.v, m.radius, m.height, m.seed)).collect(),
        slots: layout.slots.iter().map(|s| (s.u, s.v, s.half, s.coastal)).collect(),
        roads: layout.roads.into_iter().map(|r| (r.a, r.b, r.path)).collect(),
        cell: nav.cell,
        sites: nav.sites,
        docks: nav.docks,
        gates: nav.gates,
        travel: nav.travel,
        has_field: nav.field.iter().map(|f| !f.is_empty()).collect(),
    };
    fs::create_dir_all(&dir).unwrap();
    fs::write(out.join("shadows.bin"), shadows).unwrap();
    fs::write(out.join("world.idx"), postcard::to_allocvec(&index).unwrap()).unwrap();
    fs::write(&file, data).unwrap();
}
