//! A rolling collision map. Use the same diagonal and quantized samples as the
//! flight ground. Each cell is owned by its north-west corner, even off shore.
use super::*;
use alloc::collections::BTreeMap;
use chopper_world::{
    Heightfield,
    models::{self, scenery},
};
use chopper2_render::{
    environment::BurnTile,
    life::{self, Density, Form},
};

const TILE: i32 = life::TILE as i32 / 2;
const N: usize = (TILE / 4 + 1) as usize;
type Key = (i32, i32);
struct Cell {
    ids: Vec<u32>,
    scars: [u64; 4],
    pools: Vec<V>,
}
struct Prop {
    p: V,
    yaw: f32,
    size: V,
    tree: bool,
}

pub(super) struct Surfaces<'w> {
    field: &'w Heightfield,
    props: BTreeMap<Key, Vec<Prop>>,
    cells: BTreeMap<Key, Cell>,
    pub scene: RoadScene,
    pub frame: RoadFrame,
    density: Density,
    last: Option<Key>,
}

fn key(p: V) -> Key {
    ((p.x / TILE as f32).floor() as i32, (p.z / TILE as f32).floor() as i32)
}
impl<'w> Surfaces<'w> {
    pub fn new(world: &'w chopper_world::World, scene: RoadScene) -> Self {
        let field = &world.heightfield;
        let mut props: BTreeMap<Key, Vec<Prop>> = BTreeMap::new();
        // CPU 0 usually loads no drawing geometry. Reuse placement, including
        // pad scenery, without building the renderer or the terrain vertex pool.
        let sizes: Vec<V> = world
            .models
            .scenery
            .iter()
            .map(|m| {
                m.tris
                    .iter()
                    .flatten()
                    .fold(V::default(), |r, p| V::new(r.x.max(p.x.abs()), r.y.max(p.y), r.z.max(p.z.abs())))
            })
            .collect();
        for obj in models::place_scenery(&world.island, |x, z| field.surface(x, z)) {
            if obj.model == scenery::MARKER {
                continue;
            }
            props.entry(key(obj.pos)).or_default().push(Prop {
                p: obj.pos,
                yaw: obj.yaw,
                size: sizes[obj.model],
                tree: obj.model == scenery::TREE,
            });
        }
        for a in &scene.buildings {
            let size = match a.form {
                Form::Barn => 15.,
                Form::House if a.variant % 2 == 1 => 11.5,
                Form::House => 10.,
                Form::Market => 14.,
                _ => 16.,
            };
            props.entry(key(a.p)).or_default().push(Prop {
                p: a.p,
                yaw: a.dir.x.atan2(a.dir.z),
                size: V::new(size * 0.41, size * 0.55, size * 0.49),
                tree: false,
            });
        }
        Self {
            field,
            props,
            cells: Default::default(),
            scene,
            frame: Default::default(),
            density: Default::default(),
            last: None,
        }
    }
    pub fn terrain(&self, collider: u32) -> bool {
        // Mesh is always the first collider in its cell.
        self.cells.values().any(|c| c.ids.first() == Some(&collider))
    }
    pub fn roads(&mut self, frame: RoadFrame) {
        if !frame.scars.is_empty() || !self.frame.scars.is_empty() || frame.pools != self.frame.pools {
            self.last = None;
        }
        self.frame = frame;
    }
    pub fn update(&mut self, b: &mut Batch<3>, id: &mut u32, centre: V) {
        // The four cells around the nearest grid corner leave at least
        // 32 m of coverage on every side, even at Turbo cruise (2 m per
        // substep). This keeps mesh creation off most rotor samples.
        let here = key(centre + V::new(32., 0., 32.));
        if self.last == Some(here) {
            return;
        }
        self.last = Some(here);
        let scars =
            |x: i32, z: i32| self.frame.scars.iter().find(|s| s.key == (x >> 1, z >> 1)).map_or([0; 4], |s| s.bits);
        let pools = |x: i32, z: i32| {
            self.frame.pools.iter().copied().filter(move |v| {
                (v.x - (x as f32 + 0.5) * TILE as f32).abs() < 48. && (v.z - (z as f32 + 0.5) * TILE as f32).abs() < 48.
            })
        };
        self.cells.retain(|&(x, z), cell| {
            if (0..2).contains(&(here.0 - x))
                && (0..2).contains(&(here.1 - z))
                && cell.scars == scars(x, z)
                && pools(x, z).eq(cell.pools.iter().copied())
            {
                return true;
            }
            for &i in &cell.ids {
                b.push(Command { op: op::REMOVE, id: i, ..Default::default() });
            }
            false
        });
        for x in here.0 - 1..=here.0 {
            for z in here.1 - 1..=here.1 {
                if self.cells.contains_key(&(x, z)) {
                    continue;
                }
                let mask = scars(x, z);
                let mut cell = Cell { ids: Vec::new(), scars: mask, pools: pools(x, z).collect() };
                let base = V::new((x * TILE) as f32, 0., (z * TILE) as f32);
                let geometry = b.mesh(3 * N * N + 6 * (N - 1) * (N - 1));
                let offset = geometry.len();
                for j in 0..N {
                    for i in 0..N {
                        let (dx, dz) = ((i * 4) as f32, (j * 4) as f32);
                        geometry.extend_from_slice(&[dx, ground(base.x + dx, base.z + dz), dz]);
                    }
                }
                for j in 0..N - 1 {
                    for i in 0..N - 1 {
                        let a = (j * N + i) as f32;
                        let d = a + N as f32;
                        geometry.extend_from_slice(&[a, d, d + 1., a, d + 1., a + 1.]);
                    }
                }
                let mesh = Command {
                    kind: kind::MESH,
                    p: xyz(base),
                    b: (N * N) as u32,
                    offset: offset as u32,
                    len: (geometry.len() - offset) as u32,
                    ..Default::default()
                };
                let mut add = |mut c: Command| {
                    *id += 1;
                    c.op = op::COLLIDER;
                    c.id = *id;
                    c.params[3] = 0.7;
                    cell.ids.push(*id);
                    b.push(c);
                };
                add(mesh);
                let burnt = |p| {
                    let (_, i, flag) = BurnTile::address(p);
                    mask[i] & flag != 0
                };
                let mut prop = |p: V, size: V, yaw: f32, tree: bool| {
                    let half = size.y * 0.5;
                    if tree {
                        let radius = (size.y * 0.04).clamp(0.23, 0.73);
                        add(Command {
                            kind: kind::CYLINDER,
                            p: xyz(p + UP * half),
                            params: [half, radius, 0., 0., 0., 0., 0., 0.],
                            ..Default::default()
                        });
                        if size.x > 0. {
                            let r = size.x.min(half * 0.72);
                            add(Command {
                                kind: kind::BALL,
                                p: xyz(p + UP * (size.y - r)),
                                params: [r, 0., 0., 0., 0., 0., 0., 0.],
                                ..Default::default()
                            });
                        }
                    } else {
                        add(Command {
                            kind: kind::BOX,
                            p: xyz(p + UP * half),
                            q: yaw_q(yaw),
                            params: [size.x, half, size.z, 0., 0., 0., 0., 0.],
                            ..Default::default()
                        });
                    }
                };
                if let Some(objects) = self.props.get(&(x, z)) {
                    for o in objects {
                        if !o.tree || !burnt(o.p) {
                            prop(o.p, o.size, o.yaw, o.tree);
                        }
                    }
                }
                for a in life::scatter(self.field, x >> 1, z >> 1, self.density, &self.scene.towns) {
                    if key(a.p) != (x, z)
                        || cell.pools.iter().any(|q| (a.p.x - q.x).powi(2) + (a.p.z - q.z).powi(2) < 256.)
                    {
                        continue;
                    }
                    let height = match a.form {
                        Form::Pine => 1.38,
                        Form::Spruce => 1.59,
                        Form::Aspen => 1.86,
                        Form::Oak => 1.,
                        _ => continue,
                    };
                    let (r, h) = if burnt(a.p) { (0., 0.62) } else { (0.35, height - 0.09) };
                    prop(a.p, V::new(r, h, r) * a.action, 0., true);
                }
                self.cells.insert((x, z), cell);
            }
        }
    }
}
