//! The crosshair ray: `Entity.pick` → `BlockGetter.clip` with vanilla's block traversal,
//! `VoxelShape.clip` and `AABB.clip` face selection, on block outline shapes.

use crate::collision::{Level, Vec3};
use crate::mth::{self, DEG_TO_RAD};
use mc_world::physics::flags;

/// A face, in vanilla's `Direction` order (its 3D data value).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Face {
    pub const ALL: [Face; 6] = [
        Face::Down,
        Face::Up,
        Face::North,
        Face::South,
        Face::West,
        Face::East,
    ];

    pub fn normal(self) -> [i32; 3] {
        match self {
            Face::Down => [0, -1, 0],
            Face::Up => [0, 1, 0],
            Face::North => [0, 0, -1],
            Face::South => [0, 0, 1],
            Face::West => [-1, 0, 0],
            Face::East => [1, 0, 0],
        }
    }

    pub fn opposite(self) -> Face {
        match self {
            Face::Down => Face::Up,
            Face::Up => Face::Down,
            Face::North => Face::South,
            Face::South => Face::North,
            Face::West => Face::East,
            Face::East => Face::West,
        }
    }

    /// `Direction.getNearest`: the face whose normal points most along `v` (float dot products,
    /// ties keep the earlier face, north if nothing is positive).
    pub fn nearest(v: Vec3) -> Face {
        let (x, y, z) = (v[0] as f32, v[1] as f32, v[2] as f32);
        let mut best = Face::North;
        let mut f = f32::MIN_POSITIVE;
        for d in Face::ALL {
            let n = d.normal();
            let dot = x * n[0] as f32 + y * n[1] as f32 + z * n[2] as f32;
            if dot > f {
                f = dot;
                best = d;
            }
        }
        best
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockHit {
    pub pos: [i32; 3],
    pub face: Face,
    /// Where the ray hit, in world coordinates.
    pub location: Vec3,
    /// The ray started inside the shape.
    pub inside: bool,
}

/// `Entity.calculateViewVector`: unit look direction for pitch/yaw in degrees.
pub fn view_vector(pitch: f32, yaw: f32) -> Vec3 {
    let f = pitch * DEG_TO_RAD;
    let f1 = -yaw * DEG_TO_RAD;
    let (f2, f3) = (mth::cos(f1), mth::sin(f1));
    let (f4, f5) = (mth::cos(f), mth::sin(f));
    [(f3 * f4) as f64, (-f5) as f64, (f2 * f4) as f64]
}

/// `Entity.pick` for blocks: from `eye` along the view vector for `range` blocks.
pub fn pick(level: &dyn Level, eye: Vec3, pitch: f32, yaw: f32, range: f64) -> Option<BlockHit> {
    let v = view_vector(pitch, yaw);
    let to = [
        eye[0] + v[0] * range,
        eye[1] + v[1] * range,
        eye[2] + v[2] * range,
    ];
    clip(level, eye, to)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

fn frac(v: f64) -> f64 {
    v - v.floor()
}

fn sign(v: f64) -> i32 {
    if v == 0.0 {
        0
    } else if v > 0.0 {
        1
    } else {
        -1
    }
}

/// `BlockGetter.clip` with `ClipContext.Block.OUTLINE` and `Fluid.NONE`. `None` is a miss.
pub fn clip(level: &dyn Level, from: Vec3, to: Vec3) -> Option<BlockHit> {
    if from == to {
        return None;
    }
    // traverseBlocks: nudge both ends by 1e-7 so a ray starting on a boundary is consistent.
    let e = [
        lerp(-1.0e-7, to[0], from[0]),
        lerp(-1.0e-7, to[1], from[1]),
        lerp(-1.0e-7, to[2], from[2]),
    ];
    let s = [
        lerp(-1.0e-7, from[0], to[0]),
        lerp(-1.0e-7, from[1], to[1]),
        lerp(-1.0e-7, from[2], to[2]),
    ];
    let mut p = [mth::floor(s[0]), mth::floor(s[1]), mth::floor(s[2])];
    if let Some(hit) = hit_block(level, from, to, p) {
        return Some(hit);
    }
    let d = [e[0] - s[0], e[1] - s[1], e[2] - s[2]];
    let step = [sign(d[0]), sign(d[1]), sign(d[2])];
    let delta: [f64; 3] = std::array::from_fn(|a| {
        if step[a] == 0 {
            f64::MAX
        } else {
            step[a] as f64 / d[a]
        }
    });
    let mut t: [f64; 3] = std::array::from_fn(|a| {
        delta[a]
            * if step[a] > 0 {
                1.0 - frac(s[a])
            } else {
                frac(s[a])
            }
    });
    while t[0] <= 1.0 || t[1] <= 1.0 || t[2] <= 1.0 {
        let a = if t[0] < t[1] {
            if t[0] < t[2] {
                0
            } else {
                2
            }
        } else if t[1] < t[2] {
            1
        } else {
            2
        };
        p[a] += step[a];
        t[a] += delta[a];
        if let Some(hit) = hit_block(level, from, to, p) {
            return Some(hit);
        }
    }
    None
}

fn hit_block(level: &dyn Level, from: Vec3, to: Vec3, p: [i32; 3]) -> Option<BlockHit> {
    let state = level.block(p[0], p[1], p[2])?;
    let shape = state.outline_shape();
    if shape.is_empty() {
        return None;
    }
    let mut origin = [p[0] as f64, p[1] as f64, p[2] as f64];
    if state.has_flag(flags::OFFSET_OUTLINE) {
        let o = state.offset_at(p[0], p[2]);
        origin = [origin[0] + o[0], origin[1] + o[1], origin[2] + o[2]];
    }
    // VoxelShape.clip: a ray that starts inside a full cell hits it straight away.
    let v = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    if v[0] * v[0] + v[1] * v[1] + v[2] * v[2] < 1.0e-7 {
        return None;
    }
    let start = [
        from[0] + v[0] * 0.001,
        from[1] + v[1] * 0.001,
        from[2] + v[2] * 0.001,
    ];
    let cell: [i32; 3] = std::array::from_fn(|a| {
        let local = start[a] - p[a] as f64;
        let coords = &shape.coords[a];
        // Offset shapes are stored unmoved; their coordinates shift with the offset.
        let off = origin[a] - p[a] as f64;
        coords.partition_point(|&c| local >= c + off) as i32 - 1
    });
    if shape.is_full(cell[0], cell[1], cell[2]) {
        return Some(BlockHit {
            pos: p,
            face: Face::nearest(v).opposite(),
            location: start,
            inside: true,
        });
    }
    // AABB.clip over the shape's boxes.
    let mut min_t = 1.0f64;
    let mut face = None;
    for b in &shape.boxes {
        let lo = [b[0] + origin[0], b[1] + origin[1], b[2] + origin[2]];
        let hi = [b[3] + origin[0], b[4] + origin[1], b[5] + origin[2]];
        // (axis, positive direction face, negative direction face)
        for (a, neg_face, pos_face) in [
            (0, Face::West, Face::East),
            (1, Face::Down, Face::Up),
            (2, Face::North, Face::South),
        ] {
            let (e, f) = ((a + 1) % 3, (a + 2) % 3);
            // Vanilla passes the other two axes in a fixed order per axis; the test is symmetric.
            let (plane, hit_face) = if v[a] > 1.0e-7 {
                (lo[a], neg_face)
            } else if v[a] < -1.0e-7 {
                (hi[a], pos_face)
            } else {
                continue;
            };
            let t = (plane - from[a]) / v[a];
            let pe = from[e] + t * v[e];
            let pf = from[f] + t * v[f];
            if 0.0 < t
                && t < min_t
                && lo[e] - 1.0e-7 < pe
                && pe < hi[e] + 1.0e-7
                && lo[f] - 1.0e-7 < pf
                && pf < hi[f] + 1.0e-7
            {
                min_t = t;
                face = Some(hit_face);
            }
        }
    }
    face.map(|face| BlockHit {
        pos: p,
        face,
        location: [
            from[0] + min_t * v[0],
            from[1] + min_t * v[1],
            from[2] + min_t * v[2],
        ],
        inside: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_world::BlockState;
    use std::collections::HashMap;

    struct Blocks(HashMap<[i32; 3], BlockState>);

    impl Level for Blocks {
        fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
            Some(self.0.get(&[x, y, z]).copied().unwrap_or(BlockState::AIR))
        }
    }

    fn st(name: &str, props: &[(&str, &str)]) -> BlockState {
        BlockState::from_name(name, props).unwrap()
    }

    #[test]
    fn view_vector_matches_minecraft_axes() {
        let v = view_vector(0.0, 0.0);
        assert!((v[2] - 1.0).abs() < 1e-6, "yaw 0 looks south: {v:?}");
        let v = view_vector(0.0, 90.0);
        assert!((v[0] + 1.0).abs() < 1e-6, "yaw 90 looks west: {v:?}");
        let v = view_vector(90.0, 0.0);
        assert!((v[1] + 1.0).abs() < 1e-6, "pitch 90 looks down: {v:?}");
    }

    #[test]
    fn hits_the_top_face_of_the_block_below() {
        let mut m = HashMap::new();
        m.insert([0, 63, 0], st("stone", &[]));
        let w = Blocks(m);
        let hit = pick(&w, [0.5, 65.62, 0.5], 90.0, 0.0, 4.5).unwrap();
        assert_eq!((hit.pos, hit.face), ([0, 63, 0], Face::Up));
        assert!((hit.location[1] - 64.0).abs() < 1e-9);
        assert!(
            pick(&w, [0.5, 70.0, 0.5], 90.0, 0.0, 4.5).is_none(),
            "out of reach"
        );
    }

    #[test]
    fn hits_side_faces_and_partial_shapes() {
        let mut m = HashMap::new();
        m.insert([0, 64, 3], st("stone", &[]));
        m.insert([3, 64, 0], st("oak_slab", &[("type", "bottom")]));
        let w = Blocks(m);
        let hit = pick(&w, [0.5, 64.5, 0.5], 0.0, 0.0, 5.0).unwrap();
        assert_eq!((hit.pos, hit.face), ([0, 64, 3], Face::North));
        // Looking east at slab height hits its west face; above it, nothing.
        let hit = pick(&w, [0.5, 64.25, 0.5], 0.0, -90.0, 5.0).unwrap();
        assert_eq!((hit.pos, hit.face), ([3, 64, 0], Face::West));
        assert!(pick(&w, [0.5, 64.75, 0.5], 0.0, -90.0, 5.0).is_none());
        // Plants have an outline even though they don't collide.
        let mut m = HashMap::new();
        m.insert([0, 64, 2], st("short_grass", &[]));
        let w = Blocks(m);
        assert_eq!(
            pick(&w, [0.5, 64.3, 0.5], 0.0, 0.0, 5.0).map(|h| h.pos),
            Some([0, 64, 2])
        );
    }
}
