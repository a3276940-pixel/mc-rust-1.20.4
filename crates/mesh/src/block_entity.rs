//! Block entities drawn with entity models, like vanilla's `BlockEntityRenderer`s: chests,
//! beds, signs, hanging signs, shulker boxes, banners, skulls, bells, decorated pots, conduit
//! shells, lectern and enchanting table books. Transforms follow the 1.20.4 renderers
//! (checked with `javap`); geometry comes from the extracted model layers.

use crate::entity::{
    emit_part, layer, mul, rot_x, rot_y, rot_z, scale, translate, EntityVertex, Part, PartPose, M4,
};
use mc_assets::font::Font;
use mc_protocol::nbt::Nbt;
use mc_world::BlockState;
use std::f32::consts::PI;

/// One block entity to draw this frame.
pub struct BlockEntityView<'a> {
    pub state: BlockState,
    /// Block position (for the banner's wave phase).
    pub pos: [i32; 3],
    /// The block's minimum corner relative to the camera.
    pub rel: [f32; 3],
    pub data: Option<&'a Nbt>,
    /// Chest lid openness or shulker box progress (0 closed, 1 open), already interpolated.
    pub open: f32,
    /// Bell shaking: ticks since it was rung plus the partial tick, and the side it was hit on
    /// (`Direction.get3DDataValue`), or `None` when still.
    pub bell: Option<(f32, u8)>,
    /// Enchanting table book state, interpolated.
    pub book: Book,
    pub game_time: i64,
    pub partial: f32,
    /// Lightmap colour at the block (0..1 per channel).
    pub light: [f32; 3],
    /// The lightmap colour at full block and sky light (glowing sign text).
    pub full_light: [f32; 3],
    /// Squared distance from the camera to the block's centre (glowing text outlines).
    pub camera_dist_sq: f32,
    /// The bitmap font, for sign text; glyph textures are named `#font/<page>`.
    pub font: Option<&'a Font>,
}

/// `EnchantmentTableBlockEntity`'s animation, interpolated for the frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Book {
    /// `time` plus the partial tick.
    pub time: f32,
    /// Facing angle (radians).
    pub rot: f32,
    pub flip: f32,
    pub open: f32,
}

/// `DyeColor.textureDiffuseColors` packed as 0xRRGGBB, by dye id.
const DYE: [u32; 16] = [
    0xF9FFFE, 0xF9801D, 0xC74EBD, 0x3AB3DA, 0xFED83D, 0x80C71F, 0xF38BAA, 0x474F52, 0x9D9D97,
    0x169C9C, 0x8932B8, 0x3C44AA, 0x835432, 0x5E7C16, 0xB02E26, 0x1D1D21,
];

const DYE_NAMES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// `BannerPatterns`: the hash stored in NBT and the texture name.
const PATTERNS: [(&str, &str); 41] = [
    ("b", "base"),
    ("bl", "square_bottom_left"),
    ("br", "square_bottom_right"),
    ("tl", "square_top_left"),
    ("tr", "square_top_right"),
    ("bs", "stripe_bottom"),
    ("ts", "stripe_top"),
    ("ls", "stripe_left"),
    ("rs", "stripe_right"),
    ("cs", "stripe_center"),
    ("ms", "stripe_middle"),
    ("drs", "stripe_downright"),
    ("dls", "stripe_downleft"),
    ("ss", "small_stripes"),
    ("cr", "cross"),
    ("sc", "straight_cross"),
    ("bt", "triangle_bottom"),
    ("tt", "triangle_top"),
    ("bts", "triangles_bottom"),
    ("tts", "triangles_top"),
    ("ld", "diagonal_left"),
    ("rd", "diagonal_up_right"),
    ("lud", "diagonal_up_left"),
    ("rud", "diagonal_right"),
    ("mc", "circle"),
    ("mr", "rhombus"),
    ("vh", "half_vertical"),
    ("hh", "half_horizontal"),
    ("vhr", "half_vertical_right"),
    ("hhb", "half_horizontal_bottom"),
    ("bo", "border"),
    ("cbo", "curly_border"),
    ("gra", "gradient"),
    ("gru", "gradient_up"),
    ("bri", "bricks"),
    ("glb", "globe"),
    ("cre", "creeper"),
    ("sku", "skull"),
    ("flo", "flower"),
    ("moj", "mojang"),
    ("pig", "piglin"),
];

/// `Direction.toYRot` for a horizontal facing name.
fn y_rot(facing: &str) -> f32 {
    match facing {
        "west" => 90.0,
        "north" => 180.0,
        "east" => 270.0,
        _ => 0.0,
    }
}

/// `RotationSegment.convertToDegrees` of a `rotation` property (16 steps).
fn segment_degrees(state: BlockState) -> f32 {
    state
        .get("rotation")
        .and_then(|r| r.parse::<f32>().ok())
        .unwrap_or(0.0)
        * 22.5
}

fn dye(name: &str) -> Option<usize> {
    DYE_NAMES.iter().position(|d| *d == name)
}

fn rgb(c: u32) -> [f32; 3] {
    [
        (c >> 16 & 255) as f32 / 255.0,
        (c >> 8 & 255) as f32 / 255.0,
        (c & 255) as f32 / 255.0,
    ]
}

/// `Sheets.chooseMaterial`'s Christmas check: 24 to 26 December (UTC here; vanilla uses the
/// local calendar).
fn christmas() -> bool {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    month == 12 && (24..=26).contains(&day)
}

struct Ctx<'a, 'b> {
    be: &'a BlockEntityView<'b>,
    verts: Vec<EntityVertex>,
    out: &'a mut dyn FnMut(&str, bool, &[EntityVertex]),
}

impl Ctx<'_, '_> {
    /// Draw `part` under `m` with a texture (`textures/<texture>.png`).
    fn part(
        &mut self,
        texture: &str,
        translucent: bool,
        part: &Part,
        m: &M4,
        tint: [f32; 3],
        pose_of: &mut dyn FnMut(&str) -> PartPose,
    ) {
        self.verts.clear();
        let color = std::array::from_fn(|i| self.be.light[i] * tint[i]);
        emit_part(part, m, color, pose_of, &mut self.verts);
        (self.out)(texture, translucent, &self.verts);
    }

    fn layer(&mut self, layer_name: &str, texture: &str, m: &M4) {
        self.layer_with(layer_name, texture, m, &mut |_| PartPose::default());
    }

    fn layer_with(
        &mut self,
        layer_name: &str,
        texture: &str,
        m: &M4,
        pose_of: &mut dyn FnMut(&str) -> PartPose,
    ) {
        if let Some(l) = layer(layer_name) {
            self.part(texture, false, &l.root, m, [1.0; 3], pose_of);
        }
    }
}

/// Append the block entity's triangles through `out(texture, translucent, vertices)`; nothing
/// for blocks without a renderer.
pub fn emit(be: &BlockEntityView, out: &mut dyn FnMut(&str, bool, &[EntityVertex])) {
    let name = be.state.name();
    let base = translate(be.rel[0], be.rel[1], be.rel[2]);
    let mut cx = Ctx {
        be,
        verts: Vec::new(),
        out,
    };
    let facing = be.state.get("facing").unwrap_or("south");
    if name == "chest" || name == "trapped_chest" || name == "ender_chest" {
        chest(&mut cx, name, facing, &base);
    } else if let Some(color) = name.strip_suffix("_bed") {
        bed(&mut cx, color, facing, &base);
    } else if name.ends_with("shulker_box") {
        shulker_box(&mut cx, name, facing, &base);
    } else if name.ends_with("_sign") {
        sign(&mut cx, name, facing, &base);
    } else if name.ends_with("_banner") {
        banner(&mut cx, name, facing, &base);
    } else if name.ends_with("_skull") || (name.ends_with("_head") && name != "piston_head") {
        skull(&mut cx, name, facing, &base);
    } else {
        match name {
            "bell" => bell(&mut cx, &base),
            "decorated_pot" => decorated_pot(&mut cx, facing, &base),
            "conduit" => {
                // ConduitRenderer, inactive: the shell, turned by its (zero) active rotation.
                let m = mul(&base, &translate(0.5, 0.5, 0.5));
                cx.layer("minecraft:conduit#shell", "entity/conduit/base", &m);
            }
            "lectern" => lectern(&mut cx, facing, &base),
            "enchanting_table" => enchanting_table(&mut cx, &base),
            _ => {}
        }
    }
}

/// `ChestRenderer`: turned to face, lid and lock raised by `-(openness · π/2)`.
fn chest(cx: &mut Ctx, name: &str, facing: &str, base: &M4) {
    let kind = cx.be.state.get("type").unwrap_or("single");
    let (layer, suffix) = match kind {
        "left" => ("minecraft:double_chest_left#main", "_left"),
        "right" => ("minecraft:double_chest_right#main", "_right"),
        _ => ("minecraft:chest#main", ""),
    };
    let texture = if name == "ender_chest" {
        "entity/chest/ender".to_owned()
    } else if christmas() {
        format!("entity/chest/christmas{suffix}")
    } else if name == "trapped_chest" {
        format!("entity/chest/trapped{suffix}")
    } else {
        format!("entity/chest/normal{suffix}")
    };
    let mut m = mul(base, &translate(0.5, 0.5, 0.5));
    m = mul(&m, &rot_y((-y_rot(facing)).to_radians()));
    m = mul(&m, &translate(-0.5, -0.5, -0.5));
    // 1 - (1 - o)^3: the lid eases out.
    let o = 1.0 - cx.be.open;
    let lid = -((1.0 - o * o * o) * (PI / 2.0));
    cx.layer_with(layer, &texture, &m, &mut |part| match part {
        "lid" | "lock" => PartPose {
            rot: Some([lid, 0.0, 0.0]),
            ..Default::default()
        },
        _ => PartPose::default(),
    });
}

/// `BedRenderer.renderPiece`: each half draws its own piece.
fn bed(cx: &mut Ctx, color: &str, facing: &str, base: &M4) {
    let head = cx.be.state.get("part") == Some("head");
    let layer = if head {
        "minecraft:bed_head#main"
    } else {
        "minecraft:bed_foot#main"
    };
    let mut m = mul(base, &translate(0.0, 0.5625, 0.0));
    m = mul(&m, &rot_x(PI / 2.0));
    m = mul(&m, &translate(0.5, 0.5, 0.5));
    m = mul(&m, &rot_z((180.0 + y_rot(facing)).to_radians()));
    m = mul(&m, &translate(-0.5, -0.5, -0.5));
    cx.layer(layer, &format!("entity/bed/{color}"), &m);
}

/// `Direction.getRotation`.
fn direction_rotation(facing: &str) -> M4 {
    let h = PI / 2.0;
    match facing {
        "down" => rot_x(PI),
        "north" => mul(&rot_x(h), &rot_z(PI)),
        "south" => rot_x(h),
        "west" => mul(&rot_x(h), &rot_z(h)),
        "east" => mul(&rot_x(h), &rot_z(-h)),
        _ => translate(0.0, 0.0, 0.0),
    }
}

/// `ShulkerBoxRenderer`: the lid rises half a block and turns 270° as the box opens.
fn shulker_box(cx: &mut Ctx, name: &str, facing: &str, base: &M4) {
    let texture = match name.strip_suffix("_shulker_box") {
        Some(color) => format!("entity/shulker/shulker_{color}"),
        None => "entity/shulker/shulker".to_owned(),
    };
    let facing = cx.be.state.get("facing").unwrap_or(facing);
    let mut m = mul(base, &translate(0.5, 0.5, 0.5));
    m = mul(&m, &scale(0.9995, 0.9995, 0.9995));
    m = mul(&m, &direction_rotation(facing));
    m = mul(&m, &scale(1.0, -1.0, -1.0));
    m = mul(&m, &translate(0.0, -1.0, 0.0));
    let p = cx.be.open;
    let Some(l) = layer("minecraft:shulker#main") else {
        return;
    };
    // ShulkerModel.parts(): the base and the lid (the head is the mob's).
    for part in ["base", "lid"] {
        if let Some(part) = l.root.child(part) {
            cx.part(&texture, false, part, &m, [1.0; 3], &mut |name| {
                if name == "lid" {
                    PartPose {
                        pos: Some([0.0, 24.0 - p * 0.5 * 16.0, 0.0]),
                        rot: Some([0.0, (270.0 * p).to_radians(), 0.0]),
                        hidden: false,
                    }
                } else {
                    PartPose::default()
                }
            });
        }
    }
}

/// `SignRenderer` and `HangingSignRenderer` (the board only; text isn't drawn yet).
fn sign(cx: &mut Ctx, name: &str, facing: &str, base: &M4) {
    let hanging = name.ends_with("_hanging_sign");
    let wall = name.contains("_wall_");
    let wood = name
        .trim_end_matches("_sign")
        .trim_end_matches("_hanging")
        .trim_end_matches("_wall");
    // SignBlock.getYRotationDegrees: the facing on walls, the 16-step rotation otherwise.
    let y = if wall {
        y_rot(facing)
    } else {
        segment_degrees(cx.be.state)
    };
    if hanging {
        let mut m = mul(base, &translate(0.5, 0.9375, 0.5));
        m = mul(&m, &rot_y((-y).to_radians()));
        m = mul(&m, &translate(0.0, -0.3125, 0.0));
        sign_text(cx, &m, true);
        m = mul(&m, &scale(1.0, -1.0, -1.0));
        // HangingSignModel.evaluateVisibleParts.
        let attached = !wall && cx.be.state.get("attached") == Some("true");
        cx.layer_with(
            &format!("minecraft:hanging_sign/{wood}#main"),
            &format!("entity/signs/hanging/{wood}"),
            &m,
            &mut |part| PartPose {
                hidden: match part {
                    "plank" => !wall,
                    "vChains" => !attached,
                    "normalChains" => attached,
                    _ => false,
                },
                ..Default::default()
            },
        );
    } else {
        let s = 0.6666667;
        let mut m = mul(base, &translate(0.5, 0.75 * s, 0.5));
        m = mul(&m, &rot_y((-y).to_radians()));
        if wall {
            m = mul(&m, &translate(0.0, -0.3125, -0.4375));
        }
        sign_text(cx, &m, false);
        m = mul(&m, &scale(s, -s, -s));
        cx.layer_with(
            &format!("minecraft:sign/{wood}#main"),
            &format!("entity/signs/{wood}"),
            &m,
            &mut |part| PartPose {
                hidden: part == "stick" && wall,
                ..Default::default()
            },
        );
    }
}

/// `DyeColor.getTextColor`, by dye id.
const DYE_TEXT: [u32; 16] = [
    0xFFFFFF, 0xFF681F, 0xFF00FF, 0x9AC0CD, 0xFFFF00, 0xBFFF00, 0xFF69B4, 0x808080, 0xD3D3D3,
    0x00FFFF, 0xA020F0, 0x0000FF, 0x8B4513, 0x00FF00, 0xFF0000, 0x000000,
];

/// `SignRenderer.renderSignText` for both sides: four lines of the stored text components,
/// each cut to the line width, centred, in the dye's darkened colour (or the full colour,
/// lit fully and outlined when close, for glowing text). `m` is the sign's `translateSign`
/// pose.
fn sign_text(cx: &mut Ctx, m: &M4, hanging: bool) {
    let Some(font) = cx.be.font else { return };
    let Some(data) = cx.be.data else { return };
    // SignBlockEntity / HangingSignBlockEntity metrics and the renderers' text placement.
    let (line_height, max_width, text_scale, offset) = if hanging {
        (9.0, 60.0, 0.9, [0.0, -0.32, 0.073])
    } else {
        (10.0, 90.0, 0.6666667, [0.0, 0.33333334, 0.046666667])
    };
    for (key, front) in [("front_text", true), ("back_text", false)] {
        let Some(text) = data.get(key) else { continue };
        let lines: Vec<String> = text
            .get("messages")
            .and_then(Nbt::as_list)
            .map(|l| {
                l.iter()
                    .map(|m| {
                        let plain = m
                            .as_str()
                            .map(mc_protocol::text::json_str_to_plain)
                            .unwrap_or_default();
                        // The first line of Font.split at the maximum width.
                        font.wrap(&plain, max_width)
                            .into_iter()
                            .next()
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        if lines.iter().all(|l| l.trim().is_empty()) {
            continue;
        }
        let dye_id = text
            .get("color")
            .and_then(Nbt::as_str)
            .and_then(dye)
            .unwrap_or(15);
        let glowing = text
            .get("has_glowing_text")
            .and_then(Nbt::as_i64)
            .unwrap_or(0)
            != 0;
        let color = DYE_TEXT[dye_id];
        // getDarkColor: 0.4 of the text colour; glowing black text gets a cream outline.
        let dark = if color == 0 && glowing {
            0xF0EBCC
        } else {
            let c = |s: u32| (((color >> s) & 0xFF) as f64 * 0.4) as u32;
            c(16) << 16 | c(8) << 8 | c(0)
        };
        let (main, light, outline) = if glowing {
            // isOutlineVisible: black text always, others within 16 blocks.
            let outline = color == 0 || cx.be.camera_dist_sq < 16.0 * 16.0;
            (color, cx.be.full_light, outline.then_some(dark))
        } else {
            (dark, cx.be.light, None)
        };
        // translateSignText.
        let mut t = *m;
        if !front {
            t = mul(&t, &rot_y(PI));
        }
        let f = 0.015625 * text_scale;
        t = mul(&t, &translate(offset[0], offset[1], offset[2]));
        t = mul(&t, &scale(f, -f, f));
        let top = -(4.0 * line_height / 2.0);
        for (i, line) in lines.iter().enumerate() {
            let x = -font.width(line) / 2.0;
            let y = i as f32 * line_height + top;
            if let Some(o) = outline {
                for (dx, dy) in [
                    (-1.0, -1.0),
                    (-1.0, 0.0),
                    (-1.0, 1.0),
                    (0.0, -1.0),
                    (0.0, 1.0),
                    (1.0, -1.0),
                    (1.0, 0.0),
                    (1.0, 1.0),
                ] {
                    glyphs(cx, font, line, &t, x + dx, y + dy, o, light);
                }
            }
            glyphs(cx, font, line, &t, x, y, main, light);
        }
    }
}

/// `Font.drawInBatch` without shadow: one quad per glyph in text pixels under `m`, coloured
/// by the lightmap only (text has no directional shading).
#[allow(clippy::too_many_arguments)]
fn glyphs(cx: &mut Ctx, font: &Font, s: &str, m: &M4, x: f32, y: f32, rgb: u32, light: [f32; 3]) {
    let c: [u8; 3] = std::array::from_fn(|i| {
        let v = ((rgb >> (16 - 8 * i)) & 0xFF) as f32 / 255.0;
        (v * light[i] * 255.0).round().clamp(0.0, 255.0) as u8
    });
    let mut pen = x;
    let mut by_page: Vec<(usize, Vec<EntityVertex>)> = Vec::new();
    for ch in s.chars() {
        let adv = font.advance(ch);
        if ch != ' ' {
            if let Some(g) = font.glyph(ch) {
                let page = &font.pages[g.page];
                let (pw, ph) = (page.width as f32, page.height as f32);
                let (gx, gy) = (pen, y + g.y_offset);
                let (gw, gh) = (g.cell_w as f32 * g.scale, g.cell_h as f32 * g.scale);
                let (u0, v0) = (g.u as f32 / pw, g.v as f32 / ph);
                let (u1, v1) = ((g.u + g.cell_w) as f32 / pw, (g.v + g.cell_h) as f32 / ph);
                let corner = |px: f32, py: f32, u: f32, v: f32| EntityVertex {
                    pos: crate::entity::apply(m, [px, py, 0.0], 1.0),
                    uv: [u, v],
                    color: [c[0], c[1], c[2], 255],
                };
                let q = [
                    corner(gx, gy, u0, v0),
                    corner(gx, gy + gh, u0, v1),
                    corner(gx + gw, gy + gh, u1, v1),
                    corner(gx + gw, gy, u1, v0),
                ];
                let list = match by_page.iter_mut().position(|p| p.0 == g.page) {
                    Some(i) => &mut by_page[i].1,
                    None => {
                        by_page.push((g.page, Vec::new()));
                        &mut by_page.last_mut().unwrap().1
                    }
                };
                list.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        }
        pen += adv;
    }
    for (page, verts) in by_page {
        (cx.out)(&format!("#font/{page}"), true, &verts);
    }
}

/// `BannerRenderer`: pole and bar, then the flag in the base texture and each pattern tinted
/// on top, waving with the game time.
fn banner(cx: &mut Ctx, name: &str, facing: &str, base: &M4) {
    let wall = name.contains("_wall_");
    let color = name.trim_end_matches("_banner").trim_end_matches("_wall");
    let Some(color) = dye(color) else { return };
    let Some(l) = layer("minecraft:banner#main") else {
        return;
    };
    let mut m;
    if wall {
        m = mul(base, &translate(0.5, -0.16666667, 0.5));
        m = mul(&m, &rot_y((-y_rot(facing)).to_radians()));
        m = mul(&m, &translate(0.0, -0.3125, -0.4375));
    } else {
        m = mul(base, &translate(0.5, 0.5, 0.5));
        m = mul(&m, &rot_y((-segment_degrees(cx.be.state)).to_radians()));
    }
    m = mul(&m, &scale(0.6666667, -0.6666667, -0.6666667));
    let none = &mut |_: &str| PartPose::default();
    for part in ["pole", "bar"] {
        if part == "pole" && wall {
            continue;
        }
        if let Some(p) = l.root.child(part) {
            cx.part("entity/banner_base", false, p, &m, [1.0; 3], none);
        }
    }
    let Some(flag) = l.root.child("flag") else {
        return;
    };
    let [x, y, z] = cx.be.pos;
    let phase = ((x as i64 * 7 + y as i64 * 9 + z as i64 * 13 + cx.be.game_time).rem_euclid(100)
        as f32
        + cx.be.partial)
        / 100.0;
    let x_rot = (-0.0125 + 0.01 * (2.0 * PI * phase).cos()) * PI;
    let flag_pose = &mut |_: &str| PartPose {
        pos: Some([0.0, -32.0, 0.0]),
        rot: Some([x_rot, 0.0, 0.0]),
        hidden: false,
    };
    cx.part("entity/banner_base", false, flag, &m, [1.0; 3], flag_pose);
    // BannerBlockEntity.createPatterns: the base colour, then the stored layers; at most 17
    // are drawn.
    let mut layers = vec![("base".to_owned(), color)];
    if let Some(list) = cx
        .be
        .data
        .and_then(|d| d.get("Patterns"))
        .and_then(Nbt::as_list)
    {
        for p in list {
            let code = p.get("Pattern").and_then(Nbt::as_str);
            let name = PATTERNS.iter().find(|(c, _)| Some(*c) == code);
            let dye = p.get("Color").and_then(Nbt::as_i64).unwrap_or(0) as usize;
            if let Some((_, name)) = name {
                layers.push(((*name).to_owned(), dye.min(15)));
            }
        }
    }
    for (pattern, dye) in layers.into_iter().take(17) {
        let texture = format!("entity/banner/{pattern}");
        cx.part(&texture, true, flag, &m, rgb(DYE[dye]), flag_pose);
    }
}

/// `SkullBlockRenderer` with the head models' `setupAnim` at animation 0.
fn skull(cx: &mut Ctx, name: &str, facing: &str, base: &M4) {
    let wall = name.contains("_wall_");
    let kind = name
        .trim_end_matches("_skull")
        .trim_end_matches("_head")
        .trim_end_matches("_wall");
    let player_skin;
    let (layer, texture) = match kind {
        "skeleton" => ("minecraft:skeleton_skull#main", "entity/skeleton/skeleton"),
        "wither_skeleton" => (
            "minecraft:wither_skeleton_skull#main",
            "entity/skeleton/wither_skeleton",
        ),
        "zombie" => ("minecraft:zombie_head#main", "entity/zombie/zombie"),
        "creeper" => ("minecraft:creeper_head#main", "entity/creeper/creeper"),
        "dragon" => ("minecraft:dragon_skull#main", "entity/enderdragon/dragon"),
        "piglin" => ("minecraft:piglin_head#main", "entity/piglin/piglin"),
        "player" => {
            // Offline servers give no skins: the owner's default skin, else Steve.
            player_skin = skull_owner(cx.be.data).map_or_else(
                || "entity/player/wide/steve".to_owned(),
                |uuid| crate::entity::default_skin(uuid).0,
            );
            ("minecraft:player_head#main", player_skin.as_str())
        }
        _ => return,
    };
    // Rotation: 22.5° steps on the floor, the wall's facing (2 + 2D value) * 4 steps.
    let steps = if wall {
        let d2 = match facing {
            "west" => 1,
            "north" => 2,
            "east" => 3,
            _ => 0,
        };
        ((2 + d2) * 4) as f32
    } else {
        segment_degrees(cx.be.state) / 22.5
    };
    let y = (22.5 * steps).to_radians();
    let mut m = if wall {
        let (sx, sz) = match facing {
            "north" => (0.0, -1.0),
            "south" => (0.0, 1.0),
            "west" => (-1.0, 0.0),
            _ => (1.0, 0.0),
        };
        mul(base, &translate(0.5 - sx * 0.25, 0.25, 0.5 - sz * 0.25))
    } else {
        mul(base, &translate(0.5, 0.0, 0.5))
    };
    m = mul(&m, &scale(-1.0, -1.0, 1.0));
    if kind == "dragon" {
        // DragonHeadModel.renderToBuffer.
        m = mul(&m, &translate(0.0, -0.374375, 0.0));
        m = mul(&m, &scale(0.75, 0.75, 0.75));
    }
    cx.layer_with(layer, texture, &m, &mut |part| match part {
        "head" => PartPose {
            rot: Some([0.0, y, 0.0]),
            ..Default::default()
        },
        // DragonHeadModel: (sin(0) + 1) * 0.2.
        "jaw" => PartPose {
            rot: Some([0.2, 0.0, 0.0]),
            ..Default::default()
        },
        // PiglinHeadModel: ±(cos(0) + 2.5) * 0.2.
        "left_ear" => PartPose {
            rot: Some([0.0, 0.0, -0.7]),
            ..Default::default()
        },
        "right_ear" => PartPose {
            rot: Some([0.0, 0.0, 0.7]),
            ..Default::default()
        },
        _ => PartPose::default(),
    });
}

/// The `SkullOwner.Id` int array of a player head.
fn skull_owner(data: Option<&Nbt>) -> Option<u128> {
    match data?.get("SkullOwner")?.get("Id")? {
        Nbt::IntArray(a) if a.len() == 4 => Some(
            a.iter()
                .fold(0u128, |acc, &i| acc << 32 | (i as u32) as u128),
        ),
        _ => None,
    }
}

/// `BellRenderer`: the bell swings away from the side it was hit on.
fn bell(cx: &mut Ctx, base: &M4) {
    let (mut x, mut z) = (0.0, 0.0);
    if let Some((t, dir)) = cx.be.bell {
        let s = (t / PI).sin() / (4.0 + t / 3.0);
        // Direction.from3DDataValue: 2 north, 3 south, 4 west, 5 east.
        match dir {
            2 => x = -s,
            3 => x = s,
            5 => z = -s,
            4 => z = s,
            _ => {}
        }
    }
    cx.layer_with(
        "minecraft:bell#main",
        "entity/bell/bell_body",
        base,
        &mut |part| match part {
            "bell_body" => PartPose {
                rot: Some([x, 0.0, z]),
                ..Default::default()
            },
            _ => PartPose::default(),
        },
    );
}

/// `DecoratedPotRenderer` (without the wobble): neck, top and bottom, and a sherd pattern or
/// plain side on each face.
fn decorated_pot(cx: &mut Ctx, facing: &str, base: &M4) {
    let mut m = mul(base, &translate(0.5, 0.0, 0.5));
    m = mul(&m, &rot_y((180.0 - y_rot(facing)).to_radians()));
    m = mul(&m, &translate(-0.5, 0.0, -0.5));
    cx.layer(
        "minecraft:decorated_pot_base#main",
        "entity/decorated_pot/decorated_pot_base",
        &m,
    );
    let Some(sides) = layer("minecraft:decorated_pot_sides#main") else {
        return;
    };
    // DecoratedPotBlockEntity.Decorations: back, left, right, front.
    let sherds: Vec<&str> = cx
        .be
        .data
        .and_then(|d| d.get("sherds"))
        .and_then(Nbt::as_list)
        .map(|l| l.iter().filter_map(Nbt::as_str).collect())
        .unwrap_or_default();
    for (i, side) in ["back", "left", "right", "front"].into_iter().enumerate() {
        let texture = match sherds.get(i).map(|s| s.trim_start_matches("minecraft:")) {
            Some(s) if s.ends_with("_pottery_sherd") => format!(
                "entity/decorated_pot/{}_pottery_pattern",
                s.trim_end_matches("_pottery_sherd")
            ),
            _ => "entity/decorated_pot/decorated_pot_side".to_owned(),
        };
        if let Some(p) = sides.root.child(side) {
            cx.part(&texture, false, p, &m, [1.0; 3], &mut |_| {
                PartPose::default()
            });
        }
    }
}

/// `BookModel.setupAnim`.
fn book_pose(
    time: f32,
    right_flip: f32,
    left_flip: f32,
    open: f32,
) -> impl FnMut(&str) -> PartPose {
    let f = ((time * 0.02).sin() * 0.1 + 1.25) * open;
    move |part| {
        let y = match part {
            "left_lid" => PI + f,
            "right_lid" => -f,
            "left_pages" => f,
            "right_pages" => -f,
            "flip_page1" => f - f * 2.0 * right_flip,
            "flip_page2" => f - f * 2.0 * left_flip,
            _ => return PartPose::default(),
        };
        let pos = match part {
            "left_pages" | "right_pages" | "flip_page1" | "flip_page2" => Some([f.sin(), 0.0, 0.0]),
            _ => None,
        };
        PartPose {
            pos,
            rot: Some([0.0, y, 0.0]),
            hidden: false,
        }
    }
}

/// `LecternRenderer`: an open book lying on the slope.
fn lectern(cx: &mut Ctx, facing: &str, base: &M4) {
    if cx.be.state.get("has_book") != Some("true") {
        return;
    }
    // Direction.getClockWise.
    let clockwise = match facing {
        "north" => "east",
        "east" => "south",
        "south" => "west",
        _ => "north",
    };
    let mut m = mul(base, &translate(0.5, 1.0625, 0.5));
    m = mul(&m, &rot_y((-y_rot(clockwise)).to_radians()));
    m = mul(&m, &rot_z(67.5f32.to_radians()));
    m = mul(&m, &translate(0.0, -0.125, 0.0));
    cx.layer_with(
        "minecraft:book#main",
        "entity/enchanting_table_book",
        &m,
        &mut book_pose(0.0, 0.1, 0.9, 1.2),
    );
}

/// `EnchantTableRenderer`: the book bobs, turns towards the nearest player and opens.
fn enchanting_table(cx: &mut Ctx, base: &M4) {
    let b = cx.be.book;
    let mut m = mul(base, &translate(0.5, 0.75, 0.5));
    m = mul(&m, &translate(0.0, 0.1 + (b.time * 0.1).sin() * 0.01, 0.0));
    m = mul(&m, &rot_y(-b.rot));
    m = mul(&m, &rot_z(80f32.to_radians()));
    let frac = |v: f32| v - v.floor();
    let right = (frac(b.flip + 0.25) * 1.6 - 0.3).clamp(0.0, 1.0);
    let left = (frac(b.flip + 0.75) * 1.6 - 0.3).clamp(0.0, 1.0);
    cx.layer_with(
        "minecraft:book#main",
        "entity/enchanting_table_book",
        &m,
        &mut book_pose(b.time, right, left, b.open),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(state: &str, props: &[(&str, &str)]) -> Vec<(String, bool, Vec<EntityVertex>)> {
        let state = BlockState::from_name(state, props).expect(state);
        let mut out = Vec::new();
        emit(
            &BlockEntityView {
                state,
                pos: [0, 64, 0],
                rel: [0.0; 3],
                data: None,
                open: 0.0,
                bell: None,
                book: Book::default(),
                game_time: 0,
                partial: 0.0,
                light: [1.0; 3],
                full_light: [1.0; 3],
                camera_dist_sq: 0.0,
                font: None,
            },
            &mut |t, tr, v| out.push((t.to_owned(), tr, v.to_vec())),
        );
        out
    }

    fn bounds(v: &[EntityVertex]) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for v in v {
            for a in 0..3 {
                lo[a] = lo[a].min(v.pos[a]);
                hi[a] = hi[a].max(v.pos[a]);
            }
        }
        (lo, hi)
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    #[test]
    fn closed_chest_fills_its_block_shape() {
        let out = draw("chest", &[("facing", "north"), ("type", "single")]);
        assert_eq!(out.len(), 1);
        assert!(out[0].0 == "entity/chest/normal" || out[0].0 == "entity/chest/christmas");
        // ChestBlock's shape: 1..15 across, 0..14 high (in pixels); the latch sticks out a pixel.
        let (lo, hi) = bounds(&out[0].2);
        assert!(close(lo, [1.0 / 16.0, 0.0, 0.0]), "{lo:?}");
        assert!(close(hi, [15.0 / 16.0, 14.0 / 16.0, 15.0 / 16.0]), "{hi:?}");
        // Facing north, the latch is on the north side (z < 1/16).
        let latch = out[0]
            .2
            .iter()
            .filter(|v| v.pos[2] < 1.0 / 16.0 - 1e-4)
            .count();
        assert!(latch > 0);
    }

    #[test]
    fn bed_halves_lie_flat() {
        for part in ["head", "foot"] {
            let out = draw("red_bed", &[("facing", "south"), ("part", part)]);
            assert_eq!(out[0].0, "entity/bed/red");
            let (lo, hi) = bounds(&out[0].2);
            // Mattress top at 9/16, legs down to the floor, within the block.
            assert!(
                close([lo[1], hi[1], 0.0], [0.0, 9.0 / 16.0, 0.0]),
                "{part}: {lo:?} {hi:?}"
            );
            assert!(lo[0] >= -1e-4 && hi[0] <= 1.0 + 1e-4 && lo[2] >= -1e-4 && hi[2] <= 1.0 + 1e-4);
        }
    }

    #[test]
    fn signs_sit_where_their_hitboxes_are() {
        // Standing sign: board 24x12 pixels scaled by 2/3 above a stick from the floor.
        let out = draw("oak_sign", &[("rotation", "0")]);
        assert_eq!(out[0].0, "entity/signs/oak");
        let (lo, hi) = bounds(&out[0].2);
        // Stick from the floor; the board's top edge pokes 1/12 block above the block.
        assert!(
            lo[1].abs() < 1e-3 && (hi[1] - 13.0 / 12.0).abs() < 1e-3,
            "{lo:?} {hi:?}"
        );
        // Wall sign facing south hangs on the north wall of its block, without a stick.
        let out = draw("oak_wall_sign", &[("facing", "south")]);
        let (lo, hi) = bounds(&out[0].2);
        assert!(lo[2] > -1e-3 && hi[2] < 0.15, "{lo:?} {hi:?}");
        assert!(lo[1] > 0.2 && hi[1] < 0.8, "{lo:?} {hi:?}");
    }

    #[test]
    fn banners_draw_base_then_tinted_patterns() {
        let out = draw("red_banner", &[("rotation", "0")]);
        let textures: Vec<(&str, bool)> = out.iter().map(|o| (o.0.as_str(), o.1)).collect();
        assert_eq!(
            textures,
            [
                ("entity/banner_base", false),
                ("entity/banner_base", false),
                ("entity/banner_base", false),
                ("entity/banner/base", true),
            ]
        );
        // Tinted red (0xB02E26) at full light: the brightest face keeps the dye colour.
        let max_r = out[3].2.iter().map(|v| v.color[0]).max().unwrap();
        assert_eq!(max_r, 0xB0);
        // A standing banner: the pole from the floor, the bar 1 5/6 blocks up.
        let (lo, _) = bounds(&out[0].2);
        let (_, hi) = bounds(&out[1].2);
        assert!(
            lo[1].abs() < 1e-3 && (hi[1] - 11.0 / 6.0).abs() < 1e-3,
            "{lo:?} {hi:?}"
        );
    }

    #[test]
    fn every_renderer_finds_its_layer() {
        for (block, props) in [
            ("ender_chest", &[("facing", "east")][..]),
            ("trapped_chest", &[("type", "left")]),
            ("shulker_box", &[("facing", "up")]),
            ("lime_shulker_box", &[("facing", "down")]),
            ("cherry_hanging_sign", &[("attached", "true")]),
            ("bamboo_wall_hanging_sign", &[("facing", "west")]),
            ("skeleton_skull", &[]),
            ("creeper_wall_head", &[("facing", "north")]),
            ("dragon_head", &[]),
            ("piglin_head", &[]),
            ("player_head", &[]),
            ("bell", &[]),
            ("decorated_pot", &[]),
            ("conduit", &[]),
            ("enchanting_table", &[]),
            ("lectern", &[("has_book", "true")]),
            ("blue_wall_banner", &[("facing", "north")]),
        ] {
            let out = draw(block, props);
            assert!(
                !out.is_empty() && out.iter().all(|o| !o.2.is_empty()),
                "{block}"
            );
        }
        assert!(draw("lectern", &[("has_book", "false")]).is_empty());
        assert!(draw("stone", &[]).is_empty());
    }
}
