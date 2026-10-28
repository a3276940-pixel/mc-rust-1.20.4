# extract-physics

Regenerates `crates/world/src/physics.bin`: per-state collision and outline shapes (vanilla's
voxel grids and their boxes), fluid levels, sturdy faces and flags, and per-block friction,
speed and jump factors, hardness and model offsets. Vanilla defines these in Java code, not in
the data reports or the client jar's models, so they're read by booting the game's registries.

This runs on a developer machine only. The output is a table of numbers (game facts, like the
generated block registry). No game code is shipped or downloaded by the app.

Inputs:

- a Mojang-named 1.20.4 game jar, e.g. the one Fabric Loom caches at
  `~/.gradle/caches/fabric-loom/minecraftMaven/net/minecraft/minecraft-merged/1.20.4-loom.mappings.1_20_4.layered+hash.2198-v2/`;
- the server's libraries (`libraries/` next to an unpacked 1.20.4 `server.jar`).

```bash
J=<named jar>; L=$(find <server dir>/libraries -name '*.jar' | tr '\n' ';')
javac -cp "$J;$L" -d out tools/extract-physics/ExtractPhysics.java
java -cp "out;$J;$L" ExtractPhysics crates/world/src/physics.bin
```

On Linux/macOS use `:` instead of `;` as the classpath separator.
