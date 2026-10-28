# Step 5: Gameplay

Date: 2026-10-28. Tested on a Windows 11 PC (release build) against a local vanilla 1.20.4
server. **Nothing was run on an iPad.** The iOS build compiles in CI.

## What works (tested)

| Area | Evidence |
|---|---|
| Inventory | Set Container Content and Set Container Slot (1.20.4 slots with NBT) fill the player's 46-slot inventory; Set Held Item works both ways. The item registry (1,312 items) and entity-type registry (126) are generated from the data generator report (`examples/gen_names.rs`). |
| Hotbar | Vanilla's sprites and layout from the jar: the hotbar, the selection frame, item counts, hearts, food, and the experience-bar background in survival; only the hotbar in creative; nothing in spectator. Select a slot with the 1–9 keys, the scroll wheel, or by tapping the hotbar. The server is told on the next tick, as `ensureHasSentCarriedItem` does. **Tested:** after `/give`, the hotbar showed the items with their counts; selecting slot 3 and right-clicking a block placed cobblestone there (`/execute if block` confirmed it). |
| Item icons | Built from the user's jar and rendered once per item on the CPU. Flat items composite their layer textures (leather gets its brown tint). Block items are drawn in 3D with their model's `display.gui` pose and a depth buffer, with grass and foliage tints (grass block, stairs, fences, crafting table, furnace and others checked by eye against vanilla). Items drawn by code (chests, beds, banners, shields, heads) show their particle texture instead. |
| Breaking and placing | See [STEP4.md](STEP4.md): creative and survival digging, Use Item On, prediction, sequence numbers. |
| Entities | Spawn, Remove, relative and absolute moves, and head rotation are tracked as vanilla's client does: 3-step interpolation (`lerpTo`), the body turning towards the movement and staying within 50° of the head (`tickHeadTurn`), and the walk animation (`WalkAnimationState`). |
| Entity models | The geometry of 56 vanilla model layers (part pivots, rotations, polygons with UVs) is extracted from the game by `tools/extract-physics/ExtractModels.java` into `crates/mesh/src/entity_models.bin` (380 KB). Models are posed like `LivingEntityRenderer` (body yaw, flip, 1.501 offset, render scale) with each family's `setupAnim`: head look; humanoid arm and leg swing; zombie arms held forward with the bob; quadruped and chicken legs; spider leg splay and scuttle. They use vanilla's level diffuse lighting and the light level where the entity stands, with alpha-cutout textures from the jar. **Tested:** a husk, creeper, cow, pig, sheep, chicken, villager, spider and skeleton summoned on the server all render with the right model, texture and facing. A test checks that a zombie is just under 2 blocks tall and that a pig faces south at yaw 0. |
| Players | Other players spawn as entities (1.20.2+) with vanilla's default skin for their UUID (`DefaultPlayerSkin`: 18 skins, slim or wide model, order checked against the game's bytecode), which is what an offline-mode server gives everyone. |
| Chat | Done earlier (see [FRONTEND.md](FRONTEND.md)): sending and receiving, including Cyrillic, with chat types and translations. |

Tests: **117 passing** across the workspace.

## Stubbed or left out

- **The inventory screen** (E): no container GUI, crafting, or moving items between slots.
  Only the hotbar is shown and selectable. Chests and other containers don't open a screen.
- **Held item and arm swing** aren't drawn in first person.
- **Entity coverage**: 55 types have models (the common mobs, players and the armor stand).
  Others are invisible: item entities and experience orbs (they need entity metadata),
  minecarts, boats, projectiles, paintings, item frames, falling blocks, the ender dragon,
  wither, warden and more.
- **No entity metadata** (Set Entity Data) yet, so there are no baby mobs, sheep colours or
  wool (sheep look shorn), creeper swelling, sneaking poses for other players, villager
  professions, armour, held items, or name tags.
- No hurt flash, death animation, attack swings, entity shadows, or player skins downloaded
  from a skin server (offline-mode servers have none anyway).
- **Hearts** don't shake at low health or bounce while regenerating; armour points, air
  bubbles, the experience level and the boss bar aren't drawn.
- **Status effects** don't affect movement (see STEP4).

## Measurements

| | |
|---|---|
| item icon (3D block, 64×64) | rendered once on first sight, typically well under a millisecond |
| entity posing | CPU-side, a few hundred triangles per mob; nine mobs added no measurable frame time on the desktop build |

**iPad: not measured.**

## Decisions

- **Entity geometry is extracted, not hand-written**, for the same reason as collision shapes:
  vanilla defines models in Java code. The textures come from the user's jar at runtime.
- **Item icons are pre-rendered on the CPU** rather than drawn as 3D models every frame. They
  are static in vanilla's inventory anyway, and this keeps the GUI pipeline 2D.
- **Entities are re-posed on the CPU every frame** and uploaded as one vertex buffer. That is
  simple and cheap for tens of mobs; GPU skinning can come later if crowds need it.
