//! Entity models: vanilla's model layers (geometry extracted by `tools/extract-physics/
//! ExtractModels.java` into `entity_models.bin`), which texture each entity type uses, and
//! posing them as `LivingEntityRenderer` does: body yaw, the model flip and 1.501 offset, part
//! pivots and rotations, head look and the walking limb swing.

use std::sync::OnceLock;

static DATA: &[u8] = include_bytes!("entity_models.bin");

pub struct Poly {
    /// Corners in model pixels relative to the part's pivot, with texture UVs (0..1).
    pub v: [[f32; 5]; 4],
    pub normal: [f32; 3],
}

pub struct Part {
    pub name: String,
    /// x, y, z (model pixels), xRot, yRot, zRot (radians), as the layer defines them.
    pub pose: [f32; 6],
    pub polys: Vec<Poly>,
    pub children: Vec<Part>,
}

pub struct Layer {
    pub name: String,
    pub root: Part,
}

/// How a model moves (which of vanilla's `setupAnim` families it follows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anim {
    /// Head look, arms and legs swing (players, skeletons, illagers, piglins, villagers).
    Humanoid,
    /// Like humanoid, with arms held forward (`AnimationUtils.animateZombieArms`).
    Zombie,
    /// Head look and four legs (cows, pigs, sheep, creepers, ...).
    Quadruped,
    /// Head look and two legs (chickens).
    Biped,
    /// Eight angled legs (`SpiderModel.setupAnim`).
    Spider,
    /// Head look only.
    Head,
}

/// Entity type (registry name) -> model layer, texture (under `textures/`), render scale.
const TABLE: &[(&str, &str, &str, f32)] = &[
    (
        "player",
        "minecraft:player#main",
        "entity/player/wide/steve",
        0.9375,
    ),
    // Not a registry name: players with a slim default skin.
    (
        "player_slim",
        "minecraft:player_slim#main",
        "entity/player/slim/alex",
        0.9375,
    ),
    (
        "zombie",
        "minecraft:zombie#main",
        "entity/zombie/zombie",
        1.0,
    ),
    ("husk", "minecraft:husk#main", "entity/zombie/husk", 1.0625),
    (
        "drowned",
        "minecraft:drowned#main",
        "entity/zombie/drowned",
        1.0,
    ),
    (
        "zombie_villager",
        "minecraft:zombie_villager#main",
        "entity/zombie_villager/zombie_villager",
        1.0,
    ),
    (
        "skeleton",
        "minecraft:skeleton#main",
        "entity/skeleton/skeleton",
        1.0,
    ),
    (
        "stray",
        "minecraft:stray#main",
        "entity/skeleton/stray",
        1.0,
    ),
    (
        "wither_skeleton",
        "minecraft:wither_skeleton#main",
        "entity/skeleton/wither_skeleton",
        1.2,
    ),
    (
        "creeper",
        "minecraft:creeper#main",
        "entity/creeper/creeper",
        1.0,
    ),
    (
        "spider",
        "minecraft:spider#main",
        "entity/spider/spider",
        1.0,
    ),
    (
        "cave_spider",
        "minecraft:cave_spider#main",
        "entity/spider/cave_spider",
        0.7,
    ),
    (
        "enderman",
        "minecraft:enderman#main",
        "entity/enderman/enderman",
        1.0,
    ),
    ("witch", "minecraft:witch#main", "entity/witch", 0.9375),
    ("slime", "minecraft:slime#main", "entity/slime/slime", 1.0),
    (
        "magma_cube",
        "minecraft:magma_cube#main",
        "entity/slime/magmacube",
        1.0,
    ),
    ("cow", "minecraft:cow#main", "entity/cow/cow", 1.0),
    (
        "mooshroom",
        "minecraft:mooshroom#main",
        "entity/cow/red_mooshroom",
        1.0,
    ),
    ("pig", "minecraft:pig#main", "entity/pig/pig", 1.0),
    ("sheep", "minecraft:sheep#main", "entity/sheep/sheep", 1.0),
    ("chicken", "minecraft:chicken#main", "entity/chicken", 1.0),
    (
        "rabbit",
        "minecraft:rabbit#main",
        "entity/rabbit/brown",
        1.0,
    ),
    ("wolf", "minecraft:wolf#main", "entity/wolf/wolf", 1.0),
    ("cat", "minecraft:cat#main", "entity/cat/tabby", 0.8),
    ("ocelot", "minecraft:ocelot#main", "entity/cat/ocelot", 1.0),
    ("fox", "minecraft:fox#main", "entity/fox/fox", 1.0),
    (
        "horse",
        "minecraft:horse#main",
        "entity/horse/horse_brown",
        1.1,
    ),
    (
        "donkey",
        "minecraft:donkey#main",
        "entity/horse/donkey",
        0.87,
    ),
    ("mule", "minecraft:mule#main", "entity/horse/mule", 0.92),
    ("llama", "minecraft:llama#main", "entity/llama/creamy", 1.0),
    ("goat", "minecraft:goat#main", "entity/goat/goat", 1.0),
    (
        "villager",
        "minecraft:villager#main",
        "entity/villager/villager",
        0.9375,
    ),
    (
        "wandering_trader",
        "minecraft:wandering_trader#main",
        "entity/wandering_trader",
        0.9375,
    ),
    (
        "iron_golem",
        "minecraft:iron_golem#main",
        "entity/iron_golem/iron_golem",
        1.0,
    ),
    ("squid", "minecraft:squid#main", "entity/squid/squid", 1.0),
    (
        "glow_squid",
        "minecraft:glow_squid#main",
        "entity/squid/glow_squid",
        1.0,
    ),
    ("bat", "minecraft:bat#main", "entity/bat", 0.35),
    ("bee", "minecraft:bee#main", "entity/bee/bee", 1.0),
    (
        "axolotl",
        "minecraft:axolotl#main",
        "entity/axolotl/axolotl_lucy",
        1.0,
    ),
    (
        "frog",
        "minecraft:frog#main",
        "entity/frog/temperate_frog",
        1.0,
    ),
    (
        "turtle",
        "minecraft:turtle#main",
        "entity/turtle/big_sea_turtle",
        1.0,
    ),
    ("dolphin", "minecraft:dolphin#main", "entity/dolphin", 1.0),
    ("cod", "minecraft:cod#main", "entity/fish/cod", 1.0),
    ("salmon", "minecraft:salmon#main", "entity/fish/salmon", 1.0),
    (
        "polar_bear",
        "minecraft:polar_bear#main",
        "entity/bear/polarbear",
        1.2,
    ),
    ("panda", "minecraft:panda#main", "entity/panda/panda", 1.0),
    (
        "piglin",
        "minecraft:piglin#main",
        "entity/piglin/piglin",
        1.0,
    ),
    (
        "zombified_piglin",
        "minecraft:zombified_piglin#main",
        "entity/piglin/zombified_piglin",
        1.0,
    ),
    (
        "pillager",
        "minecraft:pillager#main",
        "entity/illager/pillager",
        0.9375,
    ),
    (
        "vindicator",
        "minecraft:vindicator#main",
        "entity/illager/vindicator",
        0.9375,
    ),
    (
        "evoker",
        "minecraft:evoker#main",
        "entity/illager/evoker",
        0.9375,
    ),
    ("blaze", "minecraft:blaze#main", "entity/blaze", 1.0),
    ("ghast", "minecraft:ghast#main", "entity/ghast/ghast", 4.5),
    ("phantom", "minecraft:phantom#main", "entity/phantom", 1.0),
    (
        "guardian",
        "minecraft:guardian#main",
        "entity/guardian",
        1.0,
    ),
    (
        "armor_stand",
        "minecraft:armor_stand#main",
        "entity/armorstand/wood",
        1.0,
    ),
];

pub struct EntityModel {
    pub layer: &'static Layer,
    pub texture: &'static str,
    pub scale: f32,
    pub anim: Anim,
}

fn anim_of(kind: &str) -> Anim {
    match kind {
        "zombie" | "husk" | "drowned" | "zombie_villager" => Anim::Zombie,
        "player" | "player_slim" | "skeleton" | "stray" | "wither_skeleton" | "piglin"
        | "zombified_piglin" | "pillager" | "vindicator" | "evoker" | "witch" | "villager"
        | "wandering_trader" | "enderman" | "armor_stand" => Anim::Humanoid,
        "cow" | "mooshroom" | "pig" | "sheep" | "creeper" | "polar_bear" | "panda" | "goat"
        | "llama" | "turtle" => Anim::Quadruped,
        "chicken" => Anim::Biped,
        "spider" | "cave_spider" => Anim::Spider,
        _ => Anim::Head,
    }
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let v: [u8; N] = self.b[self.i..self.i + N]
            .try_into()
            .expect("entity_models.bin truncated");
        self.i += N;
        v
    }
    fn f32(&mut self) -> f32 {
        f32::from_be_bytes(self.take())
    }
    fn u16(&mut self) -> u16 {
        u16::from_be_bytes(self.take())
    }
    fn str(&mut self) -> String {
        let n = self.u16() as usize;
        let s = String::from_utf8_lossy(&self.b[self.i..self.i + n]).into_owned();
        self.i += n;
        s
    }
    fn part(&mut self) -> Part {
        let name = self.str();
        let pose = std::array::from_fn(|_| self.f32());
        let polys = (0..self.u16())
            .map(|_| Poly {
                v: std::array::from_fn(|_| std::array::from_fn(|_| self.f32())),
                normal: std::array::from_fn(|_| self.f32()),
            })
            .collect();
        let children = (0..self.u16()).map(|_| self.part()).collect();
        Part {
            name,
            pose,
            polys,
            children,
        }
    }
}

fn layers() -> &'static [Layer] {
    static L: OnceLock<Vec<Layer>> = OnceLock::new();
    L.get_or_init(|| {
        let mut r = Reader { b: DATA, i: 0 };
        assert_eq!(&r.take::<4>(), b"MCEM", "entity_models.bin magic");
        assert_eq!(u32::from_be_bytes(r.take()), 1, "entity_models.bin version");
        let n = u32::from_be_bytes(r.take());
        (0..n)
            .map(|_| Layer {
                name: r.str(),
                root: r.part(),
            })
            .collect()
    })
}

/// A model layer by its `ModelLayerLocation` (`minecraft:chest#main`).
pub(crate) fn layer(name: &str) -> Option<&'static Layer> {
    layers().iter().find(|l| l.name == name)
}

impl Part {
    /// A direct child part by name.
    pub(crate) fn child(&self, name: &str) -> Option<&Part> {
        self.children.iter().find(|c| c.name == name)
    }
}

/// The model for an entity type, if this client draws it.
pub fn model(kind: &str) -> Option<EntityModel> {
    let &(_, layer, texture, scale) = TABLE.iter().find(|t| t.0 == kind)?;
    let layer = self::layer(layer)?;
    Some(EntityModel {
        layer,
        texture,
        scale,
        anim: anim_of(kind),
    })
}

/// `DefaultPlayerSkin.get`: the skin texture and model (slim or wide) for a UUID, as offline-mode
/// servers leave players without a skin.
pub fn default_skin(uuid: u128) -> (String, &'static str) {
    const NAMES: [&str; 9] = [
        "alex", "ari", "efe", "kai", "makena", "noor", "steve", "sunny", "zuri",
    ];
    // java.util.UUID.hashCode.
    let hilo = (uuid >> 64) as u64 ^ uuid as u64;
    let hash = ((hilo >> 32) as i32) ^ (hilo as i32);
    let i = hash.rem_euclid(18) as usize;
    if i < 9 {
        (format!("entity/player/slim/{}", NAMES[i]), "player_slim")
    } else {
        (format!("entity/player/wide/{}", NAMES[i - 9]), "player")
    }
}

/// Vertex of an entity triangle list: camera-relative position, texture UV, colour (rgb =
/// light × shading, a = 255).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

/// Where and how to draw one entity this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pose {
    /// Feet position relative to the camera.
    pub pos: [f32; 3],
    /// Degrees, Minecraft convention.
    pub body_yaw: f32,
    /// Head yaw relative to the body, and head pitch, in degrees.
    pub head_yaw: f32,
    pub head_pitch: f32,
    /// `WalkAnimationState` position and speed.
    pub limb_swing: f32,
    pub limb_amount: f32,
    /// Ticks lived plus the partial tick (arm bob).
    pub age: f32,
    /// Lightmap colour at the entity (0..1 per channel).
    pub light: [f32; 3],
}

pub type M4 = [[f32; 4]; 4];

pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut o = [[0.0; 4]; 4];
    for (r, row) in o.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    o
}

pub fn translate(x: f32, y: f32, z: f32) -> M4 {
    [
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, y],
        [0.0, 0.0, 1.0, z],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub fn scale(x: f32, y: f32, z: f32) -> M4 {
    [
        [x, 0.0, 0.0, 0.0],
        [0.0, y, 0.0, 0.0],
        [0.0, 0.0, z, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub fn rot_x(a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, -s, 0.0],
        [0.0, s, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub fn rot_y(a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    [
        [c, 0.0, s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub fn rot_z(a: f32) -> M4 {
    let (s, c) = a.sin_cos();
    [
        [c, -s, 0.0, 0.0],
        [s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub fn apply(m: &M4, p: [f32; 3], w: f32) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3] * w)
}

const PI: f32 = std::f32::consts::PI;

/// Rotation (x, y, z) a part gets from `setupAnim`, if it overrides the layer's pose.
fn animate(anim: Anim, name: &str, p: &Pose) -> Option<[f32; 3]> {
    let (ls, la) = (p.limb_swing, p.limb_amount);
    let swing = |phase: f32, k: f32| (ls * 0.6662 + phase).cos() * k * la;
    let head = [p.head_pitch.to_radians(), p.head_yaw.to_radians(), 0.0];
    match (anim, name) {
        (_, "head") => Some(head),
        (Anim::Humanoid | Anim::Zombie, "hat") => Some(head),
        (Anim::Humanoid, "right_arm") => Some([swing(PI, 2.0) * 0.5, 0.0, 0.0]),
        (Anim::Humanoid, "left_arm") => Some([swing(0.0, 2.0) * 0.5, 0.0, 0.0]),
        (Anim::Zombie, "right_arm" | "left_arm") => {
            // animateZombieArms (not attacking) plus bobArms.
            let side = if name == "right_arm" { 1.0 } else { -1.0 };
            let x = -PI / 2.25 + (p.age * 0.067).sin() * 0.05 * side;
            let z = side * ((p.age * 0.09).cos() * 0.05 + 0.05);
            Some([x, -side * 0.1, z])
        }
        (Anim::Humanoid | Anim::Zombie | Anim::Biped, "right_leg") => {
            Some([swing(0.0, 1.4), 0.0, 0.0])
        }
        (Anim::Humanoid | Anim::Zombie | Anim::Biped, "left_leg") => {
            Some([swing(PI, 1.4), 0.0, 0.0])
        }
        (Anim::Spider, leg) if leg.ends_with("_leg") => spider_leg(leg, ls, la),
        (Anim::Quadruped, "right_hind_leg" | "left_front_leg") => Some([swing(0.0, 1.4), 0.0, 0.0]),
        (Anim::Quadruped, "left_hind_leg" | "right_front_leg") => Some([swing(PI, 1.4), 0.0, 0.0]),
        _ => None,
    }
}

/// `SpiderModel.setupAnim`: fixed splay per leg plus a scuttle while walking.
fn spider_leg(name: &str, ls: f32, la: f32) -> Option<[f32; 3]> {
    let q = PI / 4.0;
    // (base yRot, base zRot, phase of the yaw swing, phase of the lift) for the right legs.
    let (y, z, swing_phase, lift_phase) = match name
        .trim_start_matches("right_")
        .trim_start_matches("left_")
    {
        "hind_leg" => (q, -q, 0.0, 0.0),
        "middle_hind_leg" => (PI / 8.0, -0.581_194_64, PI, PI),
        "middle_front_leg" => (-PI / 8.0, -0.581_194_64, PI / 2.0, PI / 2.0),
        "front_leg" => (-q, -q, PI * 1.5, PI * 1.5),
        _ => return None,
    };
    let swing = -((ls * 0.6662 * 2.0 + swing_phase).cos() * 0.4) * la;
    let lift = ((ls * 0.6662 + lift_phase).sin() * 0.4).abs() * la;
    let s = if name.starts_with("right_") {
        1.0
    } else {
        -1.0
    };
    Some([0.0, s * (y + swing), s * (z + lift)])
}

/// Vanilla's level diffuse lighting for entities: two fixed directions, 0.4 ambient.
pub fn shade(n: [f32; 3]) -> f32 {
    const L0: [f32; 3] = [0.161_690_2, 0.808_451, -0.565_915_7];
    const L1: [f32; 3] = [-0.161_690_2, 0.808_451, 0.565_915_7];
    let d = |l: [f32; 3]| (n[0] * l[0] + n[1] * l[1] + n[2] * l[2]).max(0.0);
    (0.4 + 0.6 * (d(L0) + d(L1))).min(1.0)
}

/// Append the posed model's triangles to `out`.
pub fn emit(model: &EntityModel, pose: &Pose, out: &mut Vec<EntityVertex>) {
    // LivingEntityRenderer: rotate the body, flip, scale, lift by 1.501.
    let mut m = translate(pose.pos[0], pose.pos[1], pose.pos[2]);
    m = mul(&m, &rot_y((180.0 - pose.body_yaw).to_radians()));
    m = mul(&m, &scale(-model.scale, -model.scale, model.scale));
    m = mul(&m, &translate(0.0, -1.501, 0.0));
    let light = pose.light;
    emit_part(
        &model.layer.root,
        &m,
        light,
        &mut |name| PartPose {
            rot: animate(model.anim, name, pose),
            ..Default::default()
        },
        out,
    );
}

/// What a renderer changes on a part before drawing it (`ModelPart` fields set in code).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PartPose {
    /// Pivot in model pixels, replacing the layer's.
    pub pos: Option<[f32; 3]>,
    /// xRot, yRot, zRot in radians, replacing the layer's.
    pub rot: Option<[f32; 3]>,
    /// `visible = false`: skip the part and its children.
    pub hidden: bool,
}

/// `ModelPart.render`: the part's boxes and its children under `parent`, coloured by `color`
/// (lightmap colour times any tint) and vanilla's entity shading.
pub(crate) fn emit_part(
    p: &Part,
    parent: &M4,
    color: [f32; 3],
    pose_of: &mut dyn FnMut(&str) -> PartPose,
    out: &mut Vec<EntityVertex>,
) {
    let over = pose_of(&p.name);
    if over.hidden {
        return;
    }
    let [x, y, z, rx, ry, rz] = p.pose;
    let [x, y, z] = over.pos.unwrap_or([x, y, z]);
    let [rx, ry, rz] = over.rot.unwrap_or([rx, ry, rz]);
    // ModelPart.translateAndRotate: translate by the pivot (pixels / 16), rotate Z * Y * X.
    let mut m = mul(parent, &translate(x / 16.0, y / 16.0, z / 16.0));
    m = mul(&m, &rot_z(rz));
    m = mul(&m, &rot_y(ry));
    m = mul(&m, &rot_x(rx));
    for poly in &p.polys {
        let n = apply(&m, poly.normal, 0.0);
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
        let k = shade([n[0] / len, n[1] / len, n[2] / len]);
        let c = color.map(|l| (k * l * 255.0).round().clamp(0.0, 255.0) as u8);
        let v: [EntityVertex; 4] = std::array::from_fn(|i| {
            let q = poly.v[i];
            EntityVertex {
                pos: apply(&m, [q[0] / 16.0, q[1] / 16.0, q[2] / 16.0], 1.0),
                uv: [q[3], q[4]],
                color: [c[0], c[1], c[2], 255],
            }
        });
        out.extend([v[0], v[1], v[2], v[0], v[2], v[3]]);
    }
    for c in &p.children {
        emit_part(c, &m, color, pose_of, out);
    }
}

impl Part {
    fn find(&self, name: &str) -> Option<&Part> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(name))
    }
}

/// `PlayerRenderer.renderHand`: one arm (opaque) and its sleeve (blended) under `m`, posed as
/// `setupAnim` leaves them at rest: x ±5, the layer's y, z 0, and zRot ±0.1 from
/// `AnimationUtils.bobModelPart` at age 0 (xRot is then reset to 0).
pub fn emit_arm(
    slim: bool,
    right: bool,
    m: &M4,
    light: [f32; 3],
    out: &mut dyn FnMut(bool, &[EntityVertex]),
) {
    let layer_name = if slim {
        "minecraft:player_slim#main"
    } else {
        "minecraft:player#main"
    };
    let Some(l) = layer(layer_name) else { return };
    let (arm, sleeve, side) = if right {
        ("right_arm", "right_sleeve", 1.0)
    } else {
        ("left_arm", "left_sleeve", -1.0)
    };
    let Some(arm_part) = l.root.find(arm) else {
        return;
    };
    let y = arm_part.pose[1];
    let pose = PartPose {
        pos: Some([-5.0 * side, y, 0.0]),
        rot: Some([0.0, 0.0, 0.1 * side]),
        hidden: false,
    };
    let mut verts = Vec::new();
    for (name, translucent) in [(arm, false), (sleeve, true)] {
        if let Some(p) = l.root.find(name) {
            verts.clear();
            // The part alone: its children (none for arms) keep their own poses.
            emit_part(
                p,
                m,
                light,
                &mut |n| if n == name { pose } else { PartPose::default() },
                &mut verts,
            );
            out(translucent, &verts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_skins_follow_uuid_hash() {
        // UUID.hashCode of 0 is 0: the first skin, slim Alex.
        assert_eq!(
            default_skin(0),
            ("entity/player/slim/alex".to_owned(), "player_slim")
        );
        // hashCode 9 -> wide Alex.
        assert_eq!(
            default_skin(9),
            ("entity/player/wide/alex".to_owned(), "player")
        );
    }

    #[test]
    fn every_table_entry_has_a_model() {
        for &(kind, layer, _, _) in TABLE {
            assert!(model(kind).is_some(), "{kind}: layer {layer} missing");
        }
    }

    #[test]
    fn a_standing_zombie_is_about_two_blocks_tall() {
        let m = model("zombie").unwrap();
        let mut v = Vec::new();
        emit(
            &m,
            &Pose {
                light: [1.0; 3],
                ..Default::default()
            },
            &mut v,
        );
        let lo = v.iter().map(|v| v.pos[1]).fold(f32::MAX, f32::min);
        let hi = v.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        // Feet at the entity position; the head (with hat) tops out just under 2 blocks.
        assert!(lo.abs() < 0.01, "feet at {lo}");
        assert!((1.9..2.1).contains(&hi), "top at {hi}");
        // Facing south (yaw 0): the face is on the +z side of the head.
        let m = model("pig").unwrap();
        let mut v = Vec::new();
        emit(
            &m,
            &Pose {
                light: [1.0; 3],
                ..Default::default()
            },
            &mut v,
        );
        let z_max = v.iter().map(|v| v.pos[2]).fold(f32::MIN, f32::max);
        let z_min = v.iter().map(|v| v.pos[2]).fold(f32::MAX, f32::min);
        assert!(
            z_max > -z_min,
            "the pig's snout points south (+z): {z_min}..{z_max}"
        );
    }
}
