# Payphone City: implementation plan

A living document. Tick boxes as work lands, add a dated line to the
**progress log**, and record every non-obvious choice in the **decision log**
(newest first). When a milestone's exit criterion is met, say so in the log.

**Status (2026-12-20):**
- **Complete:** M0–M3 (except a Safari check of the web build), M5 (living city), M6 (combat, police, services), and M6b (DOSBox-X measurements; boats, RC car, helicopter, and gang roles deferred to M7).
- **Nearly complete:** M4 (vehicles — only `vehruler.c` cross-check and original train path-table comparison remain).
- **In progress:**
  - **M7 (Mission VM & HUD):** HUD is complete; VM runs **all 129** used commands (**100%** of lines) and reads **all 50** declaration kinds (**100%** of lines). Gang roles are settled (2026-12-12). Next: partial-behaviour polish (Phase 5), mission-only specials, and full chapter playthrough scripts. Coverage means a handler exists, not that behaviour matches the original.
  - **M8 (Front end, audio, saves):** Launcher menu, title/player/chapter menus, Esc pause menu with interactive satellite City Map and full keybinding/controls screen, front-end & in-game SFX (including footsteps and convertible radio bleed), clock-based radio, web audio unlock, SQLite career saves, and quicksave/quickload/mission-autosave checkpoints are done. Remaining: cheats, language select, high-score table UI, attract demos (`.REP`), and Krishna spawn-rate timing.
  - **M12 (Polish & release):** Static web deploy (GitHub Pages + Vercel), cross-platform release workflow with macOS `.app`/`.dmg`, key rebinding, modern controls + mouse support, and twin-stick gamepad + rumble (`gilrs` + Web Gamepad API) are in place.
  - **Bundled campaign (Windy City):** First playable version of the original, freely licensed Chicago-inspired campaign (`campaigns/windy_city/`) is in place and launches directly from the launcher (`--game windy`).
- **In progress (2026-12-21):** M11 London compatibility. All five campaign chapters pass the local checkpoint smoke test. Mission playthroughs remain open.
- **Not started:** M9 (FMV / SMK2), M10 (HD remaster layer).

## Goal

A Rust game engine reimplementation of the 1997 _Grand Theft Auto_ engine,
running natively on desktop (macOS, Windows, Linux) and in the browser
(WebGL2), with optional HD art. It has two goals:

1. **Source port of the original games:** play the 1997 _Grand Theft Auto_
   (NYC, SANB, MIAMI) and its _London 1969_ and _London
   1961_ mission packs from **the user's own copy of the original data**. It
   ports **Carnage3D**'s data and rendering knowledge and **AmiGTA1**'s
   deterministic simulation, mission VM and HUD to Rust and wgpu, and adds
   CD-audio radio, saves/checkpoints, HD art and video, and the whole game
   rather than its first jobs.
2. **Bundled freely licensed campaign:** ship **Windy City**
   (`campaigns/windy_city/`), an original, freely licensed set of game assets,
   audio, radio music, and missions set in a new Chicago-inspired city so the
   engine is immediately playable out of the box with no third-party game files.

In scope: the base game (NYC, SANB, MIAMI), London 1969
and 1961, the bundled Windy City campaign, the FMV intro, HD visual polish,
and a port of the hdtex upscaling pipeline. Out of scope: multiplayer, though
the deterministic sim keeps the door open.

### Setting up the data

Copy `ppc.local.toml.example` to `ppc.local.toml` and point `data` at the
folder that contains `GTADATA/`. Alternatively set `PPC_DATA` or pass
`--data`. Never commit the path or the data.

## Reference projects and what they give us

**Carnage3D** (sibling checkout `../carnage3d`, ~39k lines C++, MIT © 2019 jericho)

- Strengths:
  - Data loaders: `src/GameMapManager.cpp` (CMP), `src/StyleData.cpp` (G24 only), `src/GameTextsManager.cpp` (FXT), `src/Font.cpp`, `src/AudioSampleArchive.cpp`. Structs are in `src/GameDefs.h`.
  - Palette-indexed renderer: `src/GameMapHelpers.cpp` (`BuildMapMesh`, slopes 1–44, lid rotation and flips), `src/MapRenderer.cpp` (22×22-block chunks), `gamedata/shaders/*.glsl`.
  - Perspective follow camera: `src/FollowCameraController.cpp`.
  - Hand-authored entity metadata: `gamedata/entities/{gta_objects,ped_animations,pedestrians,weapons}.json`.
- Gaps:
  - No `MISSION.INI` parsing and no missions.
  - Route data is skipped; AI driving is stubbed.
  - Car handling ignores the style file's physics.
  - Box2D multi-level collision is a hack.
  - No police, no trains, no front end, no radio.
- Its `web/*.data` bundles demo game data. Do not copy it.

**AmiGTA1** (sibling checkout `../AmiGTA1`, ~38k lines of portable game-logic C, MIT)

- What it covers:
  - Behaviour derived from the original.
  - `.GRY` v325 only (`native/gta_style.c`).
  - Every gameplay system: traffic, police, peds, weapons, trains, services and the mission VM (`gta_script.c`, `gta_script_run.c`).
- Sim units:
  - 16.16 positions at **32 px per block** (the original's lengths halved, inertia quartered).
  - 256-step angles, 0 = north, clockwise.
  - Q14 cosine table (`gta_trig.c`).
- Timing:
  - Base tick `SIM_HZ 50`; the script runs at 25 Hz.
  - Vehicle physics runs at 23.33 Hz via a 7/15 accumulator.
  - Ped timers use `FRAMES(n)=n*3/2`.
  - LCGs with fixed seeds (traffic 12345, peds 777, trains 0x5eed).
- Determinism leaks we must fix:
  - Spawn rings and `GENERAL_ONSCREEN` follow the camera view and zoom.
  - Ticks per frame come from the wall clock.
  - `long` overflow behaves differently between m68k and the host.
- Mission VM:
  - 32 process slots; one command per process per 25 Hz tick.
  - `p2`/`p3` success and failure jumps; `p5` pays the score.
  - The ~70-callback `gta_script_world` table is a clean seam to copy as a trait.
- Mission VM caveats:
  - Unknown commands silently succeed.
  - Only the first job of each level has been played through.
  - The vocabulary docs are private, not in the repo.
  - It was written without the original's interpreter code, and it differs from GTA8.EXE in places. Examples: the rate (25 Hz against the game frame), which commands pay `p5`, where a jump to a missing label goes, and whether `RESET` re-arms triggers (`docs/MISSION_VM.md`). ppc-sim follows GTA8.EXE.
  - Bug: `parse_line` drops the 5th number, which breaks SPECIFIC_DOOR remaps.
- `gta_main.c` is 11k lines: game logic (arrest, cranes, doors and garages, bombs, the jump arc, the arrow, HUD text, the script callbacks) tangled with the platform layer. It needs careful extraction.
- Test harness:
  - `tools/gtadump.c` has about 60 host subcommands: `drive`, `walk`, `scriptrun`, `view` and others.
  - `tools/bin/holecheck.sh` is the render regression.
  - The 117 `tools/scripts/*.txt` input scripts are consumed one order per tick; each header lists the log lines it expects.

**hdtex** (`../in_pursuit_of_greed/tools/hdtex`, the author's own project)

- Real-ESRGAN 4× using the vendored `rrdbnet.py` (MPS on Mac).
- `upscale.py` handles wrap-aware tiling: tiles are upscaled as a 3×3 mosaic and the centre is cropped back out.
- Sprites: transparency is filled before upscaling, then remasked.
- `palette.py` requantizes in Oklab with no dithering and holds back semantic indices.
- `pixelart.py` uses EPX for fonts and index-semantic art.
- `pack.py` writes a split sidecar where any subset loads.
- `roundtrip.py` proves the codecs before anything else is trusted.
- Video uses NGX VSR (NVIDIA only), with ESRGAN as the macOS fallback.

**Game data:** a Director's Cut install (complete). Its location is machine-local (`ppc.local.toml` / `PPC_DATA`).

- `GTADATA/`:
  - Maps and styles: NYC, SANB and MIAMI `.CMP`; STYLE001-003 in both `.GRY` and `.G24`.
  - Script and text: `MISSION.INI` (sections [1],[2],[102],[103],[202],[203] plus multiplayer); FXTs; `.FON`.
  - Front end and briefings: `F_*.RAW/.RAT`, `F_PAL.RAW`; `CUT0-5.RAW/.ACT` with `AUDIO/0-5.WAV` voice-overs.
  - Sound: `AUDIO/LEVEL00x`, `VOCALCOM` and `MISBRIEF` `.SDT/.RAW`.
  - Video, replays and saves: `MOVIE.SMK` (SMK2); `1/102/202.REP` replays; `PLAYER_A.DAT`.
- `GTADATA/UK/`: London (`UK.CMP`, `MC.CMP`, `uke.cmp`, `Style001.g24/.gry`, `MISSUK.INI`, `missuke.ini`/`misse8.ini`, FXTs, `UK.MAP`, `MC.MAP`, `AUDIO/*.PK`, `MOVIE.SMK`).
- `MUSIC/GTA/Track02-11.ogg` and `MUSIC/LONDON/Track02-16.ogg`, each with a `CDAUDIO.DAT` cue sheet.

Toolchain: Rust stable (1.100 at the start), the `wasm32-unknown-unknown` target, Trunk 0.22, Node 24 (for running wasm tests), Apple clang (for the AmiGTA1 oracle).

## Principles

1. **Behaviour comes from AmiGTA1; data and geometry from Carnage3D.** On gameplay, AmiGTA1 wins, except where the original's behaviour has been measured under DOSBox: then the original wins (see Principle 8).
2. **The sim is pure and deterministic.** `ppc-sim` has no floats (`#![deny(clippy::float_arithmetic)]`), no I/O, no clock and no platform crates. It is a function `(state, tick inputs) -> state`. Rendering interpolates between ticks with floats.
3. **Use AmiGTA1's sim units exactly**: 16.16 at 32 px/block, 256-step angles, the Q14 table, the 50 Hz base and its subsystem dividers.
   - The ~38k lines then translate mechanically, with their tuned constants intact.
   - AmiGTA1's host harness can serve as a differential oracle.
   - Conversion to original and render units happens only at the boundaries.
   - Use `i32` with explicit wrapping where AmiGTA1 relies on 32-bit overflow; `i64` for intermediates.
4. **Close AmiGTA1's determinism leaks.**
   - Spawn and despawn rings and on-screen checks use a fixed **logical sim view** sized for the widest supported aspect. They never use the window or render zoom. Widescreen, Retina and HD therefore cannot change gameplay.
   - Wall-clock catch-up lives outside the sim.
   - Replays record `(tick, input)` only.
5. **One codebase, two targets.** Every crate except `ppc-native` compiles for `wasm32-unknown-unknown`. wgpu always uses `Limits::downlevel_webgl2_defaults()`, even on Metal.
6. **Ship no game data, or anything derived from it.** HD packs are generated locally and gitignored, never published. The `.gitignore` denies data extensions, as AmiGTA1's does.
7. **Prove before trusting.**
   - Parse every file.
   - Round-trip the codecs.
   - Headless render holecheck.
   - Replay hashes, native vs wasm.
   - Differential traces against AmiGTA1.
   - Mission opcode coverage.
8. **AmiGTA1 is the floor, not the ceiling; no disassembly of the original game is permitted.** The target is the whole original game, so anything AmiGTA1 lacks or leaves partial is scheduled work (see _Gaps beyond AmiGTA1_). Where AmiGTA1 is silent, establish the original's behaviour before building it, and log the evidence in the decision log. **No disassembly of the original game executables is permitted** — we compute what the original engine does by running it in DOSBox and measuring from screenshots. Permitted evidence sources, in order:
   - the game's own data (FXT strings, MISSION.INI, style tables);
   - Carnage3D's docs;
   - community format and mission docs;
   - running the original `GTADOS` executables in DOSBox and computing behaviour from screenshots.

   Never invent features. For example, AmiGTA1 notes that the original's police send no army or SWAT (`gta_traffic.h:2622`), so we add none unless evidence says otherwise.

## Workspace layout

```
grand-fair-use-auto/
  Cargo.toml  rust-toolchain.toml  .cargo/config.toml
  IMPLEMENTATION_PLAN.md  README.md  LICENSE (MIT)  THIRD-PARTY.md
  crates/
    ppc-fixed/    Fx16 (16.16), Angle256/ang16, Q14 trig, gta_dir16 atan, LCG RNG
    ppc-formats/  pure parsers (&[u8] -> structs): CMP (+routes, nav), GRY v325 + G24 v336,
                  FXT, FON, SDT/RAW, F_*.RAW/RAT, F_PAL, CUT*.RAW/ACT, MISSION.INI,
                  PLAYER_A.DAT, CDAUDIO.DAT, SMK2, REP (probe)
    ppc-assets/   async AssetSource; case-insensitive resolver; dataset detection
                  (GTA / London 69 / London 61 / demo); FsSource + WebSource
    ppc-sim/      map/nav queries, player, peds, vehphys, traffic, police, weapons,
                  pickups, trains, services, marks, score/heat, career, mission VM
                  (+ ScriptWorld trait = AmiGTA1's gta_script_world)
    ppc-render/   wgpu: city mesh chunks, sprite batcher, palette/CLUT/remap in WGSL,
                  HUD/fonts, camera, lights/post, HD textures, video frames
    ppc-audio/    kira: SFX banks, positional mix, engine pitch, radio, voice
    ppc-app/      winit shell + states (boot/frontend/briefing/game), input map,
                  config, SaveStore, egui debug overlay
    ppc-native/   bin (pollster, std::fs, CLI: --data --level --nohd)
    ppc-web/      cdylib + Trunk index.html (folder picker, IndexedDB cache, audio unlock)
    ppc-tool/     CLI: info/dump, export PNG/manifest, headless render + holecheck,
                  run <script> (replay + hashes + expectations), mission coverage, hd pack
  data/entities/  object/ped-anim/ped/weapon metadata adapted from Carnage3D JSON (MIT)
  tools/hdtex/    Python upscaling pipeline adapted from in_pursuit_of_greed
  tools/oracle/   out-of-tree build of AmiGTA1's gtadump + trace patch (differential tests)
  tools/scripts/  input scripts (AmiGTA1 order format) with expected-log headers
  docs/           REFERENCE_MAP.md, FORMATS.md, MISSION_OPCODES.md,
                  PARITY.md (feature ledger: original / AmiGTA1 / PPC status + evidence)
```

Main crates:

- wgpu, winit, glam (render side only), egui + egui-wgpu + egui-winit
- kira (ogg playback)
- web-time, wasm-bindgen(-futures), web-sys, pollster
- serde, toml, serde_json; anyhow, thiserror
- zstd (pure-Rust ruzstd on the web)
- image (tool only)

## Milestones

Each milestone has tasks with checkboxes and an **exit criterion**. Named references are the files to read while porting.

**M0: Scaffold and guardrails**

- [x] git init. `.gitignore`: `target/`, data extensions (`*.cmp *.gry *.g24 *.fxt *.raw *.rat *.sdt *.smk *.rep *.fon *.ogg *.wav`, matched case-insensitively), `ppc.local.toml`, `hd/`, `tools/hdtex/.venv`, `*.pth`, `tools/oracle/build/`.
- [x] LICENSE (MIT). THIRD-PARTY.md: the Carnage3D and AmiGTA1 MIT notices; Real-ESRGAN weights (BSD-3) are downloaded, never committed. README.
- [x] Workspace and crate skeletons. Cargo aliases: `wasm-check`, `data-test`.
- [x] Data path resolution: `--data` flag, then `PPC_DATA`, then `ppc.local.toml`.
- [x] `docs/PARITY.md` seeded from _Gaps beyond AmiGTA1_.
- [x] `ppc-native` opens a winit + wgpu window that clears the screen. `ppc-web` builds with Trunk.
- Exit: `cargo build`, `cargo test` and `cargo wasm-check` are green; a window opens natively and in the browser.

**M1: Formats** (`ppc-formats`, `ppc-tool`)

- [x] CMP v331. Ref: Carnage3D `GameMapManager.cpp`, AmiGTA1 `gta_map.c`. (`ppc_formats::cmp`, notes in `docs/FORMATS.md`)
  - Header; base offsets and column-compressed blocks, validated on load; lookups by `(x, y, z)`.
  - Startup objects, routes (police patrols and roadblock lists, which Carnage3D skips), service bases, districts.
  - All six Director's Cut maps parse. Column (25,18) of NYC matches AmiGTA1's recorded dump.
  - The nav byte grid (`gta_nav.c`) is derived from the map at runtime, not stored, so it moves to M3.
- [x] Style. Ref: AmiGTA1 `gta_style.c` (GRY v325), Carnage3D `StyleData.cpp` (G24 v336). (`ppc_formats::style`, notes in `docs/FORMATS.md`)
  - Tiles, animations, CLUTs and palette indices, remaps.
  - Objects, car info (raw 16.16 physics), sprites, sprite numbers, deltas, HUD "arrow" sprites.
  - All nine style files parse (GTADATA and UK, both formats). Each map names only tiles its style has. Contact sheets of tiles, sprites, remaps and deltas reviewed for STYLE001.
  - GRY lid remaps (AmiGTA1's "unknown_b") are inferred, not yet proven; M2's renderer confirms them.
- [x] FXT (0xBF/0xA6 keys, 195 escape), FON (with its 768-byte palette), SDT/RAW (12-byte LE entries; 8-bit unsigned). (`ppc_formats::{fxt, fon, sdt}`)
  - All 22 FXTs, 191 FONs and 12 sound banks parse. Front-end bank `LEVEL000` is 16-bit, the rest 8-bit (measured).
  - Mono or stereo for LEVEL000, London's two odd front-end samples, and `crimes` duplicate use stay open for M8.
- [x] Front-end images (`F_*`, `F_PAL`, `CUT*.RAW/.ACT`), `PLAYER_A.DAT` (`gta_career.c`), `CDAUDIO.DAT`. Header probes for SMK2 and REP. (`ppc_formats::{screen, career, cue}`)
  - All 140 front-end and briefing files parse; sizes found from the data and confirmed by eye.
  - REP files look like `{tick, input}` change logs (attract mode, M8). London's saves have another layout (M11).
- [x] `MISSION.INI`: sections; typed declarations (5 trailing numbers, fixing AmiGTA1's bug); the command block. Ref: `gta_script.c`, `gta_script_run.c:244`, Carnage3D `docs/ped.txt`. (`ppc_formats::mission`)
  - All four mission files parse, including the `[1003]` header AmiGTA1's reader misses. [1] has 575 declarations and 2116 commands.
  - Names stay strings here; the typed declaration and command tables belong to the VM (M7).
- [x] `ppc-tool info | export {tiles,sprites,fonts,frontend,cuts} | mission {list,dump}`. As built: `info`, `map [--at X,Y]`, `style [--cars]`, `text [--key] [--grep]`, `mission [--section N] [--dump]`, `export <style|font|picture>`.
- [x] Data tests, gated on `PPC_DATA`: parse every file in GTADATA and UK, assert counts (e.g. [1] has 575 declarations and 2116 commands), and write contact-sheet PNGs for review.
  - 11 data tests. Not yet parsed, by design: `UK.MAP`/`MC.MAP`, `UK/AUDIO/*.PK` and London's saves (M11); `.REP` input bits (M8); `MOVIE.SMK` (M9); the `.WAV` voice-overs (standard RIFF, read by the audio crate).
- Exit: the whole Director's Cut set parses, and the exported art looks right. GRY and G24 agree on structure (they do, except where `docs/FORMATS.md` records the differences).

**M2: Static city renderer (native + web)**

- [x] City mesh. Ref: Carnage3D `GameMapHelpers::BuildMapMesh`, `MapRenderer`. (`ppc_render::city_mesh`)
  - Faces, lid rotation and flips, slopes 1–44, flat/transparent faces.
  - 16×16-block chunks (256 / 16 divides evenly; Carnage3D uses 22×22) with frustum culling; neighbouring visible chunks merge into one draw.
  - 12-byte vertices in map pixels. NYC: 138,327 faces, 553,308 vertices. Flat blocks: 11,041, exactly AmiGTA1's count.
- [x] Palette-indexed textures in WGSL via `textureLoad`. (`ppc_render::{style_tables, city}`, `shaders/city.wgsl`)
  - One 2048-wide R8Uint tile atlas instead of a texture array (WebGL2 allows 256 layers; styles have ~400 tiles).
  - RGBA palette texture (8 palettes per row); per-tile palette table for the four lid remaps (Rgba16Uint); animated-tile table (R16Uint), rewritten when a frame changes.
  - GRY and G24 share one path: GRY's palettes are its remap tables applied to its palette.
- [x] Follow camera: perspective, FOV 55°, height zoom, lead-ahead. Free-look debug camera. The egui overlay shows fps, camera position and a block inspector. (`ppc_render::camera`, `ppc_app::{controls, overlay}`)
  - Until M3 brings a player, the camera follows a point panned with the keys. F1 toggles the overlay; F toggles free look.
  - `ppc --screenshot <png>` saves the first frame and quits: a smoke test of the app itself.
- [x] Sprite batcher: instanced quads, height/draw-order sort. (`ppc_render::sprites`, `shaders/sprites.wgsl`)
  - Shelf-packed sprite atlas (NYC's style: 2048×594); car remaps from G24 remap CLUTs or GRY tables.
  - Draws the map's startup objects (render-side until M3 spawns them): all 3,015 in NYC have a sprite.
  - Particles come with effects in M6; they will be instances of the same batcher.
- [x] `ppc-tool render`: headless offscreen PNG. Holecheck: clear to a sentinel colour and count leftover pixels at 8 fixed viewpoints (AmiGTA1 `holecheck.sh`).
  - The sentinel is alpha 0, which no face writes. Options: `--at`, `--height`, `--pitch`, `--yaw`, `--debug faces|flat`, `--time`, `--style`.
- [x] Web: `<input webkitdirectory>` folder picker into a `MemSource`; cache in IndexedDB.
  - The page's script owns the picker and the cache and hands files to Rust (`ppc_add_file`, `ppc_files_done`); `?game=` and `?level=` choose the level.
  - Tested in Chrome: 180 files (41 MB) restored from IndexedDB on reload; the city at 2560×1600, 120 fps.
- [ ] Safari check of the web build (needs a person at a Mac; Chrome is tested).
- Exit: NYC, SANB and MIAMI render at Retina resolution on macOS and in Chrome and Safari; holecheck = 0.
  - Met except Safari: native and Chrome render at 2560×1600; holecheck is 0 on all six maps (NYC, SANB, MIAMI, UK, MC, UKE).

**M3: Deterministic sim foundation**

- [x] `ppc-fixed` ports AmiGTA1's formats, trig and RNGs (`gta_trig.c`).
  - `trig`: the Q14 cosine table and the `dir16` arctangent, both generated from their formulas (a test rebuilds them with floats); `cos16`/`sin16` interpolate fractional angles.
  - `rng`: the traffic/train (Numerical Recipes), ped (ANSI C) and voice generators in 32-bit arithmetic; `fx`: 16.16 helpers at 32 px a block.
- [x] Tick scheduler: the 50 Hz base with exact dividers (script 25 Hz, vehphys 7/15, peds 3/2, marks/trains/objects at ½); render interpolation.
  - `ppc_sim::clock`: `Half` (both of AmiGTA1's phases), `Ratio` (vehicle physics 7/15 fires on the third tick, as AmiGTA1's accumulator), `ped_frames`.
  - The app's `Pacer` turns wall time into ticks (at most 6 a frame, AmiGTA1's catch-up cap) and the player is drawn between the last two ticks.
- [x] Logical sim view (Principle 4). Map and height queries, including the nav byte grid (`gta_nav.c`) and ground types (`gta_map_ground_type`). `ScriptWorld` trait skeleton.
  - `SimView::GAME` is 10×6 half-blocks (a 21:9 window at the default camera height; 12×7 since M5 stage 4); `SimView::AMIGTA1` (5×4) is for oracle runs.
  - `ppc_sim::map`: ground types with the missing-pavement rule, the nav byte (train track zeroed, tram track as road without arrows, dirt roads as road), thin walls from the solid flat-face tile lists, ramps (`slope_up_dir`, `slope_is_top`), `wall_cross`, and `ground_z` for the height on a ramp.
  - `ScriptWorld` holds the M3 callbacks and a table of which AmiGTA1 callbacks each later milestone adds; unsupported calls return `Unsupported` instead of succeeding.
- [x] Input becomes a recorded command stream. Parse the AmiGTA1 order format (`wait/run/enter/goto/park/…`, `gta_main.c:6875-7084`).
  - `TickInput` is the buttons held on a tick; `InputLog` records the ticks where it changes (`ppc-input 1` text format) and plays them back.
  - `Script` reads both AmiGTA1 formats in one file: orders (`autodrive.txt`) and walk legs (`gtadump walk`), with `start`, and `# section:`, `# expect:` and `# reject:` headers. Every order is recognised; fixtures for later milestones log "not supported yet".
- [x] `ppc-tool run --section N --script f --ticks T [--hash-every K]` checks the expected-log lines from the script header.
  - Also `--trace` (per-tick player state, the oracle's format), `--trace-traffic` (the fleet every tick, traffictrace's format), `--out` (PNGs for `dump`/`film`, with the player drawn), `--record` (save the input) and `--oracle` (AmiGTA1's view size and no parked cars, as its harnesses run).
  - Scripts live in `tools/scripts/`.
- [x] Player on foot. Ref: `gta_player.c`.
  - Run by default, Shift walks; turning, backing up at half pace, sliding along walls, fences, ramps between layers (NYC's bridge at 19,44 lands on layer 3), the walk and run cycles.
  - In the app: arrows/WASD drive him, the follow camera trails him, `C` detaches the camera to fly.
- [x] Oracle: build AmiGTA1's `gtadump` with clang, directly from a sibling `../AmiGTA1` checkout into `tools/oracle/build`. Bake `.til` from the user's GRY with `gtabake`. A small trace patch lives in our repo.
  - Instead of patching `gtadump`, our own harness (`tools/oracle/walktrace.c`) links AmiGTA1's `gta_map.c`, `gta_nav.c`, `gta_player.c` and `gta_trig.c` from the sibling checkout and prints a per-tick trace. The `oracle_*` tests (`cargo oracle-test`) compare it tick by tick with ppc-sim, on the walk scripts and random walks over all three cities.
  - Baking `.til` is not needed for walking (the player needs no style), so it waits for the first oracle check that reads car data (M4).
- Exit:
  - You can walk every level.
  - The same script gives identical hashes on native and wasm (run in node).
  - `walk` traces match the oracle.
  - Met:
    - Every mission section of all three games (28 levels, multiplayer included) starts the player on walkable ground, and he runs freely from there (data test `every_level_is_walkable`). Native app tested on NYC; the web bundle builds with the sim in it.
    - Scripts run natively and as wasm in Node 24 give identical logs and hashes (now the `wasm_matches_native` test).
    - The three walk scripts and 24 random walks (about 43,000 ticks over NYC, SANB and MIAMI) match AmiGTA1 tick for tick: position, layer, angle, animation frame and blocked flags.

**M4: Vehicles.** Ref: `gta_vehphys.c/.h` (essay in the header), `gta_car.c`, `gta_train.c`, `gta_main.c:790-805` and around line 8960 (jump arc).

- [x] Two-tyre rigid body with the style's raw 16.16 values. Rear grip ×1.5; handbrake 0.6; road-snap assist.
  - `ppc_sim::vehicle`: AmiGTA1's `gta_vehphys.c` in `i64`, which is its 64-bit host build's arithmetic (the oracle's). G24 and GRY car tables are checked equal by a data test.
- [x] Wall resolve with a 10-point outline and safe-position revert.
  - With fences and posts (the style's post tiles stop cars only), the wedge push-out after half a second, and wall damage (impact speed less a grace pixel).
- [x] Ramps and layers; jumps.
  - Layers change at the nose; the jump from AmiGTA1's main loop (lift, gravity, five-block cap, landing on the first surface at or below). `tools/scripts/drive_jump.txt`: the car leaves (91,105) and lands at (91,116) on layer 3.
- [x] Damage via sprite deltas; burning, exploding, wrecks.
  - Done: a wall hit dents the panel it struck (AmiGTA1 `gta_car_panel_delta`); the sprite atlas also holds every sprite delta as its own image, drawn over the car; at 100 points the car is a write-off, shows every damage delta, burns 120 ticks with the fire object's frames, then blows up, throwing the player clear and leaving a wreck nobody can enter. Doors open and close on the art during get-in and get-out. The `damage` order.
  - The blast's effect on what is around it, wrecks' burnt look and chain explosions were completed in M6/M6b.
- [x] Door-by-door enter and exit; vault the car; drag out the driver; bikes and convertibles.
  - Done: parked cars from the map's startup objects (trains and trams excepted) are sim-owned; RETURN walks to the nearest car's door within 48 px and runs the ten-step get-in; the get-out refuses above speed 5 and plays nine steps while the car rolls; bikes mount and dismount on their own frames; a walker cannot walk through a car.
  - Also: a convertible shows its driver, a bike its rider.
  - The vault (`ppc_sim::world::Vault`, AmiGTA1's states 0x73.., sprites 91..94): getting in from the far flank runs at the near flank and goes over the roof to the door; a door blocked by a car or a building puts him out over the roof the other way; SPACE while running at a low car goes over it, at a tall one (`vert` 20 or more) slides him under. `tools/scripts/vault.txt` does all three on NYC. Dragging out a driver moved to M5.
- [x] Trains.
  - `ppc_sim::trains`: AmiGTA1's `gta_train.c`. The rail walked into loops, the bogie path of straights and quarter circles, stations and spawn points, stops, doors, waits and the block signal, crushing cars, wrecking on collision, running over the player; boarding a stopped train, riding, getting off beside pavement, taking the controls with FIRE. Trams (SANB) stand still, as in the original.
  - NYC: 3 trains on a 662-block loop with 5 stations; MIAMI: 2 trains, 3 stations; SANB: 6 trams. Drawn as AmiGTA1 does, three train sprites a carriage.
  - `tools/oracle/traintrace.c` runs AmiGTA1's own `gta_train.c`; `oracle_trains` matches 12,000 ticks of every city's trains. `tools/scripts/train_ride.txt` boards, rides, hijacks, hands back and gets off.
- [ ] Use `tools/vehruler.c` as the measurement reference.
- [ ] Close the M4 items in _Gaps beyond AmiGTA1_: trains; cars sinking and drowning. (Pull-over, the siren, bombs and chain explosions moved to M5 and M6; the tank, boats, helicopter and RC car to M6b.)
  - Water done on 2026-11-21. Trains wait on a comparison with the original's path table.
- Exit: every class AmiGTA1 drives (cars, bikes, buses, trains) drives; the (91,105..108) jump lands; vehicle traces match the oracle.
  - So far: the jump lands; `tools/oracle/drivetrace.c` (AmiGTA1's physics, wall and layer code, with its main loop's glue restated) matches ppc-sim on `drive_oracle`, `drive_jump`, `drive_wall`, `drive_sink` and 24 random drives over the three cities with random vehicles (`oracle_drive_scripts`, `oracle_random_drives`).

**M5: Living city.** Ref: `gta_traffic.c` (10.6k lines), `gta_route.c` (BFS: 48-block window, 700 nodes), `gta_nav.c`, `gta_peds.c`.

- [x] Fleet spawn and despawn on the logical view.
  - Nothing may pop in or out where the player can see it. Camera lead and speed zoom are simulation state driven by the car's speed and heading. The spawn and despawn rings follow the camera with AmiGTA1's margins (+2..+6 blocks spawn, +9 despawn). In normal play the renderer caps zoom-out to the simulation view and pillarboxes windows wider than 21:9. Free look, fly and extreme zoom are debug views where pop-in is accepted.
  - A pop-in check, like the holecheck: run traffic and fail if anything spawns or despawns inside the visible ground at the largest allowed zoom and aspect.
  - Stage 1 (2026-11-21): the fleet's rings follow `SimView` (half-width 10 blocks in the game), centred on the player or his car, never on the window.
  - Stage 4 (2026-11-21): `ppc_sim::view::SimCamera` leads a moving player by 0.35 s of travel (at most a third of the view) and widens the view up to 1.5× with his speed; the fleet's rings and the crowd's edges follow it. `SimView::GAME` is 12 by 7, measured on layer 1, the lowest ground anything stands on. The follow camera centres on the simulation's lead, caps its height so it never shows more than the view (`max_depth`, a block spare), and pillarboxes windows wider than 21:9. The pop-in check (`nothing_pops_in_or_out_in_sight`) drives the fastest car and runs on foot in all three cities at 21:9, 16:9 and 4:3: about 17,600 comings and goings, none in sight; its control without the cap sees 2,369 of 2,445.
- [x] AI driver: lanes, junctions, give way, queues, S-curve lane change, U-turn.
  - `ppc_sim::traffic` (with `route`): AmiGTA1's `gta_traffic.c` with its switches at their defaults. Routes by breadth-first search over the arrows, pure-pursuit lane keeping, turns on circular arcs, junction bookings and convoys, the occupancy table, following gaps, lane changes and U-turns when blocked, head-on backing off, escapes out of sight, cruising on clear straights, far cars driving at half or quarter rate.
  - `tools/oracle/traffictrace.c` runs AmiGTA1's own traffic; `oracle_traffic` matches it car for car at the four `fullgate` sites, seeds 1 to 3, 3,000 ticks each.
- [x] Traffic lights.
  - The lights' clock and the stop line (the block's traffic hint). Drawing the lights waits for the renderer's sprite work.
  - Stage 5 (2026-11-21): drawn. `ppc_sim::traffic::roads::lamps` finds AmiGTA1's lamps (two on each lit corner, one for each road beside it) with each lamp's crossing and facing; the app and `ppc-tool` pictures draw the style's lamp sprites lit red, green or amber, under the crowd and the cars, the lens toward the drivers coming in. Each crossing now has one light: AmiGTA1 timed a light by the 8×8 neighbourhood of the block asking, which split 59 of the three cities' 79 lit crossings (decision log). NYC has 148 lamps at 24 crossings, SANB 150 at 28, MIAMI 156 at 27.
- [x] SAT `box_mtv` collisions with impulse and spin (`fleet_collide`, around `gta_traffic.c:8067`).
  - Within the fleet, and (stage 2) the player's car against it: stopped at the contact by eight halvings of the move (`gta_traffic_sweep_box`), then the ram (`gta_traffic_ram`): both pushed apart by mass, the struck car knocked loose with a spin or leant on, bodywork charged on a real impact.
- [x] The player and the fleet (stage 2, 2026-11-21).
  - Every car but his is in the fleet: the traffic, the map's parked cars (kept all level), the cars he leaves (AmiGTA1's `gta_traffic_abandon`, under their old serial), wrecks, and train wrecks. The fleet has 192 slots, not AmiGTA1's 60, so NYC's 106 parked cars fit; AmiGTA1's own runs never reach 60, so the oracle is unchanged.
  - RETURN takes the nearest car within reach out of the fleet, moving or standing (`gta_traffic_grab_car`). A moving car's driver is not thrown out yet: that needs the peds.
  - On foot he is held off fleet cars (`ped_car_block`); the vault, the slide and the blocked door ask the fleet. Trains crush fleet cars (20 points), and write-offs in the fleet burn and burn out (`gta_weapon.c`'s sweep; the blast is M6).
  - `walktrace.c` and `drivetrace.c` now run the fleet and the trains (`tools/oracle/fleet.h`), and the walk and drive oracles compare the whole fleet on every tick: 71 runs match, 11 of them with rams (46 in all).
- [x] Peds on pavements, crossings, knockdowns, panic (stage 3, 2026-11-21).
  - `ppc_sim::peds`: AmiGTA1's `gta_peds.c` crowd. People come on at the edge of the view ahead of the player and go once they have been out of sight a while; they wander the pavements, pick a gait, step round each other, cross at lit crossings, run for the pavement when caught in the road, dodge a car coming at them, lie down when knocked over, and leave bodies that stay for 30 seconds.
  - In the world, in AmiGTA1's order: the crowd learns where the player is, people on their feet are walkers the fleet stops for, the fleet and trains tick (trains now kill peds on the line), then the crowd ticks, then the player's car runs over whoever is in its box.
  - A taken car's driver is dragged out once the door is fully open, or knocked off a bike (AmiGTA1's `gta_peds_pull` and `_knock_off`); he lies in the road for a while, then gets up and walks off. The carjack's score and a cop car's driver coming after him are M6's.
  - The pool is sized to the view: 12 at AmiGTA1's view (the oracle), 33 at the game's. Ours: a ped who ends up in the water drowns (decision log).
  - Drawn in the app between ticks and in `ppc-tool` pictures, in his own dress (`PED_REMAP_TABLES`, measured).
  - The walk and drive oracles compare every living ped on every tick (`tools/oracle/fleet.h` runs AmiGTA1's crowd): all 71 runs match.
  - Not yet (M6/M7): shooting and punching people, panic at gunfire, fire, cops on foot, the script's own people.
- [x] Close the M5 items in _Gaps beyond AmiGTA1_: junction fidelity, pull-over, the siren. (The counter-punch and special ped groups moved to M6, gang roles to M7, on 2026-11-21.)
  - 2026-11-21: the siren and the horn done; the pull-over built with provisional numbers, which M6b measures; junction fidelity measured and closed (decision log).
- Exit: the `drive` traces from `fullgate`/`litegate` (4 sites × 3 seeds × 12,000 ticks) match the oracle, with no deadlocks.
  - Met for the traffic (2026-11-21): `oracle_traffic` runs `fullgate`'s twelve runs in `gtadump drive`'s setup and every trace matches AmiGTA1 (patched as `tools/oracle/build.sh` lists); `traffic_gate` passes all twelve on AmiGTA1's own checks (on the road, none inside another, none vanishing in view, the fleet moving) and ours (no car standing a minute). `litegate`'s lite mode is not in this AmiGTA1. AmiGTA1 unpatched passes 3 of the 12. The gap items below remain.

**M6: Combat, police, services.** Ref: `gta_weapon.c`, `gta_pickup.c`, `gta_score.c` (heat thresholds such as LC 151/251/351/501), `gta_traffic.c:9681-10500` (cop dispatch, roadblocks), `gta_peds.c:1912-2066` (arrest, shooting), `gta_service.c`, `gta_marks.c`, plus the `gta_main.c` busted/wasted/siren code.

- [x] Five weapons, rockets and flames, fires and explosions; crates.
  - Stage 1 (2026-11-21), the weapons: `ppc_sim::weapons`, AmiGTA1's `gta_weapon.c`. The fist (the standing punch, its blow on the third state, ten of thirteen landing), the pistol, the machine gun, the rocket launcher and the flamethrower; the shot pool of 40 with its muzzles, speeds, ranges and grace ticks; hits in the original's order (flat faces, then the player, people, cars, the block); bullet damage by body class; the panic a shot starts; explosions (kill, burn and write-off rings), the three fires a rocket leaves on a wall, the script's face explosion for M7, and cars blowing up in one, three or five blasts, which write off their neighbours: the chain. The player is a target too (bullets, his car's bodywork, blasts, burning) down to WASTED, which takes his guns and the heat.
  - The score with it: `ppc_sim::score`, AmiGTA1's `gta_score.c` (awards by type, reason and streak; the heat and each city's thresholds; the crime counters), wired to the run-over, the carjack, the shunt, touching a police car, the hijacked train and every hit above.
  - The walk oracle runs AmiGTA1's weapons and score with the fleet and the crowd, and compares every shot, explosion, fire, ped state, car's damage and the score on every tick: 6 new scripts (`punch`, `shoot_ped`, `rocket`, `rocket_wall`, `rocket_close`, `flame`) match, and so do all 71 earlier runs.
  - Drawn in the app and in `ppc-tool` pictures (the shots, the splats, the fires and the explosion's four quarters; the punching and armed player).
  - Stage 2 (2026-11-22), the crates and power-ups: `ppc_sim::pickups` (`gta_pickup.c` and `gta_main.c:10151-10296`). Closed/open crates (`0x54`/`0x55`) opened by shots, cars or blasts; all eleven item kinds (`0x4e..0x51`, `0x5f..0x65`) including speed-up (`375` ticks double-step), bribe, armour, multiplier, get-out-of-jail-free key, extra life, and kill-frenzy endless gun.
- [x] Wanted levels, chases and rams, roadblocks, arrest; BUSTED and WASTED, lives, hospital.
- [x] Ambulance and fire engine. Spray and bomb shops.
- [x] Tyre marks, blood and oil for all cars. AmiGTA1 only marks the player's car.
- [x] Close the M6 items in _Gaps beyond AmiGTA1_: crates, armour, friendly fire, wall fires, power-ups, bonuses, police reasons, bust tally, bombs, chain explosions, blast damage. (The `(verify)` items — the counter-punch, special ped groups, and type-4 tanker bomb global — wait for M6b's DOSBox-X probe.)
- Exit: the bust, death and spray-escape loops work; the AmiGTA1 `car_*`, `bankblast` and `blood*` scripts pass.
  - Met (2026-11-22): all M6 synthetic tests (`synthetic.rs`) and scripts (`car_*`, `bankblast`, `blood`) pass.

**M6b: Measured from the original.** The vehicles AmiGTA1 does not drive, measured from the DOS original running under DOSBox-X (Principle 8). After M6, because the tank's cannon uses its explosions.

- [x] Probe harness, `tools/dosprobe`. DOSBox-X runs `GTADOS/GTA8.EXE` from the owner's data folder with a generated config. Built 2026-11-23 and used for every M6b measurement since (progress log).
  - Key presses come from a script timed in emulated time, not wall-clock time, so a run repeats exactly.
  - Readouts are screenshots, with sprite position and angle measured from the pixels, and memory dumps once the player's vehicle is found in memory.
  - Nothing it captures is committed. The input scripts and the measured numbers are.
  - The harness also serves the later **(verify)** items: special ped groups, the counter-punch, gang roles, bonuses, cheats.
  - Overlay test maps: `run.py`'s DOSBox-X `-t overlay` layer can inject either synthetic `CmpBuilder` `.CMP` + custom `MISSION.INI` arenas (run side-by-side in both `GTA8.EXE` and `ppc-tool`) or `MISSION.INI`-only overrides over real cities without touching the owner's game data; see `docs/M6B_PROBES.md` for the per-probe checklist and results.
- [ ] Boats: **deferred to M7 (2026-11-27)**. Measured: the player cannot board or drive one, and a boat dies like a car, in 3 blasts in a line (as ppc-sim already does). Only three exist, all mission props (`FUTURECAR 13`, then `CAR_ON`, `SENDTO`, `KILL_CAR`/`DESTROY`), so what is left (a `DUMMY` boat's `SENDTO` run) needs the mission VM first. See `docs/M6B_PROBES.md`.
- [x] Tank: its handling against AmiGTA1's; the turret; the cannon; its armour; pushing cars; where it is found. All measured (`docs/M6B_PROBES.md`, `docs/M6B_TANK_TEST_PLAN.md`) and ported by 2026-11-27. Its handling matches as it is. The cannon fires only in a kill frenzy, and the turret turns on Tab. Tanks are placed by `PARKED 37` in the scripts. It crushes every car it touches, and no blast harms him in it (decision log).
- [ ] RC car and helicopter: neither is map-placed. The RC car is the mission model car (`START_MODEL`/`DO_MODEL`) and the helicopter a scripted escape, so both move to M7's mission VM (owner, 2026-11-27). The model car is done (2026-12-05): its session and handling were measured in DOSBox-X (`docs/MISSION_VM.md`, The model car); the helicopter remains.
- [x] Shop refusals and charges measured in the DOS original and implemented in the sim. The bomb shop rejects ambulances, fire engines, the tank and the model car with the corresponding FXT messages. The spray shop silently skips emergency vehicles and charges for a repaint or wanted plate change. A four-head plate change with no damage and a 1× multiplier costs 8,080. Both shops refuse unaffordable work. Pager display is part of M7. See `docs/M6B_PROBES.md`.
- [x] Camera speed-zoom and lead measured on an unobstructed DOS runway. Ground coverage grows to about 2.05× at speed, with up to four blocks of lead toward the bonnet even in reverse. The shared simulation camera uses the measured zoom ramp and a fitted lead. The pop-in check passed in all three cities. See `docs/M6B_PROBES.md`.
- [x] Traffic light cycle measured in DOS. Each approach shows 96 frames green, 40 amber, 176 red and 40 amber again. The lamps and the simulation use the same cycle. See `docs/M6B_PROBES.md`.
- [x] The counter-punch: what the victim's punch back does to the player (the tenth blow that lands: he goes down about two seconds, no harm done; the wheel resets, so it is 11 long). Done 2026-11-26.
- [x] Gang roles: the state machine of the original's gang AI types (`gta_peds.c:1111`: AmiGTA1 has read the police ones only). For M7. Done 2026-12-12: the gunmen's firing measured (`gang_fire_<type>`, `docs/M6B_PROBES.md`).
- [x] Special ped groups: where Hare Krishnas and Elvises appear, in which cities, how often and how they walk. For M6. Measured in the original and checked headless on 2026-11-27: only Hare Krishnas, a line of 7 in every city, made from the 100th passer-by (`docs/M6B_PROBES.md`). There are no Elvises. The owner's checks are in `docs/M6B_KRISHNA_TEST_PLAN.md`, all run by 2026-11-27. Followers trace the leader's path at a steady gap. Every weapon doubles from its base, and a line run over pays 25,000. The leader's following of the player, seen by the owner in K9, was measured too. Ported 2026-11-27 (decision log).
- [x] The weapons where AmiGTA1 chose for itself: weapon fire rates/cooldowns and projectile speeds (the owner notes guns fire too fast at 50 Hz); how long the original's bullet splat stays on the map; whether every car blowing up pays the player 100, whoever wrote it off; whether a drowning man can fire (fire-key latch across `WASTED` settled in AmiGTA1's favour without DOS probe, 2026-11-25). All settled under DOSBox-X: the 23.333 Hz gun clock and splat (2026-11-23), a wreck pays only when he caused it, and a drowning man fires (`docs/M6B_PROBES.md`, `docs/PARITY.md`).
- [x] The pull-over: how far to the side the look reaches, how slowly the car moves over, whether it stops and for how long, whether the siren left on does it too. Measured by the owner on 2026-11-27 (`docs/M6B_PROBES.md`):
  - it works only while Tab is held, in any car;
  - it reaches about 2 blocks and takes in the next lane;
  - the cars move over only slightly within their lanes, and don't stop.
  - Ported 2026-11-27 from DOSBox-X gameplay observations (decision log). (Unlisted FXT police-toggle and three-zoom-level hotkeys dropped per owner decision, 2026-11-25.)
- [x] Getting into a car, frame by frame against the original. The owner reports that ours looks as if he goes in through the wrong side of the door (2026-11-21). Check the door point, the walk-in path, the sprite frames and the door's opening delta (`docs/M6B_PROBES.md` Section 2; also settled slide-under from outside, far-side tall-vehicle detour, flush-wall vault turn & entry refusal, and forward blocked-door exit).
- Exit: each drives as measured; the numbers and the probe scripts that produced them are in the decision log.

**M7: Mission VM, HUD, text.**

Ref, for the VM (clean-room interoperability workflow):
- **Clean-room policy:** Disassembly of `GTA8.EXE` is only permitted for interoperability with existing legacy data formats (`CMP`, `FXT`, `SDT`, `G24`, `MISSION.INI`). Never paste x86 assembly listings, raw executable code addresses, or pseudo-C decompilation output into the repo; document only neutral file-format and behavioral specifications (`docs/MISSION_VM.md`, `docs/MISSION_OPCODES.md`).
- **Primary references:**
  - [AmiGTA1](https://github.com/angree/AmiGTA1) (MIT): `native/gta_script.c`, `native/gta_script_run.c` (`step()`, `gta_script_tick`), `native/gta_script.h` (`gta_script_world` callbacks), and `native/gta_main.c` (doors, cranes, bombs, arrows) — covers all 129 used commands and 50 declaration kinds.
  - [Carnage3D](https://github.com/codenamecpp/carnage3d) (MIT): `docs/ped.txt` for mission pedestrian behavior and remaps.
  - **Black-box DOSBox-X probes & RAM dumps** (`tools/dosprobe/`, synthetic `MISSION.INI` overlays) whenever `MISSION.INI` interoperability requires verifying exact timing or edge-case behavior.

Ref, for the HUD and text: `gta_hud.c`, `gta_font.c`, `gta_text.c`, `gta_main.c:2615-2830` (text displays).

- [x] Specify and build the VM core (`ppc_sim::mission::Vm`, `docs/MISSION_VM.md`; points target waits for career data in M8):
  - 23.333 Hz game-frame stepping, 32 process slots (0–3 players, 4–31 spawned processes), parent/root-player tracking, state, trigger, and keep classes;
  - `p2`/`p3` advance semantics (0 = next, -1 = end and re-arm, other negative = free slot, positive = label lookup, missing label idling on command 0);
  - `p5` score payouts on success, post-command points-target check, trigger states 0–4, doors, phones (`MPHONE`/`ANSWER`), timed events, view rectangle, and mission arrow.
- [x] **Phase 1 — Clean-room hygiene & provenance scrub:** done 2026-12-11.
  - Remove remaining raw `GTA8.EXE` code/RAM addresses and disassembly phrasing from `crates/ppc-sim/src/mission/vm.rs`, `docs/MISSION_OPCODES.md`, and `IMPLEMENTATION_PLAN.md`; link [AmiGTA1](https://github.com/angree/AmiGTA1) and [Carnage3D](https://github.com/codenamecpp/carnage3d) in code comments.
- [x] **Phase 2 — Complete NYC `[1]` & `[2]` coverage:** done (every command and declaration these sections use is run or read; `cargo test -p ppc-tool --test coverage -- --ignored` passes, 2026-12-11).
  - Finish `PED_ON` (done 2026-12-10, its `FUTUREPED`'s type after the goal `p5`, measured in DOSBox-X) and mission ped AI commands (`CHANGE_PED_TYPE`, `PED_WEAPON` (done 2026-12-04, with Carnage3D's guards and sides), `PED_SENDTO`, `WAIT_FOR_PED`, `KILL_PED`, `IS_PED_ARRESTED` (done 2026-12-04), `SET_PED_SPEED`, `PED_POLICE` (done), `PED_BACK`, `IS_PED_STUNNED` (done 2026-12-05)).
  - NYC job commands (`DESTROY`, `PLAIN_EXPL_BUILDING`, `EXPLODE`, `SETBOMB` (done 2026-12-05), `KILL_OBJ`, `KILL_CAR`, `BANK_ROBBERY`, `FREEZE_ENTER`/`UNFREEZE_ENTER` (done 2026-12-05), `HELL_ON`, `RED_ARROW`/`RED_ARROW_OFF`, `ARMEDMESS`/`DISARMMESS` (done 2026-12-05), `DROP_ON`/`KILL_DROP`/`GOTO_DROPOFF`, `SETUP_REPO`/`DO_REPO`/`FREEUP_CAR`/`OBTAIN`/`THROW`, `PLAYER_ARE_BOTH_ONSCREEN`).
  - Declarations & triggers (`DUMMY`, `CARTRIGGER` (done 2026-12-04), `DUM_MISSION_TRIG` (done 2026-12-05), `FUTURE`, `GUN_TRIG`, `HELLS`, `TARGET_SCORE`, `OBJECT`).
- [x] **Phase 3 — Kill Frenzies (all 6 sections):** done 2026-12-04 (`docs/MISSION_VM.md`, Kill frenzies), with `CARTRIGGER` and `PARKED_PIXELS` for MIAMI's tank frenzies.
  - Replaced the 1,500-tick infinite-MG stand-in with `FRENZY_SET`, `FRENZY_CHECK`, `FRENZY_BRIEF`, `STOP_FRENZY`, `RESET_KF`, `KF_PROCESS`, `KF_BRIEF_TIMED`, `KF_CANCEL_BRIEFING`, `KF_BRIEF_GENERAL`, `KF_CANCEL_GENERAL`.
- [x] **Phase 4 — SANB `[102]`/`[103]` & MIAMI `[202]`/`[203]` coverage:** done 2026-12-11 (every command and declaration kind these sections use).
  - Process/control: `NEXT_KICK` (done 2026-12-04), `SET_KILLTRIG`, `RESET_WITH_BRIEFS` (done 2026-12-07), `RETURN_CONTROL` (done 2026-12-05).
  - Vehicles/map/objects: `CHANGE_TYPE`, `BLOCK_INFO`, `CHANGE_BLOCK`, `DUMMYON` (done 2026-12-05), `DUMMY_DRIVE_ON`, `SENDTO` (done 2026-12-05), `CAR_ON` (done 2026-12-05), `LOCATE`, `LOCK_DOOR`/`UNLOCK_DOOR`, `EXPL_NO_FIRE`, `EXPLODE_CAR`, `EXPL_PED`, `MAKEOBJ`, `SET_NO_COLLIDE`, `GET_CAR_INFO`, `PIXEL_CAR_ON`, `PARKED_PIXELS_ON`.
  - RC/Model car & hunt: `START_MODEL` and `DO_MODEL` (done 2026-12-05, measured in DOSBox-X), `MODEL_HUNT`, `HUNTON`, `HUNTOFF`.
  - Remaining declarations & watch triggers: `CORRECT_CAR_TRIG` (done 2026-12-10), `PED`, `CARDESTROY_TRIG` (done 2026-12-10), `GUN_SCREEN_TRIG` (done 2026-12-11), `CARWAIT_TRIG` (done 2026-12-11), `MOVING_TRIG_HIRED` (done 2026-12-11), `CARBOMB_TRIG` (done 2026-12-11), `MOVING_TRIG` (done 2026-12-11), `CARSTUCK_TRIG` (done 2026-12-11), `PARKED_PIXELS` (done 2026-12-04), `DUM_PED_BLOCK_TRIG` (done 2026-12-11), `CHOPPER_ENDPOINT` (done 2026-12-11, kept and inert), `CORRECT_MOD_TRIG` (done 2026-12-11), `DAMAGE_TRIG` (done 2026-12-05), `PEDCAR_TRIG` (done 2026-12-11), `ALT_DAMAGE_TRIG` (done 2026-12-05).
- [ ] **Phase 5 — Partial-behavior polish & London extensions (M11):**
  - `PARKED_ON` spawn-spot clearing of objects (done 2026-12-12: it clears people and cars and no object, measured in GTA8.EXE with `object_clear_<px>`), `PARK` garage roll-in/walk-out (done 2026-12-12: he is put directly outside, the owner's call after a DOSBox-X run hid the walk; plus our own parking aids: the view eases in on the door and amber chevrons lead up to it), `TELEPHONE` orientation check (done 2026-12-11, measured in DOSBox-X: a script turn, 0 south, anticlockwise), and London opcodes (`RED_ARROWCAR` (done 2026-12-11, measured in `gta8_uk.exe`), `PLAYER_DRIVE_BY`, `PLAYER_DRIVE_BY_OFF`, 6-arg `MOBILE_BRIEF` (done 2026-12-11: stops the process like an unknown command, measured in `gta8_uk.exe`), `EXPL_LAST` (done 2026-12-11, measured in GTA8.EXE), `REMAP_CAR` (done 2026-12-11, measured in `gta8_uk.exe`)).
- [x] **Unknown commands log section and line and count toward coverage. They do not silently succeed.** In the original an unknown command stops the game (error -182). ppc-sim logs it once and waits without taking its success path (`docs/MISSION_OPCODES.md`).
- [x] `docs/MISSION_OPCODES.md` lists every command used in GTA's `MISSION.INI` with its status. Sources: AmiGTA1's table, Carnage3D `docs/ped.txt`, community mission docs, and observed behaviour.
  - Done 2026-11-27 (decision log). The tables are generated, and `cargo data-test` fails when they are stale. The doc also records how GTA8.EXE reads a script and what it does with a name it lacks.
- [x] `ppc-tool mission coverage` produces the coverage report.
  - Done 2026-11-27; updated continuously. As of 2026-12-03, single-player GTA uses 129 of the original's 150 commands on 20,130 lines, and 50 of its 72 declaration kinds on 4,568 lines. Every name is in GTA8.EXE's tables. ppc-sim runs **61** commands (17,158 lines, **85.2%**) plus 1 more in part (392 lines), and reads **26** declaration kinds (3,554 lines, **77.8%**).
- [x] Original HUD: cop heads, weapon and ammo, armour, jail-free card, the pager scroll, the brief box, the big two-line card, score and multiplier fonts. (`ppc_sim::hud`, `ppc_render::hud`, `ppc_app::hud`; uses the original `*2.FON` hi-res fonts and G24 hi-res `Arrow` sprites `25..49` with `*1.FON`/GRY fallback, plus runtime-toggleable Original / EPX 2x / Smooth HD upscaling.)
- [ ] Close the M7 items in _Gaps beyond AmiGTA1_: every job, a playthrough script per job, mission-only vehicles, gang roles.
- Exit, in order:
  1. LC jobs 1–2 play through, driven by AmiGTA1's `threejobs`/`phonering`/`lc2_job1` scripts. Their expectations (pay, timing) come from GTA8.EXE, not from AmiGTA1's runs.
  2. Each level's first job passes (`sa1`, `sa2`, `vc1`, `vc2`).
  3. All of chapter 1 is completable. This goes beyond AmiGTA1.
  4. All 6 chapters are completable.
  5. Every used opcode is implemented, or stubbed with a documented reason.

**M8: Front end, audio, saves.** Ref: `gta_front.c`, `gta_career.c`, `gta_audio.c` (radio and engine-pitch logic), `gta_sfx.c`, `gta_snd.h`.

- [x] Title and menus in the original fonts; player and chapter select; launcher menu (`ppc-app/src/menu.rs`, `launcher.rs`, `pause.rs`, `map_view.rs`). High-score table UI still to do.
- [x] Briefing stills `CUT0-5` with `0-5.WAV`: the chapters' cut-scenes (`docs/M6B_PROBES.md`, _Briefing stills_).
  - Done 2026-12-20 (`ppc-app/src/cutscene.rs`): the still (`.RAT` through `CUTn.ACT`), the voice, and the `cutNM` subtitles in `CUTTEXT.FON`. It plays when a chapter is passed, before the result screen, and again from Space on the city map and the result screen once seen. It ends with the voice, or on Esc, Enter, a click or a tap.
  - Lip-sync done 2026-12-20: the `CUTnmT.FON` overlays and the subtitle cues follow `cutscene/timeline.rs`, GTA8's sequence measured frame by frame.
  - London's own scenes (`UK/CUT0-3`, `cut0e`) come with M11.
- [x] Front-end audio: `LEVEL000` SFX (16-bit signed: entries 0–2 stereo, 3–15 mono, mapped from the original's front-end sound table) and looping `Track02.ogg` title theme. Done 2026-11-27.
- [x] In-game SFX banks (`LEVEL001`–`003`) with positional mix, roof-cover halving, engine pitch, skid, siren/horn, burning wrecks, `VOCALCOM`. (`MISBRIEF` is unused by the original: decision log, 2026-12-20.)
  - Done (2026-11-27 to 2026-12-02, all non-mission audio): weapons, explosions, punches, player footsteps, convertible car radio bleed, ped chitter-chatter, ped deaths/ignitions/burn-deaths (`0x11`, `0x18`, `0x19`), panic screams (`0x15..0x17` + lines `62..69`), carjack radio snippets (`0x7e..0x82`), on-foot Tab shout (`0x4c`/`0x4d`), impacts, wall/water/landing, door/start, pickups, respray, engine/skid/siren/player & AI horn patterns/wreck loops, and non-mission `VOCALCOM` lines (`BUSTED`/`WASTED`, extra life, frenzy start & cheers `7..10`, cop shouts `18..29`, driver street yells `30..50`).
  - Mission audio (done by 2026-12-20): ringing phones (`0x1c`), scripted garage doors (`0x26`), the spoken big cards (2500 `MISSION COMPLETE`, 2501 `MISSION FAILED`, 2504 `FRENZY FAILED`, as AmiGTA1's `big_show`), `FRENZY`/`FRENZY PASSED`, STEAL's line `0x11`, `STARTUP`'s line 0 and a kind-15 `IS_POWERUP_DONE`'s line 12. Spoken lines log `audio: voice N said` for `tools/scripts` checks.
- [x] Radio: clock-based stations `(offset+elapsed) mod length` mapped to `Track02-11.ogg` through `CDAUDIO.DAT`; the police band only in police cars; on-foot ambience; a station key (`F5`); Radio vs Constant mode. Native streams via Kira; web streams via browser-native `<audio>` (`Blob` URL + `canPlayType('audio/ogg; codecs="vorbis"')` check with Kira fallback). Done 2026-11-28.
- [x] Web audio starts on the first gesture (`Audio::unlock` on first key/pointer/touch event, 2026-11-27).
- [ ] Close the M8 items in _Gaps beyond AmiGTA1_: cheats, language, high scores, pause and options, attract demos, complete speech and SFX.
- [x] Port-owned SQLite careers. Profiles, chapter scores, high scores, key bindings and options share one database. The first run can import the base game's bundled career. Native uses the application settings directory. Web persists the SQLite image in IndexedDB.
- Number SQL migrations in `ppc-app/src/save/`. Apply all pending steps and the schema version in one transaction and validate the career before commit. Test upgrades from each released schema and refuse writes to newer schemas.
- [x] Quicksave and quickload. Each player and dataset gets a manual checkpoint and a separate last-mission autosave. Both use the same independently versioned simulation snapshot. Capture at a completed simulation tick, including section, data identity, RNG, world entities, script state, pending timers and input edge state. Rebuild renderer and audio resources on load. Validate compatibility before replacing the running world. Quickload restores the checkpoint while keeping current key bindings and options.
- [x] Mission autosave consumes M7’s successful job outcome. Capture after the reward and script transitions have committed. Save progress and the checkpoint atomically, once per completion, so a reload cannot award the job twice. Verify by restoring each checkpoint and comparing subsequent simulation hashes under identical inputs.
- Exit: boot, title, chapter, play, complete, save, relaunch, resume.

**M9: FMV**

- [ ] SMK2 decoder in Rust, written from the public format description rather than LGPL FFmpeg or libsmacker code. Video and audio. Skippable. Same code on native and web. Covers `MOVIE.SMK` and `UK/MOVIE.SMK`.
- Exit: the intro plays in sync on macOS and in the browser.

**M10: HD remaster layer** (port of hdtex)

- [ ] `ppc-tool export-art` writes PNG indices plus a JSON manifest per asset: class (tile/sprite/font/hud/frontend/cut), CLUT, wrap flag, semantic indices, sprite span masks.
- [ ] `tools/hdtex`:
  - Reuse `rrdbnet.py`, `upscale.py`, `palette.py`, `pixelart.py`, `contact_sheet.py`, the `pack.py` split logic, `setup.sh` and `fetch_weights.py`.
  - New code: a manifest-driven `assets.py`, `extract`/`process` stages, and `make_hd.py`.
- [ ] Rules carried over:
  - 64×64 tiles: 3×3 wrap upscaling, so roads have no seams.
  - Sprites: fill, upscale, remask.
  - **Requantize in Oklab to each asset's own CLUT, no dithering**, so car and ped remaps and palette shading keep working.
  - Fonts and HUD art with semantic indices: EPX.
  - Front-end and CUT stills: 4×.
- [ ] Round-trip gate first: export, re-import and pack must be byte-identical at 1×.
- [ ] Engine: optional `PPC_HD.00N.pak` sidecar.
  - Split parts; any subset loads; missing entries fall back.
  - ORIGINAL/HD runtime toggle; `--nohd`.
  - On the web, loaded from the user's local folder.
  - Stays within WebGL2 limits (2048² textures, 256 array layers) by splitting 256² tiles across several arrays or atlas pages.
- [ ] Video: `MOVIE.SMK` frames 2×, with ESRGAN on Mac or NGX VSR on NVIDIA (`nvvsr.py`), requantized per frame.
  - Stored in a tiny `.gfv` container: paletted frames, delta + zstd, original PCM.
  - Decoded by the same Rust code everywhere.
- [ ] Polish:
  - Additive dynamic lights: headlights, siren strobes, muzzle flash, explosions.
  - Smooth speed-based zoom: done in M5 as simulation state (`SimCamera`), so the view it shows is the view that spawns.
  - Optional xBRZ-style shader when no pack is present; optional CRT shader.
- Exit:
  - The toggle works on native and web.
  - No tile seams.
  - Remaps are correct in HD.
  - Contact sheets have been reviewed.

**M11: London 1969 and 1961**

- [x] Detection: `MISSUK.INI` means 69, `missuke.ini` means 61.
- [ ] `Style001`/`Sty001` styles; London FXT key; `Track02-16`.
- [ ] Investigate `UK.MAP`, `MC.MAP` (CMP-like headers), `AUDIO/*.PK` and `misse8.ini`.
- [ ] Left-hand traffic. UK roads retain authored arrows and cars prefer the left kerb when pulling over. Check junctions, parking and pursuits in play.
- [x] Chapter progression, separate London best scores and checkpoint replay smoke coverage.
- [x] London chapter stills, voice and subtitles on completion and replay. Web imports use file set version 5.
- [x] Measured all five 8-bit replays, including overlay positions, lip-sync and subtitle intervals. London 1961 reuses indexed CUT0 with AUDIO/0E.WAV. CUT0E.RAW remains a fallback.
- [ ] Compare drive-by aim, weapons and ammo consumption with the original. Test complete jobs and presentation on native and web.
- Exit: London 69 is playable; London 61 loads and plays.

**M12: Polish and release**

- [ ] Settings: render scale, HD toggle, key rebinding (done in `pause.rs` / `menu.rs`), gamepad (`gilrs` on native + Web Gamepad API with rumble, done in `gamepad.rs`), modern controls & mouse support (done).
- [x] macOS `.app` bundle (`.github/workflows/release.yml` packages `Payphone City.app` and `.dmg`, alongside Linux and Windows release archives).
- [x] Static web deploy with no data in it. (2026-11-21: GitHub Pages, from `.github/workflows/pages.yml` and `tools/web/build.sh`; `vercel.json` also builds it on Vercel.)
- [ ] Performance: 60 fps on M-series and in Safari.
- [ ] Docs.

## Gaps beyond AmiGTA1 (full-game parity)

Sources for this list:

- AmiGTA1's own status notes: the README "WHAT IS NOT IN v0.7.1" (`tools/bin/readme_gen.py:620`) and `gta_weapon.h:34` "Not built yet".
- Its in-code `NOT PORTED` and `not yet` markers.
- An audit of what it never models.

Each item is a checkbox in the milestone named, and is tracked in `docs/PARITY.md`. **(verify)** means: settle the original's behaviour first (Principle 8), because AmiGTA1 gives no answer.

**M4 Vehicles**

- Moved on 2026-11-20 because they need later systems: the horn and pull-over and the siren toggle to M5 (traffic), dragging a driver out to M5 (peds); bombs, chain explosions and blast damage to M6 (weapons).

- Moved on 2026-11-20 to M6b, to be measured from the original under DOSBox-X: the tank, boat handling, the helicopter and the RC car.

- [x] **Water.**
  - Cars entering water sink and are lost.
  - Finish drowning for the player and peds. The water ticks at `gta_main.c:2253` are only partial.
  - 2026-11-21, done for the player.
    - On foot, with UP held, water 10 px ahead with only air between takes him in.
    - A jump that falls short over water loses the car (`car: sank`).
    - Under water he cannot move and loses 3 health every other tick. At none he is wasted, and until M6 he starts again where the level put him (`World::health`, `Doing::Drowning`).
    - Both harnesses restate the rule, and `walk_water.txt` and `drive_sink.txt` match AmiGTA1 tick for tick.
  - Peds drowning moved to M5, which brings the peds.
- [ ] **Trains**: follow the bogie path table instead of cutting corners on the chord.
  - Trams stay still, as in the original.
  - Make train boarding, riding and IS_PLAYER_ON_TRAIN robust across all three cities.
  - 2026-11-20: AmiGTA1 has since replaced the chord with straights and quarter circles, which is ported; the original's nine-shape path table itself is still to compare against. Boarding, riding, getting off and driving work on NYC (`train_ride.txt`); IS_PLAYER_ON_TRAIN comes with M7.

**M5 Living city**

- [x] **Horn and pull-over**: the original's look-ahead for a car (`gta_main.c:3957`, NOT PORTED there). The horn is done. The pull-over was built with provisional numbers, then measured, read from `GTA8.EXE` and redone on 2026-11-27: about 2 blocks, the next lane too, a move over to the kerb and no stop (decision log).
- [x] **Emergency vehicles the player drives**: the siren and light toggle in cop cars, ambulances and fire engines, and how traffic reacts to it (the pull-over, above). The siren's sound is M8's.
- [x] **Dragging the driver out** when the player takes an occupied car (moved from M4: needs peds). The carjack's score is M6's.
- [x] **Peds in the water** drown as the player does (moved from M4 on 2026-11-21: needs peds).
- [x] Traffic fidelity issues AmiGTA1 lists as open: junction wobble (`gta_traffic.c:5871`) and corner landing error (`gta_traffic.c:5666`). Measured and closed (decision log, 2026-11-21).

**M6 Combat, police, services**

- [x] The victim's ped counter-punch (`gta_peds.c:1675`; moved from M5 on 2026-11-21: needs the player's punch). Measured in M6b and built 2026-11-26.
- [x] **Special ped groups** that the bonuses need: Hare Krishna lines; Elvis impersonators **(verify which levels)** in M6b. Spawn rules come from the style and ped tables. (Moved from M5 on 2026-11-21: the bonuses are here.) 2026-11-27: `GTA8.EXE` has Krishnas only, made from its passer-by count rather than the tables (`docs/M6B_PROBES.md`). The owner's checks are done, and the line is ported (2026-11-27, decision log).
- [x] **Bombs**: bomb shop rigs car for 5,000 points (`kind 1`), armed by fire key (`kind 2`, 250-tick fuse), plus trigger (`kind 3`), damage (`kind 4`), and speed (`kind 5`) bombs (`World::bombs_tick`). The type-4 tanker bomb global awaits **(verify)** in M6b.
- [x] **Chain explosions**: a burning wreck sets off its neighbours (`gta_weapon.h:34`). 2026-11-21: AmiGTA1 already writes off every car in a blast's reach, whose own fuse then runs; ported with the weapons (`rocket.txt`).
- [x] **Blast damage**: a car blowing up hurts the cars and people around it (`gta_weapons_wreck_car`); burnt-out wrecks look burnt (moved from M4). 2026-11-21: the blast is done (people killed or set alight, cars written off, the player too); 2026-11-22: burnt-out wrecks draw with `ppc_render::sprites::wreck_sprite` (`WBus` / `WreckedCar`).
- [x] Re-audit `gta_weapon.h:34`, since that list is partly stale, and finish whatever is still missing:
  - weapon crates (`ppc_sim::pickups`);
  - friendly-fire groups (`Peds::hit_segment`: cops do not hit cops; same-gang gunmen do not hit each other);
  - armour absorbing hits (`World::armour` set by pickup and read on bullet hits);
  - free-standing fires that rockets leave on walls. (Done 2026-11-21: `rocket_wall.txt`.)
- [x] **Power-ups that "nothing reads"** (`gta_main.c:10291`). Enumerate every pickup kind from the style's object table, then implement each one's effect and timer: speed-up (`375` ticks double-step), the multiplier (`+1`), the kill-frenzy crate handed to the script (plus endless weapon ammo), extra life (`+1` up to `99`), armour (`3` hits), bribe (clears heat and wanted level), and jail-free key (`World::jail_free`).
- [x] **In-game bonuses AmiGTA1 lacks** (`gta_score.h:17`: "GOURANGA!" not built).
  - GOURANGA bonus triggered on a 4-ped run-over streak (`World::run_over`). The remaining special-group bonuses (Elvis, Hare Krishna) await the M6b special ped group **(verify)**.
  - 2026-11-27: the 4-ped rule is not the original's. In `GTA8.EXE` GOURANGA is the 7th Krishna in one streak, worth 12,300 times the multiplier, and there is no Elvis or cop-kill bonus (`docs/M6B_PROBES.md`). Redone with the Krishnas the same day: the +500 is gone (decision log).
- [x] The crime counters the pager prints on a bust (`gta_score.h:16`): tracked in `Score::crimes` (`[u16; 11]`) and cleared on a new life (`Score::new_life`).
- [x] The police AI's reason for the siren (`gta_main.c:9976`: `Traffic::police_siren` returns `Siren::Sounding` when a chasing cop has `lead_kind != 0`, else `Siren::On` within 512 px) and the cop's arrest call. Bribes and jail-free cards verified end to end in synthetic tests.
- [x] Police escalation stays cop cars only (`gta_traffic.h:2622`) unless evidence says otherwise.

**M6b Measured from the original**

- [x] **Tank** (model 0x25). Done in M6b, 2026-11-27 (decision log). AmiGTA1 has only its handling: the engine cut at top speed (`gta_vehphys.c:395`) and its turn rate. Add:
  - the rotating turret, aimed independently of the hull;
  - cannon shells on the fire key: projectile, explosion, wall and car damage;
  - its armour and resistance to damage;
  - pushing and crushing cars;
  - where it spawns, and how it is reached. **(verify)**
- [ ] **Boats.** AmiGTA1 places the boat as a map object with no driving (`gta_traffic.c:1152`, `gta_car.c:6`), and the boat has no doors in the car table. The original never lets the player board or drive one (measured, 2026-11-27), so no handling or boarding is needed; what remains is the three mission boats (`FUTURECAR 13`: NYC [2] ids 200 and 242, SANB [102] id 3720), which come with the mission VM in M7, and the `SENDTO` run still to be measured then.
- [ ] **Map-placed specials**: the boat, tank, helicopter and RC car are placed from the map's object list (`gta_traffic.c:1152`).
  - The helicopter (model 88) is filtered out of traffic (`gta_traffic.c:1186`). Model it as a script-driven vehicle: the escape helicopter's destination (`gta_script.h:82`), takeoff and flight.
  - The RC car (model 47) is the mission model car, entered through `START_MODEL` (done 2026-12-05, `docs/MISSION_VM.md`, The model car).

**M7 Missions**

- [x] Settle the gang-role state machine (`gta_peds.c:1111`; moved from M5 on 2026-11-21: only the script makes gangs). Types and modes from RAM (M6b); the firing measured on 2026-12-12 (`gang_fire_<type>`, `gang_fire_peds_<type>`, `gang_fire_offscreen`): AmiGTA1's pair rhythm holds, the aim's order does not, and gunmen fire from about 4 blocks across and 3 up and down, beyond the view.
- [ ] **Every job of every chapter.** AmiGTA1 played through only the first job of each level.
  - Add one `tools/scripts` playthrough per job as each job is finished.
  - Each job's script must pass in CI. Where the oracle has no answer, record a replay hash instead.
- [ ] Mission-only vehicles and objects: tanker, escape helicopter, train jobs, boat jobs, crane and garage set pieces. They come from the opcode coverage report.

**M8 Front end, audio, saves**

- [ ] **Cheats**: implement the verified edition-specific name-entry tables in `docs/M6B_PROBES.md`. The Director's Cut matches AmiGTA1's 16 names (`gta_career.c:223`), and both London packs share 21 names. Gate the keypad ammo shortcut on the edition's keypad or debug cheat.
- [ ] **Language select** across the four FXTs, plus the SPECIAL.FXT toggle (`GTA_CHEAT_LANG`).
- [ ] **High-score table**: layout from the research notes in `gta_career.h`; display, entry and save.
- [x] **Pause menu and in-game options** (Esc pause menu with interactive satellite City Map, checkpoints/quicksave, full keybinding/controls presets, HUD filter, audio/options; `ppc-app/src/{pause,map_view,controls}.rs`).
- [ ] **Attract mode**: decode `1/102/202.REP` and play them as front-end demos. If the format resists decoding, record our own demos. This links to the `.REP` stretch oracle.
- [ ] Complete speech and SFX: every VOCALCOM line and its trigger, and the cop 0x13 call. The stolen-channel fade becomes a kira mixer bus. The ringing phone is a loop over the nearest of the original's four ringing-phone slots (AmiGTA1 `gta_snd.h:99-106`); ppc-sim plays a one-shot per ring.
- [ ] **Hare Krishna line timing** (moved here from M6b by the owner, 2026-11-27). A line comes at the 100th passer-by created after the level starts or the last leader dies, so its timing is the passer-by spawner's rate. That rate changes with how the player moves: 27 to 86 per 10 s walking in the `arena`. Measure the original's rate against ppc-sim's (`docs/M6B_KRISHNA_TEST_PLAN.md` K5 and K7, `tools/dosprobe/gta8.py krishna`).
- [ ] **Rescale the every-tick systems from 50 Hz to 46.667 Hz** (owner, 2026-12-10: staged, later). Milestone 7 moved the simulation from AmiGTA1's 50 Hz tick to `140/3 Hz` (`clock.rs`). The systems that step every tick still carry AmiGTA1's per-50 Hz values, so they run about 7% slow in real time against the original. These are: the player on foot, the punch, the peds, the traffic, fires and blasts, bombs, crate smashes and the cones, barrels, bins and barricades. Examples: the counter-punch knockdown, `KNOCKED_TICKS = 100`, is "about two seconds" measured in DOSBox-X but lasts 2.14 s. A bomb's `fuse = 250` is "five seconds" but lasts 5.36 s. The systems on the `23.333 Hz` DOS frame (driving, guns, the mission VM, the camera, trains and marks) are already right.
  - Rules: per-tick speeds ×15/14, accelerations ×(15/14)², tick counts ×14/15 (rounded), and per-tick chances and decay factors converted to the same rate per second. Put the conversions in `clock.rs` as `const fn`s and keep AmiGTA1's 50 Hz numbers visible as their arguments, so each value stays traceable to its source. About 490 named constants plus inline values in ~19,000 lines need classifying one by one.
  - Stages, each tested and reported before the next: 1) the player on foot, the punch and the knockdown; 2) the peds; 3) the traffic; 4) fires, blasts, bombs and the street objects.
  - With it, fix the stale comments that still call the tick 50 Hz: `lib.rs`, `traffic/mod.rs`, `view.rs` ("7/15 of the 50 Hz ticks"), `player.rs`, and `weapons.rs` (its `clock::weapons()` and `Ratio(7, 15)` no longer exist). Also update the README and _Cross-cutting_: they still describe `cargo oracle-test`, whose AmiGTA1 harness (`tools/oracle/`, `tests/oracle.rs`) Milestone 7 removed. No oracle is left to keep step-for-step parity with, so no 50 Hz build switch is planned.

**M11 London**: all of it is beyond AmiGTA1, whose level table covers sections [1],[2],[102],[103],[202],[203] only (`gta_main.c:167`).

## Cross-cutting

- **Attribution:** `docs/REFERENCE_MAP.md` maps each module to its Carnage3D and AmiGTA1 sources, and module headers credit them, as AmiGTA1 credits Carnage3D.
- **Testing layers** (`cargo test`, `cargo data-test`, `cargo oracle-test`, `cargo test-all`; see the README): unit tests; data tests gated on `PPC_DATA`; golden renders and holecheck; replay hashes, native vs wasm; oracle traces; script expectations; mission coverage. Stretch goal: decode the original `.REP` replays as a fidelity oracle.
- **Risks and open questions** (answers go in the decision log):
  - ~~G24 vs GRY as the default~~: settled, G24 (see the decision log, 2026-11-20).
  - Extracting `gta_main.c` cleanly.
  - Whether the oracle needs trace hooks beyond a small patch.
  - WebGL2 texture budget for HD; Safari performance.
  - London's unknown files and left-hand traffic.
  - Features where AmiGTA1 is silent (tank turret, boats, bonuses, attract demos). These need evidence from the original: M6b's DOSBox-X probe harness, built once and reused per item.
  - Smacker licensing hygiene.
  - HD pack size on the web.

## Decision log

- 2026-12-23 — M7 Phase 5 / M11. The two side-fire paths documented in `docs/M6B_PROBES.md` support firing through the windows. Until measured in play, independent aim selects the nearer side, steering selects a side when there is no aim, and neutral input defaults to the driver's window. The pistol and machine gun retain their existing ammo rules. Exact controls, weapon eligibility, shot origin and ammo use still need comparison with London 1961.

- 2026-12-21 — London best scores use distinct high bits in the existing chapter key. Checkpoint metadata retains the original section number. The optional `DBY1` tail records an active drive-by permission. Old saves default to disabled.

Newest first. 
- **2026-12-20. The cut-scenes' lip-sync is a measured table, not driven by the voice.**
  - GTA8 shows the same overlay sequence every time a scene plays: two replays of CUT0 in one session matched to within one capture, and two sessions matched. Mouth poses only loosely follow loudness (closed glyphs when quiet, every open glyph spread across loud and soft speech), so no rule from the WAV reproduces them.
  - So `tools/dosprobe/analyze_cutscene.py` reads which glyph each overlay shows in a 30 ms burst capture, and writes `crates/ppc-app/src/cutscene/timeline.rs`. Composing the still with the table's glyphs rebuilds every captured frame of all six scenes exactly. The overlays are the `T` fonts (transparent ground), drawn in file order, later on top.
- **2026-12-20. The `CUT0-5` stills are the chapters' endings, not briefings.**
  - Measured in GTA8.EXE (`docs/M6B_PROBES.md`, _Briefing stills_): nothing plays before a chapter, and CUT0 plays after chapter 1 is passed, before the result screen. So ppc-app plays scene n when the nth chapter is passed (`cutscene::index_of`) and offers it again on Space once seen, as GTA8 does.
  - The subtitles come up when GTA8 showed them, measured for all six scenes (`cutscene/timeline.rs`). Only a translation with more lines than were measured falls back to a spread fitted to CUT0.
  - The still is drawn from the `.RAT` through its own `.ACT`, as GTA8 draws it, falling back to the `.RAW`, like the other front-end pictures. Only the RATs and ACTs go to the web build.
- **2026-12-20. `MISBRIEF` is not played: the original never loads it.**
  - None of the ten DOS executables (`GTA8.EXE`, `GTA24.EXE`, `GTAFX`, the London and 1961 builds) names it; their audio paths are only `LEVEL%03d`, `VOCALCOM` and the briefing WAVs (`%d.WAV`, `%de.WAV`). AmiGTA1 never mentions it either.
  - Its files are dated 15 Aug 1996, a year before the rest: three samples, each at three rates. Leftover data. What the game says over a brief is the chatter from `LEVEL00x`, already played (`Audio::play_brief_chatter`).
  - `is_play_file` keeps leaving it out of web builds.
- **2026-12-20. The mission VM's "sound N" is `VOCALCOM` line N.** `docs/MISSION_VM.md`'s STEAL "sound 17" is AmiGTA1's `GTA_VOICE_POWERUP_DONE` (`0x11`), so `STARTUP`'s sound 0 and `IS_POWERUP_DONE`'s sound 12 are lines 0 and 12 by the same numbering. Not yet heard against the original.
- **2026-12-12. The closing gunmen stay AmiGTA1's.**
  - The owner knows the closing kind (types 8, 24–26) to do what AmiGTA1 has: run in, a shot about every 9 s from afar, then about every 0.7 s close in. So it was not probed; the standing kind and the off-screen rule were.
  - The aim's order is measured; its size keeps AmiGTA1's rounding up, so that a miss passes by at least the miss.
- **2026-12-12. The player is a small mark against bullets (the owner).**
  - In GTA8.EXE gunmen's bullets 3 px from his centre missed him. ppc-sim hit him within 7 px each way (his six-pixel body and a pixel), so gunmen and cops hit him far more often. Now others' bullets hit him on foot within 2 px each way (`weapons::PLAYER_BULLET_PX`); blasts, fire and flames still take his six-pixel body, and his car is unchanged.
- **2026-12-10. The traffic spawner fills the side he is driving towards first.**
  - **Fixed:** `park_band`'s side order read his move as `pl_x - pl_prev_x`, always 0 after `set_player`, so a moving player always had the south side filled first. It now uses `Traffic::pl_vx`/`pl_vy`. A jump, such as a respawn or the first tick, counts as standing still. Test: `traffic_spawns_ahead_of_him_more_than_behind_whichever_way_he_drives`.
  - **Ours:** a car put down on the block before a junction, with its nose at the box's edge, starts standing (speed 0) instead of at its top speed. At speed it rolled into a busy box before it could stop, and a crossing bus dragged it off the road (`city_traffic_keeps_to_the_grid_roads_and_replays_the_same`). Test: `a_car_put_down_at_a_junctions_edge_starts_standing`.
  - **Scripts:** the new spawns changed two runs that depended on the old traffic. `windy_campaign.txt` stood him on foot with job 2's one star at job 3's phone, where a cop now arrests him; he now drives into a bribe crate first. `drive_basic.txt` relied on an empty street; he now holds the handbrake to stop before getting out.
  - **Data tests:** `no_car_stops_at_a_dead_end`, `no_car_stands_in_the_wrong_lane` and `traffic_gate`, which failed before, now pass. `cars_keep_their_lanes_through_junctions`, `counter_punch.txt` and `mission_tank_frenzy.txt` still fail, as they did before.
- **2026-12-10. Tougher cop chases: the stop beside him, closing in, and the head-on cut-off.**
  - **Why:** the owner found the cops in Payphone City would not stop and get out when he slowed, so he drove round them. They remember the original's cops sometimes forcing a stop head on, both by coming out ahead of him and by an oncoming cop swerving into his lane.
  - **Evidence:** nothing documents London's police. Carnage3D has no police AI. AmiGTA1's `gta_traffic.c` and `gta_traffic.h` describe the original: get out once both cars are stopped, within five blocks; aim at a point ahead of him and steer into him on contact. The owner chose their memory plus AmiGTA1 over a DOSBox-X probe.
  - **Fixed:** the stop compared his speed against two of traffic's speed units (0.6 px a tick) where AmiGTA1 and our own door pull use 2 px a tick (`traffic::PL_SLOW`). The reach is now per axis, as AmiGTA1's.
  - **Fixed:** the chase target's "two ticks of his motion" read `pl_x - pl_prev_x` after `set_player` had made them equal, so it was always his own block. `Traffic::pl_vx`/`pl_vy` now hold the move. The traffic spawner's side order read the same zero; fixed in the next entry.
  - **Guessed (owner doesn't remember):** the cop closes to 48 px before braking and its driver gets out 20 ticks after its own car stops. It gives up closing in after about a second held or four crawling. The lead is 16 ticks of his motion, at most 4 blocks.
- **2026-12-03. Renamed to Payphone City; added a bundled, freely licensed Chicago campaign ("Windy City").**
  - Supersedes the 2026-11-20 naming and "no bundled content" notes for original work: the repository still ships **no copyrighted data from the 1997 game** (and nothing derived from it), while bundling our own freely licensed Chicago-inspired campaign (`campaigns/windy_city/`) with original map, sprites, tiles, fonts, audio, radio music (credited in `THIRD-PARTY.md`), and missions so the engine is immediately playable out of the box alongside user-supplied 1997 GTA / London data packs.
- **2026-12-03. Clean-room policy for `tools/dosprobe/gta8.py`, docs, and M7 Mission VM.**
  - Removed code-reading and disassembly (`refs`, `dis`, object-1 loading) from `tools/dosprobe/gta8.py`, keeping only data-object and RAM-dump inspection.
  - Disassembly of `GTA8.EXE` is only permitted for interoperability with existing legacy data formats (`CMP`, `FXT`, `SDT`, `G24`, `MISSION.INI`); published docs (`docs/MISSION_VM.md`, `docs/MISSION_OPCODES.md`, `docs/M6B_PROBES.md`) and Rust comments record only neutral behavioral specifications and provenance links to [AmiGTA1](https://github.com/angree/AmiGTA1) and [Carnage3D](https://github.com/codenamecpp/carnage3d), verified via black-box DOSBox-X probes and RAM dumps.
- **2026-11-27. M7: the mission VM follows DOS `MISSION.INI` interoperability semantics.**
  - **Evidence:** [AmiGTA1](https://github.com/angree/AmiGTA1) (`native/gta_script_run.c`), `MISSION.INI` scripts, and DOSBox-X probes/RAM dumps (`docs/MISSION_VM.md`). AmiGTA1 differs from DOS GTA in ways the stock scripts rely on:
    - **The rate:** the script runs once a game frame (23.333 Hz), not at 25 Hz.
    - **Pay:** most commands pay `p5` on success, where AmiGTA1 pays on 17 named ones. GTA's scripts carry a `p5` on `SURVIVE` 94 times and on `DISABLE` 27 times.
    - **Missing labels:** a jump to a missing label lands on command 0 (`DONOWT`) and idles there, holding its slot. AmiGTA1 ends the process. The scripts have 42 such jumps.
    - **`RESET`:** it re-arms the triggers of the processes it ends, and `RESET_WITH_BRIEFS` is a different command.
    - **The rest:** `SURVIVE` keeps its counter in the command and lasts one frame longer; `STARTUP` runs once a game; `KICKSTART` records its children in a spare declaration and rewrites its own p4 and p5; triggers have a waiting state.
  - **Decided (by the owner):**
    - `docs/MISSION_VM.md` holds the neutral behavioral specification for the VM.
    - [AmiGTA1](https://github.com/angree/AmiGTA1) is the primary guide to what each command is for and how the world serves it (its `gta_script_world` callbacks become `ScriptWorld`).
    - Each command's behavior is verified via black-box DOSBox-X probes and RAM dumps when AmiGTA1 or `MISSION.INI` leaves a question.
  - **What follows:**
    - AmiGTA1's job scripts still drive the playthroughs, but their expected pay and timing are taken from the original.
    - Nothing of the VM is compared with AmiGTA1's interpreter in the oracle (the oracle's policy: no new patches).

- **2026-11-27. M7: the mission VM keeps the 1997 table numbers, and an unknown command never succeeds.**
  - **Evidence:** `MISSION.INI` files, [AmiGTA1](https://github.com/angree/AmiGTA1) (`native/gta_script.c`), data-segment name tables, and DOSBox-X probes (`docs/MISSION_OPCODES.md`).
    - The vocabulary has 72 declaration kinds and 150 commands; a name's position is its numeric ID.
    - Every command line is read as its label, the name and five numbers into a 22-byte record. The reader counts numbers, not lines.
    - An unknown declaration kind stops loading (error -171). An unknown command loads as opcode 0xFFFF and halts execution when a process reaches it (error -182).
  - **Decided:**
    - `ppc_sim::mission::Op` and `DeclKind` number every entry as GTA8.EXE does. That includes the eight AmiGTA1 numbers from 150 and 200 up, and the original's unused entries. Probes of the original's RAM then read the same numbers.
    - The VM logs the section and line of a command it does not carry out, and never takes that command's success path. The original stops the game there; AmiGTA1 takes the success path and counts the command.
    - Coverage counts the single-player sections only (multiplayer is out of scope), by name and by line. `ppc_sim::mission::IMPLEMENTED_OPS` and `READ_DECLS` are the record of what is done, and the doc's tables are generated from them, checked by `cargo data-test`.
  - **Found on the way:** London's executables have their own command tables (`RED_ARROWCAR`, `PLAYER_DRIVE_BY`, `PLAYER_DRIVE_BY_OFF`), and London 1961 has a command line with a sixth number. All three wait for M11.

- **2026-11-27. M6b: the tank crushes what it touches.**
  - **Evidence:** the owner's play under DOSBox-X (`docs/M6B_PROBES.md`, the tank). It drives straight through cars, the bus and people. Cars and the bus blow up on touch, and people are run over. Nothing stops or pushes it. A parked Bulldog it drove into was written off and paid 100.
  - **Built:**
    - `Traffic::crush` takes the place of the stop at the contact (`sweep_box`) and the ram for the tank. Each fleet car it touches is written off on the spot, his doing. So it blows up on the next game frame and pays as his wreck, and the tank drives on, undented. A police car touched still brings the wanted level, as a ram does.
    - No blast harms him in the tank (`World::harm`, `World::driving_tank`). The cars it crushes blow up against it, and in ppc-sim a blast had killed anybody in any car.
    - People: no change. The car's rule (5 units) already runs them over, because the tank is past that speed within a few ticks of pulling away.
  - **Armour, agreed with the owner:** in `GTA8.EXE` a rocket at a tank makes it vanish, then the game stops with `ADDING TWICE`. We don't copy the crash: a rocket or shell writes off a tank as it does any car, which ppc-sim already did.
  - **Ours:**
    - A blast spares him in the tank even when it is a rocket's; nobody has fired one at a tank with him in it.
    - A car the script keeps from harm is driven through untouched.
    - A tank creeping from rest still shoves people for its first few ticks, as any car does (not measured).
  - **Checks:** `tools/scripts/tank_crush.txt` (NYC's tank through two cars), synthetic `the_tank_writes_off_every_car_it_touches_and_drives_on`, `the_tank_runs_people_over` and `a_rocket_writes_off_a_tank_like_any_car`.
  - The oracle is not affected: AmiGTA1 has no tank to drive in its runs.

- **2026-11-27. The oracle becomes a regression net, not the reference.**
  - **Why:**
    - ppc-sim's fidelity now comes from headless DOSBox-X probes, RAM dumps, and the owner's checks.
    - Each move towards the original needed a perl patch to AmiGTA1's C to keep the oracle matching. There were 16 (9 for the traffic, 4 for the weapons, 2 for the crowd, 1 for the score), about 1,000 lines. They restate ppc-sim's own rules in AmiGTA1's code, so where they apply the oracle checks ppc-sim against itself.
    - Where ppc-sim is more faithful than AmiGTA1, matching AmiGTA1 is no longer the goal.
  - **What it still gives:** a tick-by-tick check of what the two still share: walking, the car's physics, the trains and much of the fleet and the crowd. It catches a regression on the tick it appears, which `# expect:` lines and hashes do not.
  - **The policy:**
    - No new patches to AmiGTA1.
    - When ppc-sim leaves AmiGTA1 on purpose, turn that comparison off (take the script out of the oracle, or stop comparing that trace line) rather than patch the C.
    - Retire a subsystem's comparison once it is mostly ours, after checking that the data tests' `# expect:` lines and the synthetic tests cover what the oracle was checking.
    - Keep it longest for walking, the car's physics and the trains.
    - Principle 8 (AmiGTA1 is the floor) still says what to build. This changes only how it is tested.
  - **Retired the same day: the weapons and the score.**
    - The five scripts that fire a gun (`rocket`, `rocket_close`, `rocket_wall`, `flame`, `shoot_ped`) no longer run through the oracle. They stay data tests with their `# expect:` lines. `rocket.txt` now also expects the chain's second pay (`score: wreck +200`).
    - The wall fire (one fire, 10 px back along the rocket's line, 1100 ticks) was checked only by the oracle. `synthetic.rs` checks it now.
    - The shot, blast and fire lines (`w`, `x`, `h`) are no longer printed or compared, and `Weapons::trace_lines` is gone. The walk harness's `s` line keeps only his health.
    - `weapons_clock.pl`, `weapons_wallfire.pl`, `weapons_chain.pl`, `weapons_water.pl` and `score_streak.pl` are deleted. The harnesses link AmiGTA1's `gta_weapon.c` and `gta_score.c` unpatched, so the street around the player is still AmiGTA1's whole street. The walk harness has no guns now; its punch stays, since the crowd is still compared.
    - Every oracle run still matches without the five patches: 73 runs, being 10 scripts, 24 random walks, 24 random drives, 3 of the trains and 12 of the traffic. So nothing still compared had depended on them. 11 patches are left: 9 for the traffic and 2 for the crowd.
  - **Next to retire:** the fleet's comparison (9 patches, `oracle_traffic` and the `f` lines), once the traffic's own measurements are in and the data tests cover them. The crowd's 2 patches stay while the crowd is compared.

- **2026-11-27. M6b: traffic light cycle.**
  - `traffic_lights.probe` captures both axes of a NYC crossing. At 23.333 Hz, each road shows green for 96 frames, amber for 40, red for 176 and amber again for 40. The handover keeps the other road red. Two crossings switched together, so the game and the AmiGTA1 oracle use a single level clock, starting with north–south green.
  - The MIAMI visibility check exposed roadblock officers reusing slots occupied by visible pedestrians and bodies. Reusing an occupied slot now requires its occupant to be out of view.
  - `traffic_gate` uses the DOS clock and checks in-view disappearances by car serial. `traffic_contact.pl` mirrors the port's fleet collision correction. The shallowest overlap determines separation, and the closing axis determines the impact impulse.

- **2026-11-27. M6b: the tank's cannon and turret, and the chain's timing and pay, ported.**
  - **Cannon:** fires only in a kill frenzy (`World::in_frenzy`: the script's, via `World::start_frenzy` until M7 brings the script, or the frenzy crate's). 99 shells a frenzy, one every 24 game frames held (`weapons::Cannon`). A shell (`Kind::Shell`) leaves the muzzle 26 px out, along the turret, at 7 half-px a frame plus 3 a frame up to 17, and bursts on whatever a rocket bursts on.
  - **Turret:** Tab with Left/Right turns it 8 a game frame (`tank_turret_rate.probe`, headless: a turn in 1.37 s) instead of steering the hull. It is held relative to the hull, so it turns with the hull as he steers, and a tank's Tab sounds no horn (both measured by the owner; that nobody pulls over follows, unmeasured). Drawn as style objects `0x21` and `0x22` in the app and in `ppc-tool run`; the shell is drawn as the rocket, as in the original.
  - **Chain timing:** a car written off where it stands blows up on the next game frame (`cars::HIT_FUSE`); one a blast writes off, 10 game frames later (`cars::BLAST_FUSE`). The pistol's write-off measured the same one frame. Fuses burn on the game frame, every fuse first and then the blasts, so a chain's step does not depend on the cars' order in the fleet. The player's own car keeps AmiGTA1's 120 ticks, unmeasured.
  - **Pay:** each wreck the player caused pays 100, doubling along the streak (`Score::wreck`), and nothing at 8 blocks or more from him on either axis. The streak window moves to game frames, 13 of them (557 ms): AmiGTA1's 20 ticks (400 ms) is shorter than a chain's 10-frame step, so it would have broken after the first car. The rocket's and the shell's direct hit no longer pay AmiGTA1's extra 100.
  - **Oracle:** `weapons_chain.pl` and `score_streak.pl` give AmiGTA1's copy the same fuses, sweep, pay and window, and `fleet.h` ticks the score on the game frame. AmiGTA1 keeps no attacker mark, so there every wreck near the player pays; the scripts it runs wreck only his.
  - **Found on the way:** `GTA8.EXE`'s screen is not square. A block is about 110 screen px across and 91 down, so a distance read down the screen at 108 px a block is 1.2 times short. The barrel's tip, so read, had given a 22 px muzzle; across the screen it is 26. Earlier M6b readings taken up or down the screen may want checking.

- **2026-11-27. M6b: a far wreck pays nothing; chains and their streak timed.**
  - **The far-wreck rule:** in `GTA8.EXE`, a car the player wrecks pays only within 7 blocks of him. The owner's shells paid from 6 blocks and not from 10 to 65 (`tank_range`, test plan A5). A headless chain (`tank_chain`) paid for its cars at 4 to 7 blocks and not at 8. ppc-sim pays at any distance. It was agreed with the owner to take the cut-off as measured, straight ahead only. Later the same day the owner settled the rest: it is a square, it applies across the screen too, and a rocket's wreck follows it. ppc-sim already did all three. Whether it counts from the player or the camera is not known.
  - **Blast reach** (`tank_blast_reach`, `tank_blast_reach_15`, headless): a wreck's blast wrote off a car 1 block away but not a lone one 1.5 or 2 blocks away, as ppc-sim's `BLAST_CAR_PX` (1 block). No change.
  - **Chain timing, frame by frame** (`tank_chain_view`, headless): the car a shell hits blows up 1 game frame later. A car a blast writes off blows up 10 game frames (≈430 ms) later. ppc-sim burns every write-off for 2.4 s first.
  - **The streak:** each further car in a chain pays double: 100, 200, 400, 800, 1600, 3200. ppc-sim pays a flat 100.
  - Ported the same day with the tank's cannon (the entry above).

- **2026-11-27. M6b: the Hare Krishnas and GOURANGA!**
  - **Evidence:** `ENGLISH.FXT` (`8787` `GOURANGA!`), [Carnage3D](https://github.com/codenamecpp/carnage3d)'s remap list, [AmiGTA1](https://github.com/angree/AmiGTA1) (`native/gta_score.c`), DOSBox-X frame captures & RAM dumps (`krishna_walk.probe`, `docs/M6B_PROBES.md`), and the owner's K1–K9 (`docs/M6B_KRISHNA_TEST_PLAN.md`).
    - The 100th passer-by made becomes a leader, with 6 followers in single file. The count clears when the leader dies.
    - The followers trace his path at a steady gap (K9).
    - The leader follows the player when the player is the first he finds within half a block (seen in K9).
    - A Krishna scores as type 7, doubling from its base by any weapon (K2, K6). The 7th in a streak adds 12,300 × the multiplier, 25,000 in all for a line run over (K7).
    - GOURANGA! by rocket or by fire was not tested. Taken as an educated guess with the owner: both give it, since the check counts only the Krishnas in the streak.
    - From the owner's play: someone a blast sets alight pays as burnt when he dies. ppc-sim, like AmiGTA1, had paid nothing; now it does (`Peds::take_owed`).
  - **Built:**
    - `ppc_sim::peds`: `Peds::make_line`, `mode::FOLLOW`, `line`, `Peds::made`.
    - `score::kind::KRISHNA` and GOURANGA! in `Score::event`, logged by `World::gouranga`.
    - Every type but the passer-by now doubles from a base of 1 too (verified via DOSBox-X scoring probes). Rams and car thefts pay 10, 20, 40 … and 100, 200, 400 …. The oracle takes the same rule in `tools/oracle/score_streak.pl`.
  - **Removed:** ppc-sim's +500 for any 4 people run over.
  - **Ours:**
    - The line's followers take free slots, or new ones beyond the crowd's, rather than letting anybody go.
    - The leader lets the player go when the player gets into a car.
    - "The first he finds" is taken as the nearest.
    - AmiGTA1 has no Krishnas, so the oracle's runs turn the line off (`Peds::krishnas`).
  - **Tests:** five new tests (one unit, four synthetic) and the redone `friendly_fire_groups_and_gouranga_bonus`. In NYC the line came at 51 s on foot; the original's headless walk had one at 52 s. Its timing is M8's.

- **2026-11-27. M6b: the pull-over drives on.**
  - **Measured by the owner** (P1–P6): only while TAB is held, in any car. The siren left on does nothing. The cars react from about 2 blocks, the next lane too. They move over a little and don't stop.
  - **Read from `GTA8.EXE`:**
    - The look tests points 1 to 5 blocks ahead against a box of the player's car that we have not read. The first car it meets, in ordinary traffic, gets a kerb lane target, 7 or 55 of 64 against 31. The target flips where that side is road.
    - The car keeps its speed with the throttle cut, so it never stops. It goes back to the middle when its side meets a building.
  - **Built** (`Traffic::pull_over`):
    - 2 blocks ahead, 48 px either side;
    - 12 px to the kerb on the right, or the left where the right is road (`Car::pull_left`);
    - the speed it had, held; `hold::PULL` and the stop are gone.
  - **Ours:** back to its lane at its next turn, lane change or crossing, or 3 s after the look last found it.
  - **Test:** data test `the_car_ahead_pulls_over_for_the_horn`, redone.

- **2026-11-27. M6b: shots fly on over water.**
  - AmiGTA1 stops every shot whose block on its own layer is water, as a wall: a rocket or shell bursts, a bullet splats. It only happens off a beach or from in the water, where the water is level with the shooter.
  - In `GTA8.EXE` none of the tank's shells met water at their own height. The owner's call is that a shell, a rocket or a bullet does not burst on water, only on what it hits. The drowning probe bears it out: `combat_drown_held2`'s bullets, fired from in the water, were caught in flight.
  - `ppc-sim` now stops shots only at walls (`Weapons::fly`). The oracle takes `tools/oracle/weapons_water.pl`. Synthetic check in `weapon_fire_rates_projectile_speed_and_splat_lifetime_match_original`: a rocket and a bullet cross 2 blocks of water to the wall beyond.

- **2026-11-27. M6b: a rocket's fire on a wall.**
  - In `GTA8.EXE` a rocket, or a tank shell, bursting on a building wall leaves one fire, which burns about 22 s. The owner timed it by hand under DOSBox-X (`tank_burst`, B3 and B5). AmiGTA1 lights three for 250 ticks (5 s).
  - `ppc-sim` now lights the middle one only, for `WALL_FIRE_TICKS = 1100`. The oracle takes `tools/oracle/weapons_wallfire.pl`, so `rocket_wall.txt` still matches tick for tick.
  - The script explosion's two fires keep AmiGTA1's 250 ticks until they are measured.

- **2026-11-26. M6b: the ped counter-punch.**
  - On the tenth punch that lands on a ped, the ped turns to face him and hits back: the player is down for about two seconds (`World::knocked`, 100 ticks; no walking, firing or boarding), with no health or armour lost. The wheel resets at once, so it has 11 steps; AmiGTA1's has 13, whose last two are no-ops, so the oracle takes `tools/oracle/ped_counterpunch.pl` (wheel of 11, the ped turns, `walktrace.c` knocks him down) and `tools/scripts/counter_punch.txt` covers it (`cargo oracle-test`: 90,077 ticks match).
  - Not modelled: the ped's punch animation (`0xa9`) and the player's exact fall frame (`0xaf`): the knocked player shows the lying-on-his-back frame.

- **2026-11-26. M6b: explosion score attribution.**
  - A car blowing up pays the player 100 only when he caused it (`Car::player_kill`, set by his bullets, flames, rockets, blasts, ramming and bombs; wreck blasts inherit the owner). Test `a_car_blowing_up_pays_only_when_the_player_caused_it`; `cargo oracle-test` unchanged.
  - Left for later: a lone rocket kill pays 100 in the original and 200 here, and the chain streak (`+200`) and pistol kill (`+150` then `+100`) are not modelled.

- **2026-11-26. M6b: the type-4 tanker bomb.**
  - New `combat_tanker_bomb` overlay (`ppc-tool probe-overlay combat_tanker_bomb`): unmanned `SETBOMB 4` Tanker and Bulldog and a plain Tanker to rocket, and a driven `SETBOMB 4` Tanker and Bulldog with a runway to a wall. Owner-observed in DOSBox-X: a bomb goes off as four corner blasts then one centre blast, on the Tanker and the Bulldog, driven or parked; a plain Tanker blows up as five blasts in a line.
  - `ppc-sim`: type-4 bomb fires above damage 10 (`BOMB4_DAMAGE`), bomb detonations use `Weapons::bomb_blasts`. Details in `docs/M6B_PROBES.md`.
Each entry: date, decision, why.

- **2026-11-25. Unlisted FXT hotkeys (police toggle & three zoom levels) are not pursued.** Per owner decision after the initial `traffic_controls.probe` sweep (`docs/M6B_PROBES.md`), original DOS key-binding discovery for these unlisted FXT toggles is skipped; PPC keeps the 1997 README key layout and its existing zoom and debug bindings (`docs/PARITY.md`).

- **2026-11-25. Original DOS parity for the fire-key latch across `WASTED` is not pursued; PPC adopts AmiGTA1's latch-clearing behaviour.** Agreed with the owner after synthetic probe `combat_wasted_latch3` hit `Error 174.219` at respawn and before running the NYC-overlay follow-up.
  - `World::step` (`crates/ppc-sim/src/world.rs`) event-latches `arms.fire_held` against raw unmasked `Buttons::FIRE` (`prev_fire`, included in `World::hash`), so `arms.disarm()` on `WASTED` keeps `fire_held` cleared across both 150-tick hospital respawns and immediate `!live_city` respawns until `FIRE` is released and pressed again.
  - `tools/oracle/walktrace.c` clears `fire_held = 0` on `WASTED` (`health <= 0`) to match `gta_main.c` and `ppc-sim` on `rocket_close.txt`, covered by `fire_key_latch_clears_across_wasted_until_released` in `crates/ppc-sim/tests/synthetic.rs`.

- **2026-11-24. Car door axes (`rpy` longitudinal, `rpx` lateral), car-over-ped layering, forward blocked-door exit, flush-wall vault turn, and outside slide-under match `GTA8.EXE`.**
  - Under DOSBox-X (`docs/M6B_PROBES.md` Section 2: `getin_door`, `getin_far`, `getin_cop`, `getin_bike`, `vault_wall`, `vault_bus`, `vault_enter_wall`, `vault_bus_far2`, `vault_blocked_{car,bus,north,corner}`):
    - `CarDoor` stores `rpy` first (longitudinal along the body) and `rpx` second (lateral). `cars::{door_point, door_pos}` and `peds::pull_place` had used `d.rpx / 2` as `along`, putting the player forward beside the wing (in front of the open door blade) on saloons and mid-body on Coach (`+25` vs `+50`).
    - `GTA8.EXE` draws vehicles and open door deltas (`6..9`) over entering/exiting/sliding players (`World::player_under_car` in `ppc-app/src/scene.rs` and `ppc-tool/src/run.rs`), while vaulting (`91..94`) and bikes (`81..88`) draw over vehicles; `ENTER_SEQ = [26,26,27,27,25,29..33]` turns `face - 32` on frame `27` without sliding along the body; `EXIT_FRAMES = 8` (`016..023`); bikes mount (`81..83`) and dismount (`86..88`) immediately facing `face - 64`.
    - Pressing `Space` flush outside a Coach (`vert = 24`) slides underneath (`SLIDE_UNDER = 41`); far-side `Enter` on a Coach detours round the nearest end (`cars::far_side_around`); `Enter` with a blocked door is refused; `Space` vaulting onto a wall turns 90° off the roof onto clear road rather than dropping into `BUILDING`; and blocked-door exit vaults forward along `+car.face` across both saloons and buses (`VAULT_HOLD_MAX = 30`). Because none of `tools/oracle/`'s harnesses (`walktrace.c`, `drivetrace.c`) invoke player `try_enter`/`try_exit`/`vault`/`slide`, `cargo oracle-test` stays unchanged and green.

- **2026-11-23. Weapons cooldowns, projectile flight and bullet splats run on the original's `23.333 Hz` clock (`Ratio(7, 15)`), with a five-frame splat.**
  - Under DOSBox-X (`docs/M6B_PROBES.md`: `fps_cal.probe`, `weapons_rate.probe`, `weapons_open.probe`, `weapons_ammo.probe`), `GTA8.EXE` runs on `70.081 Hz` VGA frame-limited to `23.333 Hz` (`3` VGA frames = `42.86 ms`/game frame). Pistol (`10` frames = `428 ms`, `2.333/s`), machine gun (`1`/frame, `20`-frame `BULLET_LIFE`), rocket launcher (`20` frames = `856.5 ms`, `1.167/s`), flamethrower (`9` visible frames / gone frame `10`), bullet splat (`5` frames ≈ `214 ms`), projectile speeds (`~7.6`, `~6.5..8.1`, `~3.6 wpx/frame`), and non-cheat `AMMO_PER_UNIT = 5` (MG and flamethrower) all follow `23.333 Hz`. AmiGTA1 left gun cooldowns (`10/1/20/1`) and projectile tables unscaled at `50 Hz`, while already scaling punches (`PUNCH_TICKS = 4`), explosions (`BLAST_TICKS = 4`), ground fires (`FIRE_TICKS = 250`, `FIRE_FRAME_TICKS = 6`) and car fuses (`CAR_FUSE = 120`) for `50 Hz`.
  - `crates/ppc-sim/src/clock.rs` adds `clock::weapons() = Ratio::new(7, 15)` (stepped in `World::step`, included in `World::hash`). `Arms::tick` decrements cooldowns and triggers guns only on `gun_step`, latching presses and holds in `fire_queued` between steps so 1-tick taps are not dropped while leaving `punch_left` at `50 Hz`. `Weapons::tick` gates splat countdowns (`SPLAT_TICKS = 5`) and bullet flight on `gun_step`, keeping `burn_fires`, `blasts` and `wreck_sweep` at `50 Hz`.
  - `tools/oracle/weapons_clock.pl` patches AmiGTA1's `gta_weapon.c` with `s->ticks = 5` and `ppc_weapons_set_step` (`fleet.h`, `walktrace.c`, `drivetrace.c`), keeping all walk/drive oracle traces and `wasm_matches_native` tick-exact.

- **2026-11-21. The game is read from the archive it came in; the web app is a static bundle hosted on GitHub Pages or Vercel.** Asked by the owner: players select their `.rar` or `.zip` instead of unpacking it.
  - The archive directory (RAR 5 from RARLAB's technical note, ZIP from PKWARE's APPNOTE) is our own code, behind an async read-at-offset trait, so the browser reads only the slices it needs from the chosen `File`. About 41 MB of the 215 MB Director's Cut archive, without loading the archive into memory. RAR 5's LZ comes from the `rars` crate's decoder (Apache-2.0, `default-features = false`: no writer, crypto, recovery or threads). Of the pure-Rust RAR crates on offer it was the only one with real use behind it, and we read its source before taking it. ZIP's deflate comes from `miniz_oxide`. Every member is checked against its CRC-32.
  - Each member must unpack alone. Solid RAR, RAR 4, volume sets and passwords are refused with a message. The owner's archive is non-solid RAR 5; RAR 4 is a possible later addition (`rars` decodes it too).
  - Desktop order: `--data`, `PPC_DATA`, `ppc.local.toml`, an archive beside the program (or its app bundle), the archive chosen last time, then a file dialog (`rfd`). The winit event loop is made before the dialog, because on macOS winit must own the application object.
  - Web: a start screen telling the player to search for the game, then **Select game archive**; the unpacked level files are cached in IndexedDB as before. A content security policy limits the page to its own site.
  - Hosting: the bundle is static, so the suggested multi-service Vercel layout (one service per native crate) does not apply. There is nothing to serve but files, and no service calls another. One build script (`tools/web/build.sh`, Trunk pinned by SHA-256) serves a GitHub Pages workflow and a plain static `vercel.json`.
  - Touch screens get buttons along the bottom for the keys. They are held in the controls like keys, so they reach the simulation through the recorded input.

- **2026-11-21. The weapons and the score are AmiGTA1's, measured against it; where it chose for itself, so do we for now.**
  - Ported from `gta_weapon.c` and `gta_score.c`, whose rules AmiGTA1 read out of the original (its header notes: muzzle offsets, speeds, ranges, hit order, blast rings, bullet damage by class, award types and reasons, heat per crime, each city's thresholds). The walk oracle compares every shot, explosion, fire and score on every tick, and matches.
  - A crate holds the original's rounds, 20/20/5/10. AmiGTA1 triples them because it has no crates; ours come in the next stage.
  - Kept from AmiGTA1, **(verify)** in M6b: the bullet's splat shows for 8 ticks (the original leaves an object on the map); every car that blows up pays the player 100, whoever wrote it off.
  - Ours: the fire key is read from each tick's buttons. AmiGTA1 latches it on the key's events and clears the latch on WASTED, so a key still held does nothing until pressed again; ours punches again at once. A drowning man cannot fire (AmiGTA1's test lets him). Both **(verify)**.
  - The player is a target the weapons see where he was at the end of the last tick, which is AmiGTA1's order. So a driver who stays in his car until it blows up is inside its blast and dies, as in the original.
  - Keypad `*` gives every gun 99 rounds. That is the original's key for it, which needs a name-entry cheat; until the cheats come (M8) it is always on. The original's keys keep their actions (the decision below).
  - The traces now give the player's animation in AmiGTA1's numbers (vault 7, slide 8, punch 9), where they had our own order; no compared trace had shown a vault or a slide.

- **2026-11-21. The counter-punch and special ped groups move to M6, gang roles to M7.** Agreed with the owner.
  - Each needs a system that comes later. The counter-punch needs the player's punch (M6). The special groups exist for the bonuses (M6). Gangs are made only by the mission script (M7).
  - None has enough evidence to build from. AmiGTA1 has only the punch counter's last two steps, an unread state machine for the gang AI types, and no Hare Krishnas or Elvises. Carnage3D's mission-writing notes name ped type 143 as the Hare Krishnas, and its 60-second spawn timer is its own guess.
  - So each goes to its milestone with its facts to gather in M6b, rather than being invented now. That closes M5's gap list.

- **2026-11-21. The junction wobble and the corner landing are closed on measurement; cars still do not steer inside a crossing.**
  - Measured over the gate's twelve runs (`cars_keep_their_lanes_through_junctions`). Of 3,351 crossings, no car turned twice in one. The wobble AmiGTA1 describes came from cars with no route re-rolling their heading every tick; with our routes (the earlier gate fixes), cars on that fallback are 0.2% of moving car-ticks.
  - Of 2,126 straight crossings, 14 end more than a pixel off their line. Of 2,282 turns, 15 are more than a pixel off 40 ticks later (AmiGTA1's `stat_slide`). The test holds both under 1%.
  - The four worst landings are not landing errors. In three, a bus standing mid-turn swings its tail into the next lane and shoves a car that has already landed. The fourth is a bike whose U-turn was interrupted.
  - The worst crossing: a car set off from the kerb a block before a crossing, entered it 24° off square, and crossed diagonally into the next lane (27 px), because a car holds its heading inside a junction box. AmiGTA1 chose that rule on measurement: steering inside crossings made cars book diagonal footprints, box waiting rose from 6,851 to 8,292 car-ticks and flow fell from 93.5% to 92.25%. One crossing in 2,126 does not outweigh that, so the rule stays.

- **2026-11-21. The pull-over is built from AmiGTA1's note, with our numbers where it is silent.**
  - Evidence: AmiGTA1's `special_key` note (`gta_main.c:3957`): the original's routine looks up to five blocks ahead for a car and makes it pull over, lane offset 7 or 0x37 of 0x40 instead of the middle's 0x1f, in its own state (`car+0x11f == 1`; `gta_traffic.h`). The routine handles the key in a car, so both the horn and the siren do it, while the key is down.
  - Ours: the look takes the nearest car whose centre is within half a block of his line. It must be ordinary traffic driving along its lane, with its block and the next two plain road, so it never stops in a junction. It moves to the kerb on its right (16 ± 12 px, from the original's offsets) at 2 speed units, and stops within 2 px of it. It stays three seconds after the key last found it, then drives on. Standing there counts as no jam, so none of the stuck rules fire. A turn, a lane change or a booking ends it.
  - Every number in that list is **(verify)** in M6b. Precedent: the camera's zoom curve, built provisional for the same reason. Nothing in the oracle presses TAB, so every oracle run is unchanged.
  - London drives on the left (M11), where the kerb is on the left.

- **2026-11-21. The player's siren and horn, from AmiGTA1's `special_key`.** Models 4, 5 and 0x2a (the police car, the ambulance, the fire engine) have a siren. The first press puts it on and it stays on. A press after that sounds it (the yelp) for as long as the key is held, and letting go goes back to on. Getting out puts it off. Any other car sounds its horn while the key is held. On foot a press is a shout, whose sample is the sound's to pick (M8).
  - AmiGTA1 drives this from key events. Ours takes the presses and releases from each tick's buttons, which is the same thing. Its script order `tab N` holds the key across waits, as AmiGTA1's harness does.
  - Ours: his car shows its lights, lighting deltas 15 and 16 turn about every ten ticks. In the original the same byte (`car+0x113`) switches the siren and the lights. AmiGTA1 flashes them only on its dispatched cops.

- **2026-11-21. The original's keys do what they did; debug keys keep off them.** Asked by the owner.
  - Evidence: the 1997 DOS README's key list (pieter.com mirror of the demo's `README.TXT`). The default layout uses the arrows, Space (brake, jump), Enter (in and out), Ctrl (fire), Z and X (previous and next weapon), Tab (horn), F1 to F4 (network messages), F5 (retune the radio), F6 (pause), F7 (repeat the pager), F9 (the area's name), F10 (repeat the last message), F11 (screen mode) and Esc (quit). AmiGTA1 agrees on every in-game key it ports.
  - F8 is not in the README. The game's text has strings for a frame-rate limiter going on and off, and the Windows re-release puts that toggle on F8, so F8 counts as the original's too.
  - The game's text also has toggles for the police and for three zoom levels whose keys the README does not give: **(verify)** in M6b before binding anything new.
  - Changed: the debug overlay moves from F1 to the backtick key, and F6 now pauses (no time reaches the simulation). Our free look (F), straight down (R), fly (C) and zoom (`+`/`-`, PageUp/PageDown, the wheel) are on keys neither of the original's layouts uses, so they stay.
  - Shift (walk) and the WASD aliases are ours too. They sit on keys of the README's second, "Classic" layout (Z/X turn, U/I forward and back, P brake, W enter, 9 fire, Tab and Left Shift weapons, S horn). If we offer that layout (M12, key rebinding), those aliases go while it is chosen.
  - Kept for later: F5 with the radio (M8), F7, F9 and F10 with the HUD's messages (M7), F8 and F11 with the settings (M12), Esc's confirmation with the front end (M8).

- **2026-11-21. The last of the gate: spawning clear of bodies, following round a turn, stopping by the nose; the oracle carries them.**
  - Spawning: four of the five bumps left in the gate were new cars put down on another's body, the nose of a car waiting at a corner or one changing into the lane. AmiGTA1 asks only whether the lane has room. Ours (`Traffic::body_in_way`): no car's body may touch the box the new car would take (at the block's middle, wide enough for the kerb lane, 2 px spare at the ends). `tools/oracle/traffic_spawn.pl`.
  - Following round a turn: the fifth was two cars turning through one corner. Halfway round, the nose points across the corner and the car ahead in the street being turned into falls outside the strip a car watches. Ours: while turning, it looks along that street too. Added to `traffic_follow.pl`.
  - A shoved car's lane: a bus pushed past the middle of the pavement block beside its lane found only more pavement on the nearer side. `lane_block` now tries the other side too (`traffic_rejoin.pl`).
  - Stopping for a light by the nose: what pushed that bus was the traffic across the crossing clipping its nose. AmiGTA1 holds a car at a red light once its middle is on the stop line, which leaves a bus half a block into the crossing. Ours: the light also holds a car once its nose would reach the box (within its stopping reach, the box gate's own test), where the block before the box is a stop line. The longest waits at the crossing by (61,52) fell from 48 to 58 s to 16 to 35 s. `tools/oracle/traffic_stopline.pl`.
  - Built without either new patch, `oracle_traffic` differs (from line 96,243 and 9,469 of a (64,64) run).

- **2026-11-21. A car follows only what is on its way; the oracle carries the change.**
  - The loop by (106,114) still jammed in one seed once its corners were fixed. Traced at the jam: every car stood behind another, and round the loop each wait was for a car the waiter would never reach. A car follows whatever is straight ahead of it within four blocks, and a northbound car about to turn east queued behind a westbound car beyond its corner, a southbound one about to turn west behind a car turning out of the next street. Round a closed loop of one-way streets those waits joined into a ring.
  - Ours (`Traffic::turn_ahead`): where a car's route turns within four blocks, a car straight on past that corner is not one it follows. Cars before the corner and in it still are. The loop keeps 57 to 59% of its fleet moving, its longest wait 15 s (from 8 to 25% and up to two minutes). `tools/oracle/traffic_follow.pl`; built without it, `oracle_traffic` differs from line 681 of its first run.

- **2026-11-21. Long vehicles take their corners; the oracle carries the change.**
  - A bus came to a corner of a one-way street whose far side was a building or grass, and stopped there for good with its street queued behind it (a 198 s wait at (98,228) in the gate). AmiGTA1 asks whether a vehicle fits lying along the way it is leaving, in the block it is in and in the next: so the bus was refused the move into the corner, since its nose would reach the building if it drove straight on, which at a corner it does not; and once it had turned in the corner, its tail still over the verge, it was refused the way out.
  - Ours (`roads::fits_entering`): a move is judged by the block it enters, as the car comes in. Lying along its way where it may go straight on; at a corner, along the street it turns into. The car is already where it is.
  - Two follow-on changes: a turn the car must make at a corner with no way on starts though its nose is not yet straight (a bus pushed askew by the car beside it entered a junction box, where nothing steers, crabbing; its turn waited to straighten and it left by the far side onto the pavement), and a car refused its turn at such a corner because the street beyond is full waits until it has room, rather than AmiGTA1's half second before forcing in, which put it into the back of the queue.
  - `tools/oracle/traffic_fits.pl` and `traffic_corner.pl`; built without `traffic_fits.pl`, `oracle_traffic` differs from line 8,444 of a (61,52) run.
  - The gate's overlap check now tests the two cars' bodies as boxes on their headings (`geom::box_hit`, the fleet's own collision test), allowing 2 px at the ends and 1 at the sides. AmiGTA1's measures along the first car's nose, which halfway round a turn counts a car passing in the next lane as one in front: most of the corner "overlaps" were that.

- **2026-11-21. A car shoved out of its lane drives by its own lane; the oracle carries the change.**
  - Of the dead-end stops left after the corner fix, most were cars a collision had pushed a pixel or half a block over a lane line, into the lane beside going the other way or onto the kerb. AmiGTA1 drives a car by the block under its middle, so such a car had nowhere legal to go and stood until out of sight. AmiGTA1 does pick the lane beside when a knocked car comes to rest, but the lane keeper resets the line to the block under it the next tick, and a car only pushed gets nothing.
  - Ours (`Traffic::lane_block`): a car driving normally (not turning, changing lanes, reversing, crossing a junction or on police business) whose block does not go its way, while the block beside it on the nearer side does, drives by that block. Its route, junctions and lane line are its own lane's, and the lane keeper steers it back. Tried first as a lane change started from the dead end; that waited for the block beside to be empty, which never happens to a car queued in its own lane with its middle a pixel over the line.
  - In the gate's twelve runs, cars stranded ten seconds out of their lane with nowhere to go fell from 4 to none, and ticks with a car off the road from 2,326 to none. `tools/oracle/traffic_rejoin.pl` makes the same change to the C; every oracle run matches, and built without it `oracle_traffic` differs from line 127,492 of a (108,228) run.

- **2026-11-21. A car turns its corner or waits for it; the oracle carries the change.**
  - The traffic gate found NYC's loop of one-way streets by (106,114) jammed solid. Traced: a car on its route came to a corner where the street turns and there is no way on, its turn was refused because the street round the corner was busy, and it drove straight on at full speed onto the pavement, where with no arrows under it it stopped for good. Two faults, both AmiGTA1's: a turn begun a block early asked whether the block beside the car had room, which is the far lane of the street it turns into, so a car was refused for traffic coming the other way; and a refused car carried on as if straight on were open, which only a junction makes true. AmiGTA1 has only a car on a long route wait. Its in-view give-up then deleted the car six seconds later, which hid the fault; ours waits until out of sight, so the car stayed and the loop jammed.
  - Ours: the turn asks about the block beside the turning block, and a car refused its turn where its block's arrows or the road do not go straight on waits at the corner with the give-way brake. In the gate's twelve runs, cars that ran past a corner fell from 44 to none, and stops at a dead end from 47 to 12 (the rest are cars shoved out of their lane in collisions, and the off-road car at (97..101,228)). `tools/oracle/traffic_corner.pl` makes the same change to the C; every oracle run matches, and built without it `oracle_traffic` differs from line 7,426 of its first run.

- **2026-11-21. One light per crossing; the oracle carries the change.**
  - AmiGTA1 times a light from the 8×8-block neighbourhood of the block that asks, to keep neighbouring crossings half a cycle apart, and its comment says one crossing's stop lines always agree. They lie either side of the junction box, though, and on these maps they mostly fall in different neighbourhoods: 20 of NYC's 24 lit crossings, 21 of SANB's 28 and 18 of MIAMI's 27 had approaches on both roads green at once, and the junction bookings sorted out who went. Invisible until the lamps were drawn; drawn faithfully, they would have looked broken.
  - Ours: a light is named by its crossing, the root of its junction box (`Boxes::crossing`: the first junction block within two blocks). A car at a stop line asks about the box ahead of it, so a second crossing just behind cannot answer; a lamp about the crossing at its corner; a person waiting to cross about where he stands. This M5 change kept AmiGTA1's cycle and alternating 8×8 neighbourhoods. The M6b entry records the measured DOS cycle now used in the game.
  - `tools/oracle/traffic_lights.pl` makes the same change to the copy of `gta_traffic.c` under `build/`. Every oracle run matches; built without it, `oracle_traffic` differs from line 246 of its first run.
  - Lamps: where they stand and which road each is for is AmiGTA1's scan of the map's hint. AmiGTA1 draws them all facing south; ours face the drivers coming in (the lens is the sprite's front, as a car's bonnet is). Where a kerb lane runs past a T-junction's box rather than into it (23 lamps in SANB), the lamp faces the box beside it. Cars in such a lane never stop, as in AmiGTA1, since no box lies ahead of them.

- **2026-11-21. The camera's lead and speed zoom are simulation state; the camera never shows more than the simulation's view.**
  - Before, the lead and zoom were the renderer's, and the rings followed a fixed view on the player. Zoomed out, or led ahead at speed, the picture showed ground where people and cars come and go. Measured: the control run without the cap sees 2,369 of 2,445 comings and goings in sight.
  - `SimCamera` originally used Carnage3D's 0.35 s lead and a provisional 1.5× speed zoom. M6b replaced them with the DOS probe's stepped zoom curve and frame-based easing, giving about 2.05× ground coverage at full zoom. The lead follows the bonnet up to four blocks. AmiGTA1's oracle view (`SimView::AMIGTA1`) is centred and fixed-scale.
  - `SimView::GAME` grows from 10×6 to 12×7, measured on layer 1. All three cities have walkable ground there, and lower ground shows more of itself through a perspective camera. The default camera (8 blocks above a layer-2 street) shows 10.9 by 4.7 blocks there at 21:9, plus a block spare: the car is drawn up to a physics step (0.8 of a block) ahead of its last tick. The height leaves a 16:9 window room to zoom out as far as a 21:9 one. The crowd's pool scales with the view's area: 45, from 33.
  - The renderer caps the eye at the lowest ground plus `max_depth` for the view now and the window's shape, pillarboxes past 21:9, and interpolates the lead and speed zoom between simulation ticks. Scroll height and target elevation ease independently. Free look and flying are debug views and run without the cap.
- **2026-11-21. A car stuck at a dead end gives up only out of sight; the oracle carries the change.** AmiGTA1 deletes a car with nowhere legal to go after 300 ticks wherever it is, its one exception to never deleting a car in view (a long vehicle in a street it cannot leave). The pop-in check saw one vanish in SANB. Ours waits until the car is out of sight, as AmiGTA1 already does for a car abandoned in a queue. `tools/oracle/traffic_giveup.pl` makes the same change to a copy of `gta_traffic.c` under `build/`; every oracle run matches.

- **2026-11-21. The sidestep no longer spins people; the oracle carries the same fix.**
  - Found in play: near a car and a wall, people spun on the spot. A crowded ped's sidestep bends his heading a quarter turn for 24 ticks, and AmiGTA1 bends whatever heading he has. Its comment assumes every walking mode re-aims him each tick, but a wanderer with nowhere to be keeps his heading, and a fleeing one re-aims only every seventh tick, so the bend piled up a quarter turn a tick. A second effect: a side found walled was tried again the next tick, so a man along a kerb turned a quarter and back on alternate ticks.
  - Measured on NYC (eight random drives of 6,000 ticks): the longest run of hard turns, a quarter or more a tick, was 48 to 121 ticks in every drive; after the fix it is 4 to 6, all of them a man turning off a wall.
  - Fix: the bend is remembered (`Ped::bent`) and taken off before his next tick's aim, forgotten when the step itself turns him, and given up for the rest of the sidestep once that side is walled.
  - The bug is AmiGTA1's, so the faithful port had it and the oracle could not see it. The oracle now runs AmiGTA1's crowd with the same change, made by `tools/oracle/ped_sidestep.pl` on a copy under `build/` (each of its edits must apply exactly once). It keeps comparing everything else tick for tick, and it compares the crowd the game runs, not a spin nobody plays. `nobody_spins_on_the_spot` fails with AmiGTA1's rule (144 ticks of turning) and passes with ours.

- **2026-11-21. The crowd is sized to the view.** AmiGTA1 keeps 12 people, enough for its narrow screen; at the game's view (20 by 12 blocks against AmiGTA1's 10 by 8) twelve leave the streets empty. The pool is 12 × the view's area over AmiGTA1's, so 33 in the game and exactly 12 at AmiGTA1's view, where the oracle runs are unchanged. The fleet's walker list grew from 16 to 64 to take them all.
- **2026-11-21. Peds in the water drown.** AmiGTA1 lets a ped stand on water (only the player drowns). Ours goes under where he stands and is gone after 67 ticks, as the original's do. Nothing in AmiGTA1's crowd walks into water by itself, so it only differs when a shove, a fall or a drop puts somebody there; no oracle run does.
- **2026-11-21. AmiGTA1's four departures in the crowd are kept.** The port spreads corner targets across the pavement, steers and pushes close neighbours apart, suppresses new rests near a corner, and tosses a coin per turn when both sides have pavement. The M6b comparison found that DOS cycles four forward target offsets, handles contacts during individual movement, permits the resting gait without an edge check, and alternates between open sides with a shared toggle. See `docs/M6B_PROBES.md` for the measurements.
- **2026-11-21. Ped colours in the G24 style are measured.** The simulation dresses people in GRY remap tables, as AmiGTA1 does; the G24 has 64 ped remap CLUTs with no stated order. Every ped sprite through each CLUT against the GRY palette through every table, in all four styles, pairs them one to one (`PED_REMAP_TABLES`): each best match is within the sprites' own requantising error, the next best at least 60 times worse. `people_wear_the_same_in_either_style` draws all 22 of AmiGTA1's dresses in both styles; they agree to within 2.6 of 255.

- **2026-11-21. Traffic is AmiGTA1's, with its switches at their defaults.** AmiGTA1 carries about twenty experimental switches (`opt_*`), most of them off after its author measured them; the port keeps what the defaults run and leaves out the rest, so there is one behaviour to match and to maintain.
- **2026-11-21. Traffic keeps AmiGTA1's fixed array of 60 cars.** A new car is written into the next slot with only the fields AmiGTA1 sets, and keeps the rest from whatever car last used that slot (a lane change under way, a coast, a collision latch). Clearing them would be tidier but would part from the oracle in ways nobody could see the cause of.
- **2026-11-21. The traffic generator's seed is 64 bits**, as in AmiGTA1's host build. The route wander draws `(seed >> 16) % n` without a mask, which a 32-bit seed answers differently, and the host build is the oracle we can run. (The trains keep 32 bits; their draws are masked.)
- **2026-11-21. AmiGTA1 reads two locals before setting them** (`gta_traffic.c:5316`, the check that keeps a crossing's booking while a car waits just short of the junction). The result depends on whatever is on the stack. The oracle is built with them zeroed (`-ftrivial-auto-var-init=zero`) and the port treats them as zero, which turns that one test off. Worth reporting to AmiGTA1.
- **2026-11-21. The map's parked cars live in the fleet for the whole level** (replacing the stage-1 entry that kept them outside it). AmiGTA1 has none; the original parks some. In the fleet they are what AmiGTA1's cars left by the player are: traffic stops for them, the player rams them, takes them, and is held off them on foot, and trains crush them. They are never despawned, until he takes one; left again, it is an ordinary abandoned car. A vehicle with no door (a boat, the RC car) is placed locked. Two of them at rest do not push each other: the map parks some rows a few pixels into each other, and the fleet's collision would slide them apart at the start of the level.
- **2026-11-21. The fleet has 192 slots, not AmiGTA1's 60.** NYC parks 106 cars. AmiGTA1's 60 was memory on an Amiga; its own runs never come near it, so the oracle runs are identical (checked), and the stale-field reuse of a slot is unchanged below 60.
- **2026-11-21. A car the player leaves keeps its dents.** AmiGTA1 keeps its damage points but clears its dented panels when it goes back into the fleet; the original shows the same car. No trace prints the panels.
- **2026-11-21. The player's car is drawn on its physics clock.** It steps on 7 ticks in 15 (23.3 Hz); drawn between ticks it moved on one and stood on the next, which the owner saw as stutter. The app now notes when each step happened (from the 7/15 accumulator) and carries the car on at its last step's velocity and turn between steps, and gives the camera that velocity. Render only: the simulation never reads it. Measured at 60 Hz on a straight: a frame's move went from 0..35 render px to 7.6..8.2.

- **2026-11-20. The vault is AmiGTA1's, including where it is thin.** The vault moves him without asking the map, so a car parked against a wall can drop him into it; and the slide under a tall vehicle only carries him while one is already over him, so SPACE at a bus approached on foot lies him down for four ticks and stands him up again (AmiGTA1 ports the original's state 0x92, which is a shove). Both are for M6b's probe to settle against the original before anything changes.

- **2026-11-20. The tank, boats, helicopter and RC car leave M4 for a new M6b, measured from the original.** AmiGTA1 drives none of them beyond the tank's engine cut, so their behaviour has to come from the DOS original. The owner proposed running it under DOSBox-X with scripted key presses. The harness is built once and reused for every later **(verify)** item. M6b follows M6 because the tank's cannon needs its explosions. M4 keeps what AmiGTA1 has: the vault, cars sinking, drowning.
- **2026-11-20. Every check runs through cargo.** Plain `cargo test` needs no data (unit tests, and the simulation on small maps built with `CmpBuilder`); `cargo data-test` runs what needs the game data; `cargo oracle-test` the AmiGTA1 comparisons and the native-vs-wasm check, which need `../AmiGTA1`, clang, Node and wasm-bindgen; `cargo test-all` runs everything. They replace the shell scripts (`compare.sh`, `fuzz.py`, `compare_trains.sh`, `wasmcheck/compare.sh`). Asked for by the owner.
- **2026-11-20. Trains draw their random numbers from a generator seeded per level.** AmiGTA1 keeps one static seed for the whole session, so its trains depend on what was played before; a replay must not.
- **2026-11-20. A train's crush only touches parked cars, as in AmiGTA1** (its fleet); the player's own car is not crushed yet, and being run over on foot only logs until M6 brings death.

- **2026-11-20. M4 keeps only what vehicles need on their own.** Pull-over and the siren need traffic (to M5), dragging out a driver needs peds (to M5), and bombs, chain explosions and blast damage need weapons (to M6). Agreed with the owner, so M4 can close on trains, the vault, boats and water, the tank and the specials.

- **2026-11-20. The map's parked vehicles belong to the simulation**, built from the startup objects with a remap byte of 128 or more (Carnage3D's `CreateStartupObjects` does the same); trains and trams stay render-side until their milestone. The renderer leaves those objects out of its static sprites and draws the simulation's cars instead. AmiGTA1 parks its own fleet cars near the start and ignores the map's; its oracle runs therefore use `--oracle`, which clears them.
- **2026-11-20. Vehicle arithmetic is `i64`**, the arithmetic of AmiGTA1's 64-bit host build that serves as the oracle. AmiGTA1's fixed-point helpers keep intermediates inside 32 bits, so the Amiga agrees wherever AmiGTA1 has no overflow bug.
- **2026-11-20. A door blocked by a building or a car refuses the exit for now.** AmiGTA1 climbs out over the roof; that waits for the vault. (Superseded the same day: the vault is in.)
- **2026-11-20. `drive record bx by face` is our own script order**, putting the player straight into a car; it lasts a tick like AmiGTA1's fixture orders. A column with nowhere to stand puts the car on the street layer (2), as placing the player on foot does.

- **2026-11-20. The oracle is our own small C harness linking AmiGTA1's modules, not a patched `gtadump`.** `gtadump walk` never builds the nav grid, so fences are off in it; our `walktrace.c` builds the grid and prints a per-tick trace. Nothing of AmiGTA1 is copied into this repo: the harness compiles its sources where they are, in the sibling checkout.
- **2026-11-20. Fences on London's maps stop no one yet.** The solid flat-face tile lists are AmiGTA1's research into GTA's three styles; London's styles have none. Recorded in `docs/PARITY.md` until someone settles them.
- **2026-11-20. The logical sim view is a fixed 10×6 half-blocks** (`SimView::GAME`), covering a 21:9 window at the follow camera's default height. AmiGTA1 derives it from window width and zoom, which makes spawning depend on the display. Oracle runs use AmiGTA1's 5×4. A later milestone may tie it to sim state (the original zooms out with speed), never to the renderer.
- **2026-11-20. A script's `start` faces the player south; a section start uses the `PLAYER` declaration's heading.** Both as AmiGTA1: `gta_player_init` faces south (the art's own facing), and the game then sets the declaration's angle (`b / 4`, 1024 steps to 256).
- **2026-11-20. Test scripts run orders for their tick count and release the keys when the script ends.** AmiGTA1's harness also drops the keys on the last tick of the last order, a quirk of where it advances its queue; that is not game behaviour and is not copied.
- **2026-11-20. Trig tables are generated from their formulas, not copied.** `round(cos(2πi/256)·16384)` and `round(atan(i/64)·256/2π·65536)` reproduce AmiGTA1's tables exactly; a unit test rebuilds them with floats.
- **2026-11-20. Random number generators use 32-bit arithmetic**, as on the Amiga. AmiGTA1's host build keeps 64-bit seeds; masked draws agree, but its train generator's `seed >> 16` does not, so host-oracle train traces (M4) must allow for it.
- **2026-11-20. Colour 0 is see-through only on flat blocks** (Carnage3D), not on every side face (AmiGTA1). Drawn in 3D, AmiGTA1's rule opens holes through solid walls, whose windows use colour 0 for black: the first NYC render showed them at block 64,64. AmiGTA1's 2D painter drew the ground first, so the holes never showed there.
- **2026-11-20. Sloped side faces lose their top rows rather than squashing the tile.** The face keeps the tile's scale, as a wall cut by a ramp would. Carnage3D squashes; AmiGTA1 draws full-height walls. To check against the original if it ever looks wrong.
- **2026-11-20. Flat blocks are plates whose two sides run the same way in the world**, and a missing side borrows the other's tile (AmiGTA1). Back-face culling decides which side shows, as the original's straight-down camera did. Signs read correctly; a flat block nudges half a pixel towards the eye to win against the wall it shares a plane with.
- **2026-11-20. Sprites are drawn at heading + half a turn.** The art faces south (AmiGTA1's `GTA_SPRITE_ART_SOUTH`). The map's startup rotation is clockwise from north (Carnage3D), which puts parked cars facing along the traffic.
- **2026-11-20. Tile animations count the original's 25 Hz frames** (AmiGTA1's reading; Carnage3D uses 24). Render-side, so it cannot affect the sim. Each animation shows its own tile, then its aux frames (Carnage3D).
- **2026-11-20. One 2048-wide atlas per kind of art, plus small table textures**, read with `textureLoad` and coloured in the shader. It keeps to WebGL2's limits (256 array layers, 2048² textures) and needs no samplers. HD packs (M10) will split atlases when they outgrow 2048².
- **2026-11-20. The city camera works in map pixels with `x` east, `y` south, `z` up**, flipping `y` only inside the view matrix. Map, sim and renderer then share one frame.
- **2026-11-20. London 1961 uses `STY00n` styles; GTA and London 1969 use `STYLE00n`** (Carnage3D `GetStyleFileName`). A map's game is the one whose mission file names it.
- **2026-11-20. The web page owns the folder picker and IndexedDB cache; Rust receives files through two exported functions.** DOM and IndexedDB are far simpler in the page's script than through `web-sys`, and the engine still sees a synchronous `MemSource`.
- **2026-11-20. This is a source port: it runs the original game from the player's own copy, and recreates none of its content.**
  - What it is: our own engine code, plus knowledge from the MIT-licensed Carnage3D and AmiGTA1, reading the 1997 game's `GTADATA` files at runtime. The art, maps, missions, text, sound and video all come from the player's files.
  - What it never does: put game files or anything derived from them in the repo (Principle 6), redraw the game's art, rewrite its levels or missions, or copy its text into code. HD packs are generated locally from the player's files and stay local.
  - Why: a port that needs the original data adds a way to play a game people already own without copying it, like Carnage3D, OpenMW and OpenRCT2. A clone that rebuilt the game's content would copy it instead. Midway through M2 work stopped over this question; the owner confirmed the source-port intent and work resumed.
  - Target data: the 1997 game's `GTADATA` folder, as in a Director's Cut install. The 2021 "Definitive Edition" is the 3D trilogy, with other formats, and is out of scope.
- **2026-11-20. The app is called Payphone City; the exe is `ppc`.** The window title is "Payphone City", plus the level's name once one is loaded.
  - Never titled "Grand Theft Auto": that is Take-Two's trademark, and the app must not look official. Compatibility is described by naming what it runs ("plays Grand Theft Auto (1997) from your own copy"), with the non-affiliation notice in the README.
  - The name riffs on the trademark. If the project is ever published widely, consider a more distinct name before then.

- **2026-11-20. Front-end and briefing pictures come from the 24-bit `.RAW`.** It is the master; the `.RAT` is a quantised copy. This matches the G24 decision and gives HD upscaling the best source.
- **2026-11-20. G24 is the default style format, for rendering and for the sim's tables.**
  - The G24 is the richer file: 25 more HUD sprites, longer tile animations, and per-sprite CLUTs that HD requantization can target.
  - The base game's car and object tables are identical in both formats, so the sim loses nothing.
  - London's GRY carries the base game's car table, not London's, so only the G24 is correct there.
  - The GRY is still parsed, for oracle parity with AmiGTA1 (which reads only GRY) and for cross-checks.
- **2026-11-20. Parsers keep raw records; game rules decide later.** The CMP parser keeps the map column-compressed as in the file, keeps duplicate startup objects, and keeps ground and direction bits where the file puts them (one block up). The sim chooses Carnage3D's or AmiGTA1's interpretation, with AmiGTA1 winning on gameplay (Principle 1).
- **2026-11-20. Unused-dependency warnings are kept on.** Cargo 1.100 warns on unused (workspace) dependencies. Crates gain dependencies when they first use them, rather than declaring them all up front.
- **2026-11-20. Drawing pauses while the window is hidden.** On macOS an occluded window makes every acquire return `Occluded`. Without the pause, the loop spun at about 5,000 iterations per second. While hidden, the app probes four times a second and resumes on `WindowEvent::Occluded(false)`.
- **2026-11-20. Non-sRGB surface formats are preferred** (`Bgra8Unorm` on Metal, `Rgba8Unorm` on WebGL2). Palette bytes then reach the screen exactly as the original drew them. Any lighting or HD blending that wants linear space will convert in the shader.
- **2026-11-20. WebGL2 limits everywhere; only the texture size follows the adapter.** The device uses `Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())`, so a Retina surface (2560x1600 and up) can be configured. Game art must still keep to `ppc_render::ASSET_TEXTURE_MAX` (2048).
- **2026-11-20. Web: WebGL2 only; the WebGPU backend is not enabled.** One code path and one set of limits. We can revisit once the renderer is complete.
- **2026-11-20. Web data access is synchronous after load.** `AssetSource` is a sync trait (`FsSource` natively). The web build will read the picked folder into a `MemSource` (cached in IndexedDB) before the game starts. This replaces the "async AssetSource" idea in the layout above.
- **2026-11-20. Toolchain is Rust stable (1.100) + wgpu 30 + winit 0.30.** Trunk 0.22.2 required rustc ≥ 1.96.1, so the toolchain was upgraded. winit 0.31 is still in beta.
- **2026-11-20. Data folder = the folder containing `GTADATA/`.** Resolution order: `--data`, then `PPC_DATA`, then `ppc.local.toml` found by walking up from the working directory. A path to `GTADATA/` itself is lifted to its parent. London lives in `GTADATA/UK/` (Director's Cut layout).
- **2026-11-20. Game data and derived art are never committed.** Case-insensitive `.gitignore` patterns cover every original data extension; HD packs and exports stay local.
- **2026-11-20. Extras in scope: HD polish, London 69/61, FMV intro, hdtex port.** Multiplayer is out.
- **2026-11-20. Deterministic fixed-point sim in AmiGTA1's exact units** (16.16 at 32 px/block, 256-step angles, Q14 trig, 50 Hz base). The ported C keeps its tuned constants, and AmiGTA1 can act as a differential oracle. Gemini's rapier2d suggestion was rejected.
- **2026-11-20. Rust + wgpu (Metal native, WebGL2 web), one codebase.**

## Progress log

- 2026-12-23 — M7 Phase 5 / M11. Mission-enabled drive-bys now fire sideways from either window. Modern mouse, gamepad and touch controls share vehicle aiming with the tank. Added a synthetic mission covering both switches across a checkpoint, window choice, ammo use and rocket exclusion. Both London packs passed the chapter checkpoint test. Complete mission playthroughs remain open.

- 2026-12-21 — M11. Added the measured London timelines and five replay probes. See the London cutscene measurements in docs/M6B_PROBES.md. The 24-bit executable did not reach replay in the timing probe.

- 2026-12-21 — M11. Tested London 1969 sections 1–4 and 1961 section 1 with local Director's Cut files. Run `cargo test -p ppc-sim --test data london_campaign_checkpoints -- --ignored --nocapture` with both packs installed. Missing packs are skipped. This checks startup and deterministic continuation after loading a checkpoint. It does not establish mission completion.

- **2026-12-20. M8: the cut-scenes' lip-sync.**
  - Probed: `briefing_lipsync.probe` (CUT0), `briefing_lipsync_twice.probe` (two replays in one session) and `briefing_lipsync1`–`5.probe` (with `analyze_cutscene.py career`'s unlocked career), a shot every 30 ms. See `docs/M6B_PROBES.md`, _Briefing stills_.
  - `analyze_cutscene.py measure` finds each overlay's place and glyph per frame (overlapping ones, CUT0's mouth under its eyes, judged together); `emit` writes `ppc-app/src/cutscene/timeline.rs`.
  - `Cutscene::draw` puts the overlays over the still (`Canvas::cut_overlay`) and cues the subtitles from the table.
  - Tests: `an_overlay_shows_each_steps_glyph_until_the_next_step`, `every_scene_starts_each_overlay_at_zero_in_time_order_on_the_still`, the updated `cut0s_three_lines_come_when_gta8_showed_them`, and the data test, which checks every glyph named exists, one cue per FXT line, and the overlay textures load.

- **2026-12-20. M8: the chapters' cut-scenes.**
  - Probed in DOSBox-X: `briefing_first`, `briefing_replay`, `briefing_skip` and `briefing_pass` (with a `level_overlay.py` overlay that passes chapter 1 at once). See `docs/M6B_PROBES.md`, _Briefing stills_.
  - `ppc-app/src/cutscene.rs` draws the still and the subtitles and times the scene by its WAV. `Canvas::still` draws the picture, and `Art` loads `CUTTEXT.FON`. `Audio::play_cutscene` and `stop_cutscene` play the voice on the menu track and hold the music.
  - The pause menu's new `Cutscene` page runs after a fresh pass (`App::show_result(true)`), but not after loading a checkpoint. The result screen and the chapter menu replay a seen chapter's scene on Space.
  - Web: `is_play_file` takes `CUT0-5.RAT/.ACT` and `AUDIO/0-5.WAV`, and `PLAY_FILES_VERSION` is 4.
  - Tests: `the_six_scenes_load_draw_and_speak_for_their_voice` (data), `space_replays_a_seen_chapters_cut_scene_and_enter_ends_it`, `cut0s_three_lines_come_when_gta8_showed_them` and `a_wav_lasts_its_data_over_its_byte_rate`.

- **2026-12-20. M8: the mission voices.**
  - `MESSAGE_BRIEF` says the three spoken big cards (`SPOKEN_CARDS` in `mission/vm.rs`): 2500 `MISSION COMPLETE`, 2501 `MISSION FAILED`, 2504 `FRENZY FAILED`. Only 2504 was spoken before.
  - `STARTUP`'s queued sound 0 and a kind-15 crate's `IS_POWERUP_DONE` timeout (sound 12) now speak `VOCALCOM` lines 0 and 12 (decision log).
  - `World::say_voice` logs `audio: voice N said`; `mission_opening`, `mission_frenzy`, `mission_tank_frenzy` and `mission_job2_missed` check it.
  - Tests: `the_mission_complete_and_failed_cards_are_spoken_and_others_are_not`, `startup_speaks_line_0_ten_frames_later`, `a_kind_15_crate_left_alone_speaks_line_12_and_others_do_not`.
  - The garage door already plays at the level of every other one-shot (AmiGTA1: half volume, like everything but the explosion `0x27`); no change.

- **2026-12-12. M7: gang roles, the gunmen's firing measured.**
  - **Measured in the original** (`docs/M6B_PROBES.md`, _Gang roles: how the gunmen fire_): new overlays `gang_fire_<type>` and `gang_fire_offscreen`, probes `gang_fire.probe` and `gang_fire_offscreen.probe`, and a frame reader, `tools/dosprobe/analyze_gunfire.py`, which follows each pistol bullet. A standing gunman fires at once, then a pair every 65 frames, the second shot 15 frames after the first: AmiGTA1's. At a man on foot the misses go two one way, one the other, then one true, at 8 px and at 4 px alike. AmiGTA1 instead alternates and aims true once in 12 or 7. A gunman 2.5 blocks off and outside the view still fires.
  - **The aim over many shots and the reach** (second pass): overlay `gang_fire_peds_<type>[_<delay>]` makes the gunman fire at six script men in turn, with the player watching from a block away, so a run outlives the player's first hit; probe `gang_fire_long.probe` films 84 s of it. The side of the miss changes with each pair. With 4 px of miss every 4th shot is true; with 8 px the 4th, the 11th and every 14th after it (60 shots each; the same order when the gunman was made 11 frames later). `gang_fire_<type>_e<tenths>`/`_n<tenths>` move the gunman: he fired from 4 blocks east and 3 north, not from 4.3 east or 3.5 north.
  - **Ported:** `peds::gang_aim_side`, counted by the shared `gang_aim` (which now wraps at 39, back 28); the box round the player is `GANG_REACH_X`/`_Y`, ±135 by ±99 px (AmiGTA1's ±190 by ±120 was wider); the gunmen's counts are named constants. The miss keeps AmiGTA1's rounding up, so that it passes by at least the miss. Unit tests `a_standing_gunman_fires_pairs_and_misses_as_gta8_did`, `the_gunmens_aim_runs_in_gta8s_order`, `a_standing_gunman_fires_from_4_blocks_east_or_3_north_and_no_further`.
  - **The owner:** the closing kind is AmiGTA1's, unprobed (decision log).
  - **Limits:** the rule behind the 8 px gunmen's true shots was not found (the measured times are ported); whether two gunmen share one order is open. The box is measured at rest; the original's view grows with speed.
  - **The player's mark** (the owner's call, decision log): others' bullets hit him on foot within 2 px each way (`weapons::PLAYER_BULLET_PX`), where ppc-sim had 7; in GTA8.EXE bullets 3 px off missed him and the script men alike. Unit test `a_bullet_hits_the_player_on_foot_only_near_his_centre`.
  - `gang_roles.probe`, which filmed stock NYC and saw no gunman, is replaced.

- **2026-12-11. `CHOPPER_ENDPOINT` read; M7 Phases 1 to 4 complete.**
  - Kept and inert, like `TARGET_SCORE`. Declared once each in MIAMI [202] and [203] and nowhere else. No script of the base game or of London 1969 or 1961 calls `START_CHOPPER` or places a model 88 car, so nothing can fly a helicopter to it (`docs/M6B_PROBES.md`, helicopter). The owner chose the static survey over a DOSBox-X probe.
  - Test: `chopper_endpoint_is_kept_and_nothing_acts_on_it`. The coverage doc now reads 50 of 50 declaration kinds, 4,568 of 4,568 lines. Opening for later: the helicopter's flight itself, only if a script ever starts one.
- **2026-12-04. Windy City is one level, "The Second City": eight payphone jobs that go from petty crime to a convoy heist.**
  - The chapter picker used to list the five jobs as separate sections. `campaigns/windy_city/src/missions/level.toml` now owns section `[1]` (player, counters, shops, crane, shared text) and `m1`..`m8` are fragments of it. `ppc-tool pack` merges every file that names the same section, and refuses duplicate declaration ids or command labels. Job `n` uses declarations `100n+x`, labels `1000n+x` and text keys `1000+100(n-1)+k`.
  - The jobs escalate and unlock in order. The player starts at Wrigleyville beside the first phone; every other phone is silent until the job before it is finished or failed, and each job's end arrows to the next phone. 1 Corner Hustle (scalper's cab, no heat), 2 Hot Cab (stolen cab, 1 star, 2.5 minute clock), 3 The El Train Tail (briefcase snatch, 1 star, clock), 4 Three-Peat Bootlegs (stolen truck, a chain of `ANSWER` payphones, 2 stars), 5 Lower Wacker Dead Drop (evidence crate, two hostile gunmen from `PED_ON` + `CHANGE_PED_TYPE`, 2 stars), 6 Bascule Bridge Gauntlet (a 40 second bridge jump, 2 stars), 7 Precinct Payphone Sting (a setup by the police, 4 stars, an escape on a clock), 8 Lakefront Convoy Heist (guards, 4 stars, a run across the city; its end completes the chapter). Payouts go from 2,000 to 100,000.
  - Failing a job (a timer, an unanswered phone, no car within three minutes) still unlocks the next phone. A phone is one-shot, so a job answered and never finished or failed leaves the chain waiting.
  - A phone with a `PHONE_TOGG` re-arms if the player walks away before answering. The finish lines are disarmed when the level loads and armed only by their own job. The player's own start list also loops on `SCORE_CHECK 1500000` and runs `END 1` (the "Chapter complete" screen), and the VM logs `mission: the chapter ends with result N`.
  - `tools/scripts/windy_campaign.txt` plays all eight jobs in order and checks each one's briefs, cars, gunmen, finish line and the arrow to the next phone, then the chapter end; `windy_hub.txt` checks that later phones stay silent, the finish lines are disarmed and the first phone rings again after the player walks away. (The per-job `windy_m1..m8.txt` scripts are gone: a job can no longer be played alone.)
  - `tools/windy_gen/place_services.py` writes its declarations into `level.toml` only.
  - Second pass the same day: no mission vehicle spawns near its phone any more. Each is parked 23 to 36 blocks away, the pager says which street and which way, and `STEAL`'s arrow leads there. Job 1 is no longer a tutorial drive: a walk to the cab, a lockbox (a weapons crate) to ram open, two rival hustlers (`CHANGE_PED_TYPE` 8) and a 2 minute clock. Jobs 2 and 3 gain a bodyguard each, and job 4 a clock. The briefings now carry drugs, sex-work, blackmail and corruption themes in the Outfit's voice. A phone left unanswered while a clock runs now stops the clock first. Chained briefing boxes (a call over about 230 characters is split) wait for each other with a `SURVIVE` as long as the box takes to read. Job 1 now has three lockboxes (pistol, armour, machine gun) along a longer drive, with the finish moved 70 blocks south. Job 1 now ends in a garage: the player must drive the car into the Gold Coast garage (a 5x4 shell on the strip at 147..151, 103..106 with a `DOOR` at 149,103, eight new roller-door aux frames 15..22, `DOOR_ON`, then a `KICKSTART` child waiting on `PARK` that runs the finish). The clock child kills that waiter on timeout.

- **2026-12-03. Status catch-up (2026-11-28 to 2026-12-03): M7 opcodes to 78.1%, launcher & pause/map UI, gamepad/mouse, Windy City campaign, and rename to Payphone City.**
  - **M7 (Mission VM):** Implemented a large wave of opcodes (`POWERUP_ON`, `CLOSE_DOOR`, `DOOR_OFF`, `DOOR_ON`, `OPEN_DOOR`, `ARROW`, `GENERAL_ONSCREEN`, `PARK`, `CHECK_CAR`, `ARROWCAR`, `STEAL`, `IS_PED_IN_CAR`, `ENABLE`, `KILL_SPEC_PROC`, `ADD_A_LIFE`, `ARROWPED`, `BANK_ALARM_ON`, `BANK_ALARM_OFF`, `FREEZE_TIMED`, `INC_HEADS`, `CRANE`, `GOTO`, `DEAD_ARRESTED`, `REMAP_PED`, `GET_DRIVER_INFO`, `PED_OUT_OF_CAR`, `KILL_PROCESS`, plus remaining batch opcodes). Coverage is now **59 of 129** used commands (**78.1%** of lines, + 1 partial) and **25 of 50** declaration kinds (**76.9%** of lines).
  - **M6/Sim polish:** Added breakable barricades (`barricades.rs`), traffic cones (`cones.rs`), and car physics fixes.
  - **M8 (Front end, audio, saves):** Built the responsive launcher menu (`launcher.rs`) that puts Windy City ready to play alongside passively discovered local 1997 data packs; added the Esc pause menu (`pause.rs`) with interactive satellite City Map (`map_view.rs`), checkpoint save/load, and full keybinding/controls screen; completed SQLite career saves and quicksave/quickload/mission-autosave checkpoints (`save.rs`, `checkpoint.rs`); added player footsteps, convertible car radio bleed, and ped chitter-chatter audio; added web extracted-asset version numbering.
  - **M12 (Controls & release):** Added modern controls, mouse support, and cross-platform twin-stick gamepad + rumble (`gamepad.rs`: `gilrs` on native, Web Gamepad API on web); release workflow packages `Payphone City.app` / `.dmg` on macOS.
  - **Bundled campaign (Windy City):** Landed the first playable version of the freely licensed Chicago-inspired campaign (`campaigns/windy_city/`) with custom sprites, map, audio, radio music, and missions, and renamed the project to **Payphone City**.

- **2026-11-28. M7: the second job's call; the pager and the big card from AmiGTA1.**
  - **The way of working:** commands that only show text are now ported from AmiGTA1 without reading GTA8.EXE first, marked so in `docs/MISSION_VM.md`, to be checked against the original by a DOS run once a probe can reach them. The code is still read where play depends on exact timing or state.
  - **Measured in the original** (`docs/MISSION_VM.md`, "Phones" and "Processes"): `ANSWER`, and the process's second counter it rings by, which carries over from command to command and from one process to the next in the slot.
  - **Ported:** `ANSWER`, with `Proc::x2`; and from AmiGTA1, `P_BRIEF`, `P_BRIEF_TIMED`, `MESSAGE_BRIEF` and `CANCEL_BRIEFING`, which reach ppc-app's pager and big card through the world's HUD events (a new `HudEvent::PagerOff`). Commands run: 24 of 129, 48.1% of the lines (from 43.2%).
  - **Checked:** `tools/scripts/mission_job2.txt` (17 checks) picks up phone 72 after the first job: the pager goes, crate 531 comes out and brief 1005 shows. `mission_job2_missed.txt` (16 checks) lets it ring out after ten rings: "MISSION FAILED!", brief 1008, and `RESET` puts the phones back.
  - **Ours:** ppc-app keeps the pager up while a countdown has seconds left; AmiGTA1's goes once its text has scrolled past.
  - **Next:** the second job's people (`PED_ON`, `ARROWPED`, `PED_BACK`), its bank (`BANK_ALARM_ON`, `BANK_ROBBERY`, `BANK_ALARM_OFF`), `IS_PED_ARRESTED`, and the section's `PARKED` cars.

- **2026-11-28. M7: the garage doors and `PARK`; NYC's first job plays through.**
  - **Measured in the original** (`docs/MISSION_VM.md`, "Doors" and "Cars"): the `DOOR` loader and record, what a door does to the map in each facing, the block animation (8 frames of 15 game frames, stepped before the script), the scan's door pass and doorway test, `DOOR_ON`, `DOOR_OFF`, `CLOSE_DOOR`, `RESET`'s door clean-up, `PARK`'s three states and the event that takes the parked car away, and `SPEECH_BRIEF`.
  - **Ported:**
    - `Cmp::set_block` and `SimMap::set_block`: a mission's map edits, each cell given a column and record of its own, the grids worked out again round it; door walls kept in `SimMap`;
    - the doors: made in the map when the mission starts, opened for a player in a car and shut behind him, animated, with their wall and the garage block made field;
    - the renderer draws each door on its edge with a virtual tile the animation table points at its frame (`CityMesh::build_with_doors`, `TileAnimator::set_door`); ppc-app and ppc-tool's pictures draw the world's edited map;
    - `PARK`, `CLOSE_DOOR` and `SPEECH_BRIEF`.
  - **Checked:** `tools/scripts/mission_job1.txt` (36 checks) plays the whole first job on NYC's script: the garage door opens, the car rolls in, `PARK` pays 20000, the door shuts and the car is taken away, and the arrow moves to phone 72. Pictures show the door shut and rolled up.
  - **Differences:** `PARK` stands him outside the door at once, where the original has him get out and walk there, not measured; the door's wall clears as it starts to open, as AmiGTA1 has it, so a car can roll through a door still opening.
  - **Next:** the second job (`P_BRIEF_TIMED`, `ANSWER`, `CANCEL_BRIEFING`, `MESSAGE_BRIEF`), and the section's `PARKED` cars.

- **2026-11-28. M7: the first job's checks, and what "in a car" means.**
  - **Measured in the original** (`docs/MISSION_VM.md`): `IS_PED_IN_CAR`, `CHECK_CAR`, `IS_GOAL_DEAD` and its health routine; `PARK`'s three states; the scan's door pass and how a door opens and closes.
  - **Probed:** `tools/dosprobe/scripts/mission_incar.probe` dumped RAM through a get-in and get-out. The player's state is 0, in a car, only at the wheel with the door shut, and 2 (on foot) while he gets in and out. His ped's +0x66 is 7 from when he sits down until he is out. So:
    - `STEAL`, `CHECK_CAR` and the arrow's test see him in the car once its door has shut;
    - `IS_PED_IN_CAR` sees him in it from when he sits down, getting out included;
    - the trigger scan places him by his ped while he gets in or out. It used to skip him, on a wrong reading of state 1.
  - **Ported:** the three checks, for the player and the cars `PARKED_ON` makes. `mission_job1.txt` now drives the car onto the garage's trigger: the job passes `IS_PED_IN_CAR` and `CHECK_CAR`, turns the door on, and waits at `PARK`.
  - **Next:** the garage doors (map edits, wall collision, the animated face; AmiGTA1 models them the same way) and `PARK`, which takes over the car and makes him walk out.

- **2026-11-28. M7: NYC's first job, up to the garage.**
  - **Measured in the original** (`docs/MISSION_VM.md`, "Briefs" and "Cars"):
    - `BRIEF` shows its text by the phone; the brief routine picks the brief box's icon by kind. ppc-app's brief box already used the original's icon sprites;
    - `PARKED_ON` makes a `FUTURECAR`'s car, marks it the mission's and turns the declaration into a `CAR`. The map loader hands a parked car's rotation to the same routine in the same place, so ppc-sim turns both by `turn / 4`;
    - `ARROWCAR` makes the arrow follow a car, read again each frame;
    - `STEAL` waits until he is at the car's wheel, with `IS_POWERUP_DONE`'s timeout but no give-up at p4 0.
  - **Ported:** the four commands; the VM's briefs reach ppc-app's brief box, so `MOBILE_BRIEF`'s texts show too; `PARKED_ON`'s car stands in ppc-sim's fleet as the mission's; the arrow is not drawn on the car he drives, as in the original.
  - **Checked:** `tools/scripts/mission_job1.txt` plays the job on NYC's script. He answers phone 68 and gets into car 189 at (167,97); `STEAL` pays 5000, and the arrow moves to the garage door.
  - **Not yet:**
    - the job waits at the garage on `125 IS_PED_IN_CAR`; its side processes wait on `IS_GOAL_DEAD` and `IS_PED_IN_CAR`;
    - the `PARKED` cars the section's loader makes (nine in NYC, one beside the start), which later jobs' `ARROWCAR`s and `STEAL`s name;
    - the clearing of the new car's place, and `RESET`'s removal of the mission's cars.

- **2026-11-28. M7: the mission arrow.**
  - **Measured in the original** (`docs/MISSION_VM.md`, "The view rectangle" and "The arrow"):
    - the arrow's sprite is the Arrow category's first, plus 24 with font set 2. the original loads only set 1, so no RAM probe was needed for it;
    - the view rectangle is built from the camera's depth (+0x30, the M6B probes' "lens") and plane;
    - the angle routine works in 1024 steps a turn, counter-clockwise from north, not 256. It searches a tangent table, and the sine table runs to 1280 entries.
  - **Probed:** `tools/dosprobe/scripts/mission_arrow.probe` dumps RAM in NYC's opening. Checked against the dumps:
    - the tables: `trunc(sin(2πi/1024) × 65536)` and `trunc(tan(πi/512) × 65536)`, with tan exactly 1.0 at 45°;
    - the camera's depth of 78 on foot and the rectangle of 520 by 390;
    - the arrow 51 pixels out at angle 646, to the 1/65536 pixel.
  - **Ported:**
    - `ppc_fixed::dos_trig`: the tables (generated, and rebuilt with floats by its tests), with its sine and angle routines;
    - the arrow's placement each frame, with its easing towards a target in view;
    - `GENERAL_ONSCREEN` now tests the original's rectangle (`ScriptWorld::player_view`), not ppc-sim's spawn view;
    - ppc-app draws the arrow (Arrow 24 with the G24 style's hi-res HUD art), with the player between game frames;
    - ppc-tool's pictures draw it and the phones.
  - **Differences:**
    - ppc-sim's camera model rests at 80 where the original has 78 on foot, so the arrow stands a pixel further out (52);
    - the original's screen squeezes y to 5/6, so its arrow looks a few degrees flatter than ppc-app's.
  - **Not yet:**
    - the arrow on a car or a person (`ARROWCAR`, `ARROWPED`) and the second arrow;
    - phones turned 0 or 512 may be drawn half a turn round (see "Still to read").

- **2026-11-28. M7: the doors, the phones and `RESET`; NYC's first job starts.**
  - **Measured in the original** (`docs/MISSION_VM.md`):
    - `DOOR_ON`, `DOOR_OFF` and the door records;
    - the `TELEPHONE` loader (each phone at its block's centre) and `MPHONE`: two rings every 36 frames, given up beyond 15 blocks, answered on foot within 16 pixels, and each phone leading to its own line;
    - the `MPHONES` and `PHONE_TOGG` triggers;
    - `RESET`'s eight clean-ups;
    - `GENERAL_ONSCREEN`;
    - the timed queue, whose event lifts the phone lock 250 frames after an answer;
    - how the arrow is placed (not yet drawn).
    - The scan's player state 0 is in a car and 2 on foot, the other way round from the earlier note.
  - **Ported:**
    - `MPHONE`, `RESET`, `DOOR_ON`/`DOOR_OFF` and `GENERAL_ONSCREEN`, in part (`docs/MISSION_OPCODES.md` says which uses wait);
    - `STARTUP` is now done;
    - the scan by type (4, 12, 13);
    - the timed queue;
    - phones are drawn as object 0x28 from the style, in the frames `MPHONE` gives them.
  - **NYC now runs on:**
    - the opening passes the bomb shop doors and starts the phone arrow;
    - the phones ring when he comes near, stop when he goes out of reach, and ring again after `PHONE_TOGG` re-arms them;
    - answering phone 68 runs `29 RESET` and starts the first job, which waits at `101 BRIEF`.
    - New check: `tools/scripts/mission_phones.txt`.
  - **Coverage:** commands 40.1% done and 8 more in part (3,189 lines); declarations 56.1%.
  - **Not yet:** the arrow is not drawn. Its sprite is two run-time values that a RAM probe has to find.
- **2026-11-28. M7: the crates become the script's, and the game runs the script.**
  - **Measured in the original** (`docs/MISSION_VM.md`):
    - the loader keeps only a `POWERUP`'s two numbers, so a crate exists only once a `POWERUP_ON` names it;
    - each player's slot starts in use at command 0;
    - the crate records, with a kill frenzy made standing loose and no crate;
    - what each kind holds when it opens;
    - `POWERUP_ON`, `POWERUP_OFF` and `IS_POWERUP_DONE`.

    `IS_POWERUP_DONE` with p4 ≤ 0 takes p3 at once, where AmiGTA1 waits for ever.
  - **Ported:**
    - `POWERUP_OFF` and `IS_POWERUP_DONE` are done;
    - `POWERUP_ON` is done in part: it waits on the 56 uses in [102] and [103] whose label names no `POWERUP`;
    - the player's slot is ported;
    - `Pickups::power_up`, `first_at` and `take_off`, and `PickupState::Loose`;
    - `ScriptWorld::{powerup_on, powerup_off, powerup_there}`.
  - **Fix:** the game runs the mission script from the start of every level (`Game::new`).
    - Before this, the world put a crate on all 151 of NYC's `POWERUP`s. That included the 32 kill frenzies, and the crate nearest the start was frenzy 19, which the original never puts out.
    - Now the opening's `POWERUP_ON`s make the crates: 73 crates, and frenzies 1 to 16 standing loose. It waits at `31500 DOOR_ON`.
    - Test scripts without `# mission: on` keep the old crates.
  - **Checks:**
    - `tools/scripts/mission_opening.txt`;
    - `tools/scripts/mission_crates.txt` (new);
    - unit tests in `mission::vm`.

    Commands now cover 40.0% of the command lines, and 4 more commands in part.

- **2026-11-27. M8: in-game SFX, vehicle/siren/wreck loops, `VOCALCOM`, and CD-audio radio.**
  - Added a pure, transient `World::drain_audio()` event queue (`ppc_sim::audio`, excluded from `World::hash` so determinism and replays are unchanged) emitting weapons, tank shell, punch, explosions, bullet wall hits, door shut/car start, car-car impacts, tank crush, wall hit, jump landing, water splash, pickups, respray, and `VOCALCOM` announcer lines (`BUSTED`/`WASTED`, extra life, kill frenzy).
  - Implemented `ppc_audio::{sfx, radio}` and extended `Audio` with level bank (`LEVEL001`–`003`) & `VOCALCOM` loading, positional distance attenuation + stereo pan + roof-cover halving, `engine_rate()` pitch/volume curves, seamless looping handles for engine/skid/siren/horn/burning wrecks, single-channel `VOCALCOM` speech with interrupt/drop priority, and clock-based CD-audio radio (`CDAUDIO.DAT`, `Track03` police band, `F5` station cycling, Radio vs Constant mode).
  - Wired `ppc_app::sound` into `App::load_level` and `App::redraw` (pausing loops on `F6`) and included `LEVEL001`–`003` and `VOCALCOM` in `ppc_assets::is_play_file` for web builds.

- **2026-11-27. M8: front-end sound and music (`ppc-audio`).**
  - Implemented `ppc-audio` on `kira 0.12` (`cpal` + Symphonia Ogg/Vorbis/WAV/PCM) with separate SFX and Music tracks mapped to GTA's `0..=7` volume scale. Native streams Ogg music via `StreamingSoundData`; `wasm32` uses `StaticSoundData` (avoiding `std::thread::spawn`) and defers opening audio until the first user gesture (`Audio::unlock`).
  - Settled `LEVEL000` channel layout from the data (step-1 vs step-2 sample deltas): entries `0..3` are 16-bit signed interleaved stereo and `3..15` are 16-bit mono, matching Carnage3D.
  - Mapped every menu interaction from the front-end menu's observed behaviour (`0/1` city left/right, `2` confirm, `3` player switch, `4` cancel, `5/6` music mode, `7/8` cursor up/down, `9..11` text speed, `12/13` rename type/backspace, `14` sound volume test) and wired looping `Track02.ogg` via `MUSIC/GTA/CDAUDIO.DAT` in `ppc-app`.
  - Updated `ppc-assets` (`is_play_file`, `split_at_game_dir`) so the web build unpacks `LEVEL000.{SDT,RAW}`, `CDAUDIO.DAT` and `Track02.ogg`.
  - Audited in-game audio readiness before M7 mission scripts: ~85–90% (radio, engine/skid/siren/horn/wreck loops, weapons/impacts/pickups/respray SFX, and non-mission `VOCALCOM`) can be wired immediately; only ringing phones (`0x1c`), scripted garage doors (`0x26`), mission-outcome `VOCALCOM`, and `MISBRIEF` wait on M7.

- **2026-11-27. M8 front-end parity.** Measured GTA8.EXE in DOSBox-X with `tools/dosprobe/scripts/front_end.probe`. The title, options, player and chapter screens use the indexed front-end palette, mixed-case bitmap fonts, animated logo, key cursor and city icons at the DOS layout coordinates. Player changes and options are in memory. All six chapters remain selectable during mission development.

- **2026-11-27. M8 started.** Default startup opens the base-game title, player and chapter picker. Explicit game/level launches and screenshot runs still go straight to the level. The picker reads the original front-end art, font and player names. All available single-player chapters are selectable pending career progression. Desktop and browser setup accept a picked or dropped archive or a picked folder.

Newest first.

- **2026-11-27. M7: the mission VM's machinery, ported from GTA8.EXE.**
  - **Ported:** `ppc_sim::mission::Vm` (`docs/MISSION_VM.md`):
    - the game frame (`clock::game_frame`, 7/15);
    - 32 slots, with processes from slot 4, parents and keep classes;
    - the two advance helpers, with a missing label landing on command 0;
    - pay on success;
    - the check on the points target after every command;
    - trigger records for every kind that makes one, in load order and born armed;
    - the scan's block-range test for `TRIGGER`.
  - **Commands:**
    - done: `DONOWT`, `SURVIVE`, `KICKSTART`, `KEEP_THIS_PROC`, `KILL_SIDE_PROC`, `DISABLE`, `COMPARE`, `INCCOUNT`, `DECCOUNT`, `MOBILE_BRIEF`, `ARROW_OFF`;
    - in part: `STARTUP`, `ENABLE`, `ARROW`.

    Any other command waits, logged once with its section and line.
  - **Read on the way:** how the loader makes each kind's trigger, the scan's range test (blocks, inclusive, so radius 0 is the block itself), `ENABLE`'s per-kind routine, `ARROW`, `KEEP_THIS_PROC`, and the `KICKSTART` record's slots.
  - **Wiring:**
    - `World::start_mission` and `ScriptWorld::{trigger_block, pay, target_reached}`;
    - the `# mission: on` header for test scripts;
    - the coverage report's `part` status.
  - **Checks:**
    - `tools/scripts/mission_opening.txt`: NYC's opening fires trigger 303, points the arrow, sends brief 1001 and passes `STARTUP`, then waits at `30000 POWERUP_ON`;
    - unit tests in `mission::vm`.

    Commands now cover 39.1% of the command lines.

- **2026-11-27. M7: GTA8.EXE's interpreter read; the VM is to be ported from it** (decision log).
  - `docs/MISSION_VM.md` covers:
    - which of the three copies of the command switch is live;
    - the frame and the process slots;
    - how a command moves on and pays;
    - the trigger records;
    - the commands read so far: `DONOWT`, `SURVIVE`, `STARTUP`, `KICKSTART`, `KILL_SIDE_PROC`, `DISABLE`, `ENABLE`, `COMPARE`, `INCCOUNT`, `DECCOUNT`, `RESET`, `RESET_WITH_BRIEFS`, `MOBILE_BRIEF`, `BRIEF`.
  - M7's VM items now name GTA8.EXE as the reference and AmiGTA1 as the guide, and list what is still to read. Principles 1 and 8 say the same.

- **2026-11-27. M7: the mission coverage report** (decision log).
  - `ppc_sim::mission` holds the original's command and declaration tables (`Op`, `DeclKind`) and what ppc-sim does of them.
  - `ppc-tool mission coverage [PATH] [--multiplayer] [--markdown]` (`ppc_tool::coverage`). `ppc-tool mission <path>` works as before.
  - `docs/MISSION_OPCODES.md` holds GTA8.EXE's reader, the sources, London's extras and the generated tables.
  - Data tests `mission_coverage_doc_is_current` and `london_uses_commands_gta8_lacks` (`crates/ppc-tool/tests/coverage.rs`).

- **2026-11-27. M6b: the tank's crush and armour; M6b's own items done** (decision log).
  - `Traffic::crush`, `World::driving_tank`, and the tank's shield against blasts in `World::harm`. `peds::RUN_OVER_SPEED` names the car's kill speed.
  - `tools/scripts/tank_crush.txt` and three synthetic tests.
  - Ticked the probe harness, the tank and the weapons items. What M6b still lists (boats, the RC car, the helicopter and gang roles) waits for M7's mission VM.

- **2026-11-27. The oracle becomes a regression net; the weapons and the score retired from it** (decision log).
  - The five gun scripts left the oracle and stay data tests; `rocket.txt` also expects the chain's second pay. The wall fire's check moved to `synthetic.rs`.
  - `w`, `x` and `h` lines gone from both sides (`Weapons::trace_lines` removed); the walk harness's `s` line is his health only; its guns are gone and its punch stays.
  - Deleted `weapons_clock.pl`, `weapons_wallfire.pl`, `weapons_chain.pl`, `weapons_water.pl` and `score_streak.pl`. AmiGTA1's `gta_weapon.c` and `gta_score.c` are linked unpatched.
  - Verified `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `cargo data-test` and `cargo oracle-test` (73 runs match, and `wasm_matches_native`).

- **2026-11-27. M6b: captured the DOS traffic light cycle and wired it into the simulation and renderer.** The probe and its frame analyzer are in `tools/dosprobe`.

- **2026-11-24. M6b Section 2: car get-in/exit, bike mount/dismount, slide-under and vault edge cases.**
  - Added the `blocked_exit` preset in `crates/ppc-tool/src/probe.rs` and ran all Section 2 DOSBox-X probes (`getin_door`, `getin_far`, `getin_cop`, `getin_bike`, `vault_wall`, `vault_bus`, `vault_enter_wall`, `vault_bus_far`, `vault_bus_far2`, `vault_blocked_car`, `vault_blocked_bus`, `vault_blocked_north`, `vault_blocked_corner`), documenting all findings in `docs/M6B_PROBES.md` and `docs/PARITY.md`.
  - Fixed `CarDoor` axis order (`d.rpy / 2` longitudinal, `d.rpx` lateral) in `cars::{door_point, door_pos}` and `peds::pull_place`; updated `ENTER_SEQ` (`26,26,27,27,25,29..33`), `door_delta`, `EXIT_FRAMES` (`8`: `016..023`), `exit_door_delta`, bike `81..83` / `86..88` (`face - 64`), `World::player_under_car()` painter order (`ppc-app/src/scene.rs`, `ppc-tool/src/run.rs`), cab-level lateral slide-in, `cars::far_side_around` for tall vehicles, blocked-door refusal on `try_enter`, `VAULT_HOLD_MAX = 30` + forward `+car.face` blocked-door exit (`try_exit`), wall-turning `vaulting()`, and outside `sliding()` in `crates/ppc-sim` (`cars.rs`, `peds.rs`, `traffic/contact.rs`, `world.rs`).
  - Updated `tools/scripts/vault.txt` and `a_blocked_door_puts_him_out_over_the_roof` and added five synthetic tests (`door_geometry_and_enter_exit_sequences`, `far_side_enter_on_bus_walks_around_body`, `jump_at_bus_from_outside_slides_under`, `flush_wall_enter_refused_and_vault_turns_off_roof`, `blocked_door_exit_forward_on_north_car_bus_and_l_corner`) in `crates/ppc-sim/tests/synthetic.rs`. Verified `cargo test --workspace` (41 synthetic + unit tests), `cargo wasm-check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `cargo data-test`, and `cargo oracle-test`.

- **2026-11-23. M6b DOSBox-X probe harness and weapon fire-rate / projectile / splat parity.**
  - Built a patched deterministic DOSBox-X (`322a07a` + `ppc_probe.{h,cpp}`) into gitignored `tools/dosprobe/build/dosbox-x`, with `tools/dosprobe/run.py` supporting headless RGB/RAM capture, `--cycles 150000`, and repeatable `--overlay` staging (`smoke1` vs `smoke2` and `arena1` vs `arena2` bit-identical across `.ppm`/`.png` frames, RAM dumps and `probe.log`).
  - Added block/column deduplication and map header builders (`district`, `sample_number`, `route`, police/hospital/fire stations) to `ppc_formats::cmp::CmpBuilder` and `ppc-tool probe-overlay <preset> --out <dir>` (`arena`, `shooting`) so unmodified `GTA8.EXE` boots directly into controlled Level 1 arenas via `-t overlay`.
  - Measured `GTA8.EXE` simulation timing (`23.333 Hz` on `70.081 Hz` VGA), block ruler scale (`108 screen px/block`), weapon fire rates, projectile speeds, `BULLET_LIFE = 20`, non-cheat `AMMO_PER_UNIT = 5` (`fl_crate` `10 -> 04`, `mg_crate` `20 -> 14`), and bullet splat lifetime (`5` game frames ≈ `214 ms`) across `fps_cal.probe`, `weapons_rate.probe`, `weapons_open.probe` and `weapons_ammo.probe` (`docs/M6B_PROBES.md`).
  - Updated `crates/ppc-sim` (`clock::weapons()`, `Arms::fire_queued`, `SPLAT_TICKS = 5`, `World::weapons_clock`), added `weapon_fire_rates_projectile_speed_and_splat_lifetime_match_original` in `crates/ppc-sim/tests/synthetic.rs`, and added `tools/oracle/weapons_clock.pl` (with `fleet.h`, `walktrace.c`, `drivetrace.c`, `build.sh`). Verified `cargo test --workspace`, `cargo wasm-check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `cargo data-test`, and `cargo oracle-test`.

- **2026-11-22. M6 stage 2: crates, power-ups, police, services, shops, marks and burnt wrecks.**
  - `ppc_sim::pickups` (AmiGTA1's `gta_pickup.c` and `gta_main.c:9370-9398, 10151-10296`): `POWERUP` mission declarations, closed/open crates (`0x54`, `0x55`) opened by bullets, cars or blasts, and all eleven item kinds (`0x4e..0x51`, `0x5f..0x65`), including the power-ups AmiGTA1 left unread (375-tick double-step speed, extra life, jail-free key, kill-frenzy endless gun).
  - `ppc_sim::marks` (`gta_marks.c`): blood pools (`0x3f`), ped splats (`0x40`) and footprints (`0x4d`), jump sparks (`0x0d`), water splashes (`0x36`), explosion clouds (`0x33`), building rubble (`0x2b..0x2d`, `0x05`), and tyre marks (`0x0b`), bloody tyre marks (`0x0c`) and wheel smoke (`0x0a`) for both the player's car and knocked fleet cars. Burnt-out wrecks draw with `ppc_render::sprites::wreck_sprite` (`WBus` / `WreckedCar`).
  - Police (`ppc_sim::traffic`, `ppc_sim::peds`, `ppc_sim::world`): map `0xff` patrol routes, station/ring dispatch and reinforcement, speed scaling, `Router::find_chase`, U-turns, junction push-through, cut-off lane offset, roadblocks at wanted level 3+ with barriers (`0x18`) and posted cops, cop out on foot, door pull-out, on-foot arrest (`14` ticks), shooting at level 3+ or when the player is armed, level-4 point-blank execution, police carjacking driver becoming a cop, and `Traffic::police_siren`.
  - BUSTED and WASTED cards (`150` ticks), lives (`4`), `Card::GameOver`, hospital and police station respawn, crime counters reset on new life (`Score::new_life`), and jail-free key preservation.
  - `ppc_sim::service` (`gta_service.c`) and `route::field_build`/`field_follow`: 64 KB BFS long-route field, ambulances dispatching from hospitals and deploying medics (`75`-tick revive), fire engines dispatching to burning wrecks and spraying water cannon jets (`0x30`, `0x31`) that put out car/ground fires and knock down peds.
  - Spray shops (`SPRAY`), bomb shops (`BOMBSHOP`, 5,000 points) and car bombs (`World::shops_tick`, `World::bombs_tick`); friendly-fire groups (`Peds::hit_segment`); GOURANGA bonus (`World::run_over`); script fixtures (`crate`, `copcar`, `lives`, `pool`, `killped`, `wreck`, `score`, `script`) and scripts (`blood.txt`, `bankblast.txt`).
  - Seven new synthetic M6 tests in `crates/ppc-sim/tests/synthetic.rs`; all tiers green (`cargo test`, `cargo data-test`, `cargo oracle-test`, `clippy`, `fmt`, `wasm-check`).

- **2026-11-21. The web app fills the screen on phones; full screen.** The site went live on GitHub Pages. On the owner's phone the game looked zoomed in, with the player off-screen. Cause: on the web winit wrote the desktop window size (1280x800) onto the canvas as an inline style, overriding the page's full-window sizing, so a phone showed only the canvas's top-left corner. The size now goes to desktop windows only. Measured in Chrome as an 844x390 phone: the canvas fills the viewport, and the view matches the desktop build at that size (about 20 blocks across, the player centred). The surface's cap at the GPU's largest texture now keeps the picture's shape (`a_capped_surface_keeps_its_shape`). A "Full screen" button fills the screen and asks a phone for landscape. The automated Chrome refuses full screen to scripted clicks, so it awaits a try on a real phone.
- **2026-11-21. The game from its archive; hosting; touch buttons.**
  - `ppc_assets::archive` reads RAR 5 and ZIP in place. The owner's `GTA1-Directors.rar` (RAR 5, 483 members): the directory reads in 42 ms; the 180 level files (41 MB) unpack in 0.2 s; all 471 files (300 MB) at 210 MB/s with every checksum matching (`ppc-tool archive --all`). The data test `the_archive_serves_the_folders_bytes` finds all 180 level files byte-identical to the unpacked folder's.
  - Desktop: found beside the program, and remembered after a dialog (both run headless with `--screenshot`). NYC loads from the archive in 40 ms.
  - Web, in Chrome: the archive selected, 180 files unpacked from `File` slices, the level running; on reload, straight from IndexedDB. As a landscape phone with touch, the buttons show and holding Forward walks the player.
  - `tools/web/build.sh` builds the bundle (7.2 MB wasm) and fails if anything but the page, script and wasm lands in it. `.github/workflows/pages.yml` and `vercel.json` use it; neither has been run yet.
  - Unit tests build ZIP and RAR 5 archives in memory: damage, refusals, the `__MACOSX` shadow, the game's root at any depth. `.gitignore` now keeps `.rar`, `.zip` and `.7z` out.
- **2026-11-21. The debug menu.** The overlay (backtick) is now a menu: a frame counter with the frame time, rate and simulation tick; the simulation's counts (cars, people, shots, fires, explosions) and the renderer's; the player's state with a **Top up ammo** button; the camera and view mode in a fold; the block inspector. It starts hidden; backtick shows it. The button is a press of keypad `*` queued in the controls until a tick runs with it, so it goes into the recording like any key. Tests: `a_menu_press_is_held_until_a_tick_has_run`, `the_top_up_gives_every_gun_99_rounds_once_a_press`.

- **2026-11-21. M6 stage 1: the weapons, explosions and the score.**
  - `ppc_sim::weapons` and `ppc_sim::score` (AmiGTA1's `gta_weapon.c`, `gta_score.c`), the ped hit functions (shot, punched, panicked, set alight), shot-stopping flat faces in the map, and the player's guns, punch, armour and burning in the world. Scripts orders `weapon`, `hurt` and `shootped`. Keys: Ctrl fires, Z and X change weapon, keypad `*` gives every gun (decision log).
  - The walk oracle now runs AmiGTA1's weapons and score in the street (`fleet.h`), and the harness restates the fire key and what hits the player. Six new scripts match tick for tick: the punch, the pistol and machine gun, rockets on cars and the chain they set off, a rocket on a wall and its fires, a rocket fired too close, and the flamethrower. The trace lines carry each car's damage, each ped's shot, fall and burn, every shot, explosion and fire, and the score.
  - Every tier green: unit, data (the gate unchanged), oracle (77 runs and the traffic gate), native against wasm, clippy, fmt, wasm-check.
  - Next: the crates and power-ups, then the police.

- **2026-11-21. M5 gap items: the siren, the horn and the pull-over; the junctions measured; the original's keys.**
  - The special key (TAB): the siren in a police car, ambulance or fire engine, with its lights; the horn in any other car; a shout on foot. Scripts `siren.txt` and `horn.txt` (both pass on NYC), synthetic tests for each state.
  - The pull-over: the car ahead moves to the kerb and stops while the key is held. Data test `the_car_ahead_pulls_over_for_the_horn`. Its numbers are provisional, **(verify)** in M6b (decision log).
  - The junction wobble and corner landing: measured over the gate's runs and closed. No car turns twice in a crossing, and over 99% of crossings and turns end within a pixel of the line. Data test `cars_keep_their_lanes_through_junctions`.
  - Keys: the original's default layout, from its 1997 README, does what it did there. F6 pauses. The debug overlay moves from F1 (the original's network messages) to the backtick key.
  - The counter-punch and special ped groups moved to M6, gang roles to M7, each with its facts to gather in M6b (decision log). M5's gap list is closed. Every M5 item is now ticked, and its exit is met for the traffic.

- **2026-11-21. M5: the traffic gate passes.**
  - All twelve of `fullgate`'s runs pass `traffic_gate` and match AmiGTA1 in `oracle_traffic` (the M5 exit for the traffic). Fixes, all ours and all in the oracle (decision log): new cars clear of other bodies, following along the exit street mid-turn, a shoved car's lane found on either side, and the light holding a car by its nose. Eight patches to AmiGTA1's traffic now (`build.sh`), each shown to matter: built without it, `oracle_traffic` differs.
  - Every tier green, the gate included: unit, data (28), oracle (all 71 walk and drive runs, traffic, trains), native against wasm, clippy, fmt, wasm-check.
  - Next: the M5 gap items (horn and pull-over, the siren toggle, the counter-punch, gang roles, special ped groups, junction wobble and corner landing).

- **2026-11-21. M5: the queue ring and the buses' corners fixed.**
  - `roads::fits_entering`, the off-straight turn at a corner with no way on, the corner's patience, `Traffic::turn_ahead` (decision log). `tools/oracle/traffic_fits.pl` and `traffic_follow.pl` (six patches in all, `build.sh` chains them); `traffic_corner.pl` widened. Every oracle run matches; built without either new patch, `oracle_traffic` differs.
  - The gate's overlap check is now the fleet's own box test (decision log), and it names the car that stood longest and what held it.
  - New tests: `the_one_way_loop_keeps_moving` (fails without the following rule: a car stands 55 s), `no_car_stops_at_a_dead_end`; both sim, data. `film_gate` films of the loop and the bus corner after the change.
  - The gate: 6 of 12 pass, from 3. No car stands a minute and none is off the road but one. What is left: a single tick of two cars inside each other in five runs, the moment of a bump; a bus stopped partway round the corner by (97,228) with its tail over the verge for 125 ticks in one run; and the longest waits at the lit crossing by (61,52) have grown to 48 to 58 s (the light, then the box on green), under the minute but worth a look.
  - Next: the bumps, the bus's tail, the crossing by (61,52).

- **2026-11-21. M5: a shoved car steers back into its lane; films of the gate.**
  - `Traffic::lane_block` (decision log); `tools/oracle/traffic_rejoin.pl`, the fifth patch.
  - New test `no_car_stands_in_the_wrong_lane` (sim, data: 4 stranded before, none now).
  - `film_gate` (sim, data): with `FILM="bx by seed x0 y0 blocks from to step"` and `OUT`, writes a schematic film of a gate run: ground types, arrows, lights, and every car as a box on its heading, coloured by state (moving, standing, 3 s, 10 s; off the road rimmed). Made of the queue ring at (106,114), the bus at the corner by (98,228), and the bus off the road at (101,228) before this change.
  - The gate: no tick with a car off the road in any run (from 2,326); 3 of 12 pass. What is left: the queue ring at (106,114) seed 1; long vehicles refused corners by `roads::fits` at (98,228) and (101,228) (a bus stands up to 198 s); brief overlaps; one car vanishing in view at (61,50).
  - Next: the queue ring, and the long vehicles' corners.

- **2026-11-21. M5: cars turn the one-way corners.**
  - `ppc_sim::traffic` (drive): a turn checks the street it leads into, and a car refused its turn at a corner with no way on waits for it (decision log). `tools/oracle/traffic_corner.pl`, the fourth patch.
  - New test `no_car_runs_past_a_corner` (sim, data: the gate's twelve runs; 44 cars ran past before, none now).
  - The gate after it: the loop by (106,114) flows (24 to 64% of the fleet moving, from 8 to 19%), but seed 1 still has a car standing a minute. That is a second fault: a car queues behind whatever is straight ahead of it, even a car beyond the corner its route turns at, and round a closed loop those waits join up into a ring. Across the twelve runs the brief overlaps have moved about, as any change to the fleet reshuffles every run, and one run now has a car vanish in view at (61,50), not yet looked at. 3 of 12 pass; `traffic_gate` is still red.
  - Next: the queue that looks past its own turn; what a car with nowhere to go does in view; then the overlaps, the vanished car and the off-road car.

- **2026-11-21. M5: the traffic gate run at 12,000 ticks; it fails as AmiGTA1's does.**
  - `oracle_traffic` is now the gate's own setup (four sites by seeds 1 to 3, 12,000 ticks, the fleet's view at 6 blocks as `gtadump drive` gives it): all 12 runs match AmiGTA1 car for car, about 238,000 trace lines each, in 8 s.
  - `traffic_gate` (sim, data) checks what those runs do, as AmiGTA1's `gtadump drive` does: every car on the road (its rule: the centre line on road or pavement, the flanks out of buildings and water), none inside another, none vanishing from the camera's picture, the fleet moving, and none standing a minute or more. It passes 4 of the 12, and gives the same verdict as AmiGTA1's own gate on every run, built from the same patched sources (the flow figures and the longest waits agree too). Unpatched, AmiGTA1 passes 3 of 12.
  - What fails: (1) brief overlaps, 4 to 8 ticks in a run, at five of the runs, AmiGTA1's own; (2) at (106,114), a loop of one-way streets with sharp corners, long cars run straight past a corner onto the pavement and stop there with no arrows under them. AmiGTA1 deletes them after six seconds in view (13 to 20 vanish a run); since stage 4 we wait until out of sight, and with the gate's camera standing still the whole loop jams (8 to 19% of the fleet moving, a car standing up to two minutes). (3) At (108,228), seeds 2 and 3, a car off the road at (97,228), once for a minute.
  - Next: fix the corner overshoot (the jam's cause) and decide what a car with nowhere to go does in view; then the overlaps and the off-road car. The data tier has one red test until then: `traffic_gate`, the exit criterion.

- **2026-11-21. M5 stage 5: the traffic lights drawn; one light per crossing.**
  - `ppc_sim::traffic::roads`: `Light` (red, green, amber), `light`, `Lamp` and `lamps` (AmiGTA1's `gta_traffic_light_state` and `gta_traffic_lights_scan`), `Boxes::crossing`; `Traffic::lamps` and `light_tick`. Lights are timed by the crossing, and a car at a stop line asks about the box ahead (decision log); `tools/oracle/traffic_lights.pl`.
  - Drawn in the app (`Game::lamps`, near the simulation's view) and in `ppc-tool` pictures, before the crowd and the cars.
  - Tests: `one_axis_at_a_time_with_amber_before_red`; `the_lamps_face_their_crossings` (sim, data: every lamp in the three cities faces a crossing and shows what its cars obey, and no crossing has both roads green, over two cycles with the city running); `the_lights_stand_on_the_corners` (render, data: a NYC crossing's eight lamps drawn on their corners, lit their light's colour, lenses toward the drivers coming in). Every tier green: unit, data (22), oracle (all 71 walk and drive runs, traffic, trains), native against wasm, clippy, fmt, wasm-check. The oracle built without the new patch fails, as it should.
  - Next: the traffic gate at 12,000 ticks (run; see above).

- **2026-11-21. M5 stage 4: the camera and the view; no pop-in.**
  - `ppc_sim::view::SimCamera` (the lead and speed zoom, in the world and its hash), `World::view_now` and `view_centre` for the fleet and the crowd; `SimView::GAME` 12×7; `SimMap::floor_layer`.
  - `ppc_render::camera`: `max_depth`, `pillarbox`, `MAX_ASPECT`, `VIEW_MARGIN_BLOCKS`; `FollowCamera` follows the simulation's lead, eases only its height, and takes a ceiling. The app caps the zoom and draws the scene in the pillarbox (the inspector too). `ppc --size WxH` for smoke tests: a 2912×1000 window draws a 2,333-pixel band, as computed.
  - The fleet's dead-end give-up waits until out of sight (decision log); `tools/oracle/traffic_giveup.pl`.
  - Tests: `nothing_pops_in_or_out_in_sight` and its control `without_the_cap_things_pop_in` (ppc-app, data); `the_default_camera_fits_the_view`; the camera's cap, pillarbox and follow; `SimCamera`'s lead, zoom and AmiGTA1's view at rest. Every tier green: unit, data (20), oracle (all 71 walk and drive runs, traffic, trains), native against wasm, clippy, fmt, wasm-check.
  - Next: drawing the lights, then the traffic gate at 12,000 ticks (lights done in stage 5).

- **2026-11-21. Fix: the rider trailing his bike's seat.**
  - Reported from play: riding forwards, the rider was drawn behind the seat. The app drew the bike on its physics clock but the rider between ticks, up to a quarter of a block apart at speed, and left him on the ground under a jump. A seated rider (and a driver seen in a convertible) is now drawn with the car's own pose. Render only; the simulation is unchanged.
  - New test `the_rider_sits_on_his_bike_on_every_frame` (ppc-app): the rider on the seat on every frame of a 60 Hz display; drawn the old way, 16 render units off.

- **2026-11-21. Fix: people spinning on the spot.**
  - Reported from play: near the player's car and a wall, people spun rapidly. Caused by AmiGTA1's sidestep piling its quarter-turn bend onto a heading that nothing re-aims (decision log). Fixed in `ppc_sim::peds`; the oracle runs the same fix (`tools/oracle/ped_sidestep.pl`), and all 71 walk and drive runs match again.
  - New test `nobody_spins_on_the_spot` (a crowd between a road and a wall for a minute). Every tier green.

- **2026-11-21. M5 stage 3: the crowd.**
  - `ppc_sim::peds` (AmiGTA1's `gta_peds.c`, the crowd's part: spawning, the brain, gaits, crossings, separation, dodging, knockdowns, bodies, the pull-out and knock-off, the ram, the drop). Ped RNG seed 777, AmiGTA1's generator.
  - In `World`: the crowd's tick in AmiGTA1's order, walkers to the fleet, trains killing peds, the player's car running people over, the driver of a taken car dragged out or knocked off his bike, the state hash. The `ped dx dy angle` test order (AmiGTA1's fixture 11). `tools/scripts/ped_runover.txt`.
  - Drawn: the app interpolates each ped between ticks; `ppc-tool` pictures show the crowd; `ppc_formats::style::PED_REMAP_TABLES` and `G24Colour::ped_palette` give each dress its G24 palette (decision log). `ppc-tool run --trace-peds`.
  - Oracle: `fleet.h` runs AmiGTA1's crowd too, and the walk and drive oracles compare every living ped on every tick as well as every car. All 71 runs match.
  - Tests: four synthetic ones (the crowd comes on at the pavements; run over, standing and lying; the driver dragged out, lying, then up; a ped drowning) and the two-style colour test.
  - Speed: NYC, 5,000 ticks standing at the start with the full crowd and fleet, 0.22 s (release), 44 µs a tick.
  - Next: the pop-in check and the camera lead and zoom as sim state, drawing the lights, then the traffic gate at 12,000 ticks.

- **2026-11-21. M5 stage 2: the player and the fleet; smooth driving.**
  - `ppc_sim::traffic::contact` (AmiGTA1's `car_place`, `abandon`, `leave_wreck`, `grab_car`, `rename_car`, `box_free`, `sweep_box`, `ram`, `gta_main.c`'s `fleet_car_at` and `gta_weapon.c`'s wreck sweep). `World` keeps no list of its own parked cars: every car but his is in the fleet. The fleet grows to 192 slots.
  - In `World`: RETURN takes the nearest car out of the fleet, standing or moving; getting out leaves the car in the fleet under its old serial, with its dents; his car stops at fleet cars and rams them; walkers, the vault, the slide and the blocked door ask the fleet; trains crush fleet cars, and wrecked trains are left as write-offs that burn out; his write-off burns after the traffic and trains tick, as in AmiGTA1.
  - Oracle: `tools/oracle/fleet.h` runs AmiGTA1's traffic and trains in `walktrace.c` and `drivetrace.c` (the drive harness also restates the contact stop and the ram), and the walk and drive oracles compare every fleet car on every tick. All 71 runs match; 11 drives ram traffic, 46 rams in all. `oracle_traffic` unchanged at 192 slots.
  - The app draws the driven car on its physics clock (decision log); `the_car_moves_on_every_frame` measures it. `ppc-tool run --trace-traffic` prints the fleet every tick.
  - Speed: NYC with all 106 parked cars in the fleet runs 5,000 ticks in 0.20 s (release), 40 µs a tick.
  - Next: the peds, then the driver thrown out of a taken car, the pop-in check and camera lead, and drawing the lights.

- **2026-11-21. M5 stage 1: traffic.**
  - `ppc_sim::route` (AmiGTA1's `gta_route.c`) and `ppc_sim::traffic` (`gta_traffic.c`): the fleet is placed around the level start, tops itself up in a ring outside the view, drives its routes, books junctions, stops at red lights, follows, overtakes by changing lanes, turns round, and knocks other cars about when it hits them.
  - In the world: ticked after the player, with the view on him or his car; he is an obstacle the fleet stops for. In the state hash. Drawn in the app between ticks and in `ppc-tool run` pictures.
  - `tools/oracle/traffictrace.c` and `oracle_traffic`: AmiGTA1's traffic gate sites on NYC, seeds 1 to 3, 3,000 ticks each, every car's position, layer, heading and speed equal on every tick.
  - Found in AmiGTA1: two locals read before they are set (decision log).
  - Next: the player's car against the fleet and taking cars from it, then peds (done in stage 2).

- **2026-11-21. M4 stage 5: water; MIAMI in the README.**
  - On foot he walks into water and drowns; a car that falls short of a jump over water sinks. `World::health` (100, the drowning drains it), `Doing::Drowning`, and a stopgap wasted that starts him again at the level's start until M6.
  - The probe asks for the UP key as AmiGTA1 does, not the stick.
  - `walktrace.c` restates the walk into water and the drowning, and `drivetrace.c` ends its trace when the car sinks. New scripts `walk_water.txt` (151 ticks) and `drive_sink.txt` (75 car ticks) match AmiGTA1. New synthetic test: `walking_into_water_drowns_him`. Every tier green, with clippy and wasm-check.
  - README: how to choose a city, and how to play MIAMI (sections 202 and 203, `MIAMI.CMP`, `STYLE003`).
  - A known issue, from the owner: the get-in looks as if he goes in through the wrong side of the door. Logged for M6b, to compare frame by frame with the original.

- **2026-11-20. M4 stage 4: the vault; tank, boats and specials moved to M6b.**
  - `Doing::Vaulting`, `Doing::Sliding`, the far-side get-in (`cars::far_side`), the exit over the roof, SPACE on foot as jump; ped frames 91..94 and 41. `drive_basic.txt` now parks its car door-side; `vault.txt` goes over the roof three ways.
  - Tests: four synthetic (far side, blocked door, jump over a saloon, slide out from under a bus) and a render check that the vaulting player is drawn on his car. Every tier green; native and wasm agree on 20 scripts.
  - The tank, boat handling, the helicopter and the RC car moved to a new M6b, measured from the original under DOSBox-X (decision log).
- **2026-11-20. M4 stage 3: trains, and every check in cargo.**
  - `ppc_sim::trains`, `Doing::Riding`, train sprites; `stand` order; train stops in the run log.
  - Tests: `CmpBuilder` (ppc-formats) and 14 simulation tests on maps built in memory; `every_script_passes`; the Rust oracle tests (`oracle_walk_scripts`, `oracle_drive_scripts`, `oracle_random_walks`, `oracle_random_drives`, `oracle_trains`); `wasm_matches_native`; the render tests (`holecheck_every_map`, `the_simulation_is_drawn`); `ppc-tool` gains a library part for them.
  - Totals: `cargo test` 74 tests in about a second; `cargo data-test` 17; `cargo oracle-test` 6 (48 random runs, 36,000 train ticks, 19 wasm scripts).
- **2026-11-20. M4 stage 2: damage and wrecks.**
  - Dented panels from wall hits, sprite deltas in the atlas (still within 2048 rows on every map), door art on the way in and out, write-offs that burn and blow up, convertible drivers, and a fix: the car being got into was not drawn during the get-in.
  - Oracle and native-vs-wasm checks unchanged and green (nine scripts).
- **2026-11-20. M4 stage 1: the driven car.**
  - `ppc_sim::vehicle` (physics, wall resolve, layer rule), `ppc_sim::cars` (parked cars, door geometry, the per-tick drive with jumps), `World` state machine (on foot, entering, driving, exiting), `park` and `drive` orders.
  - Rendering: parked and driven cars drawn from the simulation, interpolated between ticks; the camera follows the car.
  - Oracle: `drivetrace.c` and driving comparisons; native and wasm agree on all eight scripts.
  - Totals: 59 unit tests, 14 data tests.
- **2026-11-20. M3 done.**
  - `ppc-fixed`: trig, generators and 16.16 helpers. `ppc-sim`: `clock`, `map`, `player`, `world`, `view`, `input`, `script`, `replay`, `script_world`, `hash` (FNV-1a over a fixed encoding).
  - `ppc-app`: the player runs in the window at 50 Hz, drawn between ticks; the camera follows him; the overlay shows his tick, block, layer and ground.
  - `ppc-tool run`, `tools/scripts/` (four scripts), `tools/oracle/` (walk harness, compare, fuzz), `tools/wasmcheck/` (native vs Node), and the `ppc-replay-wasm` crate behind it.
  - `LevelFiles` now carries its mission section; `Dataset` parses from `gta`/`london69`/`london61`.
  - Totals: 57 unit tests, 13 data tests; fmt, clippy, wasm-check and a release Trunk build (6.8 MB wasm) green.
- **2026-11-20. M2 done, except Safari.**
  - `ppc_render`: `city_mesh` (faces, slopes, lid rotation, flips, flat blocks, 16×16 chunks), `style_tables` (tile atlas, palettes, remap and animation tables for GRY and G24), `city` and `city.wgsl`, `sprites` and `sprites.wgsl`, `camera` (perspective, frustum, follow), `offscreen`.
  - `ppc_assets::level`: finds a section's map and the style beside it, by game.
  - `ppc-app`: loads `--game`/`--level`, flies the debug camera, draws the city and startup sprites, egui overlay with a block inspector, `--screenshot`. Web: folder picker, IndexedDB cache, `?game=&level=`.
  - `ppc-tool render` and `ppc-tool holecheck`: 0 uncovered pixels on all six maps.
  - Settled from the data: GRY lid remaps (FORMATS.md), startup object height and rotation, sprite art facing south, London 1961's style name.
  - Midway through, work stopped over whether a source port counts as recreating the game; the owner confirmed the source-port intent (decision log), and work resumed.
  - Totals: 38 unit tests, 12 data tests; clippy, wasm-check, test, data-test and a release Trunk build (6.8 MB wasm) all green.
- **2026-11-20. M1 done: MISSION.INI.**
  - `ppc_formats::mission`: sections, declarations with every number, commands. Handles the glued `-1[1003]` header, a flag touching its bracket, a full stop typed for a comma, backslash map paths and the DOS end-of-file byte. 2 unit tests.
  - Data test over MISSION.INI, MISSUK.INI, missuke.ini and misse8.ini, matching AmiGTA1's counts for [1] and [203].
  - Findings: the race texts belong to the multiplayer "Canonball Run" sections; MC.CMP is London 1961's deathmatch map.
  - `ppc-tool mission`.
  - Totals for M1: 11 parser modules, 24 unit tests, 11 data tests; clippy, wasm-check, test and data-test all green.
- **2026-11-20. M1: pictures, saves, CD map, probes.**
  - `ppc_formats::screen` (palettes, `.RAW`/`.RAT` with sizes found from the data), `career` (PLAYER_A.DAT, raw bytes and accessors), `cue` (CDAUDIO.DAT). 4 unit tests.
  - Data tests: 140 pictures and palettes, the save, both cue sheets (every file they name exists).
  - Probes: both MOVIE.SMK are 320×200 SMK2; the `.REP` demos are `{tick, input}` logs.
  - `ppc-tool export` handles `.RAW`/`.RAT` pictures.
- **2026-11-20. M1: texts, fonts, sound banks.**
  - `ppc_formats::fxt` (cipher, NUL padding, `[]` end marker, first-wins duplicates, Windows-1252), `fon` (glyphs, own palette, Carnage3D's accent table) and `sdt` (index, bounds, contiguity). 6 unit tests.
  - Data tests: every FXT, FON and SDT in GTADATA, GTADATA/UK and GTADOS/DATA parses; every bank tiles its RAW exactly.
  - Glyph sheets confirm the accent mapping: 140-glyph fonts have both cases, 118-glyph fonts upper case only.
  - The FXT is now an evidence source for PARITY.md: GOURANGA (8787), the big cards (4000–4005), respray refusals including the tank's, and race checkpoint lines.
  - `ppc-tool text` and font export.
- **2026-11-20. M1: style files.**
  - `ppc_formats::style` reads GRY v325 and G24 v336: tiles, animations, colour (GRY palette, remap tables and lid remaps; G24 CLUTs and palette index), objects, cars, sprites with deltas, and sprite category counts. 3 unit tests.
  - Data test: all nine style files parse, each map's tiles exist in its style, the base GRY/G24 pairs agree on objects and cars, and G24 CLUT counts match Carnage3D's integrity checks.
  - Findings: STYLE003.GRY declares one animation more than it holds; London's GRY has the base game's car table; the G24s add 25 HUD sprites.
  - `ppc-tool style <path> [--cars]` and `ppc-tool export <style>` (contact sheets of tiles, sprites, remaps and deltas, written to the gitignored `export/`).
- **2026-11-20. M1: CMP parser.**
  - `ppc_formats::cmp` with 2 unit tests, plus data tests that parse all six Director's Cut maps (NYC, SANB, MIAMI, UK, MC, UKE) and validate every column.
  - `ppc-tool map <path> [--at X,Y]`.
  - Found that `UK.MAP` and `MC.MAP` are CMP-headed, uncompressed editor maps (`docs/FORMATS.md`).
- **2026-11-20. M0 done.**
  - Workspace with 10 crates (`ppc-fixed`, `ppc-formats`, `ppc-assets`, `ppc-sim`, `ppc-render`, `ppc-audio`, `ppc-app`, `ppc-native`, `ppc-web`, `ppc-tool`).
  - Case-insensitive data guard in `.gitignore`, checked with `git check-ignore` against sample names.
  - `ppc-assets`: data-path resolution, case-insensitive `FsSource`, `MemSource`, dataset detection. 7 unit tests, plus 1 data test that finds GTA, London 69 and London 61, all with music.
  - Native `ppc`: Metal window on the Apple M1 Max at 2560x1600, about 120 fps with vsync.
  - Web: Trunk build; Chrome runs WebGL2 through ANGLE on Metal, and the surface tracks the canvas (2560x1600).
  - `ppc-tool info` prints the data folder and the games found.
  - `cargo build`, `cargo test`, `cargo wasm-check`, `cargo data-test` and clippy are all green.

- **2026-12-11. Cop car spawning probed in DOSBox-X.** On NYC the original puts a model-4 car on every one of the map's 21 `0xff` patrol routes from the first frame and leaves them standing; a wanted level sends the nearest ones within 0.2 s (one a head), and no cop car was added in 100+ s at two or four heads. Ours had three driving patrols and a 3..6 s countdown before each reinforcement. `police_start` now places all of them, idle and resident (kept wherever the player is); the reinforcement path (station / view ring, countdowns) is kept, but a chaser beyond the keep radius no longer fills the quota (guess, not probed: far patrols had starved the near spawn). Owner-driven scenarios the same day (`docs/M6B_PROBES.md`): chasing cars never U-turn and brake at the 5-block reach without closing in; a cop on foot never pulls a player out of his car until he has committed a crime of his own (`Score::guilty`), then does; cops on foot fire at the screen's edge from 3 heads, arrest at 2. **Cities:** only NYC was probed. The owner's reading (2026-12-11) is that the cops behave the same in all three of the 1997 game's cities (NYC, San Andreas, Miami), so NYC's measurements stand for them and our single police code is right. London (the expansion) is not assumed: the owner remembers its cops being more aggressive, and it needs its own probes. Heat-to-heads is unchanged. Tooling: `police_find` preset, `police_scenarios.py`, `analyze_cops.py`, `gta8.py cars` (car records at `0x144168`, 225 slots).
