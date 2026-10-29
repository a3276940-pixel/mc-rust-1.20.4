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

/// An animated sprite's state (`SpriteContents.AnimatedTexture` and its ticker).
struct Animation {
    /// The sprite's top-left pixel in the atlas.
    x: u32,
    y: u32,
    /// (frame image index, ticks shown).
    frames: Vec<(usize, u32)>,
    interpolate: bool,
    /// Each frame's image at every mip level.
    images: Vec<Vec<Image>>,
    frame: usize,
    sub: u32,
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

/// A sprite whose pixels changed: its rectangle and new pixels at every mip level.
pub struct SpriteUpdate {
    pub x: u32,
    pub y: u32,
    pub levels: Vec<Image>,
}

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
        // Place 2x2 sprites first in the top rows, then fill the remaining cells in order.
        let small = loaded.iter().filter(|(f, _)| span_of(&f[0]) == 1).count() as u32;
        let big = loaded.len() as u32 - small;
        let cols = ((small + 4 * big) as f32).sqrt().ceil().max(2.0) as u32;
        let cols = cols + cols % 2;
        let mut used = vec![false; (cols * cols * 2) as usize];
        let mut rects = vec![SpriteRect { cell: 0, span: 1 }; loaded.len()];
        let mut next_big = 0u32;
        for (i, (frames, _)) in loaded.iter().enumerate() {
            if span_of(&frames[0]) == 2 {
                let (col, row) = (next_big % (cols / 2) * 2, next_big / (cols / 2) * 2);
                next_big += 1;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    used[((row + dy) * cols + col + dx) as usize] = true;
                }
                rects[i] = SpriteRect {
                    cell: row * cols + col,
                    span: 2,
                };
            }
        }
        let mut next = 0u32;
        for (i, (frames, _)) in loaded.iter().enumerate() {
            if span_of(&frames[0]) == 1 {
                while used[next as usize] {
                    next += 1;
                }
                used[next as usize] = true;
                rects[i] = SpriteRect {
                    cell: next,
                    span: 1,
                };
            }
        }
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
            let images: Vec<Vec<Image>> = frames.iter().map(mip_levels).collect();
            let (cx, cy) = (rects[i].cell % cols * CELL, rects[i].cell / cols * CELL);
            let first = meta
                .as_ref()
                .and_then(|m| m.frames.first().map(|f| f.0))
                .unwrap_or(0)
                .min(images.len() - 1);
            for (k, level) in levels.iter_mut().enumerate() {
                blit(level, &images[first][k], cx >> k, cy >> k);
            }
            if let Some(m) = meta.filter(|_| images.len() > 1) {
                let frames = if m.frames.is_empty() {
                    (0..images.len()).map(|f| (f, m.frametime)).collect()
                } else {
                    m.frames
                };
                let frames: Vec<(usize, u32)> =
                    frames.into_iter().filter(|f| f.0 < images.len()).collect();
                if frames.len() > 1 {
                    animations.push(Animation {
                        x: cx,
                        y: cy,
                        frames,
                        interpolate: m.interpolate,
                        images,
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
    /// whose pixels changed.
    pub fn tick(&mut self) -> Vec<SpriteUpdate> {
        let mut out = Vec::new();
        for a in &mut self.0 {
            a.sub += 1;
            let (index, time) = a.frames[a.frame];
            let pixels = if a.sub >= time {
                a.frame = (a.frame + 1) % a.frames.len();
                a.sub = 0;
                let next = a.frames[a.frame].0;
                (index != next).then(|| a.images[next].clone())
            } else if a.interpolate {
                // InterpolationData: blend towards the next frame by how far into this one we are.
                let next = a.frames[(a.frame + 1) % a.frames.len()].0;
                let d = 1.0 - a.sub as f64 / time as f64;
                (index != next).then(|| {
                    a.images[index]
                        .iter()
                        .zip(&a.images[next])
                        .map(|(p, q)| interpolate(p, q, d))
                        .collect()
                })
            } else {
                None
            };
            if let Some(levels) = pixels {
                out.push(SpriteUpdate {
                    x: a.x,
                    y: a.y,
                    levels,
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

/// `InterpolationData.mix` per colour channel; alpha comes from the current frame.
fn interpolate(a: &Image, b: &Image, d: f64) -> Image {
    let mut out = a.clone();
    for (o, (p, q)) in out
        .rgba
        .chunks_mut(4)
        .zip(a.rgba.chunks(4).zip(b.rgba.chunks(4)))
    {
        for k in 0..3 {
            o[k] = (d * p[k] as f64 + (1.0 - d) * q[k] as f64) as i32 as u8;
        }
    }
    out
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
    fn interpolation_blends_towards_the_next_frame() {
        let (a, b) = (solid(1, 1, [100, 0, 0, 255]), solid(1, 1, [200, 0, 0, 128]));
        assert_eq!(interpolate(&a, &b, 0.75).pixel(0, 0), [125, 0, 0, 255]);
    }
}
