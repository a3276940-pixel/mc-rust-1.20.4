//! Block texture atlas built at runtime from the user's jar: one 16x16 cell per sprite.

use mc_assets::{Assets, Image};

pub const CELL: u32 = 16;

/// Render pass a sprite needs, from its alpha channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Solid = 0,
    /// Fully transparent pixels only (leaves, flowers, glass): alpha test, no blending.
    Cutout = 1,
    /// Partially transparent pixels (water, ice, stained glass): blended, drawn last.
    Translucent = 2,
}

pub struct Atlas {
    pub image: Image,
    pub cols: u32,
    pub layers: Vec<Layer>,
    /// Sprites that couldn't be loaded (drawn with the missing texture).
    pub missing: Vec<String>,
}

impl Atlas {
    /// Cell (column, row) of a sprite.
    pub fn cell(&self, sprite: u16) -> (u16, u16) {
        (
            (sprite as u32 % self.cols) as u16,
            (sprite as u32 / self.cols) as u16,
        )
    }

    /// Size of one cell in normalised atlas coordinates.
    pub fn cell_uv(&self) -> f32 {
        CELL as f32 / self.image.width as f32
    }

    pub fn build(assets: &Assets, sprites: &[String]) -> Atlas {
        let cols = (sprites.len() as f32).sqrt().ceil().max(1.0) as u32;
        let rows = (sprites.len() as u32).div_ceil(cols);
        let mut image = Image::new(cols * CELL, rows * CELL);
        let mut layers = Vec::with_capacity(sprites.len());
        let mut missing = Vec::new();
        for (i, id) in sprites.iter().enumerate() {
            let tex = id.strip_prefix("minecraft:").and_then(|p| {
                if p == "missingno" {
                    None
                } else {
                    assets.texture(p)
                }
            });
            let cell = match tex {
                Some(img) => normalize(&img),
                None => {
                    if i != 0 {
                        missing.push(id.clone());
                    }
                    missing_texture()
                }
            };
            layers.push(classify(&cell));
            let (cx, cy) = (i as u32 % cols * CELL, i as u32 / cols * CELL);
            for y in 0..CELL {
                let src = (y * CELL * 4) as usize;
                let dst = (((cy + y) * image.width + cx) * 4) as usize;
                image.rgba[dst..dst + (CELL * 4) as usize]
                    .copy_from_slice(&cell.rgba[src..src + (CELL * 4) as usize]);
            }
        }
        Atlas {
            image,
            cols,
            layers,
            missing,
        }
    }
}

/// First animation frame (top square of a vertical strip), resampled to 16x16 if needed.
fn normalize(img: &Image) -> Image {
    let side = img.width.min(img.height).max(1);
    let mut out = Image::new(CELL, CELL);
    for y in 0..CELL {
        for x in 0..CELL {
            let p = img.pixel(x * side / CELL, y * side / CELL);
            let o = ((y * CELL + x) * 4) as usize;
            out.rgba[o..o + 4].copy_from_slice(&p);
        }
    }
    out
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

fn classify(img: &Image) -> Layer {
    let mut layer = Layer::Solid;
    for a in img.rgba.iter().skip(3).step_by(4) {
        match *a {
            255 => {}
            0 => layer = layer.max(Layer::Cutout),
            _ => return Layer::Translucent,
        }
    }
    layer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_alpha() {
        let mut img = Image::new(16, 16);
        img.rgba
            .iter_mut()
            .skip(3)
            .step_by(4)
            .for_each(|a| *a = 255);
        assert_eq!(classify(&img), Layer::Solid);
        img.rgba[3] = 0;
        assert_eq!(classify(&img), Layer::Cutout);
        img.rgba[7] = 128;
        assert_eq!(classify(&img), Layer::Translucent);
    }

    #[test]
    fn strips_take_first_frame() {
        let mut strip = Image::new(16, 32);
        for y in 0..32 {
            for x in 0..16 {
                let o = ((y * 16 + x) * 4) as usize;
                strip.rgba[o..o + 4].copy_from_slice(&[if y < 16 { 10 } else { 200 }, 0, 0, 255]);
            }
        }
        let n = normalize(&strip);
        assert!(n.rgba.chunks(4).all(|p| p[0] == 10));
    }
}
