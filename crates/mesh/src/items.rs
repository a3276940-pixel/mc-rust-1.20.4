//! Inventory item icons from the user's jar, rendered once on the CPU into small images: flat
//! items composite their layer textures; block items are drawn in 3D with their model's
//! `display.gui` pose (the familiar isometric cube), with a depth buffer.

use crate::models::{tint_of, BakedQuad, Baker, GuiTransform, ItemModel, Tint};
use mc_assets::{Assets, Image};
use mc_world::BlockState;
use std::collections::HashMap;

/// Size of rendered 3D icons in pixels (they're drawn 16 GUI pixels wide).
pub const ICON_PX: u32 = 64;

/// The icon for an item (by registry name, e.g. "stone"), or `None` if its model is missing.
pub fn item_icon(assets: &Assets, item: &str) -> Option<Image> {
    let mut baker = Baker::new(assets);
    let mut textures = Textures {
        assets,
        cache: HashMap::new(),
    };
    match baker.item_model(item)? {
        ItemModel::Flat(layers) => flat(&mut textures, &layers, item),
        ItemModel::Model { quads, gui } => Some(render_3d(
            &mut textures,
            &baker.sprites,
            &quads,
            gui,
            item_tint(assets, item),
        )),
    }
}

struct Textures<'a> {
    assets: &'a Assets,
    cache: HashMap<String, Option<Image>>,
}

impl Textures<'_> {
    /// A texture by id ("minecraft:block/stone"); animated strips give their first frame.
    fn get(&mut self, id: &str) -> Option<&Image> {
        if !self.cache.contains_key(id) {
            let path = id.split_once(':').map_or(id, |(_, p)| p);
            let img = self.assets.texture(path).map(|mut img| {
                if img.height > img.width {
                    img.rgba.truncate((img.width * img.width * 4) as usize);
                    img.height = img.width;
                }
                img
            });
            self.cache.insert(id.to_owned(), img);
        }
        self.cache.get(id).and_then(Option::as_ref)
    }
}

/// Vanilla `ItemColors` for the items whose icons are tinted.
pub(crate) fn item_tint(assets: &Assets, item: &str) -> u32 {
    let Some(state) = BlockState::from_name(item, &[]) else {
        return 0xFFFFFF;
    };
    match tint_of(state) {
        // GrassColor.get(0.5, 1.0): the grass colormap at temperature 0.5, downfall 1.0.
        Tint::Grass => assets
            .texture("colormap/grass")
            .map(|m| {
                let (x, y) = (
                    ((1.0 - 0.5) * 255.0) as u32,
                    ((1.0 - 1.0 * 0.5) * 255.0) as u32,
                );
                let i = ((y.min(m.height - 1) * m.width + x.min(m.width - 1)) * 4) as usize;
                (m.rgba[i] as u32) << 16 | (m.rgba[i + 1] as u32) << 8 | m.rgba[i + 2] as u32
            })
            .unwrap_or(0x7FB238),
        // FoliageColor.getDefaultColor().
        Tint::Foliage => 0x48B518,
        Tint::Water => 0x3F76E4,
        Tint::Fixed(c) => c,
        Tint::None => 0xFFFFFF,
    }
}

fn flat(textures: &mut Textures, layers: &[String], item: &str) -> Option<Image> {
    let base = textures.get(&layers[0])?.clone();
    let (w, h) = (base.width, base.height);
    let mut out = Image {
        width: w,
        height: h,
        rgba: vec![0; (w * h * 4) as usize],
    };
    for (i, layer) in layers.iter().enumerate() {
        let Some(img) = textures.get(layer) else {
            continue;
        };
        if img.width != w || img.height != h {
            continue;
        }
        // Undyed leather armor is brown (DyeableLeatherItem.DEFAULT_LEATHER_COLOR).
        let tint = if i == 0 && item.starts_with("leather_") {
            0xA06540
        } else {
            0xFFFFFF
        };
        for p in 0..(w * h) as usize {
            let a = img.rgba[p * 4 + 3] as u32;
            if a == 0 {
                continue;
            }
            for c in 0..3 {
                let t = (tint >> (16 - 8 * c)) & 0xFF;
                let src = img.rgba[p * 4 + c] as u32 * t / 255;
                let dst = out.rgba[p * 4 + c] as u32;
                out.rgba[p * 4 + c] = ((src * a + dst * (255 - a)) / 255) as u8;
            }
            out.rgba[p * 4 + 3] = (a + out.rgba[p * 4 + 3] as u32 * (255 - a) / 255) as u8;
        }
    }
    Some(out)
}

type V3 = [f32; 3];

fn rot_x(v: V3, deg: f32) -> V3 {
    let (s, c) = deg.to_radians().sin_cos();
    [v[0], v[1] * c - v[2] * s, v[1] * s + v[2] * c]
}

fn rot_y(v: V3, deg: f32) -> V3 {
    let (s, c) = deg.to_radians().sin_cos();
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

fn rot_z(v: V3, deg: f32) -> V3 {
    let (s, c) = deg.to_radians().sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]]
}

/// `ItemTransform.apply` then `translate(-0.5)`: block coordinates to icon space (x right,
/// y up, z toward the viewer, one unit = the icon's width).
fn pose(p: V3, g: &GuiTransform) -> V3 {
    let v = [
        (p[0] - 0.5) * g.scale[0],
        (p[1] - 0.5) * g.scale[1],
        (p[2] - 0.5) * g.scale[2],
    ];
    // JOML rotationXYZ: z first, then y, then x.
    let v = rot_x(rot_y(rot_z(v, g.rotation[2]), g.rotation[1]), g.rotation[0]);
    [
        v[0] + g.translation[0] / 16.0,
        v[1] + g.translation[1] / 16.0,
        v[2] + g.translation[2] / 16.0,
    ]
}

fn render_3d(
    textures: &mut Textures,
    sprites: &[String],
    quads: &[BakedQuad],
    gui: GuiTransform,
    tint: u32,
) -> Image {
    let n = ICON_PX as usize;
    let s = ICON_PX as f32;
    let mut rgba = vec![0u8; n * n * 4];
    let mut depth = vec![f32::NEG_INFINITY; n * n];
    for q in quads {
        let p = q.pos.map(|p| pose(p, &gui));
        let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let nrm = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let len = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
        if len < 1e-9 || nrm[2] / len <= 1e-4 {
            continue; // Facing away, like vanilla's back-face culling.
        }
        let nrm = nrm.map(|c| c / len);
        // Inventory lighting: the top brightest, then the left face, then the right.
        let shade = if !q.shade || nrm[1] >= nrm[0].abs() {
            1.0
        } else if nrm[0] < 0.0 {
            0.8
        } else {
            0.6
        };
        let color = if q.tint { tint } else { 0xFFFFFF };
        let mul: [f32; 3] =
            std::array::from_fn(|c| ((color >> (16 - 8 * c)) & 0xFF) as f32 / 255.0 * shade);
        let Some(tex) = sprites
            .get(q.sprite as usize)
            .and_then(|id| textures.get(id))
        else {
            continue;
        };
        let screen = p.map(|v| [s / 2.0 + v[0] * s, s / 2.0 - v[1] * s, v[2]]);
        for tri in [[0, 1, 2], [0, 2, 3]] {
            raster(
                &mut rgba,
                &mut depth,
                n,
                tri.map(|i| screen[i]),
                tri.map(|i| q.uv[i]),
                tex,
                mul,
            );
        }
    }
    Image {
        width: ICON_PX,
        height: ICON_PX,
        rgba,
    }
}

fn raster(
    rgba: &mut [u8],
    depth: &mut [f32],
    n: usize,
    p: [[f32; 3]; 3],
    uv: [[f32; 2]; 3],
    tex: &Image,
    mul: [f32; 3],
) {
    let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
        (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
    };
    let area = edge(p[0], p[1], p[2][0], p[2][1]);
    if area.abs() < 1e-9 {
        return;
    }
    let min_x = p
        .iter()
        .map(|v| v[0])
        .fold(f32::MAX, f32::min)
        .floor()
        .max(0.0) as usize;
    let max_x = (p.iter().map(|v| v[0]).fold(f32::MIN, f32::max).ceil() as usize).min(n);
    let min_y = p
        .iter()
        .map(|v| v[1])
        .fold(f32::MAX, f32::min)
        .floor()
        .max(0.0) as usize;
    let max_y = (p.iter().map(|v| v[1]).fold(f32::MIN, f32::max).ceil() as usize).min(n);
    let (tw, th) = (tex.width as f32, tex.height as f32);
    for y in min_y..max_y {
        for x in min_x..max_x {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let w0 = edge(p[1], p[2], cx, cy) / area;
            let w1 = edge(p[2], p[0], cx, cy) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                continue;
            }
            let z = w0 * p[0][2] + w1 * p[1][2] + w2 * p[2][2];
            let i = y * n + x;
            if z <= depth[i] {
                continue;
            }
            let u = w0 * uv[0][0] + w1 * uv[1][0] + w2 * uv[2][0];
            let v = w0 * uv[0][1] + w1 * uv[1][1] + w2 * uv[2][1];
            let tx = ((u * tw) as i64).clamp(0, tex.width as i64 - 1) as usize;
            let ty = ((v * th) as i64).clamp(0, tex.height as i64 - 1) as usize;
            let t = &tex.rgba[(ty * tex.width as usize + tx) * 4..][..4];
            if t[3] < 26 {
                continue;
            }
            depth[i] = z;
            for c in 0..3 {
                rgba[i * 4 + c] = (t[c] as f32 * mul[c]).round().min(255.0) as u8;
            }
            rgba[i * 4 + 3] = t[3];
        }
    }
}
