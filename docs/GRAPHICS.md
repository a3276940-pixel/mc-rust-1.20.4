# Vanilla graphics and speed

Date: 2026-10-29. Tested on a Windows 11 laptop (RTX 3060 Laptop GPU, Vulkan) with the
release build against a local vanilla 1.20.4 server (view distance 8). **Nothing was run on
an iPad.** The iOS build compiles in CI.

Each piece below is a port of the 1.20.4 client's own code, read from the game's bytecode
with `javap`, not an imitation of how it looks.

## Looks like vanilla (tested)

| Area | What it follows | Evidence |
|---|---|---|
| Smooth lighting | `ModelBlockRenderer.AmbientOcclusionFace`: corner neighbours, diagonals, the partial-face weights, and vanilla's quirk of reusing corner 0 for every diagonal that is shut. Blocks that emit light or whose model sets `ambientocclusion: false` use flat lighting. | A synthetic test checks that floor corners touching a block are darker; screenshots show the darkening at the foot of walls and under ledges. |
| Lightmap | `LightTexture.updateLightTexture`: sky darkening over the day, block-light flicker and its warm tint, gamma 0.5, the End's forced-bright map. Sampled per vertex like the shaders, including their half-texel offset. | Unit tests on the lightmap corners; noon, sunset and night screenshots. |
| Face culling | `Block.shouldRenderFace` against each state's face occlusion shapes (extracted), and the `skipRendering` rules for glass, panes and mangrove roots. | Unit test on slab and stone face shapes. |
| Models | Random weighted variants picked with vanilla's seeded `Random` (rotated grass, stone, dirt), model offsets (grass, flowers), `uvlock`, `FaceBakery`'s facing and corner order, render layers from `ItemBlockRenderTypes`. | Tests on variant counts, layers and uvlock; grass tops visibly vary. |
| Biome colours | `ClientLevel.calculateBlockTint`: a 5×5 average of `BiomeManager`'s fuzzy (seeded) biome lookup. | Unit test on the zoom; borders blend in screenshots. |
| Water and lava | `LiquidBlockRenderer`: corner heights, flowing texture rotated to the flow, overlays next to glass and leaves, the second top face from below. | Screenshots of the ocean. |
| Textures | The block atlas keeps 32×32 sprites (flowing water and lava), has `MipmapGenerator`'s four levels with its gamma-correct averaging and alpha cut-off, and animates every `.mcmeta` texture including interpolated ones. | Tests on mip values and frame stepping; distant terrain no longer shimmers. |
| Fog and sky | Cylindrical smoothstep fog; `FogRenderer.setupColor` (biome fog colours, sunrise tint towards the sun, rain, the void); the sky disc, sunrise glow, sun, moon phases, 780 stars from seed 10842, the dark disc below the horizon. | Noon, sunset and night screenshots. |
| End sky | `LevelRenderer.renderEndSky`: six faces of a 200-block box with `end_sky.png` repeated 16 times, tinted (40, 40, 40), behind everything. | Screenshot in the End. |
| Clouds | `LevelRenderer.renderClouds` (fancy): 12-block cells from `clouds.png` at y 192, shaded sides, drawn depth-first so only the nearest surface shows. | Screenshot. |
| Fog inside fluids | `FogRenderer` for water (biome water fog colour faded over 5 s, the eyes adjusting over 30 s, closer in swamps), lava and powder snow; the Nether's thick fog; the moving water overlay on screen. | Underwater screenshots. |
| Weather | `renderSnowAndRain`: sheets per column from the motion-blocking heightmap (checked against the server's for a whole chunk), rain or snow by `Biome.getTemperature` with height and frozen-ocean noise, vanilla's light boost for snow. | Rain screenshot; heightmap and noise tests. |
| Dropped items and XP orbs | `ItemEntityRenderer` (bob, spin, the model's `ground` transform, up to five copies for big stacks from a `Random` seeded with the item id, spread in 3D for block models) and `ExperienceOrbRenderer` (value-sized sprite facing the camera, pulsing colour, seven levels brighter); both simulate their motion on the client like `ItemEntity.tick` and `ExperienceOrb.tick` between the server's once-a-second corrections. Entity data (Set Entity Metadata) is now read. | Screenshots of a sword, a sapling, 64 cobblestone, 20 apples and two orbs. |
| Boats and minecarts | `BoatRenderer` (wood type from entity data, paddles at rest, the water patch left out) and `MinecartRenderer`'s cart with its per-entity jitter, both with shadows. | Unit test on their size and orientation; screenshot of a birch boat, a cherry chest boat and a minecart. |
| Lightning | `LightningBoltRenderer`: four nested additive glows of a jagged 128-block column and two branches from the bolt's seed, re-shaped each flash (`LightningBolt.tick`); within 64 blocks; each flash lights the sky colour and the lightmap (`skyFlashTime`). | Unit test on the bolt shape; screenshot during a storm. |
| Vignette | `Gui.renderVignette`: edges darkened by how dark it is at the eyes, eased slowly. | Screenshot. |
| Block entities | The `BlockEntityRenderer`s for chests (single, double, trapped, ender, the Christmas texture on 24–26 December), beds, signs and hanging signs (with their text: four lines cut to the sign width, the dye's darkened colour, glowing text lit fully with its outline within 16 blocks), shulker boxes, banners with their tinted pattern layers and wave, skulls and heads (dragon jaw, piglin ears), bells, decorated pots with sherds, conduit shells, lectern books and enchanting table books. Chest and shulker lids open on the server's block events (`ChestLidController`, eased with `1 - (1 - o)^3`); bells swing when rung; enchanting table books turn to and open for the nearest player within 3 blocks. Drawn within 64 blocks and in the frustum, lit from the lightmap at the block (double chests share the brighter half). | Unit tests on chest, bed, sign and banner placement against the blocks' shapes; screenshot of all of them on a test platform. |
| First person | `GameRenderer.bobView` (the view sways with `walkDist` and `bob`); `ItemInHandRenderer`: the bare arm (`renderPlayerArm`, default skin by UUID) or the held item with its model's `firstperson_righthand` transform, flat items extruded like `ItemModelGenerator`; lowering and raising on item change and after attacks (`mainHandHeight` following the attack strength), the swing, the hand trailing the view (`xBob`/`yBob`); drawn after the world with depth cleared. | Unit tests on extrusion, the camera basis, attack speed and re-equip; screenshots of a block, a sword and the bare arm. |
| Entity shadows | `EntityRenderDispatcher.renderShadow`: `misc/shadow` on the top faces of full blocks under the entity, each renderer's radius, fading over 16 blocks, with depth below the feet and with the light at each block (dimension brightness curve), pulled towards the camera like `VIEW_OFFSET_Z_LAYERING`. | Screenshot of a cow, pig and chicken. |
| Translucent order | Faces in a section are sorted far to near by their centres (`VertexSorting.byDistance`) when built, and re-sorted for the 15 nearest visible sections once the camera moves a block (only those on its axes unless it changed section), as `LevelRenderer.renderSectionLayer` does; translucent terrain writes depth, so clouds and rain behind glass and water are hidden as in Fancy graphics. | Unit test on the sort; screenshot through three layers of stained glass. |
| Swamp grass | `BIOME_INFO_NOISE` decides between the swamp's two greens per column. | Noise tests (Java's `Random` reproduced exactly). |

## Faster than vanilla's approach (measured)

| Change | Effect on the test world |
|---|---|
| Full faces are 20-byte records (position, UV turn, per-corner light) instead of 64-byte quads; evenly lit runs still merge | GPU mesh data **31.9 MiB**, down from 37.6 MiB before this work, with smooth lighting on (the 4 random rotations of stone and grass stop most merging). |
| Occlusion culling: vanilla's `SectionOcclusionGraph` walk over each section's `VisGraph` result, cached until the camera changes section | Underground in rock: **5 sections drawn** instead of everything in the frustum. Outdoors it costs about 0.1 ms only when the camera crosses a section. |
| Entities drawn only within vanilla's 64 × size distance and inside the frustum | App time per frame 3.2 → 1.1 ms in a forest full of mobs. |
| Animated textures: every frame lives in the atlas and the shader picks the frame (and blends the next) from a 16 KB table | One small buffer write per tick instead of about 200 texture copies (0.7–1.2 ms on tick frames). |
| Meshing threads gather their own neighbourhoods from shared chunk snapshots | The worst frame while chunks stream in dropped from 15+ ms to about 7 ms. |
| Block and light changes remesh only the sections within two blocks, ahead of chunk loading | A block placed by the server is drawn within 300 ms (screenshot taken then); before, five whole chunk columns were remeshed. |

Frame cost at 1280×720 looking over the forest and ocean (174 sections, 133k quads): about
**0.5–1.1 ms app update + 0.6–1.1 ms command encoding** on the CPU. The benchmark's
"GPU wait" (2.4–2.9 ms) is mostly the synchronous submit-and-wait of the screenshot mode:
the title screen alone measures 2.0 ms of it.

**iPad: not measured.**

## Not done yet

- Rain splashes and all sounds.
- End crystals, the ender dragon, falling blocks, primed TNT, projectiles, paintings and item
  frames are not drawn yet; minecarts don't show their contents or follow the rail's slope.
- Items drawn by code (chests, beds, banners, shields, heads) show a flat
  texture in the hand; the hurt camera tilt; the off hand.
- The active conduit's cage, eye and wind; decorated pot wobble; the enchanting
  table's page flips use their own random numbers, not vanilla's.

## Decisions

- **Ports, not lookalikes.** Every formula above was checked against the 1.20.4 bytecode;
  where vanilla has odd behaviour (the AO diagonal fallback, the lightmap's half-texel
  sampling) it is copied.
- **Tables come from the game at development time** (render flags, face shapes, render
  layers, entity sizes), like the earlier physics data; no game code ships.
- **Speed comes from data layout and culling**, not from drawing less than vanilla: the same
  faces, light and fog reach the screen.
