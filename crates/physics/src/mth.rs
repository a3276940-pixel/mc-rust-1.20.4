//! `net.minecraft.util.Mth` functions whose exact results movement depends on.

use std::sync::OnceLock;

fn sin_table() -> &'static [f32] {
    static T: OnceLock<Vec<f32>> = OnceLock::new();
    T.get_or_init(|| {
        (0..65536)
            .map(|i| (i as f64 * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32)
            .collect()
    })
}

/// Table-based sine (`Mth.sin`), not `f32::sin`: vanilla movement uses the 65,536-entry table.
pub fn sin(v: f32) -> f32 {
    sin_table()[((v * 10430.378) as i32 & 65535) as usize]
}

pub fn cos(v: f32) -> f32 {
    sin_table()[((v * 10430.378 + 16384.0) as i32 & 65535) as usize]
}

/// Degrees to radians as vanilla writes it: `(float)Math.PI / 180F`.
pub const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;

pub fn floor(v: f64) -> i32 {
    let i = v as i32;
    if v < i as f64 {
        i - 1
    } else {
        i
    }
}

pub fn ceil(v: f64) -> i32 {
    let i = v as i32;
    if v > i as f64 {
        i + 1
    } else {
        i
    }
}

/// `Mth.equal(double, double)`: within 1.0E-5F.
pub fn equal(a: f64, b: f64) -> bool {
    (b - a).abs() < 1.0e-5f32 as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_sine_matches_vanilla_quirks() {
        assert_eq!(sin(0.0), 0.0);
        assert_eq!(cos(0.0), 1.0);
        // The index truncates toward zero (-0.52 -> 0) and wraps negative ones (-1 -> 65535).
        assert_eq!(sin(-0.00005), 0.0);
        assert_eq!(sin(-0.0001), sin_table()[65535]);
        assert!((sin(90.0 * DEG_TO_RAD) - 1.0).abs() < 1e-6);
        assert!((cos(180.0 * DEG_TO_RAD) + 1.0).abs() < 1e-6);
        assert_eq!(floor(-0.5), -1);
        assert_eq!(floor(2.0), 2);
        assert_eq!(ceil(-0.5), 0);
        assert_eq!(ceil(2.1), 3);
    }
}
