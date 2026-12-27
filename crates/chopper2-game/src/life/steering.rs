//! Local decisions for ground animals. The group picks a feeding ground,
//! water source or prey. Individuals can break away and rejoin it later.
use super::*;
use traffic::TOWN_RADIUS;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) enum Decision {
    #[default]
    Follow,
    Flee,
    Leave,
    Regroup,
    Rest(u32),
    Detour {
        direction: V,
        until: u32,
    },
    Wait(u32),
}

// A 10 Hz animal turns at most 24 degrees in one tick. At a distance,
// a whole second may have elapsed since the last decision.
pub(super) fn turn(from: V, to: V, dt: f32) -> V {
    if to.dot(to) < 0.5 {
        return from;
    }
    if dt >= 0.75 {
        return to;
    }
    let (s, c) = (dt * (TAU / 1.5)).sin_cos();
    if from.dot(to) >= c {
        return to;
    }
    let side = right(from);
    from * c + side * if side.dot(to) < 0. { -s } else { s }
}

struct Path<'a> {
    h: &'a Heightfield,
    form: Form,
    start: V,
    // Displacement from the nearby village, if one is within a stride.
    offset: Option<V>,
    stride: f32,
}

impl Path<'_> {
    fn clear(&self, d: V, distance: f32) -> bool {
        if let Some(offset) = self.offset {
            // Minimise distance over the entire segment. From inside the
            // exclusion ring a route must gain ground away from its centre.
            let inward = -offset.dot(d);
            if inward > 0. {
                let closest = offset + d * inward.min(distance);
                if closest.dot(closest) < TOWN_RADIUS * TOWN_RADIUS {
                    return false;
                }
            }
        }
        let open = |length| suitable(self.h, self.form, self.start + d * length);
        open(self.stride)
            && open(distance)
            && open(distance * 0.5)
            && (self.stride <= 8. || (open(self.stride * 0.33) && open(self.stride * 0.66)))
    }

    fn route(&self, want: V, forward: V) -> Option<V> {
        let side = right(want);
        let side = if side.dot(forward) < 0. { side * -1. } else { side };
        let k = core::f32::consts::FRAC_1_SQRT_2;
        let alternatives =
            [(want + side) * k, (want - side) * k, side, side * -1., (side - want) * k, (want + side) * -k, want * -1.];
        // A short opening between trees is useful when the full 12 m
        // lookahead is unavailable. Check the same rules on both sides.
        for d in alternatives {
            if self.clear(d, self.stride.max(12.)) {
                return Some(d);
            }
        }
        // Only use a short opening if it still advances the original
        // goal. Do not orbit the perimeter of a completely enclosed cell.
        [want, alternatives[0], alternatives[1]].into_iter().find(|&d| self.clear(d, self.stride.max(6.)))
    }
}

pub(super) fn decide(
    h: &Heightfield,
    traffic: &traffic::Traffic,
    g: &Group,
    a: &Animal,
    t: u32,
    dt: f32,
    desired: V,
    alarm: f32,
    avoid: V,
    busy: bool,
) -> (V, Decision, V) {
    use Decision::*;
    let stop = |choice| (V::default(), choice, a.heading);
    let urgent = alarm > 0.1;
    let interrupted = urgent && a.alarm <= 0.1;
    if let Wait(retry) = a.decision
        && t < retry
        && !interrupted
    {
        return stop(a.decision);
    }
    let (walk, run) = speed(a.form);
    let offset = traffic.near_town(a.p, TOWN_RADIUS + 24.).map(|c| flat(a.p - c));
    let to_pack = flat(g.centre - a.p);
    let mut pace = desired.length();
    let mut want = unit(desired);
    let mut choice = Follow;
    let leaving = offset.filter(|d| d.length() < TOWN_RADIUS + if a.decision == Leave { 14. } else { 0. });
    if let Some(d) = leaving {
        // Keep the pack together and allow room to veer away from a
        // vehicle or fire. An alarm must never aim us deeper into town.
        let out = unit(d);
        want = unit(out * 1.4 + unit(d + to_pack) * 0.55 + avoid * 0.75 + a.heading * 0.25);
        if want.length() < 0.5 {
            want = a.heading;
        }
        pace = pace.max(run * 0.42);
        choice = Leave;
    } else if urgent {
        choice = Flee;
    } else if !busy && g.prey.is_none() {
        let radius = spacing(a.form) * if a.decision == Regroup { 4. } else { 9. };
        if to_pack.dot(to_pack) > radius * radius {
            want = unit(unit(to_pack) + want * 0.4);
            pace = pace.max(walk * 1.6);
            choice = Regroup;
        } else if let Rest(until) = a.decision
            && t < until
        {
            return stop(a.decision);
        } else if a.stamina < 0.18 && a.decision != Regroup {
            return stop(Rest(t + 70));
        }
    }
    if pace < 0.05 || want.dot(want) < 0.5 {
        return stop(choice);
    }
    let path = Path { h, form: a.form, start: a.p, offset, stride: pace * dt };
    let distance = path.stride.max(12.);
    if let Detour { direction, until } = a.decision
        && t < until
        && !interrupted
        && path.clear(direction, distance)
        && (!urgent || direction.dot(avoid) >= -0.2)
    {
        want = direction;
        choice = a.decision;
    } else if !path.clear(want, distance) {
        let Some(d) = path.route(want, a.heading) else {
            return stop(Wait(t + 10));
        };
        want = d;
        choice = Detour { direction: d, until: t + 20 };
    }
    let heading = turn(a.heading, want, dt);
    // Brake before doubling back. Keep facing a fixed exit as we turn,
    // and never step into an obstacle just to smooth the turn.
    let alignment = heading.dot(want);
    let velocity = if alignment < 0.5 {
        V::default()
    } else if alignment > 0.9999 {
        want * pace
    } else if (Path { stride: path.stride * alignment, ..path }).clear(heading, path.stride.max(3.)) {
        heading * (pace * alignment)
    } else {
        V::default()
    };
    (velocity, choice, heading)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stranded_animals_wait_then_take_a_safe_exit() {
        let mut h = field();
        let traffic = traffic::Traffic::empty();
        let c = xz(804., 804.);
        let mut wild = Wild::empty(772);
        wild.spawn(&h, Wolf, c, 1);
        h.class.fill(Class::Forest);
        h.class[100 * h.cells + 100] = Class::Grass;
        let a = &mut wild.animals[0];
        a.p = c;
        a.heading = xz(1., 0.);
        a.velocity = a.heading;
        let env = Conditions::default();
        for t in 1..=40 {
            wild.step(&h, t, V::default(), c, c, &env, &traffic);
            let a = wild.animals[0];
            assert!(matches!(a.decision, Decision::Wait(_)));
            assert_eq!(a.p, c);
            assert_eq!(a.heading, xz(1., 0.));
            assert_eq!(a.velocity, V::default());
        }
        h.class.fill(Class::Grass);
        for t in 41..=80 {
            wild.step(&h, t, V::default(), c, c, &env, &traffic);
        }
        assert!(dist2(wild.animals[0].p, c) > 4. * 4.);
    }

    #[test]
    fn rest_and_detours_can_be_interrupted_by_danger() {
        let h = field();
        let traffic = traffic::Traffic::empty();
        let c = xz(804., 804.);
        let mut w = Wild::empty(772);
        w.spawn(&h, Wolf, c, 1);
        let g = &w.groups[0];
        let a = &mut w.animals[0];
        a.stamina = 0.12;
        let head = a.heading;
        let next = |a: &Animal, alarm| decide(&h, &traffic, g, a, 1, 0.1, head * 4., alarm, head, false);
        let (velocity, choice, _) = next(a, 0.);
        assert_eq!(velocity, V::default());
        assert!(matches!(choice, Decision::Rest(_)));
        for state in [choice, Decision::Wait(10), Decision::Detour { direction: right(head), until: 21 }] {
            a.decision = state;
            let (velocity, choice, _) = next(a, 1.);
            assert_eq!(choice, Decision::Flee);
            assert!(velocity.dot(head) > 3.);
        }
    }
}
