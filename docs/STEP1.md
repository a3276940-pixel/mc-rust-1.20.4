# Step 1: Protocol

Date: 2026-10-28. Everything below marked **tested** was run on a Windows 11 PC
(i7-12650H, Rust 1.89). Nothing was run on an iPad or a Mac.

## What works (tested)

| Area | Evidence |
|---|---|
| Handshake, status (server list ping) | `mcc status` against vanilla 1.20.4 and MCHPRS; mock-server test |
| Login, offline mode | Joined vanilla 1.20.4 and MCHPRS. The offline UUID matches the one the vanilla server assigns (`Notch` → `b50ad385-…`) |
| Compression | Vanilla threshold 256 and MCHPRS 256; mock tests at 64 and 256; frame tests incl. oversize rejection |
| Encryption (RSA PKCS#1 v1.5 + AES-128-CFB8) | Against a real **online-mode** vanilla server: the server accepted our encrypted secret and verify token, and we decrypted its encrypted kick (`unverified_username`, expected with no account). NIST CFB8 vector, OpenSSL RSA vector, mock server with a real key |
| Online-mode session join request | Server hash matches the known Minecraft vectors (`Notch`, `jeb_`, `simon`); the mock test checks the exact JSON sent to the session server |
| Configuration state | Client info + brand, registry codec (dimension heights extracted for step 2), feature flags, tags, keep-alive, ping, resource packs, finish |
| Play state: join and stay connected | Login, teleport confirm + position echo, chunk batch acks, keep-alive, ping/pong, position reminder every 20 ticks, system chat, disconnect, server-initiated reconfiguration (mock) |
| Unknown packets logged, never fatal | Each unknown id is logged once with its name and counted; a malformed known packet is logged as a decode error and skipped |
| 10-minute stay-connected soak on vanilla | See measurements below |

### Tests: 47, all passing (`cargo test --workspace`)

- **Protocol round-trip tests** for every packet struct in every state (encode → decode → equal, no trailing bytes)
- VarInt/VarLong/position vectors from the protocol docs; NBT round-trip, modified UTF-8 vs Java, hostile-length rejection; JSON
- Crypto: SHA-1/MD5 standard vectors, Minecraft digest vectors, NIST CFB8, an OpenSSL-generated RSA vector, offline UUID
- **Captured chunk packets** (`testdata/`, from vanilla 1.20.4 and MCHPRS): the envelope (heightmaps NBT, section data, block entities, light masks/arrays) parses exactly to the last byte. Decoding the paletted sections is step 2.
- 5 end-to-end tests against an in-process fake server: plain, encrypted+compressed, online join hash, status, login kick
- FFI: error path and UTF-8-safe truncation

## Measurements (desktop, release build)

| | vanilla 1.20.4 (localhost, view distance 8) | MCHPRS (localhost) |
|---|---|---|
| connect → in world (Login play) | 46–245 ms | 9 ms |
| first chunk | 102–527 ms | 70 ms |
| chunks at view distance 8 | 313 | 289 |
| 10-minute soak | 415,381 packets in, 655 out, 7.0 MiB on the wire, 39/39 keep-alives, 0 decode errors | — (40 s run: 3/3 keep-alives, 0 errors) |
| client memory over the 10 min | working set 6.4–6.6 MB, private 1.5 MB, flat | — |
| client CPU over the 10 min | 0.69 s total (~0.1 % of one core) | — |

Codec hot path (`cargo run --release -p mc-protocol --example bench`, captured 60 KiB chunk):
CFB8 decrypt 65 MiB/s; full frame decode (AES + zlib) 206 MiB/s decompressed, **0.29 ms per chunk packet**.
A full view-distance-8 load (≈15 MiB raw) therefore costs about 75 ms of single-core CPU on this PC.

Caveat: chunk bodies are not stored yet (step 2), so the memory figure covers the protocol layer only.
Frame time and thermals don't apply until rendering exists (step 3).

## Not tested (needs hardware or accounts I don't have)

- **Anything on iPad.** The `.ipa` build script and the Objective-C shell have not been compiled here
  (that needs macOS). The first GitHub Actions run is the first real compile. If it fails, send me
  the log.
- iOS memory, thermals, and AES speed on the A-series chip.
- Online-mode login with a real Microsoft account (see below).
- Servers other than vanilla and MCHPRS, e.g. FerrumC/Horizon or proxies like Velocity/BungeeCord.

## Stubbed or deliberately left out

- **Microsoft sign-in: not implemented.** Minecraft's auth services aren't reachable from the
  user's network. The shared account file shows the launcher ending up with an offline-style
  profile UUID (MD5 of `OfflinePlayer:<name>`). Offline mode is the main path. `Account::Online`
  accepts a token obtained elsewhere, and the join request goes through `Platform::http()`. Neither
  the desktop nor the iOS platform provides an HTTPS client yet, so online servers currently fail
  with a clear message.
- **Resource packs:** optional packs are declined. For forced packs the client reports success
  without applying them, so the server doesn't kick us. They'll be loaded in step 3.
- **Chat sending, chat signing (Player Session), player chat (0x37):** step 5. Incoming system chat
  is shown as plain text, with translation keys left as keys (no language file yet).
- **SRV records** (`_minecraft._tcp`) are not resolved. Use `host:port`.
- **Physics:** the player hovers where the server put it and reports `on_ground=true` once a
  second, so an idle client isn't flagged for flying. Real movement is step 4.
- **Death:** the desktop and iOS front-ends auto-respawn.

## Decisions (simplest option, documented)

- **Threads, not async:** one network thread per session reads with a 50 ms timeout and runs the
  20 Hz tick. Writes go through a mutex-guarded writer, so the game thread can send movement
  without waiting on the reader.
- **iOS shell without an Xcode project:** `clang` links `main.m` with `libmcclient.a` straight into
  `Payload/mcrs.app`. That avoids generating `.xcodeproj` files without a Mac. The app is ad-hoc
  signed, and SideStore re-signs it.
- **Chunk batch rate:** reports 32 chunks/tick (the server clamps to 0.01–64). This will be tuned
  against meshing throughput in step 3.
- **Client brand:** `mc-rs`.
- **`--cfg aes_armv8`** for iOS (`.cargo/config.toml`), so AES uses the ARMv8 crypto instructions
  instead of software.

## How to try it yourself

- **Desktop:** `cargo run --release -p mc-desktop -- join <host:port> --name <you> -v`
- **iPad:** push the repo to GitHub, download the `mcrs-ipa` artifact from the Actions run, install
  it with SideStore, then enter your server and tap **Join**. The log should show `logged in`,
  `joined`, `teleported`, and keep-alives continuing.
