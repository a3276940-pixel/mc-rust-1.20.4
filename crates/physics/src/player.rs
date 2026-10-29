//! The local player's movement tick, ported from vanilla 1.20.4's client (`LocalPlayer.tick` →
//! `Player.tick` → `Entity.baseTick` → `LocalPlayer.aiStep` → `LivingEntity.travel` →
//! `Entity.move`), including its quirks: float/double conversions, the table sine, the
//! one-tick-late speed attribute, the supporting-block lookup and the sneak edge back-off.
//!
//! Not modelled yet: status effects (speed, jump boost, slow falling, levitation, dolphin's
//! grace), enchantments (depth strider, soul speed, swift sneak), elytra, riding, item use
//! slowdown, auto-jump, entity collisions (boats, shulkers) and the world border.

use crate::collision::{self, Aabb, Level, Vec3};
use crate::mth::{self, DEG_TO_RAD};
use mc_world::physics::{Fluid, FluidKind};
use mc_world::BlockState;

/// One tick of movement input (`Input`): impulses in -1..=1 (keyboard gives -1, 0 or 1; a
/// touch joystick gives values in between).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Input {
    /// Forward (+) / backward (-).
    pub forward: f32,
    /// Left (+) / right (-).
    pub left: f32,
    pub jump: bool,
    pub shift: bool,
    /// The sprint key is held.
    pub sprint: bool,
}

impl Input {
    fn has_forward_impulse(&self) -> bool {
        self.forward > 1.0e-5
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Standing,
    Crouching,
    Swimming,
}

impl Pose {
    /// (width, height, eye height).
    pub fn dimensions(self) -> (f32, f32, f32) {
        match self {
            Pose::Standing => (0.6, 1.8, 1.62),
            Pose::Crouching => (0.6, 1.5, 1.27),
            Pose::Swimming => (0.6, 0.6, 0.4),
        }
    }
}

/// Packets the tick wants sent, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outgoing {
    Position {
        pos: Vec3,
        on_ground: bool,
    },
    PositionRotation {
        pos: Vec3,
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    },
    Rotation {
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    },
    OnGround(bool),
    /// Player Command action (see `mc_protocol::packets::play::PlayerCommand`).
    Command(i32),
    /// Player Abilities flags (0x02 = flying).
    Abilities(u8),
}

const PRESS_SHIFT_KEY: i32 = 0;
const RELEASE_SHIFT_KEY: i32 = 1;
const START_SPRINTING: i32 = 3;
const STOP_SPRINTING: i32 = 4;

/// The sprinting speed modifier (`LivingEntity.SPEED_MODIFIER_SPRINTING`).
const SPRINT_MODIFIER: u128 = 0x662A6B8D_DA3E_4C1C_8813_96EA6097278D;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Abilities {
    pub invulnerable: bool,
    pub flying: bool,
    pub may_fly: bool,
    pub instabuild: bool,
    pub flying_speed: f32,
    pub walking_speed: f32,
}

impl Default for Abilities {
    fn default() -> Self {
        Abilities {
            invulnerable: false,
            flying: false,
            may_fly: false,
            instabuild: false,
            flying_speed: 0.05,
            walking_speed: 0.1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Player {
    pub pos: Vec3,
    /// Position at the start of the tick, for interpolation.
    pub old_pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub minor_horizontal_collision: bool,
    pub vertical_collision: bool,
    pub fall_distance: f32,
    pub pose: Pose,
    pub abilities: Abilities,
    pub spectator: bool,
    pub food: i32,
    pub sprinting: bool,
    pub swimming: bool,
    /// Lowest world y (vanilla falls slowly into unloaded chunks above it).
    pub min_y: i32,
    /// The dimension is "ultra warm" (the Nether): lava pushes harder.
    pub ultra_warm: bool,
    /// `Entity.walkDist`: horizontal distance moved times 0.6 (view bobbing), and its value at
    /// the start of the tick.
    pub walk_dist: f32,
    pub old_walk_dist: f32,
    /// `Player.bob`: eases towards the horizontal speed (at most 0.1) while on the ground.
    pub bob: f32,
    pub old_bob: f32,
    crouching: bool,
    /// `LivingEntity.speed`: the movement speed attribute as of the end of the last tick.
    speed: f32,
    speed_base: f64,
    /// (uuid, amount, operation) of the movement speed attribute.
    speed_modifiers: Vec<(u128, f64, u8)>,
    no_jump_delay: i32,
    jump_trigger_time: i32,
    sprint_trigger_time: i32,
    jumping: bool,
    xxa: f32,
    zza: f32,
    stuck: Vec3,
    was_touching_water: bool,
    water_height: f64,
    lava_height: f64,
    eye_in_water: bool,
    was_eye_in_water: bool,
    first_tick: bool,
    supporting: Option<[i32; 3]>,
    on_ground_no_blocks: bool,
    /// The input as of the last tick (vanilla's `Input` object persists between ticks).
    input: Input,
    last_sent: Vec3,
    last_rot: [f32; 2],
    position_reminder: i32,
    last_on_ground: bool,
    was_shift_down: bool,
    was_sprinting: bool,
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn length_sqr(v: Vec3) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

fn horizontal_sqr(v: Vec3) -> f64 {
    v[0] * v[0] + v[2] * v[2]
}

const CLIMBABLE: [&str; 9] = [
    "ladder",
    "vine",
    "scaffolding",
    "weeping_vines",
    "weeping_vines_plant",
    "twisting_vines",
    "twisting_vines_plant",
    "cave_vines",
    "cave_vines_plant",
];

impl Player {
    pub fn new(pos: Vec3, yaw: f32, pitch: f32) -> Player {
        Player {
            pos,
            old_pos: pos,
            vel: [0.0; 3],
            yaw,
            pitch,
            on_ground: false,
            horizontal_collision: false,
            minor_horizontal_collision: false,
            vertical_collision: false,
            fall_distance: 0.0,
            pose: Pose::Standing,
            abilities: Abilities::default(),
            spectator: false,
            food: 20,
            sprinting: false,
            swimming: false,
            min_y: -64,
            ultra_warm: false,
            walk_dist: 0.0,
            old_walk_dist: 0.0,
            bob: 0.0,
            old_bob: 0.0,
            crouching: false,
            speed: 0.0,
            speed_base: 0.1,
            speed_modifiers: Vec::new(),
            no_jump_delay: 0,
            jump_trigger_time: 0,
            sprint_trigger_time: 0,
            jumping: false,
            xxa: 0.0,
            zza: 0.0,
            stuck: [0.0; 3],
            was_touching_water: false,
            water_height: 0.0,
            lava_height: 0.0,
            eye_in_water: false,
            was_eye_in_water: false,
            first_tick: true,
            supporting: None,
            on_ground_no_blocks: false,
            input: Input::default(),
            last_sent: pos,
            last_rot: [yaw, pitch],
            position_reminder: 0,
            last_on_ground: false,
            was_shift_down: false,
            was_sprinting: false,
        }
    }

    /// The block the player stands on (`mainSupportingBlockPos`).
    pub fn supporting_block(&self) -> Option<[i32; 3]> {
        self.supporting
    }

    pub fn eye_height(&self) -> f32 {
        self.pose.dimensions().2
    }

    fn box_for(&self, pose: Pose, pos: Vec3) -> Aabb {
        let (w, h, _) = pose.dimensions();
        let f = (w / 2.0) as f64;
        Aabb::new(
            [pos[0] - f, pos[1], pos[2] - f],
            [pos[0] + f, pos[1] + h as f64, pos[2] + f],
        )
    }

    pub fn bounding_box(&self) -> Aabb {
        self.box_for(self.pose, self.pos)
    }

    fn block_position(&self) -> [i32; 3] {
        [
            mth::floor(self.pos[0]),
            mth::floor(self.pos[1]),
            mth::floor(self.pos[2]),
        ]
    }

    fn state(level: &dyn Level, p: [i32; 3]) -> BlockState {
        level.block(p[0], p[1], p[2]).unwrap_or(BlockState::AIR)
    }

    fn feet_state(&self, level: &dyn Level) -> BlockState {
        Self::state(level, self.block_position())
    }

    pub fn is_in_water(&self) -> bool {
        self.was_touching_water
    }

    pub fn is_under_water(&self) -> bool {
        self.was_eye_in_water && self.is_in_water()
    }

    /// The eyes are in water (`isEyeInFluid(WATER)`), as of the last tick.
    pub fn is_eye_in_water(&self) -> bool {
        self.eye_in_water
    }

    pub fn is_in_lava(&self) -> bool {
        !self.first_tick && self.lava_height > 0.0
    }

    fn is_affected_by_fluids(&self) -> bool {
        !self.abilities.flying
    }

    /// `LocalPlayer.isCrouching` returns the field set at the start of `aiStep`, not the pose.
    pub fn is_crouching(&self) -> bool {
        self.crouching
    }

    /// Set from Update Attributes for `minecraft:generic.movement_speed`. Like vanilla, this
    /// replaces all modifiers, including the client's own sprinting one.
    pub fn set_movement_speed_attribute(&mut self, base: f64, modifiers: Vec<(u128, f64, u8)>) {
        self.speed_base = base;
        self.speed_modifiers = modifiers;
    }

    /// `AttributeInstance.calculateValue` for movement speed.
    fn movement_speed(&self) -> f64 {
        let mut d0 = self.speed_base;
        for m in self.speed_modifiers.iter().filter(|m| m.2 == 0) {
            d0 += m.1;
        }
        let mut d1 = d0;
        for m in self.speed_modifiers.iter().filter(|m| m.2 == 1) {
            d1 += d0 * m.1;
        }
        for m in self.speed_modifiers.iter().filter(|m| m.2 == 2) {
            d1 *= 1.0 + m.1;
        }
        d1.clamp(0.0, 1024.0)
    }

    fn set_sprinting(&mut self, sprinting: bool) {
        self.sprinting = sprinting;
        self.speed_modifiers.retain(|m| m.0 != SPRINT_MODIFIER);
        if sprinting {
            self.speed_modifiers
                .push((SPRINT_MODIFIER, 0.3f32 as f64, 2));
        }
    }

    fn flying_speed(&self) -> f32 {
        if self.abilities.flying {
            if self.sprinting {
                self.abilities.flying_speed * 2.0
            } else {
                self.abilities.flying_speed
            }
        } else if self.sprinting {
            0.025999999
        } else {
            0.02
        }
    }

    /// Apply Synchronize Player Position (`handleMovePlayer`): relative axes keep their velocity,
    /// absolute ones zero it. `relative` bits: x 1, y 2, z 4, yaw 8, pitch 16. Returns the
    /// position vanilla then reports back (Pos+Rot, on_ground false).
    pub fn apply_teleport(&mut self, p: Vec3, yaw: f32, pitch: f32, relative: u8) -> Outgoing {
        for a in 0..3 {
            if relative & (1 << a) != 0 {
                self.pos[a] += p[a];
                self.old_pos[a] += p[a];
            } else {
                self.vel[a] = 0.0;
                self.pos[a] = p[a];
                self.old_pos[a] = p[a];
            }
        }
        self.pitch = if relative & 16 != 0 {
            self.pitch + pitch
        } else {
            pitch
        };
        self.yaw = if relative & 8 != 0 {
            self.yaw + yaw
        } else {
            yaw
        };
        Outgoing::PositionRotation {
            pos: self.pos,
            yaw: self.yaw,
            pitch: self.pitch,
            on_ground: false,
        }
    }

    /// One client tick (20 per second). Returns the packets to send. Does nothing while the
    /// chunk the player stands in isn't loaded, like vanilla.
    pub fn tick(&mut self, input: &Input, level: &dyn Level) -> Vec<Outgoing> {
        let mut out = Vec::new();
        let bp = self.block_position();
        if level.block(bp[0], 0, bp[2]).is_none() {
            return out;
        }
        self.old_pos = self.pos;
        // Player.tick
        if self.spectator {
            self.on_ground = false;
        }
        // Entity.baseTick
        self.old_walk_dist = self.walk_dist;
        self.base_tick(level);
        // Player.aiStep
        self.old_bob = self.bob;
        self.local_ai_step(input, level, &mut out);
        let bob = if self.on_ground && !self.swimming {
            (horizontal_sqr(self.vel).sqrt() as f32).min(0.1)
        } else {
            0.0
        };
        self.bob += (bob - self.bob) * 0.4;
        let clamp = 2.9999999e7;
        self.pos[0] = self.pos[0].clamp(-clamp, clamp);
        self.pos[2] = self.pos[2].clamp(-clamp, clamp);
        self.update_pose(level);
        self.send_position(&mut out);
        out
    }

    fn base_tick(&mut self, level: &dyn Level) {
        // updateInWaterStateAndDoFluidPushing
        self.water_height = 0.0;
        self.lava_height = 0.0;
        self.update_in_water_state(level);
        let lava_scale = if self.ultra_warm {
            0.007
        } else {
            0.0023333333333333335
        };
        self.update_fluid(level, FluidKind::Lava, lava_scale);
        // updateFluidOnEyes
        self.was_eye_in_water = self.eye_in_water;
        let eye = self.pos[1] + self.eye_height() as f64 - 0.11111111f32 as f64;
        let p = [
            mth::floor(self.pos[0]),
            mth::floor(eye),
            mth::floor(self.pos[2]),
        ];
        self.eye_in_water = collision::fluid_at(level, p).is_some_and(|f| {
            f.kind == FluidKind::Water
                && (p[1] as f32 + collision::fluid_height(level, p, &f)) as f64 > eye
        });
        // updateSwimming
        if self.swimming {
            self.swimming = self.sprinting && self.is_in_water();
        } else {
            let feet_water = collision::fluid_at(level, self.block_position())
                .is_some_and(|f| f.kind == FluidKind::Water);
            self.swimming = self.sprinting && self.is_under_water() && feet_water;
        }
        if self.is_in_lava() {
            self.fall_distance *= 0.5;
        }
        self.first_tick = false;
    }

    /// `updateInWaterStateAndDoWaterCurrentPushing`.
    fn update_in_water_state(&mut self, level: &dyn Level) {
        if self.update_fluid(level, FluidKind::Water, 0.014) {
            self.fall_distance = 0.0;
            self.was_touching_water = true;
        } else {
            self.was_touching_water = false;
        }
    }

    /// `updateFluidHeightAndDoFluidPushing`.
    fn update_fluid(&mut self, level: &dyn Level, kind: FluidKind, scale: f64) -> bool {
        let b = self.bounding_box();
        // touchingUnloadedChunk
        let i = b.inflate(1.0);
        for cx in mth::floor(i.min[0]) >> 4..=mth::ceil(i.max[0]) >> 4 {
            for cz in mth::floor(i.min[2]) >> 4..=mth::ceil(i.max[2]) >> 4 {
                if level.block(cx << 4, 0, cz << 4).is_none() {
                    return false;
                }
            }
        }
        let b = b.deflate(0.001);
        let mut height = 0.0f64;
        let pushed = !self.abilities.flying;
        let mut touching = false;
        let mut flow = [0.0f64; 3];
        let mut count = 0;
        for x in mth::floor(b.min[0])..mth::ceil(b.max[0]) {
            for y in mth::floor(b.min[1])..mth::ceil(b.max[1]) {
                for z in mth::floor(b.min[2])..mth::ceil(b.max[2]) {
                    let p = [x, y, z];
                    let Some(f) = collision::fluid_at(level, p).filter(|f| f.kind == kind) else {
                        continue;
                    };
                    let top = (y as f32 + collision::fluid_height(level, p, &f)) as f64;
                    if top >= b.min[1] {
                        touching = true;
                        height = (top - b.min[1]).max(height);
                        if pushed {
                            let mut v = collision::fluid_flow(level, p, &f);
                            if height < 0.4 {
                                v = v.map(|c| c * height);
                            }
                            flow = add(flow, v);
                            count += 1;
                        }
                    }
                }
            }
        }
        if length_sqr(flow).sqrt() > 0.0 {
            if count > 0 {
                flow = flow.map(|c| c * (1.0 / count as f64));
            }
            flow = flow.map(|c| c * scale);
            if self.vel[0].abs() < 0.003
                && self.vel[2].abs() < 0.003
                && length_sqr(flow).sqrt() < 0.0045000000000000005
            {
                flow = collision::normalize(flow).map(|c| c * 0.0045000000000000005);
            }
            self.vel = add(self.vel, flow);
        }
        match kind {
            FluidKind::Water => self.water_height = height,
            FluidKind::Lava => self.lava_height = height,
        }
        touching
    }

    fn fluid_jump_threshold(&self) -> f64 {
        if (self.eye_height() as f64) < 0.4 {
            0.0
        } else {
            0.4
        }
    }

    fn can_enter_pose(&self, pose: Pose, level: &dyn Level) -> bool {
        collision::no_collision(level, &self.box_for(pose, self.pos).deflate(1.0e-7))
    }

    fn has_enough_impulse(&self) -> bool {
        if self.is_under_water() {
            self.input.has_forward_impulse()
        } else {
            self.input.forward as f64 >= 0.8
        }
    }

    fn has_enough_food(&self) -> bool {
        self.food as f32 > 6.0 || self.abilities.may_fly
    }

    fn can_start_sprinting(&self) -> bool {
        !self.sprinting && self.has_enough_impulse() && self.has_enough_food()
    }

    /// `LocalPlayer.aiStep`.
    fn local_ai_step(&mut self, input: &Input, level: &dyn Level, out: &mut Vec<Outgoing>) {
        if self.sprint_trigger_time > 0 {
            self.sprint_trigger_time -= 1;
        }
        let was_jumping = self.input.jump;
        let was_shift = self.input.shift;
        let had_impulse = self.has_enough_impulse();
        self.crouching = !self.abilities.flying
            && !self.swimming
            && self.can_enter_pose(Pose::Crouching, level)
            && (self.input.shift || !self.can_enter_pose(Pose::Standing, level));
        // KeyboardInput.tick
        let moving_slowly =
            self.is_crouching() || (self.pose == Pose::Swimming && !self.is_in_water());
        self.input = Input {
            forward: input.forward.clamp(-1.0, 1.0),
            left: input.left.clamp(-1.0, 1.0),
            ..*input
        };
        if moving_slowly {
            self.input.left *= 0.3;
            self.input.forward *= 0.3;
        }
        if !self.spectator {
            let w = self.pose.dimensions().0 as f64;
            let (x, z) = (self.pos[0], self.pos[2]);
            self.move_towards_closest_space(level, x - w * 0.35, z + w * 0.35);
            self.move_towards_closest_space(level, x - w * 0.35, z - w * 0.35);
            self.move_towards_closest_space(level, x + w * 0.35, z - w * 0.35);
            self.move_towards_closest_space(level, x + w * 0.35, z + w * 0.35);
        }
        if was_shift {
            self.sprint_trigger_time = 0;
        }
        let can_start = self.can_start_sprinting();
        if (self.on_ground || self.is_under_water()) && !was_shift && !had_impulse && can_start {
            if self.sprint_trigger_time <= 0 && !input.sprint {
                self.sprint_trigger_time = 7;
            } else {
                self.set_sprinting(true);
            }
        }
        if (!self.is_in_water() || self.is_under_water()) && can_start && input.sprint {
            self.set_sprinting(true);
        }
        if self.sprinting {
            let no_forward = !self.input.has_forward_impulse() || !self.has_enough_food();
            let stop = no_forward
                || (self.horizontal_collision && !self.minor_horizontal_collision)
                || (self.is_in_water() && !self.is_under_water());
            if self.swimming {
                if (!self.on_ground && !self.input.shift && no_forward) || !self.is_in_water() {
                    self.set_sprinting(false);
                }
            } else if stop {
                self.set_sprinting(false);
            }
        }
        if self.abilities.may_fly {
            if self.spectator {
                if !self.abilities.flying {
                    self.abilities.flying = true;
                    out.push(Outgoing::Abilities(2));
                }
            } else if !was_jumping && self.input.jump {
                if self.jump_trigger_time == 0 {
                    self.jump_trigger_time = 7;
                } else if !self.swimming {
                    self.abilities.flying = !self.abilities.flying;
                    out.push(Outgoing::Abilities(if self.abilities.flying {
                        2
                    } else {
                        0
                    }));
                    self.jump_trigger_time = 0;
                }
            }
        }
        if self.is_in_water() && self.input.shift && self.is_affected_by_fluids() {
            self.vel[1] += -0.04f32 as f64;
        }
        if self.abilities.flying {
            let j = self.input.jump as i32 - self.input.shift as i32;
            if j != 0 {
                self.vel[1] += (j as f32 * self.abilities.flying_speed * 3.0) as f64;
            }
        }
        // Player.aiStep
        if self.jump_trigger_time > 0 {
            self.jump_trigger_time -= 1;
        }
        self.living_ai_step(level);
        self.speed = self.movement_speed() as f32;
        // back in LocalPlayer.aiStep
        if self.on_ground && self.abilities.flying && !self.spectator {
            self.abilities.flying = false;
            out.push(Outgoing::Abilities(0));
        }
    }

    fn move_towards_closest_space(&mut self, level: &dyn Level, x: f64, z: f64) {
        let bp = [mth::floor(x), mth::floor(self.pos[1]), mth::floor(z)];
        if !self.suffocates_at(level, bp) {
            return;
        }
        let d0 = x - bp[0] as f64;
        let d1 = z - bp[2] as f64;
        let mut best: Option<([i32; 2], f64)> = None;
        // West, east, north, south.
        for (d, along) in [([-1, 0], d0), ([1, 0], d0), ([0, -1], d1), ([0, 1], d1)] {
            let positive = d[0] + d[1] > 0;
            let dist = if positive { 1.0 - along } else { along };
            if dist < best.map_or(f64::MAX, |b| b.1)
                && !self.suffocates_at(level, [bp[0] + d[0], bp[1], bp[2] + d[1]])
            {
                best = Some((d, dist));
            }
        }
        if let Some((d, _)) = best {
            if d[0] != 0 {
                self.vel[0] = 0.1 * d[0] as f64;
            } else {
                self.vel[2] = 0.1 * d[1] as f64;
            }
        }
    }

    fn suffocates_at(&self, level: &dyn Level, p: [i32; 3]) -> bool {
        let b = self.bounding_box();
        let area = Aabb::new(
            [p[0] as f64, b.min[1], p[2] as f64],
            [p[0] as f64 + 1.0, b.max[1], p[2] as f64 + 1.0],
        )
        .deflate(1.0e-7);
        collision::collides_with_suffocating(level, &area)
    }

    /// `LivingEntity.aiStep` (the part that matters for the local player).
    fn living_ai_step(&mut self, level: &dyn Level) {
        if self.no_jump_delay > 0 {
            self.no_jump_delay -= 1;
        }
        for v in &mut self.vel {
            if v.abs() < 0.003 {
                *v = 0.0;
            }
        }
        // LocalPlayer.serverAiStep
        self.xxa = self.input.left;
        self.zza = self.input.forward;
        self.jumping = self.input.jump;
        if self.jumping && self.is_affected_by_fluids() {
            let d3 = if self.is_in_lava() {
                self.lava_height
            } else {
                self.water_height
            };
            let in_water = self.is_in_water() && d3 > 0.0;
            let threshold = self.fluid_jump_threshold();
            if !in_water || (self.on_ground && d3 <= threshold) {
                if !self.is_in_lava() || (self.on_ground && d3 <= threshold) {
                    if (self.on_ground || (in_water && d3 <= threshold)) && self.no_jump_delay == 0
                    {
                        self.jump_from_ground(level);
                        self.no_jump_delay = 10;
                    }
                } else {
                    self.vel[1] += 0.04f32 as f64;
                }
            } else {
                self.vel[1] += 0.04f32 as f64;
            }
        } else {
            self.no_jump_delay = 0;
        }
        self.xxa *= 0.98;
        self.zza *= 0.98;
        self.player_travel([self.xxa as f64, 0.0, self.zza as f64], level);
    }

    fn block_jump_factor(&self, level: &dyn Level) -> f32 {
        let f = self.feet_state(level).block_physics().jump_factor;
        let f1 = Self::state(level, self.below_affecting_movement(level))
            .block_physics()
            .jump_factor;
        if f as f64 == 1.0 {
            f1
        } else {
            f
        }
    }

    fn jump_from_ground(&mut self, level: &dyn Level) {
        self.vel[1] = (0.42f32 * self.block_jump_factor(level)) as f64;
        if self.sprinting {
            let f = self.yaw * DEG_TO_RAD;
            self.vel[0] += (-mth::sin(f) * 0.2) as f64;
            self.vel[2] += (mth::cos(f) * 0.2) as f64;
        }
    }

    /// `Player.travel`.
    fn player_travel(&mut self, v: Vec3, level: &dyn Level) {
        if self.swimming {
            let look_y = (-mth::sin(self.pitch * DEG_TO_RAD)) as f64;
            let d4 = if look_y < -0.2 { 0.085 } else { 0.06 };
            let head = [
                mth::floor(self.pos[0]),
                mth::floor(self.pos[1] + 1.0 - 0.1),
                mth::floor(self.pos[2]),
            ];
            if look_y <= 0.0 || self.jumping || collision::fluid_at(level, head).is_some() {
                self.vel[1] += (look_y - self.vel[1]) * d4;
            }
        }
        if self.abilities.flying {
            let y = self.vel[1];
            self.living_travel(v, level);
            self.vel[1] = y * 0.6;
            self.fall_distance = 0.0;
        } else {
            self.living_travel(v, level);
        }
    }

    fn fluid_falling_adjusted(&self, gravity: f64, falling: bool, v: Vec3) -> Vec3 {
        if self.sprinting {
            return v;
        }
        let y = if falling && (v[1] - 0.005).abs() >= 0.003 && (v[1] - gravity / 16.0).abs() < 0.003
        {
            -0.003
        } else {
            v[1] - gravity / 16.0
        };
        [v[0], y, v[2]]
    }

    fn is_free(&self, level: &dyn Level, d: Vec3) -> bool {
        let b = self.bounding_box().moved(d);
        collision::no_collision(level, &b) && !collision::contains_any_liquid(level, &b)
    }

    /// `LivingEntity.travel` for the local player.
    fn living_travel(&mut self, v: Vec3, level: &dyn Level) {
        let gravity = 0.08;
        let falling = self.vel[1] <= 0.0;
        if self.is_in_water() && self.is_affected_by_fluids() {
            let y0 = self.pos[1];
            let slow = if self.sprinting { 0.9f32 } else { 0.8f32 };
            self.move_relative(0.02, v);
            self.do_move(level);
            let mut m = self.vel;
            if self.horizontal_collision && self.on_climbable(level) {
                m[1] = 0.2;
            }
            self.vel = [m[0] * slow as f64, m[1] * 0.8f32 as f64, m[2] * slow as f64];
            self.vel = self.fluid_falling_adjusted(gravity, falling, self.vel);
            let v32 = self.vel;
            if self.horizontal_collision
                && self.is_free(
                    level,
                    [v32[0], v32[1] + 0.6f32 as f64 - self.pos[1] + y0, v32[2]],
                )
            {
                self.vel[1] = 0.3f32 as f64;
            }
        } else if self.is_in_lava() && self.is_affected_by_fluids() {
            let y0 = self.pos[1];
            self.move_relative(0.02, v);
            self.do_move(level);
            if self.lava_height <= self.fluid_jump_threshold() {
                self.vel = [
                    self.vel[0] * 0.5,
                    self.vel[1] * 0.8f32 as f64,
                    self.vel[2] * 0.5,
                ];
                self.vel = self.fluid_falling_adjusted(gravity, falling, self.vel);
            } else {
                self.vel = self.vel.map(|c| c * 0.5);
            }
            self.vel[1] += -gravity / 4.0;
            let v34 = self.vel;
            if self.horizontal_collision
                && self.is_free(
                    level,
                    [v34[0], v34[1] + 0.6f32 as f64 - self.pos[1] + y0, v34[2]],
                )
            {
                self.vel[1] = 0.3f32 as f64;
            }
        } else {
            let below = self.below_affecting_movement(level);
            let friction = Self::state(level, below).block_physics().friction;
            let f3 = if self.on_ground {
                friction * 0.91
            } else {
                0.91
            };
            let m = self.handle_relative_friction(v, friction, level);
            let mut y = m[1];
            if level.block(below[0], below[1], below[2]).is_none() {
                y = if self.pos[1] > self.min_y as f64 {
                    -0.1
                } else {
                    0.0
                };
            } else {
                y -= gravity;
            }
            self.vel = [m[0] * f3 as f64, y * 0.98f32 as f64, m[2] * f3 as f64];
        }
    }

    fn handle_relative_friction(&mut self, v: Vec3, friction: f32, level: &dyn Level) -> Vec3 {
        let speed = if self.on_ground {
            self.speed * (0.21600002 / (friction * friction * friction))
        } else {
            self.flying_speed()
        };
        self.move_relative(speed, v);
        self.vel = self.handle_on_climbable(self.vel, level);
        self.do_move(level);
        let mut m = self.vel;
        if (self.horizontal_collision || self.jumping) && self.on_climbable(level) {
            m[1] = 0.2;
        }
        m
    }

    fn on_climbable(&self, level: &dyn Level) -> bool {
        if self.spectator {
            return false;
        }
        let bp = self.block_position();
        let s = Self::state(level, bp);
        if CLIMBABLE.contains(&s.name()) {
            return true;
        }
        // An open trapdoor above a ladder facing the same way.
        if s.name().ends_with("_trapdoor") && s.get("open") == Some("true") {
            let below = Self::state(level, [bp[0], bp[1] - 1, bp[2]]);
            return below.name() == "ladder" && below.get("facing") == s.get("facing");
        }
        false
    }

    fn handle_on_climbable(&mut self, v: Vec3, level: &dyn Level) -> Vec3 {
        if !self.on_climbable(level) {
            return v;
        }
        self.fall_distance = 0.0;
        let c = 0.15f32 as f64;
        let x = v[0].clamp(-c, c);
        let z = v[2].clamp(-c, c);
        let mut y = v[1].max(-c);
        if y < 0.0 && self.feet_state(level).name() != "scaffolding" && self.input.shift {
            y = 0.0;
        }
        [x, y, z]
    }

    /// `Entity.moveRelative` with `getInputVector`.
    fn move_relative(&mut self, amount: f32, v: Vec3) {
        let d0 = length_sqr(v);
        if d0 < 1.0e-7 {
            return;
        }
        let n = if d0 > 1.0 { collision::normalize(v) } else { v };
        let s = n.map(|c| c * amount as f64);
        let f = mth::sin(self.yaw * DEG_TO_RAD) as f64;
        let f1 = mth::cos(self.yaw * DEG_TO_RAD) as f64;
        self.vel = add(self.vel, [s[0] * f1 - s[2] * f, s[1], s[2] * f1 + s[0] * f]);
    }

    /// `Entity.getOnPos(yOffset)`.
    fn on_pos(&self, level: &dyn Level, y_offset: f32) -> [i32; 3] {
        match self.supporting {
            Some(bp) => {
                if y_offset <= 1.0e-5 {
                    return bp;
                }
                let n = Self::state(level, bp).name();
                let fence = n.ends_with("_fence");
                let wall = n.ends_with("_wall");
                let gate = n.ends_with("_fence_gate");
                if !((y_offset as f64 <= 0.5 && fence) || wall || gate) {
                    [bp[0], mth::floor(self.pos[1] - y_offset as f64), bp[2]]
                } else {
                    bp
                }
            }
            None => [
                mth::floor(self.pos[0]),
                mth::floor(self.pos[1] - y_offset as f64),
                mth::floor(self.pos[2]),
            ],
        }
    }

    fn below_affecting_movement(&self, level: &dyn Level) -> [i32; 3] {
        self.on_pos(level, 0.500001)
    }

    /// `Entity.move(MoverType.SELF, deltaMovement)`.
    fn do_move(&mut self, level: &dyn Level) {
        let mut v = self.vel;
        if self.spectator {
            self.pos = add(self.pos, v);
            return;
        }
        if length_sqr(self.stuck) > 1.0e-7 {
            v = [
                v[0] * self.stuck[0],
                v[1] * self.stuck[1],
                v[2] * self.stuck[2],
            ];
            self.stuck = [0.0; 3];
            self.vel = [0.0; 3];
        }
        v = self.maybe_back_off_from_edge(v, level);
        let c = self.collide(v, level);
        if length_sqr(c) > 1.0e-7 {
            self.pos = add(self.pos, c);
        }
        self.walk_dist += horizontal_sqr(c).sqrt() as f32 * 0.6;
        let fx = !mth::equal(v[0], c[0]);
        let fz = !mth::equal(v[2], c[2]);
        self.horizontal_collision = fx || fz;
        self.vertical_collision = v[1] != c[1];
        let below = self.vertical_collision && v[1] < 0.0;
        self.minor_horizontal_collision =
            self.horizontal_collision && self.is_horizontal_collision_minor(c);
        self.on_ground = below;
        self.check_supporting_block(below, c, level);
        let on_pos = self.on_pos(level, 0.2);
        let on_state = Self::state(level, on_pos);
        self.check_fall_damage(c[1], level);
        if self.horizontal_collision {
            if fx {
                self.vel[0] = 0.0;
            }
            if fz {
                self.vel[2] = 0.0;
            }
        }
        if v[1] != c[1] {
            self.update_entity_after_fall_on(on_state);
        }
        if self.on_ground && on_state.name() == "slime_block" {
            let d0 = self.vel[1].abs();
            if d0 < 0.1 && !self.input.shift {
                let d1 = 0.4 + d0 * 0.2;
                self.vel[0] *= d1;
                self.vel[2] *= d1;
            }
        }
        self.check_inside_blocks(level);
        let f2 = self.block_speed_factor(level) as f64;
        self.vel[0] *= f2;
        self.vel[2] *= f2;
    }

    fn is_horizontal_collision_minor(&self, c: Vec3) -> bool {
        let f = self.yaw * DEG_TO_RAD;
        let (s, co) = (mth::sin(f) as f64, mth::cos(f) as f64);
        let d2 = self.xxa as f64 * co - self.zza as f64 * s;
        let d3 = self.zza as f64 * co + self.xxa as f64 * s;
        let d4 = d2 * d2 + d3 * d3;
        let d5 = c[0] * c[0] + c[2] * c[2];
        if d4 < 1.0e-5f32 as f64 || d5 < 1.0e-5f32 as f64 {
            return false;
        }
        let d7 = ((d2 * c[0] + d3 * c[2]) / (d4 * d5).sqrt()).acos();
        d7 < 0.13962634f32 as f64
    }

    fn maybe_back_off_from_edge(&self, v: Vec3, level: &dyn Level) -> Vec3 {
        if self.abilities.flying || v[1] > 0.0 || !self.input.shift || !self.is_above_ground(level)
        {
            return v;
        }
        let step = -(0.6f32 as f64);
        let b = self.bounding_box();
        let free = |d: Vec3| collision::no_collision(level, &b.moved(d));
        let back = |d: &mut f64| {
            if *d < 0.05 && *d >= -0.05 {
                *d = 0.0;
            } else if *d > 0.0 {
                *d -= 0.05;
            } else {
                *d += 0.05;
            }
        };
        let (mut d0, mut d1) = (v[0], v[2]);
        while d0 != 0.0 && free([d0, step, 0.0]) {
            back(&mut d0);
        }
        while d1 != 0.0 && free([0.0, step, d1]) {
            back(&mut d1);
        }
        while d0 != 0.0 && d1 != 0.0 && free([d0, step, d1]) {
            back(&mut d0);
            back(&mut d1);
        }
        [d0, v[1], d1]
    }

    fn is_above_ground(&self, level: &dyn Level) -> bool {
        self.on_ground
            || (self.fall_distance < 0.6
                && !collision::no_collision(
                    level,
                    &self
                        .bounding_box()
                        .moved([0.0, (self.fall_distance - 0.6) as f64, 0.0]),
                ))
    }

    /// `Entity.collide`, with stepping up to 0.6 blocks.
    fn collide(&self, v: Vec3, level: &dyn Level) -> Vec3 {
        let b = self.bounding_box();
        let c = if length_sqr(v) == 0.0 {
            v
        } else {
            collision::collide_bounding_box(level, v, &b)
        };
        let (fx, fy, fz) = (v[0] != c[0], v[1] != c[1], v[2] != c[2]);
        let ground = self.on_ground || (fy && v[1] < 0.0);
        let step = 0.6f32 as f64;
        if ground && (fx || fz) {
            let mut up = collision::collide_bounding_box(level, [v[0], step, v[2]], &b);
            let lift = collision::collide_bounding_box(
                level,
                [0.0, step, 0.0],
                &b.expand_towards([v[0], 0.0, v[2]]),
            );
            if lift[1] < step {
                let across = add(
                    collision::collide_bounding_box(level, [v[0], 0.0, v[2]], &b.moved(lift)),
                    lift,
                );
                if horizontal_sqr(across) > horizontal_sqr(up) {
                    up = across;
                }
            }
            if horizontal_sqr(up) > horizontal_sqr(c) {
                return add(
                    up,
                    collision::collide_bounding_box(level, [0.0, -up[1] + v[1], 0.0], &b.moved(up)),
                );
            }
        }
        c
    }

    /// `Entity.checkSupportingBlock`.
    fn check_supporting_block(&mut self, on_ground: bool, movement: Vec3, level: &dyn Level) {
        if !on_ground {
            self.on_ground_no_blocks = false;
            self.supporting = None;
            return;
        }
        let b = self.bounding_box();
        let below = Aabb::new(
            [b.min[0], b.min[1] - 1.0e-6, b.min[2]],
            [b.max[0], b.min[1], b.max[2]],
        );
        let mut found = collision::find_supporting_block(level, self.pos, &below);
        if found.is_none() && !self.on_ground_no_blocks {
            found = collision::find_supporting_block(
                level,
                self.pos,
                &below.moved([-movement[0], 0.0, -movement[2]]),
            );
            self.supporting = found;
        } else {
            self.supporting = found;
        }
        self.on_ground_no_blocks = found.is_none();
    }

    /// `LivingEntity.checkFallDamage` + `Entity.checkFallDamage` (client side: no damage).
    fn check_fall_damage(&mut self, dy: f64, level: &dyn Level) {
        if !self.is_in_water() {
            self.update_in_water_state(level);
        }
        if self.on_ground {
            self.fall_distance = 0.0;
        } else if dy < 0.0 {
            self.fall_distance -= dy as f32;
        }
    }

    fn update_entity_after_fall_on(&mut self, on: BlockState) {
        let name = on.name();
        let bouncy = name == "slime_block" || name.ends_with("_bed");
        if bouncy && !self.input.shift {
            if self.vel[1] < 0.0 {
                let k = if name == "slime_block" {
                    1.0
                } else {
                    0.66f32 as f64
                };
                self.vel[1] = -self.vel[1] * k;
            }
        } else {
            self.vel[1] *= 0.0;
        }
    }

    /// `Entity.checkInsideBlocks`: cobwebs, berry bushes and powder snow slow the next move;
    /// honey makes you slide; bubble columns push.
    fn check_inside_blocks(&mut self, level: &dyn Level) {
        let b = self.bounding_box();
        let lo = [
            mth::floor(b.min[0] + 1.0e-7),
            mth::floor(b.min[1] + 1.0e-7),
            mth::floor(b.min[2] + 1.0e-7),
        ];
        let hi = [
            mth::floor(b.max[0] - 1.0e-7),
            mth::floor(b.max[1] - 1.0e-7),
            mth::floor(b.max[2] - 1.0e-7),
        ];
        for cx in lo[0] >> 4..=hi[0] >> 4 {
            for cz in lo[2] >> 4..=hi[2] >> 4 {
                if level.block(cx << 4, 0, cz << 4).is_none() {
                    return;
                }
            }
        }
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let s = Self::state(level, [x, y, z]);
                    match s.name() {
                        "cobweb" => self.stick([0.25, 0.05f32 as f64, 0.25]),
                        "sweet_berry_bush" => self.stick([0.8f32 as f64, 0.75, 0.8f32 as f64]),
                        "powder_snow" if self.feet_state(level).name() == "powder_snow" => {
                            self.stick([0.9f32 as f64, 1.5, 0.9f32 as f64])
                        }
                        "honey_block" => self.honey_slide([x, y, z]),
                        "bubble_column" => {
                            let drag = s.get("drag") == Some("true");
                            let above_air = Self::state(level, [x, y + 1, z])
                                .has_flag(mc_world::physics::flags::AIR);
                            let vy = self.vel[1];
                            self.vel[1] = match (above_air, drag) {
                                (true, true) => (-0.9f64).max(vy - 0.03),
                                (true, false) => 1.8f64.min(vy + 0.1),
                                (false, true) => (-0.3f64).max(vy - 0.03),
                                (false, false) => 0.7f64.min(vy + 0.06),
                            };
                            if !above_air {
                                self.fall_distance = 0.0;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn stick(&mut self, m: Vec3) {
        self.fall_distance = 0.0;
        self.stuck = m;
    }

    fn honey_slide(&mut self, p: [i32; 3]) {
        if self.on_ground || self.pos[1] > p[1] as f64 + 0.9375 - 1.0e-7 || self.vel[1] >= -0.08 {
            return;
        }
        let d0 = (p[0] as f64 + 0.5 - self.pos[0]).abs();
        let d1 = (p[2] as f64 + 0.5 - self.pos[2]).abs();
        let d2 = 0.4375 + (self.pose.dimensions().0 / 2.0) as f64;
        if d0 + 1.0e-7 > d2 || d1 + 1.0e-7 > d2 {
            if self.vel[1] < -0.13 {
                let k = -0.05 / self.vel[1];
                self.vel = [self.vel[0] * k, -0.05, self.vel[2] * k];
            } else {
                self.vel[1] = -0.05;
            }
            self.fall_distance = 0.0;
        }
    }

    fn block_speed_factor(&self, level: &dyn Level) -> f32 {
        let s = self.feet_state(level);
        let f = s.block_physics().speed_factor;
        if matches!(s.name(), "water" | "bubble_column") || f as f64 != 1.0 {
            f
        } else {
            Self::state(level, self.below_affecting_movement(level))
                .block_physics()
                .speed_factor
        }
    }

    /// `Player.updatePlayerPose`.
    fn update_pose(&mut self, level: &dyn Level) {
        if !self.can_enter_pose(Pose::Swimming, level) {
            return;
        }
        let want = if self.swimming {
            Pose::Swimming
        } else if self.input.shift && !self.abilities.flying {
            Pose::Crouching
        } else {
            Pose::Standing
        };
        self.pose = if !self.spectator && !self.can_enter_pose(want, level) {
            if self.can_enter_pose(Pose::Crouching, level) {
                Pose::Crouching
            } else {
                Pose::Swimming
            }
        } else {
            want
        };
    }

    /// `LocalPlayer.sendPosition` (with `sendIsSprintingIfNeeded`).
    fn send_position(&mut self, out: &mut Vec<Outgoing>) {
        if self.sprinting != self.was_sprinting {
            out.push(Outgoing::Command(if self.sprinting {
                START_SPRINTING
            } else {
                STOP_SPRINTING
            }));
            self.was_sprinting = self.sprinting;
        }
        let shift = self.input.shift;
        if shift != self.was_shift_down {
            out.push(Outgoing::Command(if shift {
                PRESS_SHIFT_KEY
            } else {
                RELEASE_SHIFT_KEY
            }));
            self.was_shift_down = shift;
        }
        let d = [
            self.pos[0] - self.last_sent[0],
            self.pos[1] - self.last_sent[1],
            self.pos[2] - self.last_sent[2],
        ];
        let dr = [
            (self.yaw - self.last_rot[0]) as f64,
            (self.pitch - self.last_rot[1]) as f64,
        ];
        self.position_reminder += 1;
        let moved = length_sqr(d) > 2.0e-4 * 2.0e-4 || self.position_reminder >= 20;
        let rotated = dr[0] != 0.0 || dr[1] != 0.0;
        let og = self.on_ground;
        if moved && rotated {
            out.push(Outgoing::PositionRotation {
                pos: self.pos,
                yaw: self.yaw,
                pitch: self.pitch,
                on_ground: og,
            });
        } else if moved {
            out.push(Outgoing::Position {
                pos: self.pos,
                on_ground: og,
            });
        } else if rotated {
            out.push(Outgoing::Rotation {
                yaw: self.yaw,
                pitch: self.pitch,
                on_ground: og,
            });
        } else if self.last_on_ground != og {
            out.push(Outgoing::OnGround(og));
        }
        if moved {
            self.last_sent = self.pos;
            self.position_reminder = 0;
        }
        if rotated {
            self.last_rot = [self.yaw, self.pitch];
        }
        self.last_on_ground = og;
    }

    /// Fluid state of the block at the feet (for the camera's underwater check).
    pub fn feet_fluid(&self, level: &dyn Level) -> Option<Fluid> {
        collision::fluid_at(level, self.block_position())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Stone below y = 64, plus listed blocks; every chunk loaded.
    struct Flat(HashMap<[i32; 3], BlockState>);

    impl Level for Flat {
        fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
            if let Some(s) = self.0.get(&[x, y, z]) {
                return Some(*s);
            }
            Some(if y < 64 {
                BlockState::from_name("stone", &[]).unwrap()
            } else {
                BlockState::AIR
            })
        }
    }

    fn st(name: &str, props: &[(&str, &str)]) -> BlockState {
        BlockState::from_name(name, props).unwrap()
    }

    fn settled(level: &dyn Level) -> Player {
        let mut p = Player::new([0.5, 64.0, 0.5], 0.0, 0.0);
        for _ in 0..5 {
            p.tick(&Input::default(), level);
        }
        assert!(p.on_ground);
        p
    }

    fn walk(p: &mut Player, level: &dyn Level, input: Input, ticks: usize) -> f64 {
        let mut last = 0.0;
        for _ in 0..ticks {
            let z = p.pos[2];
            p.tick(&input, level);
            last = p.pos[2] - z;
        }
        last
    }

    #[test]
    fn walking_and_sprinting_speeds_match_vanilla() {
        let w = Flat(HashMap::new());
        let mut p = settled(&w);
        let fwd = Input {
            forward: 1.0,
            ..Default::default()
        };
        // Yaw 0 faces south (+z). Vanilla walking: 4.317 m/s = 0.21585 blocks per tick.
        let v = walk(&mut p, &w, fwd, 60);
        assert!((v * 20.0 - 4.317).abs() < 0.002, "walk {}", v * 20.0);
        let sprint = Input {
            sprint: true,
            ..fwd
        };
        let v = walk(&mut p, &w, sprint, 60);
        assert!(p.sprinting);
        assert!((v * 20.0 - 5.612).abs() < 0.002, "sprint {}", v * 20.0);
        // Sneaking: 1.295 m/s. (Sneaking doesn't end a sprint in 1.20.4; it only blocks starting
        // one, so measure from a fresh player.)
        let mut p = settled(&w);
        let sneak = Input { shift: true, ..fwd };
        let v = walk(&mut p, &w, sneak, 60);
        assert!(!p.sprinting);
        assert!((v * 20.0 - 1.295).abs() < 0.002, "sneak {}", v * 20.0);
    }

    #[test]
    fn jump_peaks_at_1_2522() {
        let w = Flat(HashMap::new());
        let mut p = settled(&w);
        let mut top = 0.0f64;
        p.tick(
            &Input {
                jump: true,
                ..Default::default()
            },
            &w,
        );
        assert!((p.vel[1] - (0.42f32 as f64 - 0.08) * 0.98f32 as f64).abs() < 1e-9);
        for _ in 0..20 {
            p.tick(&Input::default(), &w);
            top = top.max(p.pos[1] - 64.0);
        }
        assert!((top - 1.2522).abs() < 1e-4, "{top}");
        assert!(p.on_ground);
    }

    #[test]
    fn falling_first_tick() {
        let w = Flat(HashMap::new());
        let mut p = Player::new([0.5, 70.0, 0.5], 0.0, 0.0);
        p.tick(&Input::default(), &w);
        assert!((p.vel[1] - -0.0784).abs() < 1e-6, "{}", p.vel[1]);
        assert!((p.fall_distance - 0.0) < 1e-6);
        for _ in 0..40 {
            p.tick(&Input::default(), &w);
        }
        assert_eq!(p.pos[1], 64.0);
        assert!(p.on_ground);
        assert_eq!(p.fall_distance, 0.0);
    }

    #[test]
    fn steps_onto_slabs_but_not_full_blocks() {
        let mut m = HashMap::new();
        for x in -2..3 {
            for z in 2..12 {
                m.insert([x, 64, z], st("oak_slab", &[("type", "bottom")]));
            }
            m.insert([x, 64, -2], st("stone", &[]));
            m.insert([x, 65, -2], st("stone", &[]));
        }
        let w = Flat(m);
        let mut p = settled(&w);
        walk(
            &mut p,
            &w,
            Input {
                forward: 1.0,
                ..Default::default()
            },
            30,
        );
        assert_eq!(p.pos[1], 64.5, "stepped up onto the slab");
        p.yaw = 180.0;
        walk(
            &mut p,
            &w,
            Input {
                forward: 1.0,
                ..Default::default()
            },
            60,
        );
        assert_eq!(p.pos[1], 64.0, "stopped by the two-high wall");
        assert!(
            (p.pos[2] - (-1.0 + (0.6f32 / 2.0) as f64)).abs() < 1e-9,
            "{}",
            p.pos[2]
        );
        assert!(p.horizontal_collision);
    }

    #[test]
    fn sneaking_stops_at_edges() {
        let mut m = HashMap::new();
        // A one-block-wide stone bridge at y 70 going south; nothing else up there.
        for z in 0..3 {
            m.insert([0, 70, z], st("stone", &[]));
        }
        let w = Flat(m);
        let mut p = Player::new([0.5, 71.0, 0.5], 90.0, 0.0);
        for _ in 0..5 {
            p.tick(&Input::default(), &w);
        }
        // Yaw 90 faces west (-x): sneak toward the edge.
        walk(
            &mut p,
            &w,
            Input {
                forward: 1.0,
                shift: true,
                ..Default::default()
            },
            60,
        );
        assert_eq!(p.pos[1], 71.0, "still on the bridge");
        assert!(
            p.pos[0] > -0.31 && p.pos[0] < 0.0,
            "hangs over the edge by up to the half width: {}",
            p.pos[0]
        );
    }

    #[test]
    fn sends_vanilla_movement_packets() {
        let w = Flat(HashMap::new());
        let mut p = Player::new([0.5, 64.0, 0.5], 0.0, 0.0);
        // Gravity applies after the move, so the player lands on the second tick; nothing
        // moved, so on_ground changing sends a status-only packet.
        assert_eq!(p.tick(&Input::default(), &w), vec![]);
        assert_eq!(
            p.tick(&Input::default(), &w),
            vec![Outgoing::OnGround(true)]
        );
        p.yaw = 10.0;
        assert_eq!(
            p.tick(&Input::default(), &w),
            vec![Outgoing::Rotation {
                yaw: 10.0,
                pitch: 0.0,
                on_ground: true
            }]
        );
        let out = p.tick(
            &Input {
                forward: 1.0,
                sprint: true,
                ..Default::default()
            },
            &w,
        );
        assert_eq!(out[0], Outgoing::Command(START_SPRINTING));
        assert!(matches!(out[1], Outgoing::Position { .. }));
        // Idle: a position anyway every 20 ticks.
        let mut sent = 0;
        let mut q = settled(&w);
        for _ in 0..40 {
            sent += q
                .tick(&Input::default(), &w)
                .iter()
                .filter(|o| matches!(o, Outgoing::Position { .. }))
                .count();
        }
        assert_eq!(sent, 2);
    }

    #[test]
    fn creative_double_jump_toggles_flight() {
        let w = Flat(HashMap::new());
        let mut p = settled(&w);
        p.abilities.may_fly = true;
        let jump = Input {
            jump: true,
            ..Default::default()
        };
        let mut out = p.tick(&jump, &w);
        out.extend(p.tick(&Input::default(), &w));
        out.extend(p.tick(&jump, &w));
        assert!(p.abilities.flying);
        assert!(out.contains(&Outgoing::Abilities(2)));
        for _ in 0..10 {
            p.tick(&jump, &w);
        }
        assert!(p.pos[1] > 66.0, "flies up while jump is held: {}", p.pos[1]);
    }

    #[test]
    fn teleport_keeps_relative_velocity_only() {
        let mut p = Player::new([0.0, 64.0, 0.0], 0.0, 0.0);
        p.vel = [0.1, 0.2, 0.3];
        let out = p.apply_teleport([5.0, 1.0, 0.0], 0.0, 0.0, 2);
        assert_eq!(p.pos, [5.0, 65.0, 0.0]);
        assert_eq!(p.vel, [0.0, 0.2, 0.0]);
        assert_eq!(
            out,
            Outgoing::PositionRotation {
                pos: [5.0, 65.0, 0.0],
                yaw: 0.0,
                pitch: 0.0,
                on_ground: false
            }
        );
    }
}
