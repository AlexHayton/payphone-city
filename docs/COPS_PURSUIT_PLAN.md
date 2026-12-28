# Hybrid police pursuit

## Run the regression

The synthetic pursuit test runs with the regular simulation suite. To run it alone:

```sh
cargo test -p ppc-sim --test synthetic a_patrol_reaches_a_stationary_player_and_finishes_on_foot
```

Three pursuing patrols start west of a stationary player with four wanted heads.
The synthetic plaza has a disconnected lane nearby and a connected road four
blocks away. The test steps the full world until a patrol reaches a clear
approach on the player's level, its driver dismounts, and a live officer comes
within two blocks. The deadline is 5,600 ticks (two simulated minutes).

### Original replay observations

In the original checkpoint replay, four of five pursuing cars had empty routes
throughout 6,000 idle ticks. The game dispatched 14 more cars and no pursuer
got closer than 18 blocks along the larger axis.

The nearest road is four blocks north. The original destination search in
`traffic/mod.rs` looked only two blocks around the player. Expanding that
search alone cannot guarantee an approach. The road may be on another level,
or reachable only from the opposite direction. A route returned by
`Router::find_chase` can also end at the nearest point the search reached.
Check the endpoint before treating a partial route as a successful approach.

## Goal and evidence

Get at least one officer within reach of a stationary, accessible player.
Let cars use roads for speed, leave them when a clear shortcut helps, and
hand over to officers on foot when driving farther would waste time.

### Original-game observations

The [NYC observations](M6B_PROBES.md) support loose lane discipline and
drivers getting out after stopping. For San Andreas, I staged section 102
as section 1 in DOSBox-X at 150,000 cycles, with the player at (138, 90, 5)
in mission coordinates and a parked car at (138, 91, 5). These are fresh
starts at the same location. The original game cannot load the engine save.

The overlay raised three heads with `INC_HEADS 9` after 300 frames, then
four with `BANK_ROBBERY 136` after another 40 frames. In a separate control
run, the bank command alone displayed four heads but left the nearest
patrols standing throughout the 25 seconds sampled after the change.
The way the chase starts matters.

| Player | Closest model-4 car while four heads showed | Observation |
| --- | --- | --- |
| On foot | 3.15 blocks | A car approached from the west along the northern street and slowed on the pavement around (136.3, 87.3). An officer ran in from the northwest. |
| In the stationary car | 4.93 blocks | Cars stopped on the street to the east near x = 143.4. No officer appeared beside the player in the sampled frames. |
| Driving east for four seconds | 2.21 blocks | A car approached from the east as the player reached the edge of the plaza. An officer stood beside the stopped player car in the final frame. |

Distances use the larger axis difference, sampled every 171 ms. The moving
run includes the subsequent stop. Screenshots show officers on foot but
do not establish exactly when each driver left a vehicle. The pavement approach supports leaving
the lane. The search costs, cross-country shortcuts, dispatch retries and
timers below are gameplay choices. These measurements do not establish
that the original uses the same rules.

## Implementation checklist

### 1. Route to a reachable approach

- [x] For reinforcements pursuing a player on foot, find same-level road
  stops within four blocks on each axis. Check the walk for thin walls
  and sample the ground at intervals of up to four world pixels.
- [x] Search backwards from those stops over directed roads. Prefer fewer
  driving steps, using walking distance to order equally close stops.
  Keep the selected route while the player stays on the same block.
- [x] Existing patrols can switch from the lane route to a terrain route.
  A target change of two blocks or a layer change invalidates that route.
  Tests cover a detour longer than 40 steps, a ramp, a bridge and a player
  who drives away. The ordinary lane controller handles close interceptions.

### 2. Improve dispatch and detect stalled pursuits

- [x] Check station and ring candidates before spawning. Start facing along
  the route. If no ring candidate works, try nearer off-screen roads.
  See [pursuit.rs](../crates/ppc-sim/src/traffic/pursuit.rs).
- [x] Test a disconnected road, a closed gate across the lane and a wall
  between the stopping point and the player on synthetic maps.
- [x] Track progress by vehicle serial, including steps along a detour.
  Retry at 180 stalled ticks and penalise the failed next step. After two
  retries, release the assignment on the third timeout and avoid the patrol
  and its origin for 600 ticks. Keep visible cars in the fleet. New cars
  use the existing capacity and placement checks.

### 3. Add a police-only terrain planner

- [x] [The police terrain planner](../crates/ppc-sim/src/traffic/pursuit/terrain.rs)
  uses a deterministic A* search capped at 700 queue removals. It runs for
  at most one existing patrol per tick, plus one fallback origin when
  dispatch is due. Planning and steering share the vehicle footprint and
  ramp checks. Tests cover water, walls, buildings, narrow gaps, unsupported
  ground and diagonal corners. Civilian and scripted routes stay separate.

### 4. Relax direction rules for pursuers

- [x] Charge 10 for a legal road step, 16 for wrong-way travel and 19 for
  other supported ground. Add 60 for oncoming traffic. Test the same one-way
  approach with and without a blocking vehicle. Keep collisions active and
  reject an immediate reversal.

### 5. Steer directly across clear ground

- [x] Require a saving of more than 20 cost units to leave a working route.
  Steer up to three steps ahead with speed-dependent turn and braking limits.
  Check the swept path, fall back when blocked and wait 20 ticks before
  retrying. Tests cover open pavement, fields and closed crossings.

### 6. Finish on foot

- [x] Check the walk from the road block centre before braking for a player
  on foot. Reuse the existing stop and driver exit sequence.
- [x] [Check both exit sides](../crates/ppc-sim/src/traffic/pursuit/walk.rs)
  for obstructions and a walk of up to 12 steps within seven blocks of the
  player. Continue driving if neither side works. Count nearby pursuing
  officers and pending exits against dispatch demand. Tests cover a blocked
  driver door, a courtyard gate and a cancelled exit.

### 7. Drive like the original at close quarters

Based on one recorded NYC chase. See "A recorded chase" in the
[probe notes](M6B_PROBES.md). Distances and times are fitted by eye.
The code is in [skid.rs](../crates/ppc-sim/src/traffic/pursuit/skid.rs).

- [x] Skid to a stop about two blocks from a player who slows, with the tail
  swinging out and tyre marks. A player who has sat still for 25 ticks still
  gets the measured stop at the five-block edge.
- [x] Pass a crawling player when the next lane is clear, then skid to a stop
  across the lane ahead. Stop behind when it is not.
- [x] Skid through a half turn after overshooting, only on a wide, clear road
  and at most once in 500 ticks. Otherwise go round as before.
- [x] Keep officers running at a moving car while they fire, up to 192 px.
- [x] Knock a police car askew on its first hard hit from behind, then let it
  recover. Keep the steady shove against a coasting car.
- [x] Save slides, passes and cooldowns in the optional `SKD1` checkpoint tail
  and include them in the simulation hash. Older saves still load.
- [ ] Measure skid length, delays and the hit in DOSBox-X.
- [x] Raise chase speed. Police reach 9.6, 10.7, 11.9 and 13.0 blocks per
  second at one to four heads. They used to reach about 5 at four heads. The
  original's hunter reached 13.5, and the player's cars here reach 6 to 16,
  so the fastest cars can still outrun them.
- [ ] Measure police acceleration in the original.

Arrests and reinforcements are unchanged, by the owner's choice.

### 8. Close the roads with roadblocks

- [x] Choose the roadblock list by position. We took list *n* for district *n*, but
  the 1997 maps number the two differently, so the exits chosen were usually out of
  reach. From points all over each city, the first attempt closed a road at 2%
  (Liberty City), 9% (San Andreas) and 5% (Vice City) of them; now at about a third.
- [x] Turn cars by the road's own arrows, not its width. Three Liberty City positions
  would have come out lengthwise.
- [x] Close the road from kerb to kerb: a car across every other lane, a pair of
  barriers in the lanes between. The listed block is usually the kerb lane, and one car
  there left the rest open. **A guess:** how GTA8 fills the road is not yet measured.
- [x] Make the barriers real. Ordinary traffic stops at them, chasers break through,
  and the player breaks through at half his speed (ours).
- [x] Post the cops on the player's side, and close exits that come into reach later.

## Acceptance checks

- [x] Replace the private replay baseline in the synthetic suite with a same-level arrival,
  dismount and a live officer within two blocks before 5,600 ticks.
  In the original release replay, car 47 arrived at tick 281 and its driver got out at
  301. An officer reached two blocks at tick 407, about 8.7 seconds.
- [x] Track stalled time, releases and spawn origins. The replay recorded
  179 ticks on the longest stall counter, zero releases and one reinforcement
  at (120, 86, 1). Tests cover an unreachable player, all four wanted
  levels, heat clearing, patrol resumption and a temporary jam.
- [x] Include pursuit routes, timers and cooldowns in the optional `CHS1`
  checkpoint tail and the simulation hash. A mid-pursuit restore matched
  the uninterrupted test. Native and WebAssembly runs agreed on all 3,643
  hashes across 49 scripts. All 15 game-data tests passed, including
  civilian traffic. On this machine the release replay measured a median
  simulation step of 0.110 ms, 1.138 ms at the 99th percentile and a
  maximum of 1.184 ms. This excludes rendering.
- [x] Chase the player down four long streets in each 1997 city at all four
  wanted levels (48 runs, before chase speed was raised): 76 skid stops, 9 passes of which 3 finished
  ahead of him, 4 skidding turns and no hard hit. No car slid into a building
  or the water. Native and WebAssembly runs agreed on 3,735 hashes across
  49 scripts.
- [x] Set up roadblocks from about 200 places in each 1997 city: every car lies across
  its road and at least 95% of the lanes are closed (`roadblocks_close_the_roads_of_every_city`).
