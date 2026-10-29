//! Rain and snow around the camera, built like vanilla's `LevelRenderer.renderSnowAndRain`:
//! a sheet per block column within 10 blocks (fancy graphics), from the motion-blocking
//! heightmap up to 10 blocks above the camera, scrolling at a per-column random speed.

use mc_world::noise::{biome_temperature, JavaRandom};
use mc_world::{RegistryInfo, World};

/// A weather vertex (28 bytes): camera-relative position, texture UV, RGBA, and lightmap
/// texel coordinates (block, sky) in `LightTexture.pack` units (0..=240).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
    pub light: [u16; 2],
}

/// `rainSizeX` / `rainSizeZ`: which way each column's sheet faces (towards the camera). The
/// column under the camera divides by zero and gets NaN, so it draws nothing, as in vanilla.
fn rain_size(p: usize) -> (f32, f32) {
    let (i, j) = (p >> 5, p & 31);
    let f = j as f32 - 16.0;
    let g = i as f32 - 16.0;
    let h = (f * f + g * g).sqrt();
    (-g / h, f / h)
}

/// Rain (first) and snow (second) triangles for this frame.
#[allow(clippy::too_many_arguments)]
pub fn build(
    world: &World,
    registry: &RegistryInfo,
    zoom_seed: i64,
    camera: [f64; 3],
    ticks: u64,
    partial: f32,
    rain_level: f32,
) -> (Vec<WeatherVertex>, Vec<WeatherVertex>) {
    let (mut rain, mut snow) = (Vec::new(), Vec::new());
    if rain_level <= 0.0 {
        return (rain, snow);
    }
    let (i, j, k) = (
        camera[0].floor() as i32,
        camera[1].floor() as i32,
        camera[2].floor() as i32,
    );
    let l = 10;
    let g = ticks as f32 + partial;
    let plains = registry.biomes.iter().position(|b| b == "minecraft:plains");
    for n in k - l..=k + l {
        for o in i - l..=i + l {
            let p = ((n - k + 16) * 32 + o - i + 16) as usize;
            let (sx, sz) = rain_size(p);
            let (d, e) = (sx as f64 * 0.5, sz as f64 * 0.5);
            // level.getBiome at the camera's height.
            let q = mc_mesh::mesher::zoomed_quart(zoom_seed, o, j, n);
            let id = world.noise_biome(q[0], q[1], q[2]);
            let id = if id as usize >= registry.biome_climate.len() {
                plains.unwrap_or(0)
            } else {
                id as usize
            };
            let Some(climate) = registry.biome_climate.get(id) else {
                continue;
            };
            if !climate.has_precipitation {
                continue;
            }
            let Some(chunk) = world.chunk(o >> 4, n >> 4) else {
                continue;
            };
            let top = chunk.motion_blocking[((n & 15) * 16 + (o & 15)) as usize];
            let (mut r, mut s) = (j - l, j + l);
            r = r.max(top);
            s = s.max(top);
            let t = top.max(j);
            if r == s {
                continue;
            }
            let seed = (o
                .wrapping_mul(o)
                .wrapping_mul(3121)
                .wrapping_add(o.wrapping_mul(45238971)))
                ^ (n.wrapping_mul(n)
                    .wrapping_mul(418711)
                    .wrapping_add(n.wrapping_mul(13761)));
            let mut random = JavaRandom::new(seed as i64);
            // Biome.getPrecipitationAt the bottom of the sheet: snow where it is cold enough.
            let snowing = biome_temperature(climate.temperature, climate.frozen, o, r, n) < 0.15;
            // LevelRenderer.getLightColor where the weather meets the ground or the camera.
            let (lx, lz) = ((o & 15) as usize, (n & 15) as usize);
            let state = chunk.block(lx, t, lz);
            let block = chunk.block_light(lx, t, lz).max(state.light_emission()) as i32 * 16;
            let sky = chunk.sky_light(lx, t, lz) as i32 * 16;
            let (x0, x1) = (
                (o as f64 - camera[0] - d + 0.5) as f32,
                (o as f64 - camera[0] + d + 0.5) as f32,
            );
            let (z0, z1) = (
                (n as f64 - camera[2] - e + 0.5) as f32,
                (n as f64 - camera[2] + e + 0.5) as f32,
            );
            let (top_y, bottom_y) = ((s as f64 - camera[1]) as f32, (r as f64 - camera[1]) as f32);
            let dx = o as f64 + 0.5 - camera[0];
            let dz = n as f64 + 0.5 - camera[2];
            let dist = (dx * dx + dz * dz).sqrt() as f32 / l as f32;
            let quad = |out: &mut Vec<WeatherVertex>,
                        u: [f32; 2],
                        v: [f32; 2],
                        alpha: f32,
                        light: [u16; 2]| {
                let a = (alpha * 255.0) as u8;
                let c = [255, 255, 255, a];
                let corners = [
                    WeatherVertex {
                        pos: [x0, top_y, z0],
                        uv: [u[0], v[0]],
                        color: c,
                        light,
                    },
                    WeatherVertex {
                        pos: [x1, top_y, z1],
                        uv: [u[1], v[0]],
                        color: c,
                        light,
                    },
                    WeatherVertex {
                        pos: [x1, bottom_y, z1],
                        uv: [u[1], v[1]],
                        color: c,
                        light,
                    },
                    WeatherVertex {
                        pos: [x0, bottom_y, z0],
                        uv: [u[0], v[1]],
                        color: c,
                        light,
                    },
                ];
                out.extend([
                    corners[0], corners[1], corners[2], corners[2], corners[3], corners[0],
                ]);
            };
            if !snowing {
                let u = (ticks & 131071) as i32;
                let v = (o
                    .wrapping_mul(o)
                    .wrapping_mul(3121)
                    .wrapping_add(o.wrapping_mul(45238971))
                    .wrapping_add(n.wrapping_mul(n).wrapping_mul(418711))
                    .wrapping_add(n.wrapping_mul(13761)))
                    & 0xFF;
                let h = 3.0 + random.next_float();
                let w = -((u + v) as f32 + partial) / 32.0 * h;
                let x = w % 32.0;
                let alpha = ((1.0 - dist * dist) * 0.5 + 0.5) * rain_level;
                quad(
                    &mut rain,
                    [0.0, 1.0],
                    [r as f32 * 0.25 + x, s as f32 * 0.25 + x],
                    alpha,
                    [block as u16, sky as u16],
                );
            } else {
                let ad = -((ticks & 511) as f32 + partial) / 512.0;
                let h = (random.next_double()
                    + g as f64 * 0.01 * random.next_gaussian() as f32 as f64)
                    as f32;
                let w = (random.next_double() + (g * random.next_gaussian() as f32) as f64 * 0.001)
                    as f32;
                let alpha = ((1.0 - dist * dist) * 0.3 + 0.5) * rain_level;
                // Snow is lit brighter: three quarters of the way to full light.
                let light = [((block * 3 + 240) / 4) as u16, ((sky * 3 + 240) / 4) as u16];
                quad(
                    &mut snow,
                    [h, 1.0 + h],
                    [r as f32 * 0.25 + ad + w, s as f32 * 0.25 + ad + w],
                    alpha,
                    light,
                );
            }
        }
    }
    (rain, snow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheets_face_the_camera_column() {
        // The column just east of the camera gets a sheet running north-south, facing it.
        let (x, z) = rain_size(16 * 32 + 17);
        assert!(x.abs() < 1e-6 && (z - 1.0).abs() < 1e-6, "{x} {z}");
        // Under the camera: NaN, drawn as nothing.
        assert!(rain_size(16 * 32 + 16).0.is_nan());
    }
}
