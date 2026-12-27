//! The player's fight: the gun (fire), missiles (fire 2, at the locked target), the war's units near
//! enough to be targets, the projectiles in flight, and the damage taken.
//!
//! - Targets: the living enemy units listed near the player (`state::State::near`, put there by
//!   `port::Game` from the war, `warsim`), written for the HUD (`hud::S_TARGETS`, in the near list's
//!   order; the seeker locks onto one of them).
//! - The gun: while fire is held, a burst every [`GUN_EVERY`] ticks: a tracer flies from the nose, and an
//!   enemy unit inside the boresight's cone ([`CONE_X`] × [`CONE_Y`] pixels) within [`GUN_RANGE`] is hit
//!   with [`GUN_HIT`] odds for [`GUN_DAMAGE`].
//! - Missiles: fire 2 with a lock launches one at the locked unit; it homes and hits for
//!   [`MISSILE_DAMAGE`].
//! - The player's damage is the war's fire at it (`warsim::bridge`, applied by `port::Game`); at [`DOWN`]
//!   the helicopter is down: the autopilot takes over again at home, rearmed.
//!
//! Hits are passed on to the war (`damage_unit`, `state::State::war_hits`).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::agent::Agent;
use crate::hw::{self, Hw};
use crate::squad::SLOTS;
use crate::state::{Fx, Object, Projectile, Target};
use crate::deck::NOBODY;

/// Projectiles in flight (`state::State::proj`). (On the C64, 12 bytes each here; the player's state
/// still follows them.)
pub const PROJ: u16 = 0x8E84;
pub const PROJ_MAX: u16 = crate::state::PROJ_MAX as u16;
pub const PROJ_ENTRY: u16 = 12;
/// The player's state: damage taken (0..=`DOWN`), missiles left, the gun's cooldown (ticks), bursts fired,
/// kills (u16), the last fire 2 (for its press), the hit flash (ticks), the tick of the last frame (u16);
/// the autopilot's prey (unit, u16; `NOBODY` none); damage dealt and taken (counters, wrapping: the
/// learning's rewards), and its learning trail: the last two learn nodes its decisions passed (newest
/// first), each the node (blob offset | 1 << 15 for its yes branch, u16) and the counters then.
pub const PLAYER: u16 = PROJ + PROJ_MAX * PROJ_ENTRY;
pub mod player {
    pub const DAMAGE: u16 = 0;
    pub const MISSILES: u16 = 1;
    pub const COOL: u16 = 2;
    pub const BURSTS: u16 = 3;
    pub const KILLS: u16 = 4;
    pub const FIRE2: u16 = 6;
    pub const FLASH: u16 = 7;
    pub const LAST: u16 = 8;
    pub const LAST_FX: u16 = 10;
    pub const PREY: u16 = 12;
    pub const DEALT: u16 = 14;
    pub const TAKEN: u16 = 15;
    pub const TRAIL: u16 = 16;
    pub const TRAIL_ENTRY: u16 = 4;
}
pub const PLAYER_LEN: u16 = 24;
const _: () = assert!(PLAYER + PLAYER_LEN <= crate::layout::XFORM_RAM);
/// Everything of this the frames carry (the snapshot gate).
pub const STATE: u16 = PROJ;
pub const STATE_LEN: u16 = PROJ_MAX * PROJ_ENTRY + PLAYER_LEN;

/// The effects playing (`state::State::fx`, `effects`).
pub const FX_MAX: u8 = crate::state::FX_MAX as u8;
/// The wrecks near the player smoking (`state::State::wrecks`, listed by `port::Game` from the war's)
/// for `effects`.
pub const WRECK_MAX: u8 = 6;
/// (The C64's wreck list's address: the actors' mesh buffer ends before it.)
pub const WRECKS: u16 = 0x8AB0;
/// The frame's effects in view, for `geom::push_dynamic`: a count, then [`FXDYN_ENTRY`] bytes each: left
/// x (multicolour pixels) and y (line) of the anchor (i16 × 2), the frame record's REU address (u24),
/// the depth key. (After the transform tables, before the reciprocals.)
pub const FXDYN: u16 = 0x8F84;
pub const FXDYN_ENTRY: u16 = 8;
/// (Fewer than the effects and the wrecks: the clouds come first, the far battle's flashes fill the free
/// slots, and the room before the reciprocals is this.)
pub const FXDYN_MAX: u8 = 15;
const _: () = assert!(FXDYN >= crate::layout::XFORM_RAM + 0x84 && FXDYN + 1 + FXDYN_MAX as u16 * FXDYN_ENTRY <= crate::fixed::RECIP);
/// Effect frames last `1 << FX_TICKS_SHIFT` ticks; looping effects (smoke, a burning wreck) play this
/// long.
pub const FX_TICKS_SHIFT: u32 = 2;
pub const FX_LIFE: u16 = 20 * 60;
/// Flak (`effects::effect::FLAK`) frees its slot after this many ticks: a burst, not a column of smoke
/// (Chopper 2 draws it so long: `chopper2_render::effects::FLAK_TICKS`).
pub const FLAK_LIFE: u16 = 150;
/// A wreck's fire starts this many ticks after its explosion: once the fireball has turned to smoke (the
/// explosion's frame 36 of 64).
pub const FIRE_AFTER: u16 = 36 << FX_TICKS_SHIFT;

/// Start `effect` at (`u`, `v`, `h`) (texels): a free slot, else the oldest far one, else the oldest.
/// `effect | FAR` (the war's battle on the horizon): a free slot only, and marked (the second byte), so
/// the fight at hand takes its slot first and draws first (`effects`). (Resident on the C64: the
/// player's fight and the war's both start effects.) The age is signed: one not begun yet (a wreck's fire
/// after its explosion) is the newest, never the oldest.
#[inline(never)]
pub fn spawn<H: Hw + ?Sized>(hw: &mut H, effect: u8, u: f32, v: f32, h: f32, now: u16) {
    let far = effect & FAR;
    let fx = &mut hw.state().fx;
    let (mut best, mut age) = (None, i16::MIN);
    for (k, e) in fx.iter().enumerate() {
        if e.id == 0 {
            best = Some(k);
            break;
        }
        let a = if e.far != 0 { i16::MAX } else { now.wrapping_sub(e.start) as i16 };
        if far == 0 && a >= age {
            (best, age) = (Some(k), a);
        }
    }
    let Some(best) = best else { return };
    fx[best] = Fx { id: (effect & !FAR) + 1, far, start: now, u, v, h };
}

/// [`spawn`]'s mark for an effect far off.
pub const FAR: u8 = 0x80;
const _: () = assert!((crate::effects::EFFECTS as u8) < FAR);

/// Is (`u`, `v`) (texels) over the sea (the hazard map's bit 7)?
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
pub fn sea<H: Hw + ?Sized>(hw: &mut H, u: f32, v: f32) -> bool {
    // (As the C64's u16 sixteenths wrapped: within 4096 texels.)
    let at = |x: f32| ((x as i32 as u32) & 4095) >> crate::format::HAZARD_SHIFT;
    let cell = at(v) * crate::format::HAZARD_CELLS as u32 + at(u);
    reu_get(hw, crate::format::HAZARD + cell) & 0x80 != 0
}

/// The effects on: each one's frame, its scale for its distance, placed for the drawing; done ones freed.
#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.fx"))]
fn effects<H: Hw + ?Sized>(hw: &mut H, eye: &crate::hud::Eye, now: u16, drift: u16) {
    use crate::effects::{FRAMES, HEIGHT_Q4, LOOPS, record, scale_for};
    // The clouds on the horizon first: big, so never the ones the cap cuts (and first of the sprites
    // into the Work, `geom::SPRITE_ROOM`).
    let mut n = crate::clouds::place(hw, eye, drift, 0);
    let wrecks = (hw.state().wrecks.len() as u16).min(WRECK_MAX as u16);
    // The fight at hand's effects, then the wrecks' smoke columns, then the battle on the horizon's (so
    // those are what the cap cuts).
    let later = FX_MAX as u16 + wrecks;
    for k in 0..later + FX_MAX as u16 {
        let (effect, f, (u, v, h)) = if k < FX_MAX as u16 || k >= later {
            let far = k >= later;
            let slot = (if far { k - later } else { k }) as usize;
            let e = hw.state().fx[slot];
            if e.id == 0 || (e.far != 0) != far {
                continue;
            }
            let effect = (e.id - 1) % crate::effects::EFFECTS as u8;
            let age = now.wrapping_sub(e.start);
            if age >= 0x8000 {
                // Not begun yet (a wreck's fire after its explosion).
                continue;
            }
            if effect == crate::effects::effect::FLAK && age >= FLAK_LIFE {
                hw.state().fx[slot].id = 0;
                continue;
            }
            let frames = FRAMES[effect as usize] as u16;
            let mut f = age >> FX_TICKS_SHIFT;
            if f >= frames {
                if !LOOPS[effect as usize] || age >= FX_LIFE {
                    hw.state().fx[slot].id = 0;
                    continue;
                }
                // (The looping effects' frames are a power of two.)
                f &= frames - 1;
            }
            (effect, f, (e.u, e.v, e.h))
        } else {
            let w = hw.state().wrecks[(k - FX_MAX as u16) as usize];
            (crate::effects::effect::SMOKE, (w.age >> FX_TICKS_SHIFT) & (FRAMES[crate::effects::effect::SMOKE as usize] as u16 - 1), (w.u, w.v, w.h))
        };
        // (Full: the rest still freed when done, not drawn.)
        if n >= FXDYN_MAX {
            continue;
        }
        let c = crate::hud::to_camera(eye, crate::hud::quarters(u, h, v));
        if c[2] < crate::hud::NEAR {
            continue;
        }
        let (x, y) = crate::hud::screen(c);
        if !(-64..384).contains(&x) || !(-64..200).contains(&y) {
            continue;
        }
        let z4 = c[2] as i32 * 4;
        let rec = record(effect, scale_for(z4, HEIGHT_Q4[effect as usize]), f as u8);
        let at = FXDYN + 1 + n as u16 * FXDYN_ENTRY;
        wr(hw, at, (x >> 1) as u16);
        wr(hw, at + 2, y as u16);
        wr(hw, at + 4, rec as u16);
        hw.poke(at + 6, (rec >> 16) as u8);
        // (Nearer than the fog's buckets: `geom::bin` takes those nearest first, one flat haze shade, so a
        // flash binned among them could be drawn under a mountain behind it; and the last bucket is the
        // clouds', which `geom::push_dynamic` turns to the horizon's tilt.)
        hw.poke(at + 7, crate::geom::depth_key(3 * z4).min(crate::geom::FAR_KEY - 1));
        n += 1;
    }
    hw.poke(FXDYN, n);
}

pub const GUN_EVERY: u8 = 6;
pub const GUN_RANGE: i16 = 80 * 4;
pub const GUN_HIT: u8 = 180;
pub const GUN_DAMAGE: u8 = 2;
/// The gun's range as a vehicle's listed distance (`squad::entry::D`, texels / 2: `GUN_RANGE` is in
/// quarter texels), with the C64's distance's overestimate of up to an eighth (kept as it was).
const CONE_D: u8 = (GUN_RANGE / 8 + GUN_RANGE / 64 + 1) as u8;
pub const CONE_X: i16 = 12;
pub const CONE_Y: i16 = 10;
pub const MISSILES: u8 = 8;
pub const MISSILE_DAMAGE: u8 = 40;
pub const DOWN: u8 = 100;
/// Landed within this many texels of home (each way), the helicopter is rearmed and repaired.
pub const PAD: i16 = 16;
/// The autopilot goes home to land, rearm and repair at this much damage (or with no missiles left).
pub const HURT: u8 = 50;
/// It hunts enemies within this range (texels, the larger axis plus half the smaller): the missile's.
pub const PREY_RANGE: i16 = 250;
/// A kill's worth to the learning, over the damage it dealt.
pub const KILL_BONUS: u8 = 20;
/// Projectile speeds (1/16 texel a tick) and lives (ticks).
pub const TRACER_SPEED: u16 = 32;
pub const TRACER_TTL: u8 = 60;
pub const MISSILE_SPEED: u16 = 14;
pub const MISSILE_TTL: u8 = 255;

#[inline(always)]
fn rd<H: Hw + ?Sized>(hw: &mut H, a: u16) -> u16 {
    hw.peek(a) as u16 | (hw.peek(a + 1) as u16) << 8
}

#[inline(always)]
fn wr<H: Hw + ?Sized>(hw: &mut H, a: u16, w: u16) {
    hw.poke(a, w as u8);
    hw.poke(a + 1, (w >> 8) as u8);
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
pub fn reu_get<H: Hw + ?Sized>(hw: &mut H, addr: u32) -> u8 {
    let mut b = [0u8; 1];
    hw::read_into(hw, addr, crate::layout::BOUNCE, &mut b);
    b[0]
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
pub fn reu_put<H: Hw + ?Sized>(hw: &mut H, addr: u32, v: u8) {
    hw.poke(crate::layout::BOUNCE, v);
    hw::stash(hw, crate::layout::BOUNCE, addr, 1);
}

/// Damage vehicle `vid` (a war unit listed near the player): its hit points as listed this frame down,
/// the hit passed on to the war (`state::State::war_hits`, `port::Game`). Whether it was destroyed.
#[inline(never)]
pub fn damage_unit<H: Hw + ?Sized>(hw: &mut H, vid: u16, dmg: u8) -> bool {
    let s = hw.state();
    let Some(e) = s.war_hp.iter_mut().find(|e| e.0 == vid) else { return false };
    if e.1 == 0 {
        return false;
    }
    e.1 = e.1.saturating_sub(dmg as u16);
    let dead = e.1 == 0;
    s.war_hits.push((vid, dmg));
    dead
}

/// A free projectile slot (or none).
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
pub fn launch<H: Hw + ?Sized>(hw: &mut H, kind: u8, ttl: u8, a: &Agent, target: u16) {
    // A free slot; a missile takes a tracer's if there is none.
    let proj = &mut hw.state().proj;
    for k in 0..2 * PROJ_MAX as usize {
        let p = &mut proj[k % PROJ_MAX as usize];
        let was = p.kind;
        if was == 0 || k >= PROJ_MAX as usize && kind == crate::actors::kind::MISSILE && was == crate::actors::kind::TRACER {
            // Along the nose: nose down (pitch negative) descends.
            let (u, v, h) = a.pos();
            *p = Projectile { kind, ttl, u, v, h, yaw: a.heading(), climb: a.nose_pitch().sin() * speed_of(kind), target };
            return;
        }
    }
}

/// A projectile's speed, texels a tick.
#[inline(always)]
fn speed_of(kind: u8) -> f32 {
    (if kind == crate::actors::kind::MISSILE { MISSILE_SPEED } else { TRACER_SPEED }) as f32 / 16.0
}

/// How fast a missile turns toward its target (radians a tick: the C64's 8/256 of a turn a frame of two
/// ticks) and how fast it climbs toward its height (texels a tick).
const HOMING: f32 = 4.0 / 256.0 * crate::math::TAU;
const HOMING_CLIMB: f32 = 0.5;

/// Whether a mesh (`state::Member::mesh`) is a living enemy's.
#[inline(always)]
fn enemy(mesh: u8) -> bool {
    use crate::actors::SQUAD;
    (mesh < 2 * crate::actors::kind::COUNT || mesh == SQUAD || mesh == SQUAD + 1) && mesh & 1 == crate::actors::ENEMY
}

/// The frame's fight, after the war's page and before the HUD: the targets for the HUD, the gun and
/// missiles, the projectiles moved, the player down or not. Returns whether the player is down (the main
/// loop then restarts the agent at home).
#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combat"))]
pub fn update<H: Hw + ?Sized>(hw: &mut H, a: &mut Agent, cam: &crate::floor::FloorCam) -> bool {
    use crate::hud::{Eye, NEAR, TARGETS, on_screen, screen, to_camera};
    let eye = Eye::new(cam);
    let now = a.t as u16;
    let dt = now.wrapping_sub(rd(hw, PLAYER + player::LAST)).min(255) as u8;
    wr(hw, PLAYER + player::LAST, now);
    let (pu, pv) = a.at();
    // What is near (the war's units and the carrier group, `port::Game`), listed nearest first.
    list(hw.state());
    // The targets: the enemy vehicles near (nearest first), where they are now; the nearest drawn.
    let n = hw.state().listed.min(SLOTS);
    hw.state().objlist.clear();
    hw.state().targets.clear();
    let mut count = 0u8;
    let mut in_cone = (NOBODY, crate::state::Member::default());
    let mut cone_z = i16::MAX;
    // The autopilot's prey: the one it had, while it lives and is near; else the nearest in range that no
    // missile is after.
    let auto = a.mode == crate::agent::MODE_AUTO;
    let had = rd(hw, PLAYER + player::PREY);
    let (hs, hc) = a.heading().sin_cos();
    let (fu, fv) = (pu as f32, pv as f32);
    let mut prey = (NOBODY, 0i16, 0i16, PREY_RANGE as f32);
    for k in 0..n {
        let e = *hw.state().nth(k);
        // Drawn: (mesh, yaw, u, v, h) into the list.
        if k < OBJLIST_UNITS {
            hw.state().objlist.push(Object { mesh: e.mesh, yaw: e.yaw, u: e.u, v: e.v, h: e.h });
        }
        if !enemy(e.mesh) || count as usize >= TARGETS {
            continue;
        }
        let id = e.vid;
        // (Its centre a texel up.)
        let (tu, tv, th) = (e.u, e.v, e.h + 1.0);
        hw.state().targets.push(Target { u: tu, v: tv, h: th, vid: id });
        count += 1;
        if auto {
            let (dx, dy) = ((tu - fu).abs(), (tv - fv).abs());
            let d = dx.max(dy) + dx.min(dy) / 2.0;
            let at = (tu.floor() as i16, tv.floor() as i16);
            if id == had {
                prey = (id, at.0, at.1, -1.0);
            } else if d < prey.3 && !chased(hw, id) {
                prey = (id, at.0, at.1, d);
            }
        }
        // In the gun's cone? (Only one within its range, ahead and near the nose's line, is worth the
        // transform: within a quarter of the way ahead and 4 texels to either side, where the cone is
        // under a tenth, and pitch and roll do not turn the nose's line off the heading.)
        let (fwd, lat) = (hs * (tu - fu) + hc * (tv - fv), hc * (tu - fu) - hs * (tv - fv));
        if e.d <= CONE_D && fwd > 0.0 && lat.abs() * 4.0 <= fwd + 16.0 {
            let c = to_camera(&eye, crate::hud::quarters(tu, th, tv));
            if c[2] >= NEAR && c[2] <= GUN_RANGE {
                let (x, y) = screen(c);
                if on_screen(x, y) && (x - crate::hud::CX).abs() <= CONE_X && (y - crate::hud::CY).abs() <= CONE_Y && c[2] < cone_z {
                    (in_cone, cone_z) = ((id, e), c[2]);
                }
            }
        }
    }

    // The gun.
    let input = a.input;
    let cool = hw.peek(PLAYER + player::COOL).saturating_sub(dt);
    hw.poke(PLAYER + player::COOL, cool);
    // (The autopilot's trigger: its tree's strafe; its fire 2, a launch.)
    let firing = if auto { a.action == crate::agent::action::STRAFE } else { input & crate::agent::input::FIRE != 0 };
    if firing && cool == 0 && a.grounded == 0 {
        hw.poke(PLAYER + player::COOL, GUN_EVERY);
        let bursts = hw.peek(PLAYER + player::BURSTS).wrapping_add(1);
        hw.poke(PLAYER + player::BURSTS, bursts);
        launch(hw, crate::actors::kind::TRACER, TRACER_TTL, a, NOBODY);
        if in_cone.0 != NOBODY && (bursts.wrapping_mul(97) ^ now as u8) < GUN_HIT {
            let e = in_cone.1;
            let (tu, tv, th) = (e.u, e.v, e.h);
            let fx = if sea(hw, tu, tv) { crate::effects::effect::SPLASH } else { crate::effects::effect::IMPACT };
            spawn(hw, fx, tu, tv, th, now);
            dealt(hw, GUN_DAMAGE);
            if damage_unit(hw, in_cone.0, GUN_DAMAGE) {
                let k = rd(hw, PLAYER + player::KILLS);
                wr(hw, PLAYER + player::KILLS, k + 1);
                dealt(hw, KILL_BONUS);
                spawn(hw, crate::effects::effect::EXPLOSION, tu, tv, th, now);
                spawn(hw, crate::effects::effect::WRECK_FIRE, tu, tv, th, now.wrapping_add(FIRE_AFTER));
            }
        }
    }
    // Missiles: on fire 2's press, at the locked target.
    let fire2 = if auto { (a.action == crate::agent::action::LAUNCH) as u8 } else { input & crate::agent::input::FIRE2 };
    let was = hw.peek(PLAYER + player::FIRE2);
    hw.poke(PLAYER + player::FIRE2, fire2);
    let locked = hw.peek(crate::hud::LOCK_STATE + 2) >= crate::hud::LOCK_TICKS;
    // The locked vehicle (`hud::LOCK_STATE`), while still listed.
    let id = rd(hw, crate::hud::LOCK_STATE);
    let missiles = hw.peek(PLAYER + player::MISSILES);
    if fire2 != 0 && was == 0 && locked && missiles > 0 && id != NOBODY && crate::squad::find(hw, id).is_some() {
        hw.poke(PLAYER + player::MISSILES, missiles - 1);
        launch(hw, crate::actors::kind::MISSILE, MISSILE_TTL, a, id);
    }
    // Projectiles that arrived (the effects pass moved them): missiles at their targets, tracers in the
    // ground or the sea.
    for k in 0..PROJ_MAX as usize {
        let p = hw.state().proj[k];
        let (kind, u, v, h) = (p.kind, p.u, p.v, p.h);
        if kind == LANDED {
            let fx = if sea(hw, u, v) { crate::effects::effect::SPLASH } else { crate::effects::effect::IMPACT };
            spawn(hw, fx, u, v, crate::squad::ground(u, v), now);
            hw.state().proj[k].kind = 0;
        } else if kind == crate::actors::kind::MISSILE {
            let id = p.target;
            // Its target where it is now, while listed (else it flies on, lost).
            let Some(e) = crate::squad::find(hw, id) else { continue };
            let (tu, tv, th) = (e.u, e.v, e.h);
            if (tu - u).abs() < HIT_BOX && (tv - v).abs() < HIT_BOX && (th - h).abs() < HIT_BOX {
                spawn(hw, crate::effects::effect::EXPLOSION, tu, tv, th, now);
                dealt(hw, MISSILE_DAMAGE);
                if damage_unit(hw, id, MISSILE_DAMAGE) {
                    let k = rd(hw, PLAYER + player::KILLS);
                    wr(hw, PLAYER + player::KILLS, k + 1);
                    dealt(hw, KILL_BONUS);
                    spawn(hw, crate::effects::effect::WRECK_FIRE, tu, tv, th, now.wrapping_add(FIRE_AFTER));
                }
                hw.state().proj[k].kind = 0;
            }
        }
    }
    // Hit flash fades; down at full damage.
    let flash = hw.peek(PLAYER + player::FLASH);
    hw.poke(PLAYER + player::FLASH, flash.saturating_sub(dt));
    // Down at full damage; ditched in the sea (`agent::DITCHED`) too, with a splash. (Before any repair:
    // a hit that downs it on the pad still does.)
    // The learning: a decision at a learn node files it on the trail, crediting the last ones with what
    // came of them; going down credits them too, and starts afresh.
    let ditched = a.deck == crate::agent::DITCHED;
    let damage = hw.peek(PLAYER + player::DAMAGE);
    let down = ditched || damage >= DOWN;
    let node = u16::from_le_bytes(a.learned);
    if node != 0 || down {
        file_learned(hw, node);
        a.learned = [0; 2];
    }
    if down {
        init(hw);
        if ditched {
            let (u, v, _) = a.pos();
            spawn(hw, crate::effects::effect::SPLASH, u, v, 0.0, now);
        }
        return true;
    }
    // Landed at a base (home's pad, the carrier's deck): rearmed, and repaired a point a frame.
    let (home, homev) = (a.at().0 - crate::agent::HOME.0 as i16, a.at().1 - crate::agent::HOME.1 as i16);
    let (fu, fv) = (a.u, a.v);
    let at_base = hw.state().bases.iter().any(|&(bu, bv)| (bu - fu).abs() <= PAD as f32 && (bv - fv).abs() <= PAD as f32);
    let based = a.grounded != 0 && (a.deck == crate::agent::ON_DECK || home.abs() <= PAD && homev.abs() <= PAD || at_base);
    if based {
        hw.poke(PLAYER + player::MISSILES, MISSILES);
        hw.poke(PLAYER + player::DAMAGE, damage.saturating_sub(1));
    }
    // The autopilot's fight for its tree: hurt (home: from its damage or an empty rack, until landed there
    // and whole again), else hunting its prey (the waypoint is it), locked on with a missile to fire.
    use crate::agent::combat::{HUNT, HURT as SORE, LOCKED};
    let mut flags = 0;
    if auto {
        let missiles = hw.peek(PLAYER + player::MISSILES);
        let sore = (a.combat & SORE != 0 && !(based && damage == 0)) || damage >= HURT || missiles == 0;
        if sore {
            flags = SORE;
            (a.wu, a.wv) = (crate::agent::HOME.0 as i16, crate::agent::HOME.1 as i16);
            prey.0 = NOBODY;
        } else if let (true, Some(place)) = (a.land, a.roam) {
            // An errand to land for outranks the fight.
            flags = crate::agent::combat::ERRAND;
            (a.wu, a.wv) = place;
            prey.0 = NOBODY;
        } else if prey.0 != NOBODY {
            flags = HUNT | if locked && missiles > 0 && id != NOBODY { LOCKED } else { 0 };
            (a.wu, a.wv) = (prey.1, prey.2);
        }
    }
    a.combat = flags;
    wr(hw, PLAYER + player::PREY, prey.0);
    false
}

/// The near list (`state::State::members`) from what is near (`state::State::near`): nearest first, as
/// many as there are slots.
fn list(s: &mut crate::state::State) {
    let mut list: Vec<crate::state::Member> = s.near.clone();
    list.sort_by_key(|m| m.d);
    list.truncate(crate::state::SLOTS);
    for (i, m) in list.iter().enumerate() {
        s.members[i] = *m;
        s.order[i] = i as u8;
    }
    s.listed = list.len() as u8;
}

/// Whether a missile in flight is after unit `id`.
#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
fn chased<H: Hw + ?Sized>(hw: &mut H, id: u16) -> bool {
    hw.state().proj.iter().any(|p| p.kind == crate::actors::kind::MISSILE && p.target == id)
}

/// Damage the player dealt (the learning's counter).
#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
fn dealt<H: Hw + ?Sized>(hw: &mut H, d: u8) {
    let n = hw.peek(PLAYER + player::DEALT).wrapping_add(d);
    hw.poke(PLAYER + player::DEALT, n);
}

/// A decision at a learn node (`node`, or 0 going down): the trail credited with what came of its
/// decisions since the newest, then the node filed as the newest, with the counters now.
#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
fn file_learned<H: Hw + ?Sized>(hw: &mut H, node: u16) {
    let t = PLAYER + player::TRAIL;
    let (d, tk) = (hw.peek(PLAYER + player::DEALT), hw.peek(PLAYER + player::TAKEN));
    let reward = (d.wrapping_sub(hw.peek(t + 2)) as i16 - tk.wrapping_sub(hw.peek(t + 3)) as i16).clamp(-128, 127) as i8;
    learn_pilot(hw, reward);
    for k in (0..player::TRAIL_ENTRY).rev() {
        let b = hw.peek(t + k);
        hw.poke(t + player::TRAIL_ENTRY + k, b);
    }
    wr(hw, t, node);
    hw.poke(t + 2, d);
    hw.poke(t + 3, tk);
}

/// The pilot's learning (`brain::learn`'s rule on its blob in the REU): `reward` (damage dealt minus
/// taken since the trail's newest decision) against the pilot's baseline; the branch each learn node on
/// the trail took is made likelier after a better than expected outcome, less likely after a worse one,
/// the older at half the step.
#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.combatlib"))]
pub fn learn_pilot<H: Hw + ?Sized>(hw: &mut H, reward: i8) {
    use crate::brain::{LEARN_MAX, LEARN_MIN, PILOT_BASELINE};
    let base = crate::format::AI_TREES;
    let b = base + PILOT_BASELINE as u32;
    let baseline = reu_get(hw, b) as i8;
    let adv = (reward as i16 - (baseline as i16 >> 3)).clamp(-127, 127);
    reu_put(hw, b, (baseline as i16 + adv).clamp(-128, 127) as i8 as u8);
    if adv == 0 {
        return;
    }
    let step = ((adv.unsigned_abs() << 1).min(32)) as u8;
    for k in 0..2u16 {
        let node = rd(hw, PLAYER + player::TRAIL + k * player::TRAIL_ENTRY);
        let s = step >> k;
        if node & 0x7FFF == 0 || s == 0 {
            continue;
        }
        let at = base + (node & 0x7FFF) as u32 + 1;
        let v = reu_get(hw, at);
        let p = if (node >> 15 != 0) == (adv > 0) { v.saturating_add(s).min(LEARN_MAX) } else { v.saturating_sub(s).max(LEARN_MIN) };
        reu_put(hw, at, p);
    }
}

/// The effects pass (after the main one, its own overlay): projectiles moved (missiles turning toward
/// their targets), listed to draw (`PROJOBJ`); the effects playing placed.
#[inline(never)]
#[cfg_attr(target_arch = "mos", unsafe(link_section = ".text.fx"))]
pub fn fx<H: Hw + ?Sized>(hw: &mut H, a: &Agent, cam: &crate::floor::FloorCam) {
    let eye = crate::hud::Eye::new(cam);
    let now = a.t as u16;
    let dt = now.wrapping_sub(rd(hw, PLAYER + player::LAST_FX)).min(255) as u8;
    wr(hw, PLAYER + player::LAST_FX, now);
    // The projectiles: on along their heading (missiles turning toward their target), out of life.
    for k in 0..PROJ_MAX as usize {
        let p = hw.state().proj[k];
        let kind = p.kind;
        if kind == 0 {
            continue;
        }
        let ttl = p.ttl.saturating_sub(dt);
        if ttl == 0 {
            hw.state().proj[k].kind = 0;
            continue;
        }
        hw.state().proj[k].ttl = ttl;
        let speed = speed_of(kind);
        // A missile turns toward its target, while it is listed (else it flies on, lost): where its
        // target is this frame.
        let target = if kind == crate::actors::kind::MISSILE { crate::squad::find(hw, p.target) } else { None };
        let mut q = hw.state().proj[k];
        // Tick by tick.
        for _ in 0..dt {
            if let Some(e) = &target {
                // Turn toward it, at most `HOMING` a tick; climb toward its height.
                let want = crate::math::heading(e.u - q.u, e.v - q.v);
                q.yaw = crate::math::norm(q.yaw + crate::math::wrap(want - q.yaw).clamp(-HOMING, HOMING));
                q.climb = ((e.h - q.h) / 16.0).clamp(-HOMING_CLIMB, HOMING_CLIMB);
            }
            let (s, c) = q.yaw.sin_cos();
            q.u += s * speed;
            q.v += c * speed;
            q.h += q.climb;
            let floor = crate::squad::ground(q.u, q.v);
            if q.h <= floor && kind == crate::actors::kind::TRACER {
                // Into the ground (or the sea): the main pass makes the dust or spray.
                (q.kind, q.h) = (LANDED, floor);
                break;
            }
            q.h = q.h.max(floor);
        }
        hw.state().proj[k] = q;
    }
    effects(hw, &eye, now, (a.t >> crate::clouds::DRIFT_SHIFT) as u16);
    // The projectiles to draw, after the near units.
    let s = hw.state();
    s.objlist.truncate(OBJLIST_UNITS as usize);
    for p in s.proj {
        if p.kind == 0 || p.kind == LANDED {
            continue;
        }
        s.objlist.push(Object { mesh: crate::actors::mesh_of(p.kind, crate::actors::ALLIED), yaw: p.yaw, u: p.u, v: p.v, h: p.h });
    }
}

/// The frame's objects to draw (`state::State::objlist`): the near units (the main pass), then the
/// projectiles (the effects pass). (The C64 renderer's copy, for `actors::prepare`: a count, then (mesh,
/// yaw, u, v, h) 8 bytes each, in the cell buffer.)
pub const OBJLIST: u16 = crate::layout::CELL_RAM;
/// The nearest vehicles (the carrier's deck among them), the projectiles.
pub const OBJLIST_UNITS: u8 = 13;
const _: () = assert!(OBJLIST_UNITS <= SLOTS);
pub const OBJLIST_MAX: u8 = OBJLIST_UNITS + PROJ_MAX as u8;
const _: () = assert!(1 + 8 * OBJLIST_MAX as u16 <= crate::layout::CELL_MAX * 8);

/// A projectile that hit the ground, for the main pass to turn into dust or spray.
pub const LANDED: u8 = 0xFE;
/// A missile hits within this many texels of its target, each way.
pub const HIT_BOX: f32 = 3.0;

/// A fresh start: no projectiles, no damage, fully armed.
pub fn init<H: Hw + ?Sized>(hw: &mut H) {
    hw.fill(STATE, STATE_LEN, 0);
    hw.state().proj = [Projectile::default(); PROJ_MAX as usize];
    hw.state().fx = [Fx::default(); FX_MAX as usize];
    hw.poke(FXDYN, 0);
    hw.poke(PLAYER + player::MISSILES, MISSILES);
    // (No prey: zero is a unit, the first of the bake.)
    wr(hw, PLAYER + player::PREY, NOBODY);
}
