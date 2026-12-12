# Mission commands and declarations

This lists every command and declaration kind that the single-player
sections of GTA's `MISSION.INI` use: how often each is used, in which
sections, and what ppc-sim does of it. It is the work list for M7's mission
script interpreter (the VM). The names and numbers live in
`ppc_sim::mission`.

How the original runs a script (its processes, triggers and the commands read so far) is in `MISSION_VM.md`.

The tables at the end come from `ppc-tool mission coverage --markdown`.
`cargo data-test` fails when they no longer match the user's data or
ppc-sim: see the test `mission_coverage_doc_is_current`. Without
`--markdown`, the command prints the same report for a terminal, with each
name's first use. Give it another mission file to report on London's
scripts, and add `--multiplayer` to count the multiplayer sections too.

## How `MISSION.INI` scripts are parsed

This summarizes the `MISSION.INI` format and lookup rules used for
interoperability, derived from `MISSION.INI` files,
[AmiGTA1](https://github.com/angree/AmiGTA1) (`native/gta_script.c`, MIT),
the data-segment string tables, and DOSBox-X probes:

- **Names.** Two null-terminated string tables define the vocabulary:
  - 72 declaration kinds;
  - 150 commands.

  A name's position in its table is its numeric ID (`ppc_sim::mission::DeclKind`
  and `Op` keep those IDs so RAM-dump probes line up). Lookups compare whole
  words and take the first match.
- **The reader.** The script is read as a stream of characters.
  - Spaces, tabs and line breaks all separate words, and text in `{…}` is
    skipped.
  - Numbers take an optional `-` followed by digits; at anything else the
    reader yields 0 without consuming the token.
  - Line breaks mean nothing to it, so the reader counts tokens/numbers, not
    lines.
- **A declaration** is read as:
  1. its label;
  2. the optional flag;
  3. `(x,y,z)`;
  4. the kind's name;
  5. two numbers.

  An unknown declaration kind is a fatal load error (error `-171`).
- **A command** is read as:
  1. its label;
  2. its name;
  3. exactly five numbers.

  Each command is stored as a 22-byte record (u16 opcode + five i32 arguments),
  indexed by label (0–65535). An unknown command name loads as opcode `0xFFFF`.
- **Running.** Any opcode above `149` (including `0xFFFF` for an unknown name)
  is not a load-time error, but halts execution with error `-182` (reporting
  the line's label) if a process reaches it — so an unknown command never
  succeeds. `DONOWT`, `DRIVEON` and the two `XXXX` entries are no-ops.

All 20,130 command lines in GTA's single-player sections carry exactly five
numbers, and every name they use is in the original's command table. The data test
checks both.

## Sources for each command

- **AmiGTA1** (MIT, `native/gta_script.c`, `gta_script_run.c`) names every
  command these sections use (129) and every declaration kind (50). Its
  `step()` has a case for each command, so it is the port source. Most of
  its numbers are the original's. It numbers eight from 150 and 200 up
  because it did not know their place. the original's command table puts them here:
  - commands `PLAYER_ARE_BOTH_ONSCREEN` (84), `IS_PLAYER_ON_TRAIN` (125) and
    `WRECK_A_TRAIN` (126);
  - declarations `GTA_DEMAND` (36), `TARGET_SCORE` (41), `MISSION_COUNTER`
    (66), `SECRET_MISSION_COUNTER` (67) and `MISSION_TOTAL` (68).
- **Carnage3D's `docs/ped.txt`** is Ben "Cerbera" Millard's 2004 study of
  people in missions. It covers `PED_ON`'s colours, `FUTUREPED`, and how
  friendly and enemy people's bullets work.
- **The original running under DOSBox-X**, for what neither source settles
  (`docs/M6B_PROBES.md`).

## London (M11)

Each London executable carries its own command table. Nothing of their
numbering has been read yet. ppc-sim keeps London's extra commands apart from
the original's 150, in `LondonOp`, so the base game's unknown-command rule is
unchanged: `Op::from_name` does not know them, and the VM looks a name up in
`LondonOp` when `Op` does not have it.
- `gta8_uk.exe`, `gta24_uk.exe`, `gta8_61.exe` and `Gta24_61.exe` add
  `RED_ARROWCAR`. `MISSUK.INI` uses it once. ppc-sim runs it
  (`LondonOp::RedArrowcar`): the red arrow, following a car.
- Only `Gta24_61.exe` has `PLAYER_DRIVE_BY` and `PLAYER_DRIVE_BY_OFF`.
  `MISSUKE.INI` uses them 8 and 13 times, but `gta8_61.exe` lacks both.
- One `MOBILE_BRIEF` in `MISSUKE.INI` carries a sixth number (line 2604).
  The original's reader reads five numbers, so the sixth is the next token
  for it. Running that line ended the game in `gta8_uk.exe` (DOSBox-X), as an
  unknown command does, and `7211 CHECK_CAR 2553 0 7260 -1 0` reaches it. ppc-sim
  loads any line with more than five numbers as an unreadable command: the
  process waits there for good and logs it.

The test `london_uses_commands_gta8_lacks` holds all three facts.

Two commands in the original's table are used only by London's scripts:
`EXPL_LAST` (once in `MISSUK.INI`, once in `MISSUKE.INI`) and `REMAP_CAR`
(42 lines in `MISSUK.INI`, 3 in `MISSUKE.INI`). ppc-sim runs both (see
_What ppc-sim does_).

## Multiplayer

The multiplayer sections are deathmatch and the Canonball Runs, numbered
1000 and up in all three games. Multiplayer is out of scope. Four of their
declaration kinds appear in no single-player section: `MIDPOINT_MULTI`,
`MID_MULTI_SETUP`, `FINAL_MULTI` and `CANNON_START`. AmiGTA1 has none of
them. One command appears only there too: `WAIT_FOR_PLAYERS`, on 60 lines
in GTA's multiplayer sections and 12 in `MISSUK.INI`'s.

## What ppc-sim does

- **The interpreter** (`ppc_sim::mission::Vm`) implements the behavioral
  specification in `MISSION_VM.md` (with [AmiGTA1](https://github.com/angree/AmiGTA1)'s
  `native/gta_script_run.c` as primary reference and DOSBox-X probes for
  interoperability). The game runs it from the start of every level. A test
  script turns it on with `# mission: on`.
- **Commands it carries out:**
  - flow and processes: `DONOWT`, `SURVIVE`, `STARTUP`, `KICKSTART`, `NEXT_KICK`,
    `KEEP_THIS_PROC`, `KILL_PROCESS`, `KILL_SIDE_PROC`, `KILL_SPEC_PROC`;
  - `SET_KILLTRIG` links a trigger to one recorded child process slot.
    The trigger ends that slot's occupant when it fires, except for
    `ALT_DAMAGE_TRIG`. Twelve of the fourteen stock calls target a
    `CARDESTROY_TRIG`.
  - triggers and counters: `ENABLE`, `DISABLE`, `COMPARE`, `INCCOUNT`, `DECCOUNT`;
  - player score and pursuit: `SCORE_CHECK` tests the current score against
    p1. As in AmiGTA1, the separate flag for having passed the threshold
    is unmodeled. `DROP_WANTED_LEVEL` clears heat and resets police traffic;
  - `DEAD_ARRESTED` takes p2 when the named player is dead or the Busted card
    is active. A healthy, free player or a non-player target takes p3.
  - `IS_PED_ARRESTED` takes p2 when the named player is under the Busted
    card. Otherwise, or for a target that is not the player, it takes p3.
    It does not pay.
  - `IS_PED_STUNNED` pays p5 and takes p2 while the made pedestrian p1 lies
    on the ground alive (punched down, as the scripts mean it). Otherwise,
    including the fall before he lies there, it takes p3.
  - `ADD_A_LIFE` grants the player one life, up to 99, and preserves endless lives.
  - trains: `IS_PLAYER_ON_TRAIN` records the boarded train for `WRECK_A_TRAIN`;
  - dock exports: `CRANE` takes a car from its bay and pays on delivery.
    `DO_GTA` waits for the specified dock to receive the ordered model and paint;
  - crates: `POWERUP_ON`, `POWERUP_OFF`, `IS_POWERUP_DONE`;
  - text and the arrow: `BRIEF`, `MOBILE_BRIEF`, `SPEECH_BRIEF`,
    `ARROW_OFF`. Their texts go to the HUD's brief box;
  - `GOTO` waits for the player to enter the target’s X/Y block, on foot or
    in a car. Arrival pays p5 and takes p2, even on the final frame. A
    positive p4 sets the timeout in frames and expiry takes p3 without pay.
  - `LOCATE` waits for the player to reach a target on foot. Its p5 sets the
    distance in original pixels. Arrival takes p2 and timeout takes p3.
  - `GENERAL_ONSCREEN` tests the current target position against the camera
    rectangle on each visit, using declaration coordinates for unspawned targets.
    `PLAYER_ARE_BOTH_ONSCREEN` is the same test (AmiGTA1);
  - the drop-off (DOSBox-X, `M6B_PROBES.md`, bag throw): `DROP_ON` puts
    down the object its `FUTURE` names (the first number, from the style's
    object list), half a block east and south of the `FUTURE`'s pixels.
    It is drawn, and a second `DROP_ON` puts the same one back. It pays p5
    and takes p2. `GOTO_DROPOFF` looks for him every 8 frames, on foot or
    in a car. Within 16 of the original's pixels of the object on both axes,
    it pays p5 and takes p2. A positive p4 times it out after p4 × 8 frames
    (56 is 19 seconds), taking p3. `KILL_DROP` takes the object away and
    takes p2 without pay; with none put down it takes p3. `KILL_OBJ` takes
    it away, pays p5 and takes p2. `OBTAIN` and `THROW` (the money bag he
    throws to the boat) pay p5 and take p2 at once: in DOSBox-X both ran
    within a frame of his arrival, with no key pressed and nothing drawn,
    wherever the boat was;
  - `MAKEOBJ` puts down the object its `FUTURE` names at the `FUTURE`'s
    exact pixels, as an `OBJECT` stands (no half-block shift), turned by
    its p4 and not by the `FUTURE`'s turn. A second `MAKEOBJ` puts the same
    one back, and `RESET` leaves it standing. `ARROW`, `LOCATE` and
    `KILL_OBJ` then find it by the `FUTURE`'s label. It pays p5 and takes
    p2 (DOSBox-X, `M6B_PROBES.md`, MAKEOBJ);
  - `RED_ARROW` puts up the second arrow, drawn in player 2's colours
    (AmiGTA1). It points at a fixed point: where p1 is as the command runs
    (a made pedestrian where he stands, otherwise its declaration). It is
    placed as the first arrow is. `RED_ARROW -1` puts out the first arrow
    instead. `RED_ARROW_OFF` puts the red arrow out. Both pay p5 and take
    p2, and `RESET` puts it out too;
  - `ARROW` marks a fixed position, including the declared position of an
    unspawned mission target. `ARROWCAR` follows a bound mission car and
    leaves the current marker alone when its target has no car.
    `ARROWPED` reads a pedestrian slot from the named declaration and follows
    its current occupant each frame. A handle of -1 preserves the marker.
    `PED_ON` makes a `FUTUREPED`'s man at its declared pixel coordinates,
    dressed in p4's remap. He takes the declaration's first number as his
    type, after the goal p5 names (the `PLAYER` in 81 stock uses), as
    `CHANGE_PED_TYPE` gives one (DOSBox-X, `M6B_PROBES.md`, PED_ON types).
    It takes p2 without pay, and p3 when the pool has no room.
    `REMAP_PED` applies p4 as that pedestrian’s palette and takes paid success
    even if the pedestrian is gone or p4 is negative. Of its 24 uses, 19 name
    a `DUMMY` declaration.
    `PED_POLICE` dresses the made pedestrian p1 (or a seated driver bound by
    `GET_DRIVER_INFO`, applied on `PED_OUT_OF_CAR`) in the police uniform
    without the police brain or cop-kill stats, and leaves him unable to slide
    over moving cars (`ped.txt`), paying p5 and taking p2.
    `CHANGE_PED_TYPE` gives the made pedestrian p1 the script's type p4,
    after the goal p5 (the player, a made pedestrian, or a place), and takes
    p2 without pay. The original's renumbering into its AI types, the mode
    each one reads and what a kill of each pays were measured in DOSBox-X for
    every type the scripts use (`MISSION_VM.md`). A pedestrian not made is
    left as he is.
  - `GET_CAR_INFO` binds p4 to the vehicle associated with p1. For the
    player this starts with the car named by the PLAYER declaration and
    becomes the last car boarded, even after getting out. A seated NPC
    supplies their vehicle. Success pays p5 and takes p2. An NPC on foot
    takes p3 and leaves p4 alone.
  - `GET_DRIVER_INFO` binds declaration p4 to the NPC driving car p1, pays
    p5, and takes p2. An absent car, driver, or destination takes p3 and
    preserves the previous binding. While seated, the driver can be located
    through the car, targeted by `ARROWPED`, and tested by `IS_PED_IN_CAR`.
    `PED_OUT_OF_CAR` accepts the car or a name bound to its driver. It
    stops the car and rebinds all names for the driver to one pedestrian at
    the left door. When the pedestrian pool is full the command retries.
    An empty car takes p3. An already dismounted pedestrian takes paid success.
  - `PED_BACK` sends the made pedestrian p4 to car p1. He walks there and
    gets in by its back door as a passenger, and the scripts wait with
    `IS_PED_IN_CAR`. It takes p2 at once. If he or the car is missing, it
    takes p3. A car with no back door is the original's fatal error 224.254
    (`MISSION_VM.md`).
  - `PED_SENDTO` sends the made pedestrian p4 walking to p1's place (a
    `TARGET`, or a block declaration's centre), where he stands; it takes p2
    at once, and p3 when he is not made, is seated or is dead.
    `WAIT_FOR_PED` waits until he is within half a block of it, then pays p5
    and takes p2; it takes p3 once he is dead or gone. `SET_PED_SPEED` sets
    the pace he walks at (2 walks, 3 jogs, 4 runs), pays p5 and takes p2
    (`MISSION_VM.md`).
  - `KILL_PED` takes the made pedestrian p1 out of the world: no body, no
    score, no heat, as when he walks indoors. He then counts as dead for
    `IS_GOAL_DEAD` and `DESTROY`, and an arrow on him goes out. A ped not
    made, seated or already dead is left alone. It pays p5 and takes p2.
  - `BANK_ROBBERY` adds 1,000 heat and sets four cop heads, pays p5 and
    takes p2.
  - doors: `DOOR_ON` enables automatic operation for garage doors and barriers,
    including their vehicle checks. `DOOR_OFF` disables it.
    `OPEN_DOOR` starts opening them immediately, and `CLOSE_DOOR` closes them.
  - cars: `PARKED_ON`, which makes a `FUTURECAR`'s car, the mission's.
    `PARKED_PIXELS_ON` makes an empty mission car at a target’s pixel
    coordinates with its declared model and heading and paint from p4.
    `PIXEL_CAR_ON` places the same car with a driver seated inside.
    `CAR_ON` makes it with a driver sitting in it, who stays put until
    `DUMMYON` and whom `GET_DRIVER_INFO` finds at once (DOSBox-X).
    `PARK` accepts a delivery at a garage door or barrier, places the player
    outside, closes the door, and pays the reward.
    `LOCK_DOOR` and `UNLOCK_DOOR` lock and unlock the named car; beside a
    locked car the player's Enter does nothing. Both pay p5 and take p2.
    `SET_NO_COLLIDE` keeps the named car from harm: a ram, a bullet or a
    fire does it no damage, though a burst, `EXPLODE_CAR` or a blast still
    wrecks it (AmiGTA1; "cannot be damaged", not "no collision").
    `SET_COLLIDE` undoes it. Both pay p5 and take p2. A car `RESET` or
    `FREEUP_CAR` lets go keeps the guard, as in AmiGTA1 (a guess).
    `DUMMYON` gives the named car a driver, and it drives off as traffic,
    setting off the way its block's road runs nearest its heading. It
    drops a `SENDTO` destination, leaves a wreck or the player's car
    alone, pays p5 and takes p2. That driver is what `GET_DRIVER_INFO`
    waits for.
    `DUMMY_DRIVE_ON` waits for a pedestrian ordered into the named car by
    type 2, sends the car off as traffic, pays p5 and takes p2.
    A driver supplied by `CAR_ON` alone leaves it waiting.
    `HUNTON` sends the named car after the player, as a pursuing police car
    drives, in mode p3: 1 stops within three blocks of him, 3 is the
    kamikaze, which blows up some 40 ticks after it gets near him. p4
    names the target, which is the player in every stock use. `HUNTOFF`
    turns the car back into traffic. Both pay p5 and take p2 (AmiGTA1).
    `MODEL_HUNT` makes the p4 `FUTURECAR`s from label p1 onwards as model
    cars (47) with drivers. Each gets a bomb that goes off when he gets in,
    and each hunts him as a kamikaze. With p2 not -1, the script carries
    on in a child process at the next line. The process stays on the line
    for good and turns off the hunt of any car that is wrecked. It never
    pays (AmiGTA1; model and bomb unprobed).
    `SENDTO` sends car p1 by road to the block of place p4, where it stops
    and stays, its driver in it. It pays p5 and takes p2. [103]'s ten uses
    name the trigger first; there the car is not sent, as in the original.
    Nor is it sent to a trigger still disabled (DOSBox-X).
    `EXPLODE_CAR` blows up the named car as any wrecked car blows up (the
    owner's call; DOSBox-X left the probe's car whole), with the player in
    it if he drives it. Nobody is paid for the blast; a wreck takes no more
    harm. It pays p5 and takes p2.
    `EXPL_LAST` (London only) blows up the player's last car the same way:
    the car he sits in, else the one he last got out of, else the car his
    `PLAYER` declaration names (DOSBox-X: all three went up, and the blast
    killed him in or beside it). It pays p5 and takes p2.
    `REMAP_CAR` (London only) repaints the named car to paint p4, numbered
    as `SPRAY` and `CHECK_CAR` number paints (0 its own colours, 1 to 12
    its style remaps; any other paint, or an unmade car, changes nothing).
    It pays p5 and takes p2. London's edition repainted the car;
    the base game paid and branched but left the paint.
    `SETBOMB` fits a bomb of kind p4 to the named car, as the bomb shop
    fits one: 1 armed by the player's fire, 2 a five-second fuse, 4 off
    once its damage is above 10, 6 off when he slows down, 0 disarmed.
    Arming zeroes the car's damage. A script's bomb pays nobody when it
    blows up a fleet car. It pays p5 and takes p2. `ARMEDMESS` and
    `DISARMMESS` show `bomb_on` and `bomb_off` on the big card, pay p5 and
    take p2 (AmiGTA1).
    `KILL_CAR` takes the named car out of the world, with no wreck and no
    score, unless he drives it (AmiGTA1). `IS_GOAL_DEAD` and `DESTROY`
    then count it gone. `FREEUP_CAR` lets the named car go to traffic,
    unlocked and no longer the mission's, as `RESET` releases a temporary
    one, and the script still watches it. Both pay p5 and take p2; a car
    not made is left alone.
    `HELL_ON` makes a `FUTURECAR`'s car as `CAR_ON` does, its rider sitting
    on it, but always as model 3, a bike, whatever the declaration says
    (AmiGTA1). It takes p3 when there is no room.
    `SETUP_REPO` stores the `FUTUREPED` p4 as the named car's owner, where
    the original keeps it (the car's turn), and takes p2 without pay.
    `DO_REPO` waits for him to drive the car, then pays p5 and takes p2.
    Meanwhile its p4 counts down a frame at a time in the command itself.
    At 0 the owner is made at his declaration and walks to the car; there
    he gets in and drives it off as traffic, and he can still be robbed of
    it (AmiGTA1).
    `FREEZE_ENTER` turns the Enter key off, so the player cannot leave the
    rigged car he has just stolen, until `UNFREEZE_ENTER`; both pay p5 and
    take p2. `FREEZE_TIMED`'s countdown does not block Enter (DOSBox-X).
  - the model car (`MISSION_VM.md`, "The model car"; DOSBox-X):
    `START_MODEL` waits until he drives, then leaves his car standing,
    locked, and puts him at the wheel of a model car (style model 47) made
    where it is, with its heading. p5 is how many model cars the job has;
    each start spends one, and with none left it takes p3. It takes p2
    without pay. `DO_MODEL` watches the session. Fire sets the model car
    off as a car wreck, the player's blast. The camera stays on the wreck
    for 101 game frames, and then he is back in his own car with the next
    model car under it. After the last one, `DO_MODEL` takes p3. Enter in
    the model car also takes p3 at once, and he is out of his own car on
    foot. The car p4 names written off takes p2 some 100 frames later
    (AmiGTA1), and his death ends the session and the process. It never
    pays. `RETURN_CONTROL` gives him his own car back and ends the session.
    It pays p5 and takes p2. His own car is not protected: wrecked, it
    takes him with it.
  - map: `CHANGE_BLOCK` sets a `BLOCK_INFO`'s block type word (and, from
    bits 16–23, its extra byte), and `CHANGE_TYPE` one of its face tiles,
    as measured in the DOS original. The city is drawn again where it changed. Both
    pay p5 and take p2.
  - blasts: `EXPLODE`, `PLAIN_EXPL_BUILDING` and `EXPL_NO_FIRE` set off a
    blast against face p4 of the block that p1's `DUMMY` (or `TARGET`)
    stands on, with two fires along the wall; only `EXPLODE` leaves rubble
    (AmiGTA1, unmeasured). The blast is not the player's. All three pay p5
    and take p2.
    `STEAL` waits for the player to take the named car. Its timeout also runs
    while the target has no car.
    `IS_PED_IN_CAR` tests the named person and optional car model. A target
    without a bound person takes p3.
    `CHECK_CAR` checks which car the player is driving and, when
    requested, its current paint. An unspawned target takes p3.
    `IS_GOAL_DEAD` pays when the player dies, a bound mission car is wrecked
    or removed, or a spawned or seated pedestrian dies. A positive p4 also
    requires a spawned pedestrian to have been killed by p4, the player or
    another spawned pedestrian. An unspawned target takes p3.
    `DESTROY` waits until the named car is wrecked or removed, the spawned
    or seated pedestrian dies, or the player dies. Then it pays p5 and takes
    p2. A positive p4 sets the timeout in frames, and expiry takes p3 without
    pay. With no timeout, an unspawned target keeps it waiting.
  - `RESET`, `RESET_WITH_BRIEFS` and an answered `MPHONE` release temporary
    mission cars to traffic and remove temporary telephone objects. Flagged
    cars and phones survive cleanup. Answering and `RESET_WITH_BRIEFS`
    clear the previous job’s messages.
    `MPHONE` skips missing and non-phone labels, keeps each phone’s handler
    offset, and ends the process if the group contains no phones.
- **Any other command:** a process that reaches it waits there and logs
  its section and line once. It never takes the command's success path.
  AmiGTA1 takes it for a command it lacks.
- **Declarations:**
  - The interpreter fires `TRIGGER`s, `MPHONES`, `PHONE_TOGG`s,
    `DUM_MISSION_TRIG`s (once `ENABLE`d, when their car comes near),
    `DAMAGE_TRIG`s and `ALT_DAMAGE_TRIG`s (once `ENABLE`d, when the car he
    drove into their square, a model car included, is wrecked there),
    `CORRECT_CAR_TRIG`s (once `ENABLE`d, when he drives the car their
    third number names into their square), `CORRECT_MOD_TRIG`s (armed
    from the start, when he drives a car of the model their third number
    names into their square; a car of another model latches them, and the
    right model then fires them anywhere until `DISABLE` and `ENABLE`
    re-arm them: DOSBox-X), `CARDESTROY_TRIG`s (once
    `ENABLE`d, when the car their third number names is a wreck in their
    square and he is not at its wheel), `GUN_TRIG`s (when he fires a
    gun with his own block in their square,
    edge included; a punch, or a shot into the square from outside, does
    not count: DOSBox-X, `M6B_PROBES.md`), `GUN_SCREEN_TRIG`s (once
    `ENABLE`d, when he fires a gun on foot while the man their second
    number names is made, alive and on screen: DOSBox-X),
    `CARWAIT_TRIG`s (once `ENABLE`d, when the car their second number
    names has stood still on screen for 65 frames, parked or stopped where
    it was sent, and he is not at its wheel: DOSBox-X),
    `CARSTUCK_TRIG`s (the same, with the car on a block with no road
    arrows; a still car on the road never counts, even one sent and held
    there: DOSBox-X),
    `MOVING_TRIG_HIRED`s (once `ENABLE`d, which gives one its car, when he
    comes within its radius of the car its first number names; it starts
    no line and does not send the car anywhere: DOSBox-X),
    `MOVING_TRIG`s (the same, frame for frame; none of the eight stock
    ones is ever `ENABLE`d, so none acts: DOSBox-X),
    `CARBOMB_TRIG`s (once `ENABLE`d, when he is at the wheel of the car
    their first number names and it has a bomb in it: the job moves on as
    the bomb shop fits it, the owner says; their second number is the
    line), `DUM_PED_BLOCK_TRIG`s (armed from the start, when the man
    their third number names comes within their radius: DOSBox-X) and
    `PEDCAR_TRIG`s (once `ENABLE`d, when the man their second number
    names sits in the car their third number names; their first is the
    line: AmiGTA1, not measured), counts
    with the counters, makes and rings the `TELEPHONE`s, which are drawn,
    and places each `PARKED` car in the fleet. A `HELLS` is a parked bike
    and stands from the start in the same way. This is a guess: [2]'s
    `STEAL 273` has him take one, and AmiGTA1 makes none. It keeps each
    `FUTURECAR`'s model and turn for its `PARKED_ON`, and each `FUTURE`'s
    object for its `DROP_ON`, which ignores the turn.
  - `TARGET_SCORE` (one per city) needs nothing: the original keeps its
    value, but nothing in a single-player game acts on it. A level ends by
    its script's own `SCORE_CHECK` (DOSBox-X; `MISSION_VM.md`, "The points
    target"). `OBJECT` ([1]'s `200`, briefcase object 47 inside Diamond
    Wholesalers) places its object at section load at its exact original
    pixels and inverted `z` (surviving `RESET`; removed by `KILL_OBJ` or
    `KILL_DROP`).
  - Each `PED` stands in the level from its start, as the original makes
    them when it loads, and takes its type as `CHANGE_PED_TYPE` gives one:
    a type 5 follows the pedestrian its fourth number names.
    Every other kind that makes a trigger gets its record in the
    original's order, but none of those fires yet.
  - Each `DOOR` is made in the map as the original makes it: its blocks
    flagged flat, a wall on its edge, and its face drawn from the style's
    aux tiles. The scan's door pass opens it for a player in a car and
    shuts it behind him, and it animates as the original's does.
  - The world reads five kinds when it loads a level:
    - `PLAYER` (the start);
    - `POWERUP`: a crate on every one, which only a test script without
      the interpreter keeps. With the interpreter on, the crates are the
      script's `POWERUP_ON`s', as in the original;
    - `SPRAY`, `BOMBSHOP` and `BOMBSHOP_COST` (the shops).

## The tables

GTA's `MISSION.INI`, single-player sections. `No.` is the original's
number. In the ppc-sim column, `yes` marks a command the VM carries out or
a declaration kind the world reads.

<!-- BEGIN ppc-tool mission coverage --markdown -->
Sections [1] [2] [102] [103] [202] [203].

Commands: 129 of the original's 150 in use, on 20130 lines. ppc-sim runs 129 of them, 20130 of the 20130 lines (100.0%).

Declarations: 50 of the original's 72 kinds in use, on 4568 lines. ppc-sim reads 50 of them, 4568 of the 4568 lines (100.0%).

| No. | Command                    | Lines | [1] | [2] | [102] | [103] | [202] | [203] | ppc-sim |
| --: | -------------------------- | ----: | --: | --: | ----: | ----: | ----: | ----: | ------- |
|   4 | `SURVIVE`                  |  1924 | 287 | 410 |   341 |   269 |   257 |   360 | yes     |
|  18 | `DISABLE`                  |  1425 | 141 | 226 |   214 |   244 |   267 |   333 | yes     |
|  89 | `KICKSTART`                |  1174 |  78 | 104 |   198 |   153 |   326 |   315 | yes     |
|  64 | `POWERUP_ON`               |  1092 | 175 | 159 |   215 |   212 |   163 |   168 | yes     |
| 111 | `MOBILE_BRIEF`             |  1059 | 125 | 164 |   176 |   145 |   281 |   168 | yes     |
|  36 | `ARROW_OFF`                |  1041 |  99 | 141 |   213 |   150 |   282 |   156 | yes     |
|  69 | `CHANGE_PED_TYPE`          |   970 |  33 |  52 |    73 |   115 |   219 |   478 | yes     |
| 105 | `IS_GOAL_DEAD`             |   925 |  83 |  84 |    61 |   120 |   163 |   414 | yes     |
|  19 | `ENABLE`                   |   793 |  95 | 115 |   121 |   143 |   156 |   163 | yes     |
| 116 | `MESSAGE_BRIEF`            |   669 |  75 |  94 |   138 |   104 |   117 |   141 | yes     |
| 129 | `RESET`                    |   497 |  43 |  61 |    85 |    50 |   164 |    94 | yes     |
|   1 | `DESTROY`                  |   452 |   4 |   6 |    67 |    58 |   130 |   187 | yes     |
|  20 | `DECCOUNT`                 |   435 |  39 |  35 |    59 |    62 |    87 |   153 | yes     |
| 101 | `KILL_SPEC_PROC`           |   418 |  16 |  20 |    85 |    47 |   160 |    90 | yes     |
|  26 | `ARROW`                    |   393 |  72 |  93 |    91 |    62 |    39 |    36 | yes     |
|  31 | `PED_ON`                   |   392 |  23 |  39 |    54 |    98 |    85 |    93 | yes     |
| 128 | `COMPARE`                  |   331 |  64 |  67 |    11 |    12 |    65 |   112 | yes     |
| 110 | `SPEECH_BRIEF`             |   313 |  36 |  54 |    49 |    30 |    57 |    87 | yes     |
| 142 | `RESET_KF`                 |   280 |  21 |  21 |    34 |    34 |    80 |    90 | yes     |
|   3 | `STEAL`                    |   255 |  21 |  35 |    59 |    24 |    90 |    26 | yes     |
| 106 | `GENERAL_ONSCREEN`         |   247 |  23 |  18 |     9 |    16 |    50 |   131 | yes     |
|  52 | `ARROWCAR`                 |   245 |  35 |  57 |    31 |    33 |    60 |    29 | yes     |
|  67 | `CHANGE_TYPE`              |   242 |   0 |   0 |     9 |     1 |   205 |    27 | yes     |
|  90 | `IS_PED_IN_CAR`            |   223 |  38 |  56 |    43 |    17 |    46 |    23 | yes     |
|  98 | `KILL_SIDE_PROC`           |   179 |  79 | 100 |     0 |     0 |     0 |     0 | yes     |
|  51 | `ARROWPED`                 |   170 |  19 |  12 |    32 |    36 |    35 |    36 | yes     |
|  65 | `PLAIN_EXPL_BUILDING`      |   167 |  40 |   0 |     0 |    17 |    48 |    62 | yes     |
| 114 | `PED_WEAPON`               |   164 |   0 |   1 |     4 |    39 |    21 |    99 | yes     |
| 133 | `IS_POWERUP_DONE`          |   158 |  18 |  18 |    20 |    22 |    38 |    42 | yes     |
| 127 | `INCCOUNT`                 |   150 |  24 |  26 |    18 |    19 |    32 |    31 | yes     |
| 135 | `FRENZY_BRIEF`             |   140 |   7 |   7 |    13 |    13 |    47 |    53 | yes     |
|  88 | `PARKED_ON`                |   135 |   6 |  15 |    26 |    28 |    42 |    18 | yes     |
|  38 | `PED_SENDTO`               |   131 |   9 |  24 |     1 |    26 |    21 |    50 | yes     |
| 134 | `STOP_FRENZY`              |   122 |  21 |  21 |    18 |    18 |    20 |    24 | yes     |
|  91 | `CANCEL_BRIEFING`          |   117 |   8 |   7 |    55 |    15 |     5 |    27 | yes     |
| 119 | `DROP_WANTED_LEVEL`        |   114 |  11 |  16 |    18 |    20 |    27 |    22 | yes     |
| 130 | `KEEP_THIS_PROC`           |   113 |   6 |   6 |    36 |    22 |    21 |    22 | yes     |
|  37 | `P_BRIEF`                  |   111 |  12 |  14 |    28 |    29 |     0 |    28 | yes     |
| 141 | `KF_PROCESS`               |   102 |   7 |   7 |    12 |    12 |    30 |    34 | yes     |
|  70 | `DOOR_ON`                  |   101 |  14 |  38 |    24 |    25 |     0 |     0 | yes     |
|  39 | `WAIT_FOR_PED`             |   100 |   9 |  24 |     1 |     6 |    13 |    47 | yes     |
|  45 | `MISSION_END`              |    91 |  11 |  14 |    18 |    16 |    16 |    16 | yes     |
| 132 | `DEAD_ARRESTED`            |    90 |   8 |   8 |    24 |    17 |    14 |    19 | yes     |
|  15 | `BRIEF`                    |    78 |   5 |   7 |    16 |    13 |    17 |    20 | yes     |
| 104 | `FRENZY_CHECK`             |    70 |   7 |   7 |    12 |    12 |    15 |    17 | yes     |
| 103 | `FRENZY_SET`               |    70 |   7 |   7 |    12 |    12 |    15 |    17 | yes     |
|  85 | `CHECK_CAR`                |    59 |  22 |  31 |     4 |     1 |     0 |     1 | yes     |
|   8 | `DUMMYON`                  |    55 |   0 |   8 |     6 |    17 |     9 |    15 | yes     |
| 109 | `LOCATE`                   |    55 |   0 |   0 |    21 |    18 |    15 |     1 | yes     |
|  71 | `DOOR_OFF`                 |    54 |   2 |  12 |     6 |     4 |    15 |    15 | yes     |
| 138 | `KF_CANCEL_BRIEFING`       |    54 |   0 |   0 |    12 |    12 |    15 |    15 | yes     |
|  79 | `KILL_PED`                 |    54 |  10 |  12 |     1 |     3 |    12 |    16 | yes     |
|  23 | `PARK`                     |    51 |   7 |  18 |     6 |     6 |    12 |     2 | yes     |
|  17 | `DONOWT`                   |    48 |  16 |  27 |     2 |     1 |     1 |     1 | yes     |
|   2 | `ANSWER`                   |    47 |   5 |   5 |    16 |     8 |     5 |     8 | yes     |
|   9 | `SENDTO`                   |    46 |   0 |  17 |     3 |    13 |    10 |     3 | yes     |
|  12 | `EXPLODE`                  |    45 |  20 |  14 |     0 |    11 |     0 |     0 | yes     |
|  33 | `CAR_ON`                   |    42 |   0 |   7 |     0 |    15 |     7 |    13 | yes     |
|  68 | `P_BRIEF_TIMED`            |    42 |   6 |   7 |    13 |     7 |     2 |     7 | yes     |
|  27 | `LOCK_DOOR`                |    41 |   0 |   2 |    14 |    10 |     3 |    12 | yes     |
|  78 | `GET_DRIVER_INFO`          |    40 |   0 |   3 |     6 |    11 |    10 |    10 | yes     |
|  75 | `PED_OUT_OF_CAR`           |    40 |   0 |   3 |     6 |    11 |    10 |    10 | yes     |
|  49 | `RETURN_CONTROL`           |    37 |   0 |   5 |     6 |     8 |     9 |     9 | yes     |
|  24 | `SETBOMB`                  |    35 |   7 |   6 |     1 |     1 |    10 |    10 | yes     |
|  21 | `GOTO`                     |    33 |   0 |   0 |    13 |     6 |    12 |     2 | yes     |
| 139 | `KF_BRIEF_GENERAL`         |    32 |   0 |   0 |     0 |     0 |    15 |    17 | yes     |
| 140 | `KF_CANCEL_GENERAL`        |    32 |   0 |   0 |     0 |     0 |    15 |    17 | yes     |
| 100 | `POWERUP_OFF`              |    32 |   0 |   0 |     0 |     0 |    15 |    17 | yes     |
|  74 | `CLOSE_DOOR`               |    31 |   3 |  14 |     3 |     4 |     6 |     1 | yes     |
| 120 | `IS_PED_ARRESTED`          |    27 |   4 |   6 |     1 |     4 |     6 |     6 | yes     |
|  28 | `UNLOCK_DOOR`              |    27 |   0 |   3 |     6 |     5 |     3 |    10 | yes     |
|  66 | `CHANGE_BLOCK`             |    26 |   0 |   0 |     7 |     1 |     9 |     9 | yes     |
| 136 | `ADD_A_LIFE`               |    24 |   0 |   0 |    12 |    12 |     0 |     0 | yes     |
|  22 | `CRANE`                    |    24 |   4 |   4 |     4 |     4 |     4 |     4 | yes     |
|  53 | `REMAP_PED`                |    24 |   1 |   4 |     1 |     4 |     7 |     7 | yes     |
|  95 | `EXPL_NO_FIRE`             |    23 |   0 |   0 |    12 |    11 |     0 |     0 | yes     |
| 148 | `INC_HEADS`                |    22 |   0 |   2 |     0 |     0 |    15 |     5 | yes     |
| 137 | `KF_BRIEF_TIMED`           |    22 |   0 |   0 |     6 |     6 |     5 |     5 | yes     |
|  46 | `EXPLODE_CAR`              |    21 |   0 |   2 |     9 |     4 |     0 |     6 | yes     |
|  43 | `KILL_OBJ`                 |    21 |   1 |   4 |    10 |     2 |     4 |     0 | yes     |
|  73 | `OPEN_DOOR`                |    21 |   0 |   6 |     8 |     7 |     0 |     0 | yes     |
| 124 | `SET_PED_SPEED`            |    20 |   2 |   2 |     5 |     1 |     2 |     8 | yes     |
| 118 | `PED_POLICE`               |    19 |   0 |   0 |     6 |    10 |     3 |     0 | yes     |
|  40 | `PED_BACK`                 |    18 |   4 |   4 |     2 |     0 |     4 |     4 | yes     |
|  81 | `BANK_ALARM_OFF`           |    16 |   9 |   1 |     1 |     0 |     5 |     0 | yes     |
|  11 | `MAKEOBJ`                  |    16 |   0 |   0 |    10 |     2 |     4 |     0 | yes     |
| 113 | `SET_NO_COLLIDE`           |    15 |   0 |   0 |     0 |     5 |     5 |     5 | yes     |
|  83 | `DUMMY_DRIVE_ON`           |    14 |   0 |   0 |     6 |     5 |     3 |     0 | yes     |
| 149 | `IS_PED_STUNNED`           |    14 |   0 |   0 |     8 |     1 |     0 |     5 | yes     |
|  99 | `SET_KILLTRIG`             |    14 |   0 |   0 |     3 |     0 |     7 |     4 | yes     |
|  94 | `UNFREEZE_ENTER`           |    14 |   5 |   4 |     0 |     5 |     0 |     0 | yes     |
|  76 | `BANK_ROBBERY`             |    13 |   3 |   3 |     1 |     5 |     1 |     0 | yes     |
|  48 | `DO_MODEL`                 |    12 |   0 |   1 |     2 |     3 |     3 |     3 | yes     |
|  87 | `EXPL_PED`                 |    12 |   0 |   0 |     6 |     3 |     1 |     2 | yes     |
|  16 | `MPHONE`                   |    12 |   1 |   1 |     2 |     2 |     3 |     3 | yes     |
|  47 | `START_MODEL`              |    12 |   0 |   1 |     2 |     3 |     3 |     3 | yes     |
| 107 | `GET_CAR_INFO`             |     9 |   0 |   0 |     3 |     4 |     1 |     1 | yes     |
| 121 | `HELL_ON`                  |     9 |   3 |   2 |     0 |     0 |     4 |     0 | yes     |
|  96 | `KILL_PROCESS`             |     9 |   0 |   0 |     9 |     0 |     0 |     0 | yes     |
|  97 | `NEXT_KICK`                |     8 |   0 |   0 |     7 |     0 |     1 |     0 | yes     |
| 144 | `RED_ARROW`                |     8 |   2 |   2 |     1 |     1 |     1 |     1 | yes     |
| 102 | `SCORE_CHECK`              |     8 |   1 |   1 |     2 |     2 |     1 |     1 | yes     |
|  10 | `END`                      |     7 |   2 |   1 |     1 |     1 |     1 |     1 | yes     |
|  93 | `FREEZE_ENTER`             |     7 |   2 |   1 |     0 |     4 |     0 |     0 | yes     |
|  92 | `FREEZE_TIMED`             |     7 |   1 |   0 |     0 |     3 |     2 |     1 | yes     |
|  58 | `MODEL_HUNT`               |     7 |   0 |   0 |     0 |     0 |     4 |     3 | yes     |
|  50 | `KILL_CAR`                 |     6 |   1 |   3 |     1 |     0 |     0 |     1 | yes     |
| 112 | `PIXEL_CAR_ON`             |     6 |   0 |   0 |     0 |     5 |     0 |     1 | yes     |
|  60 | `STARTUP`                  |     6 |   1 |   1 |     1 |     1 |     1 |     1 | yes     |
|  80 | `BANK_ALARM_ON`            |     5 |   2 |   1 |     1 |     0 |     1 |     0 | yes     |
| 146 | `RED_ARROW_OFF`            |     5 |   2 |   1 |     0 |     0 |     2 |     0 | yes     |
|  34 | `ARMEDMESS`                |     4 |   2 |   2 |     0 |     0 |     0 |     0 | yes     |
|  32 | `KILL_DROP`                |     4 |   2 |   2 |     0 |     0 |     0 |     0 | yes     |
|  35 | `DISARMMESS`               |     3 |   2 |   1 |     0 |     0 |     0 |     0 | yes     |
|  44 | `DO_GTA`                   |     3 |   2 |   1 |     0 |     0 |     0 |     0 | yes     |
|  30 | `DROP_ON`                  |     3 |   1 |   2 |     0 |     0 |     0 |     0 | yes     |
|  57 | `GOTO_DROPOFF`             |     3 |   1 |   2 |     0 |     0 |     0 |     0 | yes     |
|   6 | `HUNTOFF`                  |     3 |   0 |   0 |     0 |     0 |     2 |     1 | yes     |
|   5 | `HUNTON`                   |     3 |   0 |   0 |     0 |     0 |     2 |     1 | yes     |
| 125 | `IS_PLAYER_ON_TRAIN`       |     3 |   1 |   2 |     0 |     0 |     0 |     0 | yes     |
|  42 | `DO_REPO`                  |     2 |   0 |   2 |     0 |     0 |     0 |     0 | yes     |
| 115 | `FREEUP_CAR`               |     2 |   0 |   2 |     0 |     0 |     0 |     0 | yes     |
|  13 | `OBTAIN`                   |     2 |   0 |   2 |     0 |     0 |     0 |     0 | yes     |
| 117 | `PARKED_PIXELS_ON`         |     2 |   0 |   0 |     0 |     2 |     0 |     0 | yes     |
|  84 | `PLAYER_ARE_BOTH_ONSCREEN` |     2 |   1 |   0 |     0 |     0 |     0 |     1 | yes     |
| 145 | `RESET_WITH_BRIEFS`        |     2 |   0 |   0 |     2 |     0 |     0 |     0 | yes     |
|  41 | `SETUP_REPO`               |     2 |   0 |   2 |     0 |     0 |     0 |     0 | yes     |
|  14 | `THROW`                    |     2 |   0 |   2 |     0 |     0 |     0 |     0 | yes     |
| 126 | `WRECK_A_TRAIN`            |     2 |   1 |   1 |     0 |     0 |     0 |     0 | yes     |

In the original's table but used by none of these sections: `LOCATE_STOPPED`, `DRIVEON`, `ESCORT`, `EXPL_LAST`, `REMAP_CAR`, `ARE_BOTH_ONSCREEN`, `THROW_TO_POINT`, `MODEL_FUTURE`, `CHECK_PEDBACK`, `START_HIRED_ESC`, `DUMMY_OFF`, `WRECK_CURR_TRAIN`, `DELAY_CRIME`, `GARAGE_SEND`, `WAIT_FOR_PLAYER`, `START_CHOPPER`, `XXXX`, `SET_COLLIDE`, `WAIT_FOR_PLAYERS`, `IS_A_TRAIN_WRECKED`.

| No. | Declaration              | Lines | [1] | [2] | [102] | [103] | [202] | [203] | ppc-sim |
| --: | ------------------------ | ----: | --: | --: | ----: | ----: | ----: | ----: | ------- |
|  50 | `POWERUP`                |  1009 | 151 | 151 |   201 |   198 |   150 |   158 | yes     |
|   7 | `TELEPHONE`              |   691 | 128 | 128 |    90 |    89 |   128 |   128 | yes     |
|  24 | `FUTUREPED`              |   424 |  31 |  49 |    57 |    98 |    85 |   104 | yes     |
|   8 | `TRIGGER`                |   420 |  55 |  79 |    80 |    76 |    55 |    75 | yes     |
|  15 | `DUMMY`                  |   388 |  95 |  48 |    38 |    50 |    89 |    68 | yes     |
|  51 | `BLOCK_INFO`             |   253 |   0 |   1 |    16 |     2 |   206 |    28 | yes     |
|  29 | `FUTURECAR`              |   227 |  11 |  36 |    28 |    43 |    67 |    42 | yes     |
|  10 | `TARGET`                 |   171 |  13 |  25 |    15 |    47 |    20 |    51 | yes     |
|  12 | `COUNTER`                |   145 |  11 |  11 |    17 |    19 |    34 |    53 | yes     |
|   9 | `DOOR`                   |   143 |  15 |  31 |    31 |    33 |    12 |    21 | yes     |
|   5 | `PARKED`                 |    74 |   9 |  12 |     8 |     9 |    19 |    17 | yes     |
|  25 | `CARTRIGGER`             |    71 |   7 |  11 |     6 |     9 |    19 |    19 | yes     |
|  42 | `DUM_MISSION_TRIG`       |    68 |   1 |  38 |     2 |    13 |    11 |     3 | yes     |
|  44 | `CORRECT_CAR_TRIG`       |    55 |   0 |   0 |    13 |     9 |    26 |     7 | yes     |
|  16 | `SPRAY`                  |    50 |  15 |  15 |     5 |     5 |     5 |     5 | yes     |
|   1 | `PED`                    |    39 |   0 |   0 |     1 |     1 |    14 |    23 | yes     |
|  20 | `BOMBSHOP`               |    28 |   7 |   7 |     3 |     3 |     4 |     4 | yes     |
|  11 | `FUTURE`                 |    25 |   3 |   4 |    10 |     2 |     5 |     1 | yes     |
|  17 | `BARRIER`                |    24 |   0 |   8 |     8 |     8 |     0 |     0 | yes     |
|  13 | `CRANE`                  |    24 |   4 |   4 |     4 |     4 |     4 |     4 | yes     |
|  59 | `CARDESTROY_TRIG`        |    23 |   0 |   0 |     1 |     4 |     9 |     9 | yes     |
|  58 | `GUN_SCREEN_TRIG`        |    23 |   0 |   0 |     3 |     6 |     2 |    12 | yes     |
|  60 | `CARWAIT_TRIG`           |    22 |   0 |   0 |     6 |     8 |     2 |     6 | yes     |
|  57 | `GUN_TRIG`               |    20 |   3 |   3 |     0 |     0 |     5 |     9 | yes     |
|  40 | `SPECIFIC_DOOR`          |    19 |   0 |   0 |     4 |     2 |    11 |     2 | yes     |
|  53 | `MOVING_TRIG_HIRED`      |    14 |   0 |   0 |     3 |     5 |     4 |     2 | yes     |
|  34 | `MPHONES`                |    12 |   1 |   1 |     2 |     2 |     3 |     3 | yes     |
|  39 | `PHONE_TOGG`             |    12 |   1 |   1 |     2 |     2 |     3 |     3 | yes     |
|  55 | `CARBOMB_TRIG`           |     9 |   0 |   0 |     2 |     1 |     3 |     3 | yes     |
|  66 | `MISSION_COUNTER`        |     8 |   2 |   2 |     1 |     1 |     1 |     1 | yes     |
|  32 | `MOVING_TRIG`            |     8 |   0 |   0 |     0 |     4 |     0 |     4 | yes     |
|  27 | `HELLS`                  |     7 |   4 |   3 |     0 |     0 |     0 |     0 | yes     |
|  68 | `MISSION_TOTAL`          |     7 |   1 |   1 |     1 |     2 |     1 |     1 | yes     |
|  36 | `GTA_DEMAND`             |     6 |   3 |   3 |     0 |     0 |     0 |     0 | yes     |
|   3 | `PLAYER`                 |     6 |   1 |   1 |     1 |     1 |     1 |     1 | yes     |
|  67 | `SECRET_MISSION_COUNTER` |     6 |   1 |   1 |     1 |     1 |     1 |     1 | yes     |
|  41 | `TARGET_SCORE`           |     6 |   1 |   1 |     1 |     1 |     1 |     1 | yes     |
|  69 | `CARSTUCK_TRIG`          |     5 |   0 |   0 |     0 |     0 |     3 |     2 | yes     |
|  70 | `BASIC_BARRIER`          |     4 |   0 |   0 |     0 |     4 |     0 |     0 | yes     |
|  64 | `PARKED_PIXELS`          |     4 |   0 |   0 |     0 |     0 |     2 |     2 | yes     |
|  63 | `DUM_PED_BLOCK_TRIG`     |     3 |   0 |   0 |     0 |     3 |     0 |     0 | yes     |
|  65 | `CHOPPER_ENDPOINT`       |     2 |   0 |   0 |     0 |     0 |     1 |     1 | yes     |
|  43 | `CORRECT_MOD_TRIG`       |     2 |   0 |   0 |     1 |     0 |     0 |     1 | yes     |
|  56 | `DAMAGE_TRIG`            |     2 |   0 |   0 |     0 |     2 |     0 |     0 | yes     |
|  31 | `MODEL_BARRIER`          |     2 |   0 |   0 |     2 |     0 |     0 |     0 | yes     |
|  61 | `PEDCAR_TRIG`            |     2 |   0 |   0 |     1 |     0 |     0 |     1 | yes     |
|  33 | `SPECIFIC_BARR`          |     2 |   0 |   0 |     2 |     0 |     0 |     0 | yes     |
|  71 | `ALT_DAMAGE_TRIG`        |     1 |   0 |   0 |     1 |     0 |     0 |     0 | yes     |
|  38 | `BOMBSHOP_COST`          |     1 |   0 |   1 |     0 |     0 |     0 |     0 | yes     |
|   2 | `OBJECT`                 |     1 |   1 |   0 |     0 |     0 |     0 |     0 | yes     |

In the original's table but used by none of these sections: `CAR`, `DRIVER`, `MODEL`, `CLOCK`, `ESCORT`, `CARBOMB`, `ESCORTED`, `STOPPED`, `INIT`, `FUTUREDROP`, `DRIVER_PARK`, `ONETRIGGER`, `MODEL_DOOR`, `MY_MODEL`, `CLOCK_START`, `CLOCK_STOP`, `MIDPOINT_MULTI`, `MID_MULTI_SETUP`, `FINAL_MULTI`, `SPECIFIC_DOOR_BOMB`, `SETUP_SPEED`, `CANNON_START`.
<!-- END ppc-tool mission coverage --markdown -->

The two "used by none" lists count GTA's single-player sections only.
Of their names, `WAIT_FOR_PLAYERS` and the four declaration kinds named
under Multiplayer appear in multiplayer sections, and `EXPL_LAST` and
`REMAP_CAR` appear in London's scripts. No mission file of the three games
uses any of the rest, in single-player or multiplayer sections: 17 commands
and 18 declaration kinds.
