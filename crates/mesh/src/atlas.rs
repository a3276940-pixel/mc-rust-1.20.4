//! Block texture atlas built at runtime from the user's jar, like vanilla's block atlas:
//! sprites at their own size (16x16, or 32x32 for flowing water and lava), four mipmap levels
//! made by `MipmapGenerator`, and animated sprites stepped every tick from their `.mcmeta`.
//!
//! The atlas is a grid of 16x16 cells; a 32x32 sprite takes 2x2 cells. With 16-pixel cells,
//! every mip level down to 1x1 stays inside its sprite.

use mc_assets::{Assets, Image};
use mc_protocol::json::Json;

pub const CELL: u32 = 16;
/// Mipmap levels below the full-size image (vanilla's default "Mipmap Levels: 4").
pub const MIP_LEVELS: u32 = 4;

/// Chunk render layer (vanilla's `RenderType` for blocks, `ItemBlockRenderTypes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Solid = 0,
    /// Alpha-tested, mipmapped (leaves, grass blocks).
    CutoutMipped = 1,
    /// Alpha-tested, sampled without mipmaps (plants, glass, rails).
    Cutout = 2,
    /// Blended, drawn last (water, ice, stained glass).
    Translucent = 3,
}

/// Where a sprite lives in the atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpriteRect {
    /// Index of the top-left cell (row-major over `Atlas::cols`).
    pub cell: u32,
    /// Side length in cells (1 or 2).
    pub span: u32,
}

/// An animated sprite's state (`SpriteContents.AnimatedTexture` and its ticker). Every frame
/// image has its own cells in the atlas; animating only changes which one the shader samples.
struct Animation {
    /// The sprite's own top-left cell (the one models refer to).
    cell: u32,
    /// Top-left cell of each frame image.
    image_cells: Vec<u32>,
    /// (frame image index, ticks shown).
    frames: Vec<(usize, u32)>,
    interpolate: bool,
    frame: usize,
    sub: u32,
}

/// What an animated sprite shows: frame image `a` blended towards `b` by `blend` / 255.
/// Vanilla interpolates each colour channel and keeps the alpha of `a`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnimationFrame {
    pub cell: u32,
    pub a: u32,
    pub b: u32,
    pub blend: u8,
}

impl AnimationFrame {
    /// Packed for the shader's lookup table: `a | b << 12 | blend << 24`.
    pub fn packed(&self) -> u32 {
        self.a | self.b << 12 | (self.blend as u32) << 24
    }
}

pub struct Atlas {
    /// Level 0 followed by `MIP_LEVELS` smaller levels.
    pub levels: Vec<Image>,
    pub cols: u32,
    pub sprites: Vec<SpriteRect>,
    /// Sprites that couldn't be loaded (drawn with the missing texture).
    pub missing: Vec<String>,
    animations: Vec<Animation>,
}

/// The atlas's animated sprites, stepped by the render thread.
#[derive(Default)]
pub struct Animations(Vec<Animation>);

impl Atlas {
    /// Cell (column, row) of a cell index.
    pub fn cell_pos(&self, cell: u32) -> (u32, u32) {
        (cell % self.cols, cell / self.cols)
    }

    pub fn image(&self) -> &Image {
        &self.levels[0]
    }

    pub fn build(assets: &Assets, sprites: &[String]) -> Atlas {
        let mut missing = Vec::new();
        // Load every sprite with its animation, if any.
        let loaded: Vec<(Vec<Image>, Option<Meta>)> = sprites
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let path = id.strip_prefix("minecraft:").filter(|p| *p != "missingno");
                match path.and_then(|p| assets.texture(p).map(|img| (img, p))) {
                    Some((img, p)) => {
                        let meta = assets
                            .read(&format!("assets/minecraft/textures/{p}.png.mcmeta"))
                            .and_then(|b| Meta::parse(&String::from_utf8_lossy(&b)));
                        split_frames(img, meta)
                    }
                    None => {
                        if i != 0 {
                            missing.push(id.clone());
                        }
                        (vec![missing_texture()], None)
                    }
                }
            })
            .collect();
        // Animated sprites keep every frame image in the atlas: the first shown frame in the
        // sprite's own cell, the rest in cells of their own. 2x2 images go first in the top
        // rows, then 1x1 images fill the remaining cells in order.
        let images_of =
            |l: &(Vec<Image>, Option<Meta>)| if l.1.is_some() { l.0.len() as u32 } else { 1 };
        let small: u32 = loaded
            .iter()
            .filter(|l| span_of(&l.0[0]) == 1)
            .map(images_of)
            .sum();
        let big: u32 = loaded
            .iter()
            .filter(|l| span_of(&l.0[0]) == 2)
            .map(images_of)
            .sum();
        let cols = ((small + 4 * big) as f32).sqrt().ceil().max(2.0) as u32;
        let cols = cols + cols % 2;
        let mut used = vec![false; (cols * cols * 2) as usize];
        // Top-left cell of every image of every sprite.
        let mut cells: Vec<Vec<u32>> = vec![Vec::new(); loaded.len()];
        let mut next_big = 0u32;
        for (i, l) in loaded.iter().enumerate() {
            if span_of(&l.0[0]) == 2 {
                for _ in 0..images_of(l) {
                    let (col, row) = (next_big % (cols / 2) * 2, next_big / (cols / 2) * 2);
                    next_big += 1;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        used[((row + dy) * cols + col + dx) as usize] = true;
                    }
                    cells[i].push(row * cols + col);
                }
            }
        }
        let mut next = 0u32;
        for (i, l) in loaded.iter().enumerate() {
            if span_of(&l.0[0]) == 1 {
                for _ in 0..images_of(l) {
                    while used[next as usize] {
                        next += 1;
                    }
                    used[next as usize] = true;
                    cells[i].push(next);
                }
            }
        }
        let rects: Vec<SpriteRect> = loaded
            .iter()
            .zip(&cells)
            .map(|(l, c)| SpriteRect {
                cell: c[0],
                span: span_of(&l.0[0]),
            })
            .collect();
        let rows = used
            .iter()
            .rposition(|&u| u)
            .map_or(1, |last| last as u32 / cols + 1);
        let rows = rows + rows % 2;
        let mut levels: Vec<Image> = (0..=MIP_LEVELS)
            .map(|k| Image::new((cols * CELL) >> k, (rows * CELL) >> k))
            .collect();
        let mut animations = Vec::new();
        for (i, (frames, meta)) in loaded.into_iter().enumerate() {
            let images = if meta.is_some() { frames.len() } else { 1 };
            // The sprite's own cell holds the first frame shown; the others follow.
            let first = meta
                .as_ref()
                .and_then(|m| m.frames.first().map(|f| f.0))
                .unwrap_or(0)
                .min(images - 1);
            let mut order = vec![first];
            order.extend((0..images).filter(|&f| f != first));
            let mut image_cells = vec![0; images];
            for (slot, &f) in order.iter().enumerate() {
                let c = cells[i][slot];
                image_cells[f] = c;
                let (cx, cy) = (c % cols * CELL, c / cols * CELL);
                for (k, img) in mip_levels(&frames[f]).iter().enumerate() {
                    blit(&mut levels[k], img, cx >> k, cy >> k);
                }
            }
            if let Some(m) = meta.filter(|_| images > 1) {
                let frames = if m.frames.is_empty() {
                    (0..images).map(|f| (f, m.frametime)).collect()
                } else {
                    m.frames
                };
                let frames: Vec<(usize, u32)> =
                    frames.into_iter().filter(|f| f.0 < images).collect();
                if frames.len() > 1 {
                    animations.push(Animation {
                        cell: rects[i].cell,
                        image_cells,
                        frames,
                        interpolate: m.interpolate,
                        frame: 0,
                        sub: 0,
                    });
                }
            }
        }
        Atlas {
            levels,
            cols,
            sprites: rects,
            missing,
            animations,
        }
    }

    /// Hand the animated sprites to whoever updates the GPU copy of the atlas.
    pub fn take_animations(&mut self) -> Animations {
        Animations(std::mem::take(&mut self.animations))
    }
}

impl Animations {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Advance by one client tick (`TextureAtlas.cycleAnimationFrames`). Returns the sprites
    /// whose picture changed and what they show now.
    pub fn tick(&mut self) -> Vec<AnimationFrame> {
        let mut out = Vec::new();
        for a in &mut self.0 {
            a.sub += 1;
            let (index, time) = a.frames[a.frame];
            let shown = if a.sub >= time {
                // A new frame, shown as it is.
                a.frame = (a.frame + 1) % a.frames.len();
                a.sub = 0;
                let next = a.frames[a.frame].0;
                (index != next).then_some((next, next, 0.0))
            } else if a.interpolate {
                // InterpolationData: towards the next frame by how far into this one we are
                // (vanilla's weight of this frame is 1 - sub / time).
                let next = a.frames[(a.frame + 1) % a.frames.len()].0;
                (index != next).then(|| (index, next, a.sub as f64 / time as f64))
            } else {
                None
            };
            if let Some((x, y, w)) = shown {
                out.push(AnimationFrame {
                    cell: a.cell,
                    a: a.image_cells[x],
                    b: a.image_cells[y],
                    blend: (w * 255.0).round() as u8,
                });
            }
        }
        out
    }
}

/// Animation metadata from a `.png.mcmeta`.
struct Meta {
    frametime: u32,
    interpolate: bool,
    /// Explicit frame order: (index, ticks).
    frames: Vec<(usize, u32)>,
    width: Option<u32>,
    height: Option<u32>,
}

impl Meta {
    fn parse(text: &str) -> Option<Meta> {
        let j = Json::parse(text).ok()?;
        let a = j.get("animation")?;
        let frametime = a
            .get("frametime")
            .and_then(Json::as_f64)
            .unwrap_or(1.0)
            .max(1.0) as u32;
        let frames = a
            .get("frames")
            .and_then(Json::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|f| match f {
                        Json::Number(n) => Some((*n as usize, frametime)),
                        o => Some((
                            o.get("index")?.as_f64()? as usize,
                            o.get("time")
                                .and_then(Json::as_f64)
                                .map_or(frametime, |t| t.max(1.0) as u32),
                        )),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Meta {
            frametime,
            interpolate: matches!(a.get("interpolate"), Some(Json::Bool(true))),
            frames,
            width: a.get("width").and_then(Json::as_f64).map(|v| v as u32),
            height: a.get("height").and_then(Json::as_f64).map(|v| v as u32),
        })
    }
}

/// Cut a texture into its animation frames (a vertical, or grid, strip of frames). Frames
/// larger than 16 pixels keep their size up to 32 (water and lava flow); other sizes are
/// resampled to 16x16.
fn split_frames(img: Image, meta: Option<Meta>) -> (Vec<Image>, Option<Meta>) {
    let Some(m) = meta else {
        return (
            vec![fit(&crop(
                &img,
                0,
                0,
                img.width.min(img.height),
                img.width.min(img.height),
            ))],
            None,
        );
    };
    let side = img.width.min(img.height);
    let (fw, fh) = (m.width.unwrap_or(side), m.height.unwrap_or(side));
    let (fw, fh) = (fw.clamp(1, img.width), fh.clamp(1, img.height));
    let per_row = img.width / fw;
    let count = per_row * (img.height / fh);
    let frames = (0..count)
        .map(|i| fit(&crop(&img, i % per_row * fw, i / per_row * fh, fw, fh)))
        .collect();
    (frames, Some(m))
}

fn crop(img: &Image, x0: u32, y0: u32, w: u32, h: u32) -> Image {
    let mut out = Image::new(w, h);
    for y in 0..h {
        let src = (((y0 + y) * img.width + x0) * 4) as usize;
        out.rgba[(y * w * 4) as usize..((y + 1) * w * 4) as usize]
            .copy_from_slice(&img.rgba[src..src + (w * 4) as usize]);
    }
    out
}

/// 16x16 or 32x32: keep those sizes, resample anything else to 16x16.
fn fit(img: &Image) -> Image {
    if img.width == img.height && (img.width == CELL || img.width == 2 * CELL) {
        return img.clone();
    }
    let mut out = Image::new(CELL, CELL);
    for y in 0..CELL {
        for x in 0..CELL {
            let p = img.pixel(x * img.width / CELL, y * img.height / CELL);
            let o = ((y * CELL + x) * 4) as usize;
            out.rgba[o..o + 4].copy_from_slice(&p);
        }
    }
    out
}

fn span_of(img: &Image) -> u32 {
    img.width / CELL
}

fn blit(dst: &mut Image, src: &Image, x: u32, y: u32) {
    for row in 0..src.height {
        let s = (row * src.width * 4) as usize;
        let d = (((y + row) * dst.width + x) * 4) as usize;
        dst.rgba[d..d + (src.width * 4) as usize]
            .copy_from_slice(&src.rgba[s..s + (src.width * 4) as usize]);
    }
}

fn missing_texture() -> Image {
    let mut out = Image::new(CELL, CELL);
    for y in 0..CELL {
        for x in 0..CELL {
            let c = if (x < 8) ^ (y < 8) {
                [248, 0, 248, 255]
            } else {
                [0, 0, 0, 255]
            };
            let o = ((y * CELL + x) * 4) as usize;
            out.rgba[o..o + 4].copy_from_slice(&c);
        }
    }
    out
}

/// `MipmapGenerator.POW22`.
fn pow22() -> &'static [f32; 256] {
    static T: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| std::array::from_fn(|i| ((i as f32 / 255.0) as f64).powf(2.2) as f32))
}

/// `MipmapGenerator.generateMipLevels` for one sprite: level 0 and `MIP_LEVELS` halvings.
fn mip_levels(img: &Image) -> Vec<Image> {
    let transparent = img.rgba.chunks(4).any(|p| p[3] == 0);
    let mut levels = vec![img.clone()];
    for _ in 0..MIP_LEVELS {
        let prev = levels.last().unwrap();
        let (w, h) = ((prev.width >> 1).max(1), (prev.height >> 1).max(1));
        let mut next = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let px = |dx: u32, dy: u32| {
                    prev.pixel(
                        (2 * x + dx).min(prev.width - 1),
                        (2 * y + dy).min(prev.height - 1),
                    )
                };
                let c = alpha_blend([px(0, 0), px(1, 0), px(0, 1), px(1, 1)], transparent);
                let o = ((y * w + x) * 4) as usize;
                next.rgba[o..o + 4].copy_from_slice(&c);
            }
        }
        levels.push(next);
    }
    levels
}

/// `MipmapGenerator.alphaBlend` on RGBA pixels.
fn alpha_blend(c: [[u8; 4]; 4], transparent: bool) -> [u8; 4] {
    let p = pow22();
    if transparent {
        // Fully transparent pixels drop out (adding nothing) but still count in the average.
        let mut sum = [0.0f32; 4];
        for px in c.iter().filter(|px| px[3] != 0) {
            for k in 0..4 {
                sum[k] += p[px[k] as usize];
            }
        }
        let mut out = sum
            .map(|s| ((s / 4.0) as f64).powf(0.45454545454545453) * 255.0)
            .map(|v| v as i32);
        if out[3] < 96 {
            out[3] = 0;
        }
        out.map(|v| v as u8)
    } else {
        std::array::from_fn(|k| {
            let s = p[c[0][k] as usize]
                + p[c[1][k] as usize]
                + p[c[2][k] as usize]
                + p[c[3][k] as usize];
            let j = (s as f64 * 0.25).powf(0.45454545454545453) as f32;
            (j as f64 * 255.0) as i32 as u8
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Image {
        let mut img = Image::new(w, h);
        img.rgba
            .chunks_mut(4)
            .for_each(|p| p.copy_from_slice(&rgba));
        img
    }

    #[test]
    fn opaque_mips_average_in_gamma_space() {
        // Two black and two white pixels average to about 186, not 128 (gamma 2.2).
        let mut img = solid(2, 2, [0, 0, 0, 255]);
        img.rgba[0..4].copy_from_slice(&[255; 4]);
        img.rgba[4..8].copy_from_slice(&[255; 4]);
        let c = alpha_blend(
            [
                img.pixel(0, 0),
                img.pixel(1, 0),
                img.pixel(0, 1),
                img.pixel(1, 1),
            ],
            false,
        );
        assert_eq!(c, [186, 186, 186, 255]);
    }

    #[test]
    fn transparent_pixels_cut_out_below_96() {
        let px = [
            [200, 100, 50, 255],
            [0, 0, 0, 0],
            [0, 0, 0, 0],
            [0, 0, 0, 0],
        ];
        // One opaque pixel of four: alpha 255 * (1/4)^(1/2.2) = 135.8, truncated to 135 and kept.
        assert_eq!(alpha_blend(px, true)[3], 135);
        let faint = [[200, 100, 50, 10], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]];
        assert_eq!(alpha_blend(faint, true)[3], 0);
    }

    #[test]
    fn strips_split_into_frames() {
        let mut strip = solid(16, 32, [10, 0, 0, 255]);
        strip.rgba[16 * 16 * 4..]
            .chunks_mut(4)
            .for_each(|p| p[0] = 200);
        let meta = Meta::parse(r#"{"animation":{"frametime":2}}"#);
        let (frames, meta) = split_frames(strip, meta);
        assert_eq!(frames.len(), 2);
        assert_eq!(
            (frames[0].pixel(3, 3)[0], frames[1].pixel(3, 3)[0]),
            (10, 200)
        );
        assert_eq!(meta.unwrap().frametime, 2);
        // Without metadata only the top square is used.
        let (frames, _) = split_frames(solid(16, 32, [1, 2, 3, 255]), None);
        assert_eq!((frames.len(), frames[0].height), (1, 16));
    }

    #[test]
    fn interpolated_animation_blends_then_steps() {
        // Two frames of 2 ticks each, frame images in cells 5 and 6.
        let mut a = Animations(vec![Animation {
            cell: 5,
            image_cells: vec![5, 6],
            frames: vec![(0, 2), (1, 2)],
            interpolate: true,
            frame: 0,
            sub: 0,
        }]);
        // Halfway through frame 0: blended halfway towards frame 1.
        assert_eq!(
            a.tick(),
            vec![AnimationFrame {
                cell: 5,
                a: 5,
                b: 6,
                blend: 128
            }]
        );
        // Then frame 1 as it is, and so on round the loop.
        assert_eq!(
            a.tick(),
            vec![AnimationFrame {
                cell: 5,
                a: 6,
                b: 6,
                blend: 0
            }]
        );
        assert_eq!(
            a.tick(),
            vec![AnimationFrame {
                cell: 5,
                a: 6,
                b: 5,
                blend: 128
            }]
        );
        assert_eq!(a.tick()[0].packed(), 5 | 5 << 12);
    }
}
