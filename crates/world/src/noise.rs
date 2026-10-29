//! The noise vanilla's client uses for biome colours and weather: `SimplexNoise` and
//! `PerlinSimplexNoise` seeded through `LegacyRandomSource`, and the biome rules built on them
//! (`Biome.getTemperature`, the swamp's grass colour).

use std::sync::OnceLock;

/// `LegacyRandomSource`: Java's 48-bit linear congruential generator.
#[derive(Clone, Debug)]
pub struct JavaRandom {
    seed: i64,
    next_gaussian: Option<f64>,
}

impl JavaRandom {
    pub fn new(seed: i64) -> JavaRandom {
        JavaRandom {
            seed: (seed ^ 0x5DEECE66D) & ((1 << 48) - 1),
            next_gaussian: None,
        }
    }

    pub fn next(&mut self, bits: u32) -> i32 {
        self.seed = self.seed.wrapping_mul(0x5DEECE66D).wrapping_add(11) & ((1 << 48) - 1);
        (self.seed >> (48 - bits)) as i32
    }

    pub fn next_int(&mut self, bound: i32) -> i32 {
        if bound & (bound - 1) == 0 {
            return ((bound as i64 * self.next(31) as i64) >> 31) as i32;
        }
        loop {
            let i = self.next(31);
            let j = i % bound;
            if i.wrapping_sub(j).wrapping_add(bound - 1) >= 0 {
                return j;
            }
        }
    }

    pub fn next_long(&mut self) -> i64 {
        let hi = self.next(32) as i64;
        let lo = self.next(32) as i64;
        (hi << 32).wrapping_add(lo)
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 * 5.9604645E-8
    }

    pub fn next_double(&mut self) -> f64 {
        let l = ((self.next(26) as i64) << 27) + self.next(27) as i64;
        l as f64 * 1.110223E-16f32 as f64
    }

    /// `MarsagliaPolarGaussian`.
    pub fn next_gaussian(&mut self) -> f64 {
        if let Some(g) = self.next_gaussian.take() {
            return g;
        }
        loop {
            let d = 2.0 * self.next_double() - 1.0;
            let e = 2.0 * self.next_double() - 1.0;
            let f = d * d + e * e;
            if f < 1.0 && f != 0.0 {
                let g = (-2.0 * f.ln() / f).sqrt();
                self.next_gaussian = Some(e * g);
                return d * g;
            }
        }
    }
}

const GRADIENT: [[i32; 3]; 16] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
    [1, 1, 0],
    [0, -1, 1],
    [-1, 1, 0],
    [0, -1, -1],
];

/// `SimplexNoise` (only the 2D part the client uses).
pub struct SimplexNoise {
    p: [i32; 256],
}

impl SimplexNoise {
    pub fn new(random: &mut JavaRandom) -> SimplexNoise {
        // xo, yo, zo: drawn but only used with offsets, which the client never asks for.
        for _ in 0..3 {
            random.next_double();
        }
        let mut p: [i32; 256] = std::array::from_fn(|i| i as i32);
        for i in 0..256 {
            let j = random.next_int(256 - i as i32) as usize;
            p.swap(i, i + j);
        }
        SimplexNoise { p }
    }

    fn p(&self, i: i32) -> i32 {
        self.p[(i & 0xFF) as usize]
    }

    fn corner(i: i32, x: f64, y: f64) -> f64 {
        let d = 0.5 - x * x - y * y;
        if d < 0.0 {
            0.0
        } else {
            let d = d * d;
            let g = GRADIENT[i as usize];
            d * d * (g[0] as f64 * x + g[1] as f64 * y)
        }
    }

    pub fn value_2d(&self, x: f64, y: f64) -> f64 {
        let sqrt3 = 3f64.sqrt();
        let f2 = 0.5 * (sqrt3 - 1.0);
        let g2 = (3.0 - sqrt3) / 6.0;
        let d = (x + y) * f2;
        let i = (x + d).floor() as i32;
        let j = (y + d).floor() as i32;
        let e = (i + j) as f64 * g2;
        let h = x - (i as f64 - e);
        let k = y - (j as f64 - e);
        let (l, m) = if h > k { (1, 0) } else { (0, 1) };
        let n = h - l as f64 + g2;
        let o = k - m as f64 + g2;
        let p = h - 1.0 + 2.0 * g2;
        let q = k - 1.0 + 2.0 * g2;
        let (r, s) = (i & 0xFF, j & 0xFF);
        let t = self.p(r + self.p(s)) % 12;
        let u = self.p(r + l + self.p(s + m)) % 12;
        let v = self.p(r + 1 + self.p(s + 1)) % 12;
        70.0 * (Self::corner(t, h, k) + Self::corner(u, n, o) + Self::corner(v, p, q))
    }
}

/// `PerlinSimplexNoise` with octaves from `lowest` (zero or negative) up to 0.
pub struct PerlinSimplexNoise {
    levels: Vec<SimplexNoise>,
    value_factor: f64,
}

impl PerlinSimplexNoise {
    pub fn new(seed: i64, lowest: i32) -> PerlinSimplexNoise {
        let mut random = JavaRandom::new(seed);
        let k = -lowest + 1;
        let levels = (0..k).map(|_| SimplexNoise::new(&mut random)).collect();
        PerlinSimplexNoise {
            levels,
            value_factor: 1.0 / (2f64.powi(k) - 1.0),
        }
    }

    pub fn value(&self, x: f64, y: f64) -> f64 {
        let (mut e, mut f) = (1.0, self.value_factor);
        let mut d = 0.0;
        for n in &self.levels {
            d += n.value_2d(x * e, y * e) * f;
            e /= 2.0;
            f *= 2.0;
        }
        d
    }
}

fn temperature_noise() -> &'static PerlinSimplexNoise {
    static N: OnceLock<PerlinSimplexNoise> = OnceLock::new();
    N.get_or_init(|| PerlinSimplexNoise::new(1234, 0))
}

fn frozen_noise() -> &'static PerlinSimplexNoise {
    static N: OnceLock<PerlinSimplexNoise> = OnceLock::new();
    N.get_or_init(|| PerlinSimplexNoise::new(3456, -2))
}

/// `Biome.BIOME_INFO_NOISE`.
pub fn biome_info_noise() -> &'static PerlinSimplexNoise {
    static N: OnceLock<PerlinSimplexNoise> = OnceLock::new();
    N.get_or_init(|| PerlinSimplexNoise::new(2345, 0))
}

/// `Biome.getHeightAdjustedTemperature`: the base temperature, the frozen modifier's patches,
/// and cooling above y 80.
pub fn biome_temperature(base: f32, frozen: bool, x: i32, y: i32, z: i32) -> f32 {
    let mut t = base;
    if frozen {
        let d = frozen_noise().value(x as f64 * 0.05, z as f64 * 0.05) * 7.0;
        let e = biome_info_noise().value(x as f64 * 0.2, z as f64 * 0.2);
        if d + e < 0.3 && biome_info_noise().value(x as f64 * 0.09, z as f64 * 0.09) < 0.8 {
            t = 0.2;
        }
    }
    if y > 80 {
        let g = (temperature_noise().value((x as f32 / 8.0) as f64, (z as f32 / 8.0) as f64) * 8.0)
            as f32;
        return t - (g + y as f32 - 80.0) * 0.05 / 40.0;
    }
    t
}

/// `BiomeSpecialEffects.GrassColorModifier.SWAMP`: two greens in noise-shaped patches.
pub fn swamp_grass(x: i32, z: i32) -> u32 {
    if biome_info_noise().value(x as f64 * 0.0225, z as f64 * 0.0225) < -0.1 {
        0x4C763C
    } else {
        0x6A7039
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_random_matches_java() {
        // new java.util.Random(42): nextInt(10) = 0, nextInt(100) = 63, nextDouble = 0.6832234717598454.
        let mut r = JavaRandom::new(42);
        assert_eq!(r.next_int(10), 0);
        assert_eq!(r.next_int(100), 63);
        assert!((r.next_double() - 0.6832234717598454).abs() < 1e-15);
        // new Random(0).nextGaussian() = 0.8025330637390305.
        assert!((JavaRandom::new(0).next_gaussian() - 0.8025330637390305).abs() < 1e-12);
    }

    #[test]
    fn noise_is_bounded_and_varies() {
        let n = biome_info_noise();
        let vals: Vec<f64> = (0..200)
            .map(|i| n.value(i as f64 * 0.37, i as f64 * -0.11))
            .collect();
        assert!(vals.iter().all(|v| v.abs() <= 1.0));
        assert!(vals.iter().any(|v| *v > 0.3) && vals.iter().any(|v| *v < -0.3));
        // Swamps use both of their greens.
        let greens: std::collections::HashSet<u32> =
            (0..100).map(|i| swamp_grass(i * 13, i * 7)).collect();
        assert_eq!(greens.len(), 2);
    }

    #[test]
    fn mountains_get_colder() {
        assert_eq!(biome_temperature(0.8, false, 10, 64, 10), 0.8);
        assert!(
            biome_temperature(0.2, false, 10, 200, 10) < 0.15,
            "snow up high"
        );
    }
}
