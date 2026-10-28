//! Section meshing: face culling against occluding neighbours, greedy merging of full block
//! faces, per-face light from the server's light data, biome tints and fluids.

use crate::atlas::Layer;
use crate::models::{BakedQuad, Dir, Fluid, Tint};
use crate::BlockModels;
use mc_world::store::N;
use mc_world::Neighborhood;

/// Compact vertex (20 bytes). Positions are section-local blocks stored as `(p + 8) * 256`;
/// `uv` is in sprite tiles × 256 (it may exceed one tile on greedy-merged faces, the shader
/// repeats it); `tile` is the atlas cell.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldVertex {
    pub pos: [u16; 4],
    pub uv: [u16; 2],
    pub tile: [u16; 2],
    pub color: [u8; 4],
}

pub struct SectionMesh {
    /// (chunk x, section y, chunk z), section y being block y >> 4.
    pub key: (i32, i32, i32),
    /// Quads per layer (4 vertices each), indexed by `Layer as usize`.
    pub layers: [Vec<WorldVertex>; 3],
}

impl SectionMesh {
    pub fn quads(&self) -> usize {
        self.layers.iter().map(|l| l.len() / 4).sum()
    }
}

/// Grass, foliage and water colour per biome id.
pub type BiomeColors = Vec<[u32; 3]>;

#[inline]
fn idx(x: usize, y: usize, z: usize) -> usize {
    (y * N + z) * N + x
}

/// Vanilla-like lightmap at noon with the default gamma (0.5).
fn brightness(level: u8) -> f32 {
    let f = level.min(15) as f32 / 15.0;
    let b = f / (4.0 - 3.0 * f);
    let b = b * 0.96 + 0.04;
    let boosted = 1.0 - (1.0 - b).powi(4);
    (b + (boosted - b) * 0.5).clamp(0.0, 1.0)
}

fn mul_color(rgb: u32, k: f32) -> [u8; 4] {
    let c = |s: u32| (((rgb >> s) & 0xFF) as f32 * k).round().clamp(0.0, 255.0) as u8;
    [c(16), c(8), c(0), 255]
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

const EPS: f32 = 1e-4;

/// A full unit face on the block boundary with vanilla's default UV layout: mergeable.
fn is_simple_face(q: &BakedQuad) -> bool {
    let a = axis_of(q.face);
    let plane = if positive(q.face) { 1.0 } else { 0.0 };
    if q.pos.iter().any(|p| (p[a] - plane).abs() > EPS) {
        return false;
    }
    for ax in 0..3 {
        if ax == a {
            continue;
        }
        let (lo, hi) = q.pos.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[ax]), h.max(p[ax])));
        if lo.abs() > EPS || (hi - 1.0).abs() > EPS {
            return false;
        }
    }
    let (ua, uf, va, vf) = canonical(q.face);
    q.pos.iter().zip(q.uv.iter()).all(|(p, uv)| {
        let u = if uf { 1.0 - p[ua] } else { p[ua] };
        let v = if vf { 1.0 - p[va] } else { p[va] };
        (u - uv[0]).abs() < EPS && (v - uv[1]).abs() < EPS
    })
}

struct Builder<'a> {
    models: &'a BlockModels,
    layers: [Vec<WorldVertex>; 3],
}

impl Builder<'_> {
    fn push(&mut self, layer: Layer, sprite: u16, pos: [[f32; 3]; 4], uv: [[f32; 2]; 4], color: [u8; 4]) {
        let (tx, ty) = self.models.atlas.cell(sprite);
        let out = &mut self.layers[layer as usize];
        for i in 0..4 {
            let p = pos[i].map(|c| ((c + 8.0) * 256.0).round().clamp(0.0, 65535.0) as u16);
            out.push(WorldVertex {
                pos: [p[0], p[1], p[2], 0],
                uv: [(uv[i][0] * 256.0).round().clamp(0.0, 65535.0) as u16, (uv[i][1] * 256.0).round().clamp(0.0, 65535.0) as u16],
                tile: [tx, ty],
                color,
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FaceKey {
    sprite: u16,
    layer: Layer,
    color: [u8; 4],
}

/// Mesh one section. `n` is the section plus a one-block border.
pub fn mesh_section(models: &BlockModels, n: &Neighborhood, colors: &[[u32; 3]], key: (i32, i32, i32)) -> SectionMesh {
    let mut b = Builder { models, layers: Default::default() };
    // Greedy masks: per face direction, per slice along its axis, 16x16 cells.
    let mut masks: Vec<Option<FaceKey>> = vec![None; 6 * 16 * 256];
    let light_at = |i: usize| n.sky[i].max(n.block_light[i]);

    for y in 1..17 {
        for z in 1..17 {
            for x in 1..17 {
                let i = idx(x, y, z);
                let id = n.blocks[i] as usize;
                let Some(state) = models.states.get(id) else { continue };
                let biome = n.biomes[(z - 1) * 16 + (x - 1)] as usize;
                let biome_colors = colors.get(biome).copied().unwrap_or([0x91BD59, 0x77AB2F, 0x3F76E4]);
                let tint_rgb = match models.tints[id] {
                    Tint::None => 0xFFFFFF,
                    Tint::Grass => biome_colors[0],
                    Tint::Foliage => biome_colors[1],
                    Tint::Water => biome_colors[2],
                    Tint::Fixed(c) => c,
                };
                for q in &state.quads {
                    if let Some(c) = q.cull {
                        let nn = c.normal();
                        let j = idx((x as i32 + nn[0]) as usize, (y as i32 + nn[1]) as usize, (z as i32 + nn[2]) as usize);
                        if models.occludes[n.blocks[j] as usize] & c.opposite().bit() != 0 {
                            continue;
                        }
                    }
                    let fn_ = q.face.normal();
                    let j = idx((x as i32 + fn_[0]) as usize, (y as i32 + fn_[1]) as usize, (z as i32 + fn_[2]) as usize);
                    let light = brightness(light_at(i).max(light_at(j)));
                    let shade = if q.shade { q.face.shade() } else { 1.0 };
                    let rgb = if q.tint { tint_rgb } else { 0xFFFFFF };
                    let color = mul_color(rgb, light * shade);
                    let layer = models.atlas.layers[q.sprite as usize];
                    if layer != Layer::Translucent && is_simple_face(q) {
                        let a = axis_of(q.face);
                        let local = [x - 1, y - 1, z - 1];
                        let (ba, ca) = other_axes(a);
                        let slot = (q.face as usize * 16 + local[a]) * 256 + local[ca] * 16 + local[ba];
                        // One mergeable face per cell; a second one (e.g. the grass side overlay) is
                        // emitted on its own below.
                        if masks[slot].is_none() {
                            masks[slot] = Some(FaceKey { sprite: q.sprite, layer, color });
                            continue;
                        }
                    }
                    let off = [(x - 1) as f32, (y - 1) as f32, (z - 1) as f32];
                    let pos = q.pos.map(|p| [p[0] + off[0], p[1] + off[1], p[2] + off[2]]);
                    b.push(layer, q.sprite, pos, q.uv, color);
                }
                if let Some((fluid, level)) = state.fluid {
                    mesh_fluid(&mut b, n, models, (x, y, z), fluid, level, biome_colors[2], &light_at);
                }
            }
        }
    }
    greedy(&mut b, &masks);
    SectionMesh { key, layers: b.layers }
}

fn other_axes(a: usize) -> (usize, usize) {
    match a {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

fn greedy(b: &mut Builder, masks: &[Option<FaceKey>]) {
    for d in Dir::ALL {
        let a = axis_of(d);
        let (ba, ca) = other_axes(a);
        let (ua, uf, va, vf) = canonical(d);
        for s in 0..16 {
            let base = (d as usize * 16 + s) * 256;
            let mut used = [false; 256];
            for j in 0..16 {
                let mut i = 0;
                while i < 16 {
                    let k = j * 16 + i;
                    let Some(key) = masks[base + k].filter(|_| !used[k]) else {
                        i += 1;
                        continue;
                    };
                    // Grow along i, then along j while the whole row matches.
                    let mut w = 1;
                    while i + w < 16 && !used[k + w] && masks[base + k + w] == Some(key) {
                        w += 1;
                    }
                    let mut h = 1;
                    'rows: while j + h < 16 {
                        for t in 0..w {
                            let kk = (j + h) * 16 + i + t;
                            if used[kk] || masks[base + kk] != Some(key) {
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
                    // Rectangle bounds in section-local block coordinates.
                    let mut lo = [0.0f32; 3];
                    let mut hi = [0.0f32; 3];
                    let plane = s as f32 + if positive(d) { 1.0 } else { 0.0 };
                    lo[a] = plane;
                    hi[a] = plane;
                    lo[ba] = i as f32;
                    hi[ba] = (i + w) as f32;
                    lo[ca] = j as f32;
                    hi[ca] = (j + h) as f32;
                    let corners = crate::models::face_corners(d);
                    let pos = corners.map(|c| std::array::from_fn(|ax| if c[ax] { hi[ax] } else { lo[ax] }));
                    let uv = pos.map(|p: [f32; 3]| {
                        let u = if uf { hi[ua] - p[ua] } else { p[ua] - lo[ua] };
                        let v = if vf { hi[va] - p[va] } else { p[va] - lo[va] };
                        [u, v]
                    });
                    b.push(key.layer, key.sprite, pos, uv, key.color);
                    i += w;
                }
            }
        }
    }
}

/// Fluid height for a level (vanilla: 8/9 for sources and falling fluid, less as it spreads).
fn fluid_height(level: u8) -> f32 {
    if level >= 8 {
        8.0 / 9.0
    } else {
        (8 - level) as f32 / 9.0
    }
}

#[allow(clippy::too_many_arguments)]
fn mesh_fluid(
    b: &mut Builder,
    n: &Neighborhood,
    models: &BlockModels,
    (x, y, z): (usize, usize, usize),
    fluid: Fluid,
    level: u8,
    water_rgb: u32,
    light_at: &dyn Fn(usize) -> u8,
) {
    let same = |i: usize| models.states.get(n.blocks[i] as usize).and_then(|s| s.fluid).is_some_and(|(f, _)| f == fluid);
    let (sprite, layer, rgb) = match fluid {
        Fluid::Water => (models.water_sprite, Layer::Translucent, water_rgb),
        Fluid::Lava => (models.lava_sprite, Layer::Solid, 0xFFFFFF),
    };
    let i = idx(x, y, z);
    let above = idx(x, y + 1, z);
    let h = if same(above) { 1.0 } else { fluid_height(level) };
    let off = [(x - 1) as f32, (y - 1) as f32, (z - 1) as f32];
    let lava_light = |l: u8| if fluid == Fluid::Lava { 15 } else { l };
    for d in Dir::ALL {
        let nn = d.normal();
        let j = idx((x as i32 + nn[0]) as usize, (y as i32 + nn[1]) as usize, (z as i32 + nn[2]) as usize);
        if same(j) || (d != Dir::Up && models.occludes[n.blocks[j] as usize] & d.opposite().bit() != 0) {
            continue;
        }
        if d == Dir::Up && h >= 1.0 {
            continue;
        }
        let corners = crate::models::face_corners(d);
        let pos = corners.map(|c| [off[0] + c[0] as u8 as f32, off[1] + if c[1] { h } else { 0.0 }, off[2] + c[2] as u8 as f32]);
        let v_top = if d == Dir::Up || d == Dir::Down { 0.0 } else { 1.0 - h };
        let uv = [[0.0, v_top], [0.0, 1.0], [1.0, 1.0], [1.0, v_top]];
        let light = brightness(lava_light(light_at(i).max(light_at(j))));
        b.push(layer, sprite, pos, uv, mul_color(rgb, light * d.shade()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightmap_is_monotonic() {
        let mut last = 0.0;
        for l in 0..=15 {
            let b = brightness(l);
            assert!(b > last || l == 0, "{l}");
            last = b;
        }
        assert!((brightness(15) - 1.0).abs() < 1e-6);
        assert!(brightness(0) < 0.1);
    }
}
