# Step 3: Rendering

Date: 2026-10-28. Tested on a Windows 11 PC (i7-12650H, RTX 3060 Laptop GPU via Vulkan,
release build) against a local vanilla 1.20.4 server. **Nothing was run or measured on an
iPad**; the iOS build compiles and links in CI (Metal backend), and that is all that is known.

## What works (tested on the desktop build)

| Area | Evidence |
|---|---|
| Block models from the user's jar | Every one of the 26,644 states is baked from `blockstates/*.json` and `models/block/*.json`: variants and multipart (OR/AND, `a\|b` values), parent chains, `#texture` variables, element rotation with rescale, face UV rotation, and variant x/y rotation. 0 missing models, 0 missing textures (`crates/mesh/tests/real_jar.rs`; skipped in CI, which has no jar). |
| Texture atlas | 948 sprites from the jar in 16 px cells. The render layer (solid, cutout, translucent) is taken from each sprite's alpha. |
| Face culling | Per-state occlusion mask from full solid faces. Leaves and glass never cull; a bottom slab culls only downwards (both covered by tests). |
| Greedy meshing | Full block faces with the default UV layout merge across a 16×16 slice when sprite, tint, shade and light match. The shader repeats the texture inside the merged rectangle. |
| Light | Per-face light from the server's sky and block light: the brighter of the block and the neighbour it faces. Brightness uses vanilla's lightmap curve at noon with gamma 0.5. Underground screenshot: glow berries and lava light their area, and unlit caves are dark. |
| Tints | Grass, foliage and water colours per biome from the jar's colormaps and the server's biome registry (temperature, downfall, overrides, swamp/dark-forest modifiers). |
| Fluids | Water (translucent, biome-tinted) and lava (fully bright). Height follows the fluid level, and faces between the same fluid are hidden. |
| Passes | Solid (back-face culled) → cutout (alpha < 0.5 discarded, both sides) → translucent (alpha blended, no depth write, sections back to front). Fog ends at the render distance, and the clear colour is the biome sky colour. |
| Culling | Frustum test (5 planes) plus a distance test per 16³ section. At 1280×720 looking over a forest: 255 of 2,773 meshed sections drawn. |
| Streaming | Meshing runs on worker threads (up to 4), nearest chunk first. A chunk is meshed only once its 4 neighbours are loaded, as in vanilla. Block and light updates remesh the chunk and its neighbours. Unloaded chunks free their GPU ranges. |
| Look around | Drag by touch or mouse in game: 0.5° per GUI pixel. Rotation is sent to the server at most 20 times per second. |

Tests: **all passing** (new ones: face-corner table vs. models, packed face expansion vs.
reference geometry, GPU pool allocator, frustum culling, camera orientation).

## GPU memory: the format

The first version used 4 vertices × 20 bytes per quad in a separate GPU buffer for each
section and layer: **104.9 MiB for 2,761 sections** at render distance 8. That was too much
for an iPad, and Metal rounds every buffer up to a whole memory page on top of that. Now:

- A merged full face (about 80 % of all quads) is **one 12-byte record**. The vertex shader
  expands it into a quad, drawn instanced with one instance per face.
- Every other quad (plants, grass side overlay, partial blocks, rotated elements, fluids) uses
  4 vertices × **16 bytes**.
- All sections share **two pooled buffers** with a first-fit allocator. They start at 3 MiB
  and 4 MiB and double when full.
- Light is stored as sky/block levels and turned into brightness in the shader. A day/night
  lightmap can therefore change without remeshing.

Result on the same vanilla world, same spot: **41.9 MiB of mesh data for 2,773 sections (44.0
MiB allocated), down from 104.9 MiB for 2,761.** The image is unchanged. Frame time also
dropped, from 5.1 ms to 3.6 ms.

## Measurements (desktop, release, vanilla server, render distance 8, 1280×720)

| | |
|---|---|
| block model bake (all states + atlas) | 156 ms at startup |
| meshing per section | 0.18–0.19 ms average on a worker thread |
| frame time, last 60 frames | avg **3.57 ms**, max 4.29 ms (CPU+GPU, waits for the GPU each frame) |
| sections meshed / drawn | 2,773 / 255 |
| quads drawn | 155,584 |
| GPU mesh data | 41.9 MiB used, 44.0 MiB allocated |
| CPU world data | 15.6 MiB for 313 chunks (unchanged from step 2) |

**iPad: not measured.** The 60 fps target at render distance 8 on an iPad Pro, frame time,
memory and heat over 10 minutes all still need a device run. What I expect, as an estimate
only: the GPU load per frame (≈155k quads, one texture, no overdraw-heavy effects) is well
within an M-series iPad's budget, and 44 MiB of buffers is small next to the app memory limit.
The risk is the CPU: up to 5 draw calls per drawn section (roughly 500–1,000 per frame), each with a bind-group change. If that
turns out to be a problem, multi-draw-indirect isn't available on Metal through wgpu, so the
fix would be merging sections into larger draw batches.

## Stubbed or left out (all visible differences from vanilla)

- **Smooth lighting and ambient occlusion** are off. Vanilla has them on by default. Light is
  flat per face. Adding them means per-corner light, which splits some merged faces.
- **Random block variants** (e.g. grass and stone rotations) always use the first variant;
  vanilla picks one per position from a seeded hash.
- **`uvlock`** is ignored, so textures on rotated stairs and fences can be turned the wrong way.
- **Animated textures** show their first frame (water, lava, fire, portals…).
- **Block-entity renderers**: chests, signs, beds, banners, shulker boxes, skulls, etc. have
  no block model in vanilla, so they are invisible.
- **No sky**: no sun, moon, stars or clouds, and always noon. The clear colour is the biome
  sky colour.
- **No biome blending**: tints change sharply at biome edges; vanilla blends over a 5×5 area
  by default.
- **Fluids are simplified**: there are no per-corner heights, no flowing texture or flow
  direction, and no lava/water side overlays.
- **No mipmaps or anisotropic filtering**, so distant textures shimmer.
- **No cave culling**: vanilla's visibility graph skips enclosed cave sections. Everything in
  the frustum is drawn.
- Translucent quads are sorted per section, not per face, so overlapping stained glass inside
  one section can blend in the wrong order.
- **Entities** aren't rendered yet; that is step 5.

## Decisions

- **One vertex shader expands merged faces** instead of storing their 4 corners. The corner
  table and UV layout are duplicated in WGSL (`crates/render/src/world.rs`) and Rust
  (`mc_mesh::mesher::expand_face`). Unit tests check the Rust copy against the model baker's
  corners and the old geometry. Screenshots before and after the change match.
- **Section offsets come from a dynamic uniform** (one 256-byte slot per visible section, per
  frame) rather than instance data, because the instance index is used to select the face.
- **The render crate knows nothing about Minecraft data**: the mesh crate produces bytes, and
  the renderer only knows the two record layouts.
