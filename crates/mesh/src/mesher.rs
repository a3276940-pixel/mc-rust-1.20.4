//! Section meshing as vanilla's chunk compiler does it: `ModelBlockRenderer` (smooth lighting
//! with ambient occlusion, or flat lighting), `Block.shouldRenderFace` culling against face
//! occlusion shapes, random model variants and offsets, biome tints blended over 5x5 columns of
//! vanilla's fuzzy biome lookup, and `LiquidBlockRenderer` for water and lava.
//!
//! Two output formats keep GPU memory small: full block faces whose four corners light alike
//! are greedy-merged into a 12-byte [`FaceQuad`] the vertex shader expands; everything else is
//! four 16-byte [`QuadVertex`]es. Light is stored as vanilla's lightmap coordinates and turned
//! into colour on the GPU, so day, night and flicker need no remeshing.

use crate::atlas::{Layer, SpriteRect};
use crate::models::{BakedQuad, Dir, Tint};
use crate::BlockModels;
use mc_physics::Level;
use mc_world::physics::{render_flags, FluidKind, SkipRule};
use mc_world::registry::BlockState;
use mc_world::store::{BORDER, BQ, N};
use mc_world::Neighborhood;

/// A full block face, or a greedy-merged rectangle of identical, evenly lit ones (20 bytes).
///
/// - word 0: `x | y << 4 | z << 8 | (w - 1) << 12 | (h - 1) << 16 | dir << 20 | no_mip << 23 |
///   uv_transform << 24`, where (x, y, z) is the section-local minimum cell, `w`/`h` the extent
///   along the face's first/second other axis (x before y before z), `dir` the [`Dir`] and
///   `uv_transform` how the texture is turned (see [`uv_transform`]);
/// - word 1: tint as `0xRRGGBB`;
/// - word 2: `cell | corner light 0 << 12 | low 8 bits of corner light 1 << 24`;
/// - word 3: per-corner brightness (shade × ambient occlusion, 0..=255), corner 0 lowest;
/// - word 4: `high 4 bits of corner light 1 | corner light 2 << 4 | corner light 3 << 16`.
///
/// A corner light is `sky / 4 | block / 4 << 6` in lightmap coordinates (0..=240, vanilla's
/// `LightTexture.pack` units; full faces only ever average four of them, so they stay
/// multiples of 4). Corners follow vanilla's `FaceInfo` order, like [`FACE_CORNERS`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FaceQuad(pub [u32; 5]);

/// Vertex of a quad that isn't a mergeable full face (16 bytes).
///
/// - `pos`: section-local position stored as `(p + 8) * 256`;
/// - `light`: lightmap coordinates, `block | sky << 8` (0..=240 each);
/// - `tex`: `cell | u << 12 | v << 21 | (span - 1) << 30`: the sprite's top-left atlas cell,
///   texture coordinates within the sprite × 256, and the sprite's size in cells;
/// - `color`: tint × shade × ambient occlusion, alpha 255 for mipmapped sampling or 0 for a
///   cutout layer sampled without mipmaps.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuadVertex {
    pub pos: [u16; 3],
    pub light: u16,
    pub tex: u32,
    pub color: [u8; 4],
}

const _: () =
    assert!(std::mem::size_of::<FaceQuad>() == 20 && std::mem::size_of::<QuadVertex>() == 16);

/// Layers that use merged faces: solid, and both cutout layers (the face carries the mipmap
/// flag). Translucent faces are never merged.
pub const FACE_LAYERS: usize = 2;
/// Quad lists: solid, cutout (both kinds), translucent.
pub const QUAD_LAYERS: usize = 3;

pub struct SectionMesh {
    /// (chunk x, section y, chunk z), section y being block y >> 4.
    pub key: (i32, i32, i32),
    pub faces: [Vec<FaceQuad>; FACE_LAYERS],
    pub quads: [Vec<QuadVertex>; QUAD_LAYERS],
    /// Which faces see each other through the section (see [`visibility`]).
    pub visibility: u64,
}

impl SectionMesh {
    pub fn quad_count(&self) -> usize {
        self.faces.iter().map(Vec::len).sum::<usize>()
            + self.quads.iter().map(|l| l.len() / 4).sum::<usize>()
    }
}

/// What meshing needs to know about the world beyond the blocks.
#[derive(Clone, Debug)]
pub struct MeshEnv {
    /// Grass, foliage and water colour per biome id.
    pub colors: Vec<[u32; 3]>,
    /// Biome id the client assumes where no chunk is loaded.
    pub plains: u32,
    /// `BiomeManager` zoom seed (the hashed world seed from Login/Respawn).
    pub zoom_seed: i64,
    /// `DimensionSpecialEffects.constantAmbientLight` (the Nether): faces shade evenly.
    pub constant_ambient: bool,
}

impl Default for MeshEnv {
    fn default() -> MeshEnv {
        MeshEnv {
            colors: vec![[0x91BD59, 0x77AB2F, 0x3F76E4]],
            plains: 0,
            zoom_seed: 0,
            constant_ambient: false,
        }
    }
}

/// Which of a quad list a layer's quads go to.
fn quad_list(layer: Layer) -> usize {
    match layer {
        Layer::Solid => 0,
        Layer::CutoutMipped | Layer::Cutout => 1,
        Layer::Translucent => 2,
    }
}

/// `ClientLevel.getShade`.
pub fn shade(d: Dir, shade: bool, constant_ambient: bool) -> f32 {
    if !shade {
        return if constant_ambient { 0.9 } else { 1.0 };
    }
    match d {
        Dir::Down if constant_ambient => 0.9,
        Dir::Up if constant_ambient => 0.9,
        Dir::Down => 0.5,
        Dir::Up => 1.0,
        Dir::North | Dir::South => 0.8,
        Dir::West | Dir::East => 0.6,
    }
}

fn axis_of(d: Dir) -> usize {
    match d {
        Dir::West | Dir::East => 0,
        Dir::Down | Dir::Up => 1,
        Dir::North | Dir::South => 2,
    }
}

fn positive(d: Dir) -> bool {
    matches!(d, Dir::Up | Dir::South | Dir::East)
}

fn other_axes(a: usize) -> (usize, usize) {
    match a {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

fn step(p: [i32; 3], d: Dir) -> [i32; 3] {
    let n = d.normal();
    [p[0] + n[0], p[1] + n[1], p[2] + n[2]]
}

/// How u/v map to block axes for each face in vanilla's default UV layout:
/// (u axis, u flipped, v axis, v flipped). Flipped means `1 - coord`.
fn canonical(d: Dir) -> (usize, bool, usize, bool) {
    match d {
        Dir::Down => (0, false, 2, true),
        Dir::Up => (0, false, 2, false),
        Dir::North => (0, true, 1, true),
        Dir::South => (0, false, 1, true),
        Dir::West => (2, false, 1, true),
        Dir::East => (2, true, 1, true),
    }
}

const EPS: f32 = 1e-4;

/// Turn texture coordinates (0..1) by one of the eight symmetries of a square: bit 2 mirrors
/// u first, bits 0-1 then rotate a quarter turn each. The world shader has a copy.
pub fn uv_transform(t: u32, uv: [f32; 2]) -> [f32; 2] {
    let [mut u, mut v] = uv;
    if t & 4 != 0 {
        u = 1.0 - u;
    }
    for _ in 0..t & 3 {
        (u, v) = (1.0 - v, u);
    }
    [u, v]
}

/// For a full unit face on the block boundary whose whole sprite is mapped onto it, the
/// [`uv_transform`] from vanilla's default UV layout to the model's; such faces go into
/// [`FaceQuad`]s.
fn full_face_transform(q: &BakedQuad) -> Option<u32> {
    let a = axis_of(q.face);
    let plane = if positive(q.face) { 1.0 } else { 0.0 };
    if q.pos.iter().any(|p| (p[a] - plane).abs() > EPS) {
        return None;
    }
    for ax in 0..3 {
        if ax == a {
            continue;
        }
        let (lo, hi) = q.pos.iter().fold((f32::MAX, f32::MIN), |(l, h), p| {
            (l.min(p[ax]), h.max(p[ax]))
        });
        if lo.abs() > EPS || (hi - 1.0).abs() > EPS {
            return None;
        }
    }
    let (ua, uf, va, vf) = canonical(q.face);
    let base = q.pos.map(|p| {
        [
            if uf { 1.0 - p[ua] } else { p[ua] },
            if vf { 1.0 - p[va] } else { p[va] },
        ]
    });
    (0..8).find(|&t| {
        base.iter().zip(q.uv.iter()).all(|(b, uv)| {
            let m = uv_transform(t, *b);
            (m[0] - uv[0]).abs() < EPS && (m[1] - uv[1]).abs() < EPS
        })
    })
}

/// Corner order of each face as `x | y << 1 | z << 2` bits per corner, three bits per corner,
/// matching `models::face_corners`. The world shader has a copy of this table.
pub const FACE_CORNERS: [u32; 6] = [2628, 2034, 1035, 3942, 3330, 1647];

/// Expand a merged face to its four corners (section-local positions) and UVs in tiles, the
/// same way the world shader does.
pub fn expand_face(f: &FaceQuad) -> ([[f32; 3]; 4], [[f32; 2]; 4]) {
    let w0 = f.0[0];
    let d = Dir::ALL[(w0 >> 20 & 7) as usize];
    let a = axis_of(d);
    let (ba, ca) = other_axes(a);
    let mut lo = [
        (w0 & 15) as f32,
        (w0 >> 4 & 15) as f32,
        (w0 >> 8 & 15) as f32,
    ];
    let mut hi = lo;
    hi[ba] += ((w0 >> 12 & 15) + 1) as f32;
    hi[ca] += ((w0 >> 16 & 15) + 1) as f32;
    let plane = lo[a] + if positive(d) { 1.0 } else { 0.0 };
    lo[a] = plane;
    hi[a] = plane;
    let (ua, uf, va, vf) = canonical(d);
    let pos: [[f32; 3]; 4] = std::array::from_fn(|c| {
        let bits = FACE_CORNERS[d as usize] >> (3 * c);
        std::array::from_fn(|ax| if bits >> ax & 1 != 0 { hi[ax] } else { lo[ax] })
    });
    let uv = pos.map(|p| {
        let u = if uf { hi[ua] - p[ua] } else { p[ua] - lo[ua] };
        let v = if vf { hi[va] - p[va] } else { p[va] - lo[va] };
        [u, v]
    });
    (pos, uv)
}

/// Word 0 of a [`FaceQuad`]: slice `s` along the face axis, start (`i`, `j`) and extent
/// (`w`, `h`) along the two other axes.
#[allow(clippy::too_many_arguments)]
fn pack_face(
    d: Dir,
    s: usize,
    i: usize,
    j: usize,
    w: usize,
    h: usize,
    no_mip: bool,
    transform: u32,
) -> u32 {
    let a = axis_of(d);
    let (ba, ca) = other_axes(a);
    let mut cell = [0u32; 3];
    cell[a] = s as u32;
    cell[ba] = i as u32;
    cell[ca] = j as u32;
    cell[0]
        | cell[1] << 4
        | cell[2] << 8
        | (w as u32 - 1) << 12
        | (h as u32 - 1) << 16
        | (d as u32) << 20
        | (no_mip as u32) << 23
        | transform << 24
}

/// A corner's light in [`FaceQuad`] form (12 bits) from vanilla's packed light.
fn face_light(packed: u32) -> u32 {
    ((packed >> 16 & 0xFF) / 4) | (((packed & 0xFF) / 4) << 6)
}

/// Words 1-4 of a [`FaceQuad`].
fn pack_face_data(tint: u32, cell: u32, bright: [u8; 4], light: [u32; 4]) -> [u32; 4] {
    let l = light.map(face_light);
    [
        tint,
        cell | l[0] << 12 | (l[1] & 0xFF) << 24,
        u32::from_le_bytes(bright),
        l[1] >> 8 | l[2] << 4 | l[3] << 16,
    ]
}

// ---- Smooth lighting tables (ModelBlockRenderer.AdjacencyInfo, AmbientVertexRemap) ----

use Dir::{Down as D, East as E, North as No, South as So, Up as U, West as W};

/// `SizeInfo`: index into the 12-entry shape array; `F` adds 6 (the flipped value).
const fn s(d: Dir) -> usize {
    d as usize
}
const fn f(d: Dir) -> usize {
    d as usize + 6
}

struct Adjacency {
    corners: [Dir; 4],
    weights: [[usize; 8]; 4],
}

const ADJACENCY: [Adjacency; 6] = [
    // DOWN
    Adjacency {
        corners: [W, E, No, So],
        weights: [
            [f(W), s(So), f(W), f(So), s(W), f(So), s(W), s(So)],
            [f(W), s(No), f(W), f(No), s(W), f(No), s(W), s(No)],
            [f(E), s(No), f(E), f(No), s(E), f(No), s(E), s(No)],
            [f(E), s(So), f(E), f(So), s(E), f(So), s(E), s(So)],
        ],
    },
    // UP
    Adjacency {
        corners: [E, W, No, So],
        weights: [
            [s(E), s(So), s(E), f(So), f(E), f(So), f(E), s(So)],
            [s(E), s(No), s(E), f(No), f(E), f(No), f(E), s(No)],
            [s(W), s(No), s(W), f(No), f(W), f(No), f(W), s(No)],
            [s(W), s(So), s(W), f(So), f(W), f(So), f(W), s(So)],
        ],
    },
    // NORTH
    Adjacency {
        corners: [U, D, E, W],
        weights: [
            [s(U), f(W), s(U), s(W), f(U), s(W), f(U), f(W)],
            [s(U), f(E), s(U), s(E), f(U), s(E), f(U), f(E)],
            [s(D), f(E), s(D), s(E), f(D), s(E), f(D), f(E)],
            [s(D), f(W), s(D), s(W), f(D), s(W), f(D), f(W)],
        ],
    },
    // SOUTH
    Adjacency {
        corners: [W, E, D, U],
        weights: [
            [s(U), f(W), f(U), f(W), f(U), s(W), s(U), s(W)],
            [s(D), f(W), f(D), f(W), f(D), s(W), s(D), s(W)],
            [s(D), f(E), f(D), f(E), f(D), s(E), s(D), s(E)],
            [s(U), f(E), f(U), f(E), f(U), s(E), s(U), s(E)],
        ],
    },
    // WEST
    Adjacency {
        corners: [U, D, No, So],
        weights: [
            [s(U), s(So), s(U), f(So), f(U), f(So), f(U), s(So)],
            [s(U), s(No), s(U), f(No), f(U), f(No), f(U), s(No)],
            [s(D), s(No), s(D), f(No), f(D), f(No), f(D), s(No)],
            [s(D), s(So), s(D), f(So), f(D), f(So), f(D), s(So)],
        ],
    },
    // EAST
    Adjacency {
        corners: [D, U, No, So],
        weights: [
            [f(D), s(So), f(D), f(So), s(D), f(So), s(D), s(So)],
            [f(D), s(No), f(D), f(No), s(D), f(No), s(D), s(No)],
            [f(U), s(No), f(U), f(No), s(U), f(No), s(U), s(No)],
            [f(U), s(So), f(U), f(So), s(U), f(So), s(U), s(So)],
        ],
    },
];

/// `AmbientVertexRemap`: which quad vertex each computed corner belongs to.
const REMAP: [[usize; 4]; 6] = [
    [0, 1, 2, 3],
    [2, 3, 0, 1],
    [3, 0, 1, 2],
    [0, 1, 2, 3],
    [3, 0, 1, 2],
    [1, 2, 3, 0],
];

/// `AmbientOcclusionFace.blend`: average four packed lights, a zero standing in for the last.
fn blend4(mut a: u32, mut b: u32, mut c: u32, d: u32) -> u32 {
    if a == 0 {
        a = d;
    }
    if b == 0 {
        b = d;
    }
    if c == 0 {
        c = d;
    }
    (a + b + c + d) >> 2 & 0xFF00FF
}

/// The weighted `blend` used for partial faces.
fn blend_weighted(l: [u32; 4], w: [f32; 4]) -> u32 {
    let ch = |shift: u32| {
        ((l[0] >> shift & 255) as f32 * w[0]
            + (l[1] >> shift & 255) as f32 * w[1]
            + (l[2] >> shift & 255) as f32 * w[2]
            + (l[3] >> shift & 255) as f32 * w[3]) as i32 as u32
            & 255
    };
    ch(16) << 16 | ch(0)
}

// ---- Fuzzy biome lookup (BiomeManager) ----

/// `LinearCongruentialGenerator.next`.
fn lcg(l: i64, m: i64) -> i64 {
    l.wrapping_mul(
        l.wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407),
    )
    .wrapping_add(m)
}

fn fiddle(l: i64) -> f64 {
    ((l >> 24).rem_euclid(1024) as f64 / 1024.0 - 0.5) * 0.9
}

fn fiddled_distance(seed: i64, x: i32, y: i32, z: i32, xf: f64, yf: f64, zf: f64) -> f64 {
    let (x, y, z) = (x as i64, y as i64, z as i64);
    let mut m = lcg(seed, x);
    m = lcg(m, y);
    m = lcg(m, z);
    m = lcg(m, x);
    m = lcg(m, y);
    m = lcg(m, z);
    let d = fiddle(m);
    m = lcg(m, seed);
    let e = fiddle(m);
    m = lcg(m, seed);
    let f = fiddle(m);
    (zf + f) * (zf + f) + (yf + e) * (yf + e) + (xf + d) * (xf + d)
}

/// `BiomeManager.getBiome`: the quart (4x4x4 cell) whose jittered centre is closest.
pub fn zoomed_quart(seed: i64, x: i32, y: i32, z: i32) -> [i32; 3] {
    let (i, j, k) = (x - 2, y - 2, z - 2);
    let (l, m, n) = (i >> 2, j >> 2, k >> 2);
    let (d, e, f) = (
        (i & 3) as f64 / 4.0,
        (j & 3) as f64 / 4.0,
        (k & 3) as f64 / 4.0,
    );
    let mut best = 0;
    let mut g = f64::INFINITY;
    for p in 0..8 {
        let (bx, by, bz) = (p & 4 == 0, p & 2 == 0, p & 1 == 0);
        let v = fiddled_distance(
            seed,
            if bx { l } else { l + 1 },
            if by { m } else { m + 1 },
            if bz { n } else { n + 1 },
            if bx { d } else { d - 1.0 },
            if by { e } else { e - 1.0 },
            if bz { f } else { f - 1.0 },
        );
        if g > v {
            best = p;
            g = v;
        }
    }
    [
        if best & 4 == 0 { l } else { l + 1 },
        if best & 2 == 0 { m } else { m + 1 },
        if best & 1 == 0 { n } else { n + 1 },
    ]
}

// ---- Meshing ----

/// Stands in for a swamp's grass colour in [`MeshEnv::colors`]: it is worked out per column
/// from noise (`GrassColorModifier.SWAMP`).
pub const SWAMP_GRASS: u32 = u32::MAX;

const GRASS: usize = 0;
const FOLIAGE: usize = 1;
const WATER: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
struct FaceKey {
    cell: u32,
    list: u8,
    no_mip: bool,
    transform: u8,
    tint: u32,
    bright: u8,
    light: u32,
}

/// `ModelBlockRenderer.calculateShape`: a quad's bounds per direction (the 12-entry shape
/// array: min/max per axis, then their complements) and its two flags.
struct QuadShape {
    bounds: [f32; 12],
    /// On the block's face, or inside a full-collision block: lit from the neighbour.
    flush: bool,
    /// Smaller than the full face: corners are weighted by the bounds.
    partial: bool,
}

struct Mesher<'a> {
    models: &'a BlockModels,
    n: &'a Neighborhood,
    env: &'a MeshEnv,
    /// World position of the section's first block.
    origin: [i32; 3],
    /// Blended tint per resolver for blocks x, z in 0..16, y in -1..16 (lazily filled).
    tints: Vec<u32>,
    /// Zoomed biome per block for x, z in -2..18, y in -1..16 (lazily filled).
    biomes: Vec<u32>,
    faces: [Vec<FaceQuad>; FACE_LAYERS],
    /// Faces that didn't merge, drawn after the merged ones so a second face on the same
    /// plane (the grass side overlay) still lands on top, as in vanilla's quad order.
    late_faces: [Vec<FaceQuad>; FACE_LAYERS],
    quads: [Vec<QuadVertex>; QUAD_LAYERS],
    masks: Vec<Option<FaceKey>>,
}

const UNSET: u32 = u32::MAX;

/// Section-local coordinates to a neighbourhood index (-BORDER..16+BORDER on each axis).
#[inline]
fn idx(p: [i32; 3]) -> usize {
    let b = BORDER as i32;
    (((p[1] + b) as usize * N) + (p[2] + b) as usize) * N + (p[0] + b) as usize
}

impl Mesher<'_> {
    #[inline]
    fn state(&self, p: [i32; 3]) -> BlockState {
        BlockState(self.n.blocks[idx(p)])
    }

    /// `LevelRenderer.getLightColor(level, state, pos)`: packed `sky << 20 | block << 4`.
    fn light_color(&self, state: BlockState, p: [i32; 3]) -> u32 {
        if state.has_render_flag(render_flags::EMISSIVE) {
            return 0xF000F0;
        }
        let i = idx(p);
        let block = self.n.block_light[i].max(state.light_emission()) as u32;
        (self.n.sky[i] as u32) << 20 | block << 4
    }

    fn light_at(&self, p: [i32; 3]) -> u32 {
        self.light_color(self.state(p), p)
    }

    fn shade_brightness(&self, p: [i32; 3]) -> f32 {
        self.state(p).render_info().shade_brightness
    }

    /// `Block.shouldRenderFace`.
    fn should_render_face(&self, state: BlockState, p: [i32; 3], d: Dir) -> bool {
        let q = step(p, d);
        let other = self.state(q);
        let same_block = other.block_id() == state.block_id();
        match state.render_info().skip {
            SkipRule::SameBlock if same_block => return false,
            SkipRule::SameBlockVertical if same_block && axis_of(d) == 1 => return false,
            SkipRule::Pane if same_block => {
                if axis_of(d) == 1 {
                    return false;
                }
                let name = |d: Dir| match d {
                    Dir::North => "north",
                    Dir::South => "south",
                    Dir::West => "west",
                    _ => "east",
                };
                if state.get(name(d)) == Some("true")
                    && other.get(name(d.opposite())) == Some("true")
                {
                    return false;
                }
            }
            _ => {}
        }
        if !other.has_render_flag(render_flags::CAN_OCCLUDE) {
            return true;
        }
        let ours = state.face_mask(d as usize);
        let theirs = other.face_mask(d.opposite() as usize);
        // Drawn if any part of our face isn't covered (`joinIsNotEmpty(ONLY_FIRST)`); an
        // empty face is always drawn.
        ours.iter().all(|&b| b == 0) || ours.iter().zip(theirs).any(|(a, b)| a & !b != 0)
    }

    /// Biome id at a section-local block position, through vanilla's fuzzy zoom.
    fn biome(&mut self, x: i32, y: i32, z: i32) -> u32 {
        let k = (((y + 1) * 20 + (z + 2)) * 20 + (x + 2)) as usize;
        if self.biomes[k] != UNSET {
            return self.biomes[k];
        }
        let o = self.origin;
        let q = zoomed_quart(self.env.zoom_seed, o[0] + x, o[1] + y, o[2] + z);
        let (qx, qy, qz) = (
            q[0] - (o[0] >> 2) + 1,
            q[1] - (o[1] >> 2) + 1,
            q[2] - (o[2] >> 2) + 1,
        );
        let id = if (0..BQ as i32).contains(&qx)
            && (0..BQ as i32).contains(&qy)
            && (0..BQ as i32).contains(&qz)
        {
            self.n.biomes[(qy as usize * BQ + qz as usize) * BQ + qx as usize]
        } else {
            UNSET
        };
        let id = if id == UNSET || id as usize >= self.env.colors.len() {
            self.env.plains
        } else {
            id
        };
        self.biomes[k] = id;
        id
    }

    /// `ClientLevel.calculateBlockTint` with the default blend radius of 2: the average of a
    /// resolver's colour over the 5x5 columns around the block, at its height.
    fn tint(&mut self, resolver: usize, x: i32, y: i32, z: i32) -> u32 {
        let k = ((resolver * 17 + (y + 1) as usize) * 16 + z as usize) * 16 + x as usize;
        if self.tints[k] != UNSET {
            return self.tints[k];
        }
        let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
        for dz in -2..=2 {
            for dx in -2..=2 {
                let id = self.biome(x + dx, y, z + dz) as usize;
                let mut c = self.env.colors.get(id).map_or(0xFFFFFF, |c| c[resolver]);
                if c == SWAMP_GRASS {
                    c = mc_world::noise::swamp_grass(
                        self.origin[0] + x + dx,
                        self.origin[2] + z + dz,
                    );
                }
                r += c >> 16 & 255;
                g += c >> 8 & 255;
                b += c & 255;
            }
        }
        let c = ((r / 25) & 255) << 16 | ((g / 25) & 255) << 8 | ((b / 25) & 255);
        self.tints[k] = c;
        c
    }

    /// `BlockColors.getColor` for a tinted face.
    fn block_tint(&mut self, state: BlockState, tint: Tint, p: [i32; 3]) -> u32 {
        match tint {
            Tint::None => 0xFFFFFF,
            Tint::Fixed(c) => c,
            Tint::Grass => {
                // Tall grass and large ferns take the colour below their upper half.
                let y = if state.get("half") == Some("upper")
                    && matches!(state.name(), "tall_grass" | "large_fern")
                {
                    p[1] - 1
                } else {
                    p[1]
                };
                self.tint(GRASS, p[0], y, p[2])
            }
            Tint::Foliage => self.tint(FOLIAGE, p[0], p[1], p[2]),
            Tint::Water => self.tint(WATER, p[0], p[1], p[2]),
        }
    }

    /// `ModelBlockRenderer.calculateShape`: the quad's bounds per direction (and flipped), and
    /// flags (0: on the block's face or inside a full-collision block, so lit from the
    /// neighbour; 1: smaller than the full face).
    fn calculate_shape(&self, state: BlockState, q: &BakedQuad) -> QuadShape {
        let (mut lo, mut hi) = ([32.0f32; 3], [-32.0f32; 3]);
        for p in &q.pos {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        let mut shape = [0.0f32; 12];
        shape[W as usize] = lo[0];
        shape[E as usize] = hi[0];
        shape[D as usize] = lo[1];
        shape[U as usize] = hi[1];
        shape[No as usize] = lo[2];
        shape[So as usize] = hi[2];
        for i in 0..6 {
            shape[i + 6] = 1.0 - shape[i];
        }
        let full = || state.has_render_flag(render_flags::COLLISION_FULL);
        let (a, b) = match q.face {
            Dir::Down | Dir::Up => (0, 2),
            Dir::North | Dir::South => (0, 1),
            Dir::West | Dir::East => (1, 2),
        };
        let partial = lo[a] >= 1.0e-4 || lo[b] >= 1.0e-4 || hi[a] <= 0.9999 || hi[b] <= 0.9999;
        let ax = axis_of(q.face);
        let flush = lo[ax] == hi[ax]
            && if positive(q.face) {
                hi[ax] > 0.9999 || full()
            } else {
                lo[ax] < 1.0e-4 || full()
            };
        QuadShape {
            bounds: shape,
            flush,
            partial,
        }
    }

    /// `AmbientOcclusionFace.calculate`: per-vertex brightness and packed light.
    fn ambient_occlusion(
        &self,
        state: BlockState,
        p: [i32; 3],
        d: Dir,
        s: &QuadShape,
        shade_flag: bool,
    ) -> ([f32; 4], [u32; 4]) {
        let (shape, flush, partial) = (&s.bounds, s.flush, s.partial);
        let base = if flush { step(p, d) } else { p };
        let adj = &ADJACENCY[d as usize];
        let c = adj.corners.map(|c| step(base, c));
        let light = c.map(|q| self.light_at(q));
        let bright = c.map(|q| self.shade_brightness(q));
        // Whether light passes the block in front of each corner neighbour.
        let open = c.map(|q| {
            let s = self.state(step(q, d));
            !s.has_render_flag(render_flags::VIEW_BLOCKING) || s.light_block() == 0
        });
        // Diagonals (corner pairs 0-2, 0-3, 1-2, 1-3). When both sides are closed vanilla
        // reuses corner 0 for every pair, not the pair's own corner.
        let diag = |i: usize, j: usize| -> (f32, u32) {
            if open[j] || open[i] {
                let q = step(c[i], adj.corners[j]);
                (self.shade_brightness(q), self.light_at(q))
            } else {
                (bright[0], light[0])
            }
        };
        let (b02, l02) = diag(0, 2);
        let (b03, l03) = diag(0, 3);
        let (b12, l12) = diag(1, 2);
        let (b13, l13) = diag(1, 3);
        let mut center = self.light_color(state, p);
        let front = step(p, d);
        let front_state = self.state(front);
        if flush || !front_state.has_render_flag(render_flags::SOLID_RENDER) {
            center = self.light_color(front_state, front);
        }
        let w = if flush {
            self.shade_brightness(base)
        } else {
            self.shade_brightness(p)
        };
        let remap = REMAP[d as usize];
        let ao = [
            (bright[3] + bright[0] + b03 + w) * 0.25,
            (bright[2] + bright[0] + b02 + w) * 0.25,
            (bright[2] + bright[1] + b12 + w) * 0.25,
            (bright[3] + bright[1] + b13 + w) * 0.25,
        ];
        let lights = [
            blend4(light[3], light[0], l03, center),
            blend4(light[2], light[0], l02, center),
            blend4(light[2], light[1], l12, center),
            blend4(light[3], light[1], l13, center),
        ];
        let mut brightness = [0.0f32; 4];
        let mut lightmap = [0u32; 4];
        if partial {
            for (v, wts) in adj.weights.iter().enumerate() {
                let wv = [
                    shape[wts[0]] * shape[wts[1]],
                    shape[wts[2]] * shape[wts[3]],
                    shape[wts[4]] * shape[wts[5]],
                    shape[wts[6]] * shape[wts[7]],
                ];
                brightness[remap[v]] =
                    ao[0] * wv[0] + ao[1] * wv[1] + ao[2] * wv[2] + ao[3] * wv[3];
                lightmap[remap[v]] = blend_weighted(lights, wv);
            }
        } else {
            for v in 0..4 {
                brightness[remap[v]] = ao[v];
                lightmap[remap[v]] = lights[v];
            }
        }
        let k = shade(d, shade_flag, self.env.constant_ambient);
        (brightness.map(|b| b * k), lightmap)
    }

    /// Emit one quad: merged into the face masks when it's a uniformly lit full face, else as
    /// four vertices.
    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        layer: Layer,
        q: &BakedQuad,
        p: [i32; 3],
        offset: [f32; 3],
        brightness: [f32; 4],
        light: [u32; 4],
        tint: u32,
    ) {
        let rect = self.models.atlas.sprites[q.sprite as usize];
        let (tr, tg, tb) = (
            (tint >> 16 & 255) as f32 / 255.0,
            (tint >> 8 & 255) as f32 / 255.0,
            (tint & 255) as f32 / 255.0,
        );
        // VertexConsumer.putBulkData: (existing white × brightness × tint) to bytes, truncated.
        let color = brightness.map(|b| {
            [
                ((b * tr) * 255.0) as i32 as u8,
                ((b * tg) * 255.0) as i32 as u8,
                ((b * tb) * 255.0) as i32 as u8,
            ]
        });
        let no_mip = layer == Layer::Cutout;
        let list = quad_list(layer);
        let transform = (layer != Layer::Translucent && rect.span == 1 && offset == [0.0; 3])
            .then(|| full_face_transform(q))
            .flatten();
        if let Some(t) = transform {
            // Full faces: a FaceQuad each, or merged when all four corners light alike.
            let bright = brightness.map(|b| (b * 255.0).round().clamp(0.0, 255.0) as u8);
            let a = axis_of(q.face);
            let (ba, ca) = other_axes(a);
            let local = p.map(|c| c as usize);
            let even =
                bright.iter().all(|b| *b == bright[0]) && light.iter().all(|l| *l == light[0]);
            let slot = (q.face as usize * 16 + local[a]) * 256 + local[ca] * 16 + local[ba];
            // One mergeable face per cell; a second one (the grass side overlay) is emitted
            // on its own.
            if even && self.masks[slot].is_none() {
                self.masks[slot] = Some(FaceKey {
                    cell: rect.cell,
                    list: list as u8,
                    no_mip,
                    transform: t as u8,
                    tint,
                    bright: bright[0],
                    light: light[0],
                });
            } else {
                let w0 = pack_face(q.face, local[a], local[ba], local[ca], 1, 1, no_mip, t);
                let [w1, w2, w3, w4] = pack_face_data(tint, rect.cell, bright, light);
                self.late_faces[list].push(FaceQuad([w0, w1, w2, w3, w4]));
            }
            return;
        }
        let off = [
            p[0] as f32 + offset[0],
            p[1] as f32 + offset[1],
            p[2] as f32 + offset[2],
        ];
        for i in 0..4 {
            let pos = [
                q.pos[i][0] + off[0],
                q.pos[i][1] + off[1],
                q.pos[i][2] + off[2],
            ];
            self.vertex(list, rect, pos, q.uv[i], color[i], light[i], no_mip);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn vertex(
        &mut self,
        list: usize,
        rect: SpriteRect,
        pos: [f32; 3],
        uv: [f32; 2],
        rgb: [u8; 3],
        light: u32,
        no_mip: bool,
    ) {
        let tc = |c: f32| ((c * 256.0).round().clamp(0.0, 511.0)) as u32;
        self.quads[list].push(QuadVertex {
            pos: pos.map(|c| ((c + 8.0) * 256.0).round().clamp(0.0, 65535.0) as u16),
            light: ((light & 0xFF) | (light >> 16 & 0xFF) << 8) as u16,
            tex: rect.cell | tc(uv[0]) << 12 | tc(uv[1]) << 21 | (rect.span - 1) << 30,
            color: [rgb[0], rgb[1], rgb[2], if no_mip { 0 } else { 255 }],
        });
    }

    /// `BlockState.getSeed`.
    fn seed(&self, state: BlockState, p: [i32; 3]) -> i64 {
        let o = self.origin;
        let mut y = o[1] + p[1];
        if state.has_render_flag(render_flags::SEED_LOWER_HALF)
            && state.get("half") == Some("upper")
        {
            y -= 1;
        }
        mc_world::physics::get_seed(o[0] + p[0], y, o[2] + p[2])
    }

    fn block(&mut self, state: BlockState, p: [i32; 3]) {
        let models = self.models;
        let Some(baked) = models.states.get(state.0 as usize) else {
            return;
        };
        if baked.parts.is_empty() {
            return;
        }
        let layer = models.layers[state.0 as usize];
        let o = self.origin;
        let offset = state.offset_at(o[0] + p[0], o[2] + p[2]).map(|c| c as f32);
        let ao = baked.ao && state.light_emission() == 0;
        let tint = models.tints[state.0 as usize];
        let mut quads: Vec<&BakedQuad> = Vec::new();
        baked.quads(self.seed(state, p), |q| quads.push(q));
        // Culled faces in direction order, then the unculled ones, as vanilla tesselates.
        let order = Dir::ALL
            .iter()
            .map(|d| Some(*d))
            .chain(std::iter::once(None));
        for cull in order {
            if let Some(d) = cull {
                if !quads.iter().any(|q| q.cull == Some(d)) || !self.should_render_face(state, p, d)
                {
                    continue;
                }
            }
            // Flat lighting of a culled face comes from the neighbour it faces.
            let face_light = cull.map(|d| self.light_color(state, step(p, d)));
            for q in quads.iter().filter(|q| q.cull == cull) {
                let color = if q.tint {
                    self.block_tint(state, tint, p)
                } else {
                    0xFFFFFF
                };
                let (brightness, light) = if ao {
                    let shape = self.calculate_shape(state, q);
                    self.ambient_occlusion(state, p, q.face, &shape, q.shade)
                } else {
                    let l = face_light.unwrap_or_else(|| {
                        let flush = self.calculate_shape(state, q).flush;
                        self.light_color(state, if flush { step(p, q.face) } else { p })
                    });
                    (
                        [shade(q.face, q.shade, self.env.constant_ambient); 4],
                        [l; 4],
                    )
                };
                self.emit(layer, q, p, offset, brightness, light, color);
            }
        }
    }

    fn greedy(&mut self) {
        for d in Dir::ALL {
            for s in 0..16 {
                let base = (d as usize * 16 + s) * 256;
                let mut used = [false; 256];
                for j in 0..16 {
                    let mut i = 0;
                    while i < 16 {
                        let k = j * 16 + i;
                        let Some(key) = self.masks[base + k].filter(|_| !used[k]) else {
                            i += 1;
                            continue;
                        };
                        // Grow along i, then along j while the whole row matches.
                        let mut w = 1;
                        while i + w < 16 && !used[k + w] && self.masks[base + k + w] == Some(key) {
                            w += 1;
                        }
                        let mut h = 1;
                        'rows: while j + h < 16 {
                            for t in 0..w {
                                let kk = (j + h) * 16 + i + t;
                                if used[kk] || self.masks[base + kk] != Some(key) {
                                    break 'rows;
                                }
                            }
                            h += 1;
                        }
                        for hh in 0..h {
                            for t in 0..w {
                                used[(j + hh) * 16 + i + t] = true;
                            }
                        }
                        let w0 = pack_face(d, s, i, j, w, h, key.no_mip, key.transform as u32);
                        let [w1, w2, w3, w4] =
                            pack_face_data(key.tint, key.cell, [key.bright; 4], [key.light; 4]);
                        self.faces[key.list as usize].push(FaceQuad([w0, w1, w2, w3, w4]));
                        i += w;
                    }
                }
            }
        }
    }
}

/// Mesh one section. `n` is the section plus its border.
pub fn mesh_section(
    models: &BlockModels,
    n: &Neighborhood,
    env: &MeshEnv,
    key: (i32, i32, i32),
) -> SectionMesh {
    let mut m = Mesher {
        models,
        n,
        env,
        origin: [key.0 * 16, key.1 * 16, key.2 * 16],
        tints: vec![UNSET; 3 * 17 * 256],
        biomes: vec![UNSET; 17 * 20 * 20],
        faces: Default::default(),
        late_faces: Default::default(),
        quads: Default::default(),
        masks: vec![None; 6 * 16 * 256],
    };
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                let p = [x, y, z];
                let state = m.state(p);
                if state.0 == 0 {
                    continue;
                }
                if let Some(f) = state.fluid() {
                    fluid::tesselate(&mut m, state, p, f);
                }
                m.block(state, p);
            }
        }
    }
    m.greedy();
    for (faces, late) in m.faces.iter_mut().zip(&mut m.late_faces) {
        faces.append(late);
    }
    let visibility = visibility(|x, y, z| {
        m.state([x, y, z])
            .has_render_flag(render_flags::SOLID_RENDER)
    });
    SectionMesh {
        key,
        faces: m.faces,
        quads: m.quads,
        visibility,
    }
}

/// All faces see each other (an empty section).
pub const ALL_VISIBLE: u64 = (1 << 36) - 1;

/// `VisGraph.resolve`: which pairs of the section's faces are connected through blocks that
/// don't render solid. Bit `a * 6 + b` for faces `a` and `b` ([`Dir`] order). Sections with
/// fewer than 256 solid blocks count as open everywhere, as in vanilla.
pub fn visibility(solid: impl Fn(i32, i32, i32) -> bool) -> u64 {
    // VisGraph index: x | z << 4 | y << 8.
    let mut filled = vec![false; 4096];
    let mut opaque = 0;
    for i in 0..4096 {
        if solid(i & 15, i >> 8, (i >> 4) & 15) {
            filled[i as usize] = true;
            opaque += 1;
        }
    }
    if opaque < 256 {
        return ALL_VISIBLE;
    }
    if opaque == 4096 {
        return 0;
    }
    let mut vis = 0u64;
    let mut queue = std::collections::VecDeque::new();
    for i in 0..4096i32 {
        let (x, y, z) = (i & 15, i >> 8, (i >> 4) & 15);
        let edge = x == 0 || x == 15 || y == 0 || y == 15 || z == 0 || z == 15;
        if !edge || filled[i as usize] {
            continue;
        }
        // floodFill: the faces this open region touches all see each other.
        let mut faces = 0u8;
        filled[i as usize] = true;
        queue.push_back(i);
        while let Some(j) = queue.pop_front() {
            let (x, y, z) = (j & 15, j >> 8, (j >> 4) & 15);
            faces |= match x {
                0 => 1 << Dir::West as u8,
                15 => 1 << Dir::East as u8,
                _ => 0,
            } | match y {
                0 => 1 << Dir::Down as u8,
                15 => 1 << Dir::Up as u8,
                _ => 0,
            } | match z {
                0 => 1 << Dir::North as u8,
                15 => 1 << Dir::South as u8,
                _ => 0,
            };
            for (dx, dy, dz) in [
                (0, -1, 0),
                (0, 1, 0),
                (0, 0, -1),
                (0, 0, 1),
                (-1, 0, 0),
                (1, 0, 0),
            ] {
                let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                if !(0..16).contains(&nx) || !(0..16).contains(&ny) || !(0..16).contains(&nz) {
                    continue;
                }
                let k = nx | nz << 4 | ny << 8;
                if !filled[k as usize] {
                    filled[k as usize] = true;
                    queue.push_back(k);
                }
            }
        }
        for a in 0..6 {
            for b in 0..6 {
                if faces >> a & 1 != 0 && faces >> b & 1 != 0 {
                    vis |= 1 << (a * 6 + b);
                }
            }
        }
    }
    vis
}

/// `LiquidBlockRenderer`.
mod fluid {
    use super::*;
    use mc_world::physics::Fluid;

    /// The neighbourhood as a level in world coordinates, for `fluid_flow`.
    struct Around<'a, 'b>(&'a Mesher<'b>);

    impl Level for Around<'_, '_> {
        fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
            let o = self.0.origin;
            let p = [x - o[0], y - o[1], z - o[2]];
            let r = -(BORDER as i32)..16 + BORDER as i32;
            (r.contains(&p[0]) && r.contains(&p[1]) && r.contains(&p[2])).then(|| self.0.state(p))
        }
    }

    fn same(a: Option<Fluid>, kind: FluidKind) -> bool {
        a.is_some_and(|f| f.kind == kind)
    }

    /// `getHeight(level, fluid, pos, state, fluidState)`: -1 marks a solid neighbour.
    fn height(m: &Mesher, kind: FluidKind, p: [i32; 3]) -> f32 {
        let s = m.state(p);
        match s.fluid() {
            Some(f) if f.kind == kind => {
                if same(m.state(step(p, Dir::Up)).fluid(), kind) {
                    1.0
                } else {
                    f.own_height()
                }
            }
            _ => {
                if s.has_render_flag(render_flags::LEGACY_SOLID) {
                    -1.0
                } else {
                    0.0
                }
            }
        }
    }

    fn add_weighted(fs: &mut [f32; 2], f: f32) {
        if f >= 0.8 {
            fs[0] += f * 10.0;
            fs[1] += 10.0;
        } else if f >= 0.0 {
            fs[0] += f;
            fs[1] += 1.0;
        }
    }

    fn average_height(m: &Mesher, kind: FluidKind, n: f32, a: f32, b: f32, diag: [i32; 3]) -> f32 {
        if a >= 1.0 || b >= 1.0 {
            return 1.0;
        }
        let mut fs = [0.0f32; 2];
        if a > 0.0 || b > 0.0 {
            let f = height(m, kind, diag);
            if f >= 1.0 {
                return 1.0;
            }
            add_weighted(&mut fs, f);
        }
        add_weighted(&mut fs, n);
        add_weighted(&mut fs, a);
        add_weighted(&mut fs, b);
        fs[0] / fs[1]
    }

    /// Whether a face of a box of this height is hidden by `neighbour`'s occlusion shape
    /// (`isFaceOccludedByState`).
    fn occluded_by(neighbour: BlockState, d: Dir, height: f32) -> bool {
        if !neighbour.has_render_flag(render_flags::CAN_OCCLUDE) {
            return false;
        }
        let theirs = neighbour.face_mask(d.opposite() as usize);
        // Our face: the whole 1x1 for up/down, the cells below `height` for the sides. Bit
        // `c * 16 + b` has b along the face's first other axis, which is y for east/west faces.
        let a = axis_of(d);
        (0..256).all(|bit| {
            let row = if a == 0 { bit % 16 } else { bit / 16 };
            let inside = a == 1 || (row as f32 + 0.5) / 16.0 < height;
            !inside || theirs[bit >> 3] >> (bit & 7) & 1 != 0
        })
    }

    /// `LiquidBlockRenderer.getLightColor`: the brighter of this block and the one above, per
    /// channel.
    fn light(m: &Mesher, p: [i32; 3]) -> u32 {
        let i = m.light_at(p);
        let j = m.light_at(step(p, Dir::Up));
        (i & 0xFF).max(j & 0xFF) | (i >> 16 & 0xFF).max(j >> 16 & 0xFF) << 16
    }

    pub(super) fn tesselate(m: &mut Mesher, state: BlockState, p: [i32; 3], fl: Fluid) {
        let lava = fl.kind == FluidKind::Lava;
        let sprites = if lava {
            m.models.lava_sprites
        } else {
            m.models.water_sprites
        };
        let color = if lava {
            0xFFFFFF
        } else {
            m.tint(WATER, p[0], p[1], p[2])
        };
        let (r, g, b) = (
            (color >> 16 & 255) as f32 / 255.0,
            (color >> 8 & 255) as f32 / 255.0,
            (color & 255) as f32 / 255.0,
        );
        let layer = if lava {
            Layer::Solid
        } else {
            Layer::Translucent
        };
        let around = Dir::ALL.map(|d| m.state(step(p, d)));
        let nb = |d: Dir| around[d as usize];
        let self_occludes = |d: Dir| occluded_by(state, d.opposite(), 1.0);
        let render = |d: Dir| !self_occludes(d) && !same(nb(d).fluid(), fl.kind);
        let up = !same(nb(Dir::Up).fluid(), fl.kind);
        let down = render(Dir::Down) && !occluded_by(nb(Dir::Down), Dir::Down, 0.8888889);
        let sides = [
            render(Dir::North),
            render(Dir::South),
            render(Dir::West),
            render(Dir::East),
        ];
        if !(up || down || sides.iter().any(|s| *s)) {
            return;
        }
        let ca = m.env.constant_ambient;
        let (sd, su, sn, sw) = (
            shade(Dir::Down, true, ca),
            shade(Dir::Up, true, ca),
            shade(Dir::North, true, ca),
            shade(Dir::West, true, ca),
        );
        let kind = fl.kind;
        let n0 = height(m, kind, p);
        let (mut ne, mut nw, mut se, mut sw_) = (1.0f32, 1.0, 1.0, 1.0);
        if n0 < 1.0 {
            let hn = height(m, kind, step(p, Dir::North));
            let hs = height(m, kind, step(p, Dir::South));
            let he = height(m, kind, step(p, Dir::East));
            let hw = height(m, kind, step(p, Dir::West));
            ne = average_height(m, kind, n0, hn, he, step(step(p, Dir::North), Dir::East));
            nw = average_height(m, kind, n0, hn, hw, step(step(p, Dir::North), Dir::West));
            se = average_height(m, kind, n0, hs, he, step(step(p, Dir::South), Dir::East));
            sw_ = average_height(m, kind, n0, hs, hw, step(step(p, Dir::South), Dir::West));
        }
        let (x, y, z) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let bottom = if down { 0.001f32 } else { 0.0 };
        let list = quad_list(layer);
        let rgb = |k: f32| {
            [
                (k * r * 255.0) as i32 as u8,
                (k * g * 255.0) as i32 as u8,
                (k * b * 255.0) as i32 as u8,
            ]
        };
        let still = m.models.atlas.sprites[sprites[0] as usize];
        let flow = m.models.atlas.sprites[sprites[1] as usize];
        if up && !occluded_by(nb(Dir::Up), Dir::Up, nw.min(sw_).min(se.min(ne))) {
            nw -= 0.001;
            sw_ -= 0.001;
            se -= 0.001;
            ne -= 0.001;
            let o = m.origin;
            let v = mc_physics::collision::fluid_flow(
                &Around(m),
                [o[0] + p[0], o[1] + p[1], o[2] + p[2]],
                &fl,
            );
            let (rect, uv) = if v[0] == 0.0 && v[2] == 0.0 {
                (still, [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]])
            } else {
                let ah = (v[2].atan2(v[0]) as f32) - std::f32::consts::FRAC_PI_2;
                let (ai, aj) = (
                    mc_physics::mth::sin(ah) * 0.25,
                    mc_physics::mth::cos(ah) * 0.25,
                );
                // Sprite coordinates are 0..16 pixels; ours are 0..1 of the sprite.
                let t = |c: f32| (8.0 + c * 16.0) / 16.0;
                (
                    flow,
                    [
                        [t(-aj - ai), t(-aj + ai)],
                        [t(-aj + ai), t(aj + ai)],
                        [t(aj + ai), t(aj - ai)],
                        [t(aj - ai), t(-aj - ai)],
                    ],
                )
            };
            let l = light(m, p);
            let c = rgb(su);
            let corners = [
                [x, y + nw, z],
                [x, y + sw_, z + 1.0],
                [x + 1.0, y + se, z + 1.0],
                [x + 1.0, y + ne, z],
            ];
            for i in 0..4 {
                m.vertex(list, rect, corners[i], uv[i], c, l, false);
            }
            if backward_up_face(m, step(p, Dir::Up), kind) {
                for i in [0, 3, 2, 1] {
                    m.vertex(list, rect, corners[i], uv[i], c, l, false);
                }
            }
        }
        if down {
            let l = light(m, step(p, Dir::Down));
            let c = rgb(sd);
            let corners = [
                [x, y + bottom, z + 1.0],
                [x, y + bottom, z],
                [x + 1.0, y + bottom, z],
                [x + 1.0, y + bottom, z + 1.0],
            ];
            let uv = [[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
            for i in 0..4 {
                m.vertex(list, still, corners[i], uv[i], c, l, false);
            }
        }
        let l = light(m, p);
        // Direction.Plane.HORIZONTAL order: north, east, south, west.
        for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
            let e = 0.001f32;
            let (h0, h1, x0, x1, z0, z1, draw) = match d {
                Dir::North => (nw, ne, x, x + 1.0, z + e, z + e, sides[0]),
                Dir::South => (se, sw_, x + 1.0, x, z + 1.0 - e, z + 1.0 - e, sides[1]),
                Dir::West => (sw_, nw, x + e, x + e, z + 1.0, z, sides[2]),
                _ => (ne, se, x + 1.0 - e, x + 1.0 - e, z, z + 1.0, sides[3]),
            };
            if !draw || occluded_by(nb(d), d, h0.max(h1)) {
                continue;
            }
            let mut rect = flow;
            let mut overlay = false;
            if !lava {
                let name = nb(d).name();
                if is_overlay_neighbour(name) {
                    rect = m.models.atlas.sprites[m.models.water_overlay as usize];
                    overlay = true;
                }
            }
            // Both sprites map u 0..8 and v from the surface down to 8 (of 16): half the sprite.
            let span = 0.5;
            let (v0, v1, vb) = ((1.0 - h0) * span, (1.0 - h1) * span, span);
            let k = su * if axis_of(d) == 2 { sn } else { sw };
            let c = rgb(k);
            let corners = [
                [x0, y + h0, z0],
                [x1, y + h1, z1],
                [x1, y + bottom, z1],
                [x0, y + bottom, z0],
            ];
            let uv = [[0.0, v0], [span, v1], [span, vb], [0.0, vb]];
            for i in 0..4 {
                m.vertex(list, rect, corners[i], uv[i], c, l, false);
            }
            if !overlay {
                for i in [3, 2, 1, 0] {
                    m.vertex(list, rect, corners[i], uv[i], c, l, false);
                }
            }
        }
    }

    /// Glass, ice, slime, honey (`HalfTransparentBlock`) and leaves show the water overlay.
    fn is_overlay_neighbour(name: &str) -> bool {
        name.ends_with("glass")
            || name.ends_with("_leaves")
            || matches!(
                name,
                "ice" | "packed_ice" | "blue_ice" | "frosted_ice" | "slime_block" | "honey_block"
            )
    }

    /// `FluidState.shouldRenderBackwardUpFace`: some block around the one above isn't this
    /// fluid and doesn't render solid.
    fn backward_up_face(m: &Mesher, above: [i32; 3], kind: FluidKind) -> bool {
        for dx in -1..=1 {
            for dz in -1..=1 {
                let q = [above[0] + dx, above[1], above[2] + dz];
                let s = m.state(q);
                if !same(s.fluid(), kind) && !s.has_render_flag(render_flags::SOLID_RENDER) {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_corner_table_matches_models() {
        for d in Dir::ALL {
            let bits = crate::models::face_corners(d)
                .iter()
                .enumerate()
                .map(|(c, p)| (p[0] as u32 | (p[1] as u32) << 1 | (p[2] as u32) << 2) << (3 * c))
                .sum::<u32>();
            assert_eq!(FACE_CORNERS[d as usize], bits, "{d:?}");
        }
    }

    /// A packed face expands to the same quad the unpacked mesher emitted for the rectangle.
    #[test]
    fn expanded_faces_match_reference_geometry() {
        for d in Dir::ALL {
            let a = axis_of(d);
            let (ba, ca) = other_axes(a);
            let (ua, uf, va, vf) = canonical(d);
            for &(s, i, j, w, h) in &[
                (0, 0, 0, 1, 1),
                (15, 3, 7, 5, 9),
                (7, 15, 0, 1, 16),
                (2, 0, 15, 16, 1),
            ] {
                let (pos, uv) = expand_face(&FaceQuad([
                    pack_face(d, s, i, j, w, h, true, 0),
                    0,
                    0,
                    0,
                    0,
                ]));
                let mut lo = [0.0f32; 3];
                let mut hi = [0.0f32; 3];
                let plane = s as f32 + if positive(d) { 1.0 } else { 0.0 };
                lo[a] = plane;
                hi[a] = plane;
                lo[ba] = i as f32;
                hi[ba] = (i + w) as f32;
                lo[ca] = j as f32;
                hi[ca] = (j + h) as f32;
                let want = crate::models::face_corners(d).map(|c| {
                    std::array::from_fn::<f32, 3, _>(|ax| if c[ax] { hi[ax] } else { lo[ax] })
                });
                let want_uv = want.map(|p| {
                    [
                        if uf { hi[ua] - p[ua] } else { p[ua] - lo[ua] },
                        if vf { hi[va] - p[va] } else { p[va] - lo[va] },
                    ]
                });
                assert_eq!(pos, want, "{d:?} {s} {i} {j} {w} {h}");
                assert_eq!(uv, want_uv, "{d:?}");
            }
        }
    }

    #[test]
    fn light_blending_matches_vanilla() {
        // Sky 15 / block 0 everywhere but one dark corner (0): the zero takes the centre's value.
        let full = 0xF0_0000;
        assert_eq!(blend4(0, full, full, full), full);
        // Mixed: sky 15, 15, 7, 15 -> (240 * 3 + 112) / 4 = 208.
        assert_eq!(blend4(full, full, 0x70_0000, full) >> 16, 208);
        assert_eq!(blend_weighted([0xF0_0010; 4], [0.25; 4]), 0xF0_0010);
    }

    #[test]
    fn biome_zoom_is_deterministic_and_local() {
        // With seed 0 every lookup lands in one of the 8 surrounding quarts.
        for (x, y, z) in [(0, 64, 0), (17, 3, -5), (-33, -64, 100)] {
            let q = zoomed_quart(0, x, y, z);
            let base = [(x - 2) >> 2, (y - 2) >> 2, (z - 2) >> 2];
            for a in 0..3 {
                assert!(q[a] == base[a] || q[a] == base[a] + 1, "{x} {y} {z}: {q:?}");
            }
            assert_eq!(q, zoomed_quart(0, x, y, z));
        }
    }

    #[test]
    fn section_visibility() {
        let see = |v: u64, a: Dir, b: Dir| v >> (a as u64 * 6 + b as u64) & 1 != 0;
        // Nearly empty and completely solid sections.
        assert_eq!(visibility(|_, _, _| false), ALL_VISIBLE);
        assert_eq!(visibility(|_, _, _| true), 0);
        // A solid floor at y = 8: the top and bottom are cut apart, the sides still connect
        // through the open rows above and below it.
        let v = visibility(|_, y, _| y == 8);
        assert!(!see(v, Dir::Up, Dir::Down));
        assert!(
            see(v, Dir::Up, Dir::North)
                && see(v, Dir::Down, Dir::East)
                && see(v, Dir::West, Dir::East)
        );
        // A solid section with a vertical shaft: only up and down see each other.
        let v = visibility(|x, _, z| !(x == 7 && z == 7));
        assert!(
            see(v, Dir::Up, Dir::Down)
                && !see(v, Dir::Up, Dir::North)
                && !see(v, Dir::West, Dir::East)
        );
    }

    #[test]
    fn nether_shades_evenly() {
        assert_eq!(shade(Dir::Down, true, false), 0.5);
        assert_eq!(shade(Dir::Down, true, true), 0.9);
        assert_eq!(shade(Dir::North, true, true), 0.8);
        assert_eq!(shade(Dir::Up, false, true), 0.9);
    }
}
