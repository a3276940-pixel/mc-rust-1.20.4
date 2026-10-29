//! Other entities as vanilla's client tracks them: spawn, relative and absolute moves
//! interpolated over 3 ticks (`LivingEntity.lerpTo`), head turns, the body following the head
//! (`tickHeadTurn`) and the walk animation, posed with `mc_mesh::entity` each frame.

use crate::hand::{camera_to_world, ItemModels};
use mc_assets::Assets;
use mc_mesh::entity::{self, mul, rot_y, scale, translate, EntityVertex, Pose};
use mc_mesh::held::{self, HeldModel};
use mc_protocol::packets::play;
use mc_world::noise::JavaRandom;
use mc_world::World;
use std::collections::HashMap;
use std::f32::consts::PI;

pub struct Entity {
    pub kind: &'static str,
    pub uuid: u128,
    /// The server's position (deltas accumulate here exactly) and the interpolated one.
    server: [f64; 3],
    pub pos: [f64; 3],
    old_pos: [f64; 3],
    target: [f64; 3],
    target_rot: [f32; 2],
    steps: i32,
    yaw: f32,
    pitch: f32,
    old_pitch: f32,
    head: f32,
    old_head: f32,
    head_target: f32,
    head_steps: i32,
    body: f32,
    old_body: f32,
    walk_pos: f32,
    walk_speed: f32,
    old_walk_speed: f32,
    age: u32,
    /// Lightning bolts' flashing state.
    bolt: Option<Bolt>,
    id: i32,
    /// Dropped items: the stack (entity data 8).
    pub item: Option<play::Slot>,
    /// Experience orbs: their value.
    value: i32,
    /// Items and orbs move themselves on the client (`ItemEntity.tick`, `ExperienceOrb.tick`).
    vel: [f64; 3],
    on_ground: bool,
    /// `ItemEntity.bobOffs`.
    bob_offs: f32,
    /// Boats: their wood type (entity data 11).
    variant: i32,
}

/// `LightningBolt`: flashes a few times, each with a new shape.
#[derive(Clone, Copy, Debug)]
struct Bolt {
    life: i32,
    flashes: i32,
    seed: i64,
}

fn angle(b: u8) -> f32 {
    b as i8 as f32 * 360.0 / 256.0
}

/// `Mth.wrapDegrees`.
fn wrap(d: f32) -> f32 {
    let d = d % 360.0;
    if d >= 180.0 {
        d - 360.0
    } else if d < -180.0 {
        d + 360.0
    } else {
        d
    }
}

/// `Mth.rotLerp`.
fn rot_lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * wrap(b - a)
}

pub struct Entities {
    pub map: HashMap<i32, Entity>,
    /// The level's random source (lightning shapes and flashes; not vanilla's sequence).
    random: JavaRandom,
}

impl Default for Entities {
    fn default() -> Entities {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64);
        Entities {
            map: HashMap::new(),
            random: JavaRandom::new(seed),
        }
    }
}

impl Entities {
    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn spawn(&mut self, s: &play::SpawnEntity) {
        let kind = mc_world::items::entity_type_name(s.kind).unwrap_or("unknown");
        let (yaw, pitch, head) = (angle(s.yaw), angle(s.pitch), angle(s.head_yaw));
        // LightningBolt's constructor.
        let bolt = (kind == "lightning_bolt").then(|| {
            let seed = self.random.next_long();
            Bolt {
                life: 2,
                flashes: self.random.next_int(3) + 1,
                seed,
            }
        });
        self.map.insert(
            s.id,
            Entity {
                kind,
                uuid: s.uuid,
                server: s.pos,
                pos: s.pos,
                old_pos: s.pos,
                target: s.pos,
                target_rot: [yaw, pitch],
                steps: 0,
                yaw,
                pitch,
                old_pitch: pitch,
                head,
                old_head: head,
                head_target: head,
                head_steps: 0,
                body: head,
                old_body: head,
                walk_pos: 0.0,
                walk_speed: 0.0,
                old_walk_speed: 0.0,
                age: 0,
                bolt,
                id: s.id,
                item: None,
                value: 0,
                vel: s.velocity.map(|v| v as f64 / 8000.0),
                on_ground: false,
                bob_offs: self.random.next_float() * PI * 2.0,
                variant: 0,
            },
        );
    }

    /// Spawn Experience Orb.
    pub fn spawn_orb(&mut self, o: &play::SpawnExperienceOrb) {
        self.spawn(&play::SpawnEntity {
            id: o.id,
            uuid: 0,
            kind: -1,
            pos: o.pos,
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
            velocity: [0; 3],
        });
        if let Some(e) = self.map.get_mut(&o.id) {
            e.kind = "experience_orb";
            e.value = o.value as i32;
        }
    }

    /// Entity data: the dropped item's stack.
    pub fn metadata(&mut self, m: &play::SetEntityMetadata) {
        let Some(e) = self.map.get_mut(&m.id) else {
            return;
        };
        for (index, v) in &m.values {
            match (index, v) {
                (8, play::MetaValue::Item(s)) if e.kind == "item" => e.item = s.clone(),
                (11, play::MetaValue::Int(t)) if matches!(e.kind, "boat" | "chest_boat") => {
                    e.variant = *t
                }
                _ => {}
            }
        }
    }

    /// Set Entity Motion (`Entity.lerpMotion`).
    pub fn velocity(&mut self, id: i32, v: [f64; 3]) {
        if let Some(e) = self.map.get_mut(&id) {
            e.vel = v;
        }
    }

    pub fn remove(&mut self, ids: &[i32]) {
        for id in ids {
            self.map.remove(id);
        }
    }

    pub fn moved(&mut self, m: &play::MoveEntity) {
        let Some(e) = self.map.get_mut(&m.id) else {
            return;
        };
        if let Some(d) = m.delta {
            // VecDeltaCodec: deltas in 1/4096 block from the last known server position.
            for (s, d) in e.server.iter_mut().zip(d) {
                *s += d as f64 / 4096.0;
            }
        }
        let rot = m
            .rotation
            .map_or(e.target_rot, |r| [angle(r[0]), angle(r[1])]);
        if e.moves_itself() {
            // Entity.lerpTo: plain entities jump to the new position.
            e.pos = e.server;
        } else {
            e.lerp_to(e.server, rot);
        }
    }

    pub fn teleported(&mut self, t: &play::TeleportEntity) {
        let Some(e) = self.map.get_mut(&t.id) else {
            return;
        };
        e.server = t.pos;
        if e.moves_itself() {
            e.pos = t.pos;
        } else {
            e.lerp_to(t.pos, [angle(t.yaw), angle(t.pitch)]);
        }
    }

    pub fn head(&mut self, h: &play::RotateHead) {
        if let Some(e) = self.map.get_mut(&h.id) {
            e.head_target = angle(h.head_yaw);
            e.head_steps = 3;
        }
    }

    /// One client tick for every entity. Returns true when a lightning bolt lights the sky
    /// (`ClientLevel.setSkyFlashTime(2)`).
    pub fn tick(&mut self, world: &World, players: &[[f64; 3]]) -> bool {
        let mut flash = false;
        for e in self.map.values_mut() {
            if e.moves_itself() {
                e.age += 1;
                e.old_pos = e.pos;
                drop_tick(e, world, players);
                continue;
            }
            e.tick();
            // LightningBolt.tick on the client.
            if let Some(b) = &mut e.bolt {
                b.life -= 1;
                if b.life < 0 && b.flashes > 0 && b.life < -self.random.next_int(10) {
                    b.flashes -= 1;
                    b.life = 1;
                    b.seed = self.random.next_long();
                }
                flash |= b.life >= 0;
            }
        }
        flash
    }

    /// Triangles for every entity vanilla would draw this frame, through `out(texture,
    /// translucent, vertices)`, and their shadows. `lightmap` is this frame's 16x16 RGBA
    /// lightmap; `view_proj` the camera-relative view-projection, for frustum culling; `light`
    /// the sky darkening (levels) and the dimension's ambient light, for shadows.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        world: &World,
        lightmap: &[u8],
        camera: [f64; 3],
        partial: f32,
        view_proj: &[[f32; 4]; 4],
        light: (i32, f32),
        items: (&ItemModels, &Assets),
        look: [f32; 2],
        out: &mut dyn FnMut(&str, bool, &[EntityVertex]),
    ) {
        let planes = frustum_planes(view_proj);
        let mut verts = Vec::new();
        for e in self.map.values() {
            let p: [f64; 3] =
                std::array::from_fn(|a| e.old_pos[a] + (e.pos[a] - e.old_pos[a]) * partial as f64);
            let rel = [p[0] - camera[0], p[1] - camera[1], p[2] - camera[2]];
            if let Some(b) = &e.bolt {
                // LightningBolt.shouldRenderAtSqrDistance: 64 blocks; never frustum-culled.
                if rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2] < 64.0 * 64.0 {
                    verts.clear();
                    lightning(b.seed, rel.map(|c| c as f32), &mut verts);
                    out("#lightning", true, &verts);
                }
                continue;
            }
            let (w, h) = mc_world::items::entity_size(e.kind).unwrap_or((0.6, 1.8));
            // Entity.shouldRenderAtSqrDistance: 64 times the bounding box's average side
            // (entity distance scaling 100%), measured from the feet.
            let reach = (w as f64 * 2.0 + h as f64) / 3.0 * 64.0;
            if rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2] >= reach * reach {
                continue;
            }
            // EntityRenderer.shouldRender: the bounding box grown by 0.5 must touch the frustum.
            let r = w / 2.0 + 0.5;
            let lo = [rel[0] as f32 - r, rel[1] as f32 - 0.5, rel[2] as f32 - r];
            let hi = [
                rel[0] as f32 + r,
                rel[1] as f32 + h + 0.5,
                rel[2] as f32 + r,
            ];
            if !aabb_visible(&planes, lo, hi) {
                continue;
            }
            if e.kind.ends_with("boat") || e.kind.ends_with("minecart") {
                let lm = light_at(world, lightmap, p, h * 0.85);
                let relf = rel.map(|c| c as f32);
                let mut add = |t: &str, v: &[EntityVertex]| out(t, false, v);
                if e.kind.ends_with("boat") {
                    mc_mesh::vehicles::boat(e.kind, e.variant, e.yaw, relf, lm, &mut add);
                } else {
                    mc_mesh::vehicles::minecart(e.id, e.yaw, e.pitch, relf, lm, &mut add);
                }
                let d = rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2];
                let strength = (1.0 - d / 256.0) as f32;
                if strength > 0.0 {
                    verts.clear();
                    shadow(
                        world,
                        p,
                        camera,
                        shadow_radius(e.kind),
                        strength,
                        light,
                        &mut verts,
                    );
                    if !verts.is_empty() {
                        out("misc/shadow", true, &verts);
                    }
                }
                continue;
            }
            if e.kind == "item" || e.kind == "experience_orb" {
                let lm = |sky: u8, block: u8| lightmap_color(lightmap, sky, block);
                let (sky, block) = light_levels(world, p, (h * 0.85) as f64);
                verts.clear();
                if e.kind == "item" {
                    let model = e.item.as_ref().and_then(|s| items.0.get(items.1, s.item));
                    if let (Some(model), Some(slot)) = (model, &e.item) {
                        item_entity(&model, slot, e, rel, partial, lm(sky, block), out);
                    }
                } else {
                    // ExperienceOrbRenderer.getBlockLightLevel: seven brighter.
                    orb(
                        e,
                        rel,
                        partial,
                        look,
                        lm(sky, (block + 7).min(15)),
                        &mut verts,
                    );
                    out("entity/experience_orb", true, &verts);
                }
                // Item and orb shadows are 0.75 strong.
                let d = rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2];
                let strength = (1.0 - d / 256.0) as f32 * 0.75;
                if strength > 0.0 {
                    verts.clear();
                    shadow(world, p, camera, 0.15, strength, light, &mut verts);
                    if !verts.is_empty() {
                        out("misc/shadow", true, &verts);
                    }
                }
                continue;
            }
            let (model, texture) = if e.kind == "player" {
                let (tex, kind) = entity::default_skin(e.uuid);
                (entity::model(kind), tex)
            } else {
                match entity::model(e.kind) {
                    Some(m) => {
                        let t = m.texture.to_owned();
                        (Some(m), t)
                    }
                    None => (None, String::new()),
                }
            };
            let Some(model) = model else { continue };
            let body = rot_lerp(partial, e.old_body, e.body);
            let head = rot_lerp(partial, e.old_head, e.head);
            let speed = (e.old_walk_speed + (e.walk_speed - e.old_walk_speed) * partial).min(1.0);
            let pose = Pose {
                pos: rel.map(|c| c as f32),
                body_yaw: body,
                head_yaw: wrap(head - body),
                head_pitch: e.old_pitch + (e.pitch - e.old_pitch) * partial,
                limb_swing: e.walk_pos - e.walk_speed * (1.0 - partial),
                limb_amount: speed,
                age: e.age as f32 + partial,
                light: light_at(world, lightmap, p, eye_height(e.kind)),
            };
            verts.clear();
            entity::emit(&model, &pose, &mut verts);
            out(&texture, false, &verts);
            // EntityRenderDispatcher: the shadow fades out by 16 blocks.
            let d = rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2];
            let strength = (1.0 - d / 256.0) as f32;
            let radius = shadow_radius(e.kind);
            if strength > 0.0 && radius > 0.0 {
                verts.clear();
                shadow(world, p, camera, radius, strength, light, &mut verts);
                if !verts.is_empty() {
                    out("misc/shadow", true, &verts);
                }
            }
        }
    }
}

impl Entity {
    /// Items and orbs simulate their own motion; the server corrects them every second.
    fn moves_itself(&self) -> bool {
        matches!(self.kind, "item" | "experience_orb")
    }

    /// `LivingEntity.lerpTo` with vanilla's 3 interpolation steps.
    fn lerp_to(&mut self, pos: [f64; 3], rot: [f32; 2]) {
        self.target = pos;
        self.target_rot = rot;
        self.steps = 3;
    }

    fn tick(&mut self) {
        self.age += 1;
        self.old_pos = self.pos;
        self.old_pitch = self.pitch;
        self.old_head = self.head;
        self.old_body = self.body;
        // LivingEntity.aiStep: step towards the lerp target.
        if self.steps > 0 {
            let k = self.steps as f64;
            for (p, t) in self.pos.iter_mut().zip(self.target) {
                *p += (t - *p) / k;
            }
            self.yaw += wrap(self.target_rot[0] - self.yaw) / self.steps as f32;
            self.pitch += (self.target_rot[1] - self.pitch) / self.steps as f32;
            self.steps -= 1;
        }
        if self.head_steps > 0 {
            self.head += wrap(self.head_target - self.head) / self.head_steps as f32;
            self.head_steps -= 1;
        }
        // LivingEntity.tick: the body turns towards the movement direction, then tickHeadTurn
        // keeps it within 50 degrees of the entity's rotation.
        let (dx, dz) = (self.pos[0] - self.old_pos[0], self.pos[2] - self.old_pos[2]);
        let moved = (dx * dx + dz * dz) as f32;
        let mut target = self.body;
        if moved > 0.002_500_000_2 {
            let dir = (dz.atan2(dx) as f32).to_degrees() - 90.0;
            let diff = (wrap(self.yaw) - dir).abs();
            target = if 95.0 < diff && diff < 265.0 {
                dir - 180.0
            } else {
                dir
            };
        }
        self.body += wrap(target - self.body) * 0.3;
        let rel = wrap(self.yaw - self.body);
        if rel.abs() > 50.0 {
            self.body += rel - rel.signum() * 50.0;
        }
        // calculateEntityAnimation / WalkAnimationState.update.
        let dist = (moved as f64).sqrt() as f32;
        self.old_walk_speed = self.walk_speed;
        self.walk_speed += ((dist * 4.0).min(1.0) - self.walk_speed) * 0.4;
        self.walk_pos += self.walk_speed;
    }
}

/// `EntityRenderer.shadowRadius` per type (from the renderers' constructors).
fn shadow_radius(kind: &str) -> f32 {
    match kind {
        "armor_stand" | "shulker" | "item_frame" | "glow_item_frame" | "arrow" => 0.0,
        "tadpole" => 0.14,
        "tropical_fish" | "item" | "experience_orb" => 0.15,
        "pufferfish" => 0.2,
        "bat" | "slime" | "magma_cube" => 0.25,
        "chicken" | "cod" | "endermite" | "frog" | "parrot" | "rabbit" | "silverfish" | "vex" => {
            0.3
        }
        "allay" | "bee" | "cat" | "fox" | "ocelot" | "salmon" => 0.4,
        "cave_spider" => 0.8 * 0.7,
        "camel" | "cow" | "dolphin" | "goat" | "hoglin" | "iron_golem" | "llama"
        | "trader_llama" | "minecart" | "mooshroom" | "pig" | "sheep" | "squid" | "glow_squid"
        | "turtle" | "zoglin" => 0.7,
        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "phantom" => 0.75,
        "boat" | "chest_boat" | "breeze" | "spider" => 0.8,
        "panda" | "polar_bear" | "warden" => 0.9,
        "wither" => 1.0,
        "ravager" | "sniffer" => 1.1,
        "ghast" => 1.5,
        _ => 0.5,
    }
}

/// `EntityRenderDispatcher.renderShadow`: the shadow texture laid on the top faces of the full
/// blocks under the entity, fading with depth below it and with the light there.
fn shadow(
    world: &World,
    pos: [f64; 3],
    camera: [f64; 3],
    radius: f32,
    strength: f32,
    (darken, ambient): (i32, f32),
    out: &mut Vec<EntityVertex>,
) {
    use mc_world::physics::render_flags::COLLISION_FULL;
    let r = radius.min(32.0) as f64;
    let depth = (strength / 0.5).min(radius.min(32.0)) as f64;
    let (x, y, z) = (pos[0], pos[1], pos[2]);
    for bx in (x - r).floor() as i32..=(x + r).floor() as i32 {
        for bz in (z - r).floor() as i32..=(z + r).floor() as i32 {
            let Some(c) = world.chunk(bx >> 4, bz >> 4) else {
                continue;
            };
            let (lx, lz) = ((bx & 15) as usize, (bz & 15) as usize);
            for by in (y - depth).floor() as i32..=y.floor() as i32 {
                let below = c.block(lx, by - 1, lz);
                // RenderShape.INVISIBLE: air, fluids, barriers, light blocks.
                if below.is_air()
                    || matches!(
                        below.name(),
                        "water" | "lava" | "barrier" | "light" | "structure_void" | "moving_piston"
                    )
                {
                    continue;
                }
                // Level.getMaxLocalRawBrightness at the block above the floor.
                let raw =
                    (c.sky_light(lx, by, lz) as i32 - darken).max(c.block_light(lx, by, lz) as i32);
                if raw <= 3 || !below.has_render_flag(COLLISION_FULL) {
                    continue;
                }
                let shape = below.outline_shape();
                if shape.boxes.is_empty() {
                    continue;
                }
                let alpha =
                    (strength * 0.5 * crate::env::brightness(ambient, raw.clamp(0, 15) as u32))
                        .min(1.0);
                if alpha < 0.0 {
                    continue;
                }
                let lo = |a: usize| shape.boxes.iter().map(|b| b[a]).fold(f64::MAX, f64::min);
                let hi = |a: usize| {
                    shape
                        .boxes
                        .iter()
                        .map(|b| b[a + 3])
                        .fold(f64::MIN, f64::max)
                };
                let (x0, x1) = (bx as f64 + lo(0) - x, bx as f64 + hi(0) - x);
                let fy = by as f64 + lo(1) - y;
                let (z0, z1) = (bz as f64 + lo(2) - z, bz as f64 + hi(2) - z);
                let u = |d: f64| (-d / 2.0 / radius as f64 + 0.5) as f32;
                let a = (alpha * 255.0) as u8;
                // VIEW_OFFSET_Z_LAYERING: pulled a little towards the camera.
                let k = 0.99975586;
                let v = |dx: f64, dz: f64| EntityVertex {
                    pos: [
                        ((x + dx - camera[0]) * k) as f32,
                        ((y + fy - camera[1]) * k) as f32,
                        ((z + dz - camera[2]) * k) as f32,
                    ],
                    uv: [u(dx), u(dz)],
                    color: [255, 255, 255, a],
                };
                let q = [v(x0, z0), v(x0, z1), v(x1, z1), v(x1, z0)];
                out.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        }
    }
}

/// `ItemEntity.tick` / `ExperienceOrb.tick` motion: gravity (or drag in fluids), sliding with
/// collisions, ground friction, bouncing; orbs also drift towards the nearest player within 8
/// blocks.
fn drop_tick(e: &mut Entity, world: &World, players: &[[f64; 3]]) {
    use mc_physics::collision::{collide_bounding_box, Aabb};
    let orb = e.kind == "experience_orb";
    let (w, h) = mc_world::items::entity_size(e.kind).unwrap_or((0.25, 0.25));
    let (w, h) = (w as f64, h as f64);
    let block =
        |x: f64, y: f64, z: f64| world.block(x.floor() as i32, y.floor() as i32, z.floor() as i32);
    let fluid = block(e.pos[0], e.pos[1] + h * 0.85 - 0.11111111, e.pos[2])
        .fluid()
        .map(|f| f.kind);
    match fluid {
        Some(mc_world::physics::FluidKind::Water) => {
            e.vel[0] *= 0.99;
            e.vel[2] *= 0.99;
            if e.vel[1] < 0.06 {
                e.vel[1] += 5.0e-4;
            }
        }
        Some(_) if !orb => {
            e.vel[0] *= 0.95;
            e.vel[2] *= 0.95;
            if e.vel[1] < 0.06 {
                e.vel[1] += 5.0e-4;
            }
        }
        _ => e.vel[1] -= if orb { 0.03 } else { 0.04 },
    }
    if orb {
        // ExperienceOrb.scanForEntities / tick: pulled towards the player.
        let target = [e.pos[0], e.pos[1], e.pos[2]];
        if let Some(p) = players.iter().min_by(|a, b| {
            let d = |p: &[f64; 3]| (0..3).map(|i| (p[i] - target[i]).powi(2)).sum::<f64>();
            d(a).total_cmp(&d(b))
        }) {
            let v = [
                p[0] - e.pos[0],
                p[1] + 1.62 / 2.0 - e.pos[1],
                p[2] - e.pos[2],
            ];
            let d = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
            if d < 64.0 && d > 0.0 {
                let len = d.sqrt();
                let k = 1.0 - len / 8.0;
                for (vel, v) in e.vel.iter_mut().zip(v) {
                    *vel += v / len * k * k * 0.1;
                }
            }
        }
    }
    let horizontal = e.vel[0] * e.vel[0] + e.vel[2] * e.vel[2];
    if orb || !e.on_ground || horizontal > 1.0e-5 || (e.age as i32 + e.id) % 4 == 0 {
        let b = Aabb::new(
            [e.pos[0] - w / 2.0, e.pos[1], e.pos[2] - w / 2.0],
            [e.pos[0] + w / 2.0, e.pos[1] + h, e.pos[2] + w / 2.0],
        );
        let v = e.vel;
        let c = collide_bounding_box(world, v, &b);
        for (p, c) in e.pos.iter_mut().zip(c) {
            *p += c;
        }
        e.on_ground = v[1] != c[1] && v[1] < 0.0;
        // Entity.move: blocked axes stop; landing stops the fall (updateEntityAfterFallOn).
        if v[0] != c[0] {
            e.vel[0] = 0.0;
        }
        if v[2] != c[2] {
            e.vel[2] = 0.0;
        }
        if v[1] != c[1] {
            e.vel[1] = 0.0;
        }
        let mut friction = 0.98;
        if e.on_ground {
            friction = block(e.pos[0], e.pos[1] - 0.500001, e.pos[2])
                .block_physics()
                .friction as f64
                * 0.98;
        }
        e.vel[0] *= friction;
        e.vel[1] *= 0.98;
        e.vel[2] *= friction;
        if e.on_ground && e.vel[1] < 0.0 {
            e.vel[1] *= if orb { -0.9 } else { -0.5 };
        }
    }
}

/// `ItemEntityRenderer`: the item bobbing and spinning on its ground transform, with up to
/// five copies for bigger stacks (spread in 3D for block-like models, stacked flat otherwise),
/// their offsets from a `Random` seeded with the item id.
fn item_entity(
    model: &HeldModel,
    slot: &play::Slot,
    e: &Entity,
    rel: [f64; 3],
    partial: f32,
    light: [f32; 3],
    out: &mut dyn FnMut(&str, bool, &[EntityVertex]),
) {
    let mut random = JavaRandom::new(slot.item as i64);
    let age = e.age as f32 + partial;
    let bob = (age / 10.0 + e.bob_offs).sin() * 0.1 + 0.1;
    let g = model.ground.scale;
    let mut m = translate(rel[0] as f32, rel[1] as f32, rel[2] as f32);
    m = mul(&m, &translate(0.0, bob + 0.25 * g[1], 0.0));
    m = mul(&m, &rot_y(age / 20.0 + e.bob_offs));
    // getRenderedAmount.
    let copies = match slot.count {
        c if c > 48 => 5,
        c if c > 32 => 4,
        c if c > 16 => 3,
        c if c > 1 => 2,
        _ => 1,
    };
    if !model.gui3d {
        m = mul(
            &m,
            &translate(0.0, 0.0, -0.09375 * (copies - 1) as f32 * 0.5 * g[2]),
        );
    }
    for k in 0..copies {
        let mut mk = m;
        if k > 0 {
            let mut r = |s: f32| (random.next_float() * 2.0 - 1.0) * s;
            mk = if model.gui3d {
                let (x, y, z) = (r(0.15), r(0.15), r(0.15));
                mul(&mk, &translate(x, y, z))
            } else {
                let (x, y) = (r(0.075), r(0.075));
                mul(&mk, &translate(x, y, 0.0))
            };
        }
        held::emit_item(model, &model.ground, &mk, light, out);
        if !model.gui3d {
            m = mul(&m, &translate(0.0, 0.0, 0.09375 * g[2]));
        }
    }
}

/// `ExperienceOrbRenderer`: a camera-facing sprite from `experience_orb.png`, its green
/// pulsing through red and blue.
fn orb(
    e: &Entity,
    rel: [f64; 3],
    partial: f32,
    look: [f32; 2],
    light: [f32; 3],
    out: &mut Vec<EntityVertex>,
) {
    let icon = orb_icon(e.value);
    let (u0, u1) = (
        (icon % 4 * 16) as f32 / 64.0,
        (icon % 4 * 16 + 16) as f32 / 64.0,
    );
    let (v0, v1) = (
        (icon / 4 * 16) as f32 / 64.0,
        (icon / 4 * 16 + 16) as f32 / 64.0,
    );
    let t = (e.age as f32 + partial) / 2.0;
    let r = ((t.sin() + 1.0) * 0.5 * 255.0) as i32 as f32 / 255.0;
    let b = (((t + 4.1887903).sin() + 1.0) * 0.1 * 255.0) as i32 as f32 / 255.0;
    let mut m = translate(rel[0] as f32, rel[1] as f32 + 0.1, rel[2] as f32);
    m = mul(&m, &camera_to_world(look[0], look[1]));
    m = mul(&m, &scale(0.3, 0.3, 0.3));
    // The normal (0, 1, 0) turned with the sprite: the camera's up.
    let up = entity::apply(&m, [0.0, 1.0, 0.0], 0.0);
    let len = (up[0] * up[0] + up[1] * up[1] + up[2] * up[2])
        .sqrt()
        .max(1e-6);
    let k = entity::shade(up.map(|c| c / len));
    let c = [r, 1.0, b];
    let color: [u8; 3] =
        std::array::from_fn(|i| (c[i] * k * light[i] * 255.0).round().clamp(0.0, 255.0) as u8);
    let v = |x: f32, y: f32, u: f32, vv: f32| EntityVertex {
        pos: entity::apply(&m, [x, y, 0.0], 1.0),
        uv: [u, vv],
        color: [color[0], color[1], color[2], 128],
    };
    let q = [
        v(-0.5, -0.25, u0, v1),
        v(0.5, -0.25, u1, v1),
        v(0.5, 0.75, u1, v0),
        v(-0.5, 0.75, u0, v0),
    ];
    out.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
}

/// Sky and block light at an entity's light probe (its eyes).
fn light_levels(world: &World, feet: [f64; 3], eye: f64) -> (u8, u8) {
    let (x, y, z) = (
        feet[0].floor() as i32,
        (feet[1] + eye).floor() as i32,
        feet[2].floor() as i32,
    );
    world.chunk(x >> 4, z >> 4).map_or((15, 0), |c| {
        let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
        (c.sky_light(lx, y, lz), c.block_light(lx, y, lz))
    })
}

/// `ExperienceOrb.getIcon`: the sprite for an orb's value.
fn orb_icon(value: i32) -> i32 {
    match value {
        v if v >= 2477 => 10,
        v if v >= 1237 => 9,
        v if v >= 617 => 8,
        v if v >= 307 => 7,
        v if v >= 149 => 6,
        v if v >= 73 => 5,
        v if v >= 37 => 4,
        v if v >= 17 => 3,
        v if v >= 7 => 2,
        v if v >= 3 => 1,
        _ => 0,
    }
}

/// `LightningBoltRenderer`: four nested glows of a jagged column 128 blocks tall plus two
/// branches, from the bolt's seed, in (0.45, 0.45, 0.5) at alpha 0.3, drawn additively.
fn lightning(seed: i64, base: [f32; 3], out: &mut Vec<EntityVertex>) {
    let mut xs = [0.0f32; 8];
    let mut zs = [0.0f32; 8];
    let (mut fx, mut fz) = (0.0f32, 0.0f32);
    let mut random = JavaRandom::new(seed);
    for i in (0..8).rev() {
        xs[i] = fx;
        zs[i] = fz;
        fx += (random.next_int(11) - 5) as f32;
        fz += (random.next_int(11) - 5) as f32;
    }
    let color = [
        (0.45f32 * 255.0) as u8,
        (0.45f32 * 255.0) as u8,
        (0.5f32 * 255.0) as u8,
        (0.3f32 * 255.0) as u8,
    ];
    let v = |x: f32, y: f32, z: f32| EntityVertex {
        pos: [base[0] + x, base[1] + y, base[2] + z],
        uv: [0.5, 0.5],
        color,
    };
    #[allow(clippy::too_many_arguments)]
    let quad = |out: &mut Vec<EntityVertex>,
                x1: f32,
                z1: f32,
                y: i32,
                x2: f32,
                z2: f32,
                w1: f32,
                w2: f32,
                s: [bool; 4]| {
        let sign = |b: bool, w: f32| if b { w } else { -w };
        let q = [
            v(x1 + sign(s[0], w2), (y * 16) as f32, z1 + sign(s[1], w2)),
            v(
                x2 + sign(s[0], w1),
                ((y + 1) * 16) as f32,
                z2 + sign(s[1], w1),
            ),
            v(
                x2 + sign(s[2], w1),
                ((y + 1) * 16) as f32,
                z2 + sign(s[3], w1),
            ),
            v(x1 + sign(s[2], w2), (y * 16) as f32, z1 + sign(s[3], w2)),
        ];
        out.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
    };
    for j in 0..4 {
        let mut random1 = JavaRandom::new(seed);
        for k in 0..3 {
            let mut l = 7;
            let mut i1 = 0;
            if k > 0 {
                l = 7 - k;
                i1 = l - 2;
            }
            let mut f2 = xs[l as usize] - fx;
            let mut f3 = zs[l as usize] - fz;
            for j1 in (i1..=l).rev() {
                let (f4, f5) = (f2, f3);
                if k == 0 {
                    f2 += (random1.next_int(11) - 5) as f32;
                    f3 += (random1.next_int(11) - 5) as f32;
                } else {
                    f2 += (random1.next_int(31) - 15) as f32;
                    f3 += (random1.next_int(31) - 15) as f32;
                }
                let mut f10 = 0.1 + j as f32 * 0.2;
                if k == 0 {
                    f10 *= j1 as f32 * 0.1 + 1.0;
                }
                let mut f11 = 0.1 + j as f32 * 0.2;
                if k == 0 {
                    f11 *= (j1 as f32 - 1.0) * 0.1 + 1.0;
                }
                for s in [
                    [false, false, true, false],
                    [true, false, true, true],
                    [true, true, false, true],
                    [false, true, false, false],
                ] {
                    quad(out, f2, f3, j1, f4, f5, f10, f11, s);
                }
            }
        }
    }
}

/// Eye height: vanilla's overrides for common types, else `EntityDimensions.height * 0.85`.
fn eye_height(kind: &str) -> f32 {
    match kind {
        "player" => 1.62,
        "zombie" | "husk" | "drowned" | "zombie_villager" | "villager" | "wandering_trader"
        | "witch" | "pillager" | "vindicator" | "evoker" => 1.62,
        "skeleton" | "stray" => 1.74,
        "wither_skeleton" => 2.1,
        "creeper" => 1.445,
        "enderman" => 2.55,
        "cow" | "mooshroom" => 1.3,
        "pig" => 0.765,
        "sheep" => 1.235,
        "chicken" => 0.644,
        "spider" => 0.65,
        "cave_spider" => 0.45,
        "wolf" => 0.68,
        "cat" | "ocelot" => 0.595,
        "horse" | "donkey" | "mule" => 1.52,
        "armor_stand" => 1.7775,
        _ => mc_world::items::entity_size(kind).map_or(1.62, |s| s.1 * 0.85),
    }
}

/// The lightmap colour at an entity's eyes (`getLightProbePosition`), sampled like the
/// shaders do: coordinates `level * 16 / 256` with linear filtering, which lands halfway
/// between texels `level - 1` and `level`.
pub fn light_at(world: &World, lightmap: &[u8], feet: [f64; 3], eye_height: f32) -> [f32; 3] {
    let (x, y, z) = (
        feet[0].floor() as i32,
        (feet[1] + eye_height as f64).floor() as i32,
        feet[2].floor() as i32,
    );
    let (sky, block) = world.chunk(x >> 4, z >> 4).map_or((15, 0), |c| {
        (
            c.sky_light((x & 15) as usize, y, (z & 15) as usize),
            c.block_light((x & 15) as usize, y, (z & 15) as usize),
        )
    });
    lightmap_color(lightmap, sky, block)
}

/// A lightmap colour for sky and block light levels, sampled like the shaders do.
pub fn lightmap_color(lightmap: &[u8], sky: u8, block: u8) -> [f32; 3] {
    let texel = |s: usize, b: usize| -> [f32; 3] {
        let o = (s * 16 + b) * 4;
        lightmap.get(o..o + 3).map_or([1.0; 3], |p| {
            [
                p[0] as f32 / 255.0,
                p[1] as f32 / 255.0,
                p[2] as f32 / 255.0,
            ]
        })
    };
    // Texel coordinate minus half a texel, clamped to the texture like the shader's clamp.
    let axis = |level: u8| -> (usize, usize, f32) {
        let t = (level as f32 - 0.5).clamp(0.0, 15.0);
        (
            t.floor() as usize,
            (t.floor() as usize + 1).min(15),
            t.fract(),
        )
    };
    let (s0, s1, fs) = axis(sky);
    let (b0, b1, fb) = axis(block);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    mix(
        mix(texel(s0, b0), texel(s0, b1), fb),
        mix(texel(s1, b0), texel(s1, b1), fb),
        fs,
    )
}

/// Frustum planes (a, b, c, d), inside where a*x + b*y + c*z + d >= 0, of a column-major
/// view-projection (left, right, bottom, top, near).
pub fn frustum_planes(m: &[[f32; 4]; 4]) -> [[f32; 4]; 5] {
    let row = |r: usize| [m[0][r], m[1][r], m[2][r], m[3][r]];
    let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
    let add = |a: [f32; 4], b: [f32; 4]| std::array::from_fn(|i| a[i] + b[i]);
    let sub = |a: [f32; 4], b: [f32; 4]| std::array::from_fn(|i| a[i] - b[i]);
    [add(r3, r0), sub(r3, r0), add(r3, r1), sub(r3, r1), r2]
}

pub fn aabb_visible(planes: &[[f32; 4]; 5], lo: [f32; 3], hi: [f32; 3]) -> bool {
    planes.iter().all(|p| {
        let c: [f32; 3] = std::array::from_fn(|a| if p[a] >= 0.0 { hi[a] } else { lo[a] });
        p[0] * c[0] + p[1] * c[1] + p[2] * c[2] + p[3] >= 0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightning_has_vanilla_shape() {
        let mut v = Vec::new();
        lightning(1234, [0.0; 3], &mut v);
        // 4 glows x (8 trunk + 3 + 3 branch segments) x 4 sides, two triangles each.
        assert_eq!(v.len(), 4 * 14 * 4 * 6);
        let top = v.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        let bottom = v.iter().map(|v| v.pos[1]).fold(f32::MAX, f32::min);
        assert_eq!((bottom, top), (0.0, 128.0));
        // The trunk ends at the bolt's position at the bottom.
        let base: Vec<_> = v.iter().filter(|v| v.pos[1] == 0.0).collect();
        assert!(base
            .iter()
            .all(|v| v.pos[0].abs() < 1.5 && v.pos[2].abs() < 1.5));
    }
}
