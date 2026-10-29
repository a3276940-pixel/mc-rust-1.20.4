//! Block models from the user's jar: blockstate files (variants / multipart) resolved to model
//! JSON (parent chains, texture variables, elements), baked into quads per block state.
//!
//! Geometry follows vanilla's `FaceBakery`: the same corner order per face, default UVs derived
//! from the element bounds, face UV rotation, element rotation with optional rescale, and
//! variant rotation (x then y, both clockwise as seen along the axis).

use mc_assets::Assets;
use mc_protocol::json::Json;
use mc_world::registry::{self, BlockState};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Dir {
    pub const ALL: [Dir; 6] = [
        Dir::Down,
        Dir::Up,
        Dir::North,
        Dir::South,
        Dir::West,
        Dir::East,
    ];

    pub fn normal(self) -> [i32; 3] {
        match self {
            Dir::Down => [0, -1, 0],
            Dir::Up => [0, 1, 0],
            Dir::North => [0, 0, -1],
            Dir::South => [0, 0, 1],
            Dir::West => [-1, 0, 0],
            Dir::East => [1, 0, 0],
        }
    }

    pub fn opposite(self) -> Dir {
        match self {
            Dir::Down => Dir::Up,
            Dir::Up => Dir::Down,
            Dir::North => Dir::South,
            Dir::South => Dir::North,
            Dir::West => Dir::East,
            Dir::East => Dir::West,
        }
    }

    pub fn bit(self) -> u8 {
        1 << self as u8
    }

    fn parse(s: &str) -> Option<Dir> {
        Some(match s {
            "down" | "bottom" => Dir::Down,
            "up" | "top" => Dir::Up,
            "north" => Dir::North,
            "south" => Dir::South,
            "west" => Dir::West,
            "east" => Dir::East,
            _ => return None,
        })
    }

    /// Closest direction to a (rotated) normal.
    fn from_vec(v: [f32; 3]) -> Dir {
        let mut best = (Dir::Up, f32::MIN);
        for d in Dir::ALL {
            let n = d.normal();
            let dot = v[0] * n[0] as f32 + v[1] * n[1] as f32 + v[2] * n[2] as f32;
            if dot > best.1 {
                best = (d, dot);
            }
        }
        best.0
    }

    /// Vanilla face shading (`ClientLevel.getShade` for the overworld).
    pub fn shade(self) -> f32 {
        match self {
            Dir::Down => 0.5,
            Dir::Up => 1.0,
            Dir::North | Dir::South => 0.8,
            Dir::West | Dir::East => 0.6,
        }
    }
}

/// A baked quad in block-local coordinates (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakedQuad {
    pub pos: [[f32; 3]; 4],
    /// Sprite-local texture coordinates (0..1).
    pub uv: [[f32; 2]; 4],
    pub sprite: u16,
    /// Skip this quad when the neighbour in this direction occludes.
    pub cull: Option<Dir>,
    /// Facing after rotation, for lighting and shading.
    pub face: Dir,
    pub tint: bool,
    pub shade: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fluid {
    Water,
    Lava,
}

/// Which colour tinted faces (`tintindex >= 0`) take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    None,
    Grass,
    Foliage,
    Water,
    Fixed(u32),
}

#[derive(Clone, Debug, Default)]
pub struct BakedState {
    pub quads: Vec<BakedQuad>,
    pub fluid: Option<(Fluid, u8)>,
}

// ---- Raw model JSON ----

struct Face {
    uv: Option<[f32; 4]>,
    texture: String,
    cull: Option<Dir>,
    rotation: i32,
    tint: bool,
}

struct Element {
    from: [f32; 3],
    to: [f32; 3],
    /// (origin, axis 0=x 1=y 2=z, angle degrees, rescale)
    rotation: Option<([f32; 3], usize, f32, bool)>,
    shade: bool,
    faces: Vec<(Dir, Face)>,
}

struct RawModel {
    parent: Option<String>,
    textures: Vec<(String, String)>,
    elements: Option<Rc<Vec<Element>>>,
    /// `display.gui`: rotation (degrees), translation (1/16 block), scale.
    gui: Option<GuiTransform>,
}

/// An item's inventory icon model.
#[derive(Clone, Debug)]
pub enum ItemModel {
    /// Drawn flat: texture ids of `layer0`, `layer1`, ...
    Flat(Vec<String>),
    /// A 3D model posed by its `display.gui` transform. Quad sprites index `Baker::sprites`.
    Model {
        quads: Vec<BakedQuad>,
        gui: GuiTransform,
    },
}

/// How a model is posed in inventory slots (`ItemTransform`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiTransform {
    pub rotation: [f32; 3],
    pub translation: [f32; 3],
    pub scale: [f32; 3],
}

fn arr3(j: Option<&Json>) -> Option<[f32; 3]> {
    let a = j?.as_array()?;
    Some([
        a.first()?.as_f64()? as f32,
        a.get(1)?.as_f64()? as f32,
        a.get(2)?.as_f64()? as f32,
    ])
}

fn parse_model(text: &str) -> Option<RawModel> {
    let j = Json::parse(text).ok()?;
    let parent = j.get("parent").and_then(Json::as_str).map(str::to_owned);
    let textures = match j.get("textures") {
        Some(Json::Object(t)) => t
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect(),
        _ => Vec::new(),
    };
    let elements = j.get("elements").and_then(Json::as_array).map(|els| {
        Rc::new(
            els.iter()
                .filter_map(|e| {
                    let rotation = e.get("rotation").and_then(|r| {
                        let axis = match r.get("axis")?.as_str()? {
                            "x" => 0,
                            "y" => 1,
                            _ => 2,
                        };
                        let rescale = matches!(r.get("rescale"), Some(Json::Bool(true)));
                        Some((
                            arr3(r.get("origin"))?,
                            axis,
                            r.get("angle")?.as_f64()? as f32,
                            rescale,
                        ))
                    });
                    let faces = match e.get("faces") {
                        Some(Json::Object(f)) => f
                            .iter()
                            .filter_map(|(k, v)| {
                                let uv = v.get("uv").and_then(Json::as_array).and_then(|a| {
                                    Some([
                                        a.first()?.as_f64()? as f32,
                                        a.get(1)?.as_f64()? as f32,
                                        a.get(2)?.as_f64()? as f32,
                                        a.get(3)?.as_f64()? as f32,
                                    ])
                                });
                                Some((
                                    Dir::parse(k)?,
                                    Face {
                                        uv,
                                        texture: v.get("texture")?.as_str()?.to_owned(),
                                        cull: v
                                            .get("cullface")
                                            .and_then(Json::as_str)
                                            .and_then(Dir::parse),
                                        rotation: v
                                            .get("rotation")
                                            .and_then(Json::as_f64)
                                            .unwrap_or(0.0)
                                            as i32,
                                        tint: v
                                            .get("tintindex")
                                            .and_then(Json::as_f64)
                                            .is_some_and(|t| t >= 0.0),
                                    },
                                ))
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    Some(Element {
                        from: arr3(e.get("from"))?,
                        to: arr3(e.get("to"))?,
                        rotation,
                        shade: !matches!(e.get("shade"), Some(Json::Bool(false))),
                        faces,
                    })
                })
                .collect(),
        )
    });
    let gui = j
        .get("display")
        .and_then(|d| d.get("gui"))
        .map(|g| GuiTransform {
            rotation: arr3(g.get("rotation")).unwrap_or([0.0; 3]),
            translation: arr3(g.get("translation")).unwrap_or([0.0; 3]),
            scale: arr3(g.get("scale")).unwrap_or([1.0; 3]),
        });
    Some(RawModel {
        parent,
        textures,
        elements,
        gui,
    })
}

// ---- Blockstate JSON ----

#[derive(Clone)]
struct Variant {
    model: String,
    x: i32,
    y: i32,
}

enum Cond {
    Always,
    /// All of (property, accepted values).
    All(Vec<(String, Vec<String>)>),
    Or(Vec<Cond>),
    And(Vec<Cond>),
}

impl Cond {
    fn parse(j: Option<&Json>) -> Cond {
        let Some(Json::Object(o)) = j else {
            return Cond::Always;
        };
        if let Some(list) = j.and_then(|j| j.get("OR")).and_then(Json::as_array) {
            return Cond::Or(list.iter().map(|c| Cond::parse(Some(c))).collect());
        }
        if let Some(list) = j.and_then(|j| j.get("AND")).and_then(Json::as_array) {
            return Cond::And(list.iter().map(|c| Cond::parse(Some(c))).collect());
        }
        Cond::All(
            o.iter()
                .map(|(k, v)| {
                    let s = match v {
                        Json::String(s) => s.clone(),
                        Json::Bool(b) => b.to_string(),
                        Json::Number(n) => (*n as i64).to_string(),
                        _ => String::new(),
                    };
                    (k.clone(), s.split('|').map(str::to_owned).collect())
                })
                .collect(),
        )
    }

    fn matches(&self, props: &[(&str, &str)]) -> bool {
        match self {
            Cond::Always => true,
            Cond::All(list) => list.iter().all(|(k, vals)| {
                props
                    .iter()
                    .any(|(pk, pv)| pk == k && vals.iter().any(|v| v == pv))
            }),
            Cond::Or(c) => c.iter().any(|c| c.matches(props)),
            Cond::And(c) => c.iter().all(|c| c.matches(props)),
        }
    }
}

enum BlockStateDef {
    Variants(Vec<(Vec<(String, String)>, Variant)>),
    Multipart(Vec<(Cond, Variant)>),
}

fn first_variant(j: &Json) -> Option<Variant> {
    // A list means random weighted alternatives; take the first (vanilla picks per position).
    let v = match j {
        Json::Array(a) => a.first()?,
        other => other,
    };
    Some(Variant {
        model: v.get("model")?.as_str()?.to_owned(),
        x: v.get("x").and_then(Json::as_f64).unwrap_or(0.0) as i32,
        y: v.get("y").and_then(Json::as_f64).unwrap_or(0.0) as i32,
    })
}

fn parse_blockstate(text: &str) -> Option<BlockStateDef> {
    let j = Json::parse(text).ok()?;
    if let Some(Json::Object(vars)) = j.get("variants") {
        let list = vars
            .iter()
            .filter_map(|(key, v)| {
                let conds = key
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .filter_map(|kv| {
                        kv.split_once('=')
                            .map(|(a, b)| (a.to_owned(), b.to_owned()))
                    })
                    .collect();
                Some((conds, first_variant(v)?))
            })
            .collect();
        return Some(BlockStateDef::Variants(list));
    }
    let parts = j.get("multipart")?.as_array()?;
    Some(BlockStateDef::Multipart(
        parts
            .iter()
            .filter_map(|p| Some((Cond::parse(p.get("when")), first_variant(p.get("apply")?)?)))
            .collect(),
    ))
}

// ---- Baking ----

fn resource_path(id: &str, kind: &str, ext: &str) -> String {
    let (ns, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("assets/{ns}/{kind}/{path}.{ext}")
}

/// Normalised texture id ("minecraft:block/dirt").
pub fn texture_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

pub struct Baker<'a> {
    assets: &'a Assets,
    models: HashMap<String, Option<Rc<RawModel>>>,
    /// Texture id -> sprite index; filled while baking, the atlas is built from it afterwards.
    pub sprites: Vec<String>,
    sprite_index: HashMap<String, u16>,
    pub missing_models: usize,
}

type Mat3 = [[f32; 3]; 3];

fn rot_axis(axis: usize, deg: f32) -> Mat3 {
    let (s, c) = deg.to_radians().sin_cos();
    match axis {
        0 => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
        1 => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        _ => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
    }
}

fn mul_v(m: &Mat3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn mul_m(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut o = [[0.0; 3]; 3];
    for (r, row) in o.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    o
}

/// Corner order per face as in vanilla `FaceInfo` (true = max of that axis).
pub(crate) fn face_corners(d: Dir) -> [[bool; 3]; 4] {
    let (f, t) = (false, true);
    match d {
        Dir::Down => [[f, f, t], [f, f, f], [t, f, f], [t, f, t]],
        Dir::Up => [[f, t, f], [f, t, t], [t, t, t], [t, t, f]],
        Dir::North => [[t, t, f], [t, f, f], [f, f, f], [f, t, f]],
        Dir::South => [[f, t, t], [f, f, t], [t, f, t], [t, t, t]],
        Dir::West => [[f, t, f], [f, f, f], [f, f, t], [f, t, t]],
        Dir::East => [[t, t, t], [t, f, t], [t, f, f], [t, t, f]],
    }
}

/// Default UVs (0..16) for a face of an element spanning `from`..`to` (`FaceBakery`).
fn default_uv(d: Dir, from: [f32; 3], to: [f32; 3]) -> [f32; 4] {
    match d {
        Dir::Down => [from[0], 16.0 - to[2], to[0], 16.0 - from[2]],
        Dir::Up => [from[0], from[2], to[0], to[2]],
        Dir::North => [16.0 - to[0], 16.0 - to[1], 16.0 - from[0], 16.0 - from[1]],
        Dir::South => [from[0], 16.0 - to[1], to[0], 16.0 - from[1]],
        Dir::West => [from[2], 16.0 - to[1], to[2], 16.0 - from[1]],
        Dir::East => [16.0 - to[2], 16.0 - to[1], 16.0 - from[2], 16.0 - from[1]],
    }
}

impl<'a> Baker<'a> {
    pub fn new(assets: &'a Assets) -> Baker<'a> {
        let mut b = Baker {
            assets,
            models: HashMap::new(),
            sprites: Vec::new(),
            sprite_index: HashMap::new(),
            missing_models: 0,
        };
        b.sprite("minecraft:missingno"); // index 0
        b
    }

    pub fn sprite(&mut self, id: &str) -> u16 {
        let id = texture_id(id);
        if let Some(&i) = self.sprite_index.get(&id) {
            return i;
        }
        let i = self.sprites.len() as u16;
        self.sprites.push(id.clone());
        self.sprite_index.insert(id, i);
        i
    }

    fn raw(&mut self, id: &str) -> Option<Rc<RawModel>> {
        let id = texture_id(id);
        if let Some(m) = self.models.get(&id) {
            return m.clone();
        }
        let m = self
            .assets
            .read(&resource_path(&id, "models", "json"))
            .and_then(|b| parse_model(&String::from_utf8_lossy(&b)))
            .map(Rc::new);
        self.models.insert(id, m.clone());
        m
    }

    /// Merged textures and the effective element list after following parents.
    #[allow(clippy::type_complexity)]
    fn resolve(&mut self, id: &str) -> Option<(HashMap<String, String>, Rc<Vec<Element>>)> {
        let mut textures = HashMap::new();
        let mut elements = None;
        let mut cur = Some(id.to_owned());
        for _ in 0..16 {
            let Some(name) = cur.take() else { break };
            let m = self.raw(&name)?;
            for (k, v) in &m.textures {
                textures.entry(k.clone()).or_insert_with(|| v.clone());
            }
            if elements.is_none() {
                elements = m.elements.clone();
            }
            cur = m.parent.clone();
        }
        Some((textures, elements.unwrap_or_default()))
    }

    fn resolve_texture<'t>(
        textures: &'t HashMap<String, String>,
        mut t: &'t str,
    ) -> Option<String> {
        for _ in 0..8 {
            match t.strip_prefix('#') {
                Some(var) => t = textures.get(var)?,
                None => return Some(t.to_owned()),
            }
        }
        None
    }

    fn bake_variant(&mut self, v: &Variant, out: &mut Vec<BakedQuad>) {
        let Some((textures, elements)) = self.resolve(&v.model) else {
            self.missing_models += 1;
            return;
        };
        let rot = mul_m(&rot_axis(1, -(v.y as f32)), &rot_axis(0, -(v.x as f32)));
        self.bake_elements(&textures, &elements, rot, out);
    }

    fn bake_elements(
        &mut self,
        textures: &HashMap<String, String>,
        elements: &[Element],
        rot: Mat3,
        out: &mut Vec<BakedQuad>,
    ) {
        let center = [0.5; 3];
        let apply = |p: [f32; 3]| {
            let r = mul_v(&rot, [p[0] - center[0], p[1] - center[1], p[2] - center[2]]);
            [r[0] + center[0], r[1] + center[1], r[2] + center[2]]
        };
        for el in elements.iter() {
            for (dir, face) in &el.faces {
                let sprite = match Self::resolve_texture(textures, &face.texture) {
                    Some(t) => self.sprite(&t),
                    None => 0,
                };
                let corners = face_corners(*dir);
                let mut pos = corners.map(|c| {
                    let p: [f32; 3] =
                        std::array::from_fn(|i| if c[i] { el.to[i] } else { el.from[i] } / 16.0);
                    p
                });
                if let Some((origin, axis, angle, rescale)) = el.rotation {
                    let m = rot_axis(axis, angle);
                    let o = origin.map(|v| v / 16.0);
                    let scale = if rescale {
                        1.0 / angle.to_radians().cos()
                    } else {
                        1.0
                    };
                    for p in pos.iter_mut() {
                        let mut r = mul_v(&m, [p[0] - o[0], p[1] - o[1], p[2] - o[2]]);
                        for (i, c) in r.iter_mut().enumerate() {
                            if i != axis {
                                *c *= scale;
                            }
                        }
                        *p = [r[0] + o[0], r[1] + o[1], r[2] + o[2]];
                    }
                }
                let pos = pos.map(apply);
                let uv16 = face.uv.unwrap_or_else(|| default_uv(*dir, el.from, el.to));
                let shift = ((face.rotation / 90).rem_euclid(4)) as usize;
                let uv = std::array::from_fn(|i| {
                    let k = (i + shift) % 4;
                    let u = if k < 2 { uv16[0] } else { uv16[2] };
                    let v = if k == 0 || k == 3 { uv16[1] } else { uv16[3] };
                    [u / 16.0, v / 16.0]
                });
                let rotate_dir = |d: Dir| {
                    let n = d.normal();
                    Dir::from_vec(mul_v(&rot, [n[0] as f32, n[1] as f32, n[2] as f32]))
                };
                out.push(BakedQuad {
                    pos,
                    uv,
                    sprite,
                    cull: face.cull.map(rotate_dir),
                    face: rotate_dir(*dir),
                    tint: face.tint,
                    shade: el.shade,
                });
            }
        }
    }

    /// Resolve `models/item/<item>.json` for inventory icons.
    pub fn item_model(&mut self, item: &str) -> Option<ItemModel> {
        let mut textures = HashMap::new();
        let mut elements = None;
        let mut gui = None;
        let (mut generated, mut entity) = (false, false);
        let mut cur = Some(format!("minecraft:item/{item}"));
        for _ in 0..16 {
            let Some(name) = cur.take() else { break };
            match texture_id(&name).as_str() {
                "minecraft:builtin/generated" => generated = true,
                "minecraft:builtin/entity" => entity = true,
                _ => {
                    let m = self.raw(&name)?;
                    for (k, v) in &m.textures {
                        textures.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    if elements.is_none() {
                        elements = m.elements.clone();
                    }
                    if gui.is_none() {
                        gui = m.gui;
                    }
                    cur = m.parent.clone();
                }
            }
        }
        if generated {
            let layers: Vec<String> = (0..5)
                .map_while(|i| Self::resolve_texture(&textures, &format!("#layer{i}")))
                .map(|t| texture_id(&t))
                .collect();
            return (!layers.is_empty()).then_some(ItemModel::Flat(layers));
        }
        if let Some(els) = elements.filter(|e| !e.is_empty()) {
            let mut quads = Vec::new();
            self.bake_elements(&textures, &els, rot_axis(0, 0.0), &mut quads);
            let gui = gui.unwrap_or(GuiTransform {
                rotation: [0.0; 3],
                translation: [0.0; 3],
                scale: [1.0; 3],
            });
            return Some(ItemModel::Model { quads, gui });
        }
        // Chests, beds, banners, shields and heads are drawn by code; show their particle texture.
        let _ = entity;
        Self::resolve_texture(&textures, "#particle").map(|t| ItemModel::Flat(vec![texture_id(&t)]))
    }

    /// Bake every block state in the 1.20.4 registry.
    pub fn bake_all(&mut self) -> Vec<BakedState> {
        let mut out = Vec::with_capacity(registry::state_count() as usize);
        let mut defs: HashMap<&'static str, Option<BlockStateDef>> = HashMap::new();
        for id in 0..registry::state_count() {
            let state = BlockState(id as u16);
            let name = state.name();
            let def = defs.entry(name).or_insert_with(|| {
                self.assets
                    .read(&format!("assets/minecraft/blockstates/{name}.json"))
                    .and_then(|b| parse_blockstate(&String::from_utf8_lossy(&b)))
            });
            let props: Vec<(&str, &str)> = state.properties().collect();
            let mut baked = BakedState {
                quads: Vec::new(),
                fluid: fluid_of(name, &props),
            };
            let variants: Vec<Variant> = match def {
                Some(BlockStateDef::Variants(list)) => list
                    .iter()
                    .find(|(conds, _)| {
                        conds
                            .iter()
                            .all(|(k, v)| props.iter().any(|(pk, pv)| pk == k && pv == v))
                    })
                    .map(|(_, v)| vec![v.clone()])
                    .unwrap_or_default(),
                Some(BlockStateDef::Multipart(parts)) => parts
                    .iter()
                    .filter(|(c, _)| c.matches(&props))
                    .map(|(_, v)| v.clone())
                    .collect(),
                None => Vec::new(),
            };
            for v in &variants {
                self.bake_variant(v, &mut baked.quads);
            }
            out.push(baked);
        }
        out
    }
}

fn fluid_of(name: &str, props: &[(&str, &str)]) -> Option<(Fluid, u8)> {
    let level = || {
        props
            .iter()
            .find(|(k, _)| *k == "level")
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(0)
    };
    match name {
        "water" => Some((Fluid::Water, level())),
        "lava" => Some((Fluid::Lava, level())),
        "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass" | "bubble_column" => {
            Some((Fluid::Water, 0))
        }
        _ if props.contains(&("waterlogged", "true")) => Some((Fluid::Water, 0)),
        _ => None,
    }
}

/// Tint source for a block's tinted faces (vanilla `BlockColors`).
pub fn tint_of(state: BlockState) -> Tint {
    match state.name() {
        "grass_block" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "potted_fern"
        | "sugar_cane" => Tint::Grass,
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
        | "mangrove_leaves" | "vine" => Tint::Foliage,
        "birch_leaves" => Tint::Fixed(0x80A755),
        "spruce_leaves" => Tint::Fixed(0x619961),
        "lily_pad" => Tint::Fixed(0x208030),
        "water" | "bubble_column" | "water_cauldron" => Tint::Water,
        "attached_melon_stem" | "attached_pumpkin_stem" => Tint::Fixed(0xE0C71C),
        "melon_stem" | "pumpkin_stem" => {
            let age: u32 = state.get("age").and_then(|a| a.parse().ok()).unwrap_or(0);
            Tint::Fixed(((age * 32) << 16) | ((255 - age * 8) << 8) | (age * 4))
        }
        "redstone_wire" => {
            let p: f32 = state
                .get("power")
                .and_then(|a| a.parse::<f32>().ok())
                .unwrap_or(0.0)
                / 15.0;
            let r = p * 0.6 + if p > 0.0 { 0.4 } else { 0.3 };
            let g = (p * p * 0.7 - 0.5).clamp(0.0, 1.0);
            let b = (p * p * 0.6 - 0.7).clamp(0.0, 1.0);
            Tint::Fixed(
                (((r * 255.0) as u32) << 16) | (((g * 255.0) as u32) << 8) | (b * 255.0) as u32,
            )
        }
        _ => Tint::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_rotation_matches_vanilla() {
        // y=90 turns a north face to the east (clockwise seen from above).
        let rot = mul_m(&rot_axis(1, -90.0), &rot_axis(0, 0.0));
        let n = Dir::North.normal();
        assert_eq!(
            Dir::from_vec(mul_v(&rot, [n[0] as f32, n[1] as f32, n[2] as f32])),
            Dir::East
        );
        // x=90 is Rx(-90°) (vanilla `rotateYXZ(-y, -x, 0)`): the top face turns north. This is
        // how oak_log axis=z gets its end texture facing along z.
        let rot = rot_axis(0, -90.0);
        let u = Dir::Up.normal();
        assert_eq!(
            Dir::from_vec(mul_v(&rot, [u[0] as f32, u[1] as f32, u[2] as f32])),
            Dir::North
        );
    }

    #[test]
    fn multipart_conditions() {
        let c = Cond::parse(Some(
            &Json::parse(r#"{"OR":[{"north":"side|up"},{"east":"none","west":"none"}]}"#).unwrap(),
        ));
        assert!(c.matches(&[("north", "up"), ("east", "side"), ("west", "side")]));
        assert!(c.matches(&[("north", "none"), ("east", "none"), ("west", "none")]));
        assert!(!c.matches(&[("north", "none"), ("east", "side"), ("west", "none")]));
    }

    #[test]
    fn default_uvs() {
        assert_eq!(
            default_uv(Dir::Up, [0.0; 3], [16.0; 3]),
            [0.0, 0.0, 16.0, 16.0]
        );
        assert_eq!(
            default_uv(Dir::North, [0.0, 0.0, 0.0], [16.0, 8.0, 16.0]),
            [0.0, 8.0, 16.0, 16.0]
        );
    }
}
