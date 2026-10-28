# Step 2: World

Date: 2026-10-28. Tested on a Windows 11 PC (i7-12650H, release build) against a local vanilla
1.20.4 server. Nothing was run on an iPad.

## What works (tested)

| Area | Evidence |
|---|---|
| Block-state registry | Generated from the 1.20.4 data generator report (`blocks.json`) by `crates/world/examples/gen_registry.rs`: 1,058 blocks, 26,644 states, 110 properties. The generator verifies every state id. A unit test round-trips all 26,644 states through name + properties. |
| Paletted containers | Single, indirect (4–8 bits for blocks, 1–3 for biomes) and direct (15 bits for blocks, 6 for biomes) read, write, get and set, including palette growth through every width. Malformed data is rejected. |
| Chunk parsing | Sections, biomes, heightmaps, block entities, and sky/block light masks and arrays. |
| **Ground truth** | Two chunks decoded from captured network packets, compared block by block with the same chunks in the vanilla server's save file (Anvil format, where block states are stored by *name*). Chunk (5,−2): all 98,304 blocks checked, 1 difference. Chunk (7,−1): 1 difference. Biomes have a consistent mapping, and every light array saved on disk matches byte for byte. The two differences are real world changes in the 30 s between capture and save: an amethyst bud grew, and a floating clay block was removed. The test lists them exactly, so any other difference fails. |
| Live updates against vanilla | `setblock` (Block Update) and `fill` (Update Section Blocks) commands on the server were reflected in the client's world with the correct state, e.g. `oak_stairs[facing=east,half=top,shape=straight,waterlogged=false]` |
| Chunk storage | Load, query, unload on Unload Chunk, eviction outside view distance + 3 on Set Center Chunk, reset on respawn or dimension change, dirty-chunk list for remeshing (step 3) |
| Dimension shapes | min_y and height per dimension type, plus biome bit width, read from the registry codec |

Tests: **60 in total, all passing** (13 new in `mc-world`).

## Measurements (desktop, release, vanilla server, view distance 8)

| | |
|---|---|
| chunks received / parsed | 313 / 313, 0 failures |
| parse time per chunk | **avg 0.155 ms**, max 0.50 ms (313 chunks ≈ 49 ms total) |
| world memory for 313 chunks | **15.7 MiB** (~51 KiB per chunk; sky light arrays dominate at 2 KiB per section) |
| block updates applied in 30 s | 344 |

iPad: not measured. A-series single-core speed is comparable to this PC, so parsing should stay
well under 1 ms per chunk, but that is an estimate. Memory is the thing to watch. If needed, light
can be stored only for sections that will actually be meshed (planned for step 3).

## Stubbed or left out

- **Chunk Biomes (0x0E)** and **Block Entity Data (0x07)** updates aren't applied yet (biomes only
  change through commands; block entities matter for signs and chests in step 5).
- **Fluid states and block properties for rendering** (opacity, shape) aren't in `blocks.json`.
  They'll come from the block models in the user's jar (step 3).
- Heightmaps are kept as raw NBT, not decoded.
- No client-side light engine: the client uses the server's light data, as vanilla does for
  network chunks. Recomputing light after local block changes is step 4/5.

## Decisions

- **The registry is generated source, committed** (`src/blocks_generated.rs`, 114 KB). It holds
  block and property names and state ids, which are game facts rather than assets. To regenerate
  for another version, run the data generator from that version's server jar and then run
  `gen_registry`.
- The report lists properties alphabetically, but states are numbered in definition order (the
  chest is the first block where they differ). The generator recovers each property's stride from
  the state ids instead of trusting the report's order.
- **In-memory format = wire format** (packed palette plus longs), about 4× smaller than one `u16`
  per block. Meshing unpacks one section at a time with `PalettedContainer::unpack_into`.
- Sky light where a section has no data follows vanilla: take the nearest lit section above, or
  15 above all of them.
