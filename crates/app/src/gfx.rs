//! GUI drawing on top of `DrawList`, using textures from the user's jar: sprites with
//! nine-slice tiling (as 1.20.4's `blitSprite`), the bitmap font with shadows and § colors,
//! the dirt background and gradients.
// Drawing calls take a rectangle plus style; bundling them into structs would only add noise.
#![allow(clippy::too_many_arguments)]

use mc_assets::font::LINE_HEIGHT;
use mc_assets::{Assets, Font, Image, NineSlice};
use mc_render::{DrawList, Renderer, TextureId};
use std::collections::HashMap;

pub type Argb = u32;

pub fn rgba(c: Argb) -> [u8; 4] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8]
}

#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    pub tex: TextureId,
    /// Logical size in GUI pixels (the texture may be higher resolution, e.g. the logo).
    pub w: f32,
    pub h: f32,
    pub slice: Option<NineSlice>,
}

/// Sprites the screens use. Missing ones are skipped (drawn as nothing) rather than failing.
const SPRITES: &[(&str, Option<(f32, f32)>)] = &[
    ("gui/sprites/widget/button", None),
    ("gui/sprites/widget/button_highlighted", None),
    ("gui/sprites/widget/button_disabled", None),
    ("gui/sprites/widget/text_field", None),
    ("gui/sprites/widget/text_field_highlighted", None),
    ("gui/sprites/widget/scroller", None),
    ("gui/options_background", None),
    ("gui/title/minecraft", Some((256.0, 64.0))),
    ("gui/title/edition", Some((128.0, 16.0))),
    ("gui/title/background/panorama_overlay", None),
    ("misc/unknown_server", Some((32.0, 32.0))),
    ("gui/sprites/server_list/ping_1", None),
    ("gui/sprites/server_list/ping_2", None),
    ("gui/sprites/server_list/ping_3", None),
    ("gui/sprites/server_list/ping_4", None),
    ("gui/sprites/server_list/ping_5", None),
    ("gui/sprites/server_list/pinging_1", None),
    ("gui/sprites/server_list/pinging_2", None),
    ("gui/sprites/server_list/pinging_3", None),
    ("gui/sprites/server_list/pinging_4", None),
    ("gui/sprites/server_list/pinging_5", None),
    ("gui/sprites/server_list/unreachable", None),
    ("gui/sprites/server_list/incompatible", None),
    ("gui/sprites/server_list/join", None),
    ("gui/sprites/server_list/join_highlighted", None),
    ("gui/sprites/hud/crosshair", None),
    ("misc/underwater", None),
    ("misc/vignette", None),
    ("gui/sprites/hud/hotbar", None),
    ("gui/sprites/hud/hotbar_selection", None),
    ("gui/sprites/hud/experience_bar_background", None),
    ("gui/sprites/hud/heart/container", None),
    ("gui/sprites/hud/heart/full", None),
    ("gui/sprites/hud/heart/half", None),
    ("gui/sprites/hud/food_empty", None),
    ("gui/sprites/hud/food_full", None),
    ("gui/sprites/hud/food_half", None),
];

/// Legacy § color codes 0-f.
const COLORS: [Argb; 16] = [
    0x000000, 0x0000AA, 0x00AA00, 0x00AAAA, 0xAA0000, 0xAA00AA, 0xFFAA00, 0xAAAAAA, 0x555555,
    0x5555FF, 0x55FF55, 0x55FFFF, 0xFF5555, 0xFF55FF, 0xFFFF55, 0xFFFFFF,
];

pub struct Gfx {
    pub white: TextureId,
    pub font: Font,
    font_pages: Vec<TextureId>,
    sprites: HashMap<&'static str, Sprite>,
}

impl Gfx {
    pub fn load(assets: &Assets, r: &mut Renderer) -> Result<Gfx, String> {
        let white = r.upload(1, 1, &[255, 255, 255, 255]);
        let font = assets.font()?;
        let font_pages = font
            .pages
            .iter()
            .map(|p| r.upload(p.width, p.height, &p.rgba))
            .collect();
        let mut sprites = HashMap::new();
        for (name, logical) in SPRITES {
            if let Some(img) = assets.texture(name) {
                let tex = r.upload(img.width, img.height, &img.rgba);
                let (w, h) = logical.unwrap_or((img.width as f32, img.height as f32));
                sprites.insert(
                    *name,
                    Sprite {
                        tex,
                        w,
                        h,
                        slice: assets.nine_slice(name),
                    },
                );
            }
        }
        Ok(Gfx {
            white,
            font,
            font_pages,
            sprites,
        })
    }

    pub fn sprite(&self, name: &str) -> Option<Sprite> {
        self.sprites.get(name).copied()
    }

    pub fn upload_image(r: &mut Renderer, img: &Image, logical: f32) -> Sprite {
        Sprite {
            tex: r.upload(img.width, img.height, &img.rgba),
            w: logical,
            h: logical,
            slice: None,
        }
    }

    pub fn fill(&self, d: &mut DrawList, x: f32, y: f32, w: f32, h: f32, c: Argb) {
        d.rect(self.white, x, y, w, h, [0.0, 0.0], [1.0, 1.0], rgba(c));
    }

    pub fn gradient(
        &self,
        d: &mut DrawList,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        top: Argb,
        bottom: Argb,
    ) {
        let (t, b) = (rgba(top), rgba(bottom));
        d.quad4(
            self.white,
            [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            [[0.0; 2]; 4],
            [t, t, b, b],
        );
    }

    /// Draw a sprite region: source rect in the sprite's logical pixels.
    pub fn blit_region(
        &self,
        d: &mut DrawList,
        s: Sprite,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        sx: f32,
        sy: f32,
        sw: f32,
        sh: f32,
        c: Argb,
    ) {
        d.rect(
            s.tex,
            x,
            y,
            w,
            h,
            [sx / s.w, sy / s.h],
            [(sx + sw) / s.w, (sy + sh) / s.h],
            rgba(c),
        );
    }

    pub fn blit(&self, d: &mut DrawList, name: &str, x: f32, y: f32, w: f32, h: f32) {
        if let Some(s) = self.sprite(name) {
            if let Some(slice) = s.slice {
                self.nine_slice(d, s, slice, x, y, w, h, 0xFFFFFFFF);
            } else {
                self.blit_region(d, s, x, y, w, h, 0.0, 0.0, s.w, s.h, 0xFFFFFFFF);
            }
        }
    }

    pub fn blit_sprite(&self, d: &mut DrawList, s: Sprite, x: f32, y: f32, w: f32, h: f32) {
        self.blit_region(d, s, x, y, w, h, 0.0, 0.0, s.w, s.h, 0xFFFFFFFF);
    }

    /// Nine-slice with tiled (not stretched) edges and center, like `GuiGraphics.blitNineSliced`.
    pub fn nine_slice(
        &self,
        d: &mut DrawList,
        s: Sprite,
        n: NineSlice,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        c: Argb,
    ) {
        let b = n.border as f32;
        let (sw, sh) = (n.width as f32, n.height as f32);
        let bx = b.min(w / 2.0);
        let by = b.min(h / 2.0);
        let (cw, ch) = (sw - 2.0 * b, sh - 2.0 * b);
        // Columns: (dest x, dest w, source x, source w for tiling)
        let cols = [
            (x, bx, 0.0, bx),
            (x + bx, w - 2.0 * bx, b, cw),
            (x + w - bx, bx, sw - bx, bx),
        ];
        let rows = [
            (y, by, 0.0, by),
            (y + by, h - 2.0 * by, b, ch),
            (y + h - by, by, sh - by, by),
        ];
        for (dx, dw, srcx, srcw) in cols {
            for (dy, dh, srcy, srch) in rows {
                if dw <= 0.0 || dh <= 0.0 || srcw <= 0.0 || srch <= 0.0 {
                    continue;
                }
                // Tile the source cell over the destination cell.
                let mut ty = 0.0;
                while ty < dh {
                    let th = srch.min(dh - ty);
                    let mut tx = 0.0;
                    while tx < dw {
                        let tw = srcw.min(dw - tx);
                        self.blit_region(d, s, dx + tx, dy + ty, tw, th, srcx, srcy, tw, th, c);
                        tx += tw;
                    }
                    ty += th;
                }
            }
        }
    }

    /// Tiled dirt background (`Screen.renderDirtBackground`): 32px tiles, tinted 64/255.
    pub fn dirt(&self, d: &mut DrawList, x: f32, y: f32, w: f32, h: f32, shade: u8) {
        if let Some(s) = self.sprite("gui/options_background") {
            let c = [shade, shade, shade, 255];
            d.rect(
                s.tex,
                x,
                y,
                w,
                h,
                [x / 32.0, y / 32.0],
                [(x + w) / 32.0, (y + h) / 32.0],
                c,
            );
        } else {
            let v = shade as u32;
            self.fill(d, x, y, w, h, 0xFF000000 | v << 16 | v << 8 | v);
        }
    }

    pub fn width(&self, s: &str) -> f32 {
        self.font.width(s)
    }

    /// Draw text; returns the advance. `transform` maps GUI points (for rotated splash text).
    fn text_impl(
        &self,
        d: &mut DrawList,
        s: &str,
        x: f32,
        y: f32,
        color: Argb,
        shadow: bool,
        transform: &dyn Fn([f32; 2]) -> [f32; 2],
    ) -> f32 {
        let alpha = color & 0xFF000000;
        let alpha = if alpha == 0 { 0xFF000000 } else { alpha };
        let pass = |d: &mut DrawList, ox: f32, oy: f32, dim: bool| -> f32 {
            let mut pen = x;
            let mut col = color & 0xFFFFFF;
            let mut chars = s.chars();
            while let Some(ch) = chars.next() {
                if ch == '§' {
                    if let Some(code) = chars.next() {
                        match code.to_digit(16) {
                            Some(i) => col = COLORS[i as usize],
                            None if code == 'r' => col = color & 0xFFFFFF,
                            None => {}
                        }
                    }
                    continue;
                }
                let adv = self.font.advance(ch);
                if ch != ' ' {
                    if let Some(g) = self.font.glyph(ch) {
                        let page = self.font_pages[g.page];
                        let (pw, ph) = (
                            self.font.pages[g.page].width as f32,
                            self.font.pages[g.page].height as f32,
                        );
                        let (gx, gy) = (pen + ox, y + oy + g.y_offset);
                        let (gw, gh) = (g.cell_w as f32 * g.scale, g.cell_h as f32 * g.scale);
                        let c = if dim { (col & 0xFCFCFC) >> 2 } else { col };
                        let uv0 = [g.u as f32 / pw, g.v as f32 / ph];
                        let uv1 = [(g.u + g.cell_w) as f32 / pw, (g.v + g.cell_h) as f32 / ph];
                        d.quad(
                            page,
                            [
                                transform([gx, gy]),
                                transform([gx + gw, gy]),
                                transform([gx + gw, gy + gh]),
                                transform([gx, gy + gh]),
                            ],
                            [
                                [uv0[0], uv0[1]],
                                [uv1[0], uv0[1]],
                                [uv1[0], uv1[1]],
                                [uv0[0], uv1[1]],
                            ],
                            rgba(alpha | c),
                        );
                    }
                }
                pen += adv;
            }
            pen - x
        };
        if shadow {
            pass(d, 1.0, 1.0, true);
        }
        pass(d, 0.0, 0.0, false)
    }

    pub fn text(&self, d: &mut DrawList, s: &str, x: f32, y: f32, color: Argb) -> f32 {
        self.text_impl(d, s, x, y, color, true, &|p| p)
    }

    pub fn text_plain(&self, d: &mut DrawList, s: &str, x: f32, y: f32, color: Argb) -> f32 {
        self.text_impl(d, s, x, y, color, false, &|p| p)
    }

    pub fn text_centered(&self, d: &mut DrawList, s: &str, cx: f32, y: f32, color: Argb) {
        let w = self.width(s);
        self.text(d, s, (cx - w / 2.0).floor(), y, color);
    }

    pub fn text_transformed(
        &self,
        d: &mut DrawList,
        s: &str,
        x: f32,
        y: f32,
        color: Argb,
        t: &dyn Fn([f32; 2]) -> [f32; 2],
    ) {
        self.text_impl(d, s, x, y, color, true, t);
    }

    /// Text through a point transform, without the shadow.
    pub fn text_transformed_plain(
        &self,
        d: &mut DrawList,
        s: &str,
        x: f32,
        y: f32,
        color: Argb,
        t: &dyn Fn([f32; 2]) -> [f32; 2],
    ) {
        self.text_impl(d, s, x, y, color, false, t);
    }

    pub fn wrap(&self, s: &str, max: f32) -> Vec<String> {
        self.font.wrap(s, max)
    }

    pub const LINE: f32 = LINE_HEIGHT;
}
