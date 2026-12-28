//! The display is drawn in the embedded Blender instrument's local frame.
//! All scale and orientation follow the same camera as the pilot's dials.
use crate::{Camera, DrawList, cockpit::Gauges, list::Kind};
use alloc::format;
use chopper_world::{
    World,
    island::{MAP, TEXEL_M},
    math::Mat4,
};
#[derive(serde::Serialize, serde::Deserialize, Default, Clone, Copy)]
pub struct Selection {
    pub active: bool,
    pub town: i32,
    pub delivery: i32,
    pub follow: u32,
}

use alloc::vec::Vec;
use chopper_world::math::Vec3 as V;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Village {
    pub name: alloc::string::String,
    pub p: V,
    pub stock: [u8; 2],
    pub incoming: [u8; 2],
    pub stores: [u8; 2],
    pub homes: u16,
    pub hungry: u16,
    pub open: bool,
}
#[derive(Serialize, Deserialize, Default, Clone, Copy)]
pub struct Delivery {
    pub id: u32,
    pub from: usize,
    pub to: usize,
    pub kind: u8,
    pub units: u8,
    pub p: V,
    pub waiting: bool,
    pub diverted: bool,
    pub delivered: bool,
}
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Supply {
    pub incident: Option<(usize, u32)>,
    pub towns: Vec<Village>,
    pub trucks: Vec<Delivery>,
    pub closed: Vec<usize>,
    pub fires: Vec<V>,
    pub trips: u32,
    pub meals: u32,
    pub sales: u32,
    pub recovered: u32,
}

type Colour = [u8; 4];
const ICE: Colour = [128, 225, 245, 255];
const WHITE: Colour = [234, 249, 234, 255];
const MINT: Colour = [101, 244, 165, 255];
const AMBER: Colour = [255, 192, 67, 255];
const ALERT: Colour = [255, 96, 64, 255];
const LOW: Colour = [43, 88, 94, 255];
const DIM: Colour = [14, 48, 58, 255];
const LAND: Colour = [24, 74, 69, 255];
const WATER: Colour = [6, 25, 40, 255];
const SIZE: f32 = MAP as f32 * TEXEL_M;
type Point = [f32; 2];
#[derive(Default)]
struct Ink {
    letters: Vec<crate::letters::Vertex>,
    lang: crate::text::Lang,
    projection: Option<Mat4>,
    pos: Vec<[f32; 3]>,
    col: Vec<Colour>,
    nv: bool,
}
impl Ink {
    // Local X right, Y toward pilot, Z down. Write in front of the
    // dark glass. The half-millimetre depth steps survive the D16 path.
    fn quad(&mut self, p: [Point; 4], z: f32, mut c: Colour) {
        if self.nv {
            let y = c[1].max(c[0]);
            c = [y / 4, y, y / 2, 255];
        }
        for i in [0, 3, 2, 0, 2, 1] {
            self.pos.push([p[i][0] * 0.001, z * 0.001, p[i][1] * 0.001]);
            self.col.push(c);
        }
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, z: f32, c: Colour) {
        self.quad([[x, y], [x + w, y], [x + w, y + h], [x, y + h]], z, c)
    }
    fn line(&mut self, a: Point, b: Point, width: f32, z: f32, c: Colour) {
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let f = width * 0.5 / (x * x + y * y).sqrt().max(0.01);
        let (dx, dy) = (-y * f, x * f);
        self.quad(
            [[a[0] - dx, a[1] - dy], [b[0] - dx, b[1] - dy], [b[0] + dx, b[1] + dy], [a[0] + dx, a[1] + dy]],
            z,
            c,
        );
    }
    fn text(&mut self, x: f32, y: f32, scale: f32, s: &str, c: Colour) {
        // Available space up to the next cell or divider in millimetres.
        let width = if x == 8. && y > 190. { 374. }
            else if x < 100. { 92. }
            else if x < 180. { 70. }
            else if x < 290. { 101. }
            else if x == 297. { 86. }
            else { 40. };
        self.cell(x, y, width, scale, s, c);
    }
    fn cell(&mut self, x: f32, y: f32, width: f32, scale: f32, s: &str, c: Colour) {
        // In either reading direction, keep numeric expressions and routes
        // ordered as stock + incoming and source → destination.
        let lang = if s.chars().any(char::is_alphabetic) { self.lang } else { crate::text::Lang::EN };
        let em = (scale * 8.1).min(width / crate::text::lettering::width(lang, s).max(1.));
        let m = self.projection.unwrap().0;
        let color = if self.nv {
            let a = c[1].max(c[0]);
            [a / 4, a, a / 2, 255]
        } else { c };
        crate::letters::print(&mut self.letters, lang, s, x, y, em, color, |u, v| {
            let clip = |i: usize| m[0][i] * (u * 0.001) + m[1][i] * 0.006 + m[2][i] * (v * 0.001) + m[3][i];
            [clip(0), -clip(1), clip(3)]
        });
    }
}
#[derive(Default)]
struct Chart {
    land: Vec<[f32; 3]>,
    roads: Vec<(usize, Vec<V>)>,
}
impl Chart {
    fn bake(&mut self, world: &World) {
        // Run length encoded strips of land, and decimated road polylines.
        const N: usize = 96;
        for j in 0..N {
            let mut begin = None;
            for i in 0..=N {
                let land = i < N && !world.island.class_at(i * MAP / N, j * MAP / N).is_water();
                if land && begin.is_none() {
                    begin = Some(i);
                }
                if !land && let Some(start) = begin.take() {
                    self.land.push([
                        start as f32 * SIZE / N as f32,
                        i as f32 * SIZE / N as f32,
                        j as f32 * SIZE / N as f32,
                    ]);
                }
            }
        }
        if let Some(layout) = &world.island.layout {
            for road in &layout.roads {
                let key = road.a.min(road.b) * layout.slots.len() + road.a.max(road.b);
                let mut line = Vec::new();
                for (i, &(x, z)) in road.path.iter().enumerate() {
                    let p = V::new(x * TEXEL_M, 0., z * TEXEL_M);
                    if i + 1 == road.path.len() || line.last().is_none_or(|&a| (p - a).length() > 240.) {
                        line.push(p)
                    }
                }
                self.roads.push((key, line));
            }
        }
    }
}
pub struct Display {
    pub language: u8,
    /// Whose names the hints give the controller's buttons (`text::pad::Pad`).
    pub pad: u8,
    mount: Option<Mat4>,
    chart: Chart,
    ink: Ink,
    data: Supply,
    epoch: u32,
    tick: u32,
    keys: Selection,
    tracked: Option<Delivery>,
    initial: usize,
}
impl Display {
    pub(crate) fn new(mount: Option<Mat4>) -> Self {
        Self {
            language:0,
            pad: 0,
            mount,
            chart: Chart::default(),
            ink: Ink::default(),
            data: Supply::default(),
            epoch: 0,
            tick: 0,
            keys: Selection::default(),
            tracked: None,
            initial: 0,
        }
    }
    fn town(&self) -> usize {
        (self.keys.town.wrapping_add(self.initial as i32)).rem_euclid(self.data.towns.len().max(1) as i32) as usize
    }
    fn target(&self) -> Option<Delivery> {
        let mut available =
            self.data.trucks.iter().filter(|d| !d.delivered && (d.to == self.town() || d.from == self.town()));
        let n = available.clone().count().max(1) as i32;
        let start = self
            .data
            .incident
            .filter(|(town, _)| *town == self.town())
            .and_then(|(_, id)| available.clone().position(|d| d.id == id))
            .unwrap_or(0);
        available.nth((start + self.keys.delivery.rem_euclid(n) as usize) % n as usize).copied()
    }
    pub fn select(&mut self, epoch: u32, keys: Selection) {
        if epoch != self.epoch {
            self.data = Supply::default();
            self.tracked = None;
            self.tick = 0;
            self.epoch = epoch;
            self.initial = 0;
            self.keys = Selection::default();
        }
        let old = self.keys;
        self.keys = keys;
        if old.town != keys.town || old.delivery != keys.delivery {
            self.tracked = None;
        }
        if (old.follow ^ keys.follow) & 1 != 0 {
            self.tracked = if self.tracked.is_some() { None } else { self.target() };
        }
    }
    pub fn needs_update(&self, tick: u32) -> bool {
        tick > self.tick || self.data.towns.is_empty()
    }
    pub fn update(&mut self, tick: u32, supply: &Supply) {
        if !self.needs_update(tick) {
            return;
        }
        self.tick = tick;
        if self.data.incident.is_none()
            && let Some((town, _)) = supply.incident
        {
            self.initial = town;
        }
        self.data.clone_from(supply);
        if let Some(d) = self.tracked {
            self.tracked = self.data.trucks.iter().find(|q| q.id == d.id).copied();
        }
    }
    pub(crate) fn draw(
        &mut self,
        list: &mut DrawList,
        world: &World,
        head: Mat4,
        camera: &Camera,
        g: &Gauges,
        nv: bool,
    ) {
        let Some(mount) = self.mount else { return };
        if self.chart.land.is_empty() {
            self.chart.bake(world)
        }
        let town = self.town();
        let focus = self.tracked.or_else(|| self.target());
        let data = &self.data;
        let ink = &mut self.ink;
        ink.pos.clear();
        ink.col.clear();
        use crate::text::{Key as K, Lang};
        let lang = Lang::at(self.language as usize);
        ink.nv = nv;
        ink.lang = lang;
        ink.letters.clear();
        ink.projection = Some(list.current_projection() * head * mount);
        ink.rect(0., 0., 390., 220., 1.5, [5, 17, 23, 255]);
        ink.rect(0., 0., 390., 23., 2.4, DIM);
        ink.rect(4., 26., 168., 168., 2.4, WATER);
        let track = self.tracked.is_some();
        let title = if track {
            lang.get(K::Track)
        } else if self.keys.active {
            lang.get(K::Select)
        } else {
            lang.get(K::Island)
        };
        ink.text(8., 6., 1.85, title, if self.keys.active { AMBER } else { ICE });
        let clock = (420 + (self.tick % 108000) / 75) % 1440;
        ink.text(105., 6., 1.8, &format!("{:02}:{:02}", clock / 60, clock % 60), WHITE);
        if let Some(v) = data.towns.get(town) {
            ink.text(181., 6., 1.60, &format!("{:02} {}", town + 1, lang.town(&v.name)), ICE);
        }
        ink.text(297., 6., 1.8, lang.get(K::Engine), ICE);
        let span = if track { 5400. } else { SIZE };
        let half = span * 0.5;
        let origin = |x: f32| (x - half).clamp(0., SIZE - span);
        let (left, top) = self.tracked.map_or((0., 0.), |d| (origin(d.p.x), origin(d.p.z)));
        let xy = |x: f32, z: f32| [4. + 168. * (x - left) / span, 26. + 168. * (z - top) / span];
        let bound = |[x, y]: Point| [x.clamp(4., 172.), y.clamp(26., 194.)];
        for &[x0, x1, z] in &self.chart.land {
            let [a, b] = bound(xy(x0, z));
            let [c, d] = bound(xy(x1, z + SIZE / 96.));
            if a < c && b < d {
                ink.rect(a, b, c - a, d - b, 3.2, LAND)
            }
        }
        for (key, road) in &self.chart.roads {
            let blocked = data.closed.contains(key);
            for pair in road.windows(2) {
                let [a, b] = [pair[0], pair[1]].map(|p| xy(p.x, p.z));
                if a != bound(a) && b != bound(b) {
                    continue;
                }
                ink.line(
                    bound(a),
                    bound(b),
                    if blocked { 2.8 } else { 1.3 },
                    4.,
                    if blocked { ALERT } else { [102, 151, 139, 255] },
                );
            }
        }
        for (i, v) in data.towns.iter().enumerate() {
            let p = xy(v.p.x, v.p.z);
            if p != bound(p) {
                continue;
            }
            let [x, y] = p;
            let c = if v.hungry > 0 {
                AMBER
            } else if v.open {
                MINT
            } else {
                LOW
            };
            if i == town {
                ink.rect(x - 5.5, y - 5.5, 11., 11., 4.8, WHITE);
                ink.rect(x - 4., y - 4., 8., 8., 5.6, WATER);
            }
            ink.rect(x - 2.5, y - 2.5, 5., 5., 6.5, c);
        }
        for fire in data.fires.iter().step_by(4) {
            let p = xy(fire.x, fire.z);
            if p == bound(p) {
                ink.rect(p[0] - 2., p[1] - 2., 4., 4., 7., ALERT)
            }
        }
        for d in data.trucks.iter().filter(|d| !d.delivered) {
            let p = xy(d.p.x, d.p.z);
            if p != bound(p) {
                continue;
            }
            let [x, y] = p;
            if focus.is_some_and(|f| d.id == f.id) {
                ink.rect(x - 4., y - 4., 8., 8., 7.6, AMBER);
            }
            ink.rect(x - 2., y - 2., 4., 4., 8.5, if d.kind == 1 { ICE } else { WHITE });
        }
        let [x, y] = bound(xy(camera.eye.x, camera.eye.z));
        let (s, c) = g.heading.sin_cos();
        for side in [-1., 1.] {
            ink.line(
                [x + c * 4. * side - s * 4., y + s * 4. * side + c * 4.],
                [x + s * 6., y - c * 6.],
                2.7,
                9.5,
                WHITE,
            );
        }
        if let Some(v) = data.towns.get(town) {
            let state = if !v.open {
                lang.get(K::Closed)
            } else if v.hungry > 0 {
                lang.get(K::Shortage)
            } else {
                lang.get(K::Open)
            };
            ink.text(
                182.,
                30.,
                1.75,
                state,
                if !v.open {
                    ALERT
                } else if v.hungry > 0 {
                    AMBER
                } else {
                    MINT
                },
            );
            for (i, label) in [lang.get(K::Crop), lang.get(K::Fish)].iter().enumerate() {
                let y = 49. + 18. * i as f32;
                let (name, count) = if lang.rtl() { (228., 182.) } else { (182., 240.) };
                ink.cell(name, y, 55., 1.58, label, WHITE);
                ink.cell(count, y, 43., 1.58, &format!("{}+{}", v.stock[i], v.incoming[i]), WHITE);
            }
            ink.text(
                182.,
                86.,
                1.55,
                &format!("{} {}/{}", lang.get(K::Need), v.hungry, v.homes),
                if v.hungry > 0 { AMBER } else { ICE },
            );
        }
        ink.rect(179., 104., 103., 1.5, 3., LOW);
        if let Some(d) = focus {
            ink.text(182., 113., 1.7, &format!("{} {:04}", lang.get(K::Shipment), d.id % 10000), ICE);
            ink.text(182., 132., 1.6, &format!("{:02} → {:02}", d.from + 1, d.to + 1), WHITE);
            ink.text(182., 151., 1.6, &format!("{} ×{}", if d.kind == 1 { lang.get(K::Fish) } else { lang.get(K::Crop) }, d.units), WHITE);
            let state = if d.delivered {
                lang.get(K::Delivered)
            } else if d.waiting {
                lang.get(K::Waiting)
            } else if d.diverted {
                lang.get(K::Diverted)
            } else {
                lang.get(K::EnRoute)
            };
            ink.text(182., 171., 1.68, state, if d.waiting { AMBER } else { MINT });
        } else {
            ink.text(182., 119., 1.65, lang.get(K::NoLoads), ICE);
            ink.text(182., 150., 1.6, &format!("{} {}", lang.get(K::Trips), data.trips), ICE);
        }
        ink.rect(288., 26., 1.5, 168., 3., LOW);
        for (i, (name, value, max, hot)) in [
            (lang.get(K::Torque), g.torque * 100., 120., 95.),
            (lang.get(K::Exhaust), g.turbine_temp, 900., 780.),
            (lang.get(K::Fuel), g.fuel_flow * 100., 120., 98.),
            (lang.get(K::Oil), g.oil_pressure * 100., 140., 115.),
            (lang.get(K::OilTemp), g.oil_temp, 150., 105.),
            (lang.get(K::Trans), g.transmission_temp, 150., 95.),
            (lang.get(K::Hyd), g.hydraulic_pressure * 100., 140., 112.),
            (lang.get(K::Gen), g.generator_load * 100., 110., 80.),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 26. + i as f32 * 21.;
            let colour = if value > hot { AMBER } else { MINT };
            ink.text(298., y, 1.72, name, ICE);
            ink.text(341., y, 1.72, &format!("{:3.0}", value.max(0.)), WHITE);
            ink.rect(298., y + 16., 82., 3., 3., DIM);
            ink.rect(298., y + 16., 82. * (value / max).clamp(0., 1.), 3., 4., colour);
        }
        ink.rect(0., 197., 390., 23., 2.5, DIM);
        let key = if self.epoch == 0 {
            K::Inbound
        } else if !self.keys.active {
            K::MapSelect
        } else if track {
            K::Release
        } else {
            K::MapKeys
        };
        let msg = lang.hint(key, crate::text::pad::Pad::at(self.pad));
        ink.text(8., 203., 1.76, &msg, if self.keys.active { AMBER } else { ICE });
        list.to_eye(head * mount);
        list.plain(Kind::Flat, &ink.pos, &ink.col);
        list.letters.extend_from_slice(&ink.letters);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply() -> Supply {
        Supply {
            towns: alloc::vec![Village::default();3],
            incident: Some((2, 7)),
            trucks: alloc::vec![
                Delivery { id: 5, from: 0, to: 2, ..Default::default() },
                Delivery { id: 7, from: 1, to: 2, ..Default::default() },
            ],
            ..Default::default()
        }
    }
    #[test]
    fn track_an_id_even_when_the_queue_changes() {
        let mut panel = Display::new(None);
        let mut freight = supply();
        let mut keys = Selection { active: true, ..Default::default() };
        panel.select(1, keys);
        panel.update(6, &freight);
        assert_eq!(panel.town(), 2);
        assert_eq!(panel.target().unwrap().id, 7);
        keys.follow += 1;
        panel.select(1, keys);
        freight.trucks.reverse();
        freight.trucks[0].delivered = true;
        panel.update(12, &freight);
        panel.update(6, &supply());
        assert!(panel.tracked.unwrap().delivered);
        assert_eq!(panel.tracked.unwrap().id, 7);
        freight.trucks.remove(0);
        panel.update(18, &freight);
        assert!(panel.tracked.is_none());
        assert_eq!(panel.target().unwrap().id, 5);
    }
    #[test]
    fn input_works_while_time_is_stopped_and_resets_on_restart() {
        let mut panel = Display::new(None);
        let mut keys = Selection { active: true, ..Default::default() };
        panel.select(1, keys);
        panel.update(60, &supply());
        keys.delivery = -1;
        panel.select(1, keys);
        assert_eq!(panel.target().unwrap().id, 5);
        keys.follow += 1;
        panel.select(1, keys);
        assert_eq!(panel.tracked.unwrap().id, 5);
        keys.town = 1;
        panel.select(1, keys);
        assert!(panel.tracked.is_none());
        assert_eq!(panel.town(), 0);
        panel.select(2, Selection::default());
        assert_eq!(panel.tick, 0);
        assert!(panel.target().is_none());
        assert!(panel.data.towns.is_empty());
    }
}
