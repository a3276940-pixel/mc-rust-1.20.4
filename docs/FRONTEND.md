# Front end: vanilla-style menus

Date: 2026-10-28. Requested between steps 2 and 3. It brings in part of step 3's
infrastructure (wgpu, reading textures from the user's jar) but no world rendering yet.

Everything visible is read at runtime from the user's own files: the 1.20.4 client jar
(textures, font, `en_us.json`, splashes) and, if present, `.minecraft/assets` (the real
title panorama, which the jar ships only as 1×1 placeholders). Nothing from Mojang is in this
repository.

## What works (tested on Windows; screenshots rendered offscreen through the real UI)

| Screen | Status |
|---|---|
| Title | Rotating panorama (from `.minecraft/assets` when available, dirt otherwise), logo + edition strip, pulsing rotated splash, vanilla button layout. Singleplayer and Realms are greyed out (no integrated server) |
| Multiplayer | `servers.dat` in vanilla's format, live status pings with ping bars, "Pinging…" animation, unreachable/incompatible icons, server favicons, selection, double-click to join, keyboard up/down/enter, scrolling |
| Add / Edit server, Delete confirmation, Direct Connection | Text fields with cursor, Tab/Enter/Backspace/Delete/arrows, Unicode input (Cyrillic tested) |
| Options | Username for offline mode (validated) |
| Connecting / Loading terrain / Disconnected | Vanilla flow and strings; kick reasons are translated from the jar (e.g. "Failed to verify username!") |
| In game | Sky colour placeholder, crosshair, F3-style info (position, block underfoot, chunks, world memory), chat with vanilla fading, chat input (T or Enter), pause menu (Esc), disconnect |
| Chat | Sending messages and commands (unsigned, works on offline-mode servers). Player chat, disguised chat and system chat are displayed using the server's chat types and the jar's language strings. Round trip tested on vanilla 1.20.4, including Cyrillic |

Driving the UI by script (`mc-rs --screenshot out.png --script "click X Y; type …; key enter; wait MS"`)
exercised: opening Multiplayer, adding three servers via the Add Server screen, saving
`servers.dat`, pinging vanilla, MCHPRS and a dead address, double-click joining vanilla, sending
chat and a command, the pause menu, and a failed connection.

Frame cost (offscreen, RTX 3060 laptop, release): 5–8 ms at 854×480, 17 ms at 2732×2048
(iPad Pro resolution). That is a cold single frame including readback, not a steady-state
measurement.

## iOS

The shell (`ios/main.m`) is now a full-screen `CAMetalLayer` view driven by `CADisplayLink`:
- touches are forwarded as taps and moves;
- the on-screen keyboard appears while a Rust text field has focus (`UIKeyInput`);
- hardware keyboard Esc and arrow keys are supported;
- if no jar is in the app's Documents folder, a native screen offers **Import Minecraft 1.20.4 jar…**
  through the Files picker. The jar can also be copied to *Files › On My iPad › mc-rs*.

An optional `assets/` folder next to the jar (a copy of `.minecraft/assets` with `indexes/12.json`)
enables the real panorama on iPad.

**Not tested: anything on an iPad.** CI compiles and links the shell and the Metal path. The
first run on a device is the real test, and Metal surface creation from the layer is the most
likely thing to need a fix. On-screen "Chat" and "II" (pause) buttons are added in game on
touch devices, since there is no T or Esc key. Quit is disabled on iOS, where apps must not
exit themselves.

## Not done yet

- Options beyond the username (video, controls, language): other languages aren't in the jar
  (vanilla downloads them).
- Sounds (button clicks).
- Death screen: the client respawns automatically.
- Text colours from JSON/NBT components (MOTD and chat colours come only from § codes).
- Tooltips, the language/accessibility icon buttons, and the copyright line (intentionally
  omitted: this isn't a Mojang product).

## New dependencies

| crate | used by | why |
|---|---|---|
| `wgpu` 23 | render, desktop, ffi | GPU abstraction (Metal on iOS, DX12/Vulkan on desktop); required by the brief |
| `winit` 0.30 (no default features; `rwh_06`, `x11`) | desktop only | window and input for the debug build; iOS uses its own UIKit shell |

The zip reader, PNG decoder/encoder, font, language and base64 code are written in-house.
