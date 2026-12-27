# Milestone 6b: DOSBox-X Measurement & Verification Checklist

Tracks every measurement and verification probe run against the 1997 DOS original (`GTADOS/GTA8.EXE`) under `tools/dosprobe`. Tick boxes as each item is measured, record the probe script path and observed numbers in place, and summarize the resulting changes in `IMPLEMENTATION_PLAN.md` and `docs/PARITY.md`.

### Probe Strategy: Overlay Test Maps

Because `tools/dosprobe/run.py` mounts the owner's game folder under DOSBox-X with a scratch `-t overlay` layer on top, placing generated files into `<overlay>/GTADATA/` lets unmodified `GTA8.EXE` boot directly into controlled probes on Level 1 without touching original game data or committing copyrighted assets:

1. **Synthetic `CmpBuilder` `.CMP` + custom `MISSION.INI`:** Generate tiny, noise-free test arenas (shooting range with crates/wall/ped/car; straight runway + one lit crossing; water basin + shoreline + dock; tank/RC/helicopter/`SPRAY` arena) using `ppc_formats::cmp::CmpBuilder` (adding minimal `locations`, `District`, valid style lid tile, and block-dedup helpers). The exact same `.CMP` file can be run in both `GTA8.EXE` and `ppc-tool` side-by-side.
2. **`MISSION.INI`-only overlay on real city maps (`NYC.CMP` / `SANB.CMP` / `MIAMI.CMP`):** Override only `GTADATA/MISSION.INI` when full city traffic, real intersections, or level-specific ped tables (Hare Krishnas / Elvises) are needed, placing `[1]`'s `PLAYER` spawn and probe vehicles/peds right beside each other.
   `tools/dosprobe/level_overlay.py --section N --player x,y,z [--donowt labels]` copies a real level's section (its own map, cars, peds and script) into the level-1 slot, moves the player's start, and can blank chosen commands; e.g. `--section 202 --player 248,132,4` starts beside MIAMI's kill-frenzy tank. `tools/dosprobe/cmp_patch.py --map MIAMI.CMP --field x0-x1,y0-y1 --out DIR` adds a copy of the city map to the same overlay in which a rectangle's road is field, with no traffic arrows. Traffic does not spawn on it or drive into it, and it still looks like road. Patched columns and blocks are appended, so the rest of the map is untouched.
3. **Declaration gotchas found in M6b:** `PLAYER`'s first number is the id of his start car (`85 1 (6,9,1) PLAYER 84 256` names the `PARKED` car 84 beside him). With a `PLAYER 1` that names no car and is declared *before* the `PARKED` cars, the car he gets into boards but will not drive, so the synthetic arenas declare the player after their cars. A `CARTRIGGER`'s car id sits in the trigger's radius slot around (0,0), so it needs a large id (the levels use 2500, 3000) to cover the map. A declaration's `z` counts layers down from the top of the six-layer map: `z = 5 −` the map layer of the lid the thing stands on. Ground lids at layer `1` give `z=4`; MIAMI's own telephone at `(159,36,3)` stands on a lid at layer `2`. In `ppc-tool map --at`, the ground type shows in the air block *above* the lid, so read the layer from the lid, not the type. A vehicle model must be in the level's style: `PARKED 31` (NYC's Bulldog) on MIAMI stops `GTA8.EXE` with "Error 78.83: create car failed on type 31" while the map loads (`ppc-tool style … --cars` lists a style's models). A declaration's angle runs `0` south, `256` east, `512` north and `768` west. Seen on MIAMI's tanks: `512` points the barrel up the screen and the level's own `768` points it west. An angle of `0` faces south, not north.

**Frame-Rate & Scale Calibration (`tools/dosprobe/scripts/fps_cal.probe`, `analyze_burst.py`):**
- VGA refresh runs at `70.081 Hz` (`14–15 ms`/vsync); `GTA8.EXE`'s game simulation is frame-limited to **`23.333 Hz` (`3` VGA frames = `42.86 ms`/game frame)**.
- Swept DOSBox-X `--cycles` across `60000` (`20.408 FPS`, occasional 6–7 VGA frame drops), `150000` (`22.237 FPS` incl. initial key delay; `28/33` intervals exact 3 VGA frames, steady `23.35–23.79 FPS` in `p_auto`/`fl_single`/`fl_auto`), and `250000` (`21.784 FPS`, already plateaued): **use `--cycles 150000`** as the calibrated plateau.
- Block ruler scale (`640×400`, ground layer `z=1`): `2` blocks = `216 screen px` -> **`1 block (32 world px) = 108.00 screen px`** (**`3.375 screen px / world px`**; independently confirmed by player-to-wall distance `2.5 blocks = 271.5 screen px`). Raw `640×400` VGA captures are exact `2×` pixel-doubled `320×200` (`54.33 × 45.33` native px/block across `3` tiles: `163 × 136`, exact `6:5` CRT pixel aspect ratio).

---

## 0. Harness Setup (`tools/dosprobe`)

- [x] **Patched DOSBox-X build (`tools/dosprobe/build/dosbox-x`)**
  - Upstream DOSBox-X (`322a07a`) built from source on macOS ARM64 with SDL2 and `ppc_probe.{h,cpp}` (`PIC_Ticks` scripted input, frame capture, RAM `memdump`, `savestate`/`loadstate`, clean `quit`).
  - **Probe script:** `tools/dosprobe/build.sh`
  - **Measured:** Compiled cleanly (`DOSBox-X version 2026.10.01 SDL2`).
  - **Follow-up / status:** Done.
  - **Windows continuation:** Built the pinned source with MSYS2 MinGW and the probe hooks. `windows_smoke3` completed four frame captures and a 1 MiB RAM dump with clean scripted exit. Windows builds use `dosbox-x.exe`; the original macOS determinism results above have not yet been rechecked on Windows.

- [x] **Headless `GTADOS/GTA8.EXE` boot & capture check**
  - Verify `SDL_VIDEODRIVER=dummy` + `output=surface` boots `GTA8.EXE` via overlay mount, writes `.ppm`/`.png` captures with correct RGB channel order, and dumps guest physical RAM without mutating `PPC_DATA`.
  - **Probe script:** `tools/dosprobe/scripts/boot_smoke.probe`
  - **Measured:** `smoke1` captured `boot_2500` (720×400), `boot_4500` (720×400), `boot_7500` (640×480), `boot_10500` (640×480 GTA character-select screen, accurate colours), and `ram_sample.bin` (`1,048,576` bytes, `261,349` non-zero) at `tick=10800`. Added `ffmpeg`/`sips` fallback in `tools/dosprobe/run.py` for `--png`.
  - **Follow-up / status:** Done.

- [x] **Cross-run determinism verification (`smoke1` vs `smoke2`)**
  - Re-run `boot_smoke.probe` cleanly into `tools/dosprobe/out/smoke1` and `smoke2` with `--png` and compare `shasum -a 256` across all `.ppm`, `.png`, and `.bin` outputs.
  - **Probe script:** `tools/dosprobe/scripts/boot_smoke.probe`
  - **Measured:** Pinned `synchronize time=false`, `fastbioslogo=true`, `startbanner=false`, and `-fastlaunch` in `tools/dosprobe/run.py`, plus `ppc_probe_init_time()` (CMOS/RTC + host `srand`) and `ppc_probe_seed_rand()` (`DOS_CreateTempFile` `initRand()`, eliminating the 8-byte DOS/4GW swapfile diff). Across `smoke1` and `smoke2` (`--run-name smoke`): all 4 `.ppm` frames, all 4 `.png` frames (`boot_10500.png` SHA-256 `ef78675b1f3bb099c11e65b56488c7f23c362edfa84332d7aa24a056beb2b661`), `ram_sample.bin` (`1,048,576` bytes, SHA-256 `619e4678172c6ecb827d8a1902a2c8ffa0fd923fba5f9be63c74ef02f92cf1a6`), and every `probe.log` tick (`2501`, `4513`, `7512`, `10512`, `10600`, `10800`) and CPU cycle count (`217364353`) match bit-for-bit.
  - **Follow-up / status:** Done.

- [x] **Overlay test-map boot (`--overlay` + `CmpBuilder` `.CMP` + custom `MISSION.INI`)**
  - Add `--overlay <dir>` support to `tools/dosprobe/run.py` and add minimal `locations`, `District`, and block-dedup helpers to `ppc_formats::cmp::CmpBuilder`, then verify unmodified `GTA8.EXE` boots straight into a synthetic Level 1 test arena via `-t overlay`.
  - **Probe script:** `tools/dosprobe/scripts/arena_smoke.probe` (generated with `cargo run -p ppc-tool -- probe-overlay arena --out tools/dosprobe/build/overlays/arena`)
  - **Measured:** Added repeatable `--overlay DIR` staging in `tools/dosprobe/run.py` (with pinned deterministic mtimes) plus block/column deduplication and `sample_number`/`route`/`police_station`/`hospital`/`fire_station`/`district` builders on `ppc_formats::cmp::CmpBuilder`. Unmodified `GTADOS/GTA8.EXE` booted `[1]` onto `TEST.CMP` (`262,389` bytes, `6` deduplicated blocks) + custom `MISSION.INI` (`288` bytes) with player at `(127,128)` facing east toward parked model-31 car at `(129,128)`; holding `up` for `800 ms` shifted the background viewport `14` px (`mean abs err=0.00`). Re-running into `arena1` and `arena2` (`--run-name arena --png`) produced bit-identical SHA-256 across all 7 `.ppm`/`.png` frames (`arena_start.png` `ca6432708a35ff5874721325acf524241fadc7329d368a833f1ffbf320a1b880`, `arena_moved.png` `e0e2c4807ddfbc7922e08054e699010d1822e8e121140d2e14a79854eb8acc7f`), `ram_sample.bin` (`e0a691a8b13584097afd29054237735642426df4dce850764bdd52fd409cedf0`), and `probe.log` ticks, leaving the source overlay directory and `PPC_DATA` untouched.
  - **Follow-up / status:** Done. Ready to probe Section 1 (weapon fire rates & projectile speed) on synthetic/overlay arenas.

---

## 1. Weapons & Combat

- [x] **Weapon fire rates & projectile speed** *(user observation: weapons fire too fast)*
  - Measure shots/sec and frame/ms spacing while holding Fire for **pistol**, **machine gun**, **rocket launcher**, **flamethrower**, and **fist punch**, plus projectile travel speed and flame puff lifetime.
  - Previous code (`crates/ppc-sim/src/weapons.rs`): `Arms::tick` ran at 50 Hz and decremented `cool` before checking `self.cool == 0`, so `cooldown = 1` (machine gun & flamethrower) fired on **every 50 Hz tick = 50 shots/sec**; pistol (`cooldown = 10`) fired at **5.0 shots/sec**; rocket (`cooldown = 20`) fired at **2.5 shots/sec**; `Weapons::tick` also advanced shots at 50 Hz (`BULLET_SPEED = 15`, `BULLET_LIFE = 20`, `ROCKET_SPEED = 10..15`, `FLAME_FRAMES = 10`).
  - **Probe script:** `tools/dosprobe/scripts/weapons_rate.probe` (on `shooting` preset via `ppc-tool probe-overlay shooting`), `tools/dosprobe/scripts/weapons_open.probe`, `tools/dosprobe/scripts/weapons_ammo.probe` (`--cycles 150000`; determinism verified bit-for-bit across `weapons_det1` vs `weapons_det2`)
  - **Measured:** All game-frame timings step at **`23.333 Hz` (`42.86 ms`/game frame)**, NOT `50 Hz`:
    - **Fist punch:** `6` states (`5` active sprite phases + `1` idle) × `2` game frames = **`12` game frames (`514 ms` cycle, `1.94 punches/sec`)**.
    - **Pistol:** `1` shot every **`10` game frames (`428 ms`, `2.333 shots/sec`)**; HUD decremented `99 -> 92` (`1` unit/shot). Bullet travels **`25.71 screen px/frame` = `7.62 world px/frame` (~`15` half-px per `23.333 Hz` frame, `~170 wpx/s`)**.
    - **Machine gun:** Fires **`1` bullet every `23.333 Hz` game frame (`42.86 ms`)** at **`~7.6 wpx/frame`** (`15` half-px), pausing **`1` game frame** when shot #1 frees its slot/expires (observed at frame `11`/`22`/`33` against wall `2.5` blocks east, and at frame **`20` (`t=24370`, `+813 ms` after first bullet)** in open west corridor, confirming **`BULLET_LIFE = 20` game frames (~`857 ms`)**; effective sustained open-air rate `~22.2 shots/sec`, or `23.333 Hz` per frame vs `ppc-sim`'s prior `50 Hz`). Non-cheat `AMMO_PER_UNIT = 5` verified in `weapons_ammo.probe` (`weapons_ammo4`, cycling `x` twice from Flame to MG): firing `mg_crate` decremented the HUD `20 -> 14` (`-6` units) at `5`-game-frame intervals (`t = 27147, 27375, 27575, 27803, 28017, 28231`, mean `216.8 ms`/unit).
    - **Rocket launcher:** `1` rocket every **`20` game frames (`856.5 ms`, `1.167 rockets/sec`)**; HUD decremented `99 -> 95`. Flight step **`+22` screen px** on frame 1 (`~6.5 wpx`, `13` half-px), then **`+26..+28` screen px/frame** (`~8.1 wpx/frame`, `~15–16` half-px) until wall burst/fires.
    - **Flamethrower:** Single puff (`fl_single`) visible for **`9` game frames (`385 ms`, gone frame `10`)**, moving **`~12.2 screen px/frame` (`3.6` world px/frame = `~7` half-px)**. Continuous fire (`fl_auto`) emits **`9` consecutive game frames ON + `1` game frame OFF** (`428 ms` period = **`21.0 puffs/sec`** vs `ppc-sim`'s prior `50 puffs/sec`). Non-cheat `AMMO_PER_UNIT = 5` verified in `weapons_ammo.probe` (`weapons_ammo4`): firing `fl_crate` decremented the HUD `10 -> 04` (`-6` units) at exact `5`-game-frame intervals (`gf = 5, 10, 15, 20, 25, 30`; `t = 24493, 24707, 24936, 25135, 25349, 25563`, mean `214.0 ms`/unit = `5 × 42.86 ms`).
  - **Follow-up / status:** Done. Added `clock::weapons() = Ratio(7, 15)` (`23.333 Hz` on `50 Hz` sim) + `Ratio::phase()` in `crates/ppc-sim/src/clock.rs`; updated `Arms::tick` (`fire_queued` latch + `gun_step`-clocked cooldowns/firing, keeping `punch_left` at `50 Hz`) and `Weapons::tick` (gating projectile `fly` and splat countdowns on `gun_step`, keeping `burn_fires`/`blasts`/`wreck_sweep` at `50 Hz`) in `crates/ppc-sim/src/weapons.rs`; stepped and hashed `weapons_clock` in `crates/ppc-sim/src/world.rs`; added `weapon_fire_rates_projectile_speed_and_splat_lifetime_match_original` in `crates/ppc-sim/tests/synthetic.rs`; patched AmiGTA1 oracle via `tools/oracle/weapons_clock.pl`, `tools/oracle/build.sh`, `tools/oracle/fleet.h`, `tools/oracle/walktrace.c`, and `tools/oracle/drivetrace.c`. Verified with `cargo test --workspace`, `cargo wasm-check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `cargo data-test`, and `cargo oracle-test`.

- [x] **Bullet splat lifetime**
  - Measure how long bullet impact splats remain visible on the map (`SPLAT_TICKS = 8` provisional from AmiGTA1 in `crates/ppc-sim/src/weapons.rs`; `IMPLEMENTATION_PLAN.md` decision log, `docs/PARITY.md`).
  - **Probe script:** `tools/dosprobe/scripts/weapons_rate.probe` (`p_single` vs wall) and `tools/dosprobe/scripts/weapons_open.probe` (`car_splat` vs unobstructed Bulldog car)
  - **Measured:** Against an unobstructed parked car (`car_splat_0026..0039`, gone at `0042`), the blue/cyan impact spark stays visible for **`5` game frames (`t=20675..20861`, gone `t=20903` = `~214–228 ms`)**. Against an east building wall (`x=130`), the first 3 frames are occluded behind the 3D wall overhang and the last `2` spark/smoke frames (`p_single_0043..0046`, gone `0049` = `~86 ms`) spill west past `x=592`.
  - **Follow-up / status:** Done. Set `SPLAT_TICKS = 5` in `crates/ppc-sim/src/weapons.rs` and gated splat countdown in `Weapons::tick` on `gun_step` (`23.333 Hz` ≈ `214 ms`), mirrored in `tools/oracle/weapons_clock.pl` and covered in `crates/ppc-sim/tests/synthetic.rs` (`weapon_fire_rates_projectile_speed_and_splat_lifetime_match_original`) and `cargo oracle-test`.

- [x] **Explosion score attribution**
  - Verify whether *every* car blowing up pays the player `100` points regardless of who caused it, or only player-caused / nearby blasts (`IMPLEMENTATION_PLAN.md` M6b & decision log).
  - **Probe script:** `tools/dosprobe/scripts/combat_expl_score1.probe`, `tools/dosprobe/scripts/combat_expl_score1b.probe`, `tools/dosprobe/scripts/combat_expl_score1c.probe` (`combat_score` overlay); `tools/dosprobe/scripts/combat_expl_score2.probe`, `tools/dosprobe/scripts/combat_expl_score2c.probe` (`combat_score_nonplayer` overlay); owner-run interactive `combat_tanker_npc` overlay (`--cycles 150000`)
  - **Measured:**
    - **Player-caused car kills & chain explosions (settled in DOSBox-X, consistent across `PARKED` & `StartupObject` Bulldogs `model 31`, `dmg=100`):**
      - `1` Rocket kill pays **`+100`** only (`combat_expl_score1c` `after_r1_parked`: `0 -> 100`; `combat_expl_score1` `rocket_hit_0024`: `400 -> 500`, popup `100`).
      - Adjacent car chain-exploding within the 13-frame streak window pays **`+200`** (`streak 2`, confirmed in `combat_expl_score1` `rocket_hit_0054` `500 -> 700` popup `200`, and `combat_expl_score1c` `startup_p16_0065` popup `200`).
      - `16` Pistol shots to wreck + explode a Bulldog: shots `1..15` pay `+10` each (`+150`; `1b` `after_15 = 150`, `1c` `startup_after_15 = 250`); lethal shot `16` awards **`+150`** (`startup_p16_0023` popup `150`), followed `1` game frame later by **`+100`** (`startup_p16_0026` explosion popup `100`) = **`+250`** single car (`150 -> 400` in `1b`) or **`+450`** with an adjacent chain (`250 -> 700` in `1c`).
    - **NPC-caused vehicle explosion (visually confirmed by owner in DOSBox-X):** In the `combat_tanker_npc` arena, the player drove the normal `StartupObject` Tanker toward a rocket-armed hostile ped, got out, and the NPC's rocket destroyed the tanker. The HUD score did not increase. This confirms that an NPC-destroyed vehicle awards the player **0 explosion score**. The controlled setup also avoids the invulnerable script-spawned parked cars that blocked the earlier attempts.
    - **Behavioral rule:** Both explosion-hit scoring and car-wreck scoring require a player attacker, and chain blasts inherit the originating attacker's ownership — consistent with the observed zero award for a non-player attacker.
    - Earlier `combat_expl_score2c` and `combat_expl_score_script.probe` runs did not confirm a car explosion: the target survived or did not visibly spawn. They are superseded by the successful `combat_tanker_npc` observation.
  - **Follow-up / status:** Done. Fleet cars carry `player_kill`, set when the player's bullet, flame, rocket, blast or ramming harms them (and when his own bomb goes off); `Weapons::wreck_sweep` pays the `100` only for such a car and passes the owner on to the blasts it makes, so a chain he started stays his. A wreck somebody else caused pays nothing. Covered by `a_car_blowing_up_pays_only_when_the_player_caused_it` (the oracle's player-caused cases are unchanged). The existing direct `+100` on a rocket hit is kept to match AmiGTA1; a lone rocket kill pays `+100` in `GTA8.EXE` but `+200` in `ppc-sim` (hit plus wreck), and the streak (`+200` for a chain car) and the `+150`/`+100` pistol-kill split are not modelled yet. Nor is the far-wreck rule found with the tank, that a wreck 8 or more blocks from the player pays nothing. Measured since: a streak doubles, 100, 200, 400, 800 … (tank entry, below).

- [x] **Fire-key latch across `WASTED`**
  - Verify whether holding Ctrl continuously through `WASTED` and hospital respawn immediately fires/punches on respawn or requires releasing and re-pressing Ctrl (AmiGTA1 latches on key events and clears on `WASTED`; `ppc-sim` previously read held `Buttons`; `IMPLEMENTATION_PLAN.md` decision log).
  - **Probe script:** `tools/dosprobe/scripts/combat_wasted_latch.probe` (`combat_water` overlay, `--cycles 150000`; partial synthetic run only)
  - **Measured (not pursued for DOS parity):** Synthetic `combat_wasted_latch3` exited at respawn (`t=22767`, `respawn_held_0123.png`) with `Error 174.219: No available hospital release location : 0`. Per owner decision, original DOS parity is intentionally not sought for this item (planned `combat_wasted_nyc` probe dropped), adopting AmiGTA1's key-event latch clearing on `WASTED`.
  - **Follow-up / status:** Done. Event-latched `arms.fire_held` via `World::prev_fire` in `crates/ppc-sim/src/world.rs` so `WASTED` clears `fire_held` and a continuously held `Buttons::FIRE` stays disarmed across hospital and immediate respawns until released and re-pressed; cleared `fire_held = 0` on `WASTED` in `tools/oracle/walktrace.c` (`rocket_close.txt` parity); covered by `fire_key_latch_clears_across_wasted_until_released` in `crates/ppc-sim/tests/synthetic.rs`.

- [x] **Firing while drowning**
  - Verify whether a drowning player in water can fire weapons (`IMPLEMENTATION_PLAN.md` decision log).
  - **Probe script:** `tools/dosprobe/scripts/combat_drown.probe` (`combat_drown2`), `tools/dosprobe/scripts/combat_drown_held.probe` (`combat_drown_held2`, `combat_water` overlay, `--cycles 150000`)
  - **Measured:** **Allowed while drowning underwater.** `combat_drown2` fired Rocket `99 -> 98` while submerged (`t=22858`); `combat_drown_held2` fired continuous MG bullets southward underwater (`drown_mg_held_0057..0129`) right up until `WASTED!` appeared at `drown_mg_held_0133` (`t=23101`), stopping new projectile spawns once `WASTED!` began (`0135..0150` only show in-flight bullets clearing).
  - **Follow-up / status:** Done. `GTA8.EXE` allows weapon fire while drowning and stops new shots when `WASTED!` begins. `ppc-sim` allows firing in `Doing::Drowning` through `World::trigger`; `drowning_player_can_fire` covers this behavior.

- [x] **Ped counter-punch**
  - Measure what a punched ped's counter-punch (last two steps of AmiGTA1's 13-step counter in `gta_peds.c:1675`) does to the player: damage, knockdown/stun, and animation (`crates/ppc-sim/src/peds.rs`, `docs/PARITY.md`).
  - **Probe script:** `tools/dosprobe/scripts/combat_counterpunch.probe`, `tools/dosprobe/scripts/combat_counterpunch2.probe`, `tools/dosprobe/scripts/combat_counterpunch3.probe`, `tools/dosprobe/scripts/combat_counterpunch3_armor.probe` (`combat_punch` overlay, `--cycles 150000`)
  - **Measured:** In the stationary `combat_punch` arena, the owner manually confirmed that the NPC's counter-punch knocks the player down for about **2 seconds**. Health stays unchanged without armor; with the `suckmyrocket` armor setup, the armor display stays at **3**. DOSBox-X captures and RAM samples also leave health at `100` before and after the interaction.
    - **Behavioral specification:** A global punch cycle counter increments per punch check and wraps past step 12 back to 0 on contact, testing a `6×6` box `8` units ahead. Steps `0..9` knock the target ped down with the punch SFX. Step `10` triggers an unconditional counter-punch: the target ped faces the player (`(player.angle + 512) & 1023`), plays its punch animation, knocks the player down with zero velocity, plays the punch SFX, and resets the counter to `0` immediately — with **zero HP damage, zero armor loss, and zero lives lost**. Steps `11..12` (reachable via whiffed swings advancing the counter past `10`) whiff on normal peds.
  - **Follow-up / status:** Done. `Peds::punch` returns `Punch::{Nobody, Down, Counter}`; the wheel is 11 long (counter on step 10, reset at once). On a counter the ped faces the puncher and `World::knocked = KNOCKED_TICKS (100 ticks, 2 s)` stops him walking, firing, boarding and jumping, drawn as the lying frame (`Anim::SlideUnder`; the ped's punch animation `0xa9` and the fall frame `0xaf` are not modelled). Covered by `the_tenth_punch_that_lands_is_countered_and_puts_the_player_down_two_seconds` and `tools/scripts/counter_punch.txt`; the oracle runs `tools/oracle/ped_counterpunch.pl` (`cargo oracle-test` matches).

- [x] **Type-4 tanker bomb global**
  - Verify behaviour of the tanker's type-4 damage bomb global (`gta_main.c:4272`, `IMPLEMENTATION_PLAN.md`).
  - **Probe script:** `tools/dosprobe/scripts/combat_tanker_unmanned.probe`, `combat_tanker_unmanned2.probe`, `combat_tanker_unmanned3.probe` (`combat_tanker` overlay); `combat_tanker_drive_plain.probe`, `combat_tanker_drive_bomb.probe`, `combat_tanker_drive_bomb2.probe`, `combat_tanker_drive_bulldog.probe` (`combat_tanker_drive` overlay); owner-run interactive `combat_tanker_bomb` overlay (`ppc-tool probe-overlay combat_tanker_bomb`, `--cycles 150000`; `combat_tanker_bomb_board.probe` checks boarding), all `--cycles 150000`.
  - **Measured (owner-observed in DOSBox-X, `combat_tanker_bomb`):**
    - **Unmanned `SETBOMB 4` Bulldog, rocketed:** four blasts first (the body's corners), then one at the centre = **5 blasts** (the bomb's pattern), not the 3 of a normal Bulldog wreck.
    - **Unmanned `SETBOMB 4` Tanker, rocketed:** the same four corner blasts, then one at the centre.
    - **Plain Tanker (no bomb), rocketed:** **5 blasts in a straight line along the tanker** (centre, front, rear, and the two quarter-length ones).
    - **Driven `SETBOMB 4` Tanker B and Bulldog C, driven into the wall:** both go off with the same large bomb blast (corners, then centre), whatever the model.
  - **Behavioral specification:** The type-4 bomb detonates once accumulated car damage exceeds `10` (a minor wall hit adds `+1`), triggering 5 blasts (4 corners + centre) and clearing the bomb. The probe confirms this also fires in an unmanned parked car once rocket damage passes the threshold, so it is not limited to driven cars.
  - **Not tested:** whether a gentle nudge alone passes the threshold (a wall crash did); MG fire on an unmanned bombed car left it intact (`53` hits) and is unchanged.
  - **Follow-up / status:** Done. `ppc-sim` now fires a type-4 bomb above `damage > 10` (`BOMB4_DAMAGE`, was `> 0`) in driven and unmanned cars, and bomb detonations (types 2, 4, 6) blow up as `Weapons::bomb_blasts` (4 corners, then centre; no wreck blasts) instead of the wreck pattern; the plain Tanker keeps its 5-in-a-line wreck.

---

## 2. Entering/Exiting & On-Foot Interactions

- [x] **Car get-in animation** *(known bug — owner reports entering through the wrong side of the door)*
  - Frame-by-frame capture against `GTA8.EXE`: door target point, walk-in path, ped sprite frames (`ENTER_SEQ` and `EXIT_FIRST..+EXIT_FRAMES`), bike mount/dismount, and door-opening delta (`DOOR_TICKS = 40`, `DOOR_OPEN = 20`).
  - **Probe script:** `tools/dosprobe/scripts/getin_door.probe`, `tools/dosprobe/scripts/getin_far.probe`, `tools/dosprobe/scripts/getin_cop.probe`, `tools/dosprobe/scripts/getin_bike.probe`, `tools/dosprobe/scripts/vault_bus.probe` (`getin` and `vault` overlays via `ppc-tool probe-overlay`, `--cycles 150000`)
  - **Measured:**
    - **Root cause (`CarDoor` axis order):** Across all 38 `STYLE001.G24` vehicles, `CarDoor` stores `rpy` first (longitudinal along body, `+` forward) and `rpx` second (lateral, `+` driver's left) — e.g. Bulldog `car[23]` `[(rpx=+25, rpy=-1, obj=9, delta=7)]`, Cop `car[04]` `[(+23, +1), (+26, -8)]`, Coach `car[08]` `[(+27, +50), (-9, 0, 0, 13)]`, and Bikes `car[03]`/`car[29]` `[(+8, +2, 0, 0)]` (not empty doors). `ppc-sim` (`cars::door_point`, `cars::door_pos`, `peds::pull_place`) mistakenly read `d.rpx / 2` as `along`, placing the player `+12.5` PPC-wpx (`+25` GTA1-spx) forward beside the front fender in front of the open door blade instead of in the doorway (and mid-body instead of the front cab on Coach).
    - **Draw order & baked canvases:** `GTA8.EXE` draws the car sprite + open door delta (`6..9`) **over** the entering/exiting ped (and over a player sliding underneath), whereas vaulting (`091..094`) and bike mount/ride/dismount (`080..088`) draw the ped **over** the vehicle. Door-entry (`016..033`) and bike (`080..088`) canvases already bake the lateral offset (`+2..+5` px), so raw entity `can` remains at the doorway (`d.rpy / 2`) rather than dragging toward `(cx, cy)`.
    - **Bulldog enter (`enter_east`, `face = 128` SOUTH at `~23.333 Hz`):** `026` (`g06..g10`, `h = face`, `can = (-2..-4, +22..+24) spx`, door `closed -> d1 -> d2`) -> `027` (`g11..g14`, door-pull frame, **`h = face - 32`**, `can = (-6, +22) spx`, door `d3 -> d4`) -> `025` (`g15..g16`, `h = face - 32`, `d4`) -> `029..033` (`g17..g24`, `2` gf each, `h = face - 32`, closing `d3 -> d2 -> d1`) -> seated (`g25`, `closed`). Door schedule: `d1(2gf) -> d2(2gf) -> d3(2gf) -> d4(6gf) -> d3(2gf) -> d2(2gf) -> d1(2gf) -> closed` (`18 gf ≈ 771 ms`, matching `DOOR_TICKS = 40` at `50 Hz` with `DOOR_OPEN = 20` centered in `d4`). Same `face - 32` turn confirmed on Cop (`enter_cop`, `64 -> 34`); Coach (`bus_enter`) enters the front-east cab at `can = (+48..+49, +24.7) spx`.
    - **Bulldog exit (`exit_near`, `face = 128` SOUTH):** `8` two-frame steps `016..023` (`~600 ms`, door `d1, d2, d3, d4, d4, d4, d3, d2->d1 -> closed`, `can` shifting `(-1,+21) -> (-5,+23) spx`), finishing at `098` Stand facing **`face - 32`** clear of the body (`(-6, +25) spx`).
    - **Bike mount & dismount (`enter_bike` / `exit_bike`, `face = 64` EAST):** Mounts from driver's left (`NORTH`) in `3` frames `081 -> 082 -> 083` (`2` gf each ≈ `257 ms`) -> `084` (`BIKE_SIT`); dismounts on driver's left in `3` frames `086 -> 087 -> 088` facing **`face - 64` (`0` NORTH) immediately** (`can = (+2.9, +9.2..+13.4) spx`) -> `098` Stand at `(+2.9, +14) spx`.
    - **London: right-hand drive comes from the car table.** Every first door record in London's G24 styles (`UK/STYLE001.G24`, `UK/STY001.G24`) has a negative `rpx` (e.g. model 0 `(-25, -3)`, bike `(-8, 2)`), and their door deltas (`6..9`), get-in/out frames (`016..033`) and bike frames (`080..088`) are mirrored to match. `UK/STYLE001.GRY` carries the base car table (`rpx > 0`) with London art. `gta8_uk.exe` (which loads that GRY), run on the `getin` overlay restaged as `GTADATA/UK/MISSUK.INI` + `UK/TEST.CMP` (map `uk\test.cmp`, district sample patched to `2` because London's FXT has no `001area000`), gets in and out of the north-facing model 31 on its **west (driver's left)** flank. So the London build does not hard-wire the right; the side follows the sign of `rpx`, as Carnage3D's `GetDoorPosLocal` (`y = -rpx`) reads it. `gta24_uk.exe` was not measured: its menus drop Enter presses, and the run was cut short.
  - **Follow-up / status:** Done. Fixed `d.rpy / 2` longitudinal and `d.rpx` lateral door geometry in `crates/ppc-sim/src/cars.rs` (`door_point`, `door_pos`) and `crates/ppc-sim/src/peds.rs` (`pull_place`); updated `ENTER_SEQ = [26,26,27,27,25,29..33]`, `door_delta` schedule, `EXIT_FRAMES = 8` (`016..023`) + `exit_door_delta`, and `BIKE_ENTER_FIRST = 81` / `BIKE_EXIT_FIRST = 86` / `BIKE_FRAMES = 3` in `crates/ppc-sim/src/cars.rs`; updated cab-level lateral slide, `face - 32` / `face - 64` headings, and `World::player_under_car()` in `crates/ppc-sim/src/world.rs`; updated vehicle/player painter order in `crates/ppc-app/src/scene.rs` and `crates/ppc-tool/src/run.rs`. Covered by `door_geometry_and_enter_exit_sequences` in `crates/ppc-sim/tests/synthetic.rs`. London: `cars::door_side` now takes the side from the sign of the first door's `rpx` instead of always the left. Everything built on it (door point, enter/exit placement, the `face ± 32` and bike `face ± 64` headings, far-side vaults and detours, the carjack pull-out) mirrors with it, as do the bike knock-off in `World::throw_out` and `PED_OUT_OF_CAR` (`Car::driver_exit_position`). Covered by `a_right_hand_drive_car_is_got_into_and_out_of_on_its_right`.

- [x] **Slide under tall vehicles & vault edge cases**
  - Verify whether pressing `Space` while running at a bus/tall vehicle from outside slides under it, far-side `Enter` on a tall vehicle, `Space` vaulting / `Enter` on a flush-wall car, and blocked-door exit (`Bulldog` SOUTH, `Coach` SOUTH, `Bulldog` NORTH, L-corner `Bulldog`) (`IMPLEMENTATION_PLAN.md` decision log, `docs/PARITY.md`).
  - **Probe script:** `tools/dosprobe/scripts/vault_wall.probe`, `tools/dosprobe/scripts/vault_bus.probe`, `tools/dosprobe/scripts/vault_enter_wall.probe`, `tools/dosprobe/scripts/vault_bus_far.probe`, `tools/dosprobe/scripts/vault_bus_far2.probe`, `tools/dosprobe/scripts/vault_blocked_car.probe`, `tools/dosprobe/scripts/vault_blocked_bus.probe`, `tools/dosprobe/scripts/vault_blocked_north.probe`, `tools/dosprobe/scripts/vault_blocked_corner.probe` (`vault` and `blocked_exit` overlays via `ppc-tool probe-overlay`, `--cycles 150000`)
  - **Measured:**
    - **Slide under tall vehicles (`bus_space_touch`, Coach `vert = 24`):** Pressing `Space` flush outside the Coach's flank dives/slides straight underneath (`SLIDE_UNDER = 41` at `g03..g04`, hidden under roof `g05..g10`, emerging clear on the west flank `g12..g13`, total `~470 ms`). (`slide_bus` on open road also dives forward briefly.)
    - **Far-side `Enter` on tall vehicles (`vault_bus_far2`):** Does NOT vault over `vert = 24` Coach; ped walks north around the nose to the front-east cab door (`doors[0]`) and gets in.
    - **Flush-wall `Space` vault & `Enter` (`vault_wall`, `vault_enter_wall`):** Running east + `Space` onto an east-flush Bulldog climbs onto the roof (`091..094` EAST), stops at the wall edge, turns north in crouched hold `094` (`g21..g29`, `h = 60 -> 30 -> 0`), and steps off north onto clear road (`g30..g35`) without entering `BUILDING`. Pressing `Enter` on the clear flank when the door is blocked against the wall is refused.
    - **Blocked-door exit (`blocked_car`, `blocked_bus`, `blocked_north`, `blocked_corner`):** Contrary to AmiGTA1's opposite-flank exit (`a - door_side * 64`), `GTA8.EXE` keeps the door shut and vaults (`091 -> 092 -> 093 -> 094`) **straight forward along `+car.face`** over the hood/front bumper on **all** vehicles: SOUTH Bulldog exits south in `~500 ms` (`along = +37..+40 spx` ahead of bumper), NORTH Bulldog exits north (`h = 0`) in `7` gf (`~371 ms`), and SOUTH Coach (`vert = 24`) also vaults forward (`h = 128`) gliding along `094` (`g08..g46`, `~1.95 s`, `along = +34.6 -> +65.0 spx`, never aborted early mid-roof). In L-corner (`blocked_corner`), driven impact against `(129,132)` rebounds `~30–40` px north before `Enter` vaults south into the post-rebound gap.
  - **Follow-up / status:** Done. Updated `cars::far_side_around`, `VAULT_HOLD_MAX = 30`, and `SLIDE_MAX_TICKS = 80` in `crates/ppc-sim/src/cars.rs`; added `Traffic::nearest_enterable`, `take_car`, `car_at_except` in `crates/ppc-sim/src/traffic/contact.rs`; updated `World::try_enter` (refuse blocked door; nose/tail detour around `!vaultable`), `World::try_exit` (blocked door vaults forward along `+car.face`), `World::vaulting` (`vault_blocked` turns off flush/L-corner walls rather than entering `BUILDING`), and `World::sliding` (`Slide` carries outside entry + wall bounce-back) in `crates/ppc-sim/src/world.rs`; updated `tools/scripts/vault.txt`. Covered by `a_blocked_door_puts_him_out_over_the_roof`, `far_side_enter_on_bus_walks_around_body`, `jump_at_bus_from_outside_slides_under`, `flush_wall_enter_refused_and_vault_turns_off_roof`, and `blocked_door_exit_forward_on_north_car_bus_and_l_corner` in `crates/ppc-sim/tests/synthetic.rs`.

---

## 3. Vehicles AmiGTA1 Doesn't Drive

- [x] **Tank (`model 0x25`)**
  - Measure handling and turn rate vs `crates/ppc-sim/src/vehicle.rs` (`TANK_MODEL = 0x25` engine cut), independent rotating turret aiming, cannon shells on Fire (projectile speed, explosion, reload cadence, wall/car damage), armour and damage resistance, pushing/crushing cars, and where/how it spawns (`IMPLEMENTATION_PLAN.md`, `docs/PARITY.md`).
  - **Probe script:** `tools/dosprobe/scripts/combat_tank_board.probe`, `combat_tank_keys.probe` (`combat_tank` overlay); `tank_straight.probe`, `tank_fire.probe`, `tank_fire2.probe`, `tank_fire_cheat.probe` (`tank_drive` overlay); `tank_turn.probe` (`tank_turn` overlay); all `--cycles 150000`, overlays from `ppc-tool probe-overlay`. Handling read from the bursts with `tools/dosprobe/analyze_drive.py` (lane-line spacing = scale, lane-line phase = camera x, block-periodic texture masks the tank for its position and heading). Owner-run interactive `combat_tank`.
  - **Placement:** a tank from the map's object list (`StartupObject` kind `37`) or a script `PARKED 37` both board and drive. (An earlier note that a `PARKED` tank was inert was an artifact of the arena's declaration order; see the gotchas above.) The levels place tanks as `PARKED 37` / `PARKED_PIXELS 37`: three plain ones in NYC [2]; with a `CARTRIGGER` that starts a kill frenzy in SANB [102] (tanks 2500, 2530) and MIAMI [202] (tank 3000) and [203].
  - **Handling (`tank_drive` / `tank_turn`, measured; ppc-sim run on an open synthetic street with the style's tank for comparison):**

    | | `GTA8.EXE` | ppc-sim (unchanged) |
    |---|---|---|
    | Top speed | `2.64` blocks/s (`84.3` wpx/s, `3.61` wpx per game frame) | `2.60` blocks/s |
    | Distance from rest after 1.5 / 2.5 / 3.5 / 4.5 s | `1.6` / `3.7` / `6.1` / `8.55` blocks | `1.64` / `3.67` / `5.99` / `8.55` blocks |
    | Coast from top speed, keys released | `3.3` blocks in `3.9` s, still creeping (`0.19` b/s) | `~3.1` blocks |
    | Reverse (Down from a near stop) | top `~1.25` b/s after `~3.5` s | top `~1.30` b/s, reached `~0.5` s sooner |
    | Left/Right at rest | no turn at all (`0.0`° in 8 s) | no turn |
    | Up+Left from rest, 8 s | `~40–48`°/s once moving, `308`° total, circle `~4.4` blocks across | `~42`°/s, `~300`° total, circle `~4.35` blocks across |

    ppc-sim's tank (AmiGTA1's physics with the engine cut) is within a few percent everywhere; no change made.
  - **Camera (bonus for Section 4):** the view zooms out in steps as the tank speeds up: `108` px/block at rest, then `106`, `101`, `96.5`, `94.7`, `89.4`, `84.9` at top speed (`×1.27`). It zooms back to `108` within `~1.7` s of releasing the throttle. At top speed the camera leads the tank by `~0.7` blocks; reversing at `1.25` b/s it zooms only to `106` with no lead. Faster vehicles are still needed for the full curve.
  - **Turret:** rotates independently of the hull: hold `Tab`, then `Left`/`Right` (owner, interactive).
    - **Rate (headless, `tank_turret_rate.probe` on `tank_range`):** `8` angle units a game frame either way, a full turn in `32` frames (`1.37` s; six turns in `8.26` s). It starts and reverses at once, and the hull does not steer while `Tab` is held.
    - **Drawing:** style objects `0x21` (the dome, its art facing south) over `0x22` (the barrel, `26` px long, pointing north), the barrel's base on the pivot and its tip `26` px out: `92` screen px with the barrel pointing east. The tank's two car sprites are its hull, the second upside down.
    - **The screen is not square:** a block is about `110` screen px wide but `91` high (the lane dashes repeat every `182` px down the screen; a `95`-pixel hull shows `129` px tall). A distance read up or down the screen at `108` px/block is `1.2` times short. The shell speeds above were read across the screen (MIAMI's tank faces west) and stand.
  - **Cannon: only during a kill frenzy** (owner's lead, confirmed). Outside a frenzy no key fired anything from a boarded tank (`tank_fire.probe`, `tank_fire2.probe`, `tank_fire_cheat.probe`: `LCtrl`/`RCtrl`/`Space`/`Alt`/`Shift`/`Tab` combinations, weapon keys, keypad; with or without the `suckmyrocket` weapons). In MIAMI [202] staged with `level_overlay.py` (`vc_tank`, `vc_tank_calm` overlays; `vc_tank_fire.probe`, `vc_tank_shell.probe`):
    - **The frenzy:** getting into tank 3000 fires `CARTRIGGER 7100 → proc 600`: `KILL FRENZY!` and `YOU GOT 100 SECONDS TO DO $5,000 OF DAMAGE. GET GOING!`, `FRENZY_CHECK 5000`, `KF_BRIEF_TIMED 100`, `IS_GOAL_DEAD 3000` (losing the tank fails it). Proc 600 also turns eight peds into armed attackers (`CHANGE_PED_TYPE … 22 209`): left alone they shoot the parked tank to a write-off in `~2.5` s (`FRENZY FAILED!`), and the turret swung round towards them without input. `vc_tank_calm` blanks those eight lines (`--donowt 603-610`).
    - **Fire:** `LCtrl` fires a shell along the turret (`Tab` + `Left`/`Right` aims it). The top-left counter shows `99` shells at the start of the frenzy and loses `1` per shell. Held, it fires about once a second (`97→96→95→94→93` at `~1.04`, `1.03`, `~1.15–1.2` s).
      - **Correction (2026-12-04):** that top-left number is the frenzy's clock (`KF_BRIEF_TIMED 100`), not a shell count. In `vc_tank_shell` it read `94` before any shell and `89` after two, 5.6 s later; the clock probes below count it at one a second shown (1067 ms). The "about once a second" cadence above was read off it, so the cannon's rate and whether it has a shell limit are unmeasured: re-measure from the shells themselves before relying on `Cannon`'s 99 shells and 24 frames.
    - **Shell flight (identical on two shells):** first seen `2` game frames after the key, then per game frame `11`, `17`, `22`, `27`, `28–29` screen px at `108` px/block = `3.3`, `5.0`, `6.5`, `8.0`, `8.4` wpx/frame (`~7, 10, 13, 16, 17` half-px): a `+3` half-px/frame speed-up to `~16–17`, like the rocket's.
    - **Blast:** a large explosion like a rocket's; it kills peds, scores (`0 → 1500` on the first held burst) and raises the wanted level. Car/wall damage still to measure (the shells left the screen before bursting in `vc_tank_shell`).
    - **Range (owner, manual, `tank_range`'s first layout):** a shell fired from `18` blocks blew up the target car, flying level under a footbridge slab (MIAMI `(217–222,91)`, its lid one layer above the road) on the way. So the range is at least `18` blocks, and an overhead slab does not stop the shell. A longer test (`68` blocks, on the four-lane road `x=96–99`, made field in a patched map copy so no traffic gets in the way) found more:
      - **Range:** a shell from `65` blocks destroyed the target. In practice it has no range limit, like ppc-sim's rocket.
      - **Score: a far wreck pays nothing.** In `GTA8.EXE`, a car the player wrecks pays only if it is close to him. ppc-sim pays at any distance.
        - **Owner, manual, test plan A5:** each try was a fresh `tank_range`, with the tank stopped level with a marker and one shell fired straight up the lane. The target car was destroyed every time. It paid **100 from 6 blocks** (marker 12), and **nothing from 10, 15, 20 … 65 blocks**. A wreck on screen or a few blocks off paid 100 in `tank_damage`.
        - **Cut-off: between 7 and 8 blocks.** The owner's shots bracket it between 6 and 10 blocks. The `tank_chain` total, decoded with the streak measured below, narrows it: a wreck 7 blocks away pays, one 8 away does not. Measured only straight ahead, from the tank's centre to the wreck's, with the tank standing still. ppc-sim's view half-height at rest happens to be 7 blocks (`SimView::GAME`); the two have not been compared.
        - **Taken as settled (owner, 2026-11-27):** the cut-off is a square that applies across the screen as well as up it, and a rocket's wreck follows it too. ppc-sim already does both. Still unknown: whether it counts from the player or from the camera, which leads a moving player.
        - **The rule is probably the wreck's distance, not the shell's flight time.** If the shell stopped counting as the player's after flying for a while, it would explain the same misses.
        - **Headless chain check** (`tank_chain`, `tank_chain_check.probe`): 11 cars nose to tail, 4 to 14 blocks ahead, set off by one shell at the nearest. The score reached **1500** and no more. With the doubling streak measured below, 1500 = 100+200+400+800 is exactly the first **4** cars, at 4 to 7 blocks. The car at 8 blocks would have paid 1600 and did not. The chain ran on (its later cars blew up), so the wreck's distance decides it, not the shell's flight.
        - **Ported:** a wreck pays only within 7 blocks of the player on both axes (`PAY_REACH_PX = 256`, a square, from the player's centre).
      - **Chain timing and the streak, frame by frame** (headless, `tank_chain_view`, `tank_chain_frames.probe`):
        - **Layout:** a row of 6 cars side by side, 1 block apart, across the screen 1.6 blocks ahead of the tank, captured every 21 ms (73 distinct game frames). The shell hits the middle-left car, and the score popups show each car's pay as it blows up.
        - **The hit car:** the shell bursts on it at game frame 3 after the key, and it blows up at **frame 4, one frame later**, paying 100. A car the pistol wrecks also blew up one frame after the lethal shot (`combat_expl_score1c`, above).
        - **Cars a blast writes off** blow up **10 game frames (≈430 ms) after** the car whose blast caught them. Both neighbours went at frame 14. The next pair went at frames 24 (east) and 25 (west); the one-frame split is not explained. The next went at frame 34.
        - **The streak doubles:** popups read **100, 200, 400, 800, 1600, 3200**, in the order the cars blew up, two in the same frame included. The final score was 6300. Each step (10 frames) is inside the 13-frame streak window, so the streak runs the length of the chain.
        - **Ported:** a car written off where it stands blows up on the next game frame (`cars::HIT_FUSE`), a car a blast writes off 10 frames later (`cars::BLAST_FUSE`). Fuses burn first, then the cars blow up, so the step does not depend on the fleet's order. Each wreck pays `Score::wreck`: 100, doubling along a streak whose window is now 13 game frames (`score::STREAK_FRAMES`). The oracle took `weapons_chain.pl` and `score_streak.pl` until the weapons and the score were retired from it (2026-11-27). Known gap: ppc-sim's square 32 px reach catches the hit car's side neighbours in the shell's own burst (frame 3), so they go at frame 13, not 14. The 24/25 split is not modelled.
    - **What it bursts on (owner, manual, `tank_burst`):** like the rocket in every case.
      - **Car:** the shell bursts on contact. The car's own wreck explosion follows, and that one shell writes it off.
      - **Burnt-out wreck:** the shell bursts on it, and so does a rocket.
      - **Building wall:** the shell bursts on it and leaves **one** small fire on that side of the wall. Remeasured, it burns about **22 s**. A **rocket** does the same (B5): one fire, 22 s. AmiGTA1, and ppc-sim until now, lit **three** fires for 250 ticks (**5 s** at 50 Hz). **Ported:** `WALL_FIRE_TICKS = 1100`, one fire a step back along the line. The oracle took `tools/oracle/weapons_wallfire.pl` until the weapons were retired from it (2026-11-27); `synthetic.rs` checks the fire now. The script explosion's two fires keep AmiGTA1's 250 ticks, unmeasured.
      - **Person:** the shell bursts on them and kills them at once, and the corpse does not burn. This matches ppc-sim: a direct hit is inside `BLAST_KILL_PX`, which kills, rather than the outer `BLAST_BURN_PX` ring, which sets alight.
    - **Railings and water (owner, manual, `tank_fence`, on MIAMI's bridge deck at `(222,122)`):**
      - **East edge, `x=224`:** the shell bursts and leaves the 22 s fire. At deck height that block is **Building**-typed with flat sides, so it counts as a wall. ppc-sim's rocket bursts on block `(224,122,3)` as well.
      - **West railing, `x=216`:** a pavement block with flat faces of side tile `102`. The shell flies over it with no bang and on over the land and water beyond. Tile `102` is on MIAMI's shot-through list (`WallTiles::gta`, `SHOT3`, from AmiGTA1), so ppc-sim agrees. This confirms that entry in `GTA8.EXE`, as the footbridge earlier confirmed tile `101`.
      - **Water:** not measured; neither shot met water at its own height. **Taken by the owner's call (2026-11-27):** a shell, like a bullet or a rocket, does not burst on water. It bursts only when it hits something. **Ported (2026-11-27):** AmiGTA1, and ppc-sim until now, stopped all three at water on their own layer, as at a wall. That only happens off a beach, where the water is level with the shooter. Now they fly on over it (the oracle took `tools/oracle/weapons_water.pl` until the weapons were retired from it, 2026-11-27). Synthetic test: the water check in `weapon_fire_rates_projectile_speed_and_splat_lifetime_match_original`.
    - **Damage (owner, manual, `tank_damage`):** like the rocket in ppc-sim, apart from the score.
      - **One shell writes off anything:** a Coach, a car (Itali GTB) and a Tanker each took **1** shell.
      - **Tanker:** the shell bursts at the point of contact, then the Tanker goes up in its usual 5 blasts in a line.
      - **Blast reach:** the target's neighbour 1 block away blew up shortly after it, and the one 2 blocks away slightly after that: a chain. Cars one blast writes off go up together, in ppc-sim too (`cars::BLAST_FUSE`). One after the other means each wreck's blast reached only the next car, 1 block away, as ppc-sim's `BLAST_CAR_PX = 32` does. A 2-block reach would have caught both neighbours at once. The reading `GTA8.EXE`'s code suggested (2) is not borne out.
        - **Settled headless (`tank_blast_reach`, `tank_blast_reach_15`, test plan D7):** a lone car 2 blocks from the target, and another 1.5 blocks off, stood untouched 12.5 s after the target blew up. A control 1 block on its other side blew up about half a second after it. So the reach is between 1 and 1.5 blocks, which fits ppc-sim's `BLAST_CAR_PX = 32` (1 block).
      - **Score:** **100** for each vehicle, whether car, Coach or Tanker. **Ported:** the rocket's or shell's direct hit no longer pays the 100 AmiGTA1 adds, so a kill pays the wreck's 100.
      - **Deferred (owner, 2026-11-27):** whether a shell at another tank crashes `GTA8.EXE` with "ADDING TWICE", as a rocket did.
  - **Armour:** a rocket at the tank makes it disappear, then `GTA8.EXE` stops with `Error 126.94 ADDING TWICE inform Ian 99` (an original-game crash; not to be reproduced). **Ported (2026-11-27), agreed with the owner:** a rocket or shell writes off a tank as it does any car (it already did). The player in his tank takes no harm from blasts (`World::harm`), since the cars it crushes blow up against it and he drives on. That a rocket's blast spares him too is ours: nobody has fired one at a tank with him in it.
  - **Crush:** the tank drives straight through cars, the Bus and peds: cars and the Bus blow up on touch, peds are run over. Nothing stops or pushes it (owner, interactive; in `combat_tank_keys` the tank drove into a parked Bulldog and wrote it off, score `100`). **Ported (2026-11-27):** `Traffic::crush` takes the place of the stop at the contact and the ram for the tank. Each fleet car it touches is written off on the spot, his doing, so it blows up on the next game frame and pays as his wreck. The tank drives on through it and its wreck, undented. A car the script keeps from harm is driven through untouched (ours). People: the car's rule already runs them over, because the tank is past the 5 units a car needs to kill within a few ticks of pulling away. `tools/scripts/tank_crush.txt` (NYC's tank, two cars) and three synthetic tests.
  - **Glitch:** running over a ped can leave the turret drawn detached from the hull (original-game visual bug; not to be reproduced).
  - **Manual test plan:** `docs/M6B_TANK_TEST_PLAN.md` (overlays from `tools/dosprobe/tank_scenarios.sh`) for the shell's range, what makes it burst, damage to cars and walls, and the turret aiming itself.
  - **Follow-up / status:** Ported (2026-11-27).
    - **Done:** handling (matches ppc-sim); the cannon's trigger (kill frenzy only), fire cadence and shell flight; what the shell bursts on, railings and damage (`docs/M6B_TANK_TEST_PLAN.md` B–D: like the rocket); the one 22 s wall fire, ported to the rocket too.
    - **Turret (owner, 2026-11-27):** it does not aim itself; it turns only on Tab+Left/Right.
    - **Ported (2026-11-27):** the frenzy-gated cannon (`weapons::Cannon`: 99 shells, one every 24 game frames; `Kind::Shell`, from the muzzle 26 px out, 7 then +3 a frame to 17), the turret (`Driven::turret`, 8 a frame, drawn in the app and `ppc-tool run`), the chain timing, the far-wreck rule and the doubling streak. The script's frenzy is M7; `World::start_frenzy` and the test scripts' `frenzy` order load the cannon meanwhile, as does the frenzy crate. Synthetic tests: `the_tank_fires_only_in_a_frenzy_a_shell_every_24_frames`, `a_shell_leaves_the_muzzle_and_speeds_up_by_three_to_seventeen`, `tab_with_left_or_right_turns_the_turret_eight_a_frame_and_not_the_hull`, `a_shot_car_blows_up_a_frame_later_and_one_in_its_blast_ten_frames_after`, `a_wreck_pays_only_within_seven_blocks_of_the_player`.
    - **Measured (owner, 2026-11-27, under DOSBox-X):** the turret turns with the hull as it steers (ppc-sim holds it relative to the hull); `Tab` in a tank sounds no horn; the shell is drawn with the rocket's sprite.
    - **Assumed, not measured:** no car pulls over for a tank's `Tab` (it follows from there being no horn); the frenzy crate loads the cannon too.
    - **Settled (2026-11-27):**
      - **The blast reach**, headless (D7: 1 to 1.5 blocks, as ppc-sim).
      - **By the owner's call:** the far-wreck rule is a square, applies sideways, and covers a rocket's wreck. No projectile bursts on water, only on what it hits (ported).
    - **Ported (2026-11-27):** the crush and the armour (above).
    - **Open, not blocking:**
      - whether the far-wreck rule counts from the player or the camera
      - a shell at a tank (deferred).

- [ ] **Boats** *(deferred to M7, 2026-11-27)*
  - Measure water-only handling (nav ground type `5`), getting on and off (no door records in style car table), shoreline/beaching behaviour, and mission boats (`IMPLEMENTATION_PLAN.md`, `docs/PARITY.md`).
  - **Probe script:** — (step 1, finding where boats exist, needed none: `ppc-tool map GTADATA/<MAP>.CMP --objects [--kind N]` tallies a map's startup objects by kind, and a search of `GTADATA/MISSION.INI`)
  - **Measured (where boats exist):**
    - **The boat is style car `10`, model `13`, class boat** in all three styles: no doors, mass `0x640000`, thrust `0x141999`, max `5`; sprite `49`, `32x62` (styles 1, 2) or `34x54` (style 3). Scripts and maps name a vehicle by the table's *model* column (the tank is model `37`, car `28`), so the boat is `13`.
    - **No map places one.** `NYC.CMP`, `SANB.CMP` and `MIAMI.CMP` have no startup object of kind `13` (nor does any other kind stand for it), and no declaration is `PARKED 13`/`CAR 13`.
    - **Exactly three boats in the whole game, all `FUTURECAR 13` at `z=5` (water level), all mission set-pieces:**
      - **NYC [2], id `200` at `(151,37,5)`** (script `4225..4330`): `CAR_ON 200` and `DUMMYON 200` appear with a `THROW`, then `KILL_CAR 200` at the end.
      - **NYC [2], id `242` at `(203,77,5)`** (script `31160..31218`): `CAR_ON 242`, `THROW 240`, `DUMMYON 242`, then `KILL_CAR 242`.
      - **SANB [102], id `3720` at `(123,253,5)`, angle `768`** (script `17460..17500`): `PARKED_ON 3720`, `ARROWCAR`, `DUMMYON 3720`, `SENDTO 3720 -> 3730` (a point at `(64,253,4)`), then `DESTROY 3720`.
    - **MIAMI has none.** Every boat is a `DUMMY` car: the script drives it (`SENDTO`) and ends it (`KILL_CAR`/`DESTROY`), so the game seems never to let the player drive one.
  - **Measured (owner, manual, `boat_board`: NYC [2] with boat 200 as `PARKED 13` and a second parked boat):**
    - **Parked boats appear** on the water as ordinary parked boats.
    - **Boarding cannot be done.** Enter from the quay did nothing. With the quay lowered to water height (`cmp_patch.py --lower 150,32`, `boat_board` overlay) Enter does try to board, but the player drowns first. The player never stands level with a boat in the original, so boarding does not arise: boats are scripted props only.
    - **A boat is destroyed like a car:** bullets hit and destroy it (about a standard car's health), and a rocket destroys it in one hit. A wreck is **three blasts in a line**. ppc-sim's `Weapons::wreck_car` already does this (boats are in its heavy class: centre and both ends).
    - **No flat land stands at water height** in `NYC.CMP` (a scan of every column for a non-water top block at the water's layer, next to water, finds only three sloped railway blocks at `(43,170..172)`). `SANB.CMP` and `MIAMI.CMP` have beaches, but all slope down into the water.
  - **Still to measure:** what a `DUMMY` boat does (speed and path of `SENDTO`; what `KILL_CAR`/`DESTROY` look like on water); Plan: stage NYC [2] (`level_overlay.py --section 2`) and the SANB [102] mission, or a `combat_water` basin with a `FUTURECAR 13` and a `PARKED_ON`.
  - **Follow-up / status:** Deferred to M7 (owner, 2026-11-27): the only boats are three mission props, so what is left, a `DUMMY` boat's `SENDTO` run and its `KILL_CAR`/`DESTROY` look, needs the mission VM. To resume: stage SANB [102] with `level_overlay.py --section 102` and a start trigger running `PARKED_ON 3720`, `DUMMYON 3720`, `SENDTO 3720 -1 0 3730 0`, `DESTROY 3720` (script `17460..17500`). Done so far: the boat is only a scripted mission prop, so the port is a script-driven vehicle on water that can be shot, not a player-handled one. Boarding and handling are not needed.

- [ ] **RC car (`model 47`) & Helicopter (`model 88`)**
  - Verify whether either can be driven by the player and how; record scripted escape helicopter takeoff/flight behaviour for M7 (`IMPLEMENTATION_PLAN.md`, `docs/PARITY.md`).
  - **Probe script:** — (static survey of the owner's data and AmiGTA1's notes; no DOSBox run yet)
  - **Measured (2026-11-27, from the data):**
    - **No map and no script places either vehicle.** No `NYC`/`SANB`/`MIAMI` object list holds a car of model 47 or 88, and no `FUTURECAR`, `PARKED` or `CAR_ON` in `MISSION.INI` names them (the declared kinds run 0–87, none 47 or 88).
    - **RC car = the "model car", a mission mechanic.** `START_MODEL` (24 of them: sections 2, 102, 103, 202, 203) waits until the player is driving, then swaps them into a bomb car (model 47, text `car47` "Model Car"). `DO_MODEL` supervises the session: it ends when the player gets out or the last model car is spent, a spent one is replaced after 100 ticks, and the target's wreck ends it about 100 ticks later. No score on any path. Pressing fire sets the car off. The player never meets it outside those missions. The bomb shop refuses it (`no_modelcar_respray`).
    - **Helicopter = scripted only.** The only trace in the data is `CHOPPER_ENDPOINT` (a section-wide destination: `20010 … (4800,128,0)` in [202] and `(5632,16256,0)` in [203], both MIAMI). Nothing declares a model 88 car, so how it is spawned and flown is internal to `GTA8.EXE`. Traffic filters it out (`gta_traffic.c:1186`).
  - **Survey (2026-12-11, from the data; no DOSBox run):** `CHOPPER_ENDPOINT` is declared twice, in MIAMI [202] and [203], and nowhere else: not in NYC, SANB, nor London 1969's `MISSUK.INI` or London 1961's `missuke.ini`. No script in any of them calls `START_CHOPPER`, places a model 88 car or mentions a helicopter, and the language files hold no chopper text. The command's name is in every edition's command table, so the engine can start one, but nothing does. ppc-sim keeps the declaration and nothing acts on it (as `TARGET_SCORE`). Its two points are whole blocks, (75,2) and (88,254).
  - **Not measured:** how the engine would fly a helicopter to the point, since no script can start one. A probe would need an added `START_CHOPPER` command, whose arguments are unknown. It is not needed for any shipped script.
  - The model car is measured below (2026-12-05).
  - **Follow-up / status:** Neither can be driven by the player outside a mission, so the port's work is the mission VM's (M7): `START_MODEL`/`DO_MODEL` and a script-flown helicopter. AmiGTA1 already implements the model-car session (`gta_main.c:4805`), which is the starting point. Deferred to M7 (owner, 2026-11-27), with the boats. A probe through NYC [2] (`level_overlay.py --section 2 --player 45,64,4 --cmd "0=0 KICKSTART 17010 0 -1 0 0"`, skipping the phone call) did get the player into the RC car and drivable, but the level exited as soon as the first mission text line cleared, and blanking the mission's `RESET`/`MISSION_END` commands (`--donowt`) did not stop it. Own commands with labels above the section's range page-faulted. To resume: run the mission from its start in the mission VM, where `START_MODEL`/`DO_MODEL` end properly, then measure speed, turning, the fire blast and the camera. The helicopter's flight needs MIAMI [202].
  - **Probe — model car (2026-12-05):** staged on the `camera_runway` map, not through [2]. `tools/dosprobe/model_car_scenarios.py` writes the script: a parked van (model 46, as [202]'s and [203]'s RC frenzies) at (34,128) facing east, the player at its north flank, and a trigger that enables nine `DAMAGE_TRIG`s tiling the runway (centres x 40–80, y 128, radius 2), watches the van and two Bulldogs 3 blocks north and south of it with `IS_GOAL_DEAD`, then runs `START_MODEL 5 … -1 N` (`5` a `DUMMY` on the van's block) and `DO_MODEL 113 -1 120 -1 0`. Every outcome pays its own amount (in the script's docstring). Runs, all `--cycles 150000 --fast`, nobody touching a key but the ones listed:
    - `model_car.probe` (`--cars 3`, overlay `model_car_runway`): car 1 full throttle east 2.5 s, brake, fire; car 2 a full-lock left circle, fire; car 3 fire at once.
    - `model_car_last.probe` (`--cars 1`, `model_car_one`): full throttle 6 s, brake, fire.
    - `model_car_cancel.probe` (`--cars 2`, `model_car_two`): drive 1 s, brake, Enter.
    The camera block at `0x3bd4a8` was dumped every 43–100 ms, and the score read from whole-RAM dumps with `gta8.py peds`. In these dumps the tracked car's 24.8 x and y are world pixels, 64 to a block (the van at block 34 reads 2,213 px), not half-pixels.
  - **Measured — model car (2026-12-05):**
    - **The session starts once he is driving the van** (score 100 by 21.6 s). **The model car is made exactly where his car is, with its heading**: the tracked position stays at the van's (34.58, 128.42), and the model car drives off from there. It is flat (29×30×1) and hidden under the van. AmiGTA1 puts it a car's width to the right. `START_MODEL`'s `DUMMY` is on the van's block in every stock use, so it cannot be told apart here.
    - **Handling:** from rest under full throttle, about 6 blocks/s after 0.9 s, 11 after 1.7 s, 13.3 after 2.6 s, and a top speed of **≈15.4 blocks/s** (0.66 blocks, 42 world px per game frame) from about 5 s. Braking from top speed stops it in about 1.1 s (≈14 blocks/s²) and Down held on reverses it to ≈3.3 blocks/s. Full-lock Left with full throttle from rest drives a circle about 4.2 blocks across, all the way round in ≈2.7 s. The camera zooms with speed as for other cars (lens 78 → 238, plane 284 → 204, 52.8 px/block on screen at full zoom) and leads well ahead of it.
    - **Fire sets it off as an ordinary car wreck.** The blast is the player's: wrecking the van paid the usual 100 for a car. The model car's own wreck pays nothing. **A `DAMAGE_TRIG` fires on the model car**: car 1 stopped at x 62.2 and blew up inside trigger 5 (x 58–62), paying 5,000. The trigger latches onto the model car as the player's car.
    - **The van is not protected.** Car 2 blew up 1.3 blocks from it and left it whole (ordinary reach is 1–1.5 blocks). Car 3, set off where it was made (on top of the van), wrecked the van and killed the player in it ("WASTED!", the death camera, and the level ended). The Bulldogs 3 blocks off were never touched.
    - **After a blast the camera stays on the wreck for ≈101 game frames** (4.35–4.45 s in all three blasts that left him alive). Then it goes back to him in the van, and when cars are left the next model car is made under the van at the same time. AmiGTA1 returns him at once and waits the 100 ticks with the camera on the van.
    - **The last car spent:** `DO_MODEL` takes p3, and `RETURN_CONTROL 113 122 123` takes p2 (110,100 = 100 + 10,000 + 100,000). He sits in the van.
    - **Enter in the model car ends the session at once** even with a car left (`DO_MODEL` p3, then `RETURN_CONTROL` p2: 110,100). He is **out of the van on foot**, at its north (driver's) door, within 0.1 s. The model car stays where it stopped (off screen, not checked). AmiGTA1 puts him back *in* his car.
    - **Not measured:** whether kills by the blast count toward a kill frenzy (the +100 for the van says it is the player's), and what happens to the abandoned model car later.

- [x] **Respray refusals**
  - Verify exact trigger conditions and behaviour for emergency vehicles (`no_emerg_respray`), RC car (`no_modelcar_respray`), tank (`no_tank_respray`), and insufficient cash (`no_respray`) (`docs/PARITY.md`).
  - **Probe script:** `tools/dosprobe/scripts/shop_drive.probe` with `tools/dosprobe/shop_scenarios.py`. Build the base with `cargo run -p ppc-tool -- probe-overlay arena --out tools/dosprobe/build/overlays/arena`. For example, stage `python3 tools/dosprobe/shop_scenarios.py SPRAY /tmp/wanted-spray --wanted --score 10000`, then run `python3 tools/dosprobe/run.py --overlay /tmp/wanted-spray --script tools/dosprobe/scripts/shop_drive.probe --out tools/dosprobe/out/wanted_spray --cycles 150000 --fast`. Use `BOMBSHOP`, `--model 5`, `--model 37`, `--model 42` and `--rc` to repeat the vehicle cases. The RC case uses `START_MODEL` after boarding. The wanted case uses `BANK_ROBBERY` to set four cop heads.
  - **Measured — bomb shop:** Ambulance (5) and fire engine (42) show `no_emerg_respray`, model car (47) shows `no_modelcar_respray`, and tank (37) shows `no_tank_respray`. Funded controls kept their full balance. A police car (4) can buy a bomb. A Bulldog at 4,999 points gets `no_respray`; at 5,000 it gets a bomb and the balance goes to zero. With `BOMBSHOP_COST 1000`, the corresponding boundary is 999/1,000. Moving the shop a block north suppressed the prompt. Changing its declaration from z=4 to z=3 still triggered it on the same road.
  - **Measured — spray shop:** A clean Bulldog drove through with score and colour unchanged. With four cop heads it got `no_respray` at 8,079 points and kept its wanted level. At 8,080 it got `clean_done`, kept its colour, lost all four cop heads and finished with zero. The 10,000-point control finished with 1,920. A wanted tank and remote model car also got the plate change for 8,080. Wanted police car (4), ambulance and fire engine passed silently with their cash and wanted level intact. Parking model 1 through the script with `--model 1 --color 3` exercised the paint branch at zero wanted level. The shop refused at 499 and charged 500 from a 1,000-point balance.
  - **Behavioral specification:** Spray shops skip emergency/police models (4, 5, 15, 16, 32, 42). Their paint branch requires a car linked to a script declaration and a supported, different colour (and can emit `no_modelcar_respray`); otherwise the shop only offers the plate change when wanted. There is no tank-specific spray refusal. A clean, undamaged paint job costs 500; other prices are `(damage × 10 × style value[0] + police fee) × (100 + multiplier) / 100` with integer truncation, where the police fee is 0 at level 0 and 1,000/2,000/4,000/8,000 for levels 1–4. The bomb shop allows models 4 and 32, refuses 5/15/16/42, 37 and 47 before checking cash, and skips cars already carrying a bomb.
  - **Follow-up / status:** Implemented both shops' eligibility, charges and refusal keys in `World::shops_tick`. Refusals preserve money, damage, colour and wanted level. The sim logs the FXT keys once per visit. In-game delivery through the original pager and script-created RC sessions are M7.

---

## 4. Traffic, Pull-Over, Camera & Controls

- [x] **Horn / siren pull-over (`Traffic::pull_over`)**
  - Measure lateral look width (provisional half-block in `crates/ppc-sim/src/traffic/mod.rs`), forward reach (`5` blocks?), pull-over speed (provisional `2` speed units), kerb offset (offsets `7` and `0x37` of `0x40`), whether the car stops completely and for how long (provisional `3` s), and whether an active (un-held) siren also triggers pull-over (`IMPLEMENTATION_PLAN.md`, `docs/PARITY.md`, `docs/REFERENCE_MAP.md`).
  - **Probe script:** `tools/dosprobe/scripts/traffic_pull_over.probe`; no-siren control: `traffic_pull_over_control.probe`. Both use `tools/dosprobe/overlays/traffic/GTADATA/MISSION.INI`.
  - **Measured:** The treatment/control scripts run the same timed approach with and without Tab, but captures do not confirm that the player is seated in the cop car; no pull-over response can be attributed.
  - **Measured by the owner (2026-11-27, interactive, `overlays/traffic`):**
    - **P1:** in the police car with Tab held, the car ahead moves only very slightly within its lane and **does not stop**. Taxis seem to speed up, if anything.
    - **P2:** it works from about **2 blocks** behind at most.
    - **P3:** a car in the next lane, a little ahead, reacts too.
    - **P4:** no stopping was seen, so no stop time.
    - **P5:** the siren switched on alone does nothing; cars react only while Tab is held.
    - **P6:** the horn in an ordinary car does it too.
  - **Behavioral specification (from DOSBox-X probes P1–P6 and RAM/frame observations; [AmiGTA1](https://github.com/angree/AmiGTA1) `native/gta_main.c` records `special_key` but does not implement pull-over):**
    - **The look:** While the special key (horn or siren) is held in a car, it checks ahead along the car's heading (observed reach ~2 blocks ahead, covering the player's lane and the adjacent lane) for the first ordinary traffic car.
    - **The pull-over:** Only ordinary traffic cars react. The target car's lane offset shifts from block centre toward the kerb on its right (12 px in Payphone City's 32 px/block scale), or toward its left if the adjacent block on the right is road.
    - **Driving pulled over:** The car cuts throttle, holds its current speed, and **never stops**.
    - **The end:** The car later returns to the centre of its lane (in Payphone City: at its next turn, lane change, or crossing, or 3 s after the look last found it).
  - **Follow-up / status:** **Ported (2026-11-27).** `Traffic::pull_over`:
    - the nearest car up to 2 blocks ahead of his nose, 48 px either side (his lane and the next);
    - in ordinary traffic, it moves 12 px to the kerb on its right, or its left where the right is road;
    - it drives on at the speed it had, no faster, and only what is in its way stops it.
    - Ours: it goes back to its lane at its next turn, lane change or crossing, or 3 s after the look last found it. The original waits for a building at its side.
    - Data test `the_car_ahead_pulls_over_for_the_horn`.
    - Not explained: the taxis seeming to speed up (P1).

- [x] **Unlisted hotkeys (police toggle & three zoom levels)**
  - Identify the DOS key bindings for the police toggle and the three zoom levels present in the FXT strings but missing from the 1997 README (`IMPLEMENTATION_PLAN.md` M6b & decision log).
  - **Probe script:** `tools/dosprobe/scripts/traffic_controls.probe` on the traffic overlay (initial sweep only).
  - **Measured (not pursued):** The initial sweep checked F1–F12, keypad/main-row zoom candidates, and `p`/`1`–`3`/`l` (F6 pauses; no tested key confirmed the police toggle or zoom bindings). Per owner decision, discovering/emulating these unlisted FXT hotkeys is intentionally not pursued (`IMPLEMENTATION_PLAN.md` decision log).
  - **Follow-up / status:** Done (dropped). Keep the 1997 README key layout and PPC's existing zoom/debug bindings (`docs/PARITY.md`).

- [x] **Camera speed-zoom & lead-ahead**
  - **Probe script:** `tools/dosprobe/scripts/camera_runway.probe` boards an east-facing police car, accelerates for 8 s, coasts for 3 s, then brakes and reverses. The lane stripes give ground scale, and the car's horizontal displacement gives lead. To reproduce:
    ```sh
    cargo run -p ppc-tool -- probe-overlay camera_runway --out /tmp/camera-overlay
    python3 tools/dosprobe/run.py --overlay /tmp/camera-overlay --script tools/dosprobe/scripts/camera_runway.probe --cycles 150000 --fast --run-name camera_runway --out /tmp/camera-run
    python3 tools/dosprobe/analyze_camera.py /tmp/camera-run
    ```
  - **Measured:** Ground spacing goes from **108.0 to 52.68 screen px/block** (roughly **2.05×** the resting footprint). The first zoom change is visible about 0.23 s after throttle, and full zoom at about 1.34 s. Full zoom holds for about 1.20 s after releasing throttle as the car coasts through the highest speed band. The exact camera offset reaches **257 half-pixels** (**4.02 blocks**) about 1.54 s after throttle. Its initial rise is 0, 2, 4, 6 and then 8 half-pixels per frame. In reverse, the original still leads toward the bonnet while the car moves west. On foot the striped ground stays at the resting scale.
  - **Zoom settings:** Sampled both settings and car position every DOS frame during acceleration, coast and straight reverse. The settings matched `lens = clamp(48 + 12 × floor(abs(speed)), 80, 240)` and `plane = 324 − lens/2` as targets, with speed in **half-pixels per 23.333 Hz frame**. Each setting moves using the previous frame's ramp speed, capped at 8 units per frame. When decreasing it uses the full ramp speed, and when increasing it uses half rounded up. The ramp gains one unit per frame and resets on reaching the target. The ground footprint ratio fits `(256 + lens) × 284 / (336 × plane)`. On this DOSBox-X/macOS run, the representative dumps start at guest physical `0x3bd4a8`: `u16` lens at +0, `i32` 16.16 camera x and y at +2/+6, `u16` plane at +12, and the tracked car's `i32` 24.8 x and y at +36/+40. Positions are in half-pixels and fields are little-endian. The physical addresses are build-specific.
  - **Follow-up / status:** Implemented the zoom settings and ramp in `SimCamera`, and fitted the lead from speed and hull direction using the measured cap and initial ramp. The lead transient through turns and changes of direction is an approximation. The renderer applies the measured footprint change at its existing field of view, and the traffic view uses the same lead and zoom. The three-city pop-in check passed at full zoom.

- [x] **Traffic light cycle**
  - **Probe script:** `tools/dosprobe/scripts/traffic_lights.probe` parks the camera at NYC block (161,83) with both signal axes visible. It captures 1,960 VGA frames (about 1.5 GB). The analyzer reads the two lenses and bounds each transition between their last old and first new readings.
    ```sh
    python3 tools/dosprobe/run.py --overlay tools/dosprobe/overlays/traffic_lights --script tools/dosprobe/scripts/traffic_lights.probe --cycles 150000 --fast --run-name light_cycle --out /tmp/light-cycle
    python3 tools/dosprobe/analyze_lights.py /tmp/light-cycle
    ```
  - **Measured:** Each approach shows green for **96 game frames** (4.11 s), amber for **40** (1.71 s), red for **176** (7.54 s), and amber again for **40** (1.71 s). The full cycle is **352 frames** (15.09 s) at 23.333 Hz. As one axis changes from amber to red, the other changes from red to amber in the same capture. One axis stays red through every phase.
  - **Phase:** The level starts with north–south green. Repeating the probe with the player's x coordinate changed to 61 showed the same phase and transition times within one game frame, even though AmiGTA1's neighbourhood offset puts the two crossings in opposite phases.
  - **Follow-up / status:** The game and the AmiGTA1 comparison harnesses use one DOS cycle for all crossings. Lamps, drivers and pedestrians read the same signal.
  - **Visibility check:** The new timing exposed a case in MIAMI where roadblock officers could reuse pedestrian slots that were still visible. Slot reuse now requires the old occupant to be out of view.
  - **Traffic stress check:** The DOS timings revealed brief vehicle overlaps in two of the twelve fixed-camera runs. Fleet collision correction now separates cars along the shallowest overlap and uses the closing axis for the impact impulse. The gate checks car serials for disappearances, so a position jump at the start of a turn does not count as a despawn.

---

## 5. Pedestrians, Special Groups, Gangs & Later-Milestone Verifies

- [ ] **Special ped groups & bonuses (Hare Krishnas / Elvises)**
  - Verify which cities/levels spawn Hare Krishna lines and Elvis impersonators, spawn frequency/rules, walking formation, and exact bonus triggers/points (`GOURANGA!`, Elvis, cop kills) (`IMPLEMENTATION_PLAN.md`, `docs/PARITY.md`).
  - **Probe scripts:** `tools/dosprobe/scripts/special_groups.probe` and `special_groups_walk.probe` (Director's Cut); `special_groups_london.probe` (London). The walking run records one frame per second for 100 seconds. `krishna_walk.probe` walks the same way and dumps guest RAM every 10 s for `tools/dosprobe/gta8.py krishna`.
  - **Measured:** The walking run on the original NYC map shows a seven-person orange-robed line, visually matching the Hare Krishna group, in frames `0054`–`0067` (`73,112`–`86,110` DOSBox-X PIC ticks; about 13 seconds). The clearest frame (`0065`) shows seven members in a single-file sidewalk formation. The earlier stationary NYC and London captures did not identify special groups.
  - **Behavioral specification (from `ENGLISH.FXT`, [Carnage3D](https://github.com/codenamecpp/carnage3d)'s remap list, [AmiGTA1](https://github.com/angree/AmiGTA1) `native/gta_score.c`, and DOSBox-X frame/RAM probes):**
    - **Only Hare Krishnas.** There are no Elvises: `ENGLISH.FXT` has `8787` `GOURANGA!` and no Elvis text, and Carnage3D's remap list has no Elvis remap.
    - **The score event:**
      - The reason picks the base, as in AmiGTA1 (`native/gta_score.c`): 2 → 3, 3/7/8 → 10, 4 → 7, 5/6 → 2, else 1.
      - Repeating the same type extends the streak and restarts the 13-frame streak timer (counting down once per 23.333 Hz game frame and clearing the streak the frame after it reaches 0).
      - **Type 1 (a plain passer-by) pays count × base. Every other type pays base doubled (count − 1) times, even with a base of 1.** (AmiGTA1 treated a base of 1 as the bare count.)
      - Each award is × 100 × the multiplier. Only type 7 has a bonus: when its streak count reaches **7**, the game shows `8787` (`GOURANGA!`) and adds **12,300** × the multiplier.
    - **Which peds are type 7:** Ordinary peds score by their AI type (observed in `krishna_walk.probe` RAM dumps):
      - Types **21, 22 and 42 → type 7** (Krishna leader, follower, and leaderless). 23 → 8, 24/26–30 → 9, 31–33/39/40/50/51/55 → 2.
      - 41/43–47/49 award a flat 10,000. 25 (a plain passer-by) and the rest → 1.
      - **Measured since** (CHANGE_PED_TYPE numbering and score, below): the player's kills of 41, 43, 44, 45, 47 and 49 pay **nothing**, and 48 pays five times a doubling type's.
      - Mission scripts cannot spawn them directly: `CHANGE_PED_TYPE` translates its numbers (21 → 24, 22 → 26, 42 → 44, measured), and `PED_ON` gives 25. So types 21, 22 and 42 are only ever Krishnas.
    - **The line (ambient passer-by spawner):**
      - Every ambient passer-by created increments a counter. The **100th**, while no group exists, becomes the **leader**: AI type 21, mode 2 (walking), remap **143**.
      - **6 followers** (type 22, mode 4) spawn on his spot, each following the one made before it.
      - The count is cleared when the level starts and when the leader dies.
      - Every passer-by placed is counted whether a line exists or not; while a leader lives the count runs past 100, so no second line can start until he dies and the count restarts.
    - **A Krishna's death:**
      - **A follower:** leaves the group, and the one behind follows the one in front.
      - **The leader:** each remaining follower becomes type 42, mode 1 (flee), the group is gone, and the spawn counter restarts.
  - **Measured headless** (`krishna_walk.probe`, RAM read with `gta8.py krishna`):
    - **NYC (no overlay):** the count reached 100 at 52 s on foot, and the line of 7 appeared on screen beside the player.
      - **Spacing:** they spawn on one spot and peel off one at a time, settling to about **0.3 blocks** apart in single file (frames `f053`, `f060`).
      - **Persistence:** all 7 were still there 52 s later, though off screen at times, and no second line appeared.
    - **SANB [102] and MIAMI [202]** (staged with `level_overlay.py`): the same line, with the same types and remap, between 50 and 60 s.
    - **Synthetic `arena`:** passers-by spawn about 4 times faster there (31 at the start, 82 at 10 s), and the line appeared by 20 s.
      - The rate swings, between 27 and 86 passers-by per 10 s while walking (`arena_walk`, 12 dumps). The count reached 632 by the last dump with the line alive.
  - **Measured by the owner** (`docs/M6B_KRISHNA_TEST_PLAN.md`, K1–K5, 2026-11-27, arena):
    - **K1:** the line walks slowly, single file, behind the leader.
    - **K2:** run over, the popups went 100, 200, 400, 800, 1600 …. **The doubling is confirmed**, and ppc-sim's linear base-1 rule is wrong.
    - **K3:** GOURANGA! shows only when all 7 go in one streak, and the streak breaks after a gap of a couple of seconds, as the 13-frame window (about 0.56 s) says.
    - **K4:** with the leader dead first, the others scattered at once (type 42, flee).
    - **K5:** the gap before the next line varied a lot. It looked random, but the code has no chance roll: the spread is the passer-by rate above, a line starting out of view, and a living leader holding the next line back.
    - **K6 (weapons):** every weapon doubles, and its first popup gives the base its kills report.
      - Machine gun: 200, 400, 800 …, shot. GOURANGA! appeared, so it comes from any weapon.
      - Rocket: 300, 600, 1200 …, blown up, not burnt. ppc-sim already reports a rocket so.
      - Flamethrower: 1000, 2000, 4000 …, burnt.
      - Not tested: GOURANGA! by rocket or by fire, since neither could catch all 7 at once.
      - **Taken as an educated guess** (with the owner, 2026-11-27): both give it, as the machine gun did. The bonus triggers on reaching a type-7 streak of 7 regardless of weapon/reason; each death must come within the streak window of the one before. ppc-sim does the same (`a_line_of_krishnas_run_over_pays_25000_with_gouranga`: 50,400 by rocket, 139,300 by fire, at ×1).
      - **Someone a rocket's blast sets alight** without killing him pays as burnt (base 10) when he dies (the owner's play of the game, 2026-11-27). Ported: `Peds::burn`'s `owed`, paid by `World::run_peds` (`Peds::take_owed`), a Krishna as type 7. Synthetic check in `weapon_fire_rates_projectile_speed_and_splat_lifetime_match_original`: nothing when he catches fire, 1000 when he dies 100 ticks later.
    - **K7 (the total):** from 0 at ×1, a line run over in one pass gave exactly **25,000**, confirming the 12,300 bonus.
    - **K9 (corners, synthetic `corners` arena):** the followers trace the leader's path. They keep to the pavement, turn where he turned, don't snag on buildings, and keep the same gap through a corner.
    - **Seen in K9:** when the owner stood near the leader, he started to follow the player.
      - **Behavior:** Each tick the leader (type 21) checks a half-block radius around himself for people; if the first person found is the player on foot, he switches to follow mode targeting the player.
      - A follower drops a target that has gone and resumes walking (mode 2).
  - **From the owner's play of the game:** traffic stops when a line crosses the road, and a Krishna killed by traffic pays the player nothing.
  - **Manual test plan:** `docs/M6B_KRISHNA_TEST_PLAN.md` (the `arena` and `corners` overlays). All its checks have been run.
  - **Deferred to M8:** the line's timing, which comes from the passer-by spawner (K5, and K7's timing).
  - **Follow-up / status:** **Ported (2026-11-27).**
    - **The line** (`ppc_sim::peds`, `Peds::make_line`):
      - the 100th passer-by made (`Peds::made`) becomes the leader, remap 143, with 6 followers on his spot;
      - one line at a time, never let go while the leader lives;
      - the followers take free slots or new ones beyond the crowd's, so nobody vanishes for them.
    - **Walking** (`mode::FOLLOW`): each follower walks the trail of the one in front, 10 px behind, onto the road too if that is where it goes.
    - **The player:** the leader takes up after him when the player is the nearest person within 16 px of him, on foot. Ours: he lets the player go when the player gets into a car.
    - **Deaths:** a follower's gap closes. The leader's death scatters the rest (`line::LEADERLESS`, flee) and clears the count.
    - **The score:** type 7 (`score::kind::KRISHNA`) for all of them, by any weapon. Every type but the passer-by doubles from a base of 1 too, rams and cars included, in ppc-sim (and in the oracle's `score_streak.pl`, until the score was retired from it the same day). GOURANGA! is the 7th in a streak, +12,300 × the multiplier, logged by `World::gouranga`.
    - **Removed:** ppc-sim's +500 for 4 people run over.
    - **The oracle:** AmiGTA1 has no Krishnas, so the oracle's runs turn the line off (`Peds::krishnas`, `replay::level_world`).
    - **Tests:**
      - unit test `a_line_of_krishnas_run_over_pays_25000_with_gouranga`;
      - synthetic tests `a_hare_krishna_line_run_over_pays_25000_with_gouranga`, `the_hundredth_passer_by_starts_a_hare_krishna_line`, `a_hare_krishna_line_keeps_to_its_leaders_path` (a staircase like the `corners` arena) and `the_krishna_leader_follows_the_player_who_stands_by_him`.
    - **In NYC** (`ppc-tool run`, on foot): the line came at the 100th passer-by, at 51 s. The original's headless walk had one at 52 s; the timing is M8's.
    - **Left for M8:** the GOURANGA! text and sound, and the score popups.
    - **Left, not read:** traffic stopping for the line. ppc-sim's fleet already stops for anyone on foot in its way.
  - **Earlier bonus-trigger notes:** `ENGLISH.FXT` key `8787` is `GOURANGA!`. The port's earlier `World::run_over` awarded a multiplier-scaled `500` points when a generic civilian run-over streak reached four (since removed). Original mission `[1]` separately declares seven `FUTUREPED`s (`382`–`388`), enables them at command labels `1281`–`1293`, then checks their deaths; text key `1049` says `You were meant to kill 'em all`. No explicit `GOURANGA` command appears in this mission script.

- [x] **CHANGE_PED_TYPE numbering and score**
  - What each script type a stock `CHANGE_PED_TYPE` uses (its `p4`) becomes in the original: the AI type and mode in the ped record, and what the player is paid for killing such peds.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay ped_score_<type>[_<delay>] --out …` (`ped_score_none` leaves the peds as `PED_ON` made them). It is an all-pavement arena. The player stands at block `(127,129)`, facing east. Three `FUTUREPED`s 6 px apart stand on his row three blocks east, and `PED_ON` makes them when the level starts. `<delay>` frames later (100 when left out) each takes type `<type>`, aimed as the stock scripts aim that type: at the `PLAYER` for 1, 7, 8 and 21–26; at nothing for 0, 4, 6 and 10; at a `PARKED` car seven blocks on along the row for 2, 12 and 13; and at a ped made nine blocks on for 5, 11 and 41–46.
  - **Probe:** `tools/dosprobe/scripts/ped_score.probe`. It boots with the `suckmyrocket` name (every weapon), as `combat_expl_score1c.probe` does, and selects the rocket launcher. It takes a RAM dump at 17 s, one at 20.45 s just before the shot (`types`), and one at 24 s (`after`). At 20.7 s it holds the fire key for 150 ms (50 ms was missed), so one rocket goes east along the row into the three: three kills of one type in one streak. Three passers-by pay 300 + 600 + 900 = 1,800, and a doubling type 300 + 600 + 1,200 = 2,100.
  - **Batch:** `PPC_DATA=… bash tools/dosprobe/ped_score.sh [TYPE…]` runs every type headless and prints one line each with `gta8.py pedscore`: the three peds (found by their remap 147 at record +0x58, which holds the remap a declaration or `PED_ON` gives) in each dump, with type (+0x62), mode (+0x66) and place, and the award. A dead ped keeps his type and reads mode 23.
  - **Two fixes to the setup:** peds even 0.1 block off the row let the rocket through, and those who walk to their goal walked out of its way while the goal was off the row. Types 23 and 26 shot the player dead before the rocket left, so they take their type 13 frames later (`23_113`, `26_113`), as it leaves; the `after` dump still reads their type. Types 12, 41 and 42 stand, and with their goal on the row the third of them slid onto the first and died before the rocket left (500 for a 12, nothing for the others), so their goals stand off the row (a car at `(134,131)`, a ped at `(134,127)`), where all three die to the rocket. The final full batch repeated every other type's AI type, mode and award exactly.
  - **Measured** (Director's Cut `GTA8.EXE`, ×1, three kills unless stated):

    | Script type | AI type | Mode | Award |
    | ---: | ---: | --- | ---: |
    | (`PED_ON`) | 25 | 3, stands | 1,800 |
    | 0 | 25 | 3, stands | 1,800 |
    | 1 | 24 | 3, stands and fires | 2,100 |
    | 2 | 53 | 4, walks to the car, then 7 at it | 1,800 |
    | 4 | 25 | 3, walks | 1,800 |
    | 5 | 25 | 4, walks to the ped | 900 (two kills) |
    | 6 | 36 | 2, walks about | 1,800 |
    | 7 | 25 | 1, runs from the player | 1,800 |
    | 8 | 28 | 4, closes in | 2,100 |
    | 10 | 35 | 2, walks about | 1,800 |
    | 11 | 49 | 4, walks to the ped | 0 |
    | 12 | 48 | 3, stands | 10,500 |
    | 13 | 57 | 4, hardly moves | 1,800 |
    | 21 | 24 | 3, stands and fires | 2,100 |
    | 22 | 26 | 3, stands and fires | 2,100 |
    | 23 | 27 | 3, stands and fires: the player dies first unless changed late | 2,100 |
    | 24 | 28 | 4, closes in | 2,100 |
    | 25 | 29 | 4, closes in | 2,100 |
    | 26 | 30 | 4, closes in | 2,100 |
    | 41 | 41 | 3, stands | 0 |
    | 42 | 44 | 3, stands | 0 |
    | 44 | 43 | 4, walks to the ped | 0 |
    | 45 | 45 | 4, walks to the ped | 0 |
    | 46 | 47 | 4, walks to the ped | 0 |

  - **What it settles:**
    - The three measured renumberings (21 → 24, 22 → 26, 42 → 44) hold, and 1 → 24, 8 → 28, 23 → 27, 24 → 28, 25 → 29, 26 → 30 join them: a script can never make a Hare Krishna.
    - The class §5 reads as a flat 10,000 (41, 43–47, 49) **pays the player nothing**. The first pop-up for type 12 (AI 48) reads 1,500, so 48 doubles from 500: 1,500 + 3,000 + 6,000.
    - AI types 35, 36, 53 and 57, which §5's table leaves out, pay as passers-by.
  - **Not measured:** whether the multiplier scales these awards (the owner's call: it does, as for every award), and whether a kill that pays nothing counts toward a kill frenzy or breaks a streak.
  - **ppc-sim:** `ppc_sim::peds::ai_type` and `ai_score_kind` hold the table; `score::kind::AI_48` and `UNPAID` are ours. Synthetic tests `change_ped_type_makes_gunmen_and_fleers_and_keeps_them_across_a_checkpoint`, and unit tests `script_types_take_the_originals_numbers_and_score_by_them` and `a_rocket_into_three_of_the_scripts_peds_pays_as_gta8_did`.

- [x] **PED declarations**
  - What the original does with a `PED` declaration (`label 1 (x,y,z) PED <type> <angle> <remap> [<ped to follow>]`): no stock script ever names one in a `PED_ON`.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay ped_decls --out tools/dosprobe/build/overlays/ped_decls`. An all-pavement arena with a two-by-two pool of water. Ten `PED`s each start a block or more apart, each in its own remap: 40 standing (type 0); 41 a leader (4) with 42 and 43 behind him (5, each naming the one in front, as [203] builds its lines); 44 without the `1`; 45 type 7; 46 type 21; 47 type 42; 48 in the water; 49 at `(352,210,256)`, off the arena, as [102]'s and [103]'s `3810` stands. The script never moves them. It asks `IS_GOAL_DEAD` about 48 and 49 a second in and again about ten seconds in, each answer paying its own bit (1,000, 2,000, 4,000, 8,000).
  - **Probe:** `tools/dosprobe/scripts/ped_decls.probe` (no shooting): shots every half second from 13 s, and RAM dumps at 15, 17, 19 and 31 s, read with `gta8.py peds [--raw]`.
  - **Measured:**
    - **All ten are made when the level loads**, in slots 0 to 9 in file order, before any passer-by: the one without the `1` and the one off the arena too. Each wears the remap it gives.
    - **Their types are numbered as `CHANGE_PED_TYPE`'s:** 0, 4, 5 and 7 read 25; 21 reads 24 and 42 reads 44.
    - **They do what the type says:** 40 stands (mode 3). The leader walks off east at walking pace (mode 3); his followers (mode 4) keep about 20 px behind each other along his path, 12 s on. The type 7 runs from the player (mode 1) until the arena's wall stops him. 46 and 47, with nothing to go for, stand (mode 3).
    - **Water and the edge:** the one in the water was dead at both checks and his slot free 2.5 s in. The one off the arena stood alive at both checks (at the map's bottom, z 318). Final score 6,000.
    - **Height:** a ped on the pavement reads z = 254 px at record +0x8b (`/0x400000`, as x and y): 2 px above the floor of layer 2 counted from the bottom, the layer ppc-sim's player walks in. The stock `256` means that floor.
  - **ppc-sim:** `Vm::place_peds` makes them at the mission's start, after the `PARKED` cars, then gives each his type (a follower his leader). `PED_ON`'s height was off by one layer (`256` gave layer 1, under the street), so script peds could not walk; it now gives layer 2, and `ped_pos` reads 254 there. A script ped put in the water goes under, and the script counts him dead from then. Synthetic test `ped_declarations_stand_from_the_start_as_the_originals_do` replays this level.

- [x] **Peds and parked cars**
  - What a passer-by does about a car standing on the pavement. AmiGTA1's walk through it.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay ped_parked_cars --out tools/dosprobe/build/overlays/ped_parked_cars`. A street with a pavement 1 block wide north of a 1-block road and one 2 wide south of it, with a car on each every 4 blocks, along the pavement and across it in turn.
  - **Probe:** the player walks east for 0.8 s in every 10, for 7.5 minutes, with the page of the first 15 ped records (physical `0x65c000`) dumped every 43 ms. He has to move: `GTA8.EXE` makes passers-by just off the screen and lets go of them within 16 frames unless they come onto it.
  - **Measured** (8 passers-by who met a car; a small sample):
    - **Nobody walks through a car or over it.** He walks right up to it, then turns a quarter turn at once, along its side. He does not steer round it from further off.
    - **Which way:** towards pavement rather than road, and never towards a wall, even when that end of the car is nearer.
    - **After that the pavement's own rules take him.** At its far edge he takes a corner to either side. On the 2-block pavement 3 of 4 were last seen heading back and 1 was still at the car.
    - **On the 1-block pavement** 3 of 4 stepped into the road beside the car and ran on across it, and 1 turned back. Nobody squeezed between a car and the kerb or the wall.
  - **Owner (2026-12-12):** a car the player has parked gets the same.
  - **ppc-sim:** `Peds::round_car`. Guesses: with pavement both ways he takes the nearer end of the car; half turn back at the kerb, the corner's coin toss; he only takes to a road he could cross anyway, with pavement a block and a half on. Synthetic tests `a_passer_by_turns_along_a_parked_car`, `a_car_that_fills_the_pavement_sends_a_passer_by_over_the_road_or_back` and `a_car_across_the_whole_pavement_turns_a_passer_by_back`.
  - **Manual test plan:** `docs/M6B_PARKED_CARS_TEST_PLAN.md`.

- [x] **PED_ON types**
  - What `PED_ON` does with a `FUTUREPED`'s first number and its own `p5`. In the stock scripts, 102 of the 392 `PED_ON`s make a `FUTUREPED` whose first number is not 0 (9, 12, 21, 23, 24, 46…), and 44 of those men never get a `CHANGE_PED_TYPE` ([103]'s 770–775, type 46 with machine guns; [203]'s 11100, type 21). 81 name the `PLAYER` in `p5`, as `CHANGE_PED_TYPE` names its goal.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay ped_on_types --out tools/dosprobe/build/overlays/ped_on_types`. An all-pavement arena with the player at block `(127,129)`. Six `FUTUREPED`s 6–9 blocks from him, all made by `PED_ON` at once, each in its own remap: 40 type 0 (goal the player, `p5` 2), 41 type 7 (the player), 42 type 7 (`p5` 0), 43 type 23 (the player), 44 type 46 (the player), 45 type 9 (`p5` 0).
  - **Probe:** `tools/dosprobe/scripts/ped_on_types.probe` (the player stands still): RAM dumps at 15, 17, 19 and 31 s, read with `gta8.py peds`.
  - **Measured:**

    | Ped | Type, goal | AI type | Mode | What he did |
    | --: | --- | --: | --: | --- |
    | 40 | 0, the player | 25 | 3 | stood |
    | 41 | 7, the player | 25 | 1 | ran from the player, east to the arena's edge |
    | 42 | 7, none | 25 | 1 | ran from the player too, north |
    | 43 | 23, the player | 27 | 3 | stood with a gun (weapon 1) |
    | 44 | 46, the player | 47 | 4 | walked to the player with a gun (weapon 1) |
    | 45 | 9, none | 34 | 3 | stood |

    So `PED_ON` gives its man the declaration's first number as his type, renumbered and acting as `CHANGE_PED_TYPE`'s (below), after the goal `p5` names. A type 7 with no goal runs from the player. Type 9 reads AI type 34, which no `CHANGE_PED_TYPE` probe had read. Score 0: `p5` names a goal and pays nothing.
  - **ppc-sim:** `Op::PedOn` calls `Vm::ped_goal` and `ScriptWorld::ped_type` as `CHANGE_PED_TYPE` does, and `peds::ai_type` maps 9 to 34. Synthetic test `ped_on_gives_the_futureped_type_after_its_goal_as_the_original_does` replays this level.

- [x] **PED_BACK**
  - What the original does with `PED_BACK <car> <p2> <p3> <ped>`, NYC job 2's `333 PED_BACK 253 0 400 252` (Jimmy and the cab outside the bank). Every stock use is followed by an `IS_PED_IN_CAR` poll on the ped.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay ped_back --out tools/dosprobe/build/overlays/ped_back`. The `getin` layout, so `mission_incar.probe`'s boarding times hold, with a taxi (model 22) east of the player and a `FUTUREPED` (remap 147) two blocks east of it. Once the player is in, the script orders the ped into the taxi. The score keeps bits: 10 for `p2`, 100 for `p3`, 1,000 once `IS_PED_IN_CAR` sees him in, and 10,000 if it still does two seconds after the player got out.
  - **Probe:** `tools/dosprobe/scripts/ped_back.probe`: the player boards at 17.1 s; RAM dumps every half second from 17.5 s to 24 s, and the player gets out at 24.3 s. Read them with `gta8.py peds`.
  - **Measured:**
    - **A car with no back door is fatal.** The first run used `getin`'s Bulldog (model 31, one door in the style's car table). GTA8.EXE stopped with `Error 224.254: Attempting to send a ped to car with no back door.` The taxi has two doors; the second is the back door.
    - **An order, not a wait:** the process took `p2` at once (score 10), never `p3`.
    - **He walks to the car:** AI type 52, mode 4. He walks at about 1.4 blocks a second (0.69 of a block in the half second between dumps).
    - **He gets in at the back door:** mode 6 at 22 px east of the taxi's centre and 3 px north of it, on its right-hand side, beside the second door. `IS_PED_IN_CAR` already counts him then (score 1,010). The screenshot shows him in the door.
    - **He leaves the pool:** half a second later his record is no longer in use, and he is not drawn.
    - **He stays in** after the player gets out: `IS_PED_IN_CAR` still sees him two seconds later (score 11,010).
  - **Not measured (guesses, docs/MISSION_VM.md):** a far car, a moving one, an empty one, and the car wrecked with him in it.
  - **ppc-sim:** `Op::PedBack` and `Vm::step_boarding`. He walks at pace 3 (1.5 blocks a second, the nearest) to the car's centre and gets in within 24 px of it. A car with no back door is the original's error, so the process stops there. Synthetic test `ped_back_walks_him_into_the_taxi_and_he_stays_across_checkpoints` replays this level.

- [x] **EXPLODE_CAR**
  - What the original does to the player sitting in the car `EXPLODE_CAR` names: [203]'s car bomb (`17320 EXPLODE_CAR 8000`) can go off while he drives it.
  - **Overlays:** `cargo run -p ppc-tool -- probe-overlay <preset> --out tools/dosprobe/build/overlays/<preset>`, each the `getin` layout with the Bulldog east of the player a `FUTURECAR` made by `PARKED_ON`, so `mission_incar.probe`'s boarding times hold. `explode_car`: two seconds after he is in, the script blows it up. `explode_car_parked` (the control): he stands three blocks west, and it goes two seconds after it is made. `explode_car_left`: he gets in and out, and it goes two seconds after he is out. The score keeps bits: 10 once `EXPLODE_CAR` has run, then three seconds later 100 if he is in a car, 1,000 if not.
  - **Probes:** `tools/dosprobe/scripts/explode_car.probe`, `explode_car_parked.probe`, `explode_car_left.probe`, and `explode_car_shot.probe` (on `explode_car_parked`, booted as `suckmyrocket`: one pistol shot at the car after it ran). Frames every 100 ms; RAM dumps read with `gta8.py peds` for the score.
  - **Measured:**
    - **The command runs** in all three: the score reads 10, then 110 with him at the wheel, 1,010 in the other two.
    - **The car stays whole** in all three: no fire, no blast, no dents, for 7 to 10 s after. He sits on at the wheel, or stands at its door.
    - **It takes no harm:** the pistol bullet visibly hits it, but the score does not move. A hit on a parked car pays 10 (_Explosion score attribution_), so this car took none.
  - **The owner's call:** the result does not fit the stock scripts, which blow up these cars (and [203] pays 20,000 for it), so the synthetic level is likely missing whatever makes them vulnerable. Assume an exploded car behaves as any other exploded car, and takes no more damage after. Nor does its blast pay the player: as measured for wrecks he did not cause.
  - **ppc-sim:** `Op::ExplodeCar` and `ScriptWorld::car_explode`. The car he drives goes up as a car bomb in it does, and the blast kills him; any other car is written off and goes up on the next game frame; a wreck is left alone. Synthetic tests `explode_car_blows_up_the_parked_car_across_a_checkpoint_and_pays_no_wreck_bonus` and `explode_car_blows_up_the_car_he_drives_and_the_blast_wastes_him`.

- [x] **EXPL_LAST**
  - Which car `EXPL_LAST` blows up. Only London uses it (`MISSUK.INI` 733, `missuke.ini` 4812, always `0 0 0 0 0`), but GTA8.EXE has it in its table. Nothing documents it; AmiGTA1 and Carnage3D lack it.
  - **Overlays:** `cargo run -p ppc-tool -- probe-overlay <preset> --out tools/dosprobe/build/overlays/<preset>`, the `explode_car` layout and timings, but both Bulldogs are `PARKED` declarations (script-made cars came out unharmed above): A east of the player, named by his `PLAYER 1 256`, and B south-east as a control. The script makes no car. `expl_last`: two seconds after he is in A. `expl_last_left`: two seconds after he is out of it again. `expl_last_parked`: he stands three blocks west and never boards; two seconds in. The score keeps bits: 10 if it pays `p5`; three seconds later 100 if he is in a car, 1,000 if not; then 10,000 if A is dead, 100,000 if B is.
  - **Probes:** `tools/dosprobe/scripts/expl_last.probe`, `expl_last_left.probe`, `expl_last_parked.probe`. Frames every 100 ms; the score from the frames and `gta8.py peds`.
  - **Measured (2026-12-11):**
    - **In A:** 10,110. A blew up with him at the wheel; he died (GTA8.EXE then stopped with `Error 174.219: No available hospital release location`, as the level has no hospital).
    - **Out of A:** 11,010. A blew up and the blast killed him at its door; the same error followed.
    - **Never boarded:** 11,010. A, his starting car, blew up while he stood three blocks off. He lived.
    - **B stayed whole** every time. It pays `p5` and takes `p2` (here 0, the next line) every time.
  - **Reading:** the car is the one `GET_CAR_INFO` captures for the `PLAYER` (_GET_CAR_INFO_ in docs/MISSION_VM.md: his starting car, then the last car he occupied, even on foot). `PARKED` cars do go up when a script explodes them; only the `PARKED_ON` ones above did not.
  - **ppc-sim:** `Op::ExplLast` blows up `Vm::last_player_car` through `ScriptWorld::car_explode`. Unit test `expl_last_blows_up_his_starting_car_then_the_car_he_is_in_or_last_left`; synthetic test `expl_last_blows_up_his_starting_car_before_he_has_driven_any`.

- [x] **REMAP_CAR**
  - What `REMAP_CAR car p2 p3 paint p5` does. Only London uses it (45 lines, paints 1 to 6); GTA8.EXE has it in its table. Nothing documents it.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay remap_car --out tools/dosprobe/build/overlays/remap_car`: the `getin` layout with two model-18 `FUTURECAR`s made by `PARKED_ON`, one east of the player and a control two blocks further east. Model 18 has style remaps in both games (15, 33, 16, …); the Bulldog has none, so a first run on it showed nothing. `REMAP_CAR 1 103 104 3 10` repaints the first at once; he gets into it, and `CHECK_CAR`'s colour test reads its paint. The score keeps bits: 10 if it pays, 100 for `p2`, 1,000 for `p3`; then 10,000 for paint 3, 20,000 for 2, 40,000 for 4, 160,000 for 0, 80,000 for none of those.
  - **London:** `python3 tools/dosprobe/uk_overlay.py tools/dosprobe/build/overlays/remap_car tools/dosprobe/build/overlays/remap_car_uk` restages it for `gta8_uk.exe` (`GTADATA/UK/MISSUK.INI` naming `uk\test.cmp`, the district sample set to 2), run with `--exe gta8_uk.exe`.
  - **Probes:** `tools/dosprobe/scripts/remap_car.probe` (GTA8.EXE) and `remap_car_uk.probe` (`gta8_uk.exe`, London's front-end timings). `gta8.py` reads GTA8.EXE's score only; London's was read off the frames.
  - **Measured (2026-12-11):**
    - **GTA8.EXE:** 160,110. It paid and took `p2`, but `CHECK_CAR` read paint 0 and the car kept the same colours as the control.
    - **`gta8_uk.exe`:** 10,110. It paid, took `p2`, and the car turned from the control's green to blue; `CHECK_CAR` matched paint 3. So `p4` numbers paints as `SPRAY` and `CHECK_CAR` do.
  - **Edge cases:** the `remap_car_edges` overlay, restaged with `uk_overlay.py` as `remap_car_edges_uk` and run in `gta8_uk.exe` by `tools/dosprobe/scripts/remap_car_edges_uk.probe` (a frame a second). Model-18 cars made by `PARKED_ON`: car 1 east of the player, and a column of car 2, a control and car 3; car 6 is declared but never made. Two seconds apart: car 1 gets paint 3 then 0, car 6 paint 0, car 2 paint 13, car 3 paint -1; then he boards car 1 and `CHECK_CAR` reads it. The score bits are listed in `build_remap_car_edges`.
  - **Measured (2026-12-11, `gta8_uk.exe`):** the score went 1, 3, 1,113, 3,113, then 13,113 once he was in. Every call paid and took `p2`, the unmade car's too.
    - **Paint 0 brings back the car's own colours:** car 1 went blue at paint 3 and green again at 0, and `CHECK_CAR` then matched paint 0.
    - **Paints 13 and -1 change nothing:** cars 2 and 3 kept the control's colours in every frame.
    - **An unmade car** changes nothing.
  - **ppc-sim:** follows London, its only user. `Op::RemapCar` and `ScriptWorld::car_remap`. Unit test `remap_car_repaints_the_made_car_pays_and_takes_p2`; synthetic tests `remap_car_repaints_the_parked_car_and_it_keeps_the_paint_across_a_checkpoint` and `remap_car_paint_0_restores_its_colours_and_13_or_minus_1_change_nothing`.

- [x] **PARK's roll-in and walk-out** (decided 2026-12-12)
  - What the player sees from the car reaching the garage's trigger to `PARK`'s payout (`PARK` stands him outside; ppc-sim does that at once and leaves the car where it stopped).
  - **Overlay:** NYC `[1]` staged with `tools/dosprobe/level_overlay.py` (recipe in `tools/dosprobe/scripts/park_nyc.probe`): a trigger on his block starts line 100, car 189 stands at (117,104) facing west on the garage's street, he starts below it facing north, and he gets in and holds the throttle for 2 s. Real traffic is on the street.
  - **Measured so far (GTA8.EXE; a frame every 120 ms from the throttle, `tools/dosprobe/out/park_nyc/r_*.png`, contact sheet `sheet_0_19.png`):**
    - The first job runs from line 100 as the stock script does: `STEAL` pays 5000, the arrow goes to the garage, the door opens and `PARK` pays 20000 (score 25000 in the frames).
    - The camera follows the car west to the door, then shows the garage's roof for about 1.2 s (10 frames, 5 to 14) with the car out of sight under it.
    - The pay shows from frame 15 (the score reads 15000 for a frame, then 25000 at frame 17), and the camera is back on the street with him standing east of the door by frame 18, some 2.2 s after the throttle.
  - **Hidden by the roof and the 120 ms frames:** whether he walks out or is put outside, and the door's shut time.
  - **Decision (owner):** no more probing. ppc-sim puts him directly outside the door at once, as it does, and the car stays where it stopped.
  - **Beyond the original (ours, for parking by hand):** while he drives towards an open garage the view eases in on the door's mouth (halfway from the car for two blocks before the door's radius, on the mouth inside it; `garage_camera_target`), and a row of four amber chevrons (our own art, painted into the sprite atlas, `guide_sprite`) is laid on the road outside the door, a half block apart and two blocks long, pointing in, one dark in turn so the row runs in (`garage_guide`, drawn in `scene.rs`, shown up to two blocks past the radius).

- [x] **PARKED_ON and the objects at its spot**
  - Whether `PARKED_ON` clears startup objects (crates, barrels, bins, cones, barricades, phone boxes) from where it puts the car, as it clears people and cars.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay object_clear_<px> --out tools/dosprobe/build/overlays/object_clear_<px>`, script `tools/dosprobe/scripts/object_clear.probe`. Six model-18 cars turned north on a 3 by 2 grid, one object each (cone, barrel, bin, crate stack, barricade, phone box) `<px>` pixels east of the car's centre. About 26 s after the level is up, `PARKED_ON` makes the cars; 6.5 s later `KILL_CAR` takes them all away, since cars are drawn over objects and hid what stood under them.
  - **Measured (GTA8.EXE, 0, 6, 12, 18, 24 and 48 px):** every object is still standing after the cars have gone, the centred ones (0 px) included. **`PARKED_ON` clears no object.** (`KILL_CAR` does take a `PARKED_ON` car away, as ppc-sim has it.)
  - **Mistake worth knowing:** a first run's `KILL_CAR`s were missing from the generated script, so the cars stayed and looked like a `KILL_CAR` problem. It was not.
  - **Decision:** ppc-sim's rule stands: people and cars are cleared, objects are not.

- [x] **RED_ARROWCAR**
  - What London's `RED_ARROWCAR car 0 0 0 0` does. `MISSUK.INI` uses it once (`5805`, after `CAR_ON 1043`). Nothing documents it.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay red_arrowcar --out tools/dosprobe/build/overlays/red_arrowcar`, restaged for `gta8_uk.exe` with `uk_overlay.py` (as `red_arrowcar_uk`): two model-18 `FUTURECAR`s made by `PARKED_ON`, east of the player. Every 5 s: `RED_ARROWCAR 1`, `ARROWCAR 2`, `RED_ARROW_OFF`, `RED_ARROWCAR 2`, `ARROW_OFF`.
  - **Probe:** `tools/dosprobe/scripts/red_arrowcar_uk.probe` (a frame every 2.5 s; London's front-end timings).
  - **Measured (2026-12-11, `gta8_uk.exe`):**
    - **A red arrow over the car**, the plain arrow's shape and placement in red.
    - **It is the red arrow's slot:** it shows beside the plain `ARROWCAR` arrow on another car; `RED_ARROW_OFF` took it away and left the plain one; `RED_ARROWCAR 2` put it back on car 2 beside the plain arrow; `ARROW_OFF` took the plain arrow and left the red one.
    - **Not measured:** that it follows a moving car (taken from `ARROWCAR`), what it pays (`p5`) and takes (`p2`).
  - **ppc-sim:** `LondonOp::RedArrowcar`. Unit tests `red_arrowcar_is_a_red_arrow_that_follows_the_car_beside_the_plain_one` and `red_arrowcar_of_an_unmade_car_changes_nothing_and_moves_on`.

- [x] **MOBILE_BRIEF's sixth number**
  - `missuke.ini` line 2604, `7260 MOBILE_BRIEF 0 -1 -1 0 0 1440`, carries a sixth number; the original reads five. `7211 CHECK_CAR 2553 0 7260 -1 0` jumps to it when the check fails.
  - **Overlay:** `probe-overlay mobile_brief6`, restaged with `uk_overlay.py` (`mobile_brief6_uk`): a control `MOBILE_BRIEF 0 0 0 0 1002`, then `MOBILE_BRIEF 0 0 0 0 1596 1910`, then two `ARROW_OFF`s paying 100 and 1,000. `tools/dosprobe/scripts/mobile_brief6_uk.probe`, a frame every 0.5 s.
  - **Measured (2026-12-11, `gta8_uk.exe`):** the control showed text 1002 and the run went on to the end. With the sixth number the text showed 1002 only, and DOSBox-X ended with the game 5 s in (when the line ran), a clean exit with no later frame. Run with the sixth number removed (`mobile_brief6_ctl_uk`, `--cycles 150000`), the same script ran all 30 frames. So running such a line stops the game, as an unknown command does (error -182).
  - **Not measured:** the 1961 executables, which are not the one run here.
  - **ppc-sim:** a line with more than five numbers loads as an unreadable command and its process waits there. Unit test `a_line_with_a_sixth_number_loads_as_an_unreadable_command_and_stops_there`.

- [x] **CHANGE_BLOCK**
  - What `CHANGE_BLOCK` and `CHANGE_TYPE` write into the map, above all whether `CHANGE_BLOCK` keeps a block's extra byte (`type_map_ext`: the traffic-light hint, remap, flips and railway). AmiGTA1 clears it; every stock edit's block has it at 0, so the stock game cannot tell.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay change_block --out tools/dosprobe/build/overlays/change_block`: the `explode_car` layout without the car. Three cells by the player's start, (130–132,132) on layer 1 (the file's z 4), each get a block record of their own, marked by an extra byte of 0x58 and odd face tiles. Three seconds apart, the script runs `CHANGE_BLOCK 48` on the first, `CHANGE_BLOCK 131120` (0x20030) on the second, and `CHANGE_TYPE` face 2 := 9 on the third.
  - **Probe:** `tools/dosprobe/scripts/change_block.probe`, a RAM dump every second; `python3 tools/dosprobe/gta8.py blocks tools/dosprobe/out/change_block/*.bin` finds the marked records by their face bytes in each dump. Nobody touches a key.
  - **Measured (2026-12-04):**
    - **`CHANGE_BLOCK 48`:** type 0x0000, extra byte 0x58 became type 0x0030, **extra byte 0x00**, faces kept.
    - **`CHANGE_BLOCK 0x20030`:** type 0x0030, **extra byte 0x02**: the value's bits 16–23 are the extra byte, as AmiGTA1 has it.
    - **`CHANGE_TYPE` face 2 := 9:** faces 31 33 37 39 7 became 31 33 9 39 7; the type and extra byte kept. The face order is W, E, N, S, lid.
    - **The original copies the block before editing it:** the file's records (at 0x64109a in these dumps) stay as they were, and each edit adds a copy right after the map's blocks, so no other cell sharing a record changes.
  - **ppc-sim:** `Op::ChangeBlock`, `Op::ChangeType`, `ScriptWorld::map_type` and `ScriptWorld::map_face`. Synthetic test `change_block_puts_a_building_in_his_way_across_a_checkpoint`.

- [x] **TELEPHONE turn** (and `OBJECT`, `MAKEOBJ`, `DROP_ON`, startup objects)
  - Which way a turn runs for each way a level places an object. The port drew them all 0 north, clockwise; the owner did not know the original's.
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay telephone_turn --out tools/dosprobe/build/overlays/telephone_turn`: plain pavement, the player at (126,129), and rows of the phone box (object `0x28`), turned 0, 128, 256, 512 and 768 from west to east. From north to south: the map's startup objects, `TELEPHONE`s, `OBJECT`s, `DROP_ON`'s drop-offs (the turn on the `FUTURE`) and `MAKEOBJ`'s objects (the turn in p4). The first run (2026-12-11) had the `TELEPHONE` row only.
  - **Probe:** `tools/dosprobe/scripts/telephone_turn.probe`: screenshots once the level is up.
  - **Measured (2026-12-11 and 2026-12-12):**
    - **`TELEPHONE`, `OBJECT`, `MAKEOBJ` and startup objects all turn alike.** The phone's grey base points west at 0, south-west at 128, south at 256, east at 512 and north at 768: 0 south, 256 east, 512 north, 768 west, anticlockwise on screen, as the tanks (above). The port had 0 and 512 swapped and 128 mirrored; 256 and 768 were already right.
    - **`DROP_ON` ignores the `FUTURE`'s turn:** all five drop-offs lie as at turn 0.
    - **`PARKED` cars turn the same way.** In a scratch copy of the level, `PARKED 31` at 0, 256, 512 and 768 faced south, east, north and west.
  - **Not measured:** whether `DROP_ON`'s p4 turns its object (it is 0 in every stock use); startup cars; `PLAYER`, `PED`/`FUTUREPED`, and `CRANE` declaration turns.
  - **Fixed in ppc-render / ppc-sim / ppc-app:** `ppc_render::sprites::startup_heading` and `script_heading` both turn anticlockwise from south (`0` south, `256` east, `512` north, `768` west); `ppc_sim::cars::angle_from_1024` converts the same convention to 256-step sim headings for `cars::parked_from_map` (map-placed cars), `World::mission_car_on` (`PARKED`, `PARKED_PIXELS`, `HELLS`, `FUTURECAR` / `PARKED_ON` / `CAR_ON` / `HELL_ON`, `PIXEL_CAR_ON`, `PARKED_PIXELS_ON`), and all six sim-owned startup prop loaders (`boxes`, `benches`, `barricades`, `cones`, `bins`, `barrels`, with `ppc-app`'s `scene.rs` drawing them with `+ 128` for south-facing art). `DropOff::turn` is always 0. Tests: `a_script_turn_runs_anticlockwise_from_south`, `startup_objects_stand_on_the_ground_and_face_their_heading`, `drop_on_ignores_the_futures_turn`, `angle_from_1024_maps_south_zero_anticlockwise_to_sim_headings`, `parked_from_map_converts_startup_car_rotations`, `parked_and_futurecar_turns_run_anticlockwise_from_south`.
  - **Still unverified / unchanged:** `PLAYER` (`Start::from_decl`), `PED`/`FUTUREPED` (`ScriptWorld::ped_on`), and `CRANE` (`Crane::new`) still divide by 4 without inversion.

- [x] **PED_WEAPON**
  - What `PED_WEAPON`'s number means, where the ped record keeps it, and what a gunman does with the flamethrower (4; the stock scripts give 2 on 157 lines, 3 on 7, 4 once, in [102] at line 1919). Earlier: the owner saw a type-21 gunman given 3 fire rockets (`combat_tanker_npc`, Explosion score attribution above).
  - **Overlay:** `cargo run -p ppc-tool -- probe-overlay ped_weapon --out tools/dosprobe/build/overlays/ped_weapon`: an open road. Five type-0 peds far off south-west, armed with nothing, 1, 2, 3 and 4. Then a type-21 gunman (stands and fires) with weapon 4 three blocks east of the player for ten seconds; he is taken away (score 10), and a type-24 one (closes in) with weapon 4 takes his place (score 100).
  - **Probe:** `tools/dosprobe/scripts/ped_weapon.probe`: frames every 50 ms (`a_*`, `b_*`), RAM dumps every two seconds, read with `python3 tools/dosprobe/gta8.py peds`. The player touches nothing.
  - **Measured (2026-12-04):**
    - **The weapon byte is ped record `+0x59`**, the script's number as given: 0 (none given), 1, 2, 3, 4. `gta8.py peds` prints it.
    - **Weapon 0 is the gunmen's default pistol:** `ped_score`'s unarmed type-23 and type-26 gunmen shot the player dead (CHANGE_PED_TYPE numbering, above). With 3 the rocket (`combat_tanker_npc`) and 4 the flamethrower (below), the numbers are the weapon crates': 1 pistol, 2 machine gun, 3 rocket, 4 flamethrower. 1 and 2 were not filmed.
    - **The standing gunman (type 21, AI 24, mode 3) with the flamethrower** stays where he is, three blocks off, and fires **one flame puff at a time**, about **every 2.2 s** (19.11, 21.36, 23.56 s; once 3.15 s). Each puff is the player's: it flies about one block in some 9 game frames and goes out, so from three blocks it never reaches him.
    - **The type-24 gunman (AI 28, mode 4) with the flamethrower** walks up to **half a block** (30 px) east of the player, stops, and fires a **continuous stream** from 28.95 s, with no gap a 50 ms frame can see, through and past the player. He burns, and `WASTED!` is up by 33.6 s (about 4.6 s).
    - The gunman's sprite holds the weapon.
  - **ppc-sim:** `Op::PedWeapon` and `weapons::ped_gun` (the numbering); `peds::FLAME_STAND_COOL` and `FLAME_STREAM_COOL` (the two cadences); a ped's flame burns the player (`Weapons::update`). Synthetic test `a_flamethrower_guard_puffs_from_afar_and_a_closing_one_burns_the_player`; unit test `ped_weapons_number_their_guns_as_the_crates_do`. The sprite holding the gun is not drawn.

- [x] **Kill frenzy clocks**
  - Where `KF_BRIEF_TIMED` / `KF_BRIEF_GENERAL` show their clocks, how fast they count, and whether `FRENZY_BRIEF`'s p4 (16 or 24 in NYC's crate frenzies) puts one up.
  - **Overlays:** MIAMI [202]'s tank frenzy (proc 600), the player beside tank 3000, the eight attackers blanked (`--donowt 603-610`). The `level_overlay.py` lines are in each probe's header.
  - **Probes:** `tools/dosprobe/scripts/kf_general_clock.probe` (its `KF_BRIEF_TIMED` made `KF_BRIEF_GENERAL 100 3502`), `tools/dosprobe/scripts/kf_frenzy_brief_clock.probe` (its brief made `FRENZY_BRIEF … 16 3501`, no timed brief). Each boards the tank and films twice a second for 36 s.
  - **Measured (2026-12-04):**
    - **Both clocks** show at the top left in the score's yellow digits, whole seconds with no minutes, from `99` for a p4 of 100. Clock 1 looks and sits exactly as clock 0 (`vc_tank_calm`'s stock films). Neither key's dot text (3502, 2502) is drawn.
    - **Rate:** one displayed second every **1066.8 ms** (31 drops): 25 script frames at 23.333 a second (1071 ms). The script loads `p4 × 25` frames and shows `frames / 25`.
    - **`FRENZY_BRIEF`:** the skull brief with its text, and no number anywhere: p4 is not a clock.
    - The tank notes' "99 shells" counter was this clock (Tank, above).
  - **ppc-sim:** `World::kf_clock`, counted down once a script frame; the HUD draws `World::kf_seconds` at the top left. VM tests `the_frenzy_clocks_are_set_in_frames_and_only_the_timed_one_speaks`, synthetic `a_frenzy_crate_gives_its_gun_endless_and_the_frenzy_clock_counts_script_frames`.

- [x] **Kind-14 items**
  - NYC declares 32 `POWERUP`s of kind 14 (amounts 1 to 32), and its opening puts 1 to 16 out loose, with no crate. What does one do?
  - **Probe:** `tools/dosprobe/scripts/kf_kind14.probe` (overlay line in its header): the player starts two blocks north of item 516 (amount 5) at (65,95) and walks south over it, with memory dumped before and after.
  - **Measured (2026-12-04):** nothing stands on the block, nothing shows as he crosses it, and the item's records are the same bytes afterwards. The live records hold kind 14 and their amounts at a 12-byte stride.
  - **Owner (2026-12-04):** probably cut content; noted, not pursued. ppc-sim logs the pickup (`pickups: took kind-14 item N`) and gives nothing. The real frenzies start from weapon crates of amount ≥ 100 and their triggers.

- [x] **SENDTO**
  - Which way round the original reads `SENDTO`'s numbers. SANB [103]'s ten uses (`365 SENDTO 235 0 0 225 0`, cars 225 and 250) name a `DUM_MISSION_TRIG` as p1 and the car as p4. The other 36 stock uses name the car as p1 and the place as p4, as AmiGTA1 reads it.
  - **Overlays:** [103] staged with `level_overlay.py` (the lines are in the probe's header). The player stands at (12,106). A trigger on his block runs `CAR_ON 225`, `DUMMYON 225`, then line 31903, then `ENABLE`s the four sensors, as [103]'s `366`–`368` do (score 10). Car 225 starts at (17,99), facing west on the westbound carriageway, which turns south at x 13–15. Its stock `DUM_MISSION_TRIG`s become sensors that pay once: D at (14,106), the destination (1,000); S2 at (14,113), further south on the same road with no turning between (10,000); S3 at (8,100), the westward turning (100,000). Three overlays differ only in line 31903: `sendto_swapped` `SENDTO 235 … 225` (as [103]), `sendto_control` `SENDTO 225 … 235` (as [2]), `sendto_none` an `ENABLE` in its place.
  - **Probe:** `tools/dosprobe/scripts/sendto_swap.probe`: frames every 500 ms for 65 s and a RAM dump every 5 s. Scores were read with `gta8.py peds`, and the runs compared byte for byte with `cmp -l`. Nobody touches a key.
  - **A second set (`sendto_parked_*`)** follows [2]'s own order (`9511 PARKED_ON 277`, `ENABLE`s, `9527 DUMMYON 277`, `9530 SENDTO 277 -1 -1 282`): `PARKED_ON 225` in place of `CAR_ON`, and the sensors enabled before `DUMMYON`. Its three overlays differ in line 31903 in the same way (`none` is a `DISABLE` of the spent start trigger).
  - **Measured (2026-12-05):**
    - **Every `SENDTO` takes p2,** in either order: the score reads 10.
    - **`PARKED_ON` car, normal order (`SENDTO 225 … 235`): it drives there and stops.** Car 225 (the white stretch car) comes down the southbound road and stops in its lane at D by about 17–19 s. It is still parked there at 79 s, and S2 never fires (score 1,010 throughout). Every frame from 16 s on differs from the `none` run.
    - **`PARKED_ON` car, swapped order (`SENDTO 235 … 225`, as [103]): car 225 is not sent.** Its scores (D by 22 s, S2 by 27 s, 11,010) and all 130 frames are identical to the `none` run's: it drives on as traffic. The RAM is not identical: about 20,000 bytes differ, in the same pages the normal-order `SENDTO` changes but with other contents, so the engine does something with the swapped numbers that is not visible on screen and is not done to car 225.
    - **`CAR_ON` car (first set): `SENDTO` does nothing in either order.** In all three runs the car drives the same traffic route: west, then south through D (between 17 and 22 s) and on through S2 (by 27 s), and it never stops; each scores 11,010. Apart from the script text and line 31903's command record, swapped and control dumps are byte-identical at every dump, and control and `none` likewise (plus a heap pointer that moves with the file's length). All 130 frames of the three runs are identical. The two sets differ in `CAR_ON` against `PARKED_ON`, and in when the sensors are enabled.
    - **`DUM_MISSION_TRIG`s start disarmed.** A first run without the `ENABLE`s fired no sensor. Once enabled, each fired as the car (not the player) came within its radius.
  - **A third run (`sendto_armed`, 2026-12-05)** repeats the `CAR_ON` set's control frame for frame (`CAR_ON 225`, `DUMMYON 225`, then `SENDTO 225 … 235`, each the next frame) but `ENABLE`s D just before the `SENDTO`. The car is sent: D fires by 17 s, S2 never, score 1,010 to the end. So the `CAR_ON` set's car was not sent because **its destination trigger was still disabled**, not because of `CAR_ON`. Every stock script enables the `DUM_MISSION_TRIG` just before sending the car there. `car_on_driver.probe` (CAR_ON, below) sent a `CAR_ON` car too. Staging: `sendto_swap.probe`'s first set with 31901 `CAR_ON 225 31902`, 31902 `DUMMYON 225 31899`, 31899 `ENABLE 235 31903`, then `SENDTO 225 31904 31909 235`, and the other three sensors enabled after it.
  - **So:** p1 is the car and p4 the place, and the place's trigger must not be disabled. [103]'s ten swapped uses do not move their car; their circuits (cars 225 and 250, both made by `CAR_ON`) run as ordinary traffic that may or may not pass the triggers. A car sent by `SENDTO` stops at its destination and stays. Not measured: what the swapped order's hidden effect is, and whether a started (fired) trigger is a place.
  - **ppc-sim:** `Op::Sendto`, `ScriptWorld::car_sendto` (`Traffic::send_to`), and `DUM_MISSION_TRIG`'s trigger type 14 in `Vm::scan_triggers`. VM tests `sendto_*` and `a_dum_mission_trig_waits_for_enable_then_fires_on_its_car_not_on_him`; synthetic `sendto_drives_the_car_to_its_trigger_which_fires_and_it_stops_there`.

- [x] **CAR_ON**
  - What `CAR_ON` makes, beside `PARKED_ON`. AmiGTA1 makes the same empty car. But [103]'s `5500`–`5502 CAR_ON 1280`/`1290`/`1300` are followed by `5516 GET_DRIVER_INFO 1280 0 5593 1350` with no `DUMMYON` between, which needs a driver.
  - **Overlay:** `sendto_swap.probe`'s [103] layout, the player at (12,106), car 225 at (17,99) facing west, its sensors enabled at once. The script runs `CAR_ON 225`, waits 500 frames (21 s), asks `GET_DRIVER_INFO 225 … 1350` (a driver: score 1; none: 2), then `DUMMYON 225` and `SENDTO 225 … 235` (10). The `level_overlay.py` line is in the probe's header.
  - **Probe:** `tools/dosprobe/scripts/car_on_driver.probe`: frames every 500 ms, a RAM dump every 5 s, scores read with `gta8.py peds`. Nobody touches a key.
  - **Measured (2026-12-05):**
    - **The car stays where it is made.** No sensor fired in the 21 s before `DUMMYON` (score 0 to 32 s). As traffic from the same spot it reached D within 2–7 s (`sendto_none`).
    - **It has a driver from the start:** `GET_DRIVER_INFO` found one (score 1) before any `DUMMYON`.
    - **`DUMMYON` and `SENDTO` drive it as a `PARKED_ON` car:** it reached D and stopped there, and S2 never fired (1,011 to the end).
  - **Guessed, not measured:** a player who takes the car pulls its driver out, as from any occupied car; [2]'s and [202]'s `STEAL`s of `CAR_ON` cars rely on him getting it.
  - **ppc-sim:** `Op::CarOn` shares `Op::ParkedOn`'s case and calls `ScriptWorld::car_driver_in` (`Traffic::set_driver`), leaving the car parked with its driver. VM test `car_on_makes_the_car_with_its_driver_in_it_pays_and_takes_p2`; synthetic `car_on_parks_the_car_with_its_driver_in_it_until_dummyon_drives_it_off`.

- [x] **Bag throw (`DROP_ON`, `GOTO_DROPOFF`, `OBTAIN`, `THROW`)**
  - NYC [2]'s two money-bag jobs (`4190`–`4263`, `31100`–`31179`): `DROP_ON` puts a `FUTURE 47` drop-off on the Eaglewood bridge, `GOTO_DROPOFF` waits for him there, `CAR_ON`/`DUMMYON` make the boat, then `OBTAIN 199` and `THROW 199 0 -1 200 50000` (199 a `FUTURE 41` at (0,0,0), 200 the boat). AmiGTA1 only pays and moves on for `OBTAIN` and `THROW` and draws no bag. Open: does he have to do anything, and does the boat have to be near?
  - **Overlay:** `level_overlay.py --section 2 --player 151,44,3 --add-decl "9990 (151,44,3) TRIGGER 4190 0"` (`bag_throw`): the player on the drop-off's block on the bridge deck, a trigger there starting the job at `4190` (no phone call). `bag_throw_far` also moves the `THROW` target 200 to a `FUTURECAR 22` 75 blocks south at (151,120). The lines are in the probes' headers.
  - **Probes:** `tools/dosprobe/scripts/bag_throw.probe` (stands 60 s, then taps Fire, holds Fire, taps Enter; frames every second, dumps every 3 s); `bag_throw_timing.probe` on both overlays (nobody touches a key; frames and dumps every 250 ms from 20 s to 26 s). Score from `gta8.py peds`, his place from the camera block at `0x3bd4a8`.
  - **Measured (2026-12-05):**
    - **`THROW` needs nothing from the player and ignores where its target is.** Standing still, the 50,000 landed between 23.00 s and 23.25 s in both `bag_throw_timing` runs, the boat 7 blocks north or the car 75 blocks south. The drop-off ring is on screen at 23.00 s and gone (`KILL_OBJ 198`) at 23.25 s, so arrival, `ARROW_OFF`, `CAR_ON`, `DUMMYON`, `OBTAIN`, `THROW` and `KILL_OBJ` ran within those 250 ms. No bag is drawn at any point: `OBTAIN` and `THROW` are, in effect, AmiGTA1's pay-and-go.
    - **The drop-off object stands half a block south-east of its `FUTURE`'s pixels.** The stock (9664,2816) draws at block (151,44)'s centre. Moved to (9696,2848) (`bag_throw_moved`), it drew half a block further on, and `GOTO_DROPOFF` timed out with the player standing on block (151,44)'s centre. So the reach is measured from the object, and it is less than half a block: AmiGTA1's 16 pixels (64 to a block) fits.
    - **`GOTO_DROPOFF`'s clock** shows on the pager as `TIME LEFT…N`, counting seconds (16 at 26 s, 6 at 36 s). In `bag_throw_moved` it scrolled in at 23 s and `MISSION FAILED!` (its `p3`, `4300`) was up by 42 s: ≈19 s, which is `56 × 8` game frames (19.2 s), as AmiGTA1 has it.
    - The first run (`bag_throw_air`) put him at `z=2`, a layer above the deck: he floated off the drop's block (camera x 151.98) and it timed out too.
  - **Not measured:** whether arrival in a car counts (AmiGTA1 tests the player's position, car or not).

- [x] **MAKEOBJ**
  - The command is used 16 times, in San Andreas [102] and [103] and Miami [202]. Each names a `FUTURE 41 <turn>` at pixel coordinates that are not block-aligned, then runs `ARROW`, `LOCATE … 16` and `KILL_OBJ` on it. p4 and p5 are always 0. AmiGTA1 puts the object at the `FUTURE`'s pixels, turned by p4. Open:
    - does it stand at the exact pixels, or shifted half a block as `DROP_ON`'s does?
    - which turn does it take, p4 or the `FUTURE`'s?
    - does `RESET` take it away?
  - **Overlays:** `level_overlay.py --section 102 --player 151,112,4 --add-decl "9990 (151,112,4) TRIGGER 330 0"` (`makeobj_stock`) puts the player on the ground two blocks south of `122 (9670,7075,256) FUTURE 41 768`. The trigger on his block starts the job at `330` (`MAKEOBJ 122`, `SURVIVE 50`, `ARROW`, `LOCATE 122 … 16`, `KILL_OBJ`). The variants are:
    - `makeobj_turn0`: the `FUTURE`'s turn set to 0;
    - `makeobj_p4`: `330 MAKEOBJ 122 0 0 256 0`;
    - `makeobj_reset`: `LOCATE` times out after 200 frames into `9991 RESET 0 9992 …`, then a waiting `SURVIVE` loop.

    The lines are in the probe's header. A `RESET` whose p2 is 0, written as the section's last line, stopped GTA8.EXE at the timeout, dropping to DOS: there is no next line to go on to.
  - **Probe:** `tools/dosprobe/scripts/makeobj.probe`. Nobody touches a key. It takes frames every 500 ms from 10 s to 40 s and dumps every 2 s. His place comes from the camera block at `0x3bd4a8`: (9696,7200), his block's centre, in every run.
  - **Measured (2026-12-10):**
    - **It stands at the `FUTURE`'s exact pixels.** The object, a grey box with a black slab that clearly shows its turn, is drawn from the trigger (about 13.5 s) up and to the left of him, where the arrow points. Shifted by +32 it would stand at x 9702, to his right. No startup object stands within 150 pixels of the spot. It is placed as an `OBJECT` declaration is, not as `DROP_ON`'s drop-off.
    - **p4 turns it; the `FUTURE`'s turn does nothing.** The frames of `makeobj_turn0` and `makeobj_stock` (768) are pixel-identical. `makeobj_p4` (256) lies a quarter turn round.
    - **`RESET` leaves it standing.** In `makeobj_reset`, the arrow went out at 24.6 s, when `LOCATE`'s 200 frames ran out, and the object was unchanged to 40 s.
  - **Not measured:** whether a second `MAKEOBJ` makes another object or brings back the first (AmiGTA1 brings it back, and so does ppc-sim).
  - **ppc-sim:** `Op::Makeobj` adds a `MissionObject` to `Vm::objects` (drawn, saved and removed as `OBJECT`s are). VM tests:
    - `makeobj_puts_the_future_object_at_its_pixels_turned_by_p4`;
    - `makeobj_turns_by_p4_and_waits_on_anything_but_a_future`;
    - `reset_leaves_makeobjs_object_standing`.

- [x] **GUN_TRIG**
  - Six in NYC, each `ENABLE`d by a job and opening its line with a `DISABLE` of itself, then turning a gang hostile (`CHANGE_PED_TYPE … 21/22/24/25`). AmiGTA1 reads them and never fires them. Open: what sets one off.
  - **Overlay:** `tools/dosprobe/gun_trig_scenarios.py` on the `camera_runway` map: the player on foot at (72,128) facing west, a trigger on his block enabling GUN_TRIG A (60,128) radius 2 (its line pays 1,000) and B (40,128) radius 2 (10,000). Booted with the `suckmyrocket` name for the guns, fists in hand first.
  - **Probe:** `tools/dosprobe/scripts/gun_trig.probe`: run into A's centre and stand 3 s, punch 1.5 s, `x` to the pistol and fire 1 s; run to B's east edge block (42,128) and fire 1 s. A dump after each act; his place from the camera block. He runs at 1.46 blocks a second. The first run (`gun_trig_short`) stopped him at x 63.9, a block east of A's square.
  - **Measured (2026-12-05):**
    - **It fires when he shoots a gun with his own block inside the radius.** Standing in A for 3 s: nothing. Punching in A: nothing. The pistol in A: 1,000.
    - **The radius is the block test of `TRIGGER`s, edge included:** firing from block 42, B's edge (x 38–42), paid 10,000.
    - **Shots from outside do not count:** in `gun_trig_short` he punched and then fired the pistol west from block 63, a block east of A's square, the bullets flying through it. A did not fire.
  - **Guessed, not measured:** any gun counts (only the pistol was tried); firing from a car is not tried; the stock scripts all `ENABLE` theirs first, as `TRIGGER`s start armed.

- [x] **GUN_SCREEN_TRIG**
  - 23 in [102], [103], [202] and [203], each `L (0,0,0) GUN_SCREEN_TRIG <line> <man>` on a `FUTUREPED`; most are `ENABLE`d by a job and open their line with a `DISABLE` of themselves. AmiGTA1 fires one when he shoots on foot with the man on screen, and arms none at load. `MISSION_VM.md`'s loader arms every trigger but `DUM_MISSION_TRIG`. [103]'s 1696 and 1820 are never `ENABLE`d. Open: whether it starts armed, and what sets it off.
  - **Overlay:** `tools/dosprobe/gun_screen_trig_scenarios.py` on the `camera_runway` map: the player on foot at (72,128) facing west; a trigger on his block makes two men of type 0 with the player as goal (who stand, `PED_ON types`), P1 at (72,126) and P2 at (30,126), both off the line of fire, and `ENABLE`s E. U watches P1 and is never `ENABLE`d (its line pays 1,000); E watches P2 (10,000). Booted with `suckmyrocket` for the guns.
  - **Probe:** `tools/dosprobe/scripts/gun_screen_trig.probe`: `x` to the pistol and fire west 1 s where he starts; run west 27.4 s to about (32,128) and fire 1 s. A dump after each act; score from `gta8.py peds`, the frames for the ammunition and who is on screen.
  - **Measured (2026-12-11):**
    - **It starts disabled.** In the first act he fired three rounds (pistol 99 to 96) with P1 on screen two blocks north: U never fired (score 0).
    - **The man must be on screen.** E, `ENABLE`d, did not fire in that act with P2 42 blocks away; at (32,128), P2 in the top left of the frame, his shots paid 10,000.
    - Both men stood where they were made throughout (type 25, mode 3).
  - **Guessed, not measured:** shots from a car do not count, nor a dead man (AmiGTA1); any gun counts (only the pistol was tried); the edge of the screen is `GENERAL_ONSCREEN`'s view.

- [x] **CARWAIT_TRIG**
  - 22 in [102], [103], [202] and [203], each `L (0,0,0) CARWAIT_TRIG <line> <car>` on a `FUTURECAR`, most of them a car the job sends with `SENDTO` (as [102]'s `607 ENABLE 3045`, `612 SENDTO 136`, then line 613 `PED_OUT_OF_CAR`). AmiGTA1 fires one once its car has stood still on screen for more than 64 ticks, and arms none at load. [103]'s 1445 is named by nothing. Open: whether it starts armed, whether a parked car counts, whether the screen matters, and how long.
  - **Overlay:** [103] staged as `sendto_swap.probe`'s parked set, the lines in `tools/dosprobe/scripts/carwait.probe`'s header: the player at (12,106); a trigger on his block runs `PARKED_ON 225`, parks 31980 (model 58) at (10,104) beside him and 31981 at (136,110) far off screen, `ENABLE`s D (235, a `DUM_MISSION_TRIG` on 225 at (14,106)), E3, E1 and E2, then `DUMMYON 225` and `SENDTO 225 … 235`. Each trigger disables itself and pays its own digit: D 1 (225 arrives), E3 100 (`CARWAIT_TRIG` on 225), U 1,000 (on 225, never `ENABLE`d), E1 10,000 (on 31980), E2 100,000 (on 31981).
  - **Probe:** `tools/dosprobe/scripts/carwait.probe`: frames every 500 ms (the score is in the corner), a RAM dump every second from 14 to 45 s and every 5 s to 79 s, scores from `gta8.py peds`. Nobody touches a key.
  - **Measured (2026-12-11):**
    - **It starts disabled:** U never paid, though 225 stood still on screen from 17 s to the end.
    - **A sent car counts once it stops:** 225 stopped at D between 16.5 and 17.0 s (D paid then), and E3 paid between 19.5 and 20.0 s, 2.5 to 3 s later: 59 to 70 frames at 23.333 Hz, AmiGTA1's 65.
    - **A parked car never sent counts too:** E1 paid between 16.5 and 17.0 s, about 3 s after the start trigger `ENABLE`d it (the level was up by 15 s).
    - **Off screen it does not:** E2 never paid in over a minute (final score 10,101).
  - **Guessed, not measured:** the exact count; a wreck, or a car stuck off the road, counts as still (AmiGTA1's `car_still`); his being at its wheel stops it (AmiGTA1); the edge of the screen is `GENERAL_ONSCREEN`'s view.

- [x] **MOVING_TRIG_HIRED**
  - 14 in [102], [103], [202] and [203], each `L (x,y,z) MOVING_TRIG_HIRED <car> <radius>` on a `FUTURECAR` the job drives with `DUMMYON`, radius 1 in Liberty City and 0 elsewhere. It names no line. Where the job also sends the car with `SENDTO`, the trigger stands on the car's destination, beside the `DUM_MISSION_TRIG` that fires there ([102]'s Fu Ming job: `133` and `134` at (229,75) on car 131). Only [102]'s `510 ENABLE 133` `ENABLE`s one; [103]'s 1080, 1090 and 1100 and [202]'s 23630 are only `DISABLE`d, and the rest are never named. AmiGTA1 sends the car to the trigger's block once he is within its radius of the car, and stops. Open: whether it starts armed, what sets it off, and what it does.
  - **Overlays:** [103] staged as `sendto_swap.probe`'s parked set without the `SENDTO`, the lines in `tools/dosprobe/scripts/moving_trig_hired.probe`'s header. The player stands at (12,106). A trigger on his block runs `PARKED_ON 225` at (17,99), `ENABLE`s three `DUM_MISSION_TRIG` sensors on 225 (D at (14,106) pays 1, S2 at (14,113) 10, S3 at (8,100) 100), then `DUMMYON 225`, and pays 1,000. As traffic, 225 (the white stretch car) goes west, then south in the far lane past him, through D and S2; it never reaches S3. A `MOVING_TRIG_HIRED` on 225 stands on S3:
    - `mth6_stock` and `mth6_enabled`: radius 6, never `ENABLE`d, or `ENABLE`d before `DUMMYON`.
    - `mth_stock` and `mth_enabled`: the same with radius 2, which the car never comes within of him (it passes in the far lane, about three blocks off).
    - `mth_reach`: two, both `ENABLE`d: A at (40,140), far from everything, radius 5; B at (15,113) on the car's route south of S2, out of his reach, radius 1.
  - **Probe:** `moving_trig_hired.probe`: frames every 500 ms, a RAM dump every second from 14 to 45 s and every 5 s to 79 s, scores from `gta8.py peds`, the trigger's record found in the dumps by its block and radius bytes. Nobody touches a key.
  - **Measured (2026-12-11):**
    - **The record:** state at +0 (1 armed, 3 started), type 0x16 at +4, a car handle at +8, -1 at +0xc, the block at +0x10 to +0x12 and the radius at +0x13.
    - **It starts armed with no car, and `ENABLE` gives it one.** Never `ENABLE`d, its +8 reads -1 to the end, it stays armed, and nothing differs from a run without it. `ENABLE`d after `PARKED_ON`, +8 reads 180, the car's handle, which the sensors on 225 also hold.
    - **He sets it off by coming within its radius of the car, wherever its own place is.** In `mth_reach`, A went from 1 to 3 between 16 and 17 s as the car passed him; B stayed armed though the car drove through its square (S2 beside it paid at about 23 s). With radius 2 it stayed armed, and every frame matched the never-`ENABLE`d run.
    - **It fires once and stays started** (3 to 79 s), starting no line.
    - **The car is not sent to its place.** In every run it drove on through D and S2 and never reached S3 or A's (40,140). Once it fired, the car was about half a second behind (D paid between 19 and 20 s against 17 and 18 s) and the rest of the traffic changed: every frame from 16.5 s on differs from the never-`ENABLE`d run's. What it did to the car beyond that is not decoded.
  - **So:** of the 14 stock ones only [102]'s 133 acts, firing once as he comes within a block of Fu Ming's car, which is already on its way to that very place.
  - **Guessed, not measured:** he counts on foot or in a car, by his block; it waits while he drives the car, or once the car is gone; an `ENABLE` before its car is made gives it none (every stock one is `ENABLE`d after); a second `ENABLE` re-arms it (AmiGTA1); the kill link (`SET_KILLTRIG`) works as on any trigger.
  - **ppc-sim:** `TYPE_MOVING_TRIG_HIRED` in `Vm::scan_triggers` and `Vm::fire`; `Op::Enable` binds its car. VM tests `*moving_trig_hired*`; synthetic `an_enabled_moving_trig_hired_fires_as_its_car_passes_him_and_the_car_drives_on`.

- [x] **MOVING_TRIG**
  - 8 uses, all written `L (0,0,0) MOVING_TRIG <car> <radius> 4`. [103]'s 1770 to 1800 (radius 1) are on the four TV vans of the "TV crew" job (briefs 2277 to 2281), and [203]'s 13090 to 13120 (radius 0) are on the four cars of its destroy job. Each van or car is a `FUTURECAR` the job drives with `DUMMYON`. None is ever `ENABLE`d; [103]'s cleanup `DISABLE`s its four. The third number is always 4, and both sections have a command line 4 (`4 CRANE …`). AmiGTA1 has it do nothing. Open: whether it starts armed with its car, so that a van could react as he comes near; what the third number is; what it does.
  - **Overlays:** `moving_trig_hired.probe`'s [103] staging with its `MOVING_TRIG_HIRED` swapped for a stock-shaped `31995 (0,0,0) MOVING_TRIG 225 6 4`. Radius 6 keeps car 225's pass south of him in reach. The lines are in `tools/dosprobe/scripts/moving_trig.probe`'s header.
    - `mt6_stock`: never `ENABLE`d.
    - `mt6_enab`: `ENABLE`d after `PARKED_ON`.
    - `mt6_line`: `ENABLE`d, with third number 31940, a line that pays 10,000.
    - The control is `mth6_stock`.
  - **Probe:** `moving_trig.probe`, timed as `moving_trig_hired.probe`. The record was found in the dumps by type 0x0b at +4 and its block and radius bytes. Frames were compared with `cmp`. Nobody touches a key.
  - **Measured (2026-12-11):**
    - **The record is `MOVING_TRIG_HIRED`'s, type 0x0b:** state at +0, the car's handle at +8, and the third number at +0xc (4, or 31940).
    - **It starts armed with no car,** and +8 reads -1 to the end unless `ENABLE`d. `ENABLE`d after `PARKED_ON`, +8 reads 180, the car's handle.
    - **Never `ENABLE`d, it does nothing:** every frame of `mt6_stock` matches `mth6_stock` byte for byte, and the scores match (D at 18 s, S2 at 23 s).
    - **`ENABLE`d, it is `MOVING_TRIG_HIRED`:** it went from 1 to 3 between 15 and 16 s as the car passed him, and stayed started. Every frame of `mt6_enab` matches `mth6_enabled` byte for byte. The car was delayed in the same way, D paying at 19 s.
    - **The third number is not a line:** `mt6_line` fired at the same time and never paid 10,000. It does change what happens to the car, though. Its frames part from `mt6_enab`'s at 17.5 s, and S2 paid a second sooner (22 s). Not decoded: with 4, the only stock value, the run plays as `MOVING_TRIG_HIRED`'s.
  - **So:** none of the eight stock ones ever acts, because none is `ENABLE`d. The vans and cars do not react to him.
  - **Guessed, not measured:** as for `MOVING_TRIG_HIRED`, which this is frame for frame. He counts on foot or in a car. It waits while he drives the car, or once the car is gone. An `ENABLE` before its car is made gives it none. A second `ENABLE` re-arms it.
  - **ppc-sim:** `TYPE_MOVING_TRIG` shares `TYPE_MOVING_TRIG_HIRED`'s load, `ENABLE`, check and case in `Vm`; the third number is kept but unused. VM tests `*moving_trig_*` (not `_hired`); synthetic `a_moving_trig_never_enabled_does_nothing_as_its_car_passes_him`.

- [x] **CORRECT_MOD_TRIG**
  - 2 uses: [102]'s `3270 (192,89,5) CORRECT_MOD_TRIG 5062 1 4` (`ENABLE`d at 5016 once he is in a model 4) and [203]'s `14030 (68,197,4) CORRECT_MOD_TRIG 24080 1 22`. [203]'s job `ENABLE`s it at 24073 while he drives a model 22, and `DISABLE`s it at 24077 when he gets out, then loops back to 24070. Each line opens by `DISABLE`-ing its own trigger. AmiGTA1 has the trigger go firing when he drives any car into its square. It starts its line only once the car he drives is the model its third number names. So a wrong car leaves it waiting for the right model anywhere. Open: does it start armed? Is that latch the original's? Do `DISABLE` and `ENABLE` clear it?
  - **Overlays:** the runway map with a custom [1], written out in the header of `tools/dosprobe/scripts/correct_mod_trig.probe`. He stands beside a parked model 4. Four `CORRECT_MOD_TRIG`s share its square. 20 and 21 want model 4, and 22 and 23 want model M. 20 is never `ENABLE`d. A `TRIGGER` nine blocks east `DISABLE`s and `ENABLE`s 23.
    - `ppc-modout`: M = 22.
    - `ppc-modrc`: M = 47, the model car. After re-arming 23, the same line runs `START_MODEL`, so he drives the model car there, outside the square.
  - **Probe:** `correct_mod_trig.probe`. He gets in at 17 s and drives east to the far `TRIGGER`. RAM dumps were taken before he gets in, once he sits in the car, and at the far square. The records were found by line and model at +8 and +0xc, block and radius at +0x10. Type 0x0f is at +4.
  - **Measured (2026-12-11):**
    - **It starts armed:** all four read 1 before he gets in, 20 included. 20 then fired like 21, though it was never `ENABLE`d.
    - **The right car fires it:** in the model 4, 20 and 21 started their lines, which disabled them (4).
    - **The wrong car latches it:** 22 and 23 read 0 (firing) in the model 4, and 22 still read 0 after he drove nine blocks off.
    - **`DISABLE` then `ENABLE` clears the latch:** 23 read 1 again.
    - **The latch fires out of the square:** in `ppc-modrc`, once he drove the model car at the far square, 22 started its line (4). The re-armed 23 stayed at 1.
  - **Guessed, not measured:** on foot it does nothing, armed or latched. AmiGTA1 has it check his car, and the probe never left the car. The kill link (`SET_KILLTRIG`) works as on any trigger.
  - **ppc-sim:** `TYPE_CORRECT_MOD_TRIG` in `Vm::scan_triggers` and `Vm::fire`. The loader keeps the model in `Trigger::arg` and starts it armed. The latch is the trigger's own firing state, so a save keeps it. VM tests `*correct_mod_trig*`.

- [x] **DUM_PED_BLOCK_TRIG**
  - 3 uses, all in [103], each `L (x,y,z) DUM_PED_BLOCK_TRIG <line> <radius> <man>`. `747 (160,209,4) DUM_PED_BLOCK_TRIG 2440 2 741` is the bomb race (FXT 2217, "Let's race, flyboy! The bomb trigger is in Sunview…"). He sits frozen in stolen car 730, and `2186 PED_SENDTO 747 -1 0 741 0` sends man 741 to the block. Line 2440 is `EXPLODE_CAR 730 2460`, the fail branch. No line `ENABLE`s 747; only `29132 DISABLE 747` names it. 9550 and 9560, on man 9500, are a patrol, `ENABLE`d at 31035 and 31036 after `31001 PED_ON 9500`. Each line `DISABLE`s its own trigger and sends him to the next waypoint. AmiGTA1 fires one when its man is within its radius of its block, and arms none at load, which would leave the bomb race's fail branch dead. The owner did not know. Open: does it start armed, and where is the square's edge?
  - **Overlay:** `tools/dosprobe/dum_ped_block_trig_scenarios.py` on the `camera_runway` map, the player on foot at (72,128). A trigger on his block makes two men of type 0, as the patrol's 9500 is made (`PED_ON … 0 0 0 0`): P1 at (66,124) and P2 at (66,132). It `ENABLE`s E only and walks both 12 blocks west at `SET_PED_SPEED` 2, each through a trigger of radius 2 at (60,y). U, on P1, is never `ENABLE`d and pays 1,000. E, on P2, pays 10,000. Each line `DISABLE`s its own trigger.
  - **Probe:** `tools/dosprobe/scripts/dum_ped_block_trig.probe`. Nobody touches a key. It takes a dump and a frame every 250 ms from 12 to 18 s, then every 500 ms to 40 s. Score and the men's places come from `gta8.py peds`.
  - **Measured (2026-12-11):**
    - **It starts armed:** U paid as E did, though it was never `ENABLE`d. So [103]'s 747 blows up the car.
    - **The edge is two blocks from its block, counted from the man's block:** at 17.75 s both men stood at x 63.03 and 63.07 (block 63), score 0. At 18 s they stood at 62.85 and 62.88 (block 62), score 11,000. Both fired on the frame their blocks came within 2 of block 60.
    - The men walked 0.73 blocks a second (from 66.50 at 13 s to 54.10 at 30 s), as type 25 in mode 4.
  - **Guessed, not measured:**
    - A man not made yet, or dead, never fires it (AmiGTA1). [103] ends the race with `DESTROY 741` anyway.
    - A seated man counts from his car's block (AmiGTA1's `live_pos`).
    - The y edge is the same as the x edge, z is not looked at, and the kill link (`SET_KILLTRIG`) works as on any trigger.
  - **ppc-sim:** `TYPE_DUM_PED_BLOCK_TRIG` in `Vm::scan_triggers` and `Vm::fire`. The loader keeps the man's label in `Trigger::arg` and starts it armed. `Vm::watched_ped_block` gives his block. VM tests `*dum_ped_block_trig*`; synthetic `a_dum_ped_block_trig_fires_as_its_man_walks_onto_its_square_enabled_or_not`.

- [x] **PEDCAR_TRIG** (no probe)
  - 2 uses, each `L (0,0,0) PEDCAR_TRIG <line> <man> <car>`. [102]'s `280 PEDCAR_TRIG 1500 165 162`: `1475 PED_ON 165`, `1477 ENABLE 280`, `1490 CHANGE_PED_TYPE 165 0 -1 2 162`, then the job polls `1491 IS_PED_IN_CAR` and drives off with `1495 DUMMY_DRIVE_ON 162`. Line 1500 `DISABLE`s 280, waits 3 frames, blows up car 162 and ends the mission (35,000). [203]'s `1040 PEDCAR_TRIG 1170 1020 1000` is "Vice is Painless": `1133 ENABLE 1040`, the Rasta (1020) walks over, and `1160 CHANGE_PED_TYPE 1020 -1 -1 2 1000` sends him into the bombed car. Line 1170 is the only way to `1190 EXPLODE_CAR 1000 … 20000` and `MISSION_END`.
  - **Why no probe:** both stock ones are `ENABLE`d before their man can get in, and he gets in only when `CHANGE_PED_TYPE` 2 sends him. Its starting state, and whether a passenger counts, do not show in any stock job.
  - **Guessed, not measured (AmiGTA1's `watch_tick`):**
    - It fires when the man sits in the car and starts its line as `TRIGGER` does. A line ending on `-1` re-arms it, and the kill link (`SET_KILLTRIG`) works as on any trigger.
    - It starts disabled.
    - It fires on the frame he is seated. AmiGTA1 also seats a type-2 man it finds beside the car; ppc-sim's own type-2 boarding does that.
    - A passenger counts (AmiGTA1 has one "in a car" flag for both).
  - **ppc-sim:** `TYPE_PEDCAR_TRIG` in `Vm::scan_triggers` and `Vm::fire`. The loader keeps the man in `Trigger::arg` and starts it disabled. `Vm::pedcar_seated` reads the car from the declaration's third number. VM tests `*pedcar_trig*`; synthetic `a_pedcar_trig_fires_once_its_man_boards_its_car_and_survives_a_checkpoint`.

- [x] **CARSTUCK_TRIG**
  - 5 uses, all in Vice City, each `L (0,0,0) CARSTUCK_TRIG <line> <car>` on a `FUTURECAR` that the job drives with `DUMMYON`/`SENDTO`: [202]'s 23610 (car 175, the courier the first job sends to `DUM_MISSION_TRIG 179`), 23620 and 23631, and [203]'s 2190 and 15191. Three sit beside a `CARWAIT_TRIG` on the same car. The job `ENABLE`s it as the drive starts. Its line `DISABLE`s it and has the driver get out early (`GET_DRIVER_INFO`, `PED_OUT_OF_CAR`), as he would on arrival. AmiGTA1 plays it as `CARWAIT_TRIG` (still on screen for more than 64 ticks) with its car on a block with no road arrows. Open: is "off the road" the original's rule, or does a sent car held on the road count? Does it start armed?
  - **Overlays:** [103] staged as `carwait.probe`, written out in the header of `tools/dosprobe/scripts/carstuck.probe`. Each trigger disables itself and pays its own digit:
    - SF: on 31980, parked on grass at (12,104), pays 100.
    - SB: on 225, sent to D and held on the road behind three parked cars that shut it, pays 1,000.
    - SR: on 31982, one of those parked cars, standing on the road, pays 10,000.
    - U: on 31980, never `ENABLE`d, pays 100,000.
    - D: the destination's `DUM_MISSION_TRIG`, pays 1.
    - Three runs: `carstuck` (blockers at y=105), `carstuck_low` (blockers at y=108, D moved to (14,112)) and `carstuck_east` (the same, with the player at (16,106), so the held car stands mid-view). In the first two, the held car stopped at the edge of the screen.
  - **Probe:** `carstuck.probe`, timed as `carwait.probe`. The records were found by line at +8: 0x1d bytes each, type 0x20 at +4. Nobody touches a key.
  - **Measured (2026-12-11), the same in all three runs:**
    - **Off the road it counts:** SF's count, a byte at +0x17, read 34, then 57, then 65 (0x41), and it fired between 16 and 17 s. That is 2.5 to 3 s after its `ENABLE`, as `CARWAIT_TRIG`.
    - **On the road nothing counts:** SR (parked) and SB (sent, held still and fully on screen from 30 s to the end in `carstuck_east`) kept +0x17 at 0 to the end. D never paid, so the blockers held.
    - **Never `ENABLE`d, it has no car:** U read state 1 with -1 at +0xc to the end. `ENABLE` gives the record its car's handle at +0xc (180, 181, 183) and sets state 0.
  - **Guessed, not measured:** his being at its wheel stops it, and a wreck counts as still (AmiGTA1's `car_still`); off screen it does not count (measured for `CARWAIT_TRIG`); a frame on the road starts the count again; the kill link (`SET_KILLTRIG`) works as on any trigger.
  - **ppc-sim:** `TYPE_CARSTUCK_TRIG` (32) shares `CARWAIT_TRIG`'s check in `Vm::scan_triggers`, plus `ScriptWorld::car_off_road` (no nav arrows on the car's block). It is loaded disarmed with its car, which plays as the original's armed-with-no-car. VM tests `*carstuck_trig*`; synthetic `a_carstuck_trig_fires_for_a_car_standing_off_the_road_and_not_on_it`.

- [x] **TARGET_SCORE**
  - One per city (`555 1 (0,0,0) TARGET_SCORE 1000000 0` in [1]; 2,000,000 to 5,000,000 in the others). AmiGTA1 names the kind and never reads it. `MISSION_VM.md` said the level's target came from the career data and ended every process once met. Open: what the declaration does, and what ends a level.
  - **Overlays:** `tools/dosprobe/target_score_scenarios.py` stages [1] with a `TRIGGER` on his start block (105,119) whose line waits 100 frames, pays 10,000, waits 200 and pays 3 (`-1`, so it fires again while he stands there). `target_score_low` cuts 555 to 7,001; `target_score_stock` keeps 1,000,000; `target_score_career` keeps it and cuts `PLAYER_A.DAT` +0x009 (100,000 as shipped) to 5,000. `target_score_big` pays 1,100,000 instead; `target_score_big_nocheck` does that with `8011 SCORE_CHECK 1000000 0 8010` blanked.
  - **Probe:** `tools/dosprobe/scripts/target_score.probe`: he stands still; a frame a second and a dump every 3 s, 11–45 s. Score from `gta8.py peds`.
  - **Measured (2026-12-05):**
    - **Neither target acts.** Low, stock and career ran alike: 10,000 at 18 s, 10,003 at 27 s, 20,003, 20,006, 30,006 at 45 s, the running line paying on past 7,001 and 5,000 and the trigger firing again. The frames differ only in traffic.
    - **The declaration is kept:** its value is at 0x920614 from the load (7,001 in `low`, 1,000,000 in `stock`), after `22 02 00 00 23 02 00 00 0b 00 00 00 04 00 00 00 07 00 00 00`. Nothing seen reads it.
    - **The career's +0x009 is in memory at 0x3f7c95** (100,000, or 5,000 in `career`). ppc-formats' career reader calls it the multiplayer target, next to the frag limit.
    - **The script ends the level:** in `big`, past 1,000,000, the 3 was still paid and the trigger never fired again: `8011 SCORE_CHECK` went to `8111 RESET` (which disables the unflagged trigger), mobile brief 1136 and `8130 RED_ARROW 304`. In `big_nocheck` the score climbed to 3,300,006 and nothing happened.
  - **Not found:** any use of the declaration's value, such as a menu showing it. The engine's per-command target check (0xea550) is taken to be the network game's; multiplayer is not probed.

- [x] **Gang roles: how the gunmen fire (M7)**
  - What AmiGTA1's gunman routine (`gta_peds.c:1301`, ported in `Peds::script_brain`) has that the original was never seen to do: the standing kind's pair of shots, its first shot, the aim's misses, and the rule that a gunman holds fire off the screen. The types, modes and scores are settled above (CHANGE_PED_TYPE numbering and score); the flamethrower's cadences in PED_WEAPON. Earlier, `gang_roles.probe` filmed the stock NYC level and saw no gunman; it is replaced.
  - **The owner (2026-12-12):** the closing kind (8, 24–26) does what AmiGTA1 has, running in, a shot about every 9 s from afar, then about every 0.7 s close in; not probed.
  - **Overlays:** `cargo run -p ppc-tool -- probe-overlay gang_fire_<type> --out tools/dosprobe/build/overlays/gang_fire_<type>`: an open road, the player at (127,129) facing east, and one gunman of that type 2.5 blocks east with the default pistol and the player as his goal. `gang_fire_offscreen`: the player faces north and a type-23 gunman stands 2.5 blocks north of him, outside the view (about 1.85 blocks up and down at rest) though nearer than the 2.5 blocks east from which the others fire. Each gunman is made 70 frames (3 s) after the level starts. A first try made them at the start, while the view still shows the whole arena zooming in, and they fired at once. `gang_fire_<type>_<e|n><tenths>` puts him that many tenths of a block east or north instead (`_e25` is the default). `gang_fire_peds_<type>[_<delay>]`: the gunman at (128.75,128.5) fires west at six script men (type 0) made one after another 2.5 blocks off at (126.25,128.5), each given to him as his goal by `CHANGE_PED_TYPE` once the last is dead and each paying his own digit of the score; the player watches from a block south, so the run outlives a hit.
  - **Probes:** `tools/dosprobe/scripts/gang_fire.probe` (21, 22, 23 and the moved gunmen: booted with `suckmyrocket`), `gang_fire_offscreen.probe` (no cheat) and `gang_fire_long.probe` (`gang_fire_peds_<type>`, 84 s of frames, a dump every 10 s). Frames every game frame (43 ms), read with `tools/dosprobe/analyze_gunfire.py`: a pistol bullet is a 2×2 block of (243,243,243), about 26 screen px a frame, drawn on most frames. `--target X,Y` measures the misses at a man other than the player (185,92 for `gang_fire_peds_*`); a shot that hits him stops short, one that misses flies its full life. Every run with the player as target ends at his first hit: he dies whatever his armour (the armour icon stays up to the end), and with no hospital release location in the overlay GTA8.EXE then quits (`Error 174.219`). No cheat makes him proof against bullets, and the overlay's hospital is not usable (`combat_wasted_latch`, above).
  - **Measured (2026-12-12):**

    | Run | Shots (first seen) | Miss at the player (screen px, 108 a block) | Ends |
    | --- | --- | --- | --- |
    | `gang_fire_21` | 18.94, +15 frames, +50, +14.3 | 20 south, 20 south, 26 north, 2 | the fourth kills |
    | `gang_fire_22` | 18.94, +15, +50, +14.3 | 10 south, 10 south, 13 north, 2 | the fourth kills |
    | `gang_fire_23` | 18.90 | 2 | the first kills; a second 15 frames later |
    | `gang_fire_offscreen` | 16.11, +15 | 2, from the top edge | the first kills |
    | `gang_fire_21_e35`, `_e40`, `_n30` | as `gang_fire_21` | as `gang_fire_21` | the fourth kills |
    | `gang_fire_21_e43`, `_e46`, `_22_e46`, `_23_e55`, `_23_e65`, `_21_n35` | none in 27 s | | he lives |
    | `gang_fire_peds_21` (and `_81`, made 11 frames later), `_long` | pairs as above; 60 shots | 24 south (S), 23 north (N), true (H): SSNH SSNN SSHN SSNN SSNN SSNN HSNN SSNN SSNN SSHN SSNN SSNN SSNN HSNN SSNN | a man dies at each H |
    | `gang_fire_peds_22`, `_long` | as above; 60 shots | 12 south, 11 north, true: SSNH fifteen times | a man dies at each H while there are men |

    - **The standing kind fires pairs:** the second shot 15 frames (642 ms) after the first and the next pair 50 frames (2.14 s) after that, a pair every 65 frames, as AmiGTA1 has it; and he fires the first the moment he is made.
    - **The aim at a man on foot:** the side of the miss changes with every pair of shots, the first pair turned back (south of a man west of the gunman). Some shots are true instead: with 4 px of miss (22) every 4th, the second of every other pair; with 8 px (21) the 4th, the 11th and then every 14th (25, 39, 53). The order went on unchanged when no man was left to hit (22), and was the same with the gunman made 11 frames later (21). AmiGTA1 turns every other shot each way and aims true once in 12 (8 px) or 7 (4 px). No one counter and limit gives both kinds' times; the rule behind 21's was not found. Type 23 never misses. The misses come to about 4 and 2 heading steps of 256 from 2.5 blocks, nearer than AmiGTA1's rounding up (5 and 3).
    - **The original's men are small marks:** type 22's bullets passed 10 screen px (about 3 world px of 32 a block) from the player's centre and missed, and 11 px from a script man's. ppc-sim's player was 7 px each way against others' shots; he is now 2 (`weapons::PLAYER_BULLET_PX`, the owner's call), his six-pixel body kept for blasts and flames; its peds are 3 (`Peds::hit_segment`).
    - **How far off he fires:** from 3.5 and 4 blocks east and 3 north, never (in 27 s) from 4.3 or more east or 3.5 north. The view at rest reaches about 2.96 blocks across and 1.85 up and down, so he fires from out of it: `gang_fire_offscreen`'s gunman, 2.5 blocks north, shot the player dead at once. Both edges fit the view and some 1.15–1.35 blocks more. A pistol bullet lives about 4.3 blocks.
  - **Guesses:** the aim's order is shared by every gunman, of both miss sizes (AmiGTA1 shares its counter); the closing kind misses in the same order; the box is fixed, though the original's view grows with speed.
  - **ppc-sim:** `peds::gang_aim_side` holds the order, counted by `Peds::gang_aim` (wrapping at 39, back 28, where both orders repeat; AmiGTA1's `gang_side` is kept, unused, for the save layout); the counts are named (`GANG_PAIR_GAP`, `GANG_PAIR_COOL`, `GANG_CLOSE_NEAR_COOL`, `GANG_CLOSE_FAR_COOL`, `GANG_REAPPEAR_WAIT`). The miss keeps AmiGTA1's rounding up, so that it passes a man by at least the miss, as the original's aim point does. "On screen" is `GANG_REACH_X`/`_Y`, ±135 by ±99 world px (about 4.2 by 3.1 blocks), where AmiGTA1 had ±190 by ±120. Unit tests `a_standing_gunman_fires_pairs_and_misses_as_gta8_did`, `the_gunmens_aim_runs_in_gta8s_order`, `a_standing_gunman_fires_from_4_blocks_east_or_3_north_and_no_further`, `a_bullet_hits_the_player_on_foot_only_near_his_centre`.
  - **Open:** whether two gunmen share one order.

- [x] **Ped anti-pileup departures comparison**
  - Compare AmiGTA1's four anti-bunching departures against `GTA8.EXE` street behaviour: spread corner targets across pavement, ped-ped separation/relax pass, no resting near corners, and per-ped coin flip at T-junctions (`IMPLEMENTATION_PLAN.md` decision log, `docs/PARITY.md`).
  - **Probe:** `tools/dosprobe/scripts/ped_anti_pileup.probe` and `tools/dosprobe/analyze_peds.py`. The player stands at `(159,66,4)` on the original NYC map. A mission overlay changes only the spawn. At 150,000 cycles, the analyzer reads the first 15 actor slots every 43 ms from DOSBox-X physical page `0x69a000` and filters for ordinary on-foot civilians. Coordinates are 22-bit fractions of a block. The page address is specific to this DOSBox-X and Director's Cut setup.
  - **Corner targets.** DOS places the target 32 world pixels to the chosen side and adds a forward offset from a shared four-step cycle (5, 13, 20, 0 px). The 1,500-sample run recorded four corner assignments along the sidewalk at y=62, all 32 px sideways, with 5 or 20 px forward. The earlier run independently captured the same offsets. AmiGTA1 draws a forward offset from 0–20 px and an additional lateral offset from −10 to +10 px.
  - **Separation.** The DOS run recorded 28 same-height pavement pair samples closer than 4 px, with a minimum of 0.99 px at `ped_1471` (slots 1 and 5). DOS performs only local contact checks during individual updates without a global post-move separation pass. AmiGTA1 adds crowd steering and a post-move pass that pushes overlapping pairs apart.
  - **Resting.** The original's gait cycle selects a timed rest on step 20 without checking pavement ahead, and its corner check skips walkers already resting. AmiGTA1 substitutes a short walk when the pavement ends within its 24 px look-ahead.
  - **Two open exits.** DOS alternates the side on successive choices using a shared level-wide toggle. The y=62 capture shows three left choices and one right when both lateral probes land on pavement. The capture samples nearby actors, while the shared toggle also advances at other corners. AmiGTA1 uses an independent coin flip for each decision.
  - **Status:** Compared all four. Keep the port's current crowd behaviour. The synthetic `nobody_spins_on_the_spot` check and `oracle_walk_scripts` pass.

  Reproduce the 1,500-sample run from the repository root.

  ```sh
  python3 tools/dosprobe/level_overlay.py --section 1 --player 159,66,4 --out /tmp/ped-corner-overlay
  python3 tools/dosprobe/analyze_peds.py prepare /tmp/ped-corner.probe
  python3 tools/dosprobe/run.py --cycles 150000 --timeout 240 --overlay /tmp/ped-corner-overlay --script /tmp/ped-corner.probe --out /tmp/ped-corner --run-name ped_corner
  python3 tools/dosprobe/analyze_peds.py measure /tmp/ped-corner
  ```

- [x] **Cheats (for M8)**
  - **Method.** Compared [AmiGTA1](https://github.com/angree/AmiGTA1)'s `native/gta_career.c` cheat list against character-menu probes in DOSBox-X (Director's Cut, London 1969, and London 1961) and data-segment string tables. Name matching is exact and case-sensitive, including spaces. Representative names were entered through the character menu under DOSBox-X and checked against default-name controls using the chapter menu, HUD and RAM.
  - **Director's Cut.** All 16 AmiGTA1 names are present. London 1969 and 1961 share a 21-name table. Of the 16 Director's Cut names, only `super well` is also in the London table.

  | Effect | Director's Cut | London 1969 and 1961 |
  | --- | --- | --- |
  | Unlock chapters for the selected character | `nineinarow`, `super well`, `itsgallus` | `flashmotor`, `super well`, `travelcard` |
  | Endless lives (signed byte `-1` instead of `4`) | `6031769`, `itstantrum` | `6661970`, `haveagoflower` |
  | Disable police | `iamthelaw`, `stevesmates` | `iamfilth`, `tithead` |
  | Keypad `*` gives 99 rounds for each of the four guns | `callmenigel`, `buckfast` | `deathtoall`, `asawindow` |
  | Enable debug keys, including the keypad ammo shortcut | `porkcharsui` | `pieandmash` |
  | Mark cutscenes as seen, enabling Space at chapter select | `Heart of Gold` | `ohmatron` |
  | Set the special language override to 99 or clear it to `-1` | `iamgarypenn`, `iamnotgarypenn` | `tourettes`, `notourettes` |
  | Start with multiplier ×10 | `hate machine` | `iamgod` |
  | Start with 999,999,999 points | `itcouldbeyou` | `averyrichman` |
  | Start with 99 rounds per gun, armor 3 and a jail card | `suckmyrocket` | `uaintnuffin` |

  - **London extras.** `psychadelic` cycles vehicle remaps through 0–12. `silence` sets one digital sample channel's initial volume to 0 (normally 90). `driveby` sets the drive-by flag used by the two side-fire paths. `rommel` combines drive-by, cycling remaps, debug keys, chapter unlock and cutscenes seen. `herc` adds silence, endless lives, no police, ×10 and 999,999,999 points to that bundle. Its debug flag makes keypad `*` work. The direct starting loadout remains a separate cheat. The 1961 mission pack exposes only one single-player chapter.
  - **Language assets.** `iamgarypenn` selects `SPECIAL.FXT`. London 1969's `tourettes` selects `UK/SPEUK.FXT`, byte-identical to `SPECIAL.FXT` in the local archive. The native 1961 executable requests `UK/SPEUKE.FXT`, which is absent from that archive. Implement the language override with the actual edition assets.
  - **Observed checks.** In Director's Cut, `buckfast` and `callmenigel` filled all four ammo slots after keypad `*`. The default name, `BUCKFAST` and `buckfastx` left them empty. The chapter screen showed all three cities with `nineinarow` and the Space cutscene prompt with `Heart of Gold`. HUD and RAM confirmed the start values above. In both London packs, `asawindow` filled all four ammo slots with keypad `*`, the default name and `buckfast` left them empty, and `uaintnuffin` granted the starting loadout. In 1969, `flashmotor` exposed all four chapters, `ohmatron` added the Space prompt, and RAM confirmed the combination flags in `rommel` and `herc`.
  - **M8 scope.** The edition can select the table. The current unconditional ammo shortcut belongs behind the keypad and debug flags once name entry is wired up.

  Generate a probe at the repository root. Omit `--name` for a default-name control. Use `dc` with `GTA8.EXE` or `london61` with `Gta24_61.exe` for the other editions. The runner mounts the corresponding CD image.

  ```sh
  python3 tools/dosprobe/cheat_name.py london69 /tmp/asawindow.probe --name asawindow
  python3 tools/dosprobe/run.py --exe gta8_uk.exe --cycles 150000 --script /tmp/asawindow.probe --out /tmp/asawindow --png
  ```

### DUMMY_DRIVE_ON (GTA8.EXE)

On the `ped_back` probe arena, leave parked car 1 at (128,128,4) and the
player on foot. Spawn pedestrian 20 at (8352,8224,256), remap 147, and a
stationary bystander 21 at (8224,8238,256), remap 148. After both
`PED_ON`s, run `CHANGE_PED_TYPE 20 0 -1 2 1`, `DUMMY_DRIVE_ON 1 0 -1 0 10`,
then test each pedestrian with `IS_PED_IN_CAR`, paying 100 for 20 and
1,000 for 21. Use the four menu taps from `ped_back.probe`, no further
input, 150,000 cycles. Read the score and remaps with `gta8.py peds`.

- At 13.3 s the score was zero and 20 was walking (mode 4). At 14 s he
  was in mode 7 about 21 original pixels from the car centre. By 15 s
  the score was 110. The nearer bystander stayed in mode 3. Omitting
  the type change left the score at zero through 28 s.
- Polling `IS_PED_IN_CAR` in place of opcode 83 paid 100 by 14 s.
  A second consecutive opcode 83 could also complete and pay again.
- A separate `CAR_ON` at (128,129,4) paid 1 and `GET_DRIVER_INFO` paid 2.
  Opcode 83 on that car left the score at 3 through 28 s. An unmade
  FUTURECAR with distinct paid success and failure markers reached neither.

### Park benches (GTA8.EXE)

Style object 8 (`32×16×8`, 13 frames, weight 2, status 0): 40 in San
Andreas, 72 in Miami, none in New York. The `bench` overlay has three in
the way of a Bulldog (`bench_drive.probe`: crossways, lengthways,
crossways, three blocks apart) and one in the way of the player
(`bench_walk.probe`). Captures 86 ms apart. A control drive had the three
benches moved off the road; the car's speed is read off the pavement grid.

- **A car is slowed, not stopped.** At full throttle both drives are the
  same up to the first bench (0.38 blocks a capture at the tenth). The
  control goes on to 0.61 by the twentieth; through the benches the car
  stays between about 0.25 and 0.35.
- **The bench** rolls over (legs in view in the first capture after the
  hit), goes under the car turning anticlockwise at a steady rate, about
  340° in eight captures, and comes out behind it. The first two came to
  rest 0.65 and 1 block further on.
- **It does not break.** Every bench ended upright (frame 0). Backing over
  one at rest knocked it the same way again. Frames 7–12 (in pieces) were
  not seen; what plays them is not known.
- **A walker** goes straight through, at his usual pace, and the bench does
  not move.

`ppc_sim::benches` follows this, except that its benches turn half as far
(about 170° in the same time): the owner's call. A knock costs a third of the car's speed
and a bench under it a 32nd a tick: fitted, and within half a block
of the original over the whole drive. Not measured: other vehicles (the
same loss is used for all), hits off centre (the bench turns the way it was
struck), shots and blasts (they do nothing to it).

## Police spawning (cop cars)

- [x] **Where cop cars come from, and when**
  - **Probe scripts:** `ppc-tool probe-overlay police_find` + `tools/dosprobe/scripts/police_find.probe` (P0, arena: finds the RAM); `tools/dosprobe/police_scenarios.py` (NYC section [1], the player at a chosen block, `INC_HEADS` after 700 frames) + `tools/dosprobe/analyze_cops.py calibrate|pages|prepare|measure` (dense dumps every 171 ms); `gta8.py cars`. All `--cycles 150000`.
  - **RAM:** the cars are `225` records of `0x295` bytes at data `0x144168`, in declaration order then the fleet's (a pointer table at `0x1c9d4c`, 12 bytes an entry). Model `u16` at `+0x22`, centre x/y `i32` (block = `1<<22`) at `+0x23c`/`+0x240`, heading `i16` at `+0x74` (`0` south, `256` east). Slots `0..109` are the map's parked cars; the fleet follows. The wanted heads are an `i32` at data `0x3ba5c4` (physical `0x3bd5c4`). Where the pool sits in physical memory differs by level (arena `0x7f8000`, NYC `0x840000`): `analyze_cops.py calibrate`/`pages` read it from a whole-RAM dump.
  - **Measured (NYC, player on foot or in a car, 25 blocks from police station 4):**
    - **`21` model-4 cars stand on the map from the first frame**, one at the first node of each of the map's `21` `0xff` patrol routes (slots `204..224`), wherever the player is (`4` to `180` blocks away). None moved in the `21` s before the crime: they are parked, not patrolling.
    - **A wanted level sends the nearest ones at once**: `0.0..0.2` s after the heads rise, the cars at `7`, `15`, `32` and `60` blocks started moving (four heads, `INC_HEADS 9`); with the player far off (`199,9`, nearest patrol `36` blocks) three started at `0.2` s and a fourth, `106` blocks away, at `1.2` s. Two heads (`INC_HEADS 1`) sent two: one at `0.2` s, one `10` s later.
    - **No cop car was added** in `100+` s at two or four heads, on foot or in a car. The chasers are the pre-placed patrols; there is no countdown before the first.
    - Fleet traffic appears `4` blocks off his screen (just beyond the top edge) and never as model 4.
  - **Not measured:** reinforcements when the patrols run out or are wrecked; the original's heat-to-heads rule (one `INC_HEADS 1` from none showed two heads in the arena, one in NYC); `BANK_ROBBERY` in NYC froze the game (the car pool stopped changing the frame it ran).
  - **Measured by the owner (2026-12-11, interactive, NYC (180,61), `tools/dosprobe/police_scenarios.py --car`, overlays `police_2heads`/`police_4heads`/`police_ladder`):**
    - One head showed at the top at `INC_HEADS 1`. The first cop car came almost at once.
    - Player still in his car: the car stops **off screen**, its driver gets out and walks to him. He never pulls the player out; the player is only busted once he is on foot. Driving off, the cop shoots at the car.
    - Player driving: the car speeds up, **rams from behind** and does not keep its lane. At a turn it stops and the driver gets out rather than following. It never swung round. Chased then stopped: it pulls up quite close and the driver gets out. Arriving ahead of him it stops in his path (he has to swerve), it does not ram.
    - **Ladder run (to 2 heads so far):** 1 car at one head, 2 at two; both drivers got out and walked to the car. While he sat there having done nothing, nobody pulled him out or shot. After a crime (crashing into a car) they did pull him out. So the chase follows the heat, the in-car arrest follows his own crimes. Ported as `Score::guilty` (set by any crime, not by `INC_HEADS`; cleared with the heat, a guess). Owner, later: hitting a car, hitting a ped, shooting and stealing a car all make him arrestable; at a shot or a theft the cop shouts "hold it" at once, and "spread 'em" while pulling him out of the car. Ours: every `Score::crime` sets it, so a carjack and shots do; **not covered:** taking an unoccupied parked car (the original never reports that crime; it may still count). The shouts are ported: `Score::shout` (`0x13` at a carjack, hijack or car theft, `0x14` at a shot) goes to the nearest cop on foot or in a police car, and a cop raises `0x15` as he opens the door and at an on-foot arrest (`World::step` turns them into `AudioEvent::CopShout`; the sound layer already handled range and repeats). The kind numbers are AmiGTA1's reading of the machine code (`0x13` the target got into a car, `0x15` the arrest); that `0x14` is the shot, and which kind says "hold it" and which "spread 'em", is a guess until the owner has listened. Busted: he respawns outside the station with no wanted level, so a bust clears it (ours: `clear_heat`). `police_ladder` showed three heads at about 0, 55 and 110 s and reset at 165 s: the fourth `INC_HEADS` from three heads zeroes the heat (P0), Owner at 3 heads (`police_3heads`): still two cop cars to arrive, roadblocks across the road, no helicopters, tanks or army, same car; in the car nothing changed (no shooting, no pull-out without a crime); **on foot the cops shoot on sight and killed him**. His interactive run is slower than game time (audio stutter), so his wall-clock times (55 s a rung for 933 frames) are not game time. On foot at 2 heads they arrest him; at 4 heads (`police_4heads`), sitting in the car, not much differs from 2 or 3, and driving he is chased by four cop cars. Corner chase (owner): a chaser keeps up at full speed, smashes the car and keeps pushing while he coasts, until both slow and the driver gets out; at a turn none followed: the car slowed and stopped before the junction, two blocks behind. **Ours (owner's call, 2026-12-11: make them follow round corners):** the cut-off lane offset steered the car onto the pavement beside the street, where it had no road (`DEADEND`) and stood about four seconds at the junction; it is now held to road blocks (`a_chasing_cop_follows_him_round_a_corner_without_stopping`). Roadblock cops fire pistols at 3 heads and machine guns at 4 (ours: pistols at both, not ported). Use `police_3heads` (`inc:3`) and `police_4heads` (`inc:9`) instead.
    - **Ported:** no u-turn for a chasing police car; it brakes at the 5-block reach without closing in first; a cop on foot never arrests a player in a car and shoots at it when it moves (`COP_CLOSE_*` and the door pull-out are gone). **Not yet ported:** the ram from behind, the stop in his path, whether any of this changes with the wanted level (`police_ladder` overlay climbs one head every 40 s to ask).
  - **Ram probe (2026-12-11, synthetic long road, `--cycles 150000`):** `ppc-tool probe-overlay police_ram` is one five-wide road 200 blocks long, his Bulldog at (60,128) facing east, and a police car (model 4) declared as a `FUTURECAR` at (52,128) that the mission makes and sets hunting him after 400 frames (`PARKED_ON`, `DUMMYON`, `HUNTON`, as stock [202]). Run `analyze_cops.py calibrate|pages|prepare --keys "24000 down up;40000 up up"` then `analyze_cops.py ram RUN --spot 60,127 --cop SLOT --every 1`. Cars in the pool: slot 0 his Bulldog, the cop in the first free slot after the declarations (101).
    - **Measured:** his Bulldog tops out at **9.56 blocks/s** (3 s from rest to 9.4). A **declared parked police car does not join a wanted level** (heads 1, it never moved): only a made `HUNTON` hunter chases. The hunter ran at **13.52 blocks/s**, a constant 1.41 times his top speed, and closed on him while he coasted at 4.45 -> 1.4 blocks/s.
    - **The contact:** the hunter's speed fell from 13.5 to **1.6 blocks/s within one sample (0.17 s)** and from then it **pushed him along**: centres **1.0 to 1.1 blocks apart** (a car length), the two cars' speeds equal at **about 3 blocks/s**, his speed rising from 1.4 to 3 blocks/s, and both **kept going this way for 9 s until the end of the road**; it never fell back or stopped for his slow speed. His heading wobbled between 223 and 271 (256 is east, so up to 33 of 256 either side), and the cop's up to 58..379 for a moment where they bumped (spin). He was pushed across the road: 128.5 -> 129.1, and the cop 0.4 blocks behind and beside.
    - **No lane arrows needed:** that first road had **no arrows** (plain `ROAD` blocks) and the original's hunter drove it straight at him without hesitation, where our traffic code finds no way on from an arrow-less block (`DEADEND`). Ambient traffic is steered by the arrows; the chase seems not to be. Owner's remark; it fits a chaser that ignores lanes, rams, and does not follow a turn. `police_ram_wrongway` (all arrows west, against the hunter) tests it.
    - **Second ram series (hunter placed right behind the player, `police_ram`, `_beast`, `_wrongway`, `_flat`).** Same long road, the hunter starts one block behind. Lane arrows made no difference: with none (`_flat`) the hunter still drove the road and shoved him at 10 to 11.6 blocks/s (the Bulldog alone tops 9.56, so the cop's push adds speed); it only stopped at x=124 on a south row, which is unexplained. The hunter's own speed stays near 12 blocks/s (peak 12.35): against a Beast GTS (15.6 blocks/s) it fell 12 blocks behind and only drew level, then passed, after he stopped. So a fast car does out-run a chaser, and the cop's cap is its own, not tied to the player's car. `_wrongway` was inconclusive (the player's car crept).
    - **Ours, fixed:** a chaser used to be knocked loose on a hard hit (75 ticks of rolling, then another run at him), so it bounced instead of pushing. `Traffic::ram` (`contact.rs`) now treats a chasing cop or hunter as a shover: its speed drops to his at the touch, it is never knocked loose or latched, and his speed is not halved. Test `a_chasing_cop_keeps_shoving_the_car_it_has_caught` holds it on his bumper (44 px) for the length of the road. Speed was never the gap: model 4 tops 50 against the Bulldog's 27, so even a level-1 cop (85%) is 1.57 times him, near the original's 1.3 to 1.4. A mission hunter (`HUNTON`) takes `SPEED_CRUISE + 2` and 75% at wanted 0, so a probe hunter is slower than a police chaser. Not matched: damage, and the 4-head close-range execute.
    - **A cop that gets ahead of a moving player stops across his way.** Owner, in the original: it does not ram him, it stops where he has to swerve. Ours (`drive.rs`, `in_path`): a chasing police car within five blocks ahead along his heading, and within 20 px either side of it, brakes to a halt and holds, and its driver does not get out (that still needs him slow). Once he is past it, it chases again. This replaces the head-on cut-off ram taken from AmiGTA1; tests `a_cop_ahead_of_a_man_driving_on_stops_across_his_way`, `an_oncoming_cop_takes_his_lane_and_stops_across_his_way` and `an_oncoming_cop_stands_where_he_would_hit_it`. Guess: the 5-block reach is the stop-beside reach reused, not measured.
    - **Shooting at a car driving away:** owner, in the original: a cop on foot fires at his car once it moves, guilty or not. Ours only did it for a man with no crime to his name (the unguilty branch); the pull-out branch never shot. Now any moving car in reach (192 px) is fired on, and a pull-out in hand is dropped (`a_cop_on_foot_shoots_at_a_guilty_man_driving_away`).
    - **The 4-head close-range execute is kept, unmeasured.** At wanted level 4 a cop on foot who reaches him at arrest range kills him outright (`peds.rs` `execute`, `World::harm`), instead of arresting; at 3 heads they only shoot, at 2 or below they arrest. It is AmiGTA1's reading of the machine code. The owner has not seen it in the original; their call (2026-12-11): "plausible, keep it". Not probed.
    - **Caveats:** a `HUNTON` hunter is not a police chaser (a mode-1 hunter in the original is the mission's), so this is the best proxy for the cop's ram rather than the cop's own; the damage is not read (its field is not mapped). Use for: closing speed, what the contact does to the cop's speed, whether it keeps pushing.
  - **A recorded chase (2026-12-27, the owner playing NYC in DOSBox-X, `tools/dosprobe/out/gta8-video/gta8_003.avi`, 97.8 s; read by eye from the frames, one run, no memory dump):**
    - **31 s, one head:** the police car skids to a stop about two blocks from him, leaving curved tyre marks. Its driver is out about half a second later.
    - **34 to 36 s:** the officer runs at the moving car, apparently firing. The empty car stays where it stopped.
    - **37 to 72 s, one to three heads:** no other police car comes on screen.
    - **72 to 74 s, three heads:** a police car goes past him, skids round through about 180 degrees and ends at the kerb. This is the one case seen of a chaser swinging round (compare "It never swung round" above).
    - **83 to 88 s:** one hits him from behind (score +10), is knocked askew, drops back, then follows him round two corners.
    - **90 to 92 s:** one passes in the next lane and skids to a stop slanted ahead of him. A second slides in beside him.
    - **94 s:** `BUSTED` at three heads, while he carries a pistol. A bridge hides the officer.
    - **Ported (`traffic/pursuit/skid.rs`):** the skid to a stop, the pass, the skidding turn (only after an overshoot, on a wide clear road), the first hard bump, and officers who keep running at a moving car. Distances and times are fitted to this run by eye. DOSBox-X probes have not measured them.
    - **Correction, chase speed:** the ram notes above compare `max_speed` 50 with the Bulldog's 27, but fleet cars and his car use different speed scales. On a straight road in our engine the Bulldog reaches 7.9 blocks/s, a model with `max_speed` 18 6.3 and one with 30 15.6. A police car reached about 5 blocks/s at four heads, against 13.5 for the original's hunter and 9.56 for its Bulldog, so ours could not catch a car driven at speed. **Fixed (2026-12-27, the owner: "chases need to be harder"):** `COP_SPEED` gives 9.6, 10.7, 11.9 and 13.0 blocks/s at one to four heads. The scale between levels is the old one (85% to 115%), a guess. On long real streets, with him at a steady 4.4 blocks/s and a chaser starting five blocks behind from rest, the old police caught him on none and the new on most. Their acceleration (`accel` 25 in the style) is unchanged and not compared with the original. Mission hunters (`HUNTON`) keep their own, lower limit.
  - **Other cities:** only NYC was probed. Owner's reading (2026-12-11): the cops behave the same in all three 1997 cities (NYC, San Andreas, Miami), so these numbers stand for them. London is not assumed (the owner remembers more aggressive cops, with no specifics); its data is under `/Users/alexhayton/Downloads/gta-1-directors` and it needs its own probes later.
  - **Follow-up / status:** `Traffic::police_start` now puts an idle, resident patrol car on every `0xff` route (it was three, driving); `patrol_cars_stand_idle_on_their_routes_until_a_wanted_level`.

## Briefing stills (cut-scenes, M8)

Director's Cut `GTA8.EXE`, 2026-12-20. Probes in `tools/dosprobe/scripts/`: `briefing_first.probe` (default name, Enter on Liberty City, no input), `briefing_replay.probe` (`Heart of Gold`, Space on the city map), `briefing_skip.probe` (Esc, Enter and `a` 4 s into a replay), and `briefing_pass.probe` with the overlay `level_overlay.py --section 1 --cmd '8011=8011 END 1 0 0 1 50000' --out build/overlays/briefing_pass`, which passes chapter 1 about three seconds in. Shots every 0.5 s or 1 s.

- **Not before a chapter.** Enter on the city map goes to the "Liberty City Chapter 1 … Loading" card and into the game. No still is shown, on a new name too.
- **After a pass.** `END 1` blacks the screen for a few seconds, then CUT0 plays in full, then the result screen ("Criminal Record", "What a guy! Your mama would be proud!"). So the still is the chapter's ending, and the `seen` flag that a pass sets (AmiGTA1 `gta_career.c:220`) records that it has played. Not probed: a failed chapter (`END 2`), or a pass in the other chapters. CUTn is taken as the nth chapter in `[1] [2] [102] [103] [202] [203]` order.
- **Replay.** The city map and the result screen both show `Space: Cut-Scene` once a chapter's scene has been seen (`Heart of Gold` marks all six seen). Space plays it, and at its end the game returns to the screen it came from.
- **Ending it.** It ends by itself when the voice ends. Esc and Enter end it at once. A letter key (`a`) does nothing.
- **What plays.** The 640×480 still with `AUDIO/n.WAV`. The still shows alone at first, then the subtitles come up one at a time, each until the next and the last until the end. They are the FXT keys `cutNM` (CUT0: `cut00`–`cut02`; CUT2 and CUT4 have four lines). They are drawn in yellow `CUTTEXT.FON`, centred on one line near the bottom (baseline about y 445). Over the face, mouth and eyes change in step with the voice (lip-sync): those are the `CUTnm.FON` / `CUTnmT.FON` overlays, below.

### Lip-sync overlays

Probes: `briefing_lipsync.probe` (CUT0 by `Heart of Gold` and Space), `briefing_lipsync_twice.probe` (CUT0 replayed twice in one session), and `briefing_lipsync1`–`5.probe` for CUT1–5, which need the overlay `analyze_cutscene.py career --out build/overlays/briefing_all` (the game's `PLAYER_A.DAT` with slot 0's chapters all open and seen). Each bursts a shot every 30 ms through the scene. `analyze_cutscene.py measure` then reads them, and `emit` writes `crates/ppc-app/src/cutscene/timeline.rs`.

- **Which fonts.** Each scene has two to four overlays, `CUTn0`–`CUTn3`, each a set of equal-sized glyphs drawn at one place. Searching the captures for both variants showed GTA8 draws the `T` ones, whose index 0 is transparent: the plain ones are opaque squares and match nowhere. Colours are the font's own palette through the DAC, as the still's.
- **Where.** Each glyph was template-matched (masked mean squared difference, by FFT) over sample frames; the best place matches exactly. Where two overlays' boxes overlap (only in CUT0, the eyes over the mouth), the eyes' transparent pixels show the mouth, not the still, so `measure` judges overlapping overlays together: every combination of their glyphs, composed in file order, against the frame.
- **What, when.** For each frame, each overlay's glyph (or none, the still showing through) is the one that composes to the frame. The scene's start is the first frame where every overlay matches exactly; the one before is torn, the still half drawn over the map. Subtitle cues are where the yellow text's extent on rows 420–451 changes.
- **Fixed, not driven.** Two replays of CUT0 in one session, and two sessions, gave the same sequence to within one capture. Correlating mouth glyphs with the voice's loudness at several offsets showed only a loose link (closed glyphs where it is quiet, no glyph belonging to a loudness band), so the table is the sequence itself rather than a rule.
- **Check.** Compositing the still with the emitted table's glyphs, read back from `timeline.rs`, rebuilds every captured frame of the six scenes exactly (rows 0–399, above the subtitles). The data test checks one cue per FXT `cutNM` line and every named glyph present. The positions and times themselves live only in `timeline.rs`.

## London cutscene measurements (2026-12-21)

The Director's Cut 8-bit executables were sampled every 30 ms in DOSBox-X. Times start at the first complete still and are accurate to about one sample. Each selected overlay matched the captured pixels exactly across the measured interval. Positions and glyph changes are in the generated London timeline. The subtitle band was measured separately, including gaps.

| Probe suffix | Executable | Still | Duration (ms) | Active overlays | Subtitle starts (ms) |
|---|---|---|---:|---:|---|
| 0 | GTA8_UK | CUT0 | 16556 | 2 | 1029, 5128, 9128, 13142 |
| 1 | GTA8_UK | CUT1 | 20398 | 2 | 1043, 4428, 7014, 9714, 12028, 15027, 17127 |
| 2 | GTA8_UK | CUT2 | 22226 | 3 | 1029, 2728, 4928, 7828, 10928, 14042, 17456 |
| 3 | GTA8_UK | CUT3 | 25526 | 3 | 929, 3928, 5128, 7642, 9228, 13342, 15627, 17641, 19827, 22341 |
| 4 | GTA8_61 | CUT0 | 11842 | 2 | 543, 2571, 4585, 6571 |

The 1961 replay uses the same indexed still and overlay fonts as 1969 chapter 1. Its duration matches 0E.WAV. Four of six subtitle entries appeared. Their visible pixel counts matched the first four lines (447, 1479, 1120, 965). The last cleared at 7414 ms. The 24-bit probe stayed in the menu, so the measurements cover only 8-bit playback.

From the repository root run the following for each suffix N, substituting the executable from the table. Use a separate folder per capture. The measurement script needs NumPy.

```text
python tools/dosprobe/run.py --exe GTA8_UK.EXE --script tools/dosprobe/scripts/london_lipsyncN.probe --out tools/dosprobe/out/londonN --fast
python tools/dosprobe/measure_london.py N tools/dosprobe/out/londonN
```

Run `python tools/dosprobe/analyze_cutscene.py emit --london` with all five timing.json paths to regenerate the Rust table on stdout.
