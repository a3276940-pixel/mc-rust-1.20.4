//! Block entities as vanilla's client animates and draws them: chest and shulker box lids
//! driven by block events, ringing bells, enchanting table books that turn to the nearest
//! player, all posed by `mc_mesh::block_entity` within 64 blocks (`BlockEntityRenderer`'s view
//! distance) and inside the frustum.

use crate::entities::{aabb_visible, frustum_planes, lightmap_color};
use mc_assets::font::Font;
use mc_mesh::block_entity::{self, BlockEntityView, Book};
use mc_mesh::entity::EntityVertex;
use mc_protocol::packets::play::BlockAction;
use mc_world::World;
use std::collections::HashMap;
use std::f32::consts::PI;

/// Animation state of one block entity (only kept for those that move).
#[derive(Clone, Debug, Default)]
struct Anim {
    /// `ChestLidController` / `ShulkerBoxBlockEntity`: progress now and last tick.
    lid: f32,
    old_lid: f32,
    /// Chests: `shouldBeOpen`. Shulker boxes: opening (true) or closing.
    opening: bool,
    /// `BellBlockEntity`: ticks since rung and the side hit, while shaking.
    bell: Option<(u32, u8)>,
    book: BookAnim,
}

/// `EnchantmentTableBlockEntity`'s fields.
#[derive(Clone, Debug, Default)]
struct BookAnim {
    time: u32,
    flip: f32,
    old_flip: f32,
    flip_target: f32,
    flip_speed: f32,
    open: f32,
    old_open: f32,
    rot: f32,
    old_rot: f32,
    target_rot: f32,
}

#[derive(Default)]
pub struct BlockEntities {
    anims: HashMap<[i32; 3], Anim>,
    /// `EnchantmentTableBlockEntity.RANDOM` (page flips; not seeded like vanilla's).
    random: u64,
}

fn wrap_pi(mut a: f32) -> f32 {
    while a >= PI {
        a -= 2.0 * PI;
    }
    while a < -PI {
        a += 2.0 * PI;
    }
    a
}

/// `ChestBlock.getConnectedDirection` as an (x, z) step: the other half of a double chest.
fn chest_partner(facing: &str, kind: &str) -> Option<(i32, i32)> {
    // LEFT -> facing.getClockWise(), RIGHT -> getCounterClockWise().
    let (cw, ccw) = match facing {
        "north" => ((1, 0), (-1, 0)),
        "south" => ((-1, 0), (1, 0)),
        "west" => ((0, -1), (0, 1)),
        _ => ((0, 1), (0, -1)),
    };
    match kind {
        "left" => Some(cw),
        "right" => Some(ccw),
        _ => None,
    }
}

impl BlockEntities {
    pub fn clear(&mut self) {
        self.anims.clear();
    }

    /// `BlockEntity.triggerEvent` for the block entities that animate.
    pub fn block_action(&mut self, world: &World, a: &BlockAction) {
        let pos = [a.pos.x, a.pos.y, a.pos.z];
        let name = world.block(pos[0], pos[1], pos[2]).name();
        if a.action != 1 {
            return;
        }
        if matches!(name, "chest" | "trapped_chest" | "ender_chest") {
            self.anims.entry(pos).or_default().opening = a.param > 0;
        } else if name.ends_with("shulker_box") {
            let anim = self.anims.entry(pos).or_default();
            match a.param {
                0 => anim.opening = false,
                1 => anim.opening = true,
                _ => {}
            }
        } else if name == "bell" {
            self.anims.entry(pos).or_default().bell = Some((0, a.param));
        }
    }

    /// One client tick: lids move a tenth of the way per tick, bells ring for 50 ticks,
    /// enchanting table books within reach of `players` turn towards the nearest.
    pub fn tick(&mut self, world: &World, camera: [f64; 3], players: &[[f64; 3]]) {
        // Books near the camera are animated even without events.
        let (cx, cz) = ((camera[0] as i32) >> 4, (camera[2] as i32) >> 4);
        for x in cx - 4..=cx + 4 {
            for z in cz - 4..=cz + 4 {
                let Some(c) = world.chunk(x, z) else { continue };
                for b in &c.block_entities {
                    let state = c.block(b.x as usize, b.y as i32, b.z as usize);
                    if state.name() == "enchanting_table" {
                        let pos = [x * 16 + b.x as i32, b.y as i32, z * 16 + b.z as i32];
                        self.anims.entry(pos).or_default();
                    }
                }
            }
        }
        let mut random = self.random;
        let mut next = |bound: u32| {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((random >> 33) % bound as u64) as i32
        };
        self.anims.retain(|pos, anim| {
            let name = world.block(pos[0], pos[1], pos[2]).name();
            if matches!(name, "chest" | "trapped_chest" | "ender_chest") {
                // ChestLidController.tickLid.
                anim.old_lid = anim.lid;
                anim.lid = if anim.opening {
                    (anim.lid + 0.1).min(1.0)
                } else {
                    (anim.lid - 0.1).max(0.0)
                };
                anim.opening || anim.lid > 0.0 || anim.old_lid > 0.0
            } else if name.ends_with("shulker_box") {
                // ShulkerBoxBlockEntity.updateAnimation.
                anim.old_lid = anim.lid;
                anim.lid = if anim.opening {
                    (anim.lid + 0.1).min(1.0)
                } else {
                    (anim.lid - 0.1).max(0.0)
                };
                anim.opening || anim.lid > 0.0 || anim.old_lid > 0.0
            } else if name == "bell" {
                // BellBlockEntity.tick: shakes for 50 ticks.
                if let Some((t, _)) = &mut anim.bell {
                    *t += 1;
                    if *t >= 50 {
                        anim.bell = None;
                    }
                }
                anim.bell.is_some()
            } else if name == "enchanting_table" {
                let b = &mut anim.book;
                let center = [
                    pos[0] as f64 + 0.5,
                    pos[1] as f64 + 0.5,
                    pos[2] as f64 + 0.5,
                ];
                // EnchantmentTableBlockEntity.bookAnimationTick.
                b.old_open = b.open;
                b.old_rot = b.rot;
                let near = players
                    .iter()
                    .filter(|p| {
                        let d = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
                        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 9.0
                    })
                    .min_by(|a, b| {
                        let dist =
                            |p: &[f64; 3]| (0..3).map(|i| (p[i] - center[i]).powi(2)).sum::<f64>();
                        dist(a).total_cmp(&dist(b))
                    });
                if let Some(p) = near {
                    b.target_rot = ((p[2] - center[2]).atan2(p[0] - center[0])) as f32;
                    b.open += 0.1;
                    if b.open < 0.5 || next(40) == 0 {
                        let old = b.flip_target;
                        loop {
                            b.flip_target += (next(4) - next(4)) as f32;
                            if old != b.flip_target {
                                break;
                            }
                        }
                    }
                } else {
                    b.target_rot += 0.02;
                    b.open -= 0.1;
                }
                b.rot = wrap_pi(b.rot);
                b.target_rot = wrap_pi(b.target_rot);
                b.rot += wrap_pi(b.target_rot - b.rot) * 0.4;
                b.open = b.open.clamp(0.0, 1.0);
                b.time += 1;
                b.old_flip = b.flip;
                let f = ((b.flip_target - b.flip) * 0.4).clamp(-0.2, 0.2);
                b.flip_speed += (f - b.flip_speed) * 0.9;
                b.flip += b.flip_speed;
                // Forget tables far away.
                let d = [camera[0] - center[0], camera[2] - center[2]];
                d[0] * d[0] + d[1] * d[1] < 96.0 * 96.0
            } else {
                false
            }
        });
        self.random = random;
    }

    fn lid(&self, pos: [i32; 3], partial: f32) -> f32 {
        self.anims
            .get(&pos)
            .map_or(0.0, |a| a.old_lid + (a.lid - a.old_lid) * partial)
    }

    /// Triangles for every block entity vanilla would draw this frame, through
    /// `out(texture, translucent, vertices)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        world: &World,
        lightmap: &[u8],
        camera: [f64; 3],
        game_time: i64,
        partial: f32,
        view_proj: &[[f32; 4]; 4],
        font: Option<&Font>,
        out: &mut dyn FnMut(&str, bool, &[EntityVertex]),
    ) {
        let planes = frustum_planes(view_proj);
        let (cx, cz) = (
            (camera[0].floor() as i32) >> 4,
            (camera[2].floor() as i32) >> 4,
        );
        let light_at = |x: i32, y: i32, z: i32| -> (u8, u8) {
            world.chunk(x >> 4, z >> 4).map_or((15, 0), |c| {
                let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
                let emission = c.block(lx, y, lz).light_emission();
                (
                    c.sky_light(lx, y, lz),
                    c.block_light(lx, y, lz).max(emission),
                )
            })
        };
        for x in cx - 4..=cx + 4 {
            for z in cz - 4..=cz + 4 {
                let Some(c) = world.chunk(x, z) else { continue };
                for b in &c.block_entities {
                    let pos = [x * 16 + b.x as i32, b.y as i32, z * 16 + b.z as i32];
                    let rel = [
                        (pos[0] as f64 - camera[0]) as f32,
                        (pos[1] as f64 - camera[1]) as f32,
                        (pos[2] as f64 - camera[2]) as f32,
                    ];
                    // BlockEntityRenderer.shouldRender: the block's centre within 64 blocks.
                    let d = [rel[0] + 0.5, rel[1] + 0.5, rel[2] + 0.5];
                    if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= 64.0 * 64.0 {
                        continue;
                    }
                    // Banners reach two blocks up; signs, beds and skulls stay near the block.
                    let lo = [rel[0] - 0.5, rel[1] - 0.5, rel[2] - 0.5];
                    let hi = [rel[0] + 1.5, rel[1] + 2.5, rel[2] + 1.5];
                    if !aabb_visible(&planes, lo, hi) {
                        continue;
                    }
                    let state = c.block(b.x as usize, b.y as i32, b.z as usize);
                    let (mut sky, mut block) = light_at(pos[0], pos[1], pos[2]);
                    let mut open = self.lid(pos, partial);
                    // DoubleBlockCombiner: both halves of a double chest share the brighter
                    // light and the wider-open lid.
                    if let Some((dx, dz)) = chest_partner(
                        state.get("facing").unwrap_or("north"),
                        state.get("type").unwrap_or("single"),
                    ) {
                        let other = [pos[0] + dx, pos[1], pos[2] + dz];
                        if world.block(other[0], other[1], other[2]).name() == state.name() {
                            let (s2, b2) = light_at(other[0], other[1], other[2]);
                            sky = sky.max(s2);
                            block = block.max(b2);
                            open = open.max(self.lid(other, partial));
                        }
                    }
                    let anim = self.anims.get(&pos);
                    let book = anim.map_or(Book::default(), |a| {
                        let b = &a.book;
                        Book {
                            time: b.time as f32 + partial,
                            rot: b.old_rot + wrap_pi(b.rot - b.old_rot) * partial,
                            flip: b.old_flip + (b.flip - b.old_flip) * partial,
                            open: b.old_open + (b.open - b.old_open) * partial,
                        }
                    });
                    let view = BlockEntityView {
                        state,
                        pos,
                        rel,
                        data: b.data.as_ref(),
                        open,
                        bell: anim
                            .and_then(|a| a.bell)
                            .map(|(t, dir)| (t as f32 + partial, dir)),
                        book,
                        game_time,
                        partial,
                        light: lightmap_color(lightmap, sky, block),
                        full_light: lightmap_color(lightmap, 15, 15),
                        camera_dist_sq: d[0] * d[0] + d[1] * d[1] + d[2] * d[2],
                        font,
                    };
                    block_entity::emit(&view, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_chest_halves_point_at_each_other() {
        // Facing south, the left half's partner is to the west (clockwise of south).
        assert_eq!(chest_partner("south", "left"), Some((-1, 0)));
        assert_eq!(chest_partner("south", "right"), Some((1, 0)));
        assert_eq!(chest_partner("north", "single"), None);
    }
}
