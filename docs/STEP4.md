# Step 4: Input and movement

Date: 2026-10-28. Tested on a Windows 11 PC (i7-12650H, release build) against a local vanilla
1.20.4 server. **The touch controls and the iPad hardware keyboard were not run on an iPad.**
Their logic is unit-tested, and the iOS build compiles and links in CI (run 40712299210), but
nobody has touched them yet.

## What works (tested)

| Area | Evidence |
|---|---|
| Vanilla collision data | `tools/extract-physics` boots the game's registries from a Mojang-named 1.20.4 jar (one Fabric Loom had cached on this PC) and writes `crates/world/src/physics.bin`. It holds collision and outline shapes as vanilla voxel grids plus their boxes (760 distinct shapes), fluid levels, sturdy faces, flags, and per-block friction, speed and jump factors, hardness and model offsets, for all 26,644 states and 1,058 blocks. Tests check slabs, fences (1.5 high), soul sand, ice, honey, waterlogged slabs and the offset seed. |
| Movement physics (`mc-physics`) | A port of the 1.20.4 client tick, reading the vanilla bytecode where the order mattered: `LocalPlayer.aiStep` → `LivingEntity.travel` → `Entity.move`, `VoxelShape.collideX` with its epsilons and early return, the `BlockCollisions` cell walk, step-up (0.6), supporting-block lookup, friction, the sneak edge back-off, fluids with flow pushing, swimming, climbing (including the trapdoor-over-ladder rule), cobwebs, berry bushes, powder snow, honey sliding, bubble columns, slime and bed bounce, sprint (double-tap or key) and flight toggles, poses, the table-based `Mth.sin`, and vanilla's float/double conversions. |
| Vanilla numbers | Unit tests: walking 4.317 m/s, sprinting 5.612, sneaking 1.295, jump apex 1.2522 blocks, first falling tick −0.0784, stepping onto slabs but not walls, stopping at ledges while sneaking, creative double-jump flight, packet order (Pos/PosRot/Rot/OnGround, sprint and sneak commands, the 20-tick idle position). |
| **Against the vanilla server** | About 24 s of scripted play: sprinting, sprint-jumping off a mountain, an ~80-block fall into a lake, swimming, strafing, sneaking, jumping out of water. The server logged **no "moved wrongly" and no "moved too quickly"**. That check reruns our movement on the server and flags differences over 0.0625 blocks. |
| Server correction | Synchronize Player Position is applied as vanilla does it (relative axes keep their velocity, absolute ones zero it), then confirmed and answered with Pos+Rot. Set Entity Velocity, abilities, game mode and the movement-speed attribute are applied as well; the attribute replaces the client's own sprint modifier, as in vanilla. |
| Crosshair target | `Entity.pick` → `BlockGetter.clip` with vanilla's traversal and face selection on outline shapes (4.5 blocks in survival, 5 in creative). The outline is drawn in vanilla's black at 40 % opacity, 2.5 px wide (wider on screens over 1920 px), between the opaque and translucent layers. |
| Breaking and placing | Vanilla's `MultiPlayerGameMode` logic: creative breaks instantly with a 5-tick delay; survival accumulates dig progress per tick and sends start, abort and finish with sequence numbers; the block is removed locally before the server confirms. Right-click sends Use Item On; arm swings are sent as vanilla does. **Tested on the server:** holding attack broke a block, and right-click placed dirt from the hotbar. `/execute if block` confirmed both positions afterwards. |
| Desktop input | WASD by physical key (so it works with a Russian layout too), space, left shift, left ctrl; captured mouse with raw motion at vanilla's default 0.15° per pixel; left and right buttons for attack and use (held buttons repeat like vanilla); F3. Scripted tests use `keydown`/`keyup`/`look`/`press`/`release`/`log`. |
| Touch controls (logic only) | `mc-input`, all unit-tested: a joystick bottom-left with analog movement and sprint when pushed to the rim while pointing forward; jump bottom-right; a sneak toggle above it; dragging anywhere else turns the camera (0.5° per GUI pixel); a **tap** (< 0.25 s, < 5 GUI px of movement) breaks; a **long press** (0.4 s held still) places; multi-touch. A tap in survival keeps digging the tapped block until it breaks or the crosshair leaves it. On-screen **F3**, **Chat** and **II** (pause) buttons sit top-right. |

Tests: **all passing** (new ones in `mc-physics`, `mc-input`, `mc-world` physics data, and
protocol round trips for the new packets).

## Measurements (desktop, release)

| | |
|---|---|
| one movement tick, sprint-jumping over real terrain | **25 µs** (20 per second ≈ 0.5 ms of CPU per second) |
| frame time while walking at render distance 8 | 3.5–4.2 ms average (unchanged from step 3) |
| physics data decode at first use | one-time; `physics.bin` is 383 KB |

**iPad: not measured.**

## Stubbed or left out (differences from vanilla)

- **Effects and enchantments**: Speed, Jump Boost, Slow Falling, Levitation, Dolphin's Grace,
  Depth Strider, Soul Speed and Swift Sneak aren't applied (the client doesn't track status
  effects yet). The server's attribute updates are applied, so Speed from a server-side
  attribute modifier works.
- **Elytra, riding (boats, horses, minecarts), auto-jump, slowdown while using an item.**
- **Entity collisions** (boats, shulkers) and **the world border**.
- **Scaffolding and powder snow** use the collision shape for an empty context: you fall
  through scaffolding instead of standing on it, and leather boots don't let you walk on
  powder snow.
- **Interaction shapes** (`getInteractionShape`, e.g. cauldrons, composters) don't override
  the hit face.
- **Outlines** draw every box's edges; vanilla merges a shape's boxes first, so stairs show
  one extra line.
- **No inventory yet** (step 5): dig speed is the bare-hand speed. That is never faster than
  the server allows, but slower with a tool. Right-click with nothing targeted sends nothing,
  since vanilla only sends Use Item for a non-empty hand.
- **Block-change acknowledgements** are ignored: server corrections apply immediately instead
  of waiting for the acknowledged sequence, so a rejected break can flicker.
- No crack overlay, digging particles or sounds.

## Server behaviour worth knowing

The vanilla server logs "moved too quickly" once or twice right after a console `/tp` of more
than 10 blocks, and at login when the saved position is far from spawn. The 1.20.4 bytecode
explains it: the teleport-confirm handler resets `lastGood` but not `firstGood`, which that
check uses. A vanilla client sends exactly the same packets here, so this is not something
the client can fix.

## Decisions

- **Collision data is extracted, not hand-written.** Vanilla defines shapes in Java code for
  hundreds of block classes. Booting the game's own registries once, on the developer's
  machine, gives exact shapes; the app ships only the numbers.
- **The joystick is analog**: keyboard impulses are −1/0/1, the joystick gives values in
  between. Sprinting still needs vanilla's ≥ 0.8 forward impulse.
- **Physics runs in the app's frame loop at a fixed 20 Hz** (at most 10 ticks per frame, like
  vanilla), and the camera interpolates between ticks. The camera turns every frame, as
  vanilla's mouse handling does.
- **The session no longer moves the player** when the app simulates it
  (`SessionConfig::app_moves_player`). The command-line client keeps the old behaviour.
