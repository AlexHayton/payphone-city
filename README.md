# Payphone City

A Rust game engine compatible with _1997 Grand Theft Auto_ files, running natively on
desktop (macOS, Windows, Linux) and in the browser (WebGPU or WebGL2), with optional HD
art and effects.

The project has two goals:

1. **Play the original games** — run the 1997 _Grand Theft Auto_ and its
   _London 1969_ / _London 1961_ mission packs from **your own copy of the
   original data**.
2. **Ship a playable, freely licensed campaign** — bundle **Windy City**
   (`campaigns/windy_city/`), an original set of freely licensed game assets,
   audio, radio music, and missions set in a new Chicago-inspired city that the
   engine plays out of the box.

This repository contains **no data from the 1997 game**, and nothing derived
from it. Windy City plays immediately with no external files; to play the
original cities you supply your own copy (such as the freeware "classic"
release or a Director's Cut install containing `GTADATA/`). Asset licences and
Windy City radio music credits are listed in [THIRD-PARTY.md](THIRD-PARTY.md).

**No disassembly of the original game is permitted.** Where we need to
determine what the original engine does, we compute its behaviour by running it
in DOSBox and measuring from screenshots (alongside the MIT-licensed Carnage3D
and AmiGTA1 projects and public documentation).

## Feature Parity

| Status | Feature | Scope |
| --- | --- | --- |
| ☑ Done | NYC mission opcodes | Every command used in both NYC chapters is implemented. |
| ☑ Done | NYC opening jobs | Scripted playthroughs verify the car delivery and bank robbery from start to finish. |
| ☐ Next | Base-game missions | Finish SANB and MIAMI commands and triggers. Verify every job across all six chapters, including payouts and timing. |
| ☐ Planned | Front end and audio | Add chapter briefings, the high-score screen, remaining mission audio and intro movie playback on desktop and web. |
| ☐ Planned | London 1969 and 1961 | Complete the missions, left-hand traffic and pack-specific asset support. |
| ☐ Planned | Release polish | Finish settings and documentation. Check performance on Apple silicon and in Safari. |
| ☐ Planned | Optional HD art | Port `hdtex` and add an original/HD toggle. Keep tiles seamless and preserve vehicle and pedestrian colour remaps. |

The [parity ledger](docs/PARITY.md) tracks individual behaviours, and the
[implementation plan](IMPLEMENTATION_PLAN.md) records milestones and how
they are checked.

## Enhanced Mode

Alongside the original 1997 **Classic** palette look, Payphone City includes an
optional **Enhanced** rendering mode (enabled by default for interactive play)
that stays strictly render-side and WebGL2-compatible with zero impact on
simulation determinism:

- **Time-of-day cycle & lighting**: smooth 10-minute cycle across `Sunrise`,
  `Day`, `Golden Hour`, `Dusk`, and `Night` with ACES filmic tonemapping and
  real-time sun shadows (2048 on Low Effects, up to 4096 on Medium and High
  after a GPU startup check, with wider filtering on High), baked street-canyon AO, and dynamic
  pedestrian/vehicle/prop shadows.
- **Dynamic lighting**: directional car headlights (with analytic occluder
  shadows for pedestrians, vehicles, and street props), kerb streetlights,
  alternating emergency sirens, traffic-light halos, fires, and explosions —
  all raymarched against the city heightmap so light clips around building
  corners.
- **Surface detail & post-processing**: zero-VRAM runtime micro-normals on city
  tiles, curved car-body shading with pseudo-reflections, and quarter-resolution
  selective bloom.
- **Dynamic weather & wet streets**: session-seeded randomised transitions
  across `Clear`, `Misty`, `Rain`, and `Storm` with 3D parallax rain, storm
  lightning, sky-reflecting road puddles with animated raindrop ripples, and
  speed-scaled tyre splashes.

Press `` ` `` in-game to switch between **Classic** and **Enhanced**, scrub
time of day or weather continuously, or toggle individual effects. See
[ENHANCED_MODE.md](ENHANCED_MODE.md) for a full technical breakdown of how each
effect works.

## Screenshots

The desktop app opens on the launcher. Windy City is ready to play straight
away, and the second card adds your own copy of the 1997 games.

![The launcher: browsing from Windy City to the import card and back, then starting Windy City](docs/media/launcher.gif)

Windy City, captured from the desktop app on macOS:

| | |
| --- | --- |
| ![Windy City's title menu](docs/media/windy-title-menu.png) | ![Choosing a player](docs/media/windy-player-select.png) |
| ![Choosing a chapter on the map of Chicago](docs/media/windy-chapter-select.png) | ![A payphone call giving the first job](docs/media/windy-payphone.png) |
| ![A stolen car on a downtown street](docs/media/windy-downtown.png) | ![The launcher with Windy City selected](docs/media/launcher.png) |

## Setup

1. Install Rust (stable) with `rustup`. The `rust-toolchain.toml` adds the
   wasm target. Then run `sh tools/patch-crates.sh` once: it installs
   [patch-crate](https://github.com/mokeyish/cargo-patch-crate) and makes the
   patched copy of winit (see `patches/`) that Cargo builds with. Run it
   again after `cargo clean`, and with `--force` after a patch changes. You
   can build and play **Windy City** right away with no extra downloads.
   The launcher's About screen shows the licences; the release builds also
   list every Rust crate there, which `sh tools/crate-notices.sh` prepares
   (it installs [cargo-about](https://github.com/EmbarkStudios/cargo-about)).
   The web build keeps that text out of its bundle: it is a module of its
   own, loaded the first time About opens.
2. *(Optional, for the original 1997 cities)* Get the game: search for
   **GTA1 Director's Cut** and download it. It comes as a `.rar` or `.zip`;
   there is no need to unpack it.
3. *(Optional)* Point the engine at your original game data. The desktop
   program takes the first of:
   - `--data <archive or folder>`;
   - `PPC_DATA=<archive or folder>`;
   - `data = "..."` in `ppc.local.toml` (`cp ppc.local.toml.example ppc.local.toml`;
     the file is gitignored);
   - a `.rar` or `.zip` of the game in the same folder as the program (for an
     app bundle, the folder holding it);
   - the archive you chose last time;
   - otherwise choose an archive or folder on the setup screen, or drop the archive there. The app remembers the location
     (`~/Library/Application Support/GrandFairUseAuto/game.toml` on macOS).

   A folder is the one that **contains** `GTADATA/`. An archive may hold it
   at any depth. RAR 5 and ZIP archives are read in place and each file is
   checked against its checksum. Solid RAR archives, RAR 4 and archives
   split into parts are not read; `cargo run -p ppc-tool -- archive <file>`
   says whether an archive will do.

### Opening the macOS download

The macOS builds on the GitHub Releases page are signed ad hoc, not with an
Apple Developer ID, and are not notarized. On first launch macOS will refuse to
open the app. To open it, drag **Payphone City** into Applications, then
right-click (or Control-click) it, choose **Open**, and confirm. You can also
go to System Settings → Privacy & Security and choose **Open Anyway**. If macOS
still says the app is "damaged", clear the download quarantine flag:

```sh
xattr -dr com.apple.quarantine "/Applications/Payphone City.app"
```

### Windows native builds

If `rustup show active-toolchain` reports `x86_64-pc-windows-gnu`, install
MinGW-w64 binutils (for example, `pacman -S mingw-w64-x86_64-binutils` in the
MSYS2 MINGW64 shell) and add MSYS2's `mingw64\bin` directory to `PATH`.
Cargo's GNU Windows linker needs `dlltool.exe` from that directory; `cargo
check` may pass without it, but `cargo build` will fail while linking
dependencies. Alternatively, use the `x86_64-pc-windows-msvc` Rust toolchain
with Visual Studio C++ Build Tools installed.

## Running

```sh
cargo run --release -p ppc-native                         # launcher (Windy City + any local 1997 packs)
cargo run --release -p ppc-native -- --game windy         # Windy City (bundled Chicago campaign)
cargo run --release -p ppc-native -- --level 102          # SANB (requires your 1997 data)
cargo run --release -p ppc-native -- --level 202          # MIAMI (requires your 1997 data)
cargo run --release -p ppc-native -- --game london69 --level 2
cargo run -p ppc-tool -- info                             # what's in your game data
cargo run --release -p ppc-tool -- archive game.rar --all # will this archive do?
```

You start on foot at the level's starting point. Traffic drives the streets
and people walk the pavements. Any car can be taken: the ones parked around
the city, or one out of the traffic, whose driver you drag out. Your car rams
traffic and traffic shunts back, and runs people over. You can use weapons,
draw police attention and take jobs from payphones.

### Choosing a city

`--level` takes a section number from `GTADATA/MISSION.INI`. Each city has two
sections, one per chapter. Both use the same map, with their own starting
points and mission scripts. The map names its style, which is loaded from beside
it: `.G24` if present, otherwise `.GRY`.

| City                            | `--level`          | Map         | Style         |
| ------------------------------- | ------------------ | ----------- | ------------- |
| Windy City (`--game windy`)     | bundled            | Chicago     | bundled       |
| NYC                             | `1` (default), `2` | `NYC.CMP`   | `STYLE001`    |
| SANB                            | `102`, `103`       | `SANB.CMP`  | `STYLE002`    |
| MIAMI                           | `202`, `203`       | `MIAMI.CMP` | `STYLE003`    |
| London 1969 (`--game london69`) | `2`, `3`, `4`      | `UK/UK.CMP` | `UK/STYLE001` |

### Career saves

The title menu remembers the selected player, names, scores and options. Open **Options → Key bindings** to remap gameplay keys, then use **Back to options → Save**. The in-game HUD filter is saved when you change it. A game over in a chapter launched from the menu records the player's score.

Press **F2** to quicksave and **F3** to quickload. Each player has two slots per dataset. Completing a mission updates the autosave slot. Quickload uses the manual slot first and falls back to the mission autosave when the manual slot is empty. Loading keeps your current options and bindings.

Press **Escape** during play to pause, save, choose a checkpoint, open the map, change options or controls, restart the chapter, return to the title, or quit on desktop. The browser also has a touch pause button.

At the title, choose a player and then a chapter. If that chapter has a compatible save, **Continue** opens its newest checkpoint, **Load checkpoint** lets you choose a save for that chapter, and **Start chapter** starts from the beginning. Otherwise the chapter starts immediately.

The first run imports the base game's career if available. On macOS the port stores its own database at `~/Library/Application Support/GrandFairUseAuto/career.sqlite3`. Windows uses `%APPDATA%/GrandFairUseAuto`, and Linux uses `$XDG_CONFIG_HOME/GrandFairUseAuto` (default `~/.config/GrandFairUseAuto`). The browser keeps the database in IndexedDB for the current origin, independently of the cached game files.

Career schema upgrades run in a SQLite transaction when the game opens the database. Checkpoints carry a separate simulation format version and a fingerprint of the mission, map and style files. The load menu marks incompatible slots and still lets you start a chapter. The current simulation reads version 2 checkpoints. Careers with version 1 checkpoints retain their options, bindings and progress.

### Playing MIAMI

```sh
cargo run --release -p ppc-native -- --level 202     # MIAMI, first chapter
cargo run --release -p ppc-native -- --level 203     # MIAMI, second chapter
./target/release/payphone-city --level 202           # the same, once built
```

- **Web:** run `trunk serve` and open `http://127.0.0.1:8080/?level=202`.
- **Data:** add `--data <archive or folder>` if you have not set
  `ppc.local.toml` or `PPC_DATA`, kept the archive beside the program or
  chosen one before.
- **Checking it loaded:** the log should show `GTADATA/miami.cmp: … faces`
  and MIAMI's trains (2 trains, 3 stations).
- **Without a window:** `--screenshot vc.png` saves the first frame and quits.

Testing on MIAMI:

```sh
cargo run -p ppc-tool -- run tools/scripts/walk_basic.txt --section 202   # any script, on MIAMI's map
cargo run -p ppc-tool -- render GTADATA/MIAMI.CMP --at 9,19               # an offscreen picture of the city
```

A script runs on MIAMI if its header says `# section: 202`.

| Key                     | Does                                                                                                                                                                                                                                                                                                                                    |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Arrows or WASD          | on foot: run forward or back, turn. In a car: accelerate, reverse, steer                                                                                                                                                                                                                                                                |
| Shift                   | walk instead of run                                                                                                                                                                                                                                                                                                                     |
| Return                  | get into the nearest car, or out of yours                                                                                                                                                                                                                                                                                               |
| Space                   | handbrake; on foot, jump: over a low car, under a tall one                                                                                                                                                                                                                                                                              |
| Scroll wheel, `+` / `-` | zoom. Zooming out stops where the picture would show the edge of the living city, where people and cars come and go; the camera also pulls back by itself as you speed up                                                                                                                                                               |
| F                       | free look: drag with the right mouse button to tilt and turn                                                                                                                                                                                                                                                                            |
| R                       | look straight down again                                                                                                                                                                                                                                                                                                                |
| C                       | detach the camera and fly over the city with the arrows (Shift: faster); C again returns to the player                                                                                                                                                                                                                                  |
| Ctrl                    | fire: a punch with no gun, else the gun you hold (held, it keeps firing)                                                                                                                                                                                                                                                                |
| Tab                     | the special key: the horn, or in a police car, ambulance or fire engine the siren                                                                                                                                                                                                                                                       |
| Z / X                   | previous and next weapon, skipping any with no rounds                                                                                                                                                                                                                                                                                   |
| Keypad `*`              | every gun with 99 rounds: the original's own key for it, which needed a cheat; always on until the cheats come (M8)                                                                                                                                                                                                                     |
| F6                      | pause                                                                                                                                                                                                                                                                                                                                   |
| `` ` ``                 | debug menu (hidden at start): the frame counter, frame time and rate, the simulation's tick and counts (cars, people, shots, fires, explosions), the renderer's counts, the player's block, health, gun, score and wanted level with a **Top up ammo** button (as keypad `*`), the camera and view mode, and the block under the cursor |
| Esc                     | quit                                                                                                                                                                                                                                                                                                                                    |

The original's keys (its default layout) do what they did there; the debug keys keep off them. F5 (the radio), F7 and F10 (repeat a message), F9 (the area's name), F8 (the frame limiter) and F11 (the screen mode) are kept for when those arrive.

`--screenshot shot.png` saves the first frame and quits; `--size 1600x900` sets the window's size. Windows wider than 21:9 get black bars at the sides.

Inspecting the data (`ppc-tool --help` lists everything):

```sh
cargo run -p ppc-tool -- map GTADATA/NYC.CMP --at 25,18     # a map, or one column of it
cargo run -p ppc-tool -- style GTADATA/STYLE001.G24 --cars  # a style and its vehicles
cargo run -p ppc-tool -- mission GTADATA/MISSION.INI        # the level scripts
cargo run -p ppc-tool -- text GTADATA/ENGLISH.FXT --grep gouranga
cargo run -p ppc-tool -- export GTADATA/STYLE001.G24        # contact sheets in export/ (gitignored)
cargo run -p ppc-tool -- render GTADATA/NYC.CMP --at 64,64  # the city drawn offscreen, to export/render/
cargo run -p ppc-tool -- holecheck GTADATA/NYC.CMP          # undrawn pixels at 8 viewpoints (expect 0)
cargo run -p ppc-tool -- run tools/scripts/walk_ramp.txt     # play a test script and check it
```

`ppc-tool run` plays a script from `tools/scripts/` headless and checks its
`# expect:` and `# reject:` lines. `--hash-every 50` prints state hashes,
`--trace` the player's state every tick, `--out shots/f` a picture for each
`dump`, and `--record input.txt` the input as a replay.
`# mission: on` runs the section's mission script. A script can bring its
own instead: each `mission …` line is one line of a `MISSION.INI` section
(declarations, `-1`, commands, `-1`), run by the real interpreter in place
of the section's (`tools/scripts/counter_punch.txt`).

The web build uses Trunk, Clang and LLVM’s `llvm-ar` for SQLite. On macOS with Homebrew LLVM, set `AR_wasm32_unknown_unknown="$(brew --prefix llvm)/bin/llvm-ar"` in your environment.

```sh
cd crates/ppc-web && trunk serve     # http://127.0.0.1:8080
sh tools/web/build.sh                # the release bundle, in crates/ppc-web/dist
```

The web launcher plays the bundled Windy City campaign immediately, and also
lets you **Select game archive** to play the original 1997 games from your own
copy. It reads only the files a level needs out of the chosen `.rar` or
`.zip`, a slice at a time (about 41 MB of a 215 MB archive), and keeps them in
the browser's storage (IndexedDB), so later visits start straight away.
Nothing is uploaded, and the page's content security policy lets it talk
only to its own site. An unpacked folder works too. "Game data" (top right)
chooses another or forgets the saved files. `?level=102` or
`?game=london69&level=2` picks the level.

On a touch screen the keys appear as icon buttons along the bottom: movement
or the steering wheel on the left; on the right, aiming or the pedals, the car
(in and out), jump and horn. `?touch` shows them anywhere. Map and full screen
sit at the top left, under the weapon icon, and below them the buttons that
change weapon, once there is one to change to. Full screen (top right in the
launcher) fills the screen, and on a phone asks to turn to landscape. iPhones give pages no full screen; there the button is hidden, and
adding the page to the home screen opens it without the browser's bars.

### Hosting the web app

The bundle is static and holds no copyrighted 1997 game data. `tools/web/build.sh` builds it
the same way everywhere. Two ways to host it:

- **GitHub Pages:** `.github/workflows/pages.yml` builds and publishes it on
  each push to `main`. Turn it on once under Settings > Pages > Source:
  GitHub Actions. Pages needs a public repository, or a paid plan for a
  private one.
- **Vercel:** `vercel.json` builds it on Vercel (installing Rust and Trunk
  first) and serves `crates/ppc-web/dist`. Import the GitHub repository at
  vercel.com/new, or from a checkout: `npx vercel link`, then `npx vercel`
  for a preview and `npx vercel --prod` for production.

## Checks

Run `git config --local core.hooksPath .githooks` once per clone to enable
the pre-commit hook. It formats the workspace and runs `cargo clippy --all-targets`.
If formatting changes files, review and stage the changes before retrying.

```sh
cargo test          # no data needed: unit tests, and the simulation on small maps built in memory
cargo data-test     # against your game data: formats, every level walkable, every script in
                    # tools/scripts/, the holecheck on six maps, the player and cars drawn
cargo oracle-test   # against AmiGTA1 and across platforms (needs more, see below)
cargo test-all      # all of the above
cargo wasm-check    # everything that ships to the web builds for wasm32
cargo clippy --workspace --all-targets
```

`cargo oracle-test` builds AmiGTA1's own walking, driving, train and traffic
code from a sibling `../AmiGTA1` checkout (or `$AMIGTA1`) with clang, runs the
scripts in `tools/scripts/` marked `# oracle: walk` or `# oracle: drive`, 48
random walks and drives over the three cities (with the traffic, trains and
crowd around the player, every car and every ped compared), 12,000 ticks of every city's
trains, and AmiGTA1's traffic test (four NYC sites, three seeds,
3,000 ticks each; `PPC_TRAFFIC_TICKS` changes the length) through both, and
compares every tick. Nothing of AmiGTA1 is copied into this
repo. It also runs the scripts natively and as wasm in Node and compares their
logs and state hashes; that needs Node and the wasm-bindgen CLI matching
`Cargo.lock` (Trunk's cached copy is used if present).

## Credits

Payphone City ports knowledge and code from
[Carnage3D](https://github.com/codenamecpp/carnage3d) and AmiGTA1, both MIT.
See [THIRD-PARTY.md](THIRD-PARTY.md) and [docs/REFERENCE_MAP.md](docs/REFERENCE_MAP.md).
Grand Theft Auto is a trademark of Take-Two Interactive. This project is not
affiliated with or endorsed by Rockstar Games or Take-Two Interactive.
