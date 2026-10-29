//! Boats and minecarts, posed like vanilla's `BoatRenderer` and `MinecartRenderer`.

use crate::entity::{
    emit_part, layer, mul, rot_y, rot_z, scale, translate, EntityVertex, PartPose,
};
use std::f32::consts::PI;

/// `Boat.Type` by its entity data id.
const BOAT_TYPES: [&str; 9] = [
    "oak", "spruce", "birch", "jungle", "acacia", "cherry", "dark_oak", "mangrove", "bamboo",
];

/// `Mth.clampedLerp`.
fn clamped_lerp(a: f32, b: f32, t: f32) -> f32 {
    if t < 0.0 {
        a
    } else if t > 1.0 {
        b
    } else {
        a + (b - a) * t
    }
}

/// `BoatRenderer` for `boat` or `chest_boat` of a type id, at rest (paddles still, no hurt
/// wobble). `rel` is the entity's position relative to the camera; triangles go to
/// `out(texture, vertices)`.
pub fn boat(
    kind: &str,
    variant: i32,
    yaw: f32,
    rel: [f32; 3],
    light: [f32; 3],
    out: &mut dyn FnMut(&str, &[EntityVertex]),
) {
    let ty = BOAT_TYPES.get(variant as usize).copied().unwrap_or("oak");
    let Some(l) = layer(&format!("minecraft:{kind}/{ty}#main")) else {
        return;
    };
    let mut m = translate(rel[0], rel[1] + 0.375, rel[2]);
    m = mul(&m, &rot_y((180.0 - yaw).to_radians()));
    m = mul(&m, &scale(-1.0, -1.0, 1.0));
    m = mul(&m, &rot_y(PI / 2.0));
    // BoatModel.animatePaddle with no rowing time (f = 0).
    let paddle = |side: i32| {
        let x = clamped_lerp(-PI / 3.0, -0.2617994, (0.0f32.sin() + 1.0) / 2.0);
        let mut y = clamped_lerp(-PI / 4.0, PI / 4.0, (1.0f32.sin() + 1.0) / 2.0);
        if side == 1 {
            y = PI - y;
        }
        [x, y, 0.0]
    };
    let mut verts = Vec::new();
    emit_part(
        &l.root,
        &m,
        light,
        &mut |name| match name {
            // Drawn only into depth, to keep water out of the hull.
            "water_patch" => PartPose {
                hidden: true,
                ..Default::default()
            },
            "left_paddle" => PartPose {
                rot: Some(paddle(0)),
                ..Default::default()
            },
            "right_paddle" => PartPose {
                rot: Some(paddle(1)),
                ..Default::default()
            },
            _ => PartPose::default(),
        },
        &mut verts,
    );
    out(&format!("entity/{kind}/{ty}"), &verts);
}

/// `MinecartRenderer` for the cart itself (its contents aren't drawn), with the per-entity
/// jitter that keeps carts on the same rail from z-fighting.
pub fn minecart(
    id: i32,
    yaw: f32,
    pitch: f32,
    rel: [f32; 3],
    light: [f32; 3],
    out: &mut dyn FnMut(&str, &[EntityVertex]),
) {
    let Some(l) = layer("minecraft:minecart#main") else {
        return;
    };
    let mut i = (id as i64).wrapping_mul(493286711);
    i = i
        .wrapping_mul(i)
        .wrapping_mul(4392167121)
        .wrapping_add(i.wrapping_mul(98761));
    let jitter = |shift: u32| ((((i >> shift) & 7) as f32 + 0.5) / 8.0 - 0.5) * 0.004;
    let mut m = translate(
        rel[0] + jitter(16),
        rel[1] + jitter(20) + 0.375,
        rel[2] + jitter(24),
    );
    m = mul(&m, &rot_y((180.0 - yaw).to_radians()));
    m = mul(&m, &rot_z((-pitch).to_radians()));
    m = mul(&m, &scale(-1.0, -1.0, 1.0));
    let mut verts = Vec::new();
    emit_part(&l.root, &m, light, &mut |_| PartPose::default(), &mut verts);
    out("entity/minecart", &verts);
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn boats_and_minecarts_sit_on_their_position() {
        let mut got = Vec::new();
        boat("boat", 0, 0.0, [0.0; 3], [1.0; 3], &mut |t, v| {
            got.push((t.to_owned(), v.to_vec()))
        });
        assert_eq!(got[0].0, "entity/boat/oak");
        let (lo, hi) = bounds(&got[0].1);
        // Facing south (yaw 0) the 2-block hull runs along z; the paddles stick out along x.
        assert!(lo[1] > -0.3 && hi[1] < 1.0, "{lo:?} {hi:?}");
        assert!((hi[2] - lo[2] - 2.0).abs() < 0.05, "{lo:?} {hi:?}");
        assert!(hi[0] - lo[0] > 2.0, "paddles: {lo:?} {hi:?}");
        got.clear();
        minecart(7, 0.0, 0.0, [0.0; 3], [1.0; 3], &mut |t, v| {
            got.push((t.to_owned(), v.to_vec()))
        });
        assert_eq!(got[0].0, "entity/minecart");
        let (lo, hi) = bounds(&got[0].1);
        assert!(lo[1] > -0.1 && hi[1] < 0.9, "{lo:?} {hi:?}");
    }
}
