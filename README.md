# mc-rust-1.20.4 (mc-rs)

A Minecraft: Java Edition **1.20.4 (protocol 765)** client in Rust, targeting iPadOS
(`aarch64-apple-ios`, Metal via wgpu) with a Windows/Linux desktop build for debugging.
No Mojang assets or code are bundled: textures, models and sounds are read at runtime from
the user's own 1.20.4 client jar.

**Status: steps 1 (protocol), 2 (world), 3 (rendering), 4 (input and movement) and 5 (gameplay: hotbar, breaking and placing, entities, chat) done and verified on the desktop build, plus vanilla-style menus and vanilla's graphics (smooth lighting, lightmap, mipmaps, sky and End sky, clouds, weather and lightning, fog, block entities with sign text, the first-person hand and held items, view bobbing, entity shadows, dropped items, XP orbs, boats and minecarts, sorted translucency) with occlusion culling. Not yet run on an iPad.** See
[docs/STEP1.md](docs/STEP1.md), [docs/STEP2.md](docs/STEP2.md), [docs/STEP3.md](docs/STEP3.md), [docs/STEP4.md](docs/STEP4.md), [docs/STEP5.md](docs/STEP5.md), [docs/GRAPHICS.md](docs/GRAPHICS.md) and [docs/FRONTEND.md](docs/FRONTEND.md) for what
works, what is stubbed, and measurements.

## Layout

| crate | role | platform code? |
|---|---|---|
| `crates/protocol` (`mc-protocol`) | VarInt/types, NBT, JSON, text components, SHA-1/MD5/RSA/AES-CFB8, framing, packets for all 5 states | no |
| `crates/world` (`mc-world`) | block-state registry (generated from the data generator report), paletted containers, chunk parsing, chunk store | no |
| `crates/platform` (`mc-platform`) | traits for logging and HTTPS (`Platform`, `HttpClient`) | traits only |
| `crates/client` (`mc-client`) | connection state machine, login/configuration/play handling, session thread, accounts | no |
| `crates/assets` (`mc-assets`) | reads the user's jar at runtime: zip, PNG, bitmap font, language, splashes | no |
| `crates/mesh` (`mc-mesh`) | block models and atlas from the jar (mipmaps, animations), section meshing (smooth lighting, culling, biome blending, fluids, section visibility), item icons, entity models (extracted geometry) and posing | no |
| `crates/physics` (`mc-physics`) | vanilla player movement: voxel collision, step-up, friction, fluids, climbing; crosshair ray | no |
| `crates/input` (`mc-input`) | held keys and touch controls (joystick, buttons, look drag, tap / long press) | no |
| `crates/render` (`mc-render`) | wgpu renderer: world pass (pooled section buffers, lightmap, fog, occlusion and frustum culling), sky and clouds, GUI quads, title panorama, offscreen screenshots | no |
| `crates/app` (`mc-app`) | vanilla-style screens, server list, connection flow; shared by desktop and iOS | no |
| `crates/desktop` (`mc-rs`, `mcc`) | winit window and headless debug CLI for Windows/Linux | desktop impl |
| `crates/ffi` (`libmcclient.a`) | C ABI over `mc-client` for the iOS shell | — |
| `ios/` | Objective-C shell: CAMetalLayer view, touch, keyboard, jar import; `build-ipa.sh` | iOS impl |
| `testdata/` | captured chunk packets (vanilla 1.20.4 and MCHPRS) | — |

`tools/extract-physics` and `tools/packet-ids` are developer tools that read facts from a game jar on the developer's machine; their output is committed.

## Dependencies (and why)

| crate | used by | why not hand-written |
|---|---|---|
| `aes` 0.8 | protocol | constant-time AES with hardware instructions (AES-NI, ARMv8); CFB8 itself is ours |
| `miniz_oxide` 0.8 | protocol | zlib in pure Rust, so no C toolchain for iOS |
| `getrandom` 0.2 | protocol | OS randomness for the shared secret and RSA padding (`SecRandomCopyBytes` on iOS) |
| `wgpu` 23 | render, desktop, ffi | GPU abstraction: Metal on iOS, DX12/Vulkan on desktop (required by the brief) |
| `winit` 0.30 | desktop only | window and input for the debug build; iOS uses its own UIKit shell |

Written in-house: NBT (incl. modified UTF-8), JSON, SHA-1, MD5, RSA public-key encryption with
PKCS#1 v1.5 padding, DER/SPKI parsing, framing, packets. The threading model is plain `std` threads
(no tokio).

## Build and test (desktop)

```bash
cargo test --workspace
```

```bash
cargo run --release -p mc-desktop --bin mc-rs
```

The window finds `%APPDATA%\.minecraft\versions\1.20.4\1.20.4.jar` automatically (or pass `--jar PATH`).

Headless debug client:

```bash
cargo run --release -p mc-desktop --bin mcc -- status 127.0.0.1:25565
```

```bash
cargo run --release -p mc-desktop --bin mcc -- join 127.0.0.1:25565 --name Steve --seconds 60 -v
```

`--dump-chunks DIR` writes raw Chunk Data packets (used to make `testdata/`).

On Windows, a deep checkout path can exceed the MSVC linker's path limit (LNK1104). Set
`CARGO_TARGET_DIR` to a short path such as `C:\t\mcrs` if that happens.

## iOS build (GitHub Actions, no Mac needed)

Push to GitHub. The `ios` job in `.github/workflows/ci.yml` runs `ios/build-ipa.sh` on a
`macos-14` runner and uploads **`mcrs-ipa`** (an unsigned `mcrs.ipa`) as a workflow artifact.
Download it on the iPad and install it with SideStore, which re-signs it.

On first launch the app asks for your 1.20.4 client jar (Files picker), then shows the vanilla-style
menus. iOS asks for local-network permission on first connect to a LAN server.
