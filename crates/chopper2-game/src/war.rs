//! The war on the port's island: its ground and layout from the world's.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use alloc::sync::Arc;

use chopper::warsim::terrain::Terrain;
use chopper::warsim::entity::ALLIED;
use chopper::warsim::{Event, Layout, Map, Road, Setup, Slot, War};
use chopper_world::Heightfield;
use chopper_world::heightfield::{CELL_M, GRID};
use chopper_world::island::{Island, TEXEL_M};

pub const GAME_SCALE: u32 = 2;

pub fn parse_scale(value: &str) -> Result<u32, String> {
    match value {
        "1" => Ok(1),
        "2" => Ok(2),
        _ => Err("--war-scale takes 1 or 2".into()),
    }
}

/// The war's layout (slots and roads) from the island's.
pub fn layout(island: &Island) -> Layout {
    let Some(l) = &island.layout else { return Layout::default() };
    Layout {
        slots: l.slots.iter().map(|s| Slot { u: s.u as f32, v: s.v as f32, half: s.half as f32, coastal: s.coastal }).collect(),
        roads: l.roads.iter().map(|r| Road { a: r.a, b: r.b, path: r.path.clone() }).collect(),
    }
}

/// The war's ground from the heightfield.
pub fn terrain(hf: &Heightfield) -> Terrain {
    let classes: Vec<u8> = hf.class.iter().map(|&c| c as u8).collect();
    Terrain::new(&hf.height, GRID, CELL_M, TEXEL_M, &classes)
}

/// A war on `world`'s island, from `seed`.
pub fn start(world: &chopper_world::World, seed: u32) -> War {
    start_with_nav(world, seed, GAME_SCALE, None)
}

pub(crate) fn start_with_nav(world: &chopper_world::World, seed: u32, scale: u32, nav: Option<chopper::warsim::nav::Nav>) -> War {
    let terrain = terrain(&world.war_field);
    let layout = layout(&world.island);
    let map = match nav {
        Some(nav) => Map { terrain, nav, layout },
        None => Map::new(terrain, layout),
    };
    War::scaled(Arc::new(map), Setup { seed, swap: false }, scale)
}

// ---- The war as the game draws it ----

/// How far from the helicopter the war's units are drawn, texels (4 km).
const DRAWN: f32 = 500.0;

/// Of the game's own objects (`port::Game::objects`: the nearest listed, then the projectiles), those
/// not drawn from the war here: the carrier group, the deck, the player's tracers and missiles.
pub fn keeps(o: &chopper::port::Object) -> bool {
    use chopper::actors::{DECK, kind};
    let n = kind::COUNT;
    let k = if o.mesh < 2 * n { o.mesh / 2 } else if o.mesh < 3 * n { o.mesh - 2 * n } else { return o.mesh == DECK };
    matches!(k, kind::CARRIER | kind::DESTROYER | kind::TRACER | kind::MISSILE)
}

/// The most of the war's units drawn (the nearest): the dynamic objects' share of the front end's
/// triangles (docs/budget.md) is a few thousand, and a unit is 50 to 120 of them.
const DRAWN_MOST: usize = 40;

/// The new war's units, wrecks and site flags within `DRAWN` of (u, v), as objects to draw: the nearest
/// `DRAWN_MOST` units and wrecks, and every flag in range. They stand on `surface` (texels at a place
/// in texels): the ground that is drawn, which is finer than the war's own.
pub fn objects(war: &War, (u, v): (f32, f32), surface: &dyn Fn(f32, f32) -> f32, out: &mut Vec<chopper::port::Object>) {
    use chopper::actors::{FLAG, SQUAD, mesh_of, wreck_of};
    let mut near: Vec<(f32, chopper::port::Object)> = Vec::new();
    for e in &war.ents {
        if e.mounted() || (!e.alive && war.now.wrapping_sub(e.died) >= chopper::warsim::entity::WRECK_TICKS) {
            continue;
        }
        let d2 = (e.u - u).powi(2) + (e.v - v).powi(2);
        if d2 > DRAWN * DRAWN {
            continue;
        }
        let mesh = match (e.kind.stats().mesh, e.alive) {
            (Some(m), true) => mesh_of(m, e.side),
            (Some(m), false) => wreck_of(m),
            // A squad wiped out leaves nothing to draw.
            (None, true) => SQUAD + e.side,
            (None, false) => continue,
        };
        near.push((d2, chopper::port::Object { mesh, yaw: e.yaw, u: e.u, v: e.v, h: surface(e.u, e.v) + if e.alive { e.kind.altitude() } else { 0.0 } }));
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.extend(near.into_iter().take(DRAWN_MOST * war.scale as usize).map(|n| n.1));
    for s in &war.sites {
        if (s.u - u).powi(2) + (s.v - v).powi(2) <= DRAWN * DRAWN {
            let mesh = FLAG + s.owner.unwrap_or(2);
            out.push(chopper::port::Object { mesh, yaw: 0.6, u: s.u + 3.0, v: s.v - 3.0, h: surface(s.u + 3.0, s.v - 3.0) });
        }
    }
}

/// What a unit moves on, if it is one that is out and moving about.
pub fn tread(e: &chopper::warsim::entity::Entity) -> Option<chopper2_render::Tread> {
    use chopper::warsim::kinds::Kind;
    use chopper::warsim::nav::Move;
    use chopper2_render::Tread;
    if e.kind.flies() { return None; }
    let moves = e.kind.stats().moves?;
    (e.alive && !e.mounted()).then_some(match (e.kind, moves) {
        (Kind::Freighter, _) => Tread::Ship,
        (_, Move::Boat) => Tread::Boat,
        (Kind::Infantry, _) => Tread::Boots,
        (_, Move::Wheeled) => Tread::Wheels,
        _ => Tread::Tracks,
    })
}

/// The war's units within `DRAWN` of (u, v) that leave marks as they move (ruts in snow and mud, wakes),
/// standing on the drawn ground `hf`; `ruts` is where each model kind's wheels or tracks run
/// (`trails::ruts_of`).
pub fn movers(war: &War, (u, v): (f32, f32), hf: &chopper_world::heightfield::Heightfield, ruts: &[Option<[f32; 2]>], out: &mut Vec<chopper2_render::Mover>) {
    const M: f32 = chopper_world::island::TEXEL_M;
    for (k, e) in war.ents.iter().enumerate() {
        let Some(tread) = tread(e) else { continue };
        if (e.u - u).powi(2) + (e.v - v).powi(2) > DRAWN * DRAWN {
            continue;
        }
        let (x, z) = (e.u * M, e.v * M);
        out.push(chopper2_render::Mover { id: (k as u32) << 8 | e.generation as u32, pos: chopper_world::math::Vec3::new(x, hf.surface(x, z), z), tread, ruts: e.kind.stats().mesh.and_then(|m| ruts.get(m as usize).copied().flatten()) });
    }
}

// ---- The HUD's text (W3) ----

/// The radio's brief as the HUD draws it: the score and the helicopter's state top left (clear of the
/// windscreen's post), the ticker top centre, the war's end in the middle, the waypoint.
pub fn overlay(b: &chopper::radio::Brief, p: &chopper::port::Player, lang: chopper2_render::text::Lang) -> chopper2_render::hud::Overlay {
    use chopper2_render::text::Key as K;
    use chopper::radio::Tone;
    use chopper2_render::hud::{AMBER, Align, CYAN, GREEN, Overlay, RED, Text, Waypoint};
    let mut texts = Vec::new();
    let text = |text: String, x: f32, y: f32, align: Align, colour: [u8; 4]| Text { text, x, y, align, colour };
    if let Some((m, _)) = &b.ticker {
        let colour = match m.tone {
            Tone::Good => GREEN,
            Tone::Bad => RED,
            Tone::News => CYAN,
        };
        texts.push(text(m.caption.as_ref().map_or_else(|| m.text.clone(), |p| p.show(lang)), 0.5, 0.04, Align::Centre, colour));
    }
    if let Some((won, ago)) = b.over {
        let (line, colour) = if won { (lang.get(K::Secured), GREEN) } else { (lang.get(K::Lost), RED) };
        texts.push(text(line.into(), 0.5, 0.32, Align::Centre, colour));
        let left = 30u32.saturating_sub(ago / 60);
        texts.push(text(lang.fmt(K::NewWar, &[&left.to_string()]), 0.5, 0.365, Align::Centre, colour));
        if let Some(d) = &b.debrief {
            texts.push(text(d.clone(), 0.5, 0.41, Align::Centre, CYAN));
        }
    }
    // The mission, pinned under the ticker: an offer with its keys and the seconds it stands, or the
    // objective in hand.
    if let Some(m) = &b.mission {
        match m.offer {
            Some(left) => texts.push(text(lang.fmt(K::Offer, &[&m.text, &left.to_string()]), 0.5, 0.085, Align::Centre, AMBER)),
            None => texts.push(text(m.text.clone(), 0.5, 0.085, Align::Centre, CYAN)),
        }
    }
    // The helicopter's own state in a column under them, on the left (the top two lines are the radio's
    // and the mission's, which run long).
    texts.push(text(lang.fmt(K::Score, &[&format!("{:06}", b.score)]), 0.13, 0.15, Align::Left, GREEN));
    let hurt = p.damage >= chopper::combat::HURT;
    texts.push(text(lang.fmt(K::Damage, &[&p.missiles.to_string(), &p.damage.to_string()]), 0.13, 0.19, Align::Left, if hurt || p.missiles == 0 { AMBER } else { GREEN }));
    if let Some(cargo) = &b.cargo {
        texts.push(text(cargo.clone(), 0.13, 0.23, Align::Left, AMBER));
    }
    let waypoint = b.waypoint.as_ref().map(|(u, v, h, label)| Waypoint {
        pos: chopper_world::math::Vec3::new(u * TEXEL_M, h * TEXEL_M, v * TEXEL_M),
        label: label.clone(),
        colour: if b.rearming { AMBER } else { CYAN },
    });
    Overlay { texts, waypoint, lang: lang.index(), ..Default::default() }
}

/// Says what matters of the war's events (the radio's job, from W3): sites changing hands, the end.
/// Lines for whoever runs the game, not for the player.
pub fn tell(game: &chopper::port::Game, ev: &Event, out: &mut dyn core::fmt::Write) {
    let Some(war) = &game.war else { return };
    let min = war.now as f32 / 3600.0;
    match *ev {
        Event::Captured { site, side, .. } => {
            let what = match side {
                Some(ALLIED) => "taken by the allies",
                Some(_) => "taken by the enemy",
                None => "lost (neither holds it)",
            };
            let _ = writeln!(out, "war {min:>5.1} min: {} {site} {what}", war.sites[site as usize].kind.name());
        }
        Event::Over { winner, timeout } => {
            let _ = writeln!(out, "war {min:>5.1} min: {} won{}", if winner == ALLIED { "the allies" } else { "the enemy" }, if timeout { " on sites held at the time limit" } else { "" });
        }
        _ => {}
    }
}

/// A new war, half a minute after the last one ended (on the same island, the next seed).
pub fn next(game: &chopper::port::Game, wars: &mut u32, out: &mut dyn core::fmt::Write) -> Option<War> {
    let war = game.war.as_ref()?;
    let (_, at, _) = war.outcome?;
    if war.now < at + 30 * 60 {
        return None;
    }
    *wars += 1;
    let _ = writeln!(out, "war: a new war begins (seed {})", 1983 + *wars);
    let mut next = War::scaled(war.map.clone(), Setup { seed: 1983 + *wars, swap: false }, war.scale);
    next.set_climate(war.weather.climate);
    // What both sides learned in the last war they begin the next with.
    next.doctrine = war.doctrine.clone();
    Some(next)
}
