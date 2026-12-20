# Mission Script VM Specification

> **Clean-room / interoperability policy:** Disassembly of `GTA8.EXE` is only
> permitted for the purposes of interoperability with the existing legacy data
> formats (`CMP`, `FXT`, `SDT`, `G24`, `MISSION.INI`). Keep the roles
> separate: document only the resulting file-format and behavioral
> specifications here — never paste x86 assembly listings, raw executable code
> addresses, or pseudo-C decompilation output into this repository.

This is the behavioral specification for ppc-sim's mission script interpreter
(the VM, M7), describing how `MISSION.INI` scripts execute for
interoperability with user-supplied 1997 GTA data packs and Payphone City's
own campaigns. [AmiGTA1](https://github.com/angree/AmiGTA1)'s
`native/gta_script_run.c` (MIT) is the primary reference for what each command
is for and how the world serves it; where DOSBox-X probes and RAM-dump
observations show different behavior that real `MISSION.INI` scripts rely on,
this specification records the observed behavior. How scripts are parsed, and
the command and declaration tables, are in `MISSION_OPCODES.md`.

## The frame

The mission VM steps once per game frame, beside the other subsystems, at the
game's 23.333 Hz simulation rate (measured in `M6B_PROBES.md`), rather than
AmiGTA1's 25 Hz. Each step does:

1. **The trigger and shop scan.** Checks spray, bomb, and garage zones and
   script triggers, starting any triggered processes.
2. **The processes.** Slots 0 to 31 run in order, one command each for every
   slot in use. A process started earlier in the same frame runs its first
   command in that frame if its slot comes later in the loop.
3. **After every command**, each player's score is checked against the
   network game's points target (the career's multiplayer target,
   `PLAYER_A.DAT` +0x009). Once any player reaches it, every process ends at
   once. In a single-player game this never happens: a level's end is its
   script's own `SCORE_CHECK` (see _The points target_).

## Processes

There are 32 process slots, each holding:

| Field          | Holds                                                                        |
| -------------- | ---------------------------------------------------------------------------- |
| in_use         | whether the slot is active                                                   |
| pc             | the command it is on (a record index, not a label)                           |
| state          | per-command state; 1 means it just arrived at the command (e.g. `SURVIVE`: 1, then 2) |
| trigger        | the trigger that started it, or -1                                           |
| parent         | its parent slot, or -1                                                       |
| keep_class     | keep class; `RESET` spares classes 1 (`KEEP_THIS_PROC`) and 2 (frenzy)       |
| inherited_val  | a value every child copies from its parent                                   |
| second_counter | a 16-bit counter used only by `ANSWER` and `GOTO_DROPOFF`                    |

**The second counter.** Preserved across commands in the same slot and across
process starts in that slot; only ending another process clears it. So it
carries over from command to command, and from one process to the next in the
slot.

Slots 0 to 3 belong to the players (up to four in multiplayer). On section
load, each player's slot starts in use at command 0, with state 1, trigger 0
and parent -1, and slots 4 to 31 are free. In GTA's sections command 0 is
`0 DONOWT`, so the player's slot idles there. A test arena whose commands 0
and 1 are `POWERUP_ON`s spawns its crates from the player's slot. A new
process takes the first free slot from 4 onward. A triggered process's parent
is the player who set off its trigger; a `KICKSTART` child's parent is that
same root player.

The root player receives any score payouts. If no slot is free, the start
fails silently, while its trigger has already been marked as started.

## How a command moves on

Commands advance via either their success target (`p2`) or failure target
(`p3`), resetting `state` back to 1:

| Value              | What happens                                                          |
| ------------------ | --------------------------------------------------------------------- |
| 0                  | The next command in file order (no end-of-file check).                |
| -1                 | The process ends and re-arms its trigger (state 1) unless it is -1.   |
| any other negative | The slot is freed without re-arming its trigger.                      |
| positive           | The command at that label from the section's label table.             |

The label table is only written on section load and not cleared between
sections. A jump to a label absent from the section lands on whatever entry
the table holds (index 0 in a fresh game, where command 0 is `0 DONOWT`), so
the process idles there and holds its slot.

AmiGTA1 ends such a process instead. GTA's single-player sections have 42 such
jumps (for example `[1] 779 WAIT_FOR_PED … 780`).

**Pay.** On the success path, most commands pay `p5` to the root player:
- **Pays:** `SURVIVE`, `DISABLE`, `ENABLE`, `COMPARE`, `INCCOUNT`,
  `DECCOUNT`, `ADD_A_LIFE`, `POWERUP_OFF`, `IS_POWERUP_DONE`, `PARKED_ON`,
  `ARROWCAR`, `ARROWPED`, `STEAL`, `IS_PED_IN_CAR`, `CHECK_CAR`,
  `IS_GOAL_DEAD`, `DESTROY`, `PARK`, `FREEZE_TIMED`, `INC_HEADS`.
- **Does not pay:** `MOBILE_BRIEF`, `BRIEF`, `STARTUP`, `KICKSTART`, `NEXT_KICK`,
  `SET_KILLTRIG`, `POWERUP_ON`, `PED_ON`, `ANSWER`, `LOCATE`. In the brief commands, `p5` is the text
  key.
- **From AmiGTA1:** `CANCEL_BRIEFING`, `DUMMYON`, `SETBOMB`, `ARMEDMESS`,
  `DISARMMESS`, `FREEZE_ENTER`, `UNFREEZE_ENTER`, `IS_PED_STUNNED` and
  `PED_POLICE` pay; `P_BRIEF`, `P_BRIEF_TIMED`, `MESSAGE_BRIEF` and
  `IS_PED_ARRESTED` do not.

AmiGTA1 pays on 17 named commands only. GTA's scripts carry a non-zero `p5` on
`SURVIVE` 94 times and on `DISABLE` 27 times, so the difference affects real
missions.

## Commands

- **`ADD_A_LIFE`** increments the player's lives byte unless it is 99 or 255
  (endless lives). In every case it pays `p5` and advances by `p2`. DOSBox-X
  probes starting at four lives reached 98, 99 and 99 after 94, 95 and 96
  calls. With the `itstantrum` cheat the byte stayed at 255. A jump over a
  `DONOWT` paid 37 points and reached a 100-point reward with both ordinary
  and endless lives.
- **`DONOWT`** (and `DRIVEON` and the two `XXXX` entries): no-op; the process
  stays on the command.
- **`INC_HEADS`** pays `p5` and advances by `p2` at every wanted level. From
  zero, one or two heads, `p1` values 1–3 request that many additional heads,
  capped at four; other values request four. The command sets heat to one
  above the target city's threshold and reports one firearm crime, which adds
  another point of heat. From three heads it sets heat to zero before
  reporting the crime, leaving one heat and zero heads. At four it skips both
  writes. In the DOSBox-X NYC probe, consecutive increments of 2, 1,
  1 produced heat values 253, 353 and 1. After `BANK_ROBBERY`, an increment
  paid 37 and preserved all 1,000 heat.
- **`FREEZE_TIMED`** replaces the player's signed freeze countdown with `p1`,
  pays `p5` and advances by `p2`. Positive values decrease once per DOS frame,
  including the frame that runs the command. A DOSBox-X probe that set 25
  every frame consistently read back 24. A second probe replaced a running
  timer with 3, and another held −7 until a later command overwrote it. On the
  get-in test map the player walked the same distance as the zero-duration
  control and boarded the Bulldog with 37 frames still on the timer. In a
  separate run he was back on foot with 61 frames remaining after exiting.
- **`FREEZE_ENTER`** and **`UNFREEZE_ENTER`** turn the Enter key off and on
  again, then pay `p5` and take `p2` (AmiGTA1's `freeze_enter`, which drops
  a press rather than queueing it). Unlike `FREEZE_TIMED`'s countdown, this
  is what holds him in the car. Every stock use follows a `STEAL`, with him
  at the wheel of a car the script has rigged to blow:
  - [1]'s `3516 FREEZE_ENTER` comes before the speed bomb (`3540 SETBOMB
    297 0 0 6 0`, "IT'S A TRAP! … rigged this bitch to blow if it drops
    under 50") and `3580 UNFREEZE_ENTER` after it is disarmed;
  - [103]'s four trapped cars (`2033`–`2167`, "That car will be your
    coffin…"): each place he is sent to runs `UNFREEZE_ENTER` (`2301`,
    `2321`, `2341`) so he can get out and steal the next car;
  - every job's failure path unfreezes him too ([1]'s `5254` and `5264`,
    [103]'s `2461`), so ppc-sim leaves the flag to the script. Only a new
    mission (`World::start_mission`) clears it.
  - **Here:** `World::enter_frozen` drops every Enter press: he cannot get
    out of a car, onto or off a train, or into a car on foot (AmiGTA1;
    no stock script freezes him on foot). A checkpoint keeps it (`FRE1`).
- **`LOCATE`** waits for the player on foot to reach `p1`. It takes `p2`
  when both X and Y distances are strictly less than `p5` original pixels
  (64 per block). Zero selects 16 pixels. A negative radius cannot succeed.
  Height is ignored. A positive `p4` sets the timeout in frames and takes
  `p3` on expiry. Arrival takes precedence and neither branch pays.
  - In the DOSBox-X arena, offsets (15, 15) passed at radius 16 and (16, 0)
    failed. At radius 32, (31, 31) passed and (32, 0) failed. At radius 1
    only the same pixel passed. Changing the target height from 0 to 512
    left the result unchanged.
  - From the centre of the player's block, a `DUMMY` in that block failed at
    radius 32 and passed at 33, placing it at the block corner. A telephone
    in the same block passed at 16. A spawned pedestrian sent towards the
    stationary player satisfied `LOCATE` after leaving his starting position.
  - In section 102, command 333 uses a radius of 16 to check whether the
    player reached the object at (9670, 7075). All 55 stock single-player
    uses have an unlimited timeout.
- **`IS_PED_ARRESTED`** takes `p2` while the Busted card is up for the
  `PLAYER` that `p1` names, and `p3` otherwise. Death alone does not satisfy
  it (that is `DEAD_ARRESTED`). A target that is not the player takes `p3`.
  It does not pay and ignores `p4`, following AmiGTA1; it was not probed.
  - All 27 stock single-player uses name the section's `PLAYER` (294, 85 or
    209), with `p2` 0 and `p3` their own label, so the line repeats until
    the arrest. `p4` is -1 or 0 and `p5` is always 0. Each is a side process
    started with the job, such as `[1] 235`. On the arrest, it ends the job
    with `MESSAGE_BRIEF` 2501 ("MISSION FAILED!") and a `RESET`.
- **`IS_PED_STUNNED`** pays `p5` and takes `p2` while the made pedestrian
  `p1` lies on the ground alive, and takes `p3` otherwise. That includes the
  `PLAYER`, a pedestrian not made yet, one seated in a car and one who is
  dead. It ignores `p4`, following AmiGTA1; it was not probed.
  - "On the ground" is AmiGTA1's lying count only: after a punch, the 80
    ticks he lies there count, but not the 12 ticks of the fall before
    them. A pull out of a car and a tumble off a bike also leave him lying,
    so they count too, though no stock use can reach either.
  - All 14 stock single-player uses point `p3` at their own label, so the
    line repeats until he is down. `p4` is -1 or 0 and `p5` is always 0.
  - The targets are made pedestrians whom the player has to punch down:
    - `[102]`: the four `FUTUREPED`s 3750–3780, each polled beside an
      `IS_GOAL_DEAD` that catches him being killed instead.
    - `[103]`: `DUMMY` 1686, a driver bound by `GET_DRIVER_INFO` and put out
      by `PED_OUT_OF_CAR`, which leaves him standing. `CHANGE_PED_TYPE`
      7 then sets him running from the player.
    - `[203]`: the four `FUTUREPED`s 10020–10110, made by `PED_ON` and set
      running the same way (10110 is polled twice).
- **`SURVIVE`**:
  - The counter lives in the command's own `p3`, not in the process, so two
    processes on the same line share it.
  - The first frame loads `p3` from `p4`. Each later frame counts it down, and
    it moves on when the count reaches 0.
  - That lasts `p4 + 1` frames (AmiGTA1 takes `p4`). It pays `p5`.
- **`STARTUP`**:
  - Runs once per game behind a global flag. A process that reaches it again
    stays on it indefinitely.
  - Marks `p1`'s trigger as started, queues sound 0 for ten frames ahead (see
    _Timed events_), and moves on by `p2`.
  - Unlike AmiGTA1, it does not clear its process's trigger.
- **`KICKSTART`**:
  - Starts a child at `p1`'s command, or at the next command when `p1` is 0.
    The child's parent is the root player, and it copies the keep class.
  - The current process moves on by `p2` without pay.
  - Records its children in a spare declaration record, overwriting its own
    `p4` and `p5` at run time:
    1. Searches declaration records from 1399 downward for a free one (`x`,
       `y`, `z`, and `kind` all -1).
    2. Writes that record's index into its own `p4` and marks the record's
       kind as 100.
    3. Stores the child's slot in the record and writes its own slot into
       `p5`.
  - Whatever the script writes in `p4` is therefore overwritten (`-1` 1,011
    times, `0` 162 times, `10452` once across the stock scripts).
- **`NEXT_KICK`** starts a child at label `p1` (0 selects the next command in
  file order). The caller takes `p2` without pay. The child inherits the
  caller's keep class. The VM also propagates the caller's job membership.
  The first empty entry among selectors 1–4 in the `KICKSTART` named by
  `p4` receives the child slot. A naturally ended child still occupies its
  entry. A selective kill clears the entry for reuse.
  - In DOSBox-X, four children with delayed payouts of 1, 2, 4 and 8 scored
    15 together. Killing selectors 1 through 4 separately gave 14, 13, 11
    and 7. After filling those entries, two extra children survived both
    kinds of group kill. A child also ran when the named launcher had never
    executed. In separate `RESET` controls the sibling survived when its
    caller had keep class 1, including when the original launcher did not.
- **`KILL_SIDE_PROC`**:
  - Reads the `KICKSTART` named by `p1`, then that command's `p4` record.
  - Ends each of the up to five processes recorded there; ending one re-arms
    its trigger.
  - Marks the record kind 100. AmiGTA1 searches by parent instead.
- **`DISABLE`**:
  - Sets the trigger in `p1`'s handle to state 4 (disabled). Handles outside
    0–209 are invalid.
  - Clears this process's trigger, then pays and moves on by `p2`.
- **`ENABLE`**:
  - Following AmiGTA1, switches on automatic operation for `DOOR`, `BARRIER`,
    `SPECIFIC_BARR` and `SPECIFIC_DOOR` (other gate kinds are skipped; door
    handles and trigger handles belong to separate tables).
  - For other declarations it re-arms the trigger in `p1`'s handle. Firing a
    watch trigger still depends on support for its declaration kind.
  - Pays and moves on by `p2`.
- **`COMPARE`**: if `p1`'s value equals `p4`, pays and takes `p2`; otherwise
  takes `p3`.
- **`INCCOUNT`**: adds one to `p1`'s value. If `p4` is -1 or below, or the
  value is less than `p4`, takes `p3`; otherwise pays and takes `p2`.
- **`DECCOUNT`**: subtracts one. Above 0 takes `p3`; otherwise pays and takes
  `p2`.
- **`RESET`**:
  - Ends every process in slots 3 to 31 except itself, those waiting on
    `MPHONE`, and keep classes 1 and 2.
  - Ending a process re-arms its trigger. AmiGTA1 ends them without
    re-arming, so after its `RESET` a permanent trigger stays used up where
    the original's is live again.
  - Runs mission clean-ups:
    - removes the mission's unflagged peds, cars and objects (every
      `TELEPHONE` in GTA's scripts has flag 1, so no phone is on the cleanup
      list);
    - disables every trigger whose declaration has no flag;
    - shuts and turns off every door whose declaration has no flag;
    - clears the mission arrow;
    - stops active mission sounds/alarms.
  - Pays `p5` and moves on by `p2`.
- **`RESET_WITH_BRIEFS`** runs the `RESET` process loop and mission cleanup,
  then clears active briefs, pays `p5` and follows `p2`. In paired GTA8.EXE
  runs, a timed pager and a mobile brief stayed visible after `RESET` and
  disappeared after `RESET_WITH_BRIEFS`. Both cleared the bank alarm's
  active byte. Each paid 37 (score 3 to 40), then the command at the explicit
  success label paid 100. Other sound channels were not measured.
  In section 102, labels 17774 and 17792 fall through to the failure card
  (`MESSAGE_BRIEF 2501`) after clearing the previous messages.
- **`KEEP_THIS_PROC`**: sets the process's keep class to 1, then pays and
  moves on by `p2`.
- **`KILL_PROCESS`** pays `p5` and ends the processes in the named
  `KICKSTART` record, including a sibling added by `NEXT_KICK`. In a DOSBox-X
  control both children stayed live. With opcode 96 the launcher survived and
  the independent caller took `p2`. A child issuing the command itself paid
  before it ended. If a child had already ended and another process occupied
  its slot, that occupant ended too. A second call on the emptied record
  spared the new occupant and still paid. With a never-run target (input
  `p4 = -1`) the original exited before the final observation; the VM logs
  and waits. In Mandarin Mayhem, eight calls serve the four restaurant
  collections and one cancels the first-death checks on No Chin's gang.
- **`SET_KILLTRIG`** copies the process slot selected by `p5` from the
  `KICKSTART` at `p4` into the trigger at `p1`, replacing its previous
  link. It follows `p2` without pay. Selectors 1–4 address the same
  entries as `KILL_SPEC_PROC`. An empty entry or selector 5 clears the
  link. Reading the entry leaves it available for later process commands.
  - In GTA8.EXE under DOSBox-X, setting the link after launch suppressed
    the selected child's delayed payout. Clearing the kick entry and
    starting another process in the same slot suppressed the replacement's
    payout too. Re-arming and firing the trigger a second time ended the
    next occupant of that slot. Selecting 5 restored the control score.
  - Setting the link *before* a launcher with input `p4 = -1` had run
    produced a different result. For each selector 1–4 the child later
    paid 1,000 and the player process lost its delayed 50,000. Selector 5
    preserved both payouts. The VM models this as slot 0 for a never-run
    launcher.
- **`KILL_SPEC_PROC`** selects a child from the `KICKSTART` at `p1`. Selector
  1 targets its direct child. Selectors 2–4 address additional entries, which
  a plain `KICKSTART` leaves empty. All 36 NYC calls use selector 0.
  In a headless DOSBox-X run, independent parent/child pairs stayed live for
  selectors 0 and 2–4. Selector 1 ended only the child, even when it issued
  the command itself. Further score and branch checks showed that selector -1
  and a never-run target both pay `p5` and take `p2`. A child selecting
  itself with 1 also pays before it stops. If a recorded child ended naturally
  and another process reused its slot, selecting that entry ends its current
  occupant. A cleared entry spares a later occupant.
- **`ARROW`**:
  - `p1` of -1 clears the arrow.
  - Otherwise points the arrow at `p1`'s position (in 64 px/block pixels). A
    position exactly on a block corner is nudged to the block's centre. For a
    `TELEPHONE` that is its block's centre, matching the phone itself. The VM
    reads the current position of the player, a live script-created
    pedestrian, or a live script-created car; other targets use their mission
    declaration coordinates, as in AmiGTA1. The marker stays at that point.
  - Resets the arrow's easing to 0 (see _The arrow_).
  - Pays and moves on by `p2`.
- **`BANK_ALARM_ON`** allocates the first free one of five sound sources at
  `p4`'s position plus 32 original pixels in x and y. A DOSBox-X RAM probe
  showed two consecutive 13-byte records for two calls on the same
  declaration. For NYC's dummy at (128,141,3), both held
  (8224,9056,192) in 16.16 and an active byte of 1. With a full table, the
  sixth call left the sources in place. The process took `p2` in both cases,
  and only the following command's reward appeared in the score. A subsequent
  `RESET` cleared every active byte. The audio layer loops level sample
  `0x46` at the nearest audible bell.
- **`BANK_ALARM_OFF`** silences the slot recorded on `p1`'s declaration.
  `BANK_ALARM_ON` writes the allocated index there on `p4`, or -1 when full.
  In DOSBox-X, starting alarms at A, B and A allocated slots 0, 1 and 2.
  NYC's `365 BANK_ALARM_OFF 241 0 0 0 0` cleared only slot 2. A
  separate declaration at A's coordinates left all three active. The slot
  number survives OFF: after B reused slot 2, another OFF on A silenced it
  again. OFF pays `p5` and takes `p2` even with no active alarm.
- **`BANK_ROBBERY`** adds 1,000 heat, up to the cap of 2,000, and puts the
  wanted level at four heads; it pays `p5` and takes `p2`. From no heat a
  DOSBox-X probe read 1,000 heat and four heads (see `INC_HEADS`). These
  are guesses, from AmiGTA1 and the stock scripts:
  - **Adding rather than setting.** It plays the same: heat never cools,
    and 1,000 is past level 4 in every city.
  - **The branch.** [202]'s `2479 BANK_ROBBERY 279 -1 -1` ends its process
    there, while a second trigger runs `2481 PED_BACK`.
  - **`p1` and `p4`.** `p1` (the getaway car) and `p4` (the bell's `DUMMY`)
    change nothing ported. AmiGTA1 notes a sound for the car.
  - **The police cheat** still hides the level.
- **`LOCK_DOOR`** and **`UNLOCK_DOOR`** lock and unlock the car `p1` names;
  each pays `p5` and takes `p2`. Beside a locked car the player's Enter
  does nothing: he does not move, and he does not go for another car in
  reach instead (the owner's knowledge of the original). Of the 68 stock
  uses, 65 name a `FUTURECAR` made just before, to keep the player out of
  a car until the script wants him in it. SANB's bank job ([102])
  locks the getaway car (`602 PARKED_ON 136 16242`,
  `16242 LOCK_DOOR 136 603 -1 -1 0`) while it is driven to the bank, and
  unlocks it once it has stopped (`647 UNLOCK_DOOR 136 614`), before
  `GET_DRIVER_INFO`, `PED_OUT_OF_CAR` and `STEAL`. AmiGTA1 calls a
  `car_lock` hook its world never fills. These are guesses:
  - **An unmade car** (a `FUTURECAR` before its `PARKED_ON`) changes
    nothing, and the command still pays and takes `p2`.
  - **Its driver can still get out.** Every stock `PED_OUT_OF_CAR` on a
    locked car comes after its `UNLOCK_DOOR`, so no script depends on it.
  - **An entry under way finishes**, and locking the car the player is
    driving does nothing: no stock script does either.
  - **A doorless vehicle** stays passed over, as before, even when
    unlocked.
  - **Names that are not a car change nothing.** [103]'s three convoy cars
    are made by `CAR_ON` and locked, and `3671 LOCK_DOOR 950`
    locks the first again where the second, 960, was meant. Each is then
    "unlocked" through its `CARWAIT_TRIG` (`1020 CARWAIT_TRIG 3920 950`,
    `3921 UNLOCK_DOOR 1020`), whose second number is the car. What the
    original reads from a trigger's record there is unknown; the VM
    unlocks nothing.
- **`SET_NO_COLLIDE`** keeps the car `p1` names from harm, and
  **`SET_COLLIDE`** (in no stock section) undoes it; each pays `p5` and
  takes `p2`. The name misleads: AmiGTA1 reads it as "cannot be damaged"
  (the original's `car+0x11f = 99`), so the car still collides, but a ram,
  a bullet or a fire does it no damage, while a burst, `EXPLODE_CAR` or a
  blast still wrecks it. Of the 15 stock uses, five guard a `FUTURECAR`
  just made and locked (`4320 PARKED_ON 1200`, `4322 LOCK_DOOR 1200`,
  `4330 SET_NO_COLLIDE 1200`), and most of the rest follow a `DESTROY` of
  the same car, where the wreck takes no more harm anyway. These are
  guesses:
  - **An unmade car**, or a name that is no car, changes nothing, and the
    command still pays and takes `p2` (AmiGTA1).
  - **A released car keeps the guard.** `RESET` and `FREEUP_CAR` clear
    the lock but not this, as in AmiGTA1; the flag goes only when the
    fleet slot is reused.
  - **The car he drives** is not in the fleet, so the guard does not
    follow him into it; every stock guarded car is locked or wrecked.
- **`HUNTON`** `car next mode target pay` makes car `p1` hunt the player,
  and **`HUNTOFF`** `car next` makes it drive on as traffic again. Each
  pays `p5` and takes `p2`. The chase is the traffic port of AmiGTA1's
  hunter (`Traffic::hunt`): the car routes to his block as a pursuing
  police car does, and cuts in on him within five blocks. Mode `p3` is 1
  in every stock use. A mode-1 hunter stops within three blocks of him;
  mode 3, the kamikaze, starts a 40-tick fuse once it is within three
  blocks of him, and the fuse keeps running if he gets away. A mode of 0
  or less counts as 1. `p4` names the target: in every stock use it is
  the `PLAYER` declaration (209), and it is not read. Stock: [202]'s
  `3925 PARKED_ON 350` / `3926 DUMMYON 350` / `3927 HUNTON 350 0 1 209` …
  `3933 SURVIVE 0 0 0 750` / `3934 HUNTOFF 350`, and [203]'s
  `24250 HUNTON 14010 -1 1 209`. These are guesses (AmiGTA1, unprobed):
  - **An unmade car**, or a name that is no car, changes nothing, and the
    command still pays and takes `p2`.
  - **A parked car** is woken first, as by `DUMMYON`; a car already
    driving keeps its heading.
  - **A wreck, or the car he drives**, is left alone: the car he drives is
    not in the fleet.
- **`MODEL_HUNT`** `first next _ count _` sends kamikaze model cars after
  him (AmiGTA1's `GTA_CMD_MODEL_HUNT`). On arrival, each `FUTURECAR`
  labelled `p1` to `p1 + p4 - 1` is made as model 47 (the radio-controlled
  car), whatever its declaration says (the stock ones say 0). Each is made
  with a driver in it, fitted with a kind-3 bomb (it goes off when he gets
  in) and hunts in mode 3. A declaration already made, or not a
  `FUTURECAR`, is passed over. When `p2` is not -1, a child process carries
  on at the next line, with this one's keep class ([202]'s
  `1540 MODEL_HUNT 246 0 0 2` → `1549 MOBILE_BRIEF`). The other six stock
  uses give -1 and end their process there. The process then stays on the
  line for good. Each frame it turns off the hunt of any of its cars that
  is wrecked (each once), and it never pays. The model and the bomb are
  AmiGTA1's and unprobed. Four hunters (`1030 MODEL_HUNT 191 -1 0 4`) take
  all four of the world's bomb slots while they last.
- **`DUMMY_DRIVE_ON`** waits for a type-2 pedestrian to board car p1.
  Boarding happens independently of this process: [202] lines 259–262 poll
  `IS_PED_IN_CAR` before issuing the command. Once the driver has boarded,
  the car sets off as traffic, the process pays p5 and takes p2. Both the
  pedestrian's own label and a subsequent `GET_DRIVER_INFO` name the driver.
  The DOSBox-X measurements are in `M6B_PROBES.md`. The simulation uses
  a 24-original-pixel reach on each axis on the car's layer and seats the
  driver in one step; the door animation and its timing are approximate.
- **`DUMMYON`** gives the car `p1` names a driver, and it drives off as
  ordinary traffic. It then pays `p5` and takes `p2`. This follows AmiGTA1
  (`gta_traffic_wake`) and was not probed.
  - **A parked car** sets off the way its block's road arrows allow that
    is nearest its heading, trying north, east, south, then west on a
    tie. Where the road shows no way, it takes the nearest of the four.
  - **A car already driven** keeps driving. Either way, any `SENDTO`
    destination is dropped: [2]'s `5500 DUMMYON 215 -1 -1` ends a car's
    `SENDTO` run and lets it drive on as traffic.
  - **Its driver** is what `GET_DRIVER_INFO` waits for: [202]'s
    `4820 DUMMYON 1272` comes just before `4830 GET_DRIVER_INFO 1272 0
    4830 1274`, which repeats until there is one.
  - **The car stays the mission's,** kept however far away it goes, until
    `RESET` releases it.
  - **Left alone:** a wreck, the car the player drives or is getting into,
    an unmade car, and a name that is no car. The command still pays and
    takes `p2`.
  - Of the 55 stock uses, 32 name a car made by `PARKED_ON`, 21 one made by
    `CAR_ON`, whose driver already sits in it, and one a `PIXEL_CAR_ON` car
    in [203]. All have `p5` 0, and all but two have `p2` 0.
- **`SENDTO`** sends the car `p1` names to the block of `p4`'s place, then
  pays `p5` and takes `p2`. DOSBox-X measured it (`docs/M6B_PROBES.md`,
  SENDTO).
  - **The car drives itself there by road, stops, and stays,** with its
    driver in it. A sent car on a probe level stopped in its lane at the
    destination and was still there a minute later.
  - **The place** is a `DUM_MISSION_TRIG` in 43 of the 46 stock uses, which
    is also what notices the arrival. [102]'s `574` and `612` name a
    `DUMMY`, and [103]'s `6726` a `TRIGGER`. A `TARGET`'s pixels give their
    block. A place off the road is moved to the nearest road block within
    three.
  - **`p1` is the car.** [103]'s ten uses (`365 SENDTO 235 0 0 225`) name
    the trigger as `p1` and the car as `p4`; in the original their car is
    not sent, and it drives on as traffic. In the probe the original did
    change something else with those numbers, not visible on screen, which
    is not modelled.
  - **A disabled trigger is no place.** With its `DUM_MISSION_TRIG` not yet
    `ENABLE`d, the probe's car was not sent and drove on as traffic;
    enabled first, the same sequence frame for frame sent it. Every stock
    script enables the trigger just before it sends the car there
    ([202]'s `1596 ENABLE 275` / `1597 SENDTO 251 -1 0 275`). The VM sends
    nothing to a place whose declaration made a trigger that is disabled.
    Whether a started (fired) trigger is a place was not measured; the VM
    takes it as one.
  - **Not sent:** an unmade car, a name that is no car, a wreck, and the
    car the player drives. The command still pays and takes `p2`.
    `DUMMYON` drops a destination. `CAR_ON` and `PARKED_ON` cars are sent
    alike.
- **`EXPL_PED`** targets the pedestrian named by `p1`, pays `p5` and
  follows `p2`. Section [102] uses it on the player (label 85) and on
  a mission pedestrian (3810).
  - On foot, the explosion occurs at the pedestrian's current position
    and layer. In a DOSBox-X run with two adjacent civilians, the blast
    killed both. Their deaths earned 900 points at ×1, and
    `IS_GOAL_DEAD` identified the player as the killer of each. A second
    `EXPL_PED` on a body still in the pool killed a newly spawned bystander.
  - In the Bulldog from the `explode_car` probe overlay, both a player
    at the wheel and an NPC bound by `GET_DRIVER_INFO` stayed seated.
    After `EXPL_PED` on either driver, `IS_GOAL_DEAD` and `DESTROY`
    succeeded on the car. The Bulldog remained visibly intact and
    `GET_DRIVER_INFO` still found a driver. In the NPC run,
    `IS_GOAL_DEAD` on the pedestrian remained false. A control replacing
    `EXPL_PED` with `ARROW_OFF` kept the same vehicle alive in both checks.
    Targeting a passenger who boarded with `PED_BACK` also made the car
    satisfy `IS_GOAL_DEAD` while the player remained at the wheel. The VM
    stores this result by vehicle serial across checkpoints.
- **`EXPLODE_CAR`** blows up the car `p1` names, then pays `p5` and takes
  `p2`. Every stock use names a `FUTURECAR`, nearly always one the player
  has stolen: [2]'s bomb cars (`2948 EXPLODE_CAR 265`), [102]'s row of
  parked cars (`1055`–`1080`), and [203]'s car bomb, whose timer can run out
  while he drives it (`17282 SURVIVE 0 0 0 1500 0`, `17320 EXPLODE_CAR
  8000`). [203]'s `1190 EXPLODE_CAR 1000 0 0 0 20000` pays 20,000 for
  doing it on screen.
  - **What it does here is the owner's call, not a measurement.** In
    DOSBox-X the command ran (it paid), but the Bulldog it named stayed
    whole. That held with the player at its wheel, standing clear, and
    after he had been in it, and a pistol hit on it afterwards paid
    nothing (docs/M6B_PROBES.md, _EXPLODE_CAR_). That does not fit the
    stock scripts, so the owner decided: an exploded car behaves as any
    other exploded car, and takes no more damage after.
  - **Any other car** is written off in the fleet and goes up on the next
    game frame, the same tick here, with the usual blasts. It stays as a
    wreck, so `DESTROY` and `IS_GOAL_DEAD` see it dead.
  - **The car he drives** goes up as a car bomb in it does: he is thrown
    clear and the blast kills him. While he gets out it is still his; the
    write-off goes back to the fleet with it, and the fleet blows it up.
    A car he is getting into becomes a write-off that burns once he is in.
  - **Nobody is paid** for the blast (the measured rule: only a wreck the
    player caused pays). A burnt-out wreck takes no more harm, so a second
    `EXPLODE_CAR` on it does nothing. An unmade car, or a name that is no
    car, changes nothing; both pay and take `p2`.
- **`EXPL_LAST`** blows up the player's last car as `EXPLODE_CAR` blows up
  its car, then pays `p5` and takes `p2`. Only London uses it, always
  `0 0 0 0 0`. In `MISSUK.INI`, 730 waits for him in any car, 80 frames
  later 733 runs it, and 734 says "You dodgy fiddler!".
  - **Which car** was measured in GTA8.EXE (docs/M6B_PROBES.md,
    _EXPL_LAST_). It is the car `GET_CAR_INFO` captures for the `PLAYER`:
    the one he sits in, else the one he last got out of, else the car his
    `PLAYER` declaration names. Another parked car stayed whole each time.
    The VM's `last_player_car` holds it.
  - **He died** with it in GTA8.EXE: at the wheel, and standing at its door
    after he got out. Here it goes up as under `EXPLODE_CAR` above: the car
    he drives as a car bomb in it does, any other with the fleet's usual
    blasts.
  - With no car of his (no `PLAYER` car and none boarded), nothing
    happens; it still pays and takes `p2`.
- **`SETBOMB`** fits a bomb of kind `p4` to the car `p1` names, or takes
  its bomb away for kind 0, then pays `p5` and takes `p2` (AmiGTA1's
  `GTA_CMD_SETBOMB` and `script_setbomb`). The bomb is the bomb shop's
  (`World::bombs`, four slots), so it goes off as a bought one does. The
  stock kinds:
  - **1**, armed by the player's fire as a bought bomb is: [102]'s
    `5581 SETBOMB 213 0 0 1 0`, on a parked car before he steals it.
  - **2**, a five-second fuse (0x7d ticks at 25 Hz): [202]'s ten
    booby-trapped parked cars, whose `CARTRIGGER` runs `2902 SETBOMB 295
    -1 -1 2 0` as he gets in.
  - **4**, off once the car's damage is above 10 (measured,
    docs/M6B_PROBES.md, _Type-4 tanker bomb global_): [1]'s tanker,
    `1020 SETBOMB 230 0 0 4 0`, and five more.
  - **6**, the speed bomb, already armed: off once the car he drives is
    slow. [1]'s `3540 SETBOMB 297 0 0 6 0` follows the brief that tells
    him to keep his speed up; [1]'s `1160 SETBOMB 230 0 0 6 0` ends a job
    that has run out of time.
  - **0** disarms. [1]'s `3570 SETBOMB 297 0 0 0 20000` pays for it.
  - **Arming** starts the car's damage again from 0 (AmiGTA1, from the
    original's `car+0xf7`), wherever the car is: at his wheel, being got
    into, or in the fleet. A car keeps one slot; a second `SETBOMB` on it
    replaces the kind. With all four slots taken nothing is fitted.
  - **Nobody is paid** when a script's bomb blows up a car in the fleet
    (a guess, as `EXPLODE_CAR`: the player did not set it). A bought bomb
    still pays him.
  - An unmade car, or a name that is no car, changes nothing; it still
    pays and takes `p2`.
- **`ARMEDMESS`** and **`DISARMMESS`** show the `bomb_on` and `bomb_off`
  texts on the big card, as AmiGTA1 does (its `named_text`; where the
  original shows them is not measured), then pay `p5` and take `p2`. They
  come with `SETBOMB` in [1] and [2].
- **`CHANGE_BLOCK`** and **`CHANGE_TYPE`** edit the map at the
  `BLOCK_INFO` that `p1` names, `(x,y,z) a b`, then pay `p5` and take `p2`.
  The file's `z` counts down from the top, so the block is on layer
  `5 - z`. [102]'s bank job blows a 3×2 hole in the SANB bridge
  (`5705`–`5870`: each block's lid := 0, then the block above it := air);
  [202] and [203] build a wall across the street at (237,140–144) (`611`–
  `630`) and open one up at (29–30,9–10) (`708`–`739`); [202]'s
  `32400`–`32581` change 180 faces after its frenzy.
  - **What they write was measured** in GTA8.EXE's memory
    (docs/M6B_PROBES.md, _CHANGE_BLOCK_): `CHANGE_BLOCK` makes the low 16
    bits of `a` the block's type word and bits 16–23 its extra byte
    (`type_map_ext`: the traffic-light hint, remap, flips and railway).
    The faces are kept. A stock value fits in 16 bits, so it clears the
    extra byte; no stock edit's block had one set. `CHANGE_TYPE` makes face
    `a` (0 W, 1 E, 2 N, 3 S, 4 lid) tile `b` and changes nothing else. The
    original copies the block's record before editing it, so no other cell
    that shares it changes; `SimMap::set_block` does the same.
  - **Walking, driving and walls** follow at once: the edited cell's grids
    are worked out again. The city is drawn again where it changed: the
    16×16-block chunk is built again and only its faces are uploaded, so a
    run of 180 edits costs no more than a few chunks (a whole city takes
    about 6 ms to build). The pause map is drawn again too. Edits are in
    checkpoints already, as the doors' are.
  - **Guesses:** a face past the lid (`a` of 5 or more) changes nothing, as
    in AmiGTA1; a name that is no `BLOCK_INFO` changes nothing; both pay
    and take `p2`.
- **`EXPLODE`**, **`PLAIN_EXPL_BUILDING`** and **`EXPL_NO_FIRE`** set off
  a blast against one face of a block, then pay `p5` and take `p2`. `p1`
  names the declaration whose `(x,y)` is the block (a `DUMMY`; [102]'s
  bridge names `TARGET`s), and `p4` the face (0 W, 1 E, 2 N, 3 S; every
  stock value is 0–3). [1]'s bank job sets off 30 in a row (`1071`–`1100`,
  one a frame), [102] one before each pair of bridge edits (`5705`
  `EXPL_NO_FIRE 218`, then `CHANGE_TYPE` and `CHANGE_BLOCK`), and [103] a
  row of seven (`6705`–`6711`).
  - **As AmiGTA1 has them** (`gta_script_run.c`, `script_explode`; the
    owner's call, unmeasured): the blast goes off 20 px outside the face,
    at the height of whoever would stand beside it (else on the block,
    else at the player's), and lights two fires 10 px either side along
    the wall, for 250 ticks. `EXPLODE` also leaves rubble at the wall. The
    three are otherwise alike: `EXPL_NO_FIRE` lights its fires too.
  - The blast is not the player's: whoever it kills pays nothing and is no
    crime. It does not change the map; the scripts do that with
    `CHANGE_BLOCK` after it.
  - **Guess:** a name that is no declaration does nothing, and still pays
    and takes `p2`.
- **`ARROWPED`** reads the pedestrian slot named by `p1` and resets the
  arrow's easing. With a handle of -1 it leaves the previous marker in place.
  Both cases pay `p5` and take `p2`. In DOSBox-X, an unspawned `FUTUREPED 0
  512` selected slot 0. With -1 in place of 0 the fixed marker survived. Both
  runs jumped over a failure label and scored 137 (37 from the arrow, 100
  from the success branch).
- **`PED_ON`** on a `FUTUREPED` makes a mission pedestrian at its original
  pixel coordinates with the declaration's heading and `p4`'s clothing remap.
  Repeating it makes a second pedestrian and replaces the declaration's
  handle. A DOSBox-X run with `p5` values 13 and 17 for the two spawns scored
  only the subsequent arrow and success-branch rewards. The VM keeps the
  serial of each temporary spawn for cleanup. `PED_BACK` puts one into
  a car as a passenger.

  He takes the declaration's first number as his type, after the goal
  `p5` names, renumbered and acting as `CHANGE_PED_TYPE`'s (below). In 81
  stock uses `p5` is the `PLAYER`, and 102 make a man of a type other than
  0: [103]'s 770–775 are type 46, the player's gunmen, who walk to him. A
  DOSBox-X probe read types 0, 7, 9, 23 and 46 so made (docs/M6B_PROBES.md,
  _PED_ON types_). A type 7 with no goal runs from the player, and a type 9
  reads AI type 34 and stands. `p5` pays nothing.

  The declaration's height counts down from the map's top. At the stock
  `256` the pedestrian stands on the floor of layer 2, the street, where
  the player walks: GTA8.EXE's record holds 254 for a `PED` standing on the
  probe level's pavement, a column built as NYC's streets are
  (docs/M6B_PROBES.md, _PED declarations_). ppc-sim's first port gave
  layer 1, under the street, where a script pedestrian could not walk.
- **`PED_BACK`** sends the pedestrian `p4` names to the car `p1` names. He
  walks there and gets in by its back door as a passenger. The process takes
  `p2` at once, and the stock scripts then wait with an `IS_PED_IN_CAR` poll
  on him (`340 SURVIVE 40` / `341 IS_PED_IN_CAR 252 0 340 -1` in
  NYC's job 2). A DOSBox-X probe (docs/M6B_PROBES.md, _PED_BACK_) measured
  the following:
  - **He walks** at about 1.4 blocks a second.
  - **He is in** 22 px from the car's centre, at the door on its right-hand
    side; `IS_PED_IN_CAR` counts him from then.
  - **He leaves the pool** and is not drawn.
  - **He stays in** when the player gets out. Job 2 then says brief 1018
    ("Get ya fat bitch ass back here") and points back at the cab.
  - **A car with no back door** (a second door in the style's car table: a
    taxi has one, a Bulldog none) stops the original with error 224.254,
    "Attempting to send a ped to car with no back door". The VM stops the
    process there.

  ppc-sim walks him to the car's centre at pace 3 and seats him within 24
  px of it. Like a seated driver he has no pool slot. He goes where the car
  goes (`target_pixels`, `ARROWPED`) and dies when it is written off or
  gone (`IS_GOAL_DEAD`). `IS_PED_IN_CAR` reads the car's model, whoever
  drives it. These are guesses, not measured:
  - **`p3`** is taken when the ped is not made or is dead, or the car is not
    bound or is written off. [1]'s `p3` is its failure brief, 1019.
  - **A far car:** he walks however far it is. Every stock use comes after
    the player has driven up beside him.
  - **A moving car:** he goes after where it is now, and gets in when he
    reaches it.
  - **An empty car** still takes him. The stock scripts always check
    `IS_PED_IN_CAR <player>` first.
  - **A wrecked or gone car:** he dies with the car once seated. If it goes
    before he reaches it, he stops where he is.
  - **`p5`** is paid, as AmiGTA1 has it. Every stock `p5` is 0.

- **`PED_SENDTO`**, **`WAIT_FOR_PED`** and **`SET_PED_SPEED`** walk a
  mission pedestrian along a route (AmiGTA1's `GTA_CMD_PED_SENDTO` and
  `GTA_CMD_WAIT_FOR_PED`). In `PED_SENDTO where p2 p3 who 0` and
  `WAIT_FOR_PED where p2 p3 who 0`, `p1` is the place and `p4` the
  pedestrian; every stock `p5` is 0. A route is a pair per leg, as in
  `[1]`'s jogger: `1251 SET_PED_SPEED 237 0 0 3 0`,
  `1252 PED_SENDTO 389 0 -1 237 0`, `1254 WAIT_FOR_PED 389 0 -1 237 0`.
  - **Where to.** `p1` names a `TARGET` in 123 of the 131 stock
    `PED_SENDTO`s and 99 of the 100 `WAIT_FOR_PED`s; the rest are block
    declarations (`DUMMY`, `DUM_PED_BLOCK_TRIG`, `TRIGGER`). The place is
    read as `ARROW` reads it, a block corner nudged to its centre. `p4`
    names a `FUTUREPED` or `PED`, or a `DUMMY` bound to a driver by
    `PED_OUT_OF_CAR` (`[202]`'s witness).
  - **`PED_SENDTO`** is an order, not a wait. He walks straight at the
    place, stepping round walls, at his `SET_PED_SPEED` pace (2 when none
    was set), and stands there. It takes `p2` at once, unpaid, as
    AmiGTA1's does; a `PED_BACK` walk he was on is given up. Ten stock
    lines take a `p2` of -1, ending the process once he is sent.
  - **`WAIT_FOR_PED`** waits until he is within half a block of the place
    (AmiGTA1's tolerance, z not looked at: most `TARGET`s are at z 192
    while their pedestrians stand at 256), then pays `p5` and takes `p2`.
  - **`p3` when he is dead** (decided from the mission data, no probe; a
    guess for `PED_SENDTO`). AmiGTA1 has no failure branch: it waits for
    good, and moves on when he was never made. But `p3` cannot mean "not
    there yet": it is -1 in 79 lines, the line's own label in 9 and a label
    the section lacks in 2. Read as "he is dead or gone", each fits.
    `[203]`'s guards walk their squares for good (402–458,
    `KEEP_THIS_PROC`, the last wait's `p2` back to the first leg) and a -1
    ends the loop of one killed; `[103]` 7800–7870 moves on to the next
    walker's leg with a `p3` of 0; and the waits on their own label
    (`[103]` 5910, `[203]` 3420–3450) stay put while a separate watcher
    fails the job. `PED_SENDTO` likewise takes `p3` (0 or -1 in every stock
    line) for a pedestrian not made, seated or dead.
  - **`SET_PED_SPEED who p2 p3 pace`** sets the pace, 2 to 4 in the stock
    lines (walk, jog, run); a walk under way takes it at once (`[1]` 1267
    sets the fleeing jogger running). A pedestrian not made is left alone.
    It pays `p5` and takes `p2`. ppc-sim's paces are the pool's own (pixels
    a tick), not measured against the original.
  - **Doors.** The last leg of `[2]`'s nine-leg walk (8266–8341, ped 255)
    ends inside door 276's block, which `8332 OPEN_DOOR` has opened. On the
    real map he gets within half a block of it and the job goes on to its
    "You missed!" (2500), so a walker needs no door rule.
  - **Guesses:** he keeps his type and gun, and a gunman does not shoot
    while he walks; once there he stands, as type 0 does. The walk, the
    pace and the stand are carried by the pedestrian pool, so a checkpoint
    mid-walk resumes it.
- **`CHANGE_PED_TYPE`** gives the pedestrian `p1` names the script's type
  `p4`, after the goal `p5` names, and takes `p2` without pay (AmiGTA1's
  `CHANGE_PED_TYPE`; it never takes `p3`). A pedestrian not made, or a
  driver still in his seat, is left as he is. The goal is read only when
  `p5` is above 0: the `PLAYER`; a made pedestrian, followed where he goes;
  or the place of anything else (a car, a pedestrian not made yet). A
  type 2 sent to a car that was never made, or is gone, has nothing to
  board and stands.

  In the stock scripts (970 lines, every section), `p1` names a
  `FUTUREPED` 839 times, a `PED` declaration 92, a `DUMMY` 27 and a
  `FUTURECAR` 12. The commonest `p4`s are 4 (178), 22 (117), 25 (101),
  7 (100), 8 (96) and 42 (70); `p5` is the `PLAYER` about 690 times.

  **What each type becomes.** GTA8.EXE renumbers the script's type into its
  own AI type, and the AI type decides what a kill pays. Both were read from
  RAM for every type the stock scripts use (docs/M6B_PROBES.md,
  _CHANGE_PED_TYPE numbering and score_); a script can never make a Hare
  Krishna. What each does comes from the mode the same dumps read, the
  scripts around each use and the briefs beside them:

  | Type | AI type | The original (mode) | ppc-sim | What the scripts use it for |
  | ---: | ---: | --- | --- | --- |
  | 0 | 25 | stands (3) | stands | waiting for a `PED_SENDTO`, or after a failure |
  | 1, 21 | 24 | stands and fires (3) | gunman, bursts | police-style attackers of the player |
  | 2 | 53 | walks to the car (4), then boards it (7) | walks to the car and boards as its driver | before a `DUMMY_DRIVE_ON` |
  | 4 | 25 | walks (3) | walks about as a passer-by | after `WAIT_FOR_PED` arrives; a line's leader |
  | 5 | 25 | follows (4) | keeps behind the ped (or the player) | escorts, guards; a line's followers |
  | 6 | 36 | walks about (2) | walks about | the D.A. "out jogging" |
  | 7 | 25 | runs from the player (1) | runs from the goal for good | "Don't let 'em get away!" |
  | 8, 24 | 28 | closes in (4) | gunman, closes in | attackers of the player |
  | 10 | 35 | walks about (2) | walks about | "jump to his death" (the jump is not ported) |
  | 11 | 49 | walks to the ped (4) | guard: fires at the goal from where he stands | ATF agents at the boss |
  | 12 | 48 | stands (3) | guard: fires at his car | men and a car, a set-up |
  | 13 | 57 | hardly moves (4) | gunman, closes in on his car | as 12 |
  | 22 | 26 | stands and fires (3) | gunman, bursts | "Kill him, and make it hurt!" |
  | 23 | 27 | stands and fires (3) | gunman, bursts, no miss | a guard ("You're on private property!") |
  | 25, 26 | 29, 30 | closes in (4) | gunman, closes in | attackers of the player |
  | 41, 42 | 41, 44 | stands (3) | the player's guards, bursts | a gang war in [203] |
  | 44–46 | 43, 45, 47 | walks to the ped (4) | the player's gunmen, close in | hitmen, "Kill Paco NOW!" |

  The gunmen's kinds and aim are AmiGTA1's `gta_peds_set_gang` (1 and 21:
  bursts, 8 px off; 22: 4 px; 23: none; 8, 24 and 27–40: single shots
  closing in, 8 px; 25: 4 px; 26: none); any other type puts his gun away
  (ours: AmiGTA1 leaves it). A hunter with no goal stands.

  **How they fire** (docs/M6B_PROBES.md, _Gang roles: how the gunmen
  fire_, `gang_fire_<type>` and `gang_fire_offscreen`): a standing gunman
  fires the moment he is made, then pairs, the second shot 15 frames after
  the first and the next pair 50 frames on, as AmiGTA1 has it. At a man on
  foot the side of the miss changes with each pair, the first pair south of
  a man west of the gunman, and some shots are true: with 4 px of miss every
  4th, with 8 px the 4th, the 11th and every 14th after (AmiGTA1: every
  other shot each way, true once in 12 or 7). He fires from up to about 4
  blocks east or west and 3 north or south, beyond the view (about 3 by
  1.85 at rest): from 4.3 and 3.5 he did not. ppc-sim's box is that one, a
  little narrower than AmiGTA1's (about 5.9 by 3.75). The closing kind is
  AmiGTA1's, as the owner knows it (2026-12-12): a shot about every 9 s
  from afar, about every 0.7 s within half a block (a block and a half of
  a car). Taken, not seen: the order is shared by every gunman, and the
  closing kind's follows it.

  **The guards and the player's friends** follow Carnage3D's `docs/ped.txt`
  (Cerbera's study; the owner's call, 2026-12-04): 11 "shoots without
  chasing" and 12 is a guard who "shoots at vehicle TARGET", both standing
  and firing bursts, 8 px off; 13 "will chase the TARGET", single shots
  closing in, 8 px. 41–43 are the player's guards and 44–46 his
  assassins, bad, good and excellent as 21–26 are (8, 4 and 0 px). A
  gunman whose goal is a pedestrian or a car the script made follows it
  where it goes and fires at it (`Peds::aims`, carried in a checkpoint as
  an `AIM1` tail). Once it is dead, written off or gone he stands with his
  gun down. At a place he holds fire.

  **Sides** (`ppc_sim::peds::Side`, Carnage3D's notes): the enemy's guards
  and assassins (1, 8, 11–13, 21–40) and the player's friends (41–46). A
  bullet passes through the shooter's own side: the enemy's through the
  enemy, the player's and his friends' through his friends, and a friend's
  through the player. Everybody's bullets kill the script's other people
  and the passers-by. Flames, blasts and being run over hurt anybody.
  Guesses: a friend's bullet passes through other friends (the notes say
  nothing), and a friend's guard with no goal does not look for enemies of
  his own.

  **What a kill pays.** By the AI type, as docs/M6B_PROBES.md §5 tables it,
  with what the probe measured where it differs: 24 and 26–30 double (as
  type 9 does), 48 doubles from five times as much, and 41, 43–45, 47 and
  49 pay the player nothing (§5 reads a flat 10,000 there). The rest pay as
  passers-by. ppc-sim keeps each changed ped's type outside the pool's wire
  format and its checkpoint as a `TYP1` tail, as it keeps who killed whom.
- **`PED` declarations** stand in the level from its start: GTA8.EXE makes
  every one when the level loads, before any passer-by, with or without
  the `1`, in the water or off the map, each turned and dressed as it says
  (docs/M6B_PROBES.md, _PED declarations_). No stock `PED_ON` names one.
  Each then takes its type as `CHANGE_PED_TYPE` would give it (the stock
  ones are 0, 4 and 5), and a type 5 follows the pedestrian its fourth
  number names: [203] builds its lines of four that way. ppc-sim makes them
  in `World::start_mission` after the `PARKED` cars (`Vm::place_peds`),
  and not again on a checkpoint's restore, which carries them.
- **`ARROW_OFF`**: clears the arrow, pays and moves on by `p2`.
- **`DOOR_ON`** and **`DOOR_OFF`**:
  - Treat `p1`'s handle as a door index.
  - While the door is opening or closing (state 2 or 3) these refuse, and the
    process stays on the command.
  - Otherwise the door is turned on or off (see _Doors_), and the command pays
    and moves on by `p2`.
  - Both commands also operate on specific doors and barriers. The VM uses
    AmiGTA1's opening ranges and vehicle checks: a basic barrier admits any
    car within one block, a barrier requires an emergency model, and a model
    barrier requires the declared model. A specific door (three blocks) or
    barrier (two blocks) checks the named car once it exists and requires the
    declared paint colour when supplied.
  - Following AmiGTA1, `DOOR_ON` advances past the two `DUMMY` declarations
    used in NYC section [2], leaving nearby barriers alone.
- **`OPEN_DOOR`** (DOSBox-X probe): `p1`'s declaration holds a door index.
  Opening starts from the first frame even if the door is already opening,
  open, or closing. The command pays `p5` and takes `p2` in the same frame.
  It works with automatic operation on or off and leaves that setting alone.
  - A probe with one door and a `COUNTER` of 0 opened that door. A counter of
    18 selected an unused slot and still took `p2` and paid. A handle of -1
    took `p3` without pay.
  - An absent declaration label faulted in the DOS run; the VM logs the
    command and waits there (and also waits on handles outside the 64-slot
    table other than -1).
- **`CLOSE_DOOR`**: `p1`'s door starts to shut, whatever it was doing; then it
  pays and takes `p2`. With a handle of -1 it takes `p3`. The VM loads the
  gate animation fields as in AmiGTA1. Specific doors use eight frames, while
  barriers specify their own frame count.
- **`GENERAL_ONSCREEN`**:
  - Tests `p1`'s position (in whole pixels) against the root player's view
    rectangle (see _The view rectangle_), edges included.
  - Following AmiGTA1's `live_pos`, the VM reads a bound car or player's
    current position each time and uses declaration coordinates otherwise.
    Mission pedestrians currently use their declaration coordinates.
  - Inside, it pays and takes `p2`; outside, it takes `p3`. NYC's
    opening gives `p3` its own label, so it waits there.
- **`MPHONE`** (see _Phones_): rings `p3` phones, labelled `p1`, `p1 + 1` and
  on, until the player answers one or goes out of reach. It never pays. In
  one section the labels name no `TELEPHONE`.
- **`ANSWER`** (see _Phones_): `p1`'s phone rings `p4` times, a ring every 51
  frames. Answering takes `p2`; once it has rung out it takes `p3`. It never
  pays.
- **`MOBILE_BRIEF`**: shows text `p5` to the root player and moves on by `p2`.
  A `p2` of -1 ends the process and re-arms its trigger.
- **`BRIEF`**: shows text `p5` (as a 16-bit key) by the phone icon (see
  _Briefs_) and moves on by `p2` without pay. A key below 1000 is a fatal
  script error (`-246`).
- **`PARKED_ON`** (see _Cars_): spawns `p1`'s `FUTURECAR`. With a car made, it
  pays and takes `p2`; with none, `p3`. GTA's scripts give it a `FUTURECAR`
  every time, and `p4` is always 0.
- **`PARKED_PIXELS_ON`** spawns an empty mission car at the pixel coordinates
  of target `p1`. Its two declaration numbers give the model and turn. Paint
  0 uses the base colour, and paints 1–12 select the model’s style remaps.
  The label becomes a car binding. Success pays `p5` and takes `p2`.
  Both stock calls run consecutively in [103] at labels 18920 and 18930.
  Staging the section in DOSBox-X with a score marker at their destination
  (19500) produced the marker payout.
  - In a probe with model 18 at (8240,8224), changing `p4` from 0 to 3
    selected palette 16, the model’s third remap. Running the command twice
    changed the declaration’s car handle from 101 to 102 and paid both
    times. A single-spawn control kept handle 101. The simulator uses the
    declared model again on a repeat and releases the old binding.
  - A probe spawning model 18 at successive targets exhausted car creation.
    GTA8 exited with error 78.83. The simulator logs the allocation failure
    and takes `p3` without payment, following its `PARKED_ON` convention.
- **`PIXEL_CAR_ON`** spawns an occupied mission car at the pixel coordinates
  of target `p1`, using its declared model and turn. The driver sits in the
  parked car. The command binds the car to the target label, pays `p5` and
  takes `p2`. Section [103] places five coaches this way at labels 290–330.
  Section [203] uses it once at 16003.
  - In DOSBox-X, a model-18 target at (8240,8224,256), turned 256, gave
    palette 0 with `p4 = 0` and palette 16 with `p4 = 3`. The success
    branch paid a 1,000-point marker. One spawn paying 11 produced 1,011
    points and handle 225. A second spawn on the same label paying 17
    produced 1,028 points and rebound it to handle 226.
  - On that repeat, the original used 225 (the previous handle) in the
    new car’s model field. As for `PARKED_PIXELS_ON`, the simulator uses
    the declared model on repeat. All six stock commands use distinct targets.
  - A stress probe issuing successive spawns exited GTA8 with error 182.228
    (invalid command at physical line 0). It did not establish the original’s
    allocation-failure branch. The simulator follows its pixel-car convention:
    preserve the previous binding, skip payment and take `p3`.
- **`CAR_ON`** (see _Cars_): as `PARKED_ON`, with a driver sitting in the car
  (DOSBox-X, `docs/M6B_PROBES.md`, CAR_ON).
  - **The car stays where it was made** until `DUMMYON` drives it off: on a
    probe level it stood 21 s on a road where traffic drives off at once.
  - **`GET_DRIVER_INFO` finds its driver at once,** with no `DUMMYON`
    first, as [103]'s `5500`–`5502 CAR_ON` / `5516 GET_DRIVER_INFO 1280 0
    5593 1350` need.
  - **A player who takes it** pulls the driver out, as from any occupied
    car (the [2] and [202] jobs that `STEAL` one). This is a guess.
  - **Pays** `p5` as `PARKED_ON` does; `p5` is 0 in all 42 stock uses.
    AmiGTA1 makes the car empty, as `PARKED_ON`, and does not pay.
- **`SPEECH_BRIEF`**: shows text `p5` (as a 16-bit key) by the talk icon (see
  _Briefs_) and moves on by `p2` without pay.
- **`PARK`** (see _Cars_): waits for a car parked in `p1`'s garage, then pays
  `p5` and takes `p2`. The VM uses the door record for `p1`, including
  specific doors and barriers. Of the 51 stock calls, 19 name a specific door
  and 32 name an ordinary door.
- **`IS_PED_IN_CAR`**: if `p1`'s ped is in a car and, with `p4` above -1, the
  car's model matches `p4`, it pays and takes `p2`. Otherwise, or with a
  handle of -1, it takes `p3`. GTA's scripts name the `PLAYER` in all but 24
  uses (`FUTUREPED`s, once a `DUMMY`). A made pedestrian on foot takes `p3`.
  A driver bound by `GET_DRIVER_INFO` or a `PED_BACK` passenger is in his
  car, and `p4` is that car's model (`2482 IS_PED_IN_CAR 281 0 2482 78`
  names a `FUTURECAR 78`).
- **`GET_CAR_INFO`** copies the car associated with p1 into declaration p4,
  which becomes a `CAR`. Success pays p5 and takes p2. All nine stock calls
  name the player. In [203], command 24081 captures the car and 24082 sends
  a pedestrian to board it with `PED_BACK`.
  - A DOSBox-X probe on the `getin` map put the starting car, a bike, in
    slot 2 and a Bulldog by the player in slot 1. With the player on foot,
    a capture wrote slot 2. After he boarded the Bulldog, a second capture
    wrote slot 1. After he got out, a capture into a fresh dummy still wrote
    slot 1. The three captures paid 400, 200 and 800 respectively.
  - An unmade or on-foot NPC took p3 without pay and left the destination
    untouched. A seated passenger in the `ped_back` scenario took p2 and
    paid 400. A driver bound by `GET_DRIVER_INFO` also took p2, paid 400,
    and wrote the slot of the car created by `CAR_ON`.
  - The VM reuses the fleet serial. A temporary alias is cleared at
    mission cleanup without releasing the underlying vehicle.
- **`CHECK_CAR`**: if the root player is driving `p1`'s car and, with `p4`
  above -1, the car's paint colour matches `p4`, it pays and takes `p2`;
  otherwise `p3`. NYC command 4084 asks for colour 3 after directing
  the player to a `SPRAY 3` shop. Colour 0 selects the base paint. The VM
  compares the fleet serial and reads the current paint on each visit. A
  declaration without a bound car takes `p3`, including the single `HELLS`
  target while its bike is unspawned.
- **`REMAP_CAR`** repaints `p1`'s car to paint `p4`, then pays `p5` and
  takes `p2`. Only London uses it: 45 lines, paints 1 to 6, on cars the
  script made with `PARKED_ON` (30) or `CAR_ON` (15). In `MISSUK.INI`'s
  [4], 3298–3307 paint ten new cars 1 and 3 in turn.
  - **Measured** (docs/M6B_PROBES.md, _REMAP_CAR_): in London's
    `gta8_uk.exe`, `REMAP_CAR 1 103 104 3 10` paid 10, took `p2`, and the
    car took the style's third remap. `CHECK_CAR` then matched paint 3, so
    `p4` numbers paints as `SPRAY` and `CHECK_CAR` do. GTA8.EXE paid and
    took `p2` too, but left the car's own colours; ppc-sim follows London,
    the only user.
  - Paint 0 brings back the car's own colours. A paint outside 0–12 (13
    and -1 were measured), or an unmade car, changes nothing; each still
    pays and takes `p2` (`gta8_uk.exe`, the same probes). The paint stays
    with the car wherever it is: at his wheel, being got into, or in the
    fleet.
- **`IS_GOAL_DEAD`**: if `p1` has no health left, it pays and takes `p2`,
  otherwise `p3`. Health by `p1`'s kind:
  - a car (`CAR`, `PARKED`, `MODEL`, `ESCORT`, `ESCORTED`, `STOPPED`,
    `HELLS`): 0 once its record is gone, otherwise `max(0, 100 - damage)`;
  - a person (`PED`, `PLAYER`, or a spawned mission ped): 0 once dead,
    otherwise current health;
  - every other kind: 100 (so an unspawned `FUTURECAR` or `FUTUREPED` is
    treated as alive).

  The VM takes `p3` for a declaration without a bound entity, as in AmiGTA1. A
  bound car whose fleet record has disappeared takes `p2` and pays. It
  shares the following death rules with `DESTROY`:
  - a pedestrian spawned by `PED_ON` (or rebound by `PED_OUT_OF_CAR`) is dead
    once shot, run down, burnt or gone;
  - a seated driver bound by `GET_DRIVER_INFO` is dead once his car is.

  In GTA's 925 calls, `p1` names a `FUTUREPED` that `PED_ON` spawns 569
  times, so most of the scripts' "is he dead yet" checks are on people. The
  144 on `PED` declarations ask about pedestrians made when the level
  loads. A mission pedestrian who has gone under the water counts as dead:
  GTA8.EXE's answer for a `PED` put in the water was "dead" a second in.

  **The killer.** With `p4` above 0, a spawned mission ped must also have
  been killed by `p4`'s declaration: the `PLAYER`, or another spawned ped.
  Player, car and seated-driver targets ignore `p4`.
  - ppc-sim records the killer of each named ped (`Peds::killers`, by
    serial; the original keeps it on the ped). The latest fatal cause wins:
    - the player: his bullets, flames and blasts, and running a ped down;
    - a ped: that ped's bullets and flames.
  - Trains, burning wreckage and drowning record nobody. Neither does a blast
    set off by a ped's rocket, because the blast does not know its shooter.
  - A killer nobody has bound, and a seated driver as the target, never
    match.
  - Only four stock calls use a killer, all in MIAMI [102]:
    - `23560`, `23672` and `23680` wait for the `PLAYER`, 85, to kill made
      peds 11810 and 11800;
    - `23620` waits for 11800 to kill 11810.

    All four name their own label in `p3`, so they keep waiting. Twelve
    calls have `p4` = -1, which asks nobody.
  - `World::checkpoint` saves the killers in their own `KIL1` tail. Older
    checkpoints load with no killers recorded. State hashes include the
    killers only once a named ped has died, so earlier runs hash as before.
- **`PED_WEAPON`** gives the made pedestrian `p1` names the gun `p4`, then
  pays `p5` and takes `p2` (AmiGTA1's; it never takes `p3`, which the stock
  scripts set to 0 or -1). One not made, seated or dead is left alone.
  - **The numbers** are the weapon crates' (`ped_weapon.probe`,
    docs/M6B_PROBES.md): 1 pistol, 2 machine gun, 3 rocket, 4 flamethrower.
    The record keeps the number as given (`+0x59`). With none given (0) a
    gunman fires the pistol. The stock scripts give 2 on 157 lines, 3 on 7
    and 4 once.
  - **What he does with it** is his type's. A gunman fires the gun; anyone
    else carries it. With the flamethrower, a standing gunman fires one puff
    about every 2.2 s (`FLAME_STAND_COOL`), which from afar goes out short
    of the player; one who closes in stops half a block off and fires a
    stream (`FLAME_STREAM_COOL`) from the moment he is there. A ped's flame
    sets the player alight on foot and goes on through him; his car stops
    it. Otherwise his rate of fire is AmiGTA1's whatever the gun (not
    measured).
  - ppc-sim: `Op::PedWeapon`, `ScriptWorld::ped_weapon`,
    `weapons::ped_gun`.
- **`PED_POLICE`** dresses the made pedestrian `p1` names in the police
  uniform (`uniform = true`, `remap = 0`, using the police sprite set) without
  giving him the police brain (`cop = false`, so he does not arrest and killing
  him increments no cop-kill heat or stats), then pays `p5` and takes `p2`
  (AmiGTA1's; it never takes `p3`).
  - **Low-speed car collisions (`ped.txt`):** unlike ordinary pedestrians who
    slide over or are shoved aside below `RUN_OVER_SPEED`, a `PED_POLICE` ped is
    squashed by any moving car (`speed != 0`), while a stationary car still
    leaves him unharmed.
  - **Seated drivers:** 17 of the 19 stock uses dress a `FUTUREPED` just
    spawned by `PED_ON` (in `[102]` `1187–1190`, overriding `PED_ON`'s remap
    `33`; in `[103]` `20510–20710`, after `PED_WEAPON 2`). The remaining 2 uses
    in `[103]` (`4840`, `5880`) name a `DUMMY` bound to a seated driver via
    `GET_DRIVER_INFO` before `PED_OUT_OF_CAR` runs on the car; the VM records
    the car in `seated_police` (saved in checkpoints under `POL1`) and applies
    `ped_police` when the driver steps out.
  - **Stock uses (19):** `[102]` (6: `1004`, `1005`, `1189`, `1190`, `5053`,
    `5054`), `[103]` (10: `4840`, `5880`, `20010–20710`), and `[202]` (3:
    `3314`, `3384`, `3454`).
  - ppc-sim: `Op::PedPolice`, `ScriptWorld::ped_police`, `Peds::set_uniform`.
- **`KILL_PED`** takes the made pedestrian `p1` names out of the world, then
  pays `p5` and takes `p2` (AmiGTA1's `KILL_PED`, which calls
  `take_mission`). He leaves no body, and nobody is paid or wanted for him.
  - **He counts as gone.** His serial stays bound, so `IS_GOAL_DEAD` and
    `DESTROY` on him pay afterwards. The stock scripts rely on this. Before
    every `KILL_PED` that ends a walk, they stop the side process watching
    for his death (`[2]` 9599, `[102]` 1402, `[103]` 5915, `[202]` 2594 and
    2603), or it would pay or fail the job as if he had been killed. The
    cleanups in `[202]` and `[203]` (902–980) wait on the same peds in
    `IS_GOAL_DEAD` after taking them away.
  - **Vanishing, not dying** (decided from the mission data, no probe). Of
    the 54 stock lines, about 45 are cleanups guarded by `IS_GOAL_DEAD` and
    `GENERAL_ONSCREEN`: the ped is taken away only while alive and out of
    sight. The rest end a `PED_SENDTO` / `WAIT_FOR_PED` walk to a `TARGET`
    at z 192, and the briefs that follow have him alive indoors. In `[2]`,
    Dumb Kurt walks through door 280, `CLOSE_DOOR` follows, and the job
    fails with "You missed!". In `[102]`, Wun Tun Chun reaches "one of Jimmy
    the Shovel's hideouts". In `[202]` 13742, the witness "made it to the
    court". `[202]` 2603 takes the ped away on screen on purpose, once the
    player has followed him there. The only unguarded pair, `[103]`
    7360/7370, sits in a scene nothing starts: no line jumps to 7170 or
    `KICKSTART`s it, and its briefs are the placeholder 2001.
  - An arrow following him goes out, as in AmiGTA1. His pool slot can be
    reused by another ped, and the declaration's handle becomes -1.
  - **Guesses:** a ped not made, a driver or passenger still in his seat,
    and a ped already dead are left alone; it still pays and takes `p2`.
    Every stock use names a ped on foot (after `PED_ON`, `PED_OUT_OF_CAR`
    or a walk) or, in `[2]`'s cleanup of 350 and 352, one never made.
- **`DESTROY`** (from AmiGTA1: `IS_GOAL_DEAD` without the killer test, with
  `p4` as a timeout):
  - On arrival the state becomes `p4 + 5` if `p4 > 0`, otherwise 0 (as for
    `STEAL`).
  - Once `p1` is destroyed, it pays `p5` and takes `p2`, even on the expiry
    frame. A target is destroyed when:
    - it is the player and he has no health left;
    - it is a bound car that is written off or gone;
    - it is a pedestrian spawned by `PED_ON` (or rebound by
      `PED_OUT_OF_CAR`) who is dead or gone.
  - The VM has no pool slot for a driver bound by `GET_DRIVER_INFO`, so he
    counts as dead once his car is written off or gone. A probe has not yet
    checked this.
  - Until then, with `p4 > 0` it takes `p3` after `p4` frames (arrival frame
    included). With `p4 ≤ 0` it waits indefinitely. An unbound target (an
    unspawned `FUTURECAR` or `FUTUREPED`, or a `TARGET`, `TRIGGER` or `DUMMY`
    nothing has bound) keeps it waiting.
  - GTA's 452 calls name 266 `FUTUREPED`s, 159 `FUTURECAR`s, 19 `DUMMY`s
    (drivers and `GET_CAR_INFO` cars), 5 `TARGET`s (`PIXEL_CAR_ON` cars), 2
    `PARKED_PIXELS` and 1 `TRIGGER`.
  - `p4` is 0 in every call but `[203] 2200 DESTROY 741 0 2200 750 0`, which
    restarts its own 750-frame wait.
  - 386 calls set both `p2` and `p3` to 0, so the command must wait rather
    than fall through. The 60 calls with `p3 = -1` therefore never end their
    process while the target lives.
- **`ARROWCAR`**: if `p1`'s handle is not -1, the arrow follows that car (see
  _The arrow_), then pays and moves on by `p2`. The VM follows AmiGTA1 in
  changing the marker only when the declaration has a bound car.
- **`STEAL`**:
  - On arrival the state becomes `p4 + 5` if `p4 > 0`, otherwise 0 (same
    convention as `IS_POWERUP_DONE`).
  - Once the process's player is at the wheel of `p1`'s car (door shut behind
    him, ped alive and seated as driver; see _In a car_), it plays sound 17,
    pays and takes `p2`.
  - Until then, with `p4 > 0` it takes `p3` after `p4` frames (arrival frame
    included), even while the declaration has no bound car. With `p4 ≤ 0` it
    waits indefinitely (whereas `IS_POWERUP_DONE` takes `p3` immediately).
  - GTA's scripts give it `FUTURECAR`s, `PARKED` and `HELLS` cars, and
    `DUMMY`s; `p4` is 0, 100, 200 or 3000.
- **`POWERUP_ON`**:
  - Reads `p1`'s `POWERUP` kind, amount, and position and spawns a crate (see
    _Crates_).
  - Moves on by `p2` without pay, whether or not a crate was made.
  - All 1,092 single-player calls name a declared `POWERUP`. In sections
    [102] and [103], 56 of those declarations have the flag touching the
    opening parenthesis, as in `9000 1(122,155,1) POWERUP 13 0`. For a
    missing label in a custom script, the VM uses declaration record 0.
  - AmiGTA1 refuses a second crate on the same `POWERUP`; the original creates
    one.
- **`POWERUP_OFF`**: removes the first crate at `p1`'s exact x and y, whether
  or not one exists, then pays and moves on by `p2`.
- **`IS_POWERUP_DONE`**:
  - On arrival the state becomes `p4 + 5` if `p4 > 0`, otherwise 0.
  - If the crate at `p1`'s place is gone, it pays and takes `p2`.
  - If it is still there and `p4 > 0`, the state counts down and `p3` is taken
    when it reaches 5 (`p4` frames, counting the arrival frame).
  - If it is still there and `p4 ≤ 0`, it takes `p3` immediately (AmiGTA1
    waits indefinitely instead).
  - For kind 15 it plays sound 12 when taking `p3`: `VOCALCOM` line 12, as
    a mission "sound N" is that bank's line N (STEAL's 17 is `0x11`).

## Triggers

There are up to 210 trigger records, numbered in load order. A declaration
that creates a trigger stores the trigger index in its handle. Every trigger
starts armed (state 1), but `DUM_MISSION_TRIG`, `GUN_SCREEN_TRIG` and
`CARWAIT_TRIG` start disabled (state 4), as DOSBox-X found them
(`M6B_PROBES.md`):

| Field    | Holds                                                                  |
| -------- | ---------------------------------------------------------------------- |
| state    | 0 firing, 1 armed, 2 waiting, 3 started, 4 disabled                    |
| type     | trigger type, 0 to 33                                                  |
| line     | the command label to start (a `TRIGGER`'s first number)                |
| extra    | -1, or the third number for watch/special trigger types                |
| block    | `(x, y, z)` block coordinates                                          |
| radius   | trigger radius in blocks (a `TRIGGER`'s second number)                 |
| delay    | optional delay (puts an armed trigger into state 2 while waiting)      |
| kill_proc| process to end when it fires (`SET_KILLTRIG`), -1 initially            |
| flagged  | the declaration's persistence flag                                     |

**Declaration kind to trigger type mapping:**

| Type | Declaration kind | Type | Declaration kind |
| ---- | ---------------- | ---- | ---------------- |
| 3    | `SPRAY`          | 19   | `MIDPOINT_MULTI` |
| 4    | `TRIGGER`        | 20   | `FINAL_MULTI`    |
| 8    | `BOMBSHOP`       | 21   | `DUM_PED_BLOCK_TRIG` |
| 9    | `CARTRIGGER`     | 22   | `MOVING_TRIG_HIRED` |
| 10   | `ONETRIGGER`     | 24   | `CARBOMB_TRIG`   |
| 11   | `MOVING_TRIG`    | 25   | `DAMAGE_TRIG`    |
| 12   | `MPHONES`        | 26   | `GUN_TRIG`       |
| 13   | `PHONE_TOGG`     | 27   | `GUN_SCREEN_TRIG` |
| 14   | `DUM_MISSION_TRIG` | 28 | `CARDESTROY_TRIG` |
| 15   | `CORRECT_MOD_TRIG` | 30 | `PEDCAR_TRIG`    |
| 16   | `CORRECT_CAR_TRIG` | 31 | `CANNON_START`   |
| 17   | `CLOCK_START`    | 32   | `CARSTUCK_TRIG`  |
| 18   | `CLOCK_STOP`     | 33   | `ALT_DAMAGE_TRIG` |

`CARWAIT_TRIG` derives its type from the declaration it watches. Doors do not
create triggers.

**Other declaration loading rules:**
- `COUNTER`, `TARGET` and `FUTURE` store their first and second numbers.
- `POWERUP` stores its kind and amount without spawning a crate; a crate
  exists only once `POWERUP_ON` names it.
- `FUTURECAR` stores its model and heading; its car exists only once
  `PARKED_ON` names it.
- `PARKED` spawns its car immediately, as `PARKED_ON` does (see _Cars_).
  `PARKED_PIXELS` does the same at a position in pixels (64 to a block):
  MIAMI's tank, 3000 at (15872,8384), stands at a block's corner.
- `HELLS` (NYC's bikes, `HELLS 41 256`) is read as a `PARKED`: its
  car stands from the start. Not measured; AmiGTA1 makes none. [2]'s
  `9330 STEAL 273` has him take one, which needs it to stand there.
- `FUTURE` keeps its two numbers, an object of the style's object list and
  its turn, for `DROP_ON` (which ignores the turn; see _Drop-offs_).
- `MISSION_COUNTER`, `SECRET_MISSION_COUNTER` and `MISSION_TOTAL` store their
  first number in both fields and in the level's mission counters.
- `CHOPPER_ENDPOINT` (MIAMI [202] and [203] only) is kept and nothing acts on
  it: no script of the base game or of London starts a helicopter
  (`START_CHOPPER` is in none). See `docs/M6B_PROBES.md`, helicopter.

**The scan** visits triggers in record order and skips disabled ones. For each
trigger it checks every player:
- **Player state.** When driving (state 0), the car's position is used; when
  on foot (state 2, including while getting in or out of a car — see _In a
  car_), the ped's position is used. A player in state 1 is skipped.
- **Range test** compares blocks inclusively: the player's block must lie
  within `x−r..=x+r` and `y−r..=y+r`, so a radius of 0 matches the trigger's
  own block. (AmiGTA1 rounds 0 up to 1 and measures from block centre.)
- **Per-type checks.** Type 4 (`TRIGGER`) has no extra check, so it fires on
  foot or in a car.
- **Firing.** An armed trigger in range transitions to state 0. Any trigger in
  state 0 then runs its type handler regardless of range, so a trigger whose
  handler leaves it in state 0 runs every frame. Type 4 starts its line with
  the player as parent, marking the trigger started (state 3).
- **Kill link.** After the handler, if the trigger's kill link is set (except
  type 33), that process ends too.

**`MPHONES` (type 12):**
- Its line is its first number and its radius its second.
- Skips a player driving model 47 (RC car). A trigger still in state 0 from
  the previous frame is reset to armed (state 1) and skipped.
- Does nothing while a phone is already ringing or the root player's phone
  lock is active (staying in state 0, so it re-arms on the next frame and can
  fire on the frame after). Otherwise it starts its line and transitions to
  state 3.

**`PHONE_TOGG` (type 13):**
- References the `MPHONES` trigger named by its first number; its radius is
  its second number.
- Once the player first enters its radius it stays in state 0 and runs every
  frame until `DISABLE`d.
- Re-arms its `MPHONES` trigger (state 3 → 1) while the player is within its
  radius but more than 3 blocks away on either axis.

**`CARTRIGGER` (type 9):**
- Its line is its first number. Its second names the car (a `PARKED`,
  `PARKED_PIXELS` or `FUTURECAR`) and sits in the radius, so the block test
  reaches across the map from the car's own block.
- It fires when the player is at the wheel of that car (not while getting
  in), and starts its line as `TRIGGER` does. Before the car exists, or once
  it is gone, it waits.
- Every stock one starts armed: MIAMI's tank frenzy fires as he boards
  the tank with no `ENABLE` first (DOSBox-X, `docs/M6B_PROBES.md`). Each
  line opens by `DISABLE`-ing its own trigger, and NYC's jobs
  `ENABLE` it again when they end.
- Not measured: whether the original checks the car before or after the
  block test. ppc-sim checks the car, then the block test. The two orders
  differ only when he drives the car more than 139 blocks (the smallest
  stock radius) from its trigger.

**`DUM_MISSION_TRIG` (type 14):**
- Its line is its first number and its radius its second. Its third names
  the car it watches (record +0xc): a `FUTURECAR` that `SENDTO` drives.
- It starts disabled: in DOSBox-X none fired until the script `ENABLE`d it,
  as every stock script does once the car exists (`docs/M6B_PROBES.md`,
  SENDTO).
- The block test uses the car's block, not the player's. The player sets
  it off in no way, and it fires when the car comes within its radius, by
  `SENDTO` or as traffic, starting its line as `TRIGGER` does.
- It waits before the car is made, once it is gone, and while the player
  drives it (AmiGTA1; not measured).

**`CORRECT_CAR_TRIG` (type 16):**
- Its line is its first number and its radius its second. Its third names
  the car (record +0xc): a `FUTURECAR` made by `PARKED_ON`, a `PARKED`, or a
  `DUMMY` that `GET_CAR_INFO` bound ([102]'s 252 and 253 on `DUMMY` 248).
- It fires when the player is at the wheel of that car (not while getting
  in) with his block, which is the car's, in its square, edge included. It
  starts its line as `TRIGGER` does, and a process that ends on `-1` puts
  it back, so it can fire again (AmiGTA1's `watch_tick`). Before the car
  exists, or once it is gone, it waits.
- It starts disabled, as AmiGTA1 has it. All 55 stock ones are `ENABLE`d
  just before the job needs them, and each line opens by `DISABLE`-ing its
  own trigger. Not measured: the two starting states differ only if he
  drives the car into the square before its `ENABLE`.

**`CORRECT_MOD_TRIG` (type 15):**
- Its line is its first number and its radius its second. Its third is a
  car model (record +0xc): 4 in [102], 22 in [203].
- It starts armed (DOSBox-X, `M6B_PROBES.md`). Both stock ones are
  `ENABLE`d first anyway.
- Armed, it goes firing when he drives any car into its square, edge
  included. Firing, it starts its line as `TRIGGER` does once the car at
  his wheel is its model, in its square or not. So the right model fires
  it on entry. A wrong one latches it, and the right model then fires it
  anywhere on the map.
- The latch holds until a `DISABLE` and then an `ENABLE` re-arm it. [203]'s
  job does this each time he leaves the model 22.
- On foot it waits, armed or latched (AmiGTA1; not measured).

**`DUM_PED_BLOCK_TRIG` (type 21):**
- Its line is its first number and its radius its second. Its third names
  a man (record +0xc), a `FUTUREPED`: [103]'s 741 in the bomb race and
  9500 on patrol.
- It starts armed (DOSBox-X, `M6B_PROBES.md`). [103]'s 747 is never
  `ENABLE`d, and it fires as 741 reaches Sunview.
- Armed, it starts its line as `TRIGGER` does once his block is within its
  radius of its block, edge included (DOSBox-X). His car's block counts
  while he sits in one. z is not looked at. The player's own block plays
  no part.
- Before he is made, and once he is dead or gone, it waits (AmiGTA1; not
  measured).

**`PEDCAR_TRIG` (type 30):**
- Written `L (0,0,0) PEDCAR_TRIG <line> <man> <car>`: its line is its first
  number, its second names a man (ppc-sim keeps him at record +0xc) and its
  third a car. Both stock ones name a `FUTUREPED` and a `FUTURECAR`: [102]'s
  280 on man 165 and car 162, and [203]'s 1040 on the Rasta, 1020, and the
  bombed car, 1000. It has no radius, and its place is unused.
- It fires when that man sits in that car, at the wheel or as a passenger.
  It starts its line as `TRIGGER` does, ends its `SET_KILLTRIG` process,
  and a process that ends on `-1` puts it back (AmiGTA1's `watch_tick`).
  `CHANGE_PED_TYPE` type 2 seats him on the frame he reaches the car, and
  the trigger fires on that frame. Before either is made, or once the car
  is gone, it waits.
- It starts disabled, as AmiGTA1 has it (not measured). Each stock job
  `ENABLE`s it before `CHANGE_PED_TYPE` sends the man to the car, and its
  line opens by `DISABLE`-ing it, so the starting state does not show.
- In [102] the job's own `1491 IS_PED_IN_CAR` poll also sees him seated
  and sends the car off with `DUMMY_DRIVE_ON`. The trigger's line waits 3
  frames and blows the car up. In [203] the trigger is the only way to the
  job's 20,000.
- A passenger counting is a guess: AmiGTA1 has one "in a car" flag for
  both, and no stock job puts the man in the back.

**`CARDESTROY_TRIG` (type 28):**
- Its line is its first number and its radius its second. Its third names
  the car (record +0xc), a `FUTURECAR` in every stock one; most stand on
  the same square as a `CORRECT_CAR_TRIG` for the same car ([202]'s 290
  and 291 on bomb truck 283).
- It fires when that car is written off with its own block in its square,
  edge included, and the player is not at its wheel; where he stands plays
  no part. A wreck he is still in fires once he is out of it. It starts its
  line as `TRIGGER` does, ends its `SET_KILLTRIG` process, and a process
  that ends on `-1` puts it back (AmiGTA1's `watch_tick`). Before the car
  exists, or once it is gone, it waits.
- It starts disabled, as AmiGTA1 has it; every stock one is `ENABLE`d
  before its job needs it. Not measured.

**`GUN_SCREEN_TRIG` (type 27):**
- Written `L (0,0,0) GUN_SCREEN_TRIG <line> <man>`: its line is its first
  number, and its second names the man it watches (record +0xc), a
  `FUTUREPED` in every stock one. Its place plays no part.
- It fires when he fires a gun on foot while that man is made, alive and on
  screen: his pixel, or his car's while he sits in one, inside the view
  `GENERAL_ONSCREEN` tests. It starts its line as `TRIGGER` does, ends its
  `SET_KILLTRIG` process, and a process that ends on `-1` puts it back
  (AmiGTA1's `watch_tick`). 21 of the 23 stock ones are `ENABLE`d by a
  job, and 20 open their line by `DISABLE`-ing themselves.
- **It starts disabled** (DOSBox-X, `M6B_PROBES.md`): one never `ENABLE`d
  did not fire while he shot with its man on screen. So [103]'s 1696 and
  1820, which no line `ENABLE`s, never fire: 1696 names line 6855, which
  [103] lacks, and 1820's 7210 is reached anyway as its job runs on.
- **Measured:** an `ENABLE`d one did not fire while he shot with its man 42
  blocks away, and fired once he shot with the man on screen.
- **Guessed, not measured:** shots from a car do not count, nor a dead man
  (AmiGTA1); any gun counts (only the pistol was tried).

**`CARWAIT_TRIG`:**
- Written `L (0,0,0) CARWAIT_TRIG <line> <car>`: its line is its first
  number, and its second names the car it watches, a `FUTURECAR` in all 22
  stock ones. Its place plays no part. The original gives its record the
  type of the declaration it watches, which is not decoded; ppc-sim gives
  it a type of its own.
- It fires when that car has stood still on screen for 65 frames running
  (AmiGTA1: more than 64 of its ticks), and he is not at its wheel. Any
  still car counts: one parked and never sent, or one sent with `SENDTO`
  and stopped where it was sent. A frame it moves, leaves the screen, or
  he drives it starts the count again. It starts its line as `TRIGGER`
  does, ends its `SET_KILLTRIG` process, and a process that ends on `-1`
  puts it back (AmiGTA1's `watch_tick`). Before the car exists, or once it
  is gone, it waits.
- **It starts disabled** (DOSBox-X, `M6B_PROBES.md`). 21 of the stock ones
  are `ENABLE`d by a job, most just before it sends the car. [103]'s 1445,
  which nothing names, never fires.
- **Measured:** an `ENABLE`d one fired 2.5 to 3 s after its sent car
  stopped (59 to 70 frames), and one on a car parked beside him, never
  sent, fired about as long after its `ENABLE`. One on a car parked off
  screen never fired in a minute.
- **Guessed, not measured:** the exact count (AmiGTA1's 65); a wreck
  counts as still, as a car stuck off the road does (AmiGTA1); the edge of
  the screen is `GENERAL_ONSCREEN`'s view.

**`CARSTUCK_TRIG` (type 32):**
- Written `L (0,0,0) CARSTUCK_TRIG <line> <car>`, as `CARWAIT_TRIG`: all
  five stock ones are in Vice City, on a car the job sends with `SENDTO`.
  Their line has the driver get out early.
- It is `CARWAIT_TRIG` with one more condition: the car stands on a block
  with no road arrows. A still car on the road never counts, whether it is
  parked, or sent and held there behind other cars (DOSBox-X,
  `M6B_PROBES.md`). The count is a byte at record +0x17, and it fires at
  65.
- **It starts armed with no car** (record +0xc is -1), and does nothing
  until an `ENABLE` gives it its car. ppc-sim loads it disarmed with its
  car, which plays the same.
- **Guessed, not measured:** as for `CARWAIT_TRIG` (his being at its
  wheel, a wreck, the screen).

**`MOVING_TRIG_HIRED` (type 22):**
- Written `L (x,y,z) MOVING_TRIG_HIRED <car> <radius>`: its first number
  names the car, a `FUTURECAR` the job drives with `DUMMYON` in all 14
  stock ones, and its second is its radius. It names no line. Where the
  job also `SENDTO`s the car, it stands on the car's destination.
- **It starts armed with no car** (record +8 is -1), and an `ENABLE` gives
  it the car's handle (DOSBox-X, `M6B_PROBES.md`). So one never `ENABLE`d
  never fires: of the stock ones, only [102]'s 133, on Fu Ming's car,
  ever acts.
- It fires when his block is within its radius of the car's block,
  wherever its own place is. It starts no line and is left started, so it
  fires once until another `ENABLE`.
- **The car is not sent to its place,** as AmiGTA1 has it: in DOSBox-X it
  drove on as traffic, about half a second behind, and the rest of the
  traffic changed. That effect is not decoded; ppc-sim does nothing to the
  car.
- **Guessed, not measured:** he counts on foot or in a car; it waits while
  he drives the car, or once the car is gone; an `ENABLE` before the car
  is made gives it none.

**`CARBOMB_TRIG` (type 24):**
- Written `L (x,y,z) CARBOMB_TRIG <car> <line>`: its first number names
  the car and its second is its line. It has no radius, and its place is
  unused (AmiGTA1); all but [102]'s 3110 stand at (0,0,0).
- In 8 of the 9 stock ones he steals the car (`STEAL`, or `GET_CAR_INFO`
  binds a `DUMMY` to the car he drives), the script `ENABLE`s the trigger
  and an `ARROW` points at a bomb shop. The line moves the job on and
  starts by `DISABLE`ing its own trigger. [103]'s 1680 watches a `DUMMY`
  never bound and names a line that does not exist: it never acts.
- It fires when he is at the wheel of its car and the car has a bomb in
  it (AmiGTA1's `watch_tick`). The job moves on as the bomb shop fits the
  bomb, while he still sits in the car (the owner, 2026-12-11).
- **Guessed, not measured:** it starts disarmed (every stock one that
  acts is `ENABLE`d first); any bomb counts, the shop's armed or not, or
  a `SETBOMB`'s (no stock `SETBOMB` names one of these cars); it waits
  before its car is made and once it is gone; it is started and linked to
  its line like a `TRIGGER`, where AmiGTA1 makes it a one-shot, which
  plays the same because each stock line `DISABLE`s it first.

**`MOVING_TRIG` (type 11):**
- Written `L (0,0,0) MOVING_TRIG <car> <radius> 4` in all 8 stock uses:
  [103]'s four TV vans (radius 1) and [203]'s four cars to destroy
  (radius 0), each a `FUTURECAR` the job drives with `DUMMYON`. None is
  ever `ENABLE`d.
- **It is a `MOVING_TRIG_HIRED`** (DOSBox-X, `M6B_PROBES.md`). It has the
  same record, starts armed with no car, and takes its car's handle from
  an `ENABLE`. Staged with the stock third number, it played frame for
  frame as a `MOVING_TRIG_HIRED`, `ENABLE`d or not. So none of the stock
  ones ever acts: the vans and cars do not react to him.
- Its third number is kept at record +0xc. It is not a line. A value
  other than 4 changed the car's course after it fired, which is not
  decoded. ppc-sim drops it.

**`DAMAGE_TRIG` (type 25) and `ALT_DAMAGE_TRIG` (type 33):**
- Its line is its first number and its radius its second.
- It latches on to the car he drives when that car comes within its radius
  (AmiGTA1's latch). It lets go if that car leaves the radius or is gone,
  and fires when the car is written off inside it, wherever he is by then.
  The car can be a model car: in DOSBox-X its wreck fired one at once
  (`docs/M6B_PROBES.md`, model car).
- Every stock one is `ENABLE`d just before its job needs it, and ppc-sim
  starts them disabled, as `DUM_MISSION_TRIG`. Not measured.
- `ALT_DAMAGE_TRIG` differs only in skipping the kill link.

**`GUN_TRIG` (type 26):**
- Its line is its first number and its radius its second. It starts armed.
- It fires on the game frame he fires a gun with his own block in its
  square, the inclusive block test, edge included. It then starts its line
  as `TRIGGER` does (DOSBox-X, `docs/M6B_PROBES.md`, GUN_TRIG).
- Standing in the square does nothing, and neither does punching there. A
  shot from one block outside that crosses the square does nothing either.
- Not measured: whether every gun counts (the probe fired the pistol), and
  shots from a car. ppc-sim counts any gun he fires on foot.

**`ENABLE`:** For `TRIGGER`, `MPHONES`, `PHONE_TOGG`, `CARTRIGGER`,
`CORRECT_MOD_TRIG`, `CORRECT_CAR_TRIG`, `CARDESTROY_TRIG`,
`GUN_SCREEN_TRIG`, `CARWAIT_TRIG`, `CARSTUCK_TRIG`, `CARBOMB_TRIG`,
`DUM_PED_BLOCK_TRIG`, `SPRAY` and `COUNTER`,
`ENABLE`
simply re-arms the trigger. For `MOVING_TRIG_HIRED` and `MOVING_TRIG` it also gives the
trigger its car. Doors/gates and watch triggers have additional per-kind behavior.

## Crates

There are up to 256 crate records, each holding `(x, y, z)`, object handle
(-1 when free), state (1 = crate, 2 = loose item), kind, and amount.

**Spawning:**
- Uses the first free record without checking if a crate already exists at
  that location.
- A kind-14 item spawns directly as its loose item (object `0x5f`, state 2)
  with no crate. Every other kind spawns as a crate (object `0x54`). In
  DOSBox-X nothing shows on a kind-14 item's block and walking over it does
  nothing (`docs/M6B_PROBES.md`, kind-14 items): probably cut content.
  ppc-sim logs the pickup and gives nothing.
- Blocks outside 1..=255 or heights outside 1..=5 do not spawn an object.

**Placement.** `POWERUP_ON` uses the block coordinates; in a DOSBox-X probe
(`weapons_ammo` arena), the crates stand in line with the player at block
centre, which ppc-sim matches.

**Crate contents when opened:**

| Kind   | Object                 | Kind   | Object |
| ------ | ---------------------- | ------ | ------ |
| 1 to 4 | `0x4e` to `0x51` (guns)| 11     | `0x64` |
| 6      | `0x61`                 | 12     | `0x62` |
| 9      | `0x65`                 | 13, 15 | `0x63` |
| 10     | `0x60`                 |        |        |

Kinds 0, 5, 7, 8 and 14 hold nothing. ppc-sim gives speed for 7 and 8, which
GTA's data never uses.

**NYC's start.** The level declares 151 `POWERUP`s, 32 of them of
kind 14. The opening block at 30000 puts out 89: 73 crates and kind-14 items
1 to 16, standing loose. The others wait for the jobs that name them, and
items 19, 22, 25 and 31 are never put out in section [1].

## Dock cranes

Each `CRANE` declaration places a gantry. A `GTA_DEMAND` refers to a gantry
by its zero-based position among the crane declarations. The `CRANE` command
uses declaration labels for both the gantry (`p1`) and its delivery bay
(`p4`).

The VM follows AmiGTA1's dock handlers in `native/gta_script_run.c` and
`native/gta_main.c`. The crane waits for the driver to leave the offered
vehicle, then lifts that same vehicle and pays when it reaches the hold. The
export price uses the style's value for that dock, damage, and the number of
cars of that model already aboard. A full six-car hold clears when the player
moves away. A refused or lost car takes `p3`.

`DO_GTA` registers the dock, model, paint and quantity from `p1`'s demand
declaration. A matching delivery reduces the outstanding quantity. When it
reaches zero, the waiting process pays `p5` and follows `p2`. In NYC
section 1, label 1509 orders two taxis of any paint at New Guernsey. The
second delivery pays the 20,000-point job reward in addition to its export
price. The simulation's chapter-data regression starts at briefing label 1500
and exercises both deliveries.

## Doors

There are up to 64 door records. Each `DOOR` declaration creates one (starting
shut and off, range 2 blocks, 8 animation frames, check type 0) and stores its
index in the declaration's handle:
- **State:** 0 open, 1 shut, 2 opening, 3 closing (starts shut).
- **Enabled:** starts off (disabled); `DOOR_ON` enables it and `DOOR_OFF`
  disables it. Both wait while the door is opening or closing.
- **Range:** in blocks (2 for a `DOOR`).
- **Facing & block:** facing 0–3 and declared `(x, y, z)` block.
- **Animation:** first tile frame and frame count (8 for a `DOOR`).
- **Check type:** 0 for `DOOR` (any car); other gate kinds check emergency
  vehicles, a specific car/colour, or a specific model.
- **Persistence flag:** `RESET` marks any unflagged door shut and off, leaving
  its animation and map tiles unchanged.

**Geometry.** A `DOOR`'s parameters are its facing, first animation frame, and
optional floor tile:
- **Facing** (0 = west, 1 = east, 2 = north, 3 = south edge of the declared
  block).
- **Face:** draws flat (CMP block flag `0x80`):
  - facing 0: declared block's east face (drawn on its west edge when flat);
  - facing 1: declared block's east face cleared, next block east gets the
    door on its west face, both flagged;
  - facing 2: declared block's south face (drawn on its north edge);
  - facing 3: like facing 1, southwards.
- **Floor:** when the third number is non-zero, it sets the lid tile of the
  three blocks under the door's row, one layer down.

**Animation.** Stepped once per game frame just before the script; each frame
shows for 15 game frames (forwards when opening, backwards when closing). On
reaching the last frame, the door transitions to open (state 0) or shut
(state 1) and plays sound `0x26` at the door. A full open or close takes 105
game frames (4.5 seconds).

**Door scan** (runs before triggers). For each enabled door that is open or
shut, and each player:
- in range (within `range` blocks on both axes) and shut: if the player passes
  the door's vehicle check (`DOOR` requires being in a car; other kinds check
  emergency models 4, 5, 15, 16, 32, 44, a specific car/colour, or a specific
  model), the door starts opening (state 2), the declared block becomes field
  (`0x40`), and the animation plays forward.
- out of range and open: unless a player is in the doorway (on the declared
  block or up to 3 blocks behind it on its axis), the door starts closing
  (state 3) and plays its animation backward.

**Commanded shut (`PARK`, `CLOSE_DOOR`):** forces state 3 and plays the
animation backward from its last frame regardless of current state.

AmiGTA1 (`native/gta_main.c`, `doors_build`) models the same door geometry: a
thin wall on the door's edge, solid while shut, cleared once it opens.

**In ppc-sim** (`ppc_sim::mission::Door`, `ScriptWorld::door_build`):
- Builds each door in `SimMap` when the mission starts (`SimMap::set_block`):
  flags, cleared face, and floor tile.
- Renders the door face via the tile animation table
  (`CityMesh::build_with_doors`, `TileAnimator::set_door`).
- Uses a thin wall in `SimMap` (blocking peds, cars, and shots), cleared when
  opening starts and restored when closing starts, as in AmiGTA1.

NYC's opening turns on the seven bomb shop doors (31500 to 31560).
Before that, no bomb shop opens.

## Phones

**`TELEPHONE` declaration:**
- Places the phone at its block's centre (`block × 64 + 32`, `height × 64`),
  spawning object `0x28` turned by its second number (1024 steps per turn,
  a script turn: 0 south, 256 east, 512 north, 768 west; measured,
  docs/M6B_PROBES.md, TELEPHONE turn).
- Every `TELEPHONE` in GTA's scripts has flag 1 so `RESET` preserves it.
- Frames: 1 (still), 2/3 (alternating on each ring).

**`MPHONE`**, for the root player:
1. Does nothing while the player's phone lock is active.
2. **Arriving** (state 1): sets state 0; if no phone is ringing, sets the
   ringing flag, sets `p4 = 25`, and puts each valid phone on frame 3.
3. **Each frame:** decrements `p4`.
4. **Out of reach:** if the player is more than 15 blocks from the first phone
   on either axis, stops the phones, clears the ringing flag, and frees the
   process slot without re-arming its trigger.
5. **Each phone in turn:**
   - At `p4 == 0` and `p4 == -10`, each phone with a handle rings (toggling
     frames 2 and 3).
   - Answered when the player is within 16 original pixels on both axes, the
     phone has a handle, phone lock is off, and the player is on foot (not in
     or boarding a car).
6. **Ring cadence:** at `0` sets `p4 = -1`; at `-10` sets `p4 = 25` — two
   rings, 10 frames apart, every 36 frames.
7. **Answering:**
   - Stops the phones, ends other processes as for `RESET`, and runs the
     clean-ups plus brief clearing.
   - Advances by `p2`, then forward by the phone's index in the list so each
     phone leads to its own branch.
   - Clears the answered phone's handle so it never rings again, clears the
     ringing flag, and sets the phone lock for 250 frames.

**`ANSWER`**: rings a single phone (`p1`) for `p4` rings (NYC's
second job: `210 ANSWER 72 0 420 10 2500`):
1. **Arriving** (state 1): sets state to `p4 + 10`, shows frame 2, and writes
   1 into its own `p5` as a flag (so `p5` is never pay).
2. **Rings:** uses the process's `second_counter` (see _Processes_). At 0 the
   phone rings (rocking frames 2/3 and playing the ring sound), resets the
   counter to 50, and decrements state — one ring every 51 frames. When state
   reaches 10, the phone goes still (frame 1) and the process takes `p3` (10
   rings last 460 frames, ~20 s).
3. **Answering:** on any frame while on foot within 16 original pixels of the
   phone on both axes, stops the phone and takes `p2`.
4. Unlike `MPHONE`, keeps the phone's handle and ignores the phone lock and
   global ringing flag.

All 47 `ANSWER` calls in GTA's scripts name a `TELEPHONE` whose first number
is 0. For a phone with a non-zero first number, ppc-sim logs and waits.

## Timed events

A frame-ordered timed event queue runs once per game frame just before the
script (new events insert ahead of existing ones due on the same frame):
- **Sound / phone-lock events:** value 20 plays sound 0 (queued by `STARTUP`
  for 10 frames); values 50–53 clear that player's phone lock (queued by
  `MPHONE` for 250 frames); values `200 + car` despawn a parked car after 10
  frames (queued by `PARK`).
- **Trigger delay events:** handle delayed triggers waiting in state 2.

## In a car

A DOSBox-X probe (`tools/dosprobe/scripts/mission_incar.probe`, on the `getin`
overlay) dumped RAM while the player got into the Bulldog and out again:

| Phase                            | Ped state | Ped anim   | Car driver | Player state |
| -------------------------------- | --------- | ---------- | ---------- | ------------ |
| on foot, walking to the door     | 2         | walking    | none (-1)  | 2 (on foot)  |
| sat down, door swinging shut     | 7         | entering   | player ped | 2 (on foot)  |
| door shut                        | 7         | seated     | player ped | 0 (driving)  |
| getting out                      | 7         | exiting    | none (-1)  | 2 (on foot)  |
| out                              | 2         | walking    | none (-1)  | 2 (on foot)  |

Player state is 0 (driving) only once seated with the door shut; while getting
in and out it remains 2 (on foot), so triggers use the ped's position during
boarding and exiting. In ppc-sim, the door shuts when `door_tick` runs out.

## The model car

`START_MODEL`, `DO_MODEL` and `RETURN_CONTROL` run the RC car jobs:
NYC's 17000s, SANB's secret frenzies at 11200 and 11300 and job
23000, and MIAMI's frenzies at 29938, 31044, 31144 and 32444–32644.
AmiGTA1's cases (`native/gta_script_run.c`) set the shape, and three
DOSBox-X probes (`tools/dosprobe/scripts/model_car*.probe`,
`docs/M6B_PROBES.md`) measured what the player sees:

- **The start.** Once he drives a car, `START_MODEL` leaves his car where it
  is and puts him at the wheel of a model car (style model 47). The model
  car is made exactly at his car's position and heading, under it, and
  drives out from under it. AmiGTA1 makes it a car's width to the right.
  p5 is how many model cars the job has; each start spends one. With none
  left it takes p3. It takes p2 without pay. p1 is a `DUMMY` on his car's
  block in every stock use, and the car does not need it.
- **His own car** stays in the fleet, locked and kept however far he
  drives. It is not protected: a blast 1.3 blocks off left it whole, but
  one on top of it wrecked it, and he died in it ("WASTED!").
- **Handling.** About 13.3 blocks/s after 2.6 s and 15.4 blocks/s top speed;
  it stops in about 1.1 s, and reverses at about 3.3 blocks/s. At full lock
  it turns in a circle about 4.2 blocks across, in about 2.7 s. These come
  from the style's record; ppc-sim does not set them.
- **Fire** sets it off as a car wreck, the player's blast: the van it
  wrecked paid him 100, and its own wreck paid nothing. The camera stays
  on the wreck for 101 game frames (4.35–4.45 s), and he does nothing.
  Then he is back in his own car, and the next model car is made under it
  at once.
- **`DO_MODEL`** watches the session. After the last car, it takes p3.
  Enter in the model car ends the session at once: it takes p3, the model
  car stays where it stopped, and he is out of his own car on foot by its
  driver's door within 0.1 s. A written-off p4 car takes p2 after 100
  frames, and his death ends the session and the process (AmiGTA1). It
  never pays.
- **`RETURN_CONTROL`** gives him his own car back, wherever the session is,
  and ends it. It pays p5 and takes p2. In the probe it followed
  `DO_MODEL`'s p3, with him still sitting in his car.
- **Not measured:** whether a kill frenzy counts the model car's blast kills
  (ppc-sim: yes, as any blast of his), and what becomes of a model car he
  got out of (ppc-sim: it stays in the fleet as a parked car).

ppc-sim runs the session in `World` (`crates/ppc-sim/src/world/model_car.rs`)
and saves it with the checkpoint.

## Briefs

Brief commands look up the decimal key (`p5`) in the active `.FXT` file and
display it to the local player (keys below 1000 are fatal script errors,
`-246`):

| Kind | Command         | Presentation                        |
| ---- | --------------- | ----------------------------------- |
| 0    | `P_BRIEF`       | Pager (top-left)                    |
| 1    | `BRIEF`         | Brief box, icon 0 (phone)           |
| 2    | `P_BRIEF_TIMED` | Pager with countdown timer          |
| 3    | `MOBILE_BRIEF`  | Brief box, icon 2 (mobile)          |
| 4    | `SPEECH_BRIEF`  | Brief box, icon 1 (talk)            |
| 5    | `FRENZY_BRIEF`  | Brief box, icon 5 (skull)           |

Brief box icons use Arrow sprites 11, 10, 12, 14, 13 and 15 for icons 0 to 5
(icons 0–2 take priority over 3–5). `ppc_app::hud` follows AmiGTA1 and uses
these sprites in this order.

**Pager and big card (from AmiGTA1 `native/gta_script_run.c`):** each advances
by `p2`:
- `P_BRIEF` puts text `p5` on the top-left pager; `P_BRIEF_TIMED` adds a
  `p4`-second countdown beside it. Neither pays.
- `MESSAGE_BRIEF` shows text `p5` on the centred big card (e.g. `2500`
  "MISSION COMPLETE!", `2501` "MISSION FAILED!"). Does not pay.
- `CANCEL_BRIEFING` dismisses the pager and pays.

Ours, in `ppc-app`: AmiGTA1's pager disappears once its text scrolls past,
which would clear a countdown early. `ppc-app` keeps the pager up while a
countdown has seconds remaining, looping its text until time runs out or
`CANCEL_BRIEFING` clears it.

## Cars

**Spawning (`PARKED_ON`, `CAR_ON` and `PARKED`):**
1. Spawns the declared model at the block's centre (`z × 64 − 2`), rotated by
   the declaration's heading (1024 steps per turn, matching map objects;
   ppc-sim converts by `turn / 4` to its 256-step headings as AmiGTA1 does).
2. Clears pedestrians and overlapping cars at the spawn spot (except emergency
   models 4, 5, 15, 16, 32, 42). Objects stay: measured with objects at the
   car's exact centre (`docs/M6B_PROBES.md`).
3. Marks the car as a mission vehicle, changes the declaration kind to `CAR`,
   and adds unflagged cars to the mission cleanup list.
4. `CAR_ON` alone seats a driver in it. The car stays parked.

**Parking (`PARK`):** Tracks one car being parked per player (the car the root
player is driving when `PARK` runs). While below state 3, the player must stay
in it or the command waits:
1. **Arriving:** advances state once the player is in the car.
2. **Driving in:** `p4` (0–3) names the approach side. Once the car is inside
   the door's block by half its length (32 original pixels, or 64 for a long
   vehicle), no more than 3 blocks past it, and within 64 pixels of its line:
   - the game takes control of the car to roll it into the garage;
   - the player exits and walks to a point just outside the door facing it:
     `(32, 74)`, `(-10, 32)`, `(32, -10)` or `(74, 32)` original pixels from
     the door block's corner for `p4` 0–3, facing `0, 768, 512, 256`.
3. **In:** once the player is out of the car, the door shuts, the car stops
   and clears its mission mark, a 10-frame timed event despawns the car, and
   the command pays `p5` and takes `p2`.

In ppc-sim (`Vm::park`), the car stays where it stopped inside the door's
line, the player is placed outside on foot (`ScriptWorld::park_walk_out`), and
the car is returned to the fleet.

**`RESET` cleanup** removes or releases unflagged mission cars.

## The view rectangle

The player's view rectangle (in 64 px/block pixels) is derived from the camera
depth (`lens` in `docs/M6B_PROBES.md`: 78 on foot, 80 in a car at rest, rising
with speed to 240) and projection plane (284 at rest):
- Half-width: `(depth + 384) × 160 / plane` pixels either side of the view
  centre (260 at rest).
- Half-height: three quarters of the half-width (195 at rest), clamped at 0.
- At rest this gives a 520 × 390 rectangle around the view centre.

ppc-sim computes the rectangle with this formula from `SimCamera` (which rests
at depth 80 on foot, giving 261 px half-width).

## The arrow

Verified against DOSBox-X RAM dumps
(`tools/dosprobe/scripts/mission_arrow.probe`, NYC's opening):
- **Targets:** fixed point (`ARROW`), car (`ARROWCAR`), or ped (`ARROWPED`).
  In a DOSBox-X probe a walking pedestrian kept the same arrow slot through
  boarding a car; once seated (ped state 7), his position was (6818, 7641)
  with the player at (6816, 7840). The VM regression test reproduces the
  captured arrow's 16.16 coordinates.
- **Visibility:** drawn every frame unless the target's `(x, y, z)` exactly
  equals the player's (e.g. an arrow on the car the player is currently
  driving is hidden).
- **Placement:** lies on the line from the player to the target at the
  player's `z`, using 1024-step angles (0 = north, 256 = west, 512 = south,
  768 = east, growing counter-clockwise). The RAM dumps match
  `trunc(sin(2πi/1024) × 65536)` and `trunc(tan(πi/512) × 65536)`, with `tan`
  exactly 1.0 at 45° (`ppc_fixed::dos_trig`).
- **Radius & easing:** stands `ease + margin + depth / 4` pixels out
  (`x − sin(a) × r`, `y − cos(a) × r`), where `margin` is 32 for kind 0, 38
  for kind 1, and `32 + 6 × (n + 1)` for kind 2. While the target is inside
  the view rectangle, `ease` grows by 8 per frame up to the margin short of
  the target on the longer axis (and can go negative close to the target);
  outside the view rectangle it shrinks by 8 per frame down to 0.
- **Probe check:** with target `137 TARGET` at `(7935, 8736)` out of view and
  the player on foot at `(6752, 7648)` (depth 78), the arrow stood at angle
  646, 51 pixels out, matching `ppc-sim` to 1/65536 pixel.
- **Sprite:** Arrow sprite 0 (12 × 10) for 8-bit/font-set-1 styles, or Arrow
  sprite 24 (20 × 28) for G24/`*2.FON` styles, drawn centred and rotated
  counter-clockwise by its angle over everything.
- **The red arrow** (`RED_ARROW`) is a second arrow with the same
  placement. It points at a fixed point, taken when the command runs, and
  is drawn in player 2's arrow colours, ped remap table 3 (AmiGTA1). Not
  measured: its colours and whether `RESET` puts it out; ppc-sim does.

## The points target

Measured in DOSBox-X (`docs/M6B_PROBES.md`, TARGET_SCORE; NYC [1],
a trigger on his start block paying 10,000, or 1,100,000, again and again):
- **`TARGET_SCORE`** (`555 1 (0,0,0) TARGET_SCORE 1000000 0`, one per city)
  is kept: its value is in memory from the level's load. Nothing in play
  acts on it. Cut to 7,001, the score passed it and nothing happened: the
  running line paid on, and the trigger fired again.
- **The career's target** (`PLAYER_A.DAT` +0x009, 100,000 as shipped) is
  the network game's. Cut to 5,000, it ended nothing in a single-player
  game.
- **The level's end is the script's.** [1]'s `8011 SCORE_CHECK 1000000`
  loop (every 65 frames) found 1,100,000 and went on to `8111 RESET`,
  mobile brief 1136 and `8130 RED_ARROW 304`. With `8011` blanked, the
  score reached 3,300,006 and nothing happened.
- Not found: any other use of `TARGET_SCORE`'s value, such as a menu
  showing it.

## Drop-offs

Measured in DOSBox-X (`docs/M6B_PROBES.md`, bag throw; NYC [2]'s
bag job at 4190):
- `DROP_ON future` puts down the `FUTURE`'s object (its first number) at
  the `FUTURE`'s pixels plus 32 on x and y: half a block east and south. The
  stock ones are written at block corners and so stand at block centres. A
  `FUTURE` moved half a block put the object half a block off, and
  `GOTO_DROPOFF` then timed out with him on the old centre. The `FUTURE`'s
  turn is ignored: the object lies as at turn 0.
- `GOTO_DROPOFF future _ fail time` looks for him every 8 frames, on foot or
  in a car, within 16 pixels of the object on both axes (AmiGTA1; out at
  half a block in the probe). `time` counts in 8-frame steps: 56 ran out
  after 19.2 seconds, the pager showing `TIME LEFT` in seconds.
- `OBTAIN` and `THROW` (the money bag he throws to the boat) need nothing
  of him. In the probe, his arrival at the drop-off, `ARROW_OFF`, `CAR_ON`,
  `DUMMYON`, `OBTAIN`, `THROW` and `KILL_OBJ` all ran within 250 ms.
  `THROW`'s 50,000 was paid whether the boat stood 7 blocks off or a car 75
  blocks off, and no bag was drawn.
- `KILL_DROP` takes p3 when no drop-off was put down (AmiGTA1), and p2
  without pay otherwise. `KILL_OBJ` pays.
- `RESET` takes away the drop-offs of unflagged `FUTURE`s, as it releases
  their cars (not measured).

## Mission `OBJECT` declarations

Measured in DOSBox-X (NYC `[1]`'s `200 (4576,12448,256) OBJECT 47 0`, and
overlay probes on `GTA8.EXE`):
- An `OBJECT` declaration (`label [flag] (x,y,z) OBJECT kind turn`) places
  style object `kind` immediately on section load at its exact original-pixel
  `(x, y, z)` coordinates (no `+32` half-block shift, unlike `DROP_ON`),
  rotated by `turn` (1024 steps per turn: 0 south, 256 east, 512 north,
  768 west; `docs/M6B_PROBES.md`, TELEPHONE turn).
- `z` counts down from the top of the 6-layer map in exact multiples of 64
  (`256` stands at ground level `128.0`, `192` one block higher at `192.0`,
  `128` at `256.0`, and `320` at `64.0`).
- In NYC `[1]`, declaration `200` places briefcase object `47` (`0x2f`) at
  `(4576, 12448, 256)` inside Diamond Wholesalers behind Pablo (`199`); no
  script command references it.
- Unflagged `OBJECT` declarations survive `RESET`. `KILL_OBJ` removes an
  `OBJECT` (paying `p5` and taking `p2`), and `KILL_DROP` also removes an
  `OBJECT` (unpaid, taking `p2`, even after `KILL_OBJ` already hid it).
- `LOCATE` and `ARROW` read `OBJECT` coordinates directly as original pixels.
  Street-prop physics (such as traffic knocking over a barricade `OBJECT 6`)
  is unmodeled, as the sole stock `OBJECT` is immovable briefcase `47`.
- `MAKEOBJ future _ _ turn` places the `FUTURE`'s object (its first number)
  in the same way: at the `FUTURE`'s exact pixels with `z` inverted, no
  `+32` shift. It is turned by the command's p4, and the `FUTURE`'s own
  second number does nothing. `RESET` leaves it standing, and `KILL_OBJ`
  takes it away (`docs/M6B_PROBES.md`, MAKEOBJ). Every stock use names a
  `FUTURE 41` with p4 0.

## Kill frenzies

A kill frenzy is a script process like any other, marked by its first
command. Every stock frenzy opens with a trigger whose line reaches
`KF_PROCESS` (NYC: `TRIGGER` on a weapon crate's block; MIAMI's
tank: a `CARTRIGGER`). Six sections hold 7, 7, 12, 12, 15 and 17 of them
(`every_kill_frenzy_is_found_from_its_trigger`).

**NYC's shape** (line 9000, crate 271 at (70,85), a machine gun of
amount 500): `DISABLE` the trigger, `KF_PROCESS`, `DECCOUNT`,
`IS_POWERUP_DONE`, the `KILL FRENZY!` card (`MESSAGE_BRIEF` 2503),
`FRENZY_BRIEF`, `FRENZY_SET`, then three side processes: a `FRENZY_CHECK`
loop, `SURVIVE 400` and `DEAD_ARRESTED`. Out of time, the survivor shows
`FRENZY FAILED!` (2504), `STOP_FRENZY` and `RESET_KF`.

**The crate.** A weapon crate (kinds 1 to 4) with amount `a ≥ 100` gives that
weapon endless for `a − 100` script frames, then gives the old weapons back,
the same span as the paired `SURVIVE`. A second such crate is refused while
one runs. The endless weapon steps on foot only (AmiGTA1). It also loads
the tank's cannon.

| Command | ppc-sim |
| ------- | ------- |
| `KF_PROCESS` | the process's keep class becomes 2: `RESET` spares it, and `KICKSTART`'s children inherit it |
| `RESET_KF` | ends every other running process of keep class 2 |
| `FRENZY_SET p1` | writes the score into the `p4` of command `p1` (a `FRENZY_CHECK`) |
| `FRENZY_CHECK p1` | fails (p3) while the score less its `p4` is under `p1`; otherwise says FRENZY PASSED and moves on by p2, paying p5 |
| `STOP_FRENZY` | ends the endless weapon now and gives the old weapons back |
| `FRENZY_BRIEF` | brief box with the skull (icon 5); `p4` is not shown |
| `KF_BRIEF_TIMED p4` | clock 0 from `p4 × 25` frames, and says FRENZY |
| `KF_CANCEL_BRIEFING` | clock 0 off |
| `KF_BRIEF_GENERAL p4` / `KF_CANCEL_GENERAL` | the same for clock 1, silently |

`MESSAGE_BRIEF` 2504 (`FRENZY FAILED!`) also says FRENZY FAILED.

**Clocks** (DOSBox-X, `docs/M6B_PROBES.md`): both count down one per script
frame (23.333 a second) and show whole seconds, `frames / 25`, in the
score's yellow digits at the top left, clock 0 first. BUSTED and WASTED put
clock 0 out (AmiGTA1). Neither key's text is drawn.

**Not during a job** (the owner's call, 2026-12-04; not measured, and no
script checks it). While a job runs (a process started by an answered phone,
or one it kicked off, of keep class other than 2), a frenzy trigger that
fires is disabled without starting its line: the crate's weapon is still
given, but that frenzy is lost for the rest of the level. A frenzy trigger is
one whose line, followed by `p2` from command to command for up to 16 steps,
reaches `KF_PROCESS`.

MIAMI's tank frenzy (`CARTRIGGER` 7100, line 600) runs in
`tools/scripts/mission_tank_frenzy.txt`: its eight gunmen write the tank off
and the frenzy is lost, as in `GTA8.EXE`.

**Open items:**
- The kill-frenzy cars (`flag 2`) are not unlocked by any frenzy command,
  in AmiGTA1 either.
- Kind-14 items (Crates, above).

## The port so far

`ppc_sim::mission::Vm` implements this specification. The game runs it from
the start of every level (`ppc_app::game::Game::new`), and test scripts turn
it on with `# mission: on`. When it starts, the crates placed from the
level's `POWERUP`s are cleared and the script's `POWERUP_ON`s spawn them
(`World::start_mission`).

- **Implemented:**
  - the frame loop (23.333 Hz), slots, parents, states, keep classes, and
    player slots starting at command 0;
  - crate records, with kill frenzies standing loose;
  - command advance (`p2`/`p3`), score payout (`p5`), and the network
    game's points-target check (never met in a single-player game);
  - trigger records in load order and trigger scan for types 4, 9, 12, 13,
    14, 25, 26 and 33;
  - the model car (see _The model car_);
  - `DOOR`s: map placement, door scan, animation and rendering (see _Doors_);
  - phones (`object 0x28`), `MPHONE` ringing and phone lock, and `ANSWER`
    with `second_counter`;
  - timed event queue for the ported commands;
  - view rectangle and mission arrow (fixed point, car, and ped), and the
    red arrow;
  - drop-offs (`DROP_ON`, `GOTO_DROPOFF`), drawn as their objects;
  - `OBJECT` declarations placed at section load at exact pixel coordinates
    and inverted `z` (surviving `RESET`, removed by `KILL_OBJ` / `KILL_DROP`);
  - briefs (brief box, pager, and big card via AmiGTA1's layout);
  - `PARKED` and `PARKED_ON` cars (cleanup releases unflagged cars to traffic
    as in AmiGTA1; the spawn spot's people and overlapping cars are cleared; the original clears no object there, measured);
  - `PARK` (except the scripted walk-out animation);
  - `PED` declarations, made at the start with their types;
  - the commands marked done or partial in `MISSION_OPCODES.md`.
- **Coverage report:** a command is done when every use of it in GTA's scripts
  runs as specified, and partial when some uses wait.
- **Unimplemented commands:** a process reaching an unimplemented command or
  unsupported case waits on it, logged once with section and line, and never
  takes the success path.
- **Safety bounds:** out-of-range trigger indices, full process tables, or
  exhausted `KICKSTART` records are logged cleanly instead of corrupting
  memory.
- **NYC progression verified by scripts:**
  - **Opening:** Trigger 303 fires on frame 1 (`SURVIVE`, `ARROW`,
    `MOBILE_BRIEF`, `STARTUP`, crate block at 30000, `DISABLE`s, bomb shop
    doors, `8011 SCORE_CHECK` loop, phone arrow at 13).
  - **Phones:** Within 3 blocks, `27 MPHONE` rings them; answering phone 68
    runs `29 RESET` and starts job 1 at 100.
  - **Job 1:** `101 BRIEF` 1002, `104 PARKED_ON` car 189 (model 18),
    `106 ARROWCAR`, `108 STEAL` (+5000), `112 MOBILE_BRIEF` 1003, `120 ARROW`
    to garage 191, `125 IS_PED_IN_CAR`, `126 CHECK_CAR`, `130 DOOR_ON`,
    `135 PARK` (+20000), `170 CLOSE_DOOR`, `175 SPEECH_BRIEF` 1004,
    `178 DOOR_OFF`, `190 ARROW` to phone 72.
  - **Job 2's call:** `205 P_BRIEF_TIMED` 1500 (18 s), `210 ANSWER` phone 72,
    `211 CANCEL_BRIEFING`, `212 POWERUP_ON` frenzy, `230 SPEECH_BRIEF` 1005,
    spawns ped 252, parks car 253, starts bank bell at 241, points arrow at
    car 253. Missing the call shows `422 MESSAGE_BRIEF` 2501 and runs
    `475 RESET`.
  - **Job 2's bank:** driving the cab onto trigger 255 runs line 330.
    `333 PED_BACK` walks Jimmy into it, and `350 BANK_ROBBERY` gives four
    heads. `360 SPEECH_BRIEF` 1006 is shown and `363 ARROW` points to garage
    254. There, `382 PARK` pays 50000, `389 DROP_WANTED_LEVEL` clears the
    heat, and `392 SPEECH_BRIEF` 1009 is shown.
  - **Train:** `6120` waits for boarding, saves train in declaration 506,
    shows mobile brief 1126, and `6160` wrecks the train (+50000).
  - **Regression scripts:** `tools/scripts/mission_opening.txt`,
    `mission_crates.txt`, `mission_phones.txt`, `mission_job1.txt`,
    `mission_job2.txt`, `mission_job2_crowd.txt`, `mission_job2_bank.txt`,
    `mission_job2_missed.txt`, `mission_train.txt`, `mission_frenzy.txt`
    and `mission_tank_frenzy.txt`.
- **Remaining / open items:**
  - remaining trigger types;
  - phone orientation verification via DOS screenshot (comparing against
    [Carnage3D](https://github.com/codenamecpp/carnage3d)'s object rotation
    convention);
  - the kill frenzies' open items (Kill frenzies, above).
