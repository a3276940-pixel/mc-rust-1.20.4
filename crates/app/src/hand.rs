//! The first-person hand as vanilla's `ItemInHandRenderer` draws it: the held item (or the bare
//! arm) lowered and raised when it changes or after an attack (`mainHandHeight` following the
//! attack strength), the swing animation, and the slight lag behind the camera (`xBob`/`yBob`).

use mc_assets::Assets;
use mc_mesh::entity::{self, mul, rot_x, rot_y, rot_z, translate, EntityVertex, M4};
use mc_mesh::held::{self, HeldModel};
use mc_protocol::packets::play::Slot;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::rc::Rc;

/// `LivingEntity.getCurrentSwingDuration` without haste or mining fatigue.
const SWING_DURATION: i32 = 6;

#[derive(Default)]
pub struct Hand {
    /// `mainHandItem`: what is drawn, which lags behind the real slot while the hand is down.
    shown: Option<Slot>,
    height: f32,
    old_height: f32,
    swing_time: i32,
    swinging: bool,
    attack_anim: f32,
    old_attack_anim: f32,
    /// `Player.attackStrengthTicker` and `lastItemInMainHand`.
    attack_ticker: i32,
    last_item: Option<Slot>,
    x_bob: f32,
    y_bob: f32,
    old_x_bob: f32,
    old_y_bob: f32,
}

/// Item models for the hand and dropped items, by item id, built on first use.
#[derive(Default)]
pub struct ItemModels(RefCell<HashMap<i32, Option<Rc<HeldModel>>>>);

impl ItemModels {
    pub fn get(&self, assets: &Assets, item: i32) -> Option<Rc<HeldModel>> {
        self.0
            .borrow_mut()
            .entry(item)
            .or_insert_with(|| {
                mc_world::items::item_name(item)
                    .and_then(|name| held::held_model(assets, name))
                    .map(Rc::new)
            })
            .clone()
    }
}

/// Rows of the camera rotation's inverse (view space to camera-relative world space), from the
/// same basis `view::view_proj` builds.
pub(crate) fn camera_to_world(yaw: f32, pitch: f32) -> M4 {
    let (y, p) = (yaw.to_radians(), pitch.clamp(-89.9, 89.9).to_radians());
    let f = [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let z = [-f[0], -f[1], -f[2]];
    let x = {
        // cross(up, z), normalised.
        let c = [z[2], 0.0, -z[0]];
        let l = (c[0] * c[0] + c[2] * c[2]).sqrt().max(1e-6);
        [c[0] / l, 0.0, c[2] / l]
    };
    let yv = [
        z[1] * x[2] - z[2] * x[1],
        z[2] * x[0] - z[0] * x[2],
        z[0] * x[1] - z[1] * x[0],
    ];
    [
        [x[0], yv[0], z[0], 0.0],
        [x[1], yv[1], z[1], 0.0],
        [x[2], yv[2], z[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn deg(d: f32) -> f32 {
    d.to_radians()
}

impl Hand {
    pub fn reset(&mut self) {
        *self = Hand::default();
    }

    /// `Player.swing`: restart the swing unless it is in its first half.
    pub fn swing(&mut self) {
        if !self.swinging || self.swing_time >= SWING_DURATION / 2 || self.swing_time < 0 {
            self.swing_time = -1;
            self.swinging = true;
        }
    }

    /// `Player.resetAttackStrengthTicker` (attacks and swings at nothing).
    pub fn reset_attack_strength(&mut self) {
        self.attack_ticker = 0;
    }

    /// One client tick. `attack_speed` is the player's `generic.attack_speed` attribute.
    pub fn tick(&mut self, held: Option<&Slot>, yaw: f32, pitch: f32, attack_speed: f64) {
        // LivingEntity.updateSwingTime.
        self.old_attack_anim = self.attack_anim;
        if self.swinging {
            self.swing_time += 1;
            if self.swing_time >= SWING_DURATION {
                self.swing_time = 0;
                self.swinging = false;
            }
        } else {
            self.swing_time = 0;
        }
        self.attack_anim = self.swing_time as f32 / SWING_DURATION as f32;
        // Player.tick: a different item restarts the attack cooldown.
        self.attack_ticker += 1;
        if self.last_item.as_ref() != held {
            if self.last_item.as_ref().map(|s| s.item) != held.map(|s| s.item) {
                self.attack_ticker = 0;
            }
            self.last_item = held.cloned();
        }
        // LocalPlayer.aiStep: the hand trails the view.
        self.old_x_bob = self.x_bob;
        self.old_y_bob = self.y_bob;
        self.x_bob += (pitch - self.x_bob) * 0.5;
        self.y_bob += (yaw - self.y_bob) * 0.5;
        // ItemInHandRenderer.tick.
        self.old_height = self.height;
        let delay = (1.0 / attack_speed.max(1e-6) * 20.0) as f32;
        let strength = ((self.attack_ticker as f32 + 1.0) / delay).clamp(0.0, 1.0);
        let target = if self.shown.as_ref() == held {
            strength * strength * strength
        } else {
            0.0
        };
        self.height += (target - self.height).clamp(-0.4, 0.4);
        if self.height < 0.1 {
            self.shown = held.cloned();
        }
    }

    /// `LivingEntity.getAttackAnim`.
    fn attack_anim(&self, partial: f32) -> f32 {
        let mut f = self.attack_anim - self.old_attack_anim;
        if f < 0.0 {
            f += 1.0;
        }
        self.old_attack_anim + f * partial
    }

    /// The main hand's triangles (`renderHandsWithItems`), in camera-relative world orientation,
    /// through `out(texture, translucent, vertices)`. `skin` is the player's skin texture and
    /// model ("player" or "player_slim").
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        models: &ItemModels,
        assets: &Assets,
        skin: (&str, &str),
        light: [f32; 3],
        yaw: f32,
        pitch: f32,
        partial: f32,
        out: &mut dyn FnMut(&str, bool, &[EntityVertex]),
    ) {
        let swing = self.attack_anim(partial);
        let x_bob = self.old_x_bob + (self.x_bob - self.old_x_bob) * partial;
        let y_bob = self.old_y_bob + (self.y_bob - self.old_y_bob) * partial;
        let mut m = camera_to_world(yaw, pitch);
        m = mul(&m, &rot_x(deg((pitch - x_bob) * 0.1)));
        m = mul(&m, &rot_y(deg((yaw - y_bob) * 0.1)));
        let equip = 1.0 - (self.old_height + (self.height - self.old_height) * partial);
        let model = self.shown.as_ref().and_then(|s| models.get(assets, s.item));
        let Some(model) = model else {
            if self.shown.is_none() {
                player_arm(&m, equip, swing, skin, light, out);
            }
            return;
        };
        // renderArmWithItem, right hand, neither using nor spinning.
        let s = swing.sqrt();
        m = mul(
            &m,
            &translate(
                -0.4 * (s * PI).sin(),
                0.2 * (s * 2.0 * PI).sin(),
                -0.2 * (swing * PI).sin(),
            ),
        );
        // applyItemArmTransform.
        m = mul(&m, &translate(0.56, -0.52 + equip * -0.6, -0.72));
        // applyItemArmAttackTransform.
        let f = (swing * swing * PI).sin();
        m = mul(&m, &rot_y(deg(45.0 + f * -20.0)));
        let f1 = (s * PI).sin();
        m = mul(&m, &rot_z(deg(f1 * -20.0)));
        m = mul(&m, &rot_x(deg(f1 * -80.0)));
        m = mul(&m, &rot_y(deg(-45.0)));
        held::emit_held(&model, &m, light, out);
    }
}

/// `ItemInHandRenderer.renderPlayerArm` for the right arm.
fn player_arm(
    m: &M4,
    equip: f32,
    swing: f32,
    skin: (&str, &str),
    light: [f32; 3],
    out: &mut dyn FnMut(&str, bool, &[EntityVertex]),
) {
    let s = swing.sqrt();
    let mut m = mul(
        m,
        &translate(
            -0.3 * (s * PI).sin() + 0.64000005,
            0.4 * (s * 2.0 * PI).sin() - 0.6 + equip * -0.6,
            -0.4 * (swing * PI).sin() - 0.71999997,
        ),
    );
    m = mul(&m, &rot_y(deg(45.0)));
    let f5 = (swing * swing * PI).sin();
    let f6 = (s * PI).sin();
    m = mul(&m, &rot_y(deg(f6 * 70.0)));
    m = mul(&m, &rot_z(deg(f5 * -20.0)));
    m = mul(&m, &translate(-1.0, 3.6, 3.5));
    m = mul(&m, &rot_z(deg(120.0)));
    m = mul(&m, &rot_x(deg(200.0)));
    m = mul(&m, &rot_y(deg(-135.0)));
    m = mul(&m, &translate(5.6, 0.0, 0.0));
    entity::emit_arm(
        skin.1 == "player_slim",
        true,
        &m,
        light,
        &mut |translucent, v| out(skin.0, translucent, v),
    );
}

/// `AttributeInstance.calculateValue` for (amount, operation) modifiers.
pub fn attribute_value(base: f64, modifiers: &[(f64, u8)]) -> f64 {
    let mut d = base;
    for (a, _) in modifiers.iter().filter(|m| m.1 == 0) {
        d += a;
    }
    let mut v = d;
    for (a, _) in modifiers.iter().filter(|m| m.1 == 1) {
        v += d * a;
    }
    for (a, _) in modifiers.iter().filter(|m| m.1 == 2) {
        v *= 1.0 + a;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_basis_looks_along_yaw() {
        // Yaw 0 looks south (+z): view-space forward (-z) maps to world +z.
        let m = camera_to_world(0.0, 0.0);
        let fwd = mc_mesh::entity::apply(&m, [0.0, 0.0, -1.0], 0.0);
        assert!((fwd[2] - 1.0).abs() < 1e-5, "{fwd:?}");
        // View-space right is world west (-x) when facing south.
        let right = mc_mesh::entity::apply(&m, [1.0, 0.0, 0.0], 0.0);
        assert!((right[0] + 1.0).abs() < 1e-5, "{right:?}");
    }

    #[test]
    fn sword_attack_speed_and_requip() {
        // A sword: base 4, -2.4 from the item = 1.6 attacks per second (12.5 tick delay).
        assert!((attribute_value(4.0, &[(-2.4, 0)]) - 1.6).abs() < 1e-9);
        let mut h = Hand::default();
        let sword = Slot {
            item: 1,
            count: 1,
            nbt: None,
        };
        // The new item comes up within a few ticks once the hand is down.
        for _ in 0..40 {
            h.tick(Some(&sword), 0.0, 0.0, 1.6);
        }
        assert_eq!(h.shown.as_ref(), Some(&sword));
        assert!((h.height - 1.0).abs() < 1e-6);
        // After a swing at nothing the hand dips and recovers with the cooldown.
        h.reset_attack_strength();
        h.tick(Some(&sword), 0.0, 0.0, 1.6);
        h.tick(Some(&sword), 0.0, 0.0, 1.6);
        assert!(h.height < 0.3, "{}", h.height);
    }
}
