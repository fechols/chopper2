//! Opt-in, repeatable development flybys. They can add an ignition or a
//! downwash sample, never a vehicle, combat event or pilot input.
use super::*;
#[derive(Default)]
pub(super) struct Scenario {
    pub name: Option<String>,
    pub anchor: Option<V>,
    pub stop: Option<V>,
    pub venue: Option<(V, V)>,
}
pub(super) fn near_middle(h: &Heightfield, kind: Class) -> Option<V> {
    let mid = h.cells / 2;
    let i = (0..h.class.len()).step_by(23).filter(|&i| h.class[i] == kind).min_by_key(|&i| {
        let (x, z) = (i % h.cells, i / h.cells);
        let distance = x.abs_diff(mid) + z.abs_diff(mid);
        let mut penalty = 0;
        // Choose a stand with several rows of trees, not a lone tree
        // on a mountain. The wash flyby follows a beach across the surf.
        if kind == Class::Forest {
            for dx in [-9, 0, 9] {
                for dz in [-9, 0, 9] {
                    if h.class_at(x.saturating_add_signed(dx), z.saturating_add_signed(dz)) != kind {
                        penalty += 1000;
                    }
                }
            }
        } else if !h.class_at(x, z + 1).is_water() {
            penalty = 10000;
        }
        distance + penalty
    })?;
    Some(xz((i % h.cells) as f32 + 0.5, (i / h.cells) as f32 + 0.5) * h.cell_m)
}
impl Scenario {
    pub fn new(h: &Heightfield, traffic: &traffic::Traffic, wild: &wild::Wild) -> Self {
        #[cfg(feature = "std")]
        let name = std::env::var("CHOPPER_SCENARIO").ok();
        #[cfg(not(feature = "std"))]
        let name = option_env!("CHOPPER_SCENARIO").map(String::from);
        let stop = traffic.stop();
        let anchor = match name.as_deref() {
            Some("fire" | "plumes" | "wind" | "canopy") => near_middle(h, Class::Forest),
            Some("wake") => traffic.locals.wake_view().map(|(at, _)| at),
            Some("wash") => near_middle(h, Class::Sand),
            Some("evacuation") => stop,
            Some("school" | "market" | "work" | "commute" | "delivery") => {
                stop.or_else(|| traffic.locals.focus("market").map(|v| v.0))
            }
            Some("waterhole") => wild.spring(),
            Some("regrowth") => wild.spring().map(|p| p + xz(38., 0.)),
            _ => None,
        };
        let venue = name.as_deref().and_then(|n| traffic.locals.focus(n));
        Self { name, anchor, stop, venue }
    }
    pub fn step(
        &self,
        h: &Heightfield,
        env: &mut Conditions,
        weather: &chopper::warsim::Weather,
        t: u32,
        fire: f32,
    ) -> Option<(V, f32)> {
        let at = self.anchor?;
        match self.name.as_deref() {
            Some("wash") => {
                let p = at + xz(0., 7.) + dir(t as f32 * 0.025) * 14.;
                return Some((traffic::ground(h, p) + V::new(0., 4., 0.), 1.));
            }
            Some(name @ ("evacuation" | "fire" | "plumes" | "regrowth")) if t == 1 && fire > 0. => {
                let count = if matches!(name, "fire" | "plumes") { 4 } else { 1 };
                for i in 0..count {
                    let origin = match name {
                        "fire" => at + dir(i as f32 * 1.57) * 65.,
                        "regrowth" => at,
                        _ => at + xz(0., -185.),
                    };
                    for k in 0..80 {
                        let p = origin + dir(k as f32 * 2.4) * k as f32;
                        let sky = fire::sky(weather, p, env.override_wind);
                        if env.fires.ignite(h, p, &sky) {
                            break;
                        }
                    }
                }
            }
            _ => (),
        }
        None
    }
}
