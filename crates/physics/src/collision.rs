//! Block collision as vanilla does it: per-axis sweeps over each block's voxel grid
//! (`VoxelShape.collideX`), the cell walk of `BlockCollisions`, and the queries movement uses
//! (`noCollision`, `findSupportingBlock`, `containsAnyLiquid`, fluid heights and flow).

use crate::mth;
use mc_world::physics::{flags, Fluid, Shape};
use mc_world::{BlockState, World};

/// The world as movement sees it.
pub trait Level {
    /// Block at a position, or `None` where no chunk is loaded.
    fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState>;
}

impl Level for World {
    fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        self.chunk(x >> 4, z >> 4)?;
        Some(World::block(self, x, y, z))
    }
}

pub type Vec3 = [f64; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub fn new(min: Vec3, max: Vec3) -> Aabb {
        Aabb { min, max }
    }

    pub fn moved(&self, d: Vec3) -> Aabb {
        Aabb {
            min: [self.min[0] + d[0], self.min[1] + d[1], self.min[2] + d[2]],
            max: [self.max[0] + d[0], self.max[1] + d[1], self.max[2] + d[2]],
        }
    }

    /// `AABB.expandTowards`: grows the side the vector points to.
    pub fn expand_towards(&self, d: Vec3) -> Aabb {
        let mut b = *self;
        for a in 0..3 {
            if d[a] < 0.0 {
                b.min[a] += d[a];
            } else if d[a] > 0.0 {
                b.max[a] += d[a];
            }
        }
        b
    }

    pub fn inflate(&self, v: f64) -> Aabb {
        Aabb {
            min: self.min.map(|c| c - v),
            max: self.max.map(|c| c + v),
        }
    }

    pub fn deflate(&self, v: f64) -> Aabb {
        self.inflate(-v)
    }

    /// Strict overlap (touching boxes don't intersect).
    pub fn intersects(&self, o: &Aabb) -> bool {
        (0..3).all(|a| self.min[a] < o.max[a] && self.max[a] > o.min[a])
    }
}

/// A block shape placed in the world (`VoxelShape.move`).
#[derive(Clone, Copy)]
pub struct Placed {
    pub shape: &'static Shape,
    pub offset: Vec3,
}

impl Placed {
    fn get(&self, axis: usize, i: i32) -> f64 {
        self.shape.coords[axis][i as usize] + self.offset[axis]
    }

    /// `VoxelShape.findIndex`: the cell containing `coord` (-1 below, `size` above).
    fn find_index(&self, axis: usize, coord: f64) -> i32 {
        let off = self.offset[axis];
        self.shape.coords[axis].partition_point(|&c| coord >= c + off) as i32 - 1
    }

    fn full(&self, axis: usize, a: i32, b: i32, c: i32) -> bool {
        // (a, b, c) are cell indices along (axis, next, next-next).
        match axis {
            0 => self.shape.is_full(a, b, c),
            1 => self.shape.is_full(c, a, b),
            _ => self.shape.is_full(b, c, a),
        }
    }

    /// `VoxelShape.collideX`: how far `b` may move along `axis` (up to `max`) before hitting
    /// this shape. Vanilla returns at the first full cell found, even when the box already
    /// overlaps it; that quirk lets entities move out of blocks they're stuck in.
    pub fn collide(&self, axis: usize, b: &Aabb, mut max: f64) -> f64 {
        if self.shape.is_empty() {
            return max;
        }
        if max.abs() < 1.0e-7 {
            return 0.0;
        }
        let (ay, az) = ((axis + 1) % 3, (axis + 2) % 3);
        let size = |a: usize| self.shape.size(a) as i32;
        let i = self.find_index(axis, b.min[axis] + 1.0e-7);
        let j = self.find_index(axis, b.max[axis] - 1.0e-7);
        let k = 0.max(self.find_index(ay, b.min[ay] + 1.0e-7));
        let l = size(ay).min(self.find_index(ay, b.max[ay] - 1.0e-7) + 1);
        let i1 = 0.max(self.find_index(az, b.min[az] + 1.0e-7));
        let j1 = size(az).min(self.find_index(az, b.max[az] - 1.0e-7) + 1);
        let k1 = size(axis);
        if max > 0.0 {
            for l1 in j + 1..k1 {
                for i2 in k..l {
                    for j2 in i1..j1 {
                        if self.full(axis, l1, i2, j2) {
                            let d = self.get(axis, l1) - b.max[axis];
                            if d >= -1.0e-7 {
                                max = max.min(d);
                            }
                            return max;
                        }
                    }
                }
            }
        } else if max < 0.0 {
            for k2 in (0..i).rev() {
                for i2 in k..l {
                    for j2 in i1..j1 {
                        if self.full(axis, k2, i2, j2) {
                            let d = self.get(axis, k2 + 1) - b.min[axis];
                            if d <= 1.0e-7 {
                                max = max.max(d);
                            }
                            return max;
                        }
                    }
                }
            }
        }
        max
    }

    /// Whether any part of the shape overlaps `b` (`Shapes.joinIsNotEmpty(.., AND)`).
    pub fn intersects(&self, b: &Aabb) -> bool {
        self.shape.boxes.iter().any(|x| {
            Aabb::new([x[0], x[1], x[2]], [x[3], x[4], x[5]])
                .moved(self.offset)
                .intersects(b)
        })
    }
}

/// Collision shape of a block at a position, offset as vanilla offsets it.
pub fn collision_at(state: BlockState, x: i32, y: i32, z: i32) -> Placed {
    let mut offset = [x as f64, y as f64, z as f64];
    if state.has_flag(flags::OFFSET_COLLISION) {
        let o = state.offset_at(x, z);
        offset = [offset[0] + o[0], offset[1] + o[1], offset[2] + o[2]];
    }
    Placed {
        shape: state.collision_shape(),
        offset,
    }
}

/// `BlockCollisions`: every block shape that may touch `area`, with vanilla's cell walk. Cells
/// on one face of the search region count only for shapes taller or wider than a block,
/// edge cells only for moving pistons, corners never. `filter` (as in `noCollision`) keeps
/// only shapes that actually overlap the area. Unloaded chunks contribute nothing.
pub fn block_collisions(
    level: &dyn Level,
    area: &Aabb,
    filter: bool,
    mut f: impl FnMut([i32; 3], BlockState, Placed) -> bool,
) {
    let x0 = mth::floor(area.min[0] - 1.0e-7) - 1;
    let x1 = mth::floor(area.max[0] + 1.0e-7) + 1;
    let y0 = mth::floor(area.min[1] - 1.0e-7) - 1;
    let y1 = mth::floor(area.max[1] + 1.0e-7) + 1;
    let z0 = mth::floor(area.min[2] - 1.0e-7) - 1;
    let z1 = mth::floor(area.max[2] + 1.0e-7) + 1;
    // Cursor3D order: x fastest, then y, then z.
    for z in z0..=z1 {
        for y in y0..=y1 {
            for x in x0..=x1 {
                let edges = (x == x0 || x == x1) as u8
                    + (y == y0 || y == y1) as u8
                    + (z == z0 || z == z1) as u8;
                if edges == 3 {
                    continue;
                }
                let Some(state) = level.block(x, y, z) else {
                    continue;
                };
                if edges == 1 && !state.has_flag(flags::LARGE_COLLISION) {
                    continue;
                }
                if edges == 2 && state.name() != "moving_piston" {
                    continue;
                }
                let placed = collision_at(state, x, y, z);
                if placed.shape.is_empty() || (filter && !placed.intersects(area)) {
                    continue;
                }
                if !f([x, y, z], state, placed) {
                    return;
                }
            }
        }
    }
}

/// `Entity.collideBoundingBox` for blocks: Y first, then the larger horizontal axis last.
pub fn collide_bounding_box(level: &dyn Level, v: Vec3, b: &Aabb) -> Vec3 {
    let mut shapes = Vec::new();
    block_collisions(level, &b.expand_towards(v), true, |_, _, p| {
        shapes.push(p);
        true
    });
    collide_with_shapes(v, *b, &shapes)
}

fn collide_axis(axis: usize, b: &Aabb, shapes: &[Placed], mut d: f64) -> f64 {
    for s in shapes {
        if d.abs() < 1.0e-7 {
            return 0.0;
        }
        d = s.collide(axis, b, d);
    }
    d
}

fn collide_with_shapes(v: Vec3, mut b: Aabb, shapes: &[Placed]) -> Vec3 {
    if shapes.is_empty() {
        return v;
    }
    let [mut x, mut y, mut z] = v;
    if y != 0.0 {
        y = collide_axis(1, &b, shapes, y);
        if y != 0.0 {
            b = b.moved([0.0, y, 0.0]);
        }
    }
    let z_first = x.abs() < z.abs();
    if z_first && z != 0.0 {
        z = collide_axis(2, &b, shapes, z);
        if z != 0.0 {
            b = b.moved([0.0, 0.0, z]);
        }
    }
    if x != 0.0 {
        x = collide_axis(0, &b, shapes, x);
        if !z_first && x != 0.0 {
            b = b.moved([x, 0.0, 0.0]);
        }
    }
    if !z_first && z != 0.0 {
        z = collide_axis(2, &b, shapes, z);
    }
    [x, y, z]
}

/// `CollisionGetter.noCollision` for blocks.
pub fn no_collision(level: &dyn Level, b: &Aabb) -> bool {
    let mut free = true;
    block_collisions(level, b, true, |_, _, _| {
        free = false;
        false
    });
    free
}

/// Whether a suffocating block overlaps `b` (`collidesWithSuffocatingBlock`).
pub fn collides_with_suffocating(level: &dyn Level, b: &Aabb) -> bool {
    let mut hit = false;
    block_collisions(level, b, true, |_, s, _| {
        hit = s.has_flag(flags::SUFFOCATING);
        !hit
    });
    hit
}

/// `findSupportingBlock`: of the blocks colliding with `b`, the one whose centre is closest to
/// `pos`; ties go to the larger position (y, then z, then x).
pub fn find_supporting_block(level: &dyn Level, pos: Vec3, b: &Aabb) -> Option<[i32; 3]> {
    let mut best: Option<([i32; 3], f64)> = None;
    block_collisions(level, b, true, |p, _, _| {
        let d = (0..3)
            .map(|a| (p[a] as f64 + 0.5 - pos[a]).powi(2))
            .sum::<f64>();
        let key = |q: [i32; 3]| (q[1], q[2], q[0]);
        if best.map_or(true, |(bp, bd)| d < bd || (d == bd && key(bp) < key(p))) {
            best = Some((p, d));
        }
        true
    });
    best.map(|b| b.0)
}

pub fn contains_any_liquid(level: &dyn Level, b: &Aabb) -> bool {
    for x in mth::floor(b.min[0])..mth::ceil(b.max[0]) {
        for y in mth::floor(b.min[1])..mth::ceil(b.max[1]) {
            for z in mth::floor(b.min[2])..mth::ceil(b.max[2]) {
                if level.block(x, y, z).and_then(BlockState::fluid).is_some() {
                    return true;
                }
            }
        }
    }
    false
}

pub fn fluid_at(level: &dyn Level, p: [i32; 3]) -> Option<Fluid> {
    level.block(p[0], p[1], p[2]).and_then(BlockState::fluid)
}

/// `FluidState.getHeight`: a full block when the same fluid is above, else amount / 9.
pub fn fluid_height(level: &dyn Level, p: [i32; 3], f: &Fluid) -> f32 {
    if fluid_at(level, [p[0], p[1] + 1, p[2]]).is_some_and(|a| a.kind == f.kind) {
        1.0
    } else {
        f.own_height()
    }
}

/// Horizontal directions in vanilla's `Direction.Plane.HORIZONTAL` order (north, east, south,
/// west) with their 3D data value (the sturdy-face bit).
const HORIZONTAL: [([i32; 2], usize); 4] = [([0, -1], 2), ([1, 0], 5), ([0, 1], 3), ([-1, 0], 4)];

pub fn normalize(v: Vec3) -> Vec3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1.0e-4 {
        [0.0; 3]
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

/// `FlowingFluid.getFlow`: the direction a fluid pushes entities.
pub fn fluid_flow(level: &dyn Level, p: [i32; 3], f: &Fluid) -> Vec3 {
    let affects = |o: Option<Fluid>| o.map_or(true, |o| o.kind == f.kind);
    let own = |o: Option<Fluid>| o.map_or(0.0, |o| o.own_height());
    let (mut dx, mut dz) = (0.0f64, 0.0f64);
    for (d, _) in HORIZONTAL {
        let n = [p[0] + d[0], p[1], p[2] + d[1]];
        let nf = fluid_at(level, n);
        if !affects(nf) {
            continue;
        }
        let mut h = own(nf);
        let mut diff = 0.0f32;
        if h == 0.0 {
            let blocks_motion = level
                .block(n[0], n[1], n[2])
                .is_some_and(|s| s.has_flag(flags::BLOCKS_MOTION));
            if !blocks_motion {
                let below = fluid_at(level, [n[0], n[1] - 1, n[2]]);
                if affects(below) {
                    h = own(below);
                    if h > 0.0 {
                        diff = f.own_height() - (h - 0.8888889);
                    }
                }
            }
        } else if h > 0.0 {
            diff = f.own_height() - h;
        }
        if diff != 0.0 {
            dx += (d[0] as f32 * diff) as f64;
            dz += (d[1] as f32 * diff) as f64;
        }
    }
    let mut v = [dx, 0.0, dz];
    if f.falling {
        let solid_face = |q: [i32; 3], dir: usize| -> bool {
            let Some(s) = level.block(q[0], q[1], q[2]) else {
                return false;
            };
            if s.fluid().is_some_and(|o| o.kind == f.kind) {
                return false;
            }
            !matches!(s.name(), "ice" | "frosted_ice") && s.is_face_sturdy(dir)
        };
        for (d, dir) in HORIZONTAL {
            let n = [p[0] + d[0], p[1], p[2] + d[1]];
            if solid_face(n, dir) || solid_face([n[0], n[1] + 1, n[2]], dir) {
                let u = normalize(v);
                v = [u[0], u[1] - 6.0, u[2]];
                break;
            }
        }
    }
    normalize(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A test world: listed blocks, air elsewhere, everything "loaded".
    pub struct Blocks(pub HashMap<[i32; 3], BlockState>);

    impl Level for Blocks {
        fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
            Some(self.0.get(&[x, y, z]).copied().unwrap_or(BlockState::AIR))
        }
    }

    fn st(name: &str, props: &[(&str, &str)]) -> BlockState {
        BlockState::from_name(name, props).unwrap()
    }

    fn player_box(x: f64, y: f64, z: f64) -> Aabb {
        let w = (0.6f32 / 2.0) as f64;
        Aabb::new([x - w, y, z - w], [x + w, y + 1.8f32 as f64, z + w])
    }

    #[test]
    fn lands_on_floor_and_slab() {
        let mut m = HashMap::new();
        m.insert([0, 0, 0], st("stone", &[]));
        m.insert([1, 0, 0], st("oak_slab", &[("type", "bottom")]));
        let w = Blocks(m);
        let fall = collide_bounding_box(&w, [0.0, -3.0, 0.0], &player_box(0.5, 2.0, 0.5));
        assert_eq!(fall, [0.0, -1.0, 0.0], "stops on top of the stone");
        let slab = collide_bounding_box(&w, [0.0, -3.0, 0.0], &player_box(1.5, 2.0, 0.5));
        assert_eq!(slab, [0.0, -1.5, 0.0], "stops on the half slab");
    }

    #[test]
    fn walls_stop_horizontal_motion() {
        let mut m = HashMap::new();
        m.insert([2, 1, 0], st("stone", &[]));
        let w = Blocks(m);
        let v = collide_bounding_box(&w, [1.0, 0.0, 0.0], &player_box(1.5, 1.0, 0.5));
        let w_half = (0.6f32 / 2.0) as f64;
        assert!((v[0] - (2.0 - 1.5 - w_half)).abs() < 1e-12, "{v:?}");
    }

    #[test]
    fn fence_is_one_and_a_half_high() {
        let mut m = HashMap::new();
        m.insert(
            [0, 0, 0],
            st(
                "oak_fence",
                &[
                    ("north", "false"),
                    ("east", "false"),
                    ("south", "false"),
                    ("west", "false"),
                ],
            ),
        );
        let w = Blocks(m);
        let v = collide_bounding_box(&w, [0.0, -5.0, 0.0], &player_box(0.5, 3.0, 0.5));
        assert_eq!(v[1], -1.5);
        assert!(!no_collision(&w, &player_box(0.5, 1.2, 0.5)));
        assert!(no_collision(&w, &player_box(0.5, 1.5, 0.5)));
    }

    #[test]
    fn stuck_inside_a_block_can_move_out() {
        // Vanilla's early return: a box already overlapping a full cell is not pushed back.
        let mut m = HashMap::new();
        m.insert([0, 0, 0], st("stone", &[]));
        let w = Blocks(m);
        let b = Aabb::new([0.2, 0.2, 0.2], [0.8, 0.8, 0.8]);
        assert_eq!(
            collide_bounding_box(&w, [0.0, 0.5, 0.0], &b),
            [0.0, 0.5, 0.0]
        );
    }

    #[test]
    fn supporting_block_prefers_closest_centre() {
        let mut m = HashMap::new();
        m.insert([0, 0, 0], st("stone", &[]));
        m.insert([1, 0, 0], st("stone", &[]));
        let w = Blocks(m);
        let pos = [0.9, 1.0, 0.5];
        let b = player_box(pos[0], pos[1], pos[2]);
        let below = Aabb::new(
            [b.min[0], b.min[1] - 1.0e-6, b.min[2]],
            [b.max[0], b.min[1], b.max[2]],
        );
        assert_eq!(find_supporting_block(&w, pos, &below), Some([0, 0, 0]));
        let pos = [1.1, 1.0, 0.5];
        let b = player_box(pos[0], pos[1], pos[2]);
        let below = Aabb::new(
            [b.min[0], b.min[1] - 1.0e-6, b.min[2]],
            [b.max[0], b.min[1], b.max[2]],
        );
        assert_eq!(find_supporting_block(&w, pos, &below), Some([1, 0, 0]));
    }

    #[test]
    fn water_flows_toward_lower_neighbours() {
        let mut m = HashMap::new();
        m.insert([0, 0, 0], st("water", &[("level", "0")]));
        m.insert([1, 0, 0], st("water", &[("level", "1")]));
        let w = Blocks(m);
        let src = fluid_at(&w, [0, 0, 0]).unwrap();
        // Open sides with air below have height 0 and add nothing; the lower east neighbour
        // (amount 7) pulls the flow east.
        assert_eq!(fluid_flow(&w, [0, 0, 0], &src), [1.0, 0.0, 0.0]);
        assert_eq!(fluid_height(&w, [0, 0, 0], &src), 8.0 / 9.0);
    }
}
