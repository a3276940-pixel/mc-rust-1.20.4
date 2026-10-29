//! Breaking and placing, as vanilla's client does it (`Minecraft.startAttack`, `continueAttack`,
//! `startUseItem` and `MultiPlayerGameMode`): instant breaking with a 5-tick delay in creative,
//! dig progress per tick in survival, block-change prediction with sequence numbers.
//!
//! Until the inventory arrives (step 5) the player is treated as empty-handed: dig speed is the
//! bare-hand speed (never faster than what the server allows), and right-click always sends
//! Use Item On and lets the server decide what happens.

use mc_physics::clip::{BlockHit, Face};
use mc_physics::Player;
use mc_world::physics::FluidKind;
use mc_world::{BlockState, World};

/// What the interaction wants sent, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// Player Action (status 0 start, 1 abort, 2 finish digging).
    Dig {
        status: i32,
        pos: [i32; 3],
        face: Face,
        sequence: i32,
    },
    UseItemOn {
        pos: [i32; 3],
        face: Face,
        cursor: [f32; 3],
        inside: bool,
        sequence: i32,
    },
    Swing,
    /// `Player.resetAttackStrengthTicker`: an attack at nothing.
    ResetAttackStrength,
}

#[derive(Debug, Default)]
pub struct Interaction {
    /// The block under the crosshair (picked each tick and each frame).
    pub target: Option<BlockHit>,
    destroying: Option<[i32; 3]>,
    progress: f32,
    destroy_delay: i32,
    miss_time: i32,
    right_click_delay: i32,
    sequence: i32,
    /// Touch: keep digging the tapped block, standing in for a held attack button.
    auto_dig: Option<[i32; 3]>,
}

/// Held-button and click state for one tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct Buttons {
    pub attack_clicks: u32,
    pub use_clicks: u32,
    pub attack_held: bool,
    pub use_held: bool,
    /// The attack came from a touch tap: keep digging that block until it breaks.
    pub tap: bool,
}

const CREATIVE: u8 = 1;
const ADVENTURE: u8 = 2;
const SPECTATOR: u8 = 3;

/// `MultiPlayerGameMode.getPickRange`.
pub fn reach(game_mode: u8) -> f64 {
    if game_mode == CREATIVE {
        5.0
    } else {
        4.5
    }
}

impl Interaction {
    /// Dig progress (0..1) of the block being broken, for the crack overlay.
    pub fn progress(&self) -> Option<([i32; 3], f32)> {
        self.destroying.map(|p| (p, self.progress))
    }

    /// One client tick of `Minecraft.handleKeybinds` for attacking and using.
    pub fn tick(
        &mut self,
        b: Buttons,
        game_mode: u8,
        player: &Player,
        world: &mut World,
    ) -> Vec<Request> {
        let mut out = Vec::new();
        if self.right_click_delay > 0 {
            self.right_click_delay -= 1;
        }
        if self.miss_time > 0 {
            self.miss_time -= 1;
        }
        let eye = [
            player.pos[0],
            player.pos[1] + player.eye_height() as f64,
            player.pos[2],
        ];
        self.target =
            mc_physics::clip::pick(world, eye, player.pitch, player.yaw, reach(game_mode));
        if self.auto_dig.is_some() && self.target.map(|t| t.pos) != self.auto_dig {
            self.auto_dig = None;
        }
        let mut broke = false;
        for _ in 0..b.attack_clicks {
            broke |= self.start_attack(game_mode, player, world, &mut out);
            if b.tap {
                self.auto_dig = self
                    .target
                    .map(|t| t.pos)
                    .filter(|p| !world.block(p[0], p[1], p[2]).is_air());
            }
        }
        for _ in 0..b.use_clicks {
            self.start_use(game_mode, &mut out);
        }
        if b.use_held && self.right_click_delay == 0 {
            self.start_use(game_mode, &mut out);
        }
        let held = b.attack_held || self.auto_dig.is_some();
        self.continue_attack(!broke && held, game_mode, player, world, &mut out);
        out
    }

    fn next_sequence(&mut self) -> i32 {
        self.sequence += 1;
        self.sequence
    }

    fn start_attack(
        &mut self,
        game_mode: u8,
        player: &Player,
        world: &mut World,
        out: &mut Vec<Request>,
    ) -> bool {
        if self.miss_time > 0 || game_mode == SPECTATOR {
            return false;
        }
        let mut broke = false;
        match self.target {
            Some(hit) if !world.block(hit.pos[0], hit.pos[1], hit.pos[2]).is_air() => {
                self.start_destroy(hit.pos, hit.face, game_mode, player, world, out);
                broke = world.block(hit.pos[0], hit.pos[1], hit.pos[2]).is_air();
            }
            _ => {
                if game_mode != CREATIVE {
                    self.miss_time = 10;
                }
                out.push(Request::ResetAttackStrength);
            }
        }
        out.push(Request::Swing);
        broke
    }

    fn start_destroy(
        &mut self,
        pos: [i32; 3],
        face: Face,
        game_mode: u8,
        player: &Player,
        world: &mut World,
        out: &mut Vec<Request>,
    ) {
        if game_mode == ADVENTURE || game_mode == SPECTATOR {
            return;
        }
        if game_mode == CREATIVE {
            let sequence = self.next_sequence();
            predict_destroy(world, pos);
            out.push(Request::Dig {
                status: 0,
                pos,
                face,
                sequence,
            });
            self.destroy_delay = 5;
        } else if self.destroying != Some(pos) {
            if let Some(old) = self.destroying {
                out.push(Request::Dig {
                    status: 1,
                    pos: old,
                    face,
                    sequence: 0,
                });
            }
            let sequence = self.next_sequence();
            let state = world.block(pos[0], pos[1], pos[2]);
            if !state.is_air() && dig_speed(state, player) >= 1.0 {
                predict_destroy(world, pos);
            } else {
                self.destroying = Some(pos);
                self.progress = 0.0;
            }
            out.push(Request::Dig {
                status: 0,
                pos,
                face,
                sequence,
            });
        }
    }

    /// `MultiPlayerGameMode.continueDestroyBlock`; true when the arm should swing.
    fn continue_destroy(
        &mut self,
        pos: [i32; 3],
        face: Face,
        game_mode: u8,
        player: &Player,
        world: &mut World,
        out: &mut Vec<Request>,
    ) -> bool {
        if self.destroy_delay > 0 {
            self.destroy_delay -= 1;
            return true;
        }
        if game_mode == CREATIVE {
            self.destroy_delay = 5;
            let sequence = self.next_sequence();
            predict_destroy(world, pos);
            out.push(Request::Dig {
                status: 0,
                pos,
                face,
                sequence,
            });
            return true;
        }
        if self.destroying == Some(pos) {
            let state = world.block(pos[0], pos[1], pos[2]);
            if state.is_air() {
                self.destroying = None;
                return false;
            }
            self.progress += dig_speed(state, player);
            if self.progress >= 1.0 {
                self.destroying = None;
                let sequence = self.next_sequence();
                predict_destroy(world, pos);
                out.push(Request::Dig {
                    status: 2,
                    pos,
                    face,
                    sequence,
                });
                self.progress = 0.0;
                self.destroy_delay = 5;
            }
            return true;
        }
        self.start_destroy(pos, face, game_mode, player, world, out);
        true
    }

    fn continue_attack(
        &mut self,
        held: bool,
        game_mode: u8,
        player: &Player,
        world: &mut World,
        out: &mut Vec<Request>,
    ) {
        if !held {
            self.miss_time = 0;
        }
        if self.miss_time > 0 {
            return;
        }
        match self.target {
            Some(hit)
                if held
                    && game_mode != SPECTATOR
                    && !world.block(hit.pos[0], hit.pos[1], hit.pos[2]).is_air() =>
            {
                if self.continue_destroy(hit.pos, hit.face, game_mode, player, world, out) {
                    out.push(Request::Swing);
                }
                if world.block(hit.pos[0], hit.pos[1], hit.pos[2]).is_air() {
                    self.auto_dig = None;
                }
            }
            _ => {
                // stopDestroyBlock
                if let Some(pos) = self.destroying.take() {
                    out.push(Request::Dig {
                        status: 1,
                        pos,
                        face: Face::Down,
                        sequence: 0,
                    });
                    self.progress = 0.0;
                }
            }
        }
    }

    fn start_use(&mut self, game_mode: u8, out: &mut Vec<Request>) {
        if self.destroying.is_some() || game_mode == SPECTATOR {
            return;
        }
        self.right_click_delay = 4;
        if let Some(hit) = self.target {
            let cursor: [f32; 3] =
                std::array::from_fn(|a| (hit.location[a] - hit.pos[a] as f64) as f32);
            let sequence = self.next_sequence();
            out.push(Request::UseItemOn {
                pos: hit.pos,
                face: hit.face,
                cursor,
                inside: hit.inside,
                sequence,
            });
            out.push(Request::Swing);
        }
    }

    /// Forget digging state (respawn, dimension change).
    pub fn reset(&mut self) {
        *self = Interaction {
            sequence: self.sequence,
            ..Default::default()
        };
    }
}

/// `BlockState.getDestroyProgress` for an empty hand: per-tick progress (1 = broken).
pub fn dig_speed(state: BlockState, player: &Player) -> f32 {
    let hardness = state.block_physics().destroy_time;
    if hardness == -1.0 {
        return 0.0;
    }
    let mut speed = 1.0f32;
    if player.is_eye_in_water() {
        speed /= 5.0;
    }
    if !player.on_ground {
        speed /= 5.0;
    }
    let divisor = if state.has_flag(mc_world::physics::flags::REQUIRES_TOOL) {
        100.0
    } else {
        30.0
    };
    speed / hardness / divisor
}

/// `MultiPlayerGameMode.destroyBlock` on the client: the block becomes its fluid or air.
fn predict_destroy(world: &mut World, pos: [i32; 3]) {
    let state = world.block(pos[0], pos[1], pos[2]);
    let replacement = match state.fluid() {
        Some(f) => {
            let name = if f.kind == FluidKind::Water {
                "water"
            } else {
                "lava"
            };
            let level = if f.source {
                0
            } else {
                8 - f.amount as i32 + if f.falling { 8 } else { 0 }
            };
            BlockState::from_name(name, &[("level", &level.to_string())]).unwrap_or(BlockState::AIR)
        }
        None => BlockState::AIR,
    };
    world.set_block(pos[0], pos[1], pos[2], replacement);
}
