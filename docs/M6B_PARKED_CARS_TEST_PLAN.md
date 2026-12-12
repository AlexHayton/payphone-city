# M6b: Peds and Parked Cars Manual Test Plan

What passers-by do in `GTA8.EXE` when a car stands on the pavement, to check `Peds::round_car` in `ppc-sim` against. The headless measurements are in `docs/M6B_PROBES.md` (peds and parked cars).

## Results (owner, 2026-12-12)

- **E.** A car the player parks gets the same behaviour as the ones already there.
- **A to D** rest on the headless recording.

## The street (`ped_parked_cars`)

One long street with no traffic. You start on foot on the road at its west end, and walk east. The north pavement is 1 block wide and the south one 2. Every 4 blocks a car stands on each, so one screen shows two cases, and the next pair of cars shows the other two:

| Case | Pavement | Car | Room to pass on the pavement |
| --- | --- | --- | --- |
| **A** | north | along it | a narrow gap on either side |
| **B** | north | across it | none |
| **C** | south | across it | the lane behind the car |
| **D** | south | along it | the lane behind the car |

The first pair of cars is A and C, the next B and D, and so on.

## Setup

```
cargo run -p ppc-tool -- probe-overlay ped_parked_cars --out tools/dosprobe/build/overlays/ped_parked_cars
```

The original (`PPC_DATA` is the folder that holds `GTADATA` and `GTADOS`):

```
python3 tools/dosprobe/run.py --interactive --cycles 150000 \
  --overlay tools/dosprobe/build/overlays/ped_parked_cars
```

Ours needs a copy of the game's `GTADATA` with the overlay's two files put over it, in the git-ignored `tools/dosprobe/build/overlays/ped_parked_cars_port`:

```
cargo run --release -p ppc-native -- --data tools/dosprobe/build/overlays/ped_parked_cars_port --level 1
```

**Walk a few steps, then stand and watch.** The original makes people just off the screen and lets go of them in under a second unless they come onto it, so nobody reaches you if you never move.

## What to look for

1. **A to D:** does he go round the car, squeeze past, climb over, or turn back?
2. **The road:** does he step into it to get past? Does he come back to the pavement, or carry on across?
3. **When he turns:** before he gets to the car, or only when he touches it?
4. **Which way:** the nearer end, or always the same side?
5. **E, your own car:** get into any of the cars, park it on the pavement in front of somebody, and get out. Is it any different from the parked ones? And if you stay in it?
