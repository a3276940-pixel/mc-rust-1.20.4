//! Section meshing: face culling against occluding neighbours, greedy merging of full block
//! faces, per-face light from the server's light data, biome tints and fluids.
//!
//! Two output formats keep GPU memory small: greedy-merged full faces become a 12-byte
//! [`FaceQuad`] the vertex shader expands, everything else (plants, overlays, partial
//! elements, fluids) is four 16-byte [`QuadVertex`]es. Light is stored as levels and turned
//! into brightness on the GPU, so the lightmap can change without remeshing.

use crate::atlas::Layer;
use crate::models::{BakedQuad, Dir, Fluid, Tint};
use crate::BlockModels;
use mc_world::store::N;
use mc_world::Neighborhood;

/// A greedy-merged rectangle of full block faces (12 bytes).
///
/// - word 0: `x | y << 4 | z << 8 | (w - 1) << 12 | (h - 1) << 16 | dir << 20 | light << 24`,
///   where (x, y, z) is the section-local minimum cell, `w`/`h` the extent along the face's
///   first/second other axis (x before y before z), `dir` the [`Dir`] and `light`
///   `sky << 4 | block`;
/// - word 1: colour (tint × face shade) as `0xRRGGBB`;
/// - word 2: atlas cell index.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FaceQuad(pub [u32; 3]);

/// Vertex of a quad that isn't a mergeable full face (16 bytes). Positions are section-local
/// blocks stored as `(p + 8) * 256`; `uv` is in sprite tiles × 256 (the shader repeats it);
/// `tile` is the atlas cell index; `color` is tint × face shade with the light
/// (`sky << 4 | block`) in alpha.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuadVertex {
    pub pos: [u16; 3],
    pub tile: u16,
    pub uv: [u16; 2],
    pub color: [u8; 4],
}

const _: () =
    assert!(std::mem::size_of::<FaceQuad>() == 12 && std::mem::size_of::<QuadVertex>() == 16);

pub struct SectionMesh {
    /// (chunk x, section y, chunk z), section y being block y >> 4.
    pub key: (i32, i32, i32),
    /// Merged faces for the solid and cutout layers.
    pub faces: [Vec<FaceQuad>; 2],
    /// Other quads (4 vertices each) per layer, indexed by `Layer as usize`.
    pub quads: [Vec<QuadVertex>; 3],
}

impl SectionMesh {
    pub fn quad_count(&self) -> usize {
        self.faces.iter().map(Vec::len).sum::<usize>()
            + self.quads.iter().map(|l| l.len() / 4).sum::<usize>()
    }
}

/// Grass, foliage and water colour per biome id.
pub type BiomeColors = Vec<[u32; 3]>;

#[inline]
fn idx(x: usize, y: usize, z: usize) -> usize {
    (y * N + z) * N + x
}

/// Vanilla-like lightmap at noon with the default gamma (0.5). The world shader has the same
/// function.
pub fn brightness(level: u8) -> f32 {
    let f = level.min(15) as f32 / 15.0;
    let b = f / (4.0 - 3.0 * f);
    let b = b * 0.96 + 0.04;
    let boosted = 1.0 - (1.0 - b).powi(4);
    (b + (boosted - b) * 0.5).clamp(0.0, 1.0)
}

fn mul_color(rgb: u32, k: f32) -> u32 {
    let c = |s: u32| (((rgb >> s) & 0xFF) as f32 * k).round().clamp(0.0, 255.0) as u32;
    c(16) << 16 | c(8) << 8 | c(0)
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

fn other_axes(a: usize) -> (usize, usize) {
    match a {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

/// Light byte for a face: the brighter of the block's and its face neighbour's levels.
fn face_light(n: &Neighborhood, i: usize, j: usize) -> u8 {
    n.sky[i].max(n.sky[j]).min(15) << 4 | n.block_light[i].max(n.block_light[j]).min(15)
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
        let (lo, hi) = q.pos.iter().fold((f32::MAX, f32::MIN), |(l, h), p| {
            (l.min(p[ax]), h.max(p[ax]))
        });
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

#[derive(Default)]
struct Builder {
    faces: [Vec<FaceQuad>; 2],
    quads: [Vec<QuadVertex>; 3],
}

impl Builder {
    fn push(
        &mut self,
        layer: Layer,
        sprite: u16,
        pos: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        color: u32,
        light: u8,
    ) {
        let rgba = [(color >> 16) as u8, (color >> 8) as u8, color as u8, light];
        for i in 0..4 {
            self.quads[layer as usize].push(QuadVertex {
                pos: pos[i].map(|c| ((c + 8.0) * 256.0).round().clamp(0.0, 65535.0) as u16),
                tile: sprite,
                uv: uv[i].map(|c| (c * 256.0).round().clamp(0.0, 65535.0) as u16),
                color: rgba,
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FaceKey {
    sprite: u16,
    layer: Layer,
    color: u32,
    light: u8,
}

/// Mesh one section. `n` is the section plus a one-block border.
pub fn mesh_section(
    models: &BlockModels,
    n: &Neighborhood,
    colors: &[[u32; 3]],
    key: (i32, i32, i32),
) -> SectionMesh {
    let mut b = Builder::default();
    // Greedy masks: per face direction, per slice along its axis, 16x16 cells.
    let mut masks: Vec<Option<FaceKey>> = vec![None; 6 * 16 * 256];

    for y in 1..17 {
        for z in 1..17 {
            for x in 1..17 {
                let i = idx(x, y, z);
                let id = n.blocks[i] as usize;
                let Some(state) = models.states.get(id) else {
                    continue;
                };
                let biome = n.biomes[(z - 1) * 16 + (x - 1)] as usize;
                let biome_colors = colors
                    .get(biome)
                    .copied()
                    .unwrap_or([0x91BD59, 0x77AB2F, 0x3F76E4]);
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
                        let j = idx(
                            (x as i32 + nn[0]) as usize,
                            (y as i32 + nn[1]) as usize,
                            (z as i32 + nn[2]) as usize,
                        );
                        if models.occludes[n.blocks[j] as usize] & c.opposite().bit() != 0 {
                            continue;
                        }
                    }
                    let fn_ = q.face.normal();
                    let j = idx(
                        (x as i32 + fn_[0]) as usize,
                        (y as i32 + fn_[1]) as usize,
                        (z as i32 + fn_[2]) as usize,
                    );
                    let light = face_light(n, i, j);
                    let shade = if q.shade { q.face.shade() } else { 1.0 };
                    let rgb = if q.tint { tint_rgb } else { 0xFFFFFF };
                    let color = mul_color(rgb, shade);
                    let layer = models.atlas.layers[q.sprite as usize];
                    if layer != Layer::Translucent && is_simple_face(q) {
                        let a = axis_of(q.face);
                        let local = [x - 1, y - 1, z - 1];
                        let (ba, ca) = other_axes(a);
                        let slot =
                            (q.face as usize * 16 + local[a]) * 256 + local[ca] * 16 + local[ba];
                        // One mergeable face per cell; a second one (e.g. the grass side overlay) is
                        // emitted on its own below.
                        if masks[slot].is_none() {
                            masks[slot] = Some(FaceKey {
                                sprite: q.sprite,
                                layer,
                                color,
                                light,
                            });
                            continue;
                        }
                    }
                    let off = [(x - 1) as f32, (y - 1) as f32, (z - 1) as f32];
                    let pos = q.pos.map(|p| [p[0] + off[0], p[1] + off[1], p[2] + off[2]]);
                    b.push(layer, q.sprite, pos, q.uv, color, light);
                }
                if let Some((fluid, level)) = state.fluid {
                    mesh_fluid(&mut b, n, models, (x, y, z), fluid, level, biome_colors[2]);
                }
            }
        }
    }
    greedy(&mut b, &masks);
    SectionMesh {
        key,
        faces: b.faces,
        quads: b.quads,
    }
}

fn greedy(b: &mut Builder, masks: &[Option<FaceKey>]) {
    for d in Dir::ALL {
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
                    b.faces[key.layer as usize].push(FaceQuad([
                        pack_face(d, s, i, j, w, h, key.light),
                        key.color,
                        key.sprite as u32,
                    ]));
                    i += w;
                }
            }
        }
    }
}

/// Word 0 of a [`FaceQuad`]: slice `s` along the face axis, start (`i`, `j`) and extent
/// (`w`, `h`) along the two other axes.
fn pack_face(d: Dir, s: usize, i: usize, j: usize, w: usize, h: usize, light: u8) -> u32 {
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
        | (light as u32) << 24
}

/// Fluid height for a level (vanilla: 8/9 for sources and falling fluid, less as it spreads).
fn fluid_height(level: u8) -> f32 {
    if level >= 8 {
        8.0 / 9.0
    } else {
        (8 - level) as f32 / 9.0
    }
}

fn mesh_fluid(
    b: &mut Builder,
    n: &Neighborhood,
    models: &BlockModels,
    (x, y, z): (usize, usize, usize),
    fluid: Fluid,
    level: u8,
    water_rgb: u32,
) {
    let same = |i: usize| {
        models
            .states
            .get(n.blocks[i] as usize)
            .and_then(|s| s.fluid)
            .is_some_and(|(f, _)| f == fluid)
    };
    let (sprite, layer, rgb) = match fluid {
        Fluid::Water => (models.water_sprite, Layer::Translucent, water_rgb),
        Fluid::Lava => (models.lava_sprite, Layer::Solid, 0xFFFFFF),
    };
    let i = idx(x, y, z);
    let above = idx(x, y + 1, z);
    let h = if same(above) {
        1.0
    } else {
        fluid_height(level)
    };
    let off = [(x - 1) as f32, (y - 1) as f32, (z - 1) as f32];
    for d in Dir::ALL {
        let nn = d.normal();
        let j = idx(
            (x as i32 + nn[0]) as usize,
            (y as i32 + nn[1]) as usize,
            (z as i32 + nn[2]) as usize,
        );
        if same(j)
            || (d != Dir::Up && models.occludes[n.blocks[j] as usize] & d.opposite().bit() != 0)
        {
            continue;
        }
        if d == Dir::Up && h >= 1.0 {
            continue;
        }
        let corners = crate::models::face_corners(d);
        let pos = corners.map(|c| {
            [
                off[0] + c[0] as u8 as f32,
                off[1] + if c[1] { h } else { 0.0 },
                off[2] + c[2] as u8 as f32,
            ]
        });
        let v_top = if d == Dir::Up || d == Dir::Down {
            0.0
        } else {
            1.0 - h
        };
        let uv = [[0.0, v_top], [0.0, 1.0], [1.0, 1.0], [1.0, v_top]];
        // Lava is fully bright.
        let light = if fluid == Fluid::Lava {
            0xFF
        } else {
            face_light(n, i, j)
        };
        b.push(layer, sprite, pos, uv, mul_color(rgb, d.shade()), light);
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
                let (pos, uv) = expand_face(&FaceQuad([pack_face(d, s, i, j, w, h, 0xA7), 0, 0]));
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
}
