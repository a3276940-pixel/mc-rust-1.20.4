//! Other entities as vanilla's client tracks them: spawn, relative and absolute moves
//! interpolated over 3 ticks (`LivingEntity.lerpTo`), head turns, the body following the head
//! (`tickHeadTurn`) and the walk animation, posed with `mc_mesh::entity` each frame.

use mc_mesh::entity::{self, EntityVertex, Pose};
use mc_protocol::packets::play;
use mc_world::World;
use std::collections::HashMap;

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

#[derive(Default)]
pub struct Entities {
    pub map: HashMap<i32, Entity>,
}

impl Entities {
    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn spawn(&mut self, s: &play::SpawnEntity) {
        let kind = mc_world::items::entity_type_name(s.kind).unwrap_or("unknown");
        let (yaw, pitch, head) = (angle(s.yaw), angle(s.pitch), angle(s.head_yaw));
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
            },
        );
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
        e.lerp_to(e.server, rot);
    }

    pub fn teleported(&mut self, t: &play::TeleportEntity) {
        let Some(e) = self.map.get_mut(&t.id) else {
            return;
        };
        e.server = t.pos;
        e.lerp_to(t.pos, [angle(t.yaw), angle(t.pitch)]);
    }

    pub fn head(&mut self, h: &play::RotateHead) {
        if let Some(e) = self.map.get_mut(&h.id) {
            e.head_target = angle(h.head_yaw);
            e.head_steps = 3;
        }
    }

    /// One client tick for every entity.
    pub fn tick(&mut self) {
        for e in self.map.values_mut() {
            e.tick();
        }
    }

    /// Triangles for every drawable entity near the camera, grouped by texture path.
    pub fn draw(
        &self,
        world: &World,
        camera: [f64; 3],
        partial: f32,
        max_dist: f64,
        mut out: impl FnMut(&str, &[EntityVertex]),
    ) {
        let mut verts = Vec::new();
        for e in self.map.values() {
            let p: [f64; 3] =
                std::array::from_fn(|a| e.old_pos[a] + (e.pos[a] - e.old_pos[a]) * partial as f64);
            let rel = [p[0] - camera[0], p[1] - camera[1], p[2] - camera[2]];
            if rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2] > max_dist * max_dist {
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
                light: light_at(world, p),
            };
            verts.clear();
            entity::emit(&model, &pose, &mut verts);
            out(&texture, &verts);
        }
    }
}

impl Entity {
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

/// Lightmap brightness at a position (the brighter of sky and block light, like the world).
fn light_at(world: &World, p: [f64; 3]) -> f32 {
    let (x, y, z) = (
        p[0].floor() as i32,
        (p[1] + 0.5).floor() as i32,
        p[2].floor() as i32,
    );
    let level = world.chunk(x >> 4, z >> 4).map_or(15, |c| {
        c.sky_light((x & 15) as usize, y, (z & 15) as usize)
            .max(c.block_light((x & 15) as usize, y, (z & 15) as usize))
    });
    mc_mesh::mesher::brightness(level)
}
