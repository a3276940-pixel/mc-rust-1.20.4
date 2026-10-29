//! Time of day, weather, the lightmap, and sky and fog colours, as vanilla's client level
//! computes them (`ClientLevel`, `DimensionType`, `DimensionSpecialEffects`, `LightTexture`,
//! `FogRenderer.setupColor`).

use mc_physics::mth;
use mc_world::{DimensionRender, RegistryInfo, World};

const TAU: f32 = 6.2831855;

/// The client level's clock and weather.
#[derive(Clone, Debug)]
pub struct Env {
    /// Day time (always positive; the sign from the server only toggles the daylight cycle).
    pub day_time: i64,
    pub game_time: i64,
    pub daylight_cycle: bool,
    pub rain: f32,
    pub old_rain: f32,
    pub thunder: f32,
    pub old_thunder: f32,
    /// `LightTexture.blockLightRedFlicker`.
    pub flicker: f32,
    /// Client ticks since joining (`LevelRenderer.ticks`, which moves the clouds).
    pub ticks: u64,
    random: u64,
}

impl Default for Env {
    fn default() -> Env {
        Env {
            day_time: 0,
            game_time: 0,
            daylight_cycle: true,
            rain: 0.0,
            old_rain: 0.0,
            thunder: 0.0,
            old_thunder: 0.0,
            flicker: 0.0,
            ticks: 0,
            random: 0x2545F4914F6CDD1D,
        }
    }
}

impl Env {
    /// `ClientboundSetTimePacket`: a negative day time means the daylight cycle is off.
    pub fn set_time(&mut self, game_time: i64, day_time: i64) {
        self.game_time = game_time;
        self.daylight_cycle = day_time >= 0;
        self.day_time = day_time.abs();
    }

    /// Weather game events: 1 begin raining, 2 end raining, 7 rain level, 8 thunder level.
    pub fn game_event(&mut self, event: u8, value: f32) {
        let set_rain = |e: &mut Env, v: f32| {
            let v = v.clamp(0.0, 1.0);
            e.rain = v;
            e.old_rain = v;
        };
        match event {
            1 => set_rain(self, 0.0),
            2 => set_rain(self, 1.0),
            7 => set_rain(self, value),
            8 => {
                let v = value.clamp(0.0, 1.0);
                self.thunder = v;
                self.old_thunder = v;
            }
            _ => {}
        }
    }

    /// One client tick: `ClientLevel.tickTime` and the light flicker (`LightTexture.tick`).
    pub fn tick(&mut self) {
        self.ticks += 1;
        self.game_time += 1;
        if self.daylight_cycle {
            self.day_time += 1;
        }
        let r = |e: &mut Env| e.next_random();
        let d = (r(self) - r(self)) * r(self) * r(self) * 0.1;
        self.flicker = ((self.flicker as f64 + d) as f32) * 0.9;
    }

    /// `Math.random()` stand-in (only the flicker uses it; any uniform source will do).
    fn next_random(&mut self) -> f64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn rain_level(&self, partial: f32) -> f32 {
        self.old_rain + (self.rain - self.old_rain) * partial
    }

    /// `getThunderLevel`: thunder scaled by rain.
    pub fn thunder_level(&self, partial: f32) -> f32 {
        (self.old_thunder + (self.thunder - self.old_thunder) * partial) * self.rain_level(partial)
    }

    /// `DimensionType.timeOfDay` for this level's clock.
    pub fn time_of_day(&self, dim: &DimensionRender) -> f32 {
        time_of_day(dim.fixed_time.unwrap_or(self.day_time))
    }

    /// `DimensionType.moonPhase`.
    pub fn moon_phase(&self, dim: &DimensionRender) -> i32 {
        let t = dim.fixed_time.unwrap_or(self.day_time);
        ((t / 24000 % 8 + 8) % 8) as i32
    }
}

/// `DimensionType.timeOfDay`: the sun's angle as a fraction of a full turn, 0 at noon (tick
/// 6000) and 0.5 at midnight, eased so days pass faster near the horizon.
pub fn time_of_day(day_time: i64) -> f32 {
    let d = (day_time as f64 / 24000.0 - 0.25).rem_euclid(1.0);
    let e = 0.5 - (d * std::f64::consts::PI).cos() / 2.0;
    (d * 2.0 + e) as f32 / 3.0
}

/// `Level.getSkyDarken`: how lit the sky is (0.2 at night .. 1 at day).
pub fn sky_darken(tod: f32, rain: f32, thunder: f32) -> f32 {
    let h = 1.0 - (mth::cos(tod * TAU) * 2.0 + 0.2);
    let h = 1.0 - h.clamp(0.0, 1.0);
    let h = h * (1.0 - rain * 5.0 / 16.0);
    let h = h * (1.0 - thunder * 5.0 / 16.0);
    h * 0.8 + 0.2
}

/// `ClientLevel.getStarBrightness`.
pub fn star_brightness(tod: f32) -> f32 {
    let h = (1.0 - (mth::cos(tod * TAU) * 2.0 + 0.25)).clamp(0.0, 1.0);
    h * h * 0.5
}

/// `DimensionSpecialEffects.getSunriseColor`: the glow around the sun at dawn and dusk (RGBA).
pub fn sunrise_color(tod: f32) -> Option<[f32; 4]> {
    let h = mth::cos(tod * TAU);
    if !(-0.4..=0.4).contains(&h) {
        return None;
    }
    let j = h / 0.4 * 0.5 + 0.5;
    let k = 1.0 - (1.0 - mth::sin(j * std::f32::consts::PI)) * 0.99;
    Some([j * 0.3 + 0.7, j * j * 0.7 + 0.2, 0.2, k * k])
}

/// `ClientLevel.getCloudColor`.
pub fn cloud_color(tod: f32, rain: f32, thunder: f32) -> [f32; 3] {
    let g = (mth::cos(tod * TAU) * 2.0 + 0.5).clamp(0.0, 1.0);
    let mut c = [1.0f32; 3];
    if rain > 0.0 {
        let l = (c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11) * 0.6;
        let m = 1.0 - rain * 0.95;
        c = c.map(|v| v * m + l * (1.0 - m));
    }
    c = [
        c[0] * (g * 0.9 + 0.1),
        c[1] * (g * 0.9 + 0.1),
        c[2] * (g * 0.85 + 0.15),
    ];
    if thunder > 0.0 {
        let m = (c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11) * 0.2;
        let n = 1.0 - thunder * 0.95;
        c = c.map(|v| v * n + m * (1.0 - n));
    }
    c
}

/// `LightTexture.getBrightness`.
fn brightness(ambient: f32, level: u32) -> f32 {
    let f = level as f32 / 15.0;
    let g = f / (4.0 - 3.0 * f);
    g + ambient * (1.0 - g)
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        (b[0] - a[0]) * t + a[0],
        (b[1] - a[1]) * t + a[1],
        (b[2] - a[2]) * t + a[2],
    ]
}

fn clamp3(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| v.clamp(0.0, 1.0))
}

/// `LightTexture.updateLightTexture`: 16x16 RGBA, block light along x and sky light along y.
/// `gamma` is the Brightness option (vanilla's default 0.5).
pub fn lightmap(dim: &DimensionRender, sky_darken: f32, flicker: f32, gamma: f32) -> Vec<u8> {
    let force_bright = dim.effects == "minecraft:the_end";
    let sky_factor = sky_darken * 0.95 + 0.05;
    let sky_color = lerp3([sky_darken, sky_darken, 1.0], [1.0; 3], 0.35);
    let red_flicker = flicker + 1.5;
    let mut out = vec![0u8; 16 * 16 * 4];
    for sky in 0..16u32 {
        for block in 0..16u32 {
            let s = brightness(dim.ambient_light, sky) * sky_factor;
            let b = brightness(dim.ambient_light, block) * red_flicker;
            let mut c = [
                b,
                b * ((b * 0.6 + 0.4) * 0.6 + 0.4),
                b * (b * b * 0.6 + 0.4),
            ];
            if force_bright {
                c = clamp3(lerp3(c, [0.99, 1.12, 1.0], 0.25));
            } else {
                c = [
                    c[0] + sky_color[0] * s,
                    c[1] + sky_color[1] * s,
                    c[2] + sky_color[2] * s,
                ];
                c = lerp3(c, [0.75; 3], 0.04);
                c = clamp3(c);
            }
            let not_gamma = c.map(|v| {
                let i = 1.0 - v;
                1.0 - i * i * i * i
            });
            c = lerp3(c, not_gamma, gamma.max(0.0));
            c = clamp3(lerp3(c, [0.75; 3], 0.04));
            let o = ((sky * 16 + block) * 4) as usize;
            out[o..o + 4].copy_from_slice(&[
                (c[0] * 255.0) as u8,
                (c[1] * 255.0) as u8,
                (c[2] * 255.0) as u8,
                255,
            ]);
        }
    }
    out
}

/// `CubicSampler.gaussianSampleVec3`: a smooth average of a quart-grid colour around `pos`.
pub fn gaussian_sample(
    pos: [f64; 3],
    mut fetch: impl FnMut(i32, i32, i32) -> [f64; 3],
) -> [f64; 3] {
    const K: [f64; 7] = [0.0, 1.0, 4.0, 6.0, 4.0, 1.0, 0.0];
    let (i, j, k) = (
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    );
    let (d, e, f) = (pos[0] - i as f64, pos[1] - j as f64, pos[2] - k as f64);
    let mut total = 0.0;
    let mut sum = [0.0f64; 3];
    for l in 0..6 {
        let h = K[l + 1] + d * (K[l] - K[l + 1]);
        for n in 0..6 {
            let o = K[n + 1] + e * (K[n] - K[n + 1]);
            for q in 0..6 {
                let r = K[q + 1] + f * (K[q] - K[q + 1]);
                let t = h * o * r;
                total += t;
                let c = fetch(i - 2 + l as i32, j - 2 + n as i32, k - 2 + q as i32);
                for a in 0..3 {
                    sum[a] += c[a] * t;
                }
            }
        }
    }
    sum.map(|v| v * (1.0 / total))
}

fn rgb(c: u32) -> [f64; 3] {
    [
        (c >> 16 & 255) as f64 / 255.0,
        (c >> 8 & 255) as f64 / 255.0,
        (c & 255) as f64 / 255.0,
    ]
}

/// A biome colour (sky or fog) at a quart, plains where nothing is loaded.
fn biome_color(world: &World, registry: &RegistryInfo, q: [i32; 3], fog: bool) -> u32 {
    let id = world.noise_biome(q[0], q[1], q[2]);
    let plains = registry.biomes.iter().position(|b| b == "minecraft:plains");
    let c = registry
        .biome_climate
        .get(id as usize)
        .or_else(|| plains.and_then(|p| registry.biome_climate.get(p)))
        .copied()
        .unwrap_or_default();
    if fog {
        c.fog_color
    } else {
        c.sky_color
    }
}

/// `ClientLevel.getSkyColor`.
pub fn sky_color(
    world: &World,
    registry: &RegistryInfo,
    camera: [f64; 3],
    tod: f32,
    rain: f32,
    thunder: f32,
) -> [f32; 3] {
    let p = [
        (camera[0] - 2.0) * 0.25,
        (camera[1] - 2.0) * 0.25,
        (camera[2] - 2.0) * 0.25,
    ];
    let v = gaussian_sample(p, |x, y, z| {
        rgb(biome_color(world, registry, [x, y, z], false))
    });
    let g = (mth::cos(tod * TAU) * 2.0 + 0.5).clamp(0.0, 1.0);
    let mut c = [v[0] as f32 * g, v[1] as f32 * g, v[2] as f32 * g];
    if rain > 0.0 {
        let l = (c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11) * 0.6;
        let m = 1.0 - rain * 0.75;
        c = c.map(|v| v * m + l * (1.0 - m));
    }
    if thunder > 0.0 {
        let l = (c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11) * 0.2;
        let m = 1.0 - thunder * 0.75;
        c = c.map(|v| v * m + l * (1.0 - m));
    }
    c
}

/// Inputs to the fog colour that come from the camera.
pub struct FogInput {
    pub camera: [f64; 3],
    /// Unit vector the camera looks along.
    pub look: [f32; 3],
    /// Render distance in chunks.
    pub render_distance: i32,
    /// The dimension's bottom (for the void darkening below it).
    pub min_y: i32,
    pub flat: bool,
}

/// `FogRenderer.setupColor` outside fluids: the fog and clear colour.
pub fn fog_color(
    world: &World,
    registry: &RegistryInfo,
    dim: &DimensionRender,
    env: &Env,
    partial: f32,
    f: &FogInput,
) -> [f32; 3] {
    let tod = env.time_of_day(dim);
    let rain = env.rain_level(partial);
    let thunder = env.thunder_level(partial);
    let mut u = 0.25 + 0.75 * f.render_distance as f32 / 32.0;
    u = 1.0 - (u as f64).powf(0.25) as f32;
    let sky = sky_color(world, registry, f.camera, tod, rain, thunder);
    let y = (mth::cos(tod * TAU) * 2.0 + 0.5).clamp(0.0, 1.0);
    let p = [
        (f.camera[0] - 2.0) * 0.25,
        (f.camera[1] - 2.0) * 0.25,
        (f.camera[2] - 2.0) * 0.25,
    ];
    let overworld = dim.effects == "minecraft:overworld";
    let v = gaussian_sample(p, |qx, qy, qz| {
        let c = rgb(biome_color(world, registry, [qx, qy, qz], true));
        // getBrightnessDependentFogColor: the overworld dims fog with the sun; the Nether
        // keeps it; the End darkens it.
        match dim.effects.as_str() {
            "minecraft:the_nether" => c,
            "minecraft:the_end" => c.map(|v| v * 0.15),
            _ => [
                c[0] * (y * 0.94 + 0.06) as f64,
                c[1] * (y * 0.94 + 0.06) as f64,
                c[2] * (y * 0.91 + 0.09) as f64,
            ],
        }
    });
    let mut fog = [v[0] as f32, v[1] as f32, v[2] as f32];
    if f.render_distance >= 4 && overworld {
        let sun = if mth::sin(tod * TAU) > 0.0 { -1.0 } else { 1.0 };
        let h = (f.look[0] * sun).max(0.0);
        if h > 0.0 {
            if let Some(s) = sunrise_color(tod) {
                let h = h * s[3];
                fog = [
                    fog[0] * (1.0 - h) + s[0] * h,
                    fog[1] * (1.0 - h) + s[1] * h,
                    fog[2] * (1.0 - h) + s[2] * h,
                ];
            }
        }
    }
    fog = [
        fog[0] + (sky[0] - fog[0]) * u,
        fog[1] + (sky[1] - fog[1]) * u,
        fog[2] + (sky[2] - fog[2]) * u,
    ];
    if rain > 0.0 {
        let (g, h) = (1.0 - rain * 0.5, 1.0 - rain * 0.4);
        fog = [fog[0] * g, fog[1] * g, fog[2] * h];
    }
    if thunder > 0.0 {
        let h = 1.0 - thunder * 0.5;
        fog = fog.map(|c| c * h);
    }
    // The void: fog darkens towards black over the 32 blocks above the bottom of the world.
    let scale = if f.flat { 1.0 } else { 0.03125 };
    let mut d = (f.camera[1] as f32 - f.min_y as f32) * scale;
    if d < 1.0 {
        d = d.max(0.0);
        d *= d;
        fog = fog.map(|c| c * d);
    }
    fog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_of_day_matches_vanilla() {
        // Tick 6000 is noon (the sun straight up, angle 0), 18000 midnight.
        assert!(time_of_day(6000).abs() < 1e-6);
        assert!((time_of_day(18000) - 0.5).abs() < 1e-6);
        // Tick 0 (sunrise) is a little past three quarters of the way round.
        assert!((time_of_day(0) - 0.7845178).abs() < 1e-6);
    }

    #[test]
    fn sky_darkens_at_night_and_in_rain() {
        assert_eq!(sky_darken(time_of_day(6000), 0.0, 0.0), 1.0);
        assert!((sky_darken(time_of_day(18000), 0.0, 0.0) - 0.2).abs() < 1e-6);
        assert!(sky_darken(time_of_day(6000), 1.0, 0.0) < 0.8);
    }

    #[test]
    fn noon_lightmap_corners() {
        let dim = DimensionRender::default();
        let l = lightmap(&dim, 1.0, 0.0, 0.5);
        let px = |sky: usize, block: usize| &l[(sky * 16 + block) * 4..(sky * 16 + block) * 4 + 3];
        // Full sky light is near white (vanilla pulls every texel 4% towards grey, twice);
        // darkness is a dim grey (ambient 0, gamma 0.5).
        assert_eq!(px(15, 0), [251, 251, 251]);
        assert!(px(0, 0).iter().all(|&c| c > 0 && c < 30), "{:?}", px(0, 0));
        // Block light alone is warm at middle levels (bright levels saturate to white).
        let torch = px(0, 7);
        assert!(torch[0] > torch[2], "{torch:?}");
    }

    #[test]
    fn sunrise_glow_only_near_the_horizon() {
        assert!(sunrise_color(time_of_day(6000)).is_none());
        assert!(sunrise_color(time_of_day(0)).is_some());
        assert!(sunrise_color(time_of_day(12500)).is_some());
    }

    #[test]
    fn gaussian_sample_of_a_constant_is_the_constant() {
        let c = gaussian_sample([3.3, -7.9, 100.5], |_, _, _| [0.25, 0.5, 1.0]);
        assert!((c[0] - 0.25).abs() < 1e-12 && (c[2] - 1.0).abs() < 1e-12);
    }
}
