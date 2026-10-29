//! Items as 3D models for drawing in the hand: block items keep their model's elements, flat
//! items are extruded one pixel deep like vanilla's `ItemModelGenerator`, each posed by the
//! model's `firstperson_righthand` display transform.

use crate::atlas::Layer;
use crate::entity::{apply, mul, rot_x, rot_y, rot_z, scale, shade, translate, EntityVertex, M4};
use crate::items::item_tint;
use crate::models::{Baker, Dir, GuiTransform, ItemModel};
use mc_assets::{Assets, Image};
use mc_world::BlockState;

/// One textured quad in model space (0..1 block units, before the display transform).
#[derive(Clone, Debug, PartialEq)]
pub struct HeldQuad {
    pub pos: [[f32; 3]; 4],
    /// Texture coordinates within `texture` (0..1 over the whole image).
    pub uv: [[f32; 2]; 4],
    /// Texture path under `textures/` ("item/diamond_sword", "block/stone").
    pub texture: String,
    pub normal: [f32; 3],
    /// RGB multiplier (block item tints such as grass).
    pub tint: u32,
}

#[derive(Clone, Debug)]
pub struct HeldModel {
    pub quads: Vec<HeldQuad>,
    /// `display.firstperson_righthand`, translation already in blocks and clamped like
    /// `ItemTransform.Deserializer` (±5 blocks, scale ±4).
    pub transform: GuiTransform,
    /// `display.ground`, likewise.
    pub ground: GuiTransform,
    /// `BakedModel.isGui3d` (`gui_light: side`): dropped copies spread in 3D.
    pub gui3d: bool,
    /// `ItemBlockRenderTypes.getRenderType`: translucent block items blend.
    pub translucent: bool,
}

fn texture_path(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, p)| p)
}

/// The item's hand model, or `None` when its model is missing.
pub fn held_model(assets: &Assets, item: &str) -> Option<HeldModel> {
    let mut baker = Baker::new(assets);
    let (model, pose) = baker.item_model_posed(item)?;
    let clamp = |t: GuiTransform| GuiTransform {
        rotation: t.rotation,
        translation: t.translation.map(|v| (v / 16.0).clamp(-5.0, 5.0)),
        scale: t.scale.map(|v| v.clamp(-4.0, 4.0)),
    };
    let transform = clamp(pose.first_person);
    let ground = clamp(pose.ground);
    let gui3d = pose.gui3d;
    let translucent = BlockState::from_name(item, &[]).is_some_and(|s| {
        crate::render_layers::RENDER_LAYERS
            .iter()
            .any(|(n, l)| *n == s.name() && *l == Layer::Translucent)
    });
    let quads = match model {
        ItemModel::Model { quads, .. } => {
            let tint = item_tint(assets, item);
            let mut sizes = std::collections::HashMap::new();
            quads
                .iter()
                .filter_map(|q| {
                    let id = baker.sprites.get(q.sprite as usize)?;
                    let path = texture_path(id).to_owned();
                    // Animated strips: the first frame is the top square.
                    let frames = *sizes.entry(path.clone()).or_insert_with(|| {
                        assets
                            .texture(&path)
                            .map_or(1.0, |i| (i.height as f32 / i.width as f32).max(1.0))
                    });
                    let n = q.face.normal();
                    Some(HeldQuad {
                        pos: q.pos,
                        uv: q.uv.map(|[u, v]| [u, v / frames]),
                        texture: path,
                        normal: [n[0] as f32, n[1] as f32, n[2] as f32],
                        tint: if q.tint { tint } else { 0xFFFFFF },
                    })
                })
                .collect()
        }
        ItemModel::Flat(layers) => {
            let mut quads = Vec::new();
            for id in &layers {
                let path = texture_path(id);
                if let Some(img) = assets.texture(path) {
                    extrude(&img, path, &mut quads);
                }
            }
            quads
        }
    };
    Some(HeldModel {
        quads,
        transform,
        ground,
        gui3d,
        translucent,
    })
}

/// `ItemModelGenerator`: the sprite as a plate from z 7.5/16 to 8.5/16, with a one-pixel side
/// wherever an opaque pixel borders a transparent one or the edge.
fn extrude(img: &Image, path: &str, out: &mut Vec<HeldQuad>) {
    let w = img.width as usize;
    // Animated strips (compasses, clocks): the first frame.
    let h = (img.height as usize).min(w);
    let frames = img.height as f32 / h as f32;
    let (z0, z1) = (7.5 / 16.0, 8.5 / 16.0);
    let quad = |pos: [[f32; 3]; 4], uv: [[f32; 2]; 4], normal: [f32; 3]| HeldQuad {
        pos,
        uv: uv.map(|[u, v]| [u, v / frames]),
        texture: path.to_owned(),
        normal,
        tint: 0xFFFFFF,
    };
    // Front (south) and back (north), the whole texture; texture v runs down, model y up.
    out.push(quad(
        [
            [0.0, 1.0, z1],
            [0.0, 0.0, z1],
            [1.0, 0.0, z1],
            [1.0, 1.0, z1],
        ],
        [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
        [0.0, 0.0, 1.0],
    ));
    out.push(quad(
        [
            [1.0, 1.0, z0],
            [1.0, 0.0, z0],
            [0.0, 0.0, z0],
            [0.0, 1.0, z0],
        ],
        [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]],
        [0.0, 0.0, -1.0],
    ));
    let opaque = |x: i32, y: i32| {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < h
            && img.rgba[(y as usize * w + x as usize) * 4 + 3] != 0
    };
    let (pw, ph) = (1.0 / w as f32, 1.0 / h as f32);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            if !opaque(x, y) {
                continue;
            }
            // The pixel's square in model space and its texel.
            let (x0, x1) = (x as f32 * pw, (x + 1) as f32 * pw);
            let (y1, y0) = (1.0 - y as f32 * ph, 1.0 - (y + 1) as f32 * ph);
            let uv = [
                [x0, y as f32 * ph],
                [x0, (y + 1) as f32 * ph],
                [x1, (y + 1) as f32 * ph],
                [x1, y as f32 * ph],
            ];
            for dir in [Dir::Up, Dir::Down, Dir::West, Dir::East] {
                let (nx, ny) = match dir {
                    Dir::Up => (x, y - 1),
                    Dir::Down => (x, y + 1),
                    Dir::West => (x - 1, y),
                    _ => (x + 1, y),
                };
                if opaque(nx, ny) {
                    continue;
                }
                let pos = match dir {
                    Dir::Up => [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
                    Dir::Down => [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
                    Dir::West => [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
                    _ => [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
                };
                let n = dir.normal();
                out.push(quad(pos, uv, [n[0] as f32, n[1] as f32, n[2] as f32]));
            }
        }
    }
}

/// `ItemRenderer.render` in the right hand: the display transform (`ItemTransform.apply`),
/// centred on the block, under `m`; triangles go to `out(texture, translucent, vertices)`.
pub fn emit_held(
    model: &HeldModel,
    m: &M4,
    light: [f32; 3],
    out: &mut dyn FnMut(&str, bool, &[EntityVertex]),
) {
    emit_item(model, &model.transform, m, light, out);
}

/// `ItemRenderer.render` with a display transform (hand or ground).
pub fn emit_item(
    model: &HeldModel,
    t: &GuiTransform,
    m: &M4,
    light: [f32; 3],
    out: &mut dyn FnMut(&str, bool, &[EntityVertex]),
) {
    let [rx, ry, rz] = t.rotation.map(f32::to_radians);
    let mut m = mul(
        m,
        &translate(t.translation[0], t.translation[1], t.translation[2]),
    );
    // Quaternionf.rotationXYZ: Rx · Ry · Rz.
    m = mul(&m, &rot_x(rx));
    m = mul(&m, &rot_y(ry));
    m = mul(&m, &rot_z(rz));
    m = mul(&m, &scale(t.scale[0], t.scale[1], t.scale[2]));
    m = mul(&m, &translate(-0.5, -0.5, -0.5));
    let mut verts: Vec<EntityVertex> = Vec::new();
    let mut i = 0;
    while i < model.quads.len() {
        // Consecutive quads with one texture share a batch.
        let texture = &model.quads[i].texture;
        verts.clear();
        while i < model.quads.len() && model.quads[i].texture == *texture {
            let q = &model.quads[i];
            let n = apply(&m, q.normal, 0.0);
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            let k = shade([n[0] / len, n[1] / len, n[2] / len]);
            let c: [u8; 3] = std::array::from_fn(|ch| {
                let tint = ((q.tint >> (16 - 8 * ch)) & 0xFF) as f32 / 255.0;
                (k * light[ch] * tint * 255.0).round().clamp(0.0, 255.0) as u8
            });
            let v: [EntityVertex; 4] = std::array::from_fn(|j| EntityVertex {
                pos: apply(&m, q.pos[j], 1.0),
                uv: q.uv[j],
                color: [c[0], c[1], c[2], 255],
            });
            verts.extend([v[0], v[1], v[2], v[0], v[2], v[3]]);
            i += 1;
        }
        out(texture, model.translucent, &verts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extruded_sprites_get_edges_only_at_borders() {
        // A 2x2 sprite with one transparent pixel: front, back, and 8 side faces (each opaque
        // pixel's sides facing the hole or the edge).
        let img = Image {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 0, 0, 0, //
                255, 0, 0, 255, 255, 0, 0, 255,
            ],
        };
        let mut q = Vec::new();
        extrude(&img, "item/test", &mut q);
        assert_eq!(q.len(), 2 + 8);
        // Every side face is one pixel (half the model) long and 1/16 deep.
        for side in &q[2..] {
            let span: f32 = (0..3)
                .map(|a| {
                    let lo = side.pos.iter().map(|p| p[a]).fold(f32::MAX, f32::min);
                    let hi = side.pos.iter().map(|p| p[a]).fold(f32::MIN, f32::max);
                    hi - lo
                })
                .sum();
            assert!((span - (0.5 + 1.0 / 16.0)).abs() < 1e-5, "{side:?}");
        }
    }
}
