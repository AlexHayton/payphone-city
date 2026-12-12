//! Generate synthetic DOSBox-X probe overlays (`ppc-tool probe-overlay`).

use std::path::Path;

use anyhow::{Context, Result, bail};
use ppc_formats::cmp::{Block, BlockPos, Cmp, CmpBuilder, District, StartupObject};
use ppc_formats::mission;

const ROAD: u16 = 0x20;
const PAVEMENT: u16 = 0x30;
const BUILDING: u16 = 0x50;

#[derive(Clone, Copy)]
enum Cell {
    Pavement,
    Road,
    Building,
    Water,
}

struct GeneratedOverlay {
    cmp_bytes: Vec<u8>,
    ini_bytes: Vec<u8>,
    cmp: Cmp,
}

fn fill_arena(cell: impl Fn(u8, u8) -> Cell) -> CmpBuilder {
    fill_arena_width(104, 151, cell)
}

fn fill_arena_width(west: u8, east: u8, cell: impl Fn(u8, u8) -> Cell) -> CmpBuilder {
    let mut b = CmpBuilder::new(1);
    b.sample_number(0);

    let floor_empty = Block::default();
    let road_floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    let pavement_floor = Block {
        faces: [0, 0, 0, 0, 7],
        ..Block::default()
    };
    let water_floor = Block {
        faces: [0, 0, 0, 0, 41],
        ..Block::default()
    };
    let water = Block {
        type_map: 0x10,
        ..Block::default()
    };
    let road = Block {
        type_map: ROAD,
        ..Block::default()
    };
    let pavement = Block {
        type_map: PAVEMENT,
        ..Block::default()
    };
    let building = Block {
        type_map: BUILDING,
        faces: [7, 7, 7, 7, 7],
        ..Block::default()
    };

    for x in west..=east {
        for y in 104u8..152 {
            let perimeter = x == west || x == east || y == 104 || y == 151;
            let kind = if perimeter {
                Cell::Building
            } else {
                cell(x, y)
            };
            match kind {
                Cell::Building => {
                    b.set(x, y, 0, floor_empty)
                        .set(x, y, 1, pavement_floor)
                        .set(x, y, 2, building);
                }
                Cell::Road => {
                    b.set(x, y, 0, floor_empty)
                        .set(x, y, 1, road_floor)
                        .set(x, y, 2, road);
                }
                Cell::Pavement => {
                    b.set(x, y, 0, floor_empty)
                        .set(x, y, 1, pavement_floor)
                        .set(x, y, 2, pavement);
                }
                Cell::Water => {
                    b.set(x, y, 0, water_floor).set(x, y, 1, water);
                }
            }
        }
    }
    b
}

fn finish_cmp(b: &mut CmpBuilder, district_name: &str) -> Result<(Vec<u8>, Cmp)> {
    finish_cmp_with_hospital(
        b,
        district_name,
        BlockPos {
            x: 136,
            y: 120,
            z: 4,
        },
    )
}

fn finish_cmp_with_hospital(
    b: &mut CmpBuilder,
    district_name: &str,
    hospital: BlockPos,
) -> Result<(Vec<u8>, Cmp)> {
    b.police_station(BlockPos {
        x: 120,
        y: 120,
        z: 4,
    })
    .hospital(hospital)
    .fire_station(BlockPos {
        x: 120,
        y: 136,
        z: 4,
    })
    .district(District {
        x: 1,
        y: 1,
        w: 253,
        h: 255,
        sample: 0,
        name: district_name.into(),
    });
    let cmp_bytes = b.build();
    let cmp = Cmp::parse(&cmp_bytes).context("validating generated CMP")?;
    Ok((cmp_bytes, cmp))
}

fn build_mission_ini(title: &str, decls: &[&str]) -> Result<Vec<u8>> {
    build_mission_ini_with_cmds(title, decls, &["0 DONOWT 0 0 0 0 0"])
}

fn build_mission_ini_with_cmds(title: &str, decls: &[&str], cmds: &[&str]) -> Result<Vec<u8>> {
    let mut lines = vec![
        "[1]".to_string(),
        String::new(),
        format!("{title}, 22, test.cmp, 0,"),
        "100 1 1 1 1 0".to_string(),
        String::new(),
    ];
    lines.extend(decls.iter().map(|s| (*s).to_string()));
    lines.extend([
        "10 1 (0,0,0) MISSION_COUNTER 4 0".to_string(),
        "11 1 (0,0,0) SECRET_MISSION_COUNTER 7 0".to_string(),
        "12 1 (0,0,0) MISSION_TOTAL 11 0".to_string(),
        "13 1 (0,0,0) TARGET_SCORE 1000000 0".to_string(),
        "-1".to_string(),
    ]);
    lines.extend(cmds.iter().map(|s| (*s).to_string()));
    lines.extend(["-1".to_string(), "\x1a".to_string()]);
    let ini_bytes = lines.join("\r\n").into_bytes();
    mission::parse(&ini_bytes).context("validating generated MISSION.INI")?;
    Ok(ini_bytes)
}

/// Built synthetic overlay files in memory.
fn build_arena() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        let landmark = (132..134).contains(&x) && (124..126).contains(&y);
        let on_road = (126..131).contains(&x) || (126..131).contains(&y);
        if landmark {
            Cell::Building
        } else if on_road {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });

    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Arena")?;
    let ini_bytes = build_mission_ini(
        "Probe Arena",
        &[
            "1 1 (129,128,4) PARKED 31 0",
            "2 1 (127,128,4) PLAYER 1 256",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// Where a Hare Krishna line goes round corners, for the owner to eyeball
/// (`docs/M6B_KRISHNA_TEST_PLAN.md`, K9).
///
/// Pavement one block wide runs in staircases from north-west to south-east,
/// turning every 3 blocks, left and right in turn. 3 blocks of road part one
/// staircase from the next: too far for a passer-by to cross, so the leader
/// has to take every corner. North of the avenue, road fills the inside of
/// each corner, so a follower who cuts it is seen on the road. South of it,
/// a building does, as at a city block's corner, so one who cuts snags.
///
/// The player starts on foot on the avenue (y 127..=129, road) with a
/// Bulldog beside him, as in `arena`.
fn build_corners() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        let (x, y) = (i32::from(x), i32::from(y));
        if (127..=129).contains(&y) {
            return Cell::Road;
        }
        let band = (x - y).div_euclid(STAIR_PERIOD);
        let across = (x - y).rem_euclid(STAIR_PERIOD);
        if across > STAIR_STEP {
            return Cell::Road;
        }
        let along = x - band * STAIR_PERIOD;
        if along % STAIR_STEP == 0 || y % STAIR_STEP == 0 {
            Cell::Pavement
        } else if y < 127 {
            Cell::Road
        } else {
            Cell::Building
        }
    });

    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Corners")?;
    let ini_bytes = build_mission_ini(
        "Probe Corners",
        &[
            "1 1 (129,128,4) PARKED 31 0",
            "2 1 (127,128,4) PLAYER 1 256",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// `corners`: a staircase turns every this many blocks.
const STAIR_STEP: i32 = 3;
/// `corners`: one staircase repeats this many blocks along a row; the 4 of
/// a staircase's band and 3 of road.
const STAIR_PERIOD: i32 = 7;

fn build_shooting() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        let target_wall = x == 130 && (127..130).contains(&y);
        let ruler_even = y == 126 && (120..132).contains(&x) && x.is_multiple_of(2);
        if target_wall {
            Cell::Building
        } else if ruler_even {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });

    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Shooting")?;
    let ini_bytes = build_mission_ini(
        "Probe Shooting",
        &[
            "2 1 (127,128,4) PLAYER 0 256",
            "3 (127,130,4) POWERUP 1 99",
            "4 (126,130,4) POWERUP 2 99",
            "5 (125,130,4) POWERUP 3 99",
            "6 (124,130,4) POWERUP 4 99",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_getin() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });

    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Get-In")?;
    let ini_bytes = build_mission_ini(
        "Probe Get-In",
        &[
            "1 1 (128,128,4) PARKED 31 0",
            "2 1 (125,128,4) PARKED 31 0",
            "3 1 (127,125,4) PARKED 4 256",
            "4 1 (127,131,4) PARKED 3 256",
            "5 1 (127,128,4) PLAYER 1 256",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// What a car and a walker do to park benches (style object 8, `32×16×8`,
/// 13 frames). The Bulldog at (128,128) with the player beside it at
/// (129,128). Measured: a `PARKED` turn of 0 faces the car south, and the
/// player walks off east whether his `PLAYER` turn is 256 or 768. So
/// straight ahead of the car, down the middle of x=128, stand three
/// benches: crossways (rot 0, drawn wide) at y=131.5, lengthways (rot 256)
/// at 134.5 and crossways again at 137.5. A fourth, lengthways, stands two
/// blocks east of the player, for walking into.
fn build_bench() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Pavement);
    for (bx, by, rotation) in [
        (128, 131, 0),
        (128, 134, 256),
        (128, 137, 0),
        (131, 128, 256),
    ] {
        b.object(StartupObject {
            x: bx * 64 + 32,
            y: by * 64 + 32,
            z: 255,
            kind: 8,
            remap: 0,
            rotation,
            pitch: 0,
            roll: 0,
        });
    }
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Bench")?;
    let ini_bytes = build_mission_ini(
        "Probe Bench",
        &[
            "1 1 (128,128,4) PARKED 31 0",
            "5 1 (129,128,4) PLAYER 1 256",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_vault() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if x == 130 && (123..=133).contains(&y) {
            Cell::Building
        } else if (123..=129).contains(&x) && (125..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    b.object(StartupObject {
        x: 130 * 64 - 18,
        y: 128 * 64 + 32,
        z: 255,
        kind: 31,
        remap: 129,
        rotation: 0,
        pitch: 0,
        roll: 0,
    })
    .object(StartupObject {
        x: 130 * 64 - 18,
        y: 131 * 64 + 32,
        z: 255,
        kind: 31,
        remap: 129,
        rotation: 512,
        pitch: 0,
        roll: 0,
    });

    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Vault")?;
    let ini_bytes = build_mission_ini(
        "Probe Vault",
        &["1 1 (124,128,4) PARKED 9 0", "2 1 (127,128,4) PLAYER 1 256"],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_blocked_exit() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if ((x == 130 || x == 126) && (128..=135).contains(&y))
            || (x == 129 && y == 132)
            || (x == 122 && (123..=127).contains(&y))
        {
            Cell::Building
        } else if ((123..=125).contains(&x) || (127..=129).contains(&x)) && (123..=135).contains(&y)
        {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    b.object(StartupObject {
        x: 130 * 64 - 19,
        y: 126 * 64 + 32,
        z: 255,
        kind: 31,
        remap: 129,
        rotation: 0,
        pitch: 0,
        roll: 0,
    })
    .object(StartupObject {
        x: 126 * 64 - 22,
        y: 126 * 64 + 16,
        z: 255,
        kind: 9,
        remap: 129,
        rotation: 0,
        pitch: 0,
        roll: 0,
    })
    .object(StartupObject {
        x: 123 * 64 + 19,
        y: 128 * 64 + 32,
        z: 255,
        kind: 31,
        remap: 129,
        rotation: 512,
        pitch: 0,
        roll: 0,
    });

    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Blocked Exit")?;
    let ini_bytes = build_mission_ini("Probe Blocked Exit", &["1 1 (126,127,4) PLAYER 1 768"])?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_water() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (123..=132).contains(&x) && (130..=135).contains(&y) {
            Cell::Water
        } else if x == 130 && (126..=129).contains(&y) {
            Cell::Building
        } else {
            Cell::Pavement
        }
    });
    let road_floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    let hospital_building = Block {
        type_map: BUILDING,
        faces: [7, 7, 7, 7, 7],
        ..Block::default()
    };
    let road_down = Block {
        type_map: ROAD | 0x02,
        ..Block::default()
    };
    let field_right = Block {
        type_map: 0x48,
        ..Block::default()
    };
    b.set(126, 124, 2, hospital_building)
        .set(127, 124, 1, road_floor)
        .set(127, 124, 2, road_down)
        .set(127, 124, 3, field_right)
        .set(128, 124, 1, road_floor)
        .set(128, 124, 2, road_down);

    let (cmp_bytes, cmp) = finish_cmp_with_hospital(
        &mut b,
        "Probe Combat Water",
        BlockPos {
            x: 127,
            y: 124,
            z: 3,
        },
    )?;
    let ini_bytes = build_mission_ini(
        "Probe Combat Water",
        &[
            "1 1 (125,128,4) PARKED 31 0",
            "2 1 (127,128,4) PLAYER 0 0",
            "3 (128,128,4) POWERUP 3 5",
            "4 (126,128,4) POWERUP 1 20",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_score() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (120..=136).contains(&x) && (120..=136).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    // Two Bulldogs west of player: #2 at (125.5, 128.5) and #3 22 wpx south at (125.5, 129.1875).
    b.object(StartupObject {
        x: 125 * 64 + 32,
        y: 128 * 64 + 32,
        z: 255,
        kind: 31,
        remap: 129,
        rotation: 256,
        pitch: 0,
        roll: 0,
    })
    .object(StartupObject {
        x: 125 * 64 + 32,
        y: 128 * 64 + 32 + 44,
        z: 255,
        kind: 31,
        remap: 129,
        rotation: 256,
        pitch: 0,
        roll: 0,
    });

    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Score")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Score",
        &[
            "2 1 (127,128,4) PLAYER 0 256",
            "3 1 (129,128,4) PARKED 31 0",
            "6 1 (123,128,4) PARKED 9 0",
            "20 (127,125,4) FUTURECAR 31 256",
            "21 (110,110,4) FUTURECAR 31 256",
            "22 (132,134,4) FUTURECAR 31 0",
            "23 1 (8352,8608,256) FUTUREPED 0 256",
            "30 (127,126,4) TRIGGER 200 0",
            "31 (127,130,4) TRIGGER 210 0",
            "32 (129,132,4) TRIGGER 220 0",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "200 DISABLE 30 0 0 0 0",
            "201 PARKED_ON 20 0 -1 0 0",
            "202 SURVIVE 0 0 0 30 0",
            "203 EXPLODE_CAR 20 0 -1 0 0",
            "204 DONOWT 0 0 0 0 0",
            "210 DISABLE 31 0 0 0 0",
            "211 PARKED_ON 21 0 -1 0 0",
            "212 SURVIVE 0 0 0 30 0",
            "213 EXPLODE_CAR 21 0 -1 0 0",
            "214 DONOWT 0 0 0 0 0",
            "220 DISABLE 32 0 0 0 0",
            "221 PARKED_ON 22 0 -1 0 0",
            "222 PED_ON 23 0 -1 136 0",
            "223 PED_WEAPON 23 0 0 2 0",
            "224 CHANGE_PED_TYPE 23 0 -1 12 22",
            "225 DONOWT 0 0 0 0 0",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_score_nonplayer() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (x == 130 && y == 129) || (x == 111 && y == 110) {
            Cell::Building
        } else if (120..=136).contains(&x) && (120..=136).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Score Nonplayer")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Score Nonplayer",
        &[
            "2 1 (127,129,4) PLAYER 1 512",
            "9 (127,129,4) TRIGGER 100 0",
            "20 (129,129,4) FUTURECAR 31 0",
            "21 (110,110,4) FUTURECAR 31 0",
            "22 (127,127,4) FUTURECAR 31 256",
            "23 1 (8152,8048,256) FUTUREPED 0 0",
            "24 1 (8168,8048,256) FUTUREPED 0 0",
            "30 (130,129,3) DUMMY 0 0",
            "31 (111,110,3) DUMMY 0 0",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 20 0 -1 0 0",
            "102 SURVIVE 0 0 0 110 0",
            "103 EXPLODE 30 0 0 0 0",
            "104 SURVIVE 0 0 0 90 0",
            "105 PARKED_ON 21 0 -1 0 0",
            "106 SURVIVE 0 0 0 15 0",
            "107 EXPLODE 31 0 0 0 0",
            "108 SURVIVE 0 0 0 90 0",
            "109 PARKED_ON 22 0 -1 0 0",
            "110 PED_ON 23 0 0 147 0",
            "111 PED_ON 24 0 0 147 0",
            "112 PED_WEAPON 23 0 0 3 0",
            "113 PED_WEAPON 24 0 0 1 0",
            "114 CHANGE_PED_TYPE 23 0 -1 21 2",
            "115 CHANGE_PED_TYPE 24 0 -1 21 2",
            "116 DONOWT 0 0 0 0 0",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_score_script() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (x, y) == (130, 129) {
            Cell::Building
        } else {
            Cell::Road
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Script Car Explosion")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Script Car Explosion",
        &[
            "2 1 (127,129,4) PLAYER 1 512",
            "9 1 (127,129,4) TRIGGER 100 1",
            "20 (129,129,4) FUTURECAR 31 0",
            "21 (125,129,4) FUTURECAR 31 0",
            "22 (127,130,4) FUTURECAR 31 0",
            "30 (130,129,1) DUMMY 0 0",
            "31 (130,129,2) DUMMY 0 0",
            "32 (130,129,3) DUMMY 0 0",
            "33 (130,129,4) DUMMY 0 0",
            "34 (130,129,5) DUMMY 0 0",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 20 0 -1 0 0",
            "102 PARKED_ON 21 0 -1 0 0",
            "103 EXPLODE 30 0 0 0 0",
            "104 SURVIVE 0 0 0 30 0",
            "105 EXPLODE 31 0 0 0 0",
            "106 SURVIVE 0 0 0 30 0",
            "107 EXPLODE 32 0 0 0 0",
            "108 SURVIVE 0 0 0 30 0",
            "109 EXPLODE 33 0 0 0 0",
            "110 SURVIVE 0 0 0 30 0",
            "111 EXPLODE 34 0 0 0 0",
            "112 PARKED_ON 22 0 -1 0 0",
            "113 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_score_npc() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (x, y) == (130, 129) {
            Cell::Pavement
        } else {
            Cell::Road
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe NPC Car Explosion")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe NPC Car Explosion",
        &[
            "2 1 (127,129,4) PLAYER 1 256",
            "9 1 (127,129,4) TRIGGER 100 1",
            "20 (128,129,4) FUTURECAR 31 0",
            "21 1 (8328,8288,256) FUTUREPED 0 768",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 20 0 -1 0 0",
            "102 UNLOCK_DOOR 20 0 0 0 0",
            "103 SET_COLLIDE 20 0 0 0 0",
            "104 PED_ON 21 0 0 147 0",
            "105 CHANGE_PED_TYPE 21 0 -1 21 2",
            "106 PED_WEAPON 21 0 0 3 0",
            "107 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_score_npc_parked() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (x, y) == (130, 129) {
            Cell::Pavement
        } else {
            Cell::Road
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Parked NPC Car Explosion")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Parked NPC Car Explosion",
        &[
            "2 1 (127,129,4) PLAYER 1 256",
            "9 1 (127,129,4) TRIGGER 100 1",
            "20 1 (128,129,4) PARKED 31 0",
            "21 1 (8328,8288,256) FUTUREPED 0 768",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PED_ON 21 0 0 147 0",
            "102 CHANGE_PED_TYPE 21 0 -1 21 2",
            "103 PED_WEAPON 21 0 0 3 0",
            "104 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// The original's numbers for a block's centre, in the pixels `FUTUREPED`
/// and `PED` declarations are written in.
const fn px(block: i32) -> i32 {
    block * 64 + 32
}

/// What happens to `PED` declarations when a level loads
/// (docs/M6B_PROBES.md, `PED` declarations). Nothing in the script makes
/// them: it only asks, a second in and again nine seconds later, whether
/// the one in the water (48) and the one off the arena (49) are dead. Each
/// answer pays its own bit (1000/2000/4000/8000), so the score says which.
/// The rest are read from RAM by `gta8.py peds`, one at a time by where
/// each starts. Every one wears its own remap, for the screenshots.
fn build_ped_decls() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (128..=129).contains(&x) && (132..=133).contains(&y) {
            Cell::Water
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe PED Declarations")?;
    let decls = [
        "2 1 (127,129,4) PLAYER 1 256".to_string(),
        "9 1 (127,129,4) TRIGGER 100 1".to_string(),
        // The stock shapes: a man standing, and a line of three as [203]
        // has them, the leader in front and the others 30 px behind.
        format!("40 1 ({},{},256) PED 0 0 147", px(124), px(129)),
        format!("41 1 ({},{},256) PED 4 256 145", px(127), px(126)),
        format!("42 1 ({},{},256) PED 5 256 146 41", px(127) - 30, px(126)),
        format!("43 1 ({},{},256) PED 5 256 144 42", px(127) - 60, px(126)),
        // Without the `1` every stock PED has.
        format!("44 ({},{},256) PED 0 0 150", px(124), px(131)),
        // Types no stock PED uses: the flee guess, and two whose
        // CHANGE_PED_TYPE renumbering is measured (21 -> 24, 42 -> 44).
        format!("45 1 ({},{},256) PED 7 0 151", px(130), px(131)),
        format!("46 1 ({},{},256) PED 21 0 152", px(131), px(128)),
        format!("47 1 ({},{},256) PED 42 0 153", px(131), px(130)),
        // In the water, and where [102]'s 3810 stands, off the arena.
        format!("48 1 ({},{},256) PED 0 0 154", px(128), px(132)),
        "49 1 (352,210,256) PED 0 0 155".to_string(),
    ];
    let decls: Vec<&str> = decls.iter().map(String::as_str).collect();
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe PED Declarations",
        &decls,
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 SURVIVE 0 0 0 25 0",
            "102 IS_GOAL_DEAD 49 103 103 0 1000",
            "103 IS_GOAL_DEAD 48 104 104 0 2000",
            "104 SURVIVE 0 0 0 200 0",
            "105 IS_GOAL_DEAD 48 106 106 0 4000",
            "106 IS_GOAL_DEAD 49 107 107 0 8000",
            "107 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// Whether `PED_ON` gives its man the `FUTUREPED`'s first number as his
/// type, with `p5` as his goal (docs/M6B_PROBES.md, PED_ON types): 81 stock
/// `PED_ON`s name the `PLAYER` in `p5`, and 102 make a `FUTUREPED` whose
/// first number is not 0. Six are made at once, each in its own remap and
/// far enough from the player that a guard does not reach him by the first
/// RAM read; `gta8.py peds` reads each one's AI type and mode.
fn build_ped_on_types() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Pavement);
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe PED_ON Types")?;
    let decls = [
        "2 1 (127,129,4) PLAYER 1 256".to_string(),
        "9 1 (127,129,4) TRIGGER 100 1".to_string(),
        // Type 0 with the player as goal: the control (PED_ON gives 25).
        format!("40 1 ({},{},256) FUTUREPED 0 0", px(121), px(129)),
        // Type 7, from the player and from nothing.
        format!("41 1 ({},{},256) FUTUREPED 7 0", px(133), px(129)),
        format!("42 1 ({},{},256) FUTUREPED 7 0", px(127), px(123)),
        // [102]'s and [203]'s guard (23), [103]'s 770 (46), [102]'s 168 (9).
        format!("43 1 ({},{},256) FUTUREPED 23 0", px(119), px(121)),
        format!("44 1 ({},{},256) FUTUREPED 46 0", px(135), px(136)),
        format!("45 1 ({},{},256) FUTUREPED 9 0", px(119), px(136)),
    ];
    let decls: Vec<&str> = decls.iter().map(String::as_str).collect();
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe PED_ON Types",
        &decls,
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PED_ON 40 0 0 147 2",
            "102 PED_ON 41 0 0 145 2",
            "103 PED_ON 42 0 0 146 0",
            "104 PED_ON 43 0 0 144 2",
            "105 PED_ON 44 0 0 150 2",
            "106 PED_ON 45 0 0 151 0",
            "107 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// What `PED_BACK` does (docs/M6B_PROBES.md, PED_BACK): `getin`'s layout,
/// so `mission_incar.probe`'s boarding times hold, with a taxi for its
/// Bulldog and a pedestrian two blocks east of it. Once the player is in it the script orders
/// him into it. The score keeps the bits: 10 for `p2`, 100 for `p3`, 1000
/// once `IS_PED_IN_CAR` sees him in, and 10000 if it still does two seconds
/// after the player got out.
fn build_ped_back() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe PED_BACK")?;
    let ped = format!("20 1 ({},{},256) FUTUREPED 0 0", px(130), px(128));
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe PED_BACK",
        &[
            // A taxi, as in job 2: a car with no back door is the
            // original's error 224.254 ("Attempting to send a ped to car
            // with no back door").
            "1 1 (128,128,4) PARKED 22 0",
            "5 1 (127,128,4) PLAYER 1 256",
            "9 1 (127,128,4) TRIGGER 100 1",
            &ped,
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PED_ON 20 0 -1 147 0",
            "102 IS_PED_IN_CAR 5 103 102 -1 0",
            "103 PED_BACK 1 104 105 20 0",
            "104 ARROW_OFF 0 106 0 0 10",
            "105 ARROW_OFF 0 106 0 0 100",
            "106 IS_PED_IN_CAR 20 107 106 -1 1000",
            // He waits while the player stays in, then two seconds more.
            "107 IS_PED_IN_CAR 5 107 108 -1 0",
            "108 SURVIVE 0 0 0 47 0",
            "109 IS_PED_IN_CAR 20 110 110 -1 10000",
            "110 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// Where the player is when `build_explode_car`'s script blows the car up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Boarded {
    Inside,
    Never,
    GotOut,
}

/// What `EXPLODE_CAR` does to the player sitting in the car it names
/// (docs/M6B_PROBES.md, EXPLODE_CAR). The `getin` layout, so
/// `mission_incar.probe`'s boarding times hold: the Bulldog east of the
/// player is a `FUTURECAR` made by `PARKED_ON`. Two seconds after he is in,
/// the script blows it up. The score keeps bits: 10 once `EXPLODE_CAR` has
/// run, then three seconds later 100 if he is still in a car or 1,000 if he
/// is not. `explode_car_parked` is the control: he stands three blocks west
/// and the script waits two seconds instead. In `explode_car_left` the
/// script waits for him to get out again, then two seconds more.
fn build_explode_car(mode: Boarded) -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe EXPLODE_CAR")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe EXPLODE_CAR",
        &[
            "1 (128,128,4) FUTURECAR 31 0",
            if mode == Boarded::Never {
                "5 1 (125,128,4) PLAYER 1 256"
            } else {
                "5 1 (127,128,4) PLAYER 1 256"
            },
            if mode == Boarded::Never {
                "9 1 (125,128,4) TRIGGER 100 1"
            } else {
                "9 1 (127,128,4) TRIGGER 100 1"
            },
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 1 0 0 0 0",
            match mode {
                Boarded::Never => "102 SURVIVE 0 0 0 47 0",
                _ => "102 IS_PED_IN_CAR 5 103 102 -1 0",
            },
            match mode {
                Boarded::GotOut => "103 IS_PED_IN_CAR 5 103 110 -1 0",
                _ => "103 SURVIVE 0 0 0 47 0",
            },
            "104 EXPLODE_CAR 1 0 0 0 10",
            "105 SURVIVE 0 0 0 70 0",
            "106 IS_PED_IN_CAR 5 107 108 -1 0",
            "107 ARROW_OFF 0 109 0 0 100",
            "108 ARROW_OFF 0 109 0 0 1000",
            "109 DONOWT 0 0 0 0 0",
            "110 SURVIVE 0 104 0 47 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// Which car `EXPL_LAST` blows up (docs/M6B_PROBES.md, EXPL_LAST). Only
/// London's scripts use it, always `0 0 0 0 0`. `build_explode_car`'s
/// layout and timings, but both Bulldogs are `PARKED` declarations, as
/// script-made cars came out unharmed (EXPLODE_CAR): A east of the player
/// (the one he boards), B south-east as a control. The script makes no car.
/// `expl_last`: two seconds after he is in A, `EXPL_LAST`. `expl_last_left`:
/// two seconds after he is out of it again. `expl_last_parked`: he stands
/// three blocks west, never boards, and it runs two seconds in. The score
/// keeps bits: 10 if `EXPL_LAST` pays its `p5`; three seconds later 100 if
/// he is in a car, 1,000 if not; then 10,000 if A is dead and 100,000 if B
/// is.
fn build_expl_last(mode: Boarded) -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe EXPL_LAST")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe EXPL_LAST",
        &[
            "1 1 (128,128,4) PARKED 31 0",
            "2 1 (129,132,4) PARKED 31 0",
            if mode == Boarded::Never {
                "5 1 (125,128,4) PLAYER 1 256"
            } else {
                "5 1 (127,128,4) PLAYER 1 256"
            },
            if mode == Boarded::Never {
                "9 1 (125,128,4) TRIGGER 100 1"
            } else {
                "9 1 (127,128,4) TRIGGER 100 1"
            },
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            match mode {
                Boarded::Never => "102 SURVIVE 0 0 0 47 0",
                _ => "102 IS_PED_IN_CAR 5 103 102 -1 0",
            },
            match mode {
                Boarded::GotOut => "103 IS_PED_IN_CAR 5 103 120 -1 0",
                _ => "103 SURVIVE 0 0 0 47 0",
            },
            "104 EXPL_LAST 0 0 0 0 10",
            "105 SURVIVE 0 0 0 70 0",
            "106 IS_PED_IN_CAR 5 107 108 -1 0",
            "107 ARROW_OFF 0 110 0 0 100",
            "108 ARROW_OFF 0 110 0 0 1000",
            "110 IS_GOAL_DEAD 1 111 111 0 10000",
            "111 IS_GOAL_DEAD 2 112 112 0 100000",
            "112 DONOWT 0 0 0 0 0",
            "120 SURVIVE 0 104 0 47 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// What `REMAP_CAR car p2 p3 paint p5` does (docs/M6B_PROBES.md,
/// REMAP_CAR). Only London's scripts use it, with paints 1 to 6. The
/// `getin` layout, so `mission_incar.probe`'s get-in time holds. The car
/// east of the player is a `FUTURECAR` made by `PARKED_ON`: model 18, whose
/// style remaps are 15, 33, 16, ... (the Bulldog has none), and
/// `REMAP_CAR 1 103 104 3 10` repaints it at once. A second one two blocks
/// further east is left as made, for the frames to compare. The score keeps
/// bits: 10 if it pays its `p5`, 100 for `p2`, 1,000 for `p3`. Once he is
/// in, `CHECK_CAR`'s colour test (the paint `SPRAY` shops give) reads the
/// paint: 10,000 for 3, 20,000 for 2, 40,000 for 4, 160,000 for 0 (the base
/// colour), 80,000 for none of those.
fn build_remap_car() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe REMAP_CAR")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe REMAP_CAR",
        &[
            "1 (128,128,4) FUTURECAR 18 0",
            "2 (130,128,4) FUTURECAR 18 0",
            "5 1 (127,128,4) PLAYER 1 256",
            "9 1 (127,128,4) TRIGGER 100 1",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 1 0 0 0 0",
            "111 PARKED_ON 2 0 0 0 0",
            "102 REMAP_CAR 1 103 104 3 10",
            "103 ARROW_OFF 0 105 0 0 100",
            "104 ARROW_OFF 0 105 0 0 1000",
            "105 IS_PED_IN_CAR 5 106 105 -1 0",
            "106 SURVIVE 0 0 0 23 0",
            "107 CHECK_CAR 1 120 108 3 10000",
            "108 CHECK_CAR 1 120 109 2 20000",
            "109 CHECK_CAR 1 120 110 4 40000",
            "110 CHECK_CAR 1 120 112 0 160000",
            "112 ARROW_OFF 0 120 0 0 80000",
            "120 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// What London's `RED_ARROWCAR car 0 0 0 0` does (docs/M6B_PROBES.md,
/// RED_ARROWCAR). `MISSUK.INI` uses it once, `5805`, right after
/// `CAR_ON 1043`. The `getin` layout with two model-18 `FUTURECAR`s made by
/// `PARKED_ON`: car 1 east of the player, car 2 two blocks further. Every
/// 5 s: `RED_ARROWCAR 1`; `ARROWCAR 2` (the plain arrow, to see whether both
/// show); `RED_ARROW_OFF` (does it clear the car's red arrow?);
/// `RED_ARROWCAR 2`; `ARROW_OFF`. The probe's frames, a few a second, show
/// which arrows are up.
fn build_red_arrowcar() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe RED_ARROWCAR")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe RED_ARROWCAR",
        &[
            "1 (128,128,4) FUTURECAR 18 0",
            "2 (130,128,4) FUTURECAR 18 0",
            "5 1 (127,128,4) PLAYER 1 256",
            "9 1 (127,128,4) TRIGGER 100 1",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 1 0 0 0 0",
            "102 PARKED_ON 2 0 0 0 0",
            "103 SURVIVE 0 0 0 20 0",
            "104 RED_ARROWCAR 1 0 0 0 0",
            "105 SURVIVE 0 0 0 117 0",
            "106 ARROWCAR 2 0 0 0 0",
            "107 SURVIVE 0 0 0 117 0",
            "108 RED_ARROW_OFF 0 0 0 0 0",
            "109 SURVIVE 0 0 0 117 0",
            "110 RED_ARROWCAR 2 0 0 0 0",
            "111 SURVIVE 0 0 0 117 0",
            "112 ARROW_OFF 0 0 0 0 0",
            "113 SURVIVE 0 0 0 117 0",
            "114 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// Which of the map's startup objects `PARKED_ON` clears from the car's
/// place (docs/MISSION_VM.md, Cars). Six cars, each on its own block in a
/// grid of three columns (two blocks apart) and two rows (the player's block
/// between them), every one turned north (512), so its
/// length runs up and down the screen. Beside each stands one object, `off`
/// pixels east of the block's centre: a cone, a barrel, a bin, a crate
/// stack, a barricade, and the phone box as a control, which nothing
/// should move. The player stands between the rows. The script waits some
/// 26 s (long enough for the shots of the level standing), then runs the
/// six `PARKED_ON`s. A shot after shows which objects are gone, and another once the cars are
/// taken away (`KILL_CAR`, 6.5 s later) shows what stood under them.
fn build_object_clear(off: i16) -> Result<GeneratedOverlay> {
    // Kinds, in reading order: cone, barrel, bin, crate stack, barricade, phone.
    const KINDS: [u8; 6] = [4, 69, 3, 0x59, 6, 40];
    let mut b = fill_arena(|_, _| Cell::Pavement);
    let mut decls = Vec::new();
    let mut cmds = vec![
        "0 DONOWT 0 0 0 0 0".to_string(),
        "100 DISABLE 9 0 0 0 0".to_string(),
        "101 SURVIVE 0 0 0 600 0".to_string(),
    ];
    for (i, kind) in (0i16..).zip(KINDS) {
        let (col, row) = (i % 3, i / 3);
        let (bx, by) = (124 + col * 2, 125 + row * 2);
        b.object(StartupObject {
            x: bx * 64 + 32 + off,
            y: by * 64 + 32,
            z: 255,
            kind,
            remap: 0,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        // Labels 5 and 9 are the player's and the trigger's.
        decls.push(format!("{} ({bx},{by},4) FUTURECAR 18 512", 21 + i));
        cmds.push(format!("{} PARKED_ON {} 0 0 0 0", 102 + i, 21 + i));
    }
    // The cars hide what is under them: a while later they go, and the
    // objects that were not cleared show.
    cmds.push("108 SURVIVE 0 0 0 150 0".to_string());
    for i in 0..6 {
        cmds.push(format!("{} KILL_CAR {} 0 0 0 0", 109 + i, 21 + i));
    }
    cmds.push("115 DONOWT 0 0 0 0 0".to_string());
    // PLAYER 50 names no car: PLAYER 1 would have put him in the first.
    decls.push("5 1 (126,126,4) PLAYER 50 256".to_string());
    decls.push("9 1 (126,126,4) TRIGGER 100 1".to_string());
    let title = format!("Probe object clearing {off}");
    let (cmp_bytes, cmp) = finish_cmp(&mut b, &title)?;
    let decls: Vec<&str> = decls.iter().map(String::as_str).collect();
    let cmds: Vec<&str> = cmds.iter().map(String::as_str).collect();
    let ini_bytes = build_mission_ini_with_cmds(&title, &decls, &cmds)?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// What London 1961's `MOBILE_BRIEF 0 -1 -1 0 0 1440` does with a sixth
/// number (`missuke.ini` line 2604; docs/M6B_PROBES.md, MOBILE_BRIEF's sixth
/// number). Text keys, from London's `ENGUK.FXT`: 1002 "You've heard of the
/// Crisp Twins", 1596 "Romeo told us everything", 1910 "These bootleg
/// Trojan demos". The control is the usual five numbers with key 1002. Five
/// seconds later `MOBILE_BRIEF 0 0 0 0 1596 1910` shows which text it takes
/// (p5's, the sixth's, or none), and two `ARROW_OFF`s pay 100 and 1,000 so
/// the score says which of the following lines ran.
fn build_mobile_brief6() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe MOBILE_BRIEF 6")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe MOBILE_BRIEF 6",
        &[
            "5 1 (127,128,4) PLAYER 1 256",
            "9 1 (127,128,4) TRIGGER 100 1",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 MOBILE_BRIEF 0 0 0 0 1002",
            "102 SURVIVE 0 0 0 117 0",
            "103 MOBILE_BRIEF 0 0 0 0 1596 1910",
            "104 SURVIVE 0 0 0 20 0",
            "105 ARROW_OFF 0 0 0 0 100",
            "106 SURVIVE 0 0 0 117 0",
            "107 ARROW_OFF 0 0 0 0 1000",
            "108 SURVIVE 0 0 0 117 0",
            "109 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// `REMAP_CAR`'s edge cases (docs/M6B_PROBES.md, REMAP_CAR), for London's
/// `gta8_uk.exe` through `uk_overlay.py`. Model-18 cars made by `PARKED_ON`:
/// car 1 east of the player (he boards it), and a column at x 125 of car 2
/// (north), the control (middle) and car 3 (south). Car 6 is declared but
/// never made. Two seconds apart: car 1 gets paint 3, then paint 0; car 6
/// gets paint 0; car 2 paint 13; car 3 paint -1. Then he gets into car 1 and
/// `CHECK_CAR` reads its paint. The score keeps bits: 1 and 2 if the two
/// repaints of car 1 pay; for car 6, 10 if it pays, 100 for `p2`, 200 for
/// `p3`; 1,000 if paint 13 pays, 2,000 if -1 does; 10,000 if car 1 reads
/// paint 0, 20,000 for 3, 40,000 for neither. A `p3` taken by the others
/// pays 100,000 (car 1's 3), 200,000 (its 0), 400,000 (13), 800,000 (-1).
fn build_remap_car_edges() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe REMAP_CAR edges")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe REMAP_CAR edges",
        &[
            "1 (128,128,4) FUTURECAR 18 0",
            "2 (125,127,4) FUTURECAR 18 0",
            "3 (125,129,4) FUTURECAR 18 0",
            "4 (125,128,4) FUTURECAR 18 0",
            "6 (126,131,4) FUTURECAR 18 0",
            "5 1 (127,128,4) PLAYER 1 256",
            "9 1 (127,128,4) TRIGGER 100 1",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 1 0 0 0 0",
            "102 PARKED_ON 2 0 0 0 0",
            "103 PARKED_ON 3 0 0 0 0",
            "104 PARKED_ON 4 0 0 0 0",
            "105 SURVIVE 0 0 0 47 0",
            "106 REMAP_CAR 1 107 150 3 1",
            "107 SURVIVE 0 0 0 47 0",
            "108 REMAP_CAR 1 109 151 0 2",
            "109 SURVIVE 0 0 0 47 0",
            "110 REMAP_CAR 6 111 152 0 10",
            "111 ARROW_OFF 0 112 0 0 100",
            "112 REMAP_CAR 2 113 153 13 1000",
            "113 SURVIVE 0 0 0 47 0",
            "114 REMAP_CAR 3 115 154 -1 2000",
            "115 SURVIVE 0 0 0 47 0",
            "116 IS_PED_IN_CAR 5 117 116 -1 0",
            "117 SURVIVE 0 0 0 23 0",
            "118 CHECK_CAR 1 130 119 0 10000",
            "119 CHECK_CAR 1 130 120 3 20000",
            "120 ARROW_OFF 0 130 0 0 40000",
            "130 DONOWT 0 0 0 0 0",
            "150 ARROW_OFF 0 107 0 0 100000",
            "151 ARROW_OFF 0 109 0 0 200000",
            "152 ARROW_OFF 0 112 0 0 200",
            "153 ARROW_OFF 0 113 0 0 400000",
            "154 ARROW_OFF 0 115 0 0 800000",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// What a flamethrower (`PED_WEAPON` 4) does in a gunman's hands
/// (docs/M6B_PROBES.md, PED_WEAPON). An open road. Far off to the south-west,
/// out of sight, five type-0 peds stand armed with nothing, 1, 2, 3 and 4,
/// so a RAM dump's diff finds where the record keeps the weapon. Then a
/// type-21 gunman (stands and fires) with the flamethrower stands three
/// blocks east of the player for ten seconds; he is taken away (score 10),
/// and a type-24 one (closes in) takes his place (score 100).
fn build_ped_weapon() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Road);
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe PED_WEAPON")?;
    let idle: Vec<String> = (0..5)
        .map(|i| {
            format!(
                "{} 1 ({},{},256) FUTUREPED 0 0",
                30 + i,
                px(110 + i),
                px(144)
            )
        })
        .collect();
    let gunman =
        |label: i32, bx: i32| format!("{label} 1 ({},{},256) FUTUREPED 0 768", px(bx), px(129));
    let (a, b2) = (gunman(20, 130), gunman(21, 130));
    let mut decls = vec![
        "2 1 (127,129,4) PLAYER 1 256",
        "9 1 (127,129,4) TRIGGER 100 1",
        &a,
        &b2,
    ];
    decls.extend(idle.iter().map(String::as_str));
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe PED_WEAPON",
        &decls,
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PED_ON 30 0 -1 147 0",
            "102 PED_ON 31 0 -1 147 0",
            "103 PED_ON 32 0 -1 147 0",
            "104 PED_ON 33 0 -1 147 0",
            "105 PED_ON 34 0 -1 147 0",
            "106 CHANGE_PED_TYPE 30 0 -1 0 0",
            "107 CHANGE_PED_TYPE 31 0 -1 0 0",
            "108 CHANGE_PED_TYPE 32 0 -1 0 0",
            "109 CHANGE_PED_TYPE 33 0 -1 0 0",
            "110 CHANGE_PED_TYPE 34 0 -1 0 0",
            "111 PED_WEAPON 31 0 0 1 0",
            "112 PED_WEAPON 32 0 0 2 0",
            "113 PED_WEAPON 33 0 0 3 0",
            "114 PED_WEAPON 34 0 0 4 0",
            "115 SURVIVE 0 0 0 25 0",
            "116 PED_ON 20 0 -1 147 0",
            "117 CHANGE_PED_TYPE 20 0 -1 21 2",
            "118 PED_WEAPON 20 0 0 4 0",
            "119 SURVIVE 0 0 0 250 0",
            "120 KILL_PED 20 0 0 0 10",
            "121 SURVIVE 0 0 0 25 0",
            "122 PED_ON 21 0 -1 147 0",
            "123 CHANGE_PED_TYPE 21 0 -1 24 2",
            "124 PED_WEAPON 21 0 0 4 100",
            "125 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// How a gunman fires in GTA8.EXE (docs/M6B_PROBES.md, gang roles). An
/// open road, the player at (127,129). One gunman of script type `ty`
/// stands `tenths` tenths of a block east of him (`north`: north), with the
/// gunmen's default pistol and the player as his goal, made 70 frames (3 s)
/// after the level starts, once the view has zoomed in from the whole
/// arena. The player faces him. At 2.5 blocks east he is well inside the
/// view (about three blocks either side at rest, 1.85 up and down). The
/// probe boots with `suckmyrocket` (armour 3), which does not stop a
/// gunman's bullet: a run ends at the player's first hit. Beyond a bullet's
/// reach (about 4.3 blocks) the player lives, and the bullets' ends show.
fn build_gang_fire(ty: i32, north: bool, tenths: i32) -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Road);
    let name = format!("Probe Gang Fire {ty}");
    let (cmp_bytes, cmp) = finish_cmp(&mut b, &name)?;
    let off = tenths * 64 / 10;
    let (gx, gy, face, player) = if north {
        (px(127), px(129) - off, 0, "2 1 (127,129,4) PLAYER 1 512")
    } else {
        (px(127) + off, px(129), 768, "2 1 (127,129,4) PLAYER 1 256")
    };
    let gunman = format!("20 1 ({gx},{gy},256) FUTUREPED 0 {face}");
    let change = format!("103 CHANGE_PED_TYPE 20 0 -1 {ty} 2");
    let ini_bytes = build_mission_ini_with_cmds(
        &name,
        &[player, "9 1 (127,129,4) TRIGGER 100 1", &gunman],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 SURVIVE 0 0 0 70 0",
            "102 PED_ON 20 0 -1 147 0",
            &change,
            "104 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// How a gunman's aim goes on past the fourth shot (docs/M6B_PROBES.md,
/// gang roles): he fires at the script's men, not at the player, who
/// watches from a block south of the line of fire. A gunman of type `ty`
/// stands at (128.75,128.5) and six men of type 0 in turn stand 2.5 blocks
/// west of him at (126.25,128.5), each made when the last is dead and given
/// to him as his goal; each death pays its own digit (10, 100, ..., 10^6).
/// The gunman is made `delay` frames after the level starts (70 when left
/// out of `gang_fire_peds_<type>[_<delay>]`), to move his shots against
/// the game's random numbers.
fn build_gang_fire_peds(ty: i32, delay: i32) -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Road);
    let name = format!("Probe Gang Fire Peds {ty}");
    let (cmp_bytes, cmp) = finish_cmp(&mut b, &name)?;
    let row = 128 * 64 + 32;
    let gunman = format!("20 1 ({},{row},256) FUTUREPED 0 768", 128 * 64 + 48);
    let men: Vec<String> = (30..36)
        .map(|l| format!("{l} 1 ({},{row},256) FUTUREPED 0 256", 126 * 64 + 16))
        .collect();
    let mut decls = vec![
        "2 1 (127,129,4) PLAYER 1 512".to_string(),
        "9 1 (127,129,4) TRIGGER 100 1".to_string(),
        gunman,
    ];
    decls.extend(men);
    let mut cmds = vec![
        "0 DONOWT 0 0 0 0 0".to_string(),
        "100 DISABLE 9 0 0 0 0".to_string(),
        format!("101 SURVIVE 0 0 0 {delay} 0"),
        "102 PED_ON 20 0 -1 147 0".to_string(),
    ];
    for (k, man) in (30..36).enumerate() {
        let at = 110 + 10 * k as i32;
        let pay = 10i32.pow(k as u32 + 1);
        cmds.push(format!("{at} PED_ON {man} 0 -1 148 0"));
        cmds.push(format!("{} CHANGE_PED_TYPE 20 0 -1 {ty} {man}", at + 1));
        cmds.push(format!(
            "{} IS_GOAL_DEAD {man} {} {} 0 {pay}",
            at + 2,
            at + 3,
            at + 2
        ));
        cmds.push(format!("{} SURVIVE 0 0 0 12 0", at + 3));
    }
    cmds.push("170 DONOWT 0 0 0 0 0".to_string());
    let decls: Vec<&str> = decls.iter().map(String::as_str).collect();
    let cmds: Vec<&str> = cmds.iter().map(String::as_str).collect();
    let ini_bytes = build_mission_ini_with_cmds(&name, &decls, &cmds)?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// `gang_fire_<type>[_<e|n><tenths of a block>]`: where left out, 2.5
/// blocks east (`e25`).
fn gang_fire_preset(preset: &str) -> Option<Result<GeneratedOverlay>> {
    let rest = preset.strip_prefix("gang_fire_")?;
    let (ty, at) = rest.split_once('_').unwrap_or((rest, "e25"));
    let ty = ty.parse().ok()?;
    let north = match at.as_bytes().first()? {
        b'e' => false,
        b'n' => true,
        _ => return None,
    };
    let tenths = at[1..].parse().ok()?;
    Some(build_gang_fire(ty, north, tenths))
}

/// Whether a gunman fires from off the view (docs/M6B_PROBES.md, gang
/// roles). An open road, the player at (127,129) facing north. A type-23
/// gunman (stands, no miss) stands two and a half blocks north of him: off
/// the view, which reaches about 1.85 blocks up and down at rest, yet
/// nearer than the 2.5 blocks east from which `gang_fire_<type>`'s
/// gunmen fire. The probe stands, then walks north into view.
fn build_gang_fire_offscreen() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Road);
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Gang Fire Offscreen")?;
    let gunman = format!("20 1 ({},{},256) FUTUREPED 0 0", px(127), px(129) - 160);
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Gang Fire Offscreen",
        &[
            "2 1 (127,129,4) PLAYER 1 512",
            "9 1 (127,129,4) TRIGGER 100 1",
            &gunman,
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 SURVIVE 0 0 0 70 0",
            "102 PED_ON 20 0 -1 147 0",
            "103 CHANGE_PED_TYPE 20 0 -1 23 2",
            "104 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// What `CHANGE_BLOCK` and `CHANGE_TYPE` write into GTA8's map
/// (docs/M6B_PROBES.md, CHANGE_BLOCK). The `explode_car` layout, without
/// the car. Three cells by the player's start, (130..=132, 132) on layer 1
/// (the file's z 4), each get a block record of their own, marked by an
/// extra byte (`type_map_ext`) of 0x58 and odd face tiles, so a RAM dump
/// finds them. Three seconds apart, the script runs `CHANGE_BLOCK 48` on
/// the first, `CHANGE_BLOCK 131120` (0x20030) on the second and
/// `CHANGE_TYPE` face 2 := 9 on the third; score bits 10, 100 and 1,000 say
/// which have run.
fn build_change_block() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (124..=130).contains(&x) && (124..=132).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    for (x, faces) in [
        (130, [11, 13, 17, 19, 1]),
        (131, [21, 23, 27, 29, 7]),
        (132, [31, 33, 37, 39, 7]),
    ] {
        let marked = Block {
            type_map: 0,
            type_map_ext: 0x58,
            faces,
        };
        b.set(x, 132, 1, marked);
    }
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe CHANGE_BLOCK")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe CHANGE_BLOCK",
        &[
            "5 1 (127,128,4) PLAYER 1 256",
            "9 1 (127,128,4) TRIGGER 100 1",
            "20 (130,132,4) BLOCK_INFO 48 0",
            "21 (131,132,4) BLOCK_INFO 131120 0",
            "22 (132,132,4) BLOCK_INFO 2 9",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 SURVIVE 0 0 0 94 0",
            "102 CHANGE_BLOCK 20 0 0 0 10",
            "103 SURVIVE 0 0 0 70 0",
            "104 CHANGE_BLOCK 21 0 0 0 100",
            "105 SURVIVE 0 0 0 70 0",
            "106 CHANGE_TYPE 22 0 0 0 1000",
            "107 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// Which way a turn runs, for each way a level places an object. Every row
/// is the same art, the phone box (object 40), five to a row a block apart,
/// turned 0, 128, 256, 512 and 768 from west to east. From north to south:
/// the map's own startup objects, `TELEPHONE`s, `OBJECT`s, `DROP_ON`'s
/// drop-offs and `MAKEOBJ`'s objects. The player stands between the second
/// and third rows, and the trigger on his block runs the two commands. A
/// screenshot of the level at rest shows what GTA8.EXE does; nobody touches
/// a key once it is up.
fn build_telephone_turn() -> Result<GeneratedOverlay> {
    const PHONE: u8 = 40;
    const TURNS: [i16; 5] = [0, 128, 256, 512, 768];
    let mut b = fill_arena(|_, _| Cell::Pavement);
    let mut decls = Vec::new();
    let mut cmds = vec![
        "0 DONOWT 0 0 0 0 0".to_string(),
        "100 DISABLE 9 0 0 0 0".to_string(),
    ];
    for (i, turn) in (0i16..).zip(TURNS) {
        let block = 124 + i;
        let x = block * 64 + 32;
        b.object(StartupObject {
            x,
            y: 8184,
            z: 255,
            kind: PHONE,
            remap: 0,
            rotation: turn,
            pitch: 0,
            roll: 0,
        });
        decls.push(format!("{} 1 ({block},128,4) TELEPHONE 0 {turn}", 20 + i));
        decls.push(format!("{} 1 ({x},8320,256) OBJECT {PHONE} {turn}", 30 + i));
        // A drop-off stands half a block south-east of its FUTURE.
        decls.push(format!(
            "{} 1 ({},{},256) FUTURE {PHONE} {turn}",
            40 + i,
            x - 32,
            8360 - 32
        ));
        // MAKEOBJ turns its object by p4, not by the FUTURE's turn.
        decls.push(format!("{} 1 ({x},8400,256) FUTURE {PHONE} 0", 50 + i));
        cmds.push(format!("{} DROP_ON {} 0 0 0 0", 101 + i, 40 + i));
    }
    for (i, turn) in (0i16..).zip(TURNS) {
        cmds.push(format!("{} MAKEOBJ {} 0 0 {turn} 0", 106 + i, 50 + i));
    }
    cmds.push("111 DONOWT 0 0 0 0 0".to_string());
    decls.push("5 1 (126,129,4) PLAYER 1 512".to_string());
    decls.push("9 1 (126,129,4) TRIGGER 100 1".to_string());
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe TELEPHONE turn")?;
    let decls: Vec<&str> = decls.iter().map(String::as_str).collect();
    let cmds: Vec<&str> = cmds.iter().map(String::as_str).collect();
    let ini_bytes = build_mission_ini_with_cmds("Probe TELEPHONE turn", &decls, &cmds)?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// The AI type, mode and score a `CHANGE_PED_TYPE` type gives
/// (docs/M6B_PROBES.md, CHANGE_PED_TYPE numbering and score). Three
/// pedestrians are made at the start, three blocks east of the player, 6
/// pixels apart; `delay` frames later all three take type `ty` (`None`
/// leaves them as `PED_ON` made them), aimed as the stock scripts aim that
/// type. The probe then reads RAM and puts one rocket into the group, which
/// stands in a line on the player's row: three kills of one type in one
/// streak, which pays 1,800 for a passer-by,
/// 2,100 for a doubling type and more for a flat award.
fn build_ped_score(ty: Option<i32>, delay: i32) -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Pavement);
    let name = match ty {
        Some(t) => format!("Probe Ped Score {t}"),
        None => "Probe Ped Score".to_string(),
    };
    let (cmp_bytes, cmp) = finish_cmp(&mut b, &name)?;
    let (x, y) = (px(130), px(129));
    let decls = [
        "2 1 (127,129,4) PLAYER 1 256".to_string(),
        "9 1 (127,129,4) TRIGGER 100 1".to_string(),
        // What types 2, 12 and 13 are sent at, and what 5, 11 and 41-46
        // are: seven and nine blocks beyond the group on its row, so that those
        // who walk to them stay in the rocket's way (off the row, the
        // first runs saw them walk out of it).
        "20 1 (137,129,4) PARKED 31 0".to_string(),
        format!("30 1 ({},{},256) FUTUREPED 0 768", px(139), px(129)),
        // On the player's row, which the rocket flies along: peds even
        // 0.1 block off it let it through. 12 px apart, the blast missed
        // the third.
        format!("31 1 ({},{},256) FUTUREPED 0 768", x - 6, y),
        format!("32 1 ({},{},256) FUTUREPED 0 768", x, y),
        format!("33 1 ({},{},256) FUTUREPED 0 768", x + 6, y),
    ];
    // 12, 41 and 42 stand. With their goal on the row the third slid onto
    // the first and died before the rocket left (500 for a 12, nothing for
    // the others), so theirs stand off it, north-east and south-east, as in
    // the first runs.
    let off_row = matches!(ty, Some(12 | 41 | 42));
    let mut decls = decls.to_vec();
    if off_row {
        decls.push("21 1 (134,131,4) PARKED 31 0".to_string());
        decls.push(format!(
            "34 1 ({},{},256) FUTUREPED 0 768",
            px(134),
            px(127)
        ));
    }
    let decls: Vec<&str> = decls.iter().map(String::as_str).collect();
    let mut cmds = vec![
        "0 DONOWT 0 0 0 0 0".to_string(),
        "100 DISABLE 9 0 0 0 0".to_string(),
        "101 PED_ON 31 0 0 147 0".to_string(),
        "102 PED_ON 32 0 0 147 0".to_string(),
        "103 PED_ON 33 0 0 147 0".to_string(),
        if off_row {
            "104 PED_ON 34 0 0 0 0".to_string()
        } else {
            "104 PED_ON 30 0 0 0 0".to_string()
        },
        format!("105 SURVIVE 0 0 0 {delay} 0"),
    ];
    if let Some(t) = ty {
        let target = match t {
            1 | 7 | 8 | 21..=26 => 2,
            12 => 21,
            41 | 42 => 34,
            2 | 13 => 20,
            5 | 11 | 43..=46 => 30,
            _ => 0,
        };
        for (k, who) in [31, 32, 33].into_iter().enumerate() {
            cmds.push(format!(
                "{} CHANGE_PED_TYPE {who} 0 -1 {t} {target}",
                106 + k
            ));
        }
    }
    cmds.push("110 DONOWT 0 0 0 0 0".to_string());
    let cmds: Vec<&str> = cmds.iter().map(String::as_str).collect();
    let ini_bytes = build_mission_ini_with_cmds(&name, &decls, &cmds)?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// `ped_score_<type>[_<delay>]` or `ped_score_none[_<delay>]`: the delay
/// is in frames from the start trigger to the change. Left out, it is 100,
/// about 4.3 s at the calibrated 23.5 frames a second: with
/// `ped_score.probe`'s boot, a quarter of a second before its RAM read and
/// half a second before the rocket. The three changes land a frame apart.
fn ped_score_preset(preset: &str) -> Option<Result<GeneratedOverlay>> {
    let rest = preset.strip_prefix("ped_score_")?;
    let (ty, delay) = rest.split_once('_').unwrap_or((rest, "100"));
    let delay = delay.parse().ok()?;
    let ty = if ty == "none" {
        None
    } else {
        Some(ty.parse().ok()?)
    };
    Some(build_ped_score(ty, delay))
}

fn build_combat_punch() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if (118..=122).contains(&x) && (126..=130).contains(&y) && (x, y) != (120, 128) {
            Cell::Building
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Punch")?;

    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Punch",
        &[
            "2 1 (120,128,4) PLAYER 1 256",
            "9 (120,128,4) TRIGGER 100 1",
            "20 1 (7732,8224,256) FUTUREPED 0 768",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PED_ON 20 0 -1 136 0",
            "102 CHANGE_PED_TYPE 20 0 -1 4 0",
            "103 SET_PED_SPEED 20 0 0 0 0",
            "104 DONOWT 0 0 0 0 0",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_tanker() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if x == 138 && (122..=134).contains(&y) {
            Cell::Building
        } else if (120..=137).contains(&x) && (122..=134).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Tanker")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Tanker",
        &[
            "2 1 (127,128,4) PLAYER 0 256",
            "9 (127,128,4) TRIGGER 100 0",
            "20 (129,128,4) FUTURECAR 44 256",
            "21 (129,125,4) FUTURECAR 44 256",
            "22 (129,131,4) FUTURECAR 31 256",
            "23 (124,128,4) FUTURECAR 44 256",
            "24 (127,126,4) POWERUP 1 50",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 20 0 -1 0 0",
            "102 PARKED_ON 21 0 -1 0 0",
            "103 PARKED_ON 22 0 -1 0 0",
            "104 PARKED_ON 23 0 -1 0 0",
            "105 SETBOMB 20 0 0 4 0",
            "106 SETBOMB 22 0 0 4 0",
            "107 KICKSTART 200 0 -1 0 0",
            "108 DONOWT 0 0 0 0 0",
            "200 STEAL 21 0 -1 0 0",
            "201 SETBOMB 21 0 0 4 0",
            "202 DONOWT 0 0 0 0 0",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_tanker_drive() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if x == 135 && (122..=134).contains(&y) {
            Cell::Building
        } else if (120..=134).contains(&x) && (122..=134).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    // Plain unbombed StartupObject Tanker A at (129.5, 125.5) facing EAST.
    b.object(StartupObject {
        x: 129 * 64 + 32,
        y: 125 * 64 + 32,
        z: 255,
        kind: 44,
        remap: 129,
        rotation: 256,
        pitch: 0,
        roll: 0,
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Tanker Drive")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Tanker Drive",
        &[
            "2 1 (130,130,4) PLAYER 1 512",
            "9 (130,130,4) TRIGGER 100 0",
            "21 (129,129,4) FUTURECAR 44 256",
            "22 (129,132,4) FUTURECAR 31 256",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 21 0 0 0 0",
            "102 PARKED_ON 22 0 0 0 0",
            "103 KICKSTART 200 0 -1 0 0",
            "104 KICKSTART 210 0 -1 0 0",
            "105 DONOWT 0 0 0 0 0",
            "200 STEAL 21 0 0 0 5000",
            "201 SETBOMB 21 0 0 4 0",
            "202 DONOWT 0 0 0 0 0",
            "210 STEAL 22 0 0 0 5000",
            "211 SETBOMB 22 0 0 4 0",
            "212 DONOWT 0 0 0 0 0",
        ],
    )?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

fn build_combat_tanker_npc() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if x == 135 && (122..=134).contains(&y) {
            Cell::Building
        } else if (120..=134).contains(&x) && (122..=134).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    // A normal traffic Tanker; unlike a FUTURECAR, it becomes the player's
    // ordinary driven vehicle and can be left parked after exiting.
    b.object(StartupObject {
        x: 129 * 64 + 32,
        y: 128 * 64 + 32,
        z: 255,
        kind: 44,
        remap: 129,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Tanker NPC")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Tanker NPC",
        &[
            "2 1 (126,128,4) PLAYER 1 256",
            "9 (126,128,4) TRIGGER 100 0",
            "20 1 (8608,8224,256) FUTUREPED 0 512",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PED_ON 20 0 0 147 0",
            "102 CHANGE_PED_TYPE 20 0 -1 21 2",
            "103 PED_WEAPON 20 0 0 3 0",
            "104 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// One arena for every type-4 tanker-bomb check, for the owner to eyeball.
///
/// West column (x=121), parked and unmanned, 4 blocks apart so their blasts
/// cannot reach each other: SETBOMB-4 Tanker (y=123), SETBOMB-4 Bulldog
/// (y=127), plain Tanker (y=131). Shoot them for the blast counts.
///
/// Driven pair (x=125, facing EAST, 15-block runway to the wall at x=140):
/// SETBOMB-4 Tanker B (y=128) and SETBOMB-4 Bulldog C (y=132). The player
/// starts on foot on the driver's (north) flank of Tanker B.
fn build_combat_tanker_bomb() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if x == 140 && (120..=136).contains(&y) {
            Cell::Building
        } else if (118..=139).contains(&x) && (120..=136).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    // Plain, unbombed StartupObject Tanker (control), parked unmanned.
    b.object(StartupObject {
        x: 121 * 64 + 32,
        y: 131 * 64 + 32,
        z: 255,
        kind: 44,
        remap: 129,
        rotation: 256,
        pitch: 0,
        roll: 0,
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Tanker Bomb")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Tanker Bomb",
        &[
            "2 1 (125,127,4) PLAYER 1 512",
            "9 (125,127,4) TRIGGER 100 0",
            "20 (121,123,4) FUTURECAR 44 256",
            "21 (121,127,4) FUTURECAR 31 256",
            "22 (125,128,4) FUTURECAR 44 256",
            "23 (125,132,4) FUTURECAR 31 256",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PARKED_ON 20 0 -1 0 0",
            "102 PARKED_ON 21 0 -1 0 0",
            "103 PARKED_ON 22 0 0 0 0",
            "104 PARKED_ON 23 0 0 0 0",
            "105 SETBOMB 20 0 0 4 0",
            "106 SETBOMB 21 0 0 4 0",
            "107 KICKSTART 200 0 -1 0 0",
            "108 KICKSTART 210 0 -1 0 0",
            "109 DONOWT 0 0 0 0 0",
            "200 STEAL 22 0 0 0 5000",
            "201 SETBOMB 22 0 0 4 0",
            "202 DONOWT 0 0 0 0 0",
            "210 STEAL 23 0 0 0 5000",
            "211 SETBOMB 23 0 0 4 0",
            "212 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// An arena for the tank (model 37, placed from the map's object list, door
/// at its driver's north flank), for
/// the owner to eyeball: handling, the turret, the cannon, armour and what
/// it does to cars and people.
///
/// The player starts on foot beside the tank at (123,128), facing east down
/// a 20-block road to a wall at x=146. Along its path (y=128): two Bulldogs
/// (one lengthways, one broadside), then a Bus. Cannon targets off the line
/// of travel: Bulldogs at (132,122) and (132,134), for aiming the turret
/// away from the hull. A second, unmanned tank at (123,133) is the armour
/// target (shoot it with the cheat's rockets and machine gun). Three
/// motionless peds stand in the tank's way.
fn build_combat_tank() -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|x, y| {
        if x == 146 && (116..=140).contains(&y) {
            Cell::Building
        } else if (118..=145).contains(&x) && (116..=140).contains(&y) {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    // Both tanks come from the map's object list, as the original places them.
    for (x, y) in [(123, 128), (123, 133)] {
        b.object(StartupObject {
            x: x * 64 + 32,
            y: y * 64 + 32,
            z: 255,
            kind: 37,
            remap: 129,
            rotation: 256,
            pitch: 0,
            roll: 0,
        });
    }
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Combat Tank")?;
    let ini_bytes = build_mission_ini_with_cmds(
        "Probe Combat Tank",
        &[
            "5 1 (128,128,4) PARKED 31 256",
            "6 1 (131,128,4) PARKED 31 0",
            "7 1 (136,128,4) PARKED 9 256",
            "8 1 (132,122,4) PARKED 31 256",
            "14 1 (132,134,4) PARKED 31 256",
            // After the cars: `PLAYER 1` names a start car that does not
            // exist here, and declared before the cars the one he gets
            // into will not drive (GTA8.EXE, M6b).
            "2 1 (123,127,4) PLAYER 1 512",
            "9 (123,127,4) TRIGGER 100 0",
            "20 1 (8032,8224,256) FUTUREPED 0 768",
            "21 1 (8288,8480,256) FUTUREPED 0 768",
            "22 1 (8416,8224,256) FUTUREPED 0 768",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 PED_ON 20 0 -1 136 0",
            "102 CHANGE_PED_TYPE 20 0 -1 4 0",
            "103 SET_PED_SPEED 20 0 0 0 0",
            "104 PED_ON 21 0 -1 136 0",
            "105 CHANGE_PED_TYPE 21 0 -1 4 0",
            "106 SET_PED_SPEED 21 0 0 0 0",
            "107 PED_ON 22 0 -1 136 0",
            "108 CHANGE_PED_TYPE 22 0 -1 4 0",
            "109 SET_PED_SPEED 22 0 0 0 0",
            "110 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// An empty arena for measuring the tank's handling from captures: one
/// object-list tank at `(bx, 128)` facing EAST on open road filling the
/// whole arena (inside its perimeter wall, x and y 105..150), nothing else
/// on it. The player starts on foot at its driver's (north) flank.
fn build_tank_handling(name: &str, bx: u8) -> Result<GeneratedOverlay> {
    let mut b = fill_arena(|_, _| Cell::Road);
    b.object(StartupObject {
        x: i16::from(bx) * 64 + 32,
        y: 128 * 64 + 32,
        z: 255,
        kind: 37,
        remap: 129,
        rotation: 256,
        pitch: 0,
        roll: 0,
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, name)?;
    let player = format!("2 1 ({bx},127,4) PLAYER 1 512");
    let trigger = format!("9 ({bx},127,4) TRIGGER 100 0");
    let ini_bytes = build_mission_ini_with_cmds(
        name,
        &[&player, &trigger],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 0 0 0 0",
            "101 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// The straight-line runway: the tank at the west end, 43 blocks to the wall.
fn build_tank_drive() -> Result<GeneratedOverlay> {
    build_tank_handling("Probe Tank Drive", 107)
}

/// The turning pad: the tank in the middle, 20 blocks clear all round.
fn build_tank_turn() -> Result<GeneratedOverlay> {
    build_tank_handling("Probe Tank Turn", 128)
}

fn build_camera_runway() -> Result<GeneratedOverlay> {
    let name = "Probe Camera Runway";
    let mut b = fill_arena_width(20, 235, |_, _| Cell::Road);
    let (cmp_bytes, cmp) = finish_cmp(&mut b, name)?;
    let ini_bytes = build_mission_ini(
        name,
        &["1 1 (34,128,4) PARKED 4 256", "2 1 (34,127,4) PLAYER 1 512"],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// Finds the car array and the heat in `GTA8.EXE`'s RAM (`docs/M6B_PROBES.md`,
/// police spawning, P0). The arena's road cross holds seven cop cars (model 4)
/// two blocks apart, so their records' addresses form a sequence, then a taxi
/// 22, a van 46 and the player's own Bulldog 31. The player boards the Bulldog from its north
/// flank and drives it east, so one record moves between dumps. A trigger under his feet then
/// climbs the wanted ladder every 120 frames: three `INC_HEADS`, then
/// `BANK_ROBBERY`, then `DROP_WANTED_LEVEL`. (`INC_HEADS` from three heads
/// wipes the heat, so the last rung is the robbery.)
fn build_police_find() -> Result<GeneratedOverlay> {
    let name = "Probe Police Find";
    let mut b = fill_arena(|x, y| {
        let landmark = (132..134).contains(&x) && (124..126).contains(&y);
        let on_road = (126..131).contains(&x) || (126..131).contains(&y);
        if landmark {
            Cell::Building
        } else if on_road {
            Cell::Road
        } else {
            Cell::Pavement
        }
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, name)?;
    let ini_bytes = build_mission_ini_with_cmds(
        name,
        &[
            "1 1 (129,128,4) PARKED 31 256",
            "3 1 (107,128,4) PARKED 4 256",
            "6 1 (109,128,4) PARKED 4 256",
            "7 1 (111,128,4) PARKED 4 256",
            "8 1 (113,128,4) PARKED 4 256",
            "10 1 (115,128,4) PARKED 4 256",
            "11 1 (117,128,4) PARKED 4 256",
            "12 1 (119,128,4) PARKED 4 256",
            "4 1 (121,128,4) PARKED 22 512",
            "5 1 (123,128,4) PARKED 46 768",
            "2 1 (129,127,4) PLAYER 1 512",
            "9 (129,127,4) TRIGGER 100 0",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 101 0 0 0",
            // 21 s of calm for boarding and driving.
            "101 SURVIVE 0 102 0 500 0",
            "102 INC_HEADS 1 103 0 0 0",
            "103 SURVIVE 0 104 0 120 0",
            "104 INC_HEADS 1 105 0 0 0",
            "105 SURVIVE 0 106 0 120 0",
            "106 INC_HEADS 1 107 0 0 0",
            "107 SURVIVE 0 108 0 120 0",
            "108 BANK_ROBBERY 0 109 0 0 0",
            "109 SURVIVE 0 110 0 120 0",
            "110 DROP_WANTED_LEVEL 0 111 0 0 0",
            "111 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// A lattice city for the chase probes (`docs/M6B_PROBES.md`, police chase):
/// three-wide roads every twelve blocks, buildings between, so every spot is
/// reachable and a chaser's choices are only the grid's. Two `0xff` patrol
/// routes put a cop car 24 blocks west and 24 blocks north of the junction
/// at (121,133), where the player boards his Bulldog and sits; a trigger
/// raises the wanted level after 500 frames.
fn build_police_chase() -> Result<GeneratedOverlay> {
    let name = "Probe Police Chase";
    let mut b = fill_arena_width(60, 195, |x, y| {
        if x % 12 < 3 || y % 12 < 3 {
            Cell::Road
        } else {
            Cell::Building
        }
    });
    // Two patrol loops round one lattice cell each, as long as NYC's (19..51 nodes).
    for (x0, y0) in [(97, 133), (121, 109)] {
        let mut nodes = Vec::new();
        for i in 0..=12 {
            nodes.push(BlockPos {
                x: x0 + i,
                y: y0,
                z: 4,
            });
        }
        for i in 1..=12 {
            nodes.push(BlockPos {
                x: x0 + 12,
                y: y0 - i,
                z: 4,
            });
        }
        for i in 1..=12 {
            nodes.push(BlockPos {
                x: x0 + 12 - i,
                y: y0 - 12,
                z: 4,
            });
        }
        for i in 1..12 {
            nodes.push(BlockPos {
                x: x0,
                y: y0 - 12 + i,
                z: 4,
            });
        }
        b.route(ppc_formats::cmp::Route { kind: 0xff, nodes });
    }
    let (cmp_bytes, cmp) = finish_cmp(&mut b, name)?;
    let ini_bytes = build_mission_ini_with_cmds(
        name,
        &[
            "1 1 (121,134,4) PARKED 31 256",
            "2 1 (121,133,4) PLAYER 1 512",
            "9 (121,133,4) TRIGGER 100 0",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 101 0 0 0",
            "101 SURVIVE 0 102 0 500 0",
            "102 INC_HEADS 1 103 0 0 0",
            "103 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// The ram probe's road (`docs/M6B_PROBES.md`, police chase): one five-wide
/// road, 200 blocks of it, building either side. His Bulldog stands at
/// (60,128) facing east; a police car (model 4) is declared parked 8 blocks
/// behind it, exactly where the probe wants it. After 200 frames a trigger
/// sets the parked police car hunting him (a parked one ignores a wanted level),
/// so the probe sees what it does to a car driving off down the road.
/// `arrows`: 0 none (plain road), 1 east on the north rows and west on the south, 2 all west.
fn build_police_ram(model: u8, arrows: u8) -> Result<GeneratedOverlay> {
    let name = "Probe Police Ram";
    let mut b = fill_arena_width(20, 235, |_, y| {
        if (126..131).contains(&y) {
            Cell::Road
        } else {
            Cell::Building
        }
    });
    // Lane arrows (as every stock road has): east on the three north rows, west on the two
    // south (`wrong_way`: west on all five, against the hunter's way), so a car knows which ways it may drive. Without them the port's traffic finds no
    // way on.
    for x in 21u8..235 {
        for y in 126u8..131 {
            let arrow = match arrows {
                0 => continue,
                2 => 0x04,
                _ if y <= 128 => 0x08,
                _ => 0x04,
            };
            b.set(
                x,
                y,
                2,
                Block {
                    type_map: ROAD | arrow,
                    ..Block::default()
                },
            );
        }
    }
    let (cmp_bytes, cmp) = finish_cmp(&mut b, name)?;
    let player_car = format!("1 1 (60,128,4) PARKED {model} 256");
    let ini_bytes = build_mission_ini_with_cmds(
        name,
        &[
            player_car.as_str(),
            "3 (52,128,4) FUTURECAR 4 256",
            "2 1 (60,127,4) PLAYER 1 512",
            "9 (60,127,4) TRIGGER 100 0",
        ],
        &[
            "0 DONOWT 0 0 0 0 0",
            "100 DISABLE 9 101 0 0 0",
            "101 SURVIVE 0 102 0 90 0",
            // A declared police car stands where it is, even at a wanted
            // level (measured), so the mission makes it and sets it on him,
            // as stock [202] does with its FUTURECAR hunters.
            "102 PARKED_ON 3 103 0 0 0",
            "103 DUMMYON 3 104 0 0 0",
            "104 HUNTON 3 105 1 2 0",
            // A marker: the heads rise only if the chain above ran.
            "105 INC_HEADS 1 106 0 0 0",
            "106 DONOWT 0 0 0 0 0",
        ],
    )?;
    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

/// How passers-by get round cars parked on the pavement
/// (`docs/M6B_PARKED_CARS_TEST_PLAN.md`).
///
/// A long street, its road 1 block wide (y 128) between two pavements with
/// buildings behind them: y 127, 1 block wide, and y 129..=130, 2 wide. Every
/// 4 blocks a Bulldog (a little longer than a block and two thirds of one
/// wide) stands on each, on y 127 and y 129, along the pavement and across it
/// in turn. The ones across y 127 fill it. The road has no arrows, so no
/// traffic comes.
///
/// The original makes passers-by just off the screen and lets go of them
/// within 16 frames unless they come onto it, so nobody gets to a player who
/// stands still: the player has to walk up the street, east from (102,128).
fn build_ped_parked_cars() -> Result<GeneratedOverlay> {
    let mut b = fill_arena_width(98, 240, |_, y| match y {
        127 | 129..=130 => Cell::Pavement,
        128 => Cell::Road,
        _ => Cell::Building,
    });
    let (cmp_bytes, cmp) = finish_cmp(&mut b, "Probe Parked Cars")?;
    let mut decls = Vec::new();
    for (i, x) in (106..=234).step_by(4).enumerate() {
        let (north, south) = if i % 2 == 0 { (256, 0) } else { (0, 256) };
        decls.push(format!("{} 1 ({x},127,4) PARKED 31 {north}", 20 + 2 * i));
        decls.push(format!("{} 1 ({x},129,4) PARKED 31 {south}", 21 + 2 * i));
    }
    decls.push("2 1 (102,128,4) PLAYER 20 256".to_string());
    let decls: Vec<&str> = decls.iter().map(String::as_str).collect();
    let ini_bytes = build_mission_ini("Probe Parked Cars", &decls)?;

    Ok(GeneratedOverlay {
        cmp_bytes,
        ini_bytes,
        cmp,
    })
}

pub fn probe_overlay(preset: &str, out: &Path) -> Result<()> {
    let generated = match preset {
        "arena" => build_arena()?,
        "corners" => build_corners()?,
        "shooting" => build_shooting()?,
        "getin" => build_getin()?,
        "bench" => build_bench()?,
        "vault" => build_vault()?,
        "blocked_exit" => build_blocked_exit()?,
        "combat_water" => build_combat_water()?,
        "combat_score" => build_combat_score()?,
        "combat_score_nonplayer" => build_combat_score_nonplayer()?,
        "combat_score_script" => build_combat_score_script()?,
        "combat_score_npc" => build_combat_score_npc()?,
        "combat_score_npc_parked" => build_combat_score_npc_parked()?,
        "combat_punch" => build_combat_punch()?,
        "combat_tanker" => build_combat_tanker()?,
        "combat_tanker_drive" => build_combat_tanker_drive()?,
        "combat_tanker_npc" => build_combat_tanker_npc()?,
        "combat_tanker_bomb" => build_combat_tanker_bomb()?,
        "combat_tank" => build_combat_tank()?,
        "tank_drive" => build_tank_drive()?,
        "tank_turn" => build_tank_turn()?,
        "camera_runway" => build_camera_runway()?,
        "police_find" => build_police_find()?,
        "police_chase" => build_police_chase()?,
        "police_ram" => build_police_ram(31, 1)?,
        "police_ram_beast" => build_police_ram(0, 1)?,
        "police_ram_wrongway" => build_police_ram(31, 2)?,
        "police_ram_flat" => build_police_ram(31, 0)?,
        "ped_decls" => build_ped_decls()?,
        "ped_on_types" => build_ped_on_types()?,
        "ped_back" => build_ped_back()?,
        "explode_car" => build_explode_car(Boarded::Inside)?,
        "explode_car_parked" => build_explode_car(Boarded::Never)?,
        "explode_car_left" => build_explode_car(Boarded::GotOut)?,
        "expl_last" => build_expl_last(Boarded::Inside)?,
        "expl_last_left" => build_expl_last(Boarded::GotOut)?,
        "expl_last_parked" => build_expl_last(Boarded::Never)?,
        "remap_car" => build_remap_car()?,
        "remap_car_edges" => build_remap_car_edges()?,
        "red_arrowcar" => build_red_arrowcar()?,
        "mobile_brief6" => build_mobile_brief6()?,
        "change_block" => build_change_block()?,
        "telephone_turn" => build_telephone_turn()?,
        "ped_weapon" => build_ped_weapon()?,
        "ped_parked_cars" => build_ped_parked_cars()?,
        "gang_fire_offscreen" => build_gang_fire_offscreen()?,
        _ if preset.starts_with("gang_fire_peds_") => {
            let rest = &preset["gang_fire_peds_".len()..];
            let (ty, delay) = rest.split_once('_').unwrap_or((rest, "70"));
            build_gang_fire_peds(
                ty.parse()
                    .context("gang_fire_peds_<script type>[_<delay>]")?,
                delay
                    .parse()
                    .context("gang_fire_peds_<script type>[_<delay>]")?,
            )?
        }
        _ if preset.starts_with("gang_fire_") => gang_fire_preset(preset)
            .context("gang_fire_<script type>[_<e|n><tenths of a block>]")??,
        _ if preset.starts_with("object_clear_") => {
            let off = preset["object_clear_".len()..]
                .parse::<i16>()
                .context("object_clear_<pixels east of the car's centre>")?;
            build_object_clear(off)?
        }
        _ => match ped_score_preset(preset) {
            Some(built) => built?,
            None => bail!(
                "unknown probe overlay preset {preset:?} (available: arena, corners, shooting, getin, bench, vault, blocked_exit, combat_water, combat_score, combat_score_nonplayer, combat_score_script, combat_score_npc, combat_score_npc_parked, combat_punch, combat_tanker, combat_tanker_drive, combat_tanker_npc, combat_tanker_bomb, combat_tank, tank_drive, tank_turn, camera_runway, police_find, police_chase, police_ram, police_ram_beast, police_ram_wrongway, police_ram_flat, ped_decls, ped_on_types, ped_back, explode_car, explode_car_parked, explode_car_left, expl_last, expl_last_left, expl_last_parked, remap_car, remap_car_edges, red_arrowcar, mobile_brief6, object_clear_<pixels>, change_block, telephone_turn, ped_weapon, ped_parked_cars, gang_fire_<type>[_<e|n><tenths>], gang_fire_peds_<type>[_<delay>], gang_fire_offscreen, ped_score_<type>[_<delay>], ped_score_none[_<delay>])"
            ),
        },
    };

    let gtadata = out.join("GTADATA");
    std::fs::create_dir_all(&gtadata).with_context(|| format!("creating {}", gtadata.display()))?;
    let cmp_path = gtadata.join("TEST.CMP");
    let ini_path = gtadata.join("MISSION.INI");
    std::fs::write(&cmp_path, &generated.cmp_bytes)
        .with_context(|| format!("writing {}", cmp_path.display()))?;
    std::fs::write(&ini_path, &generated.ini_bytes)
        .with_context(|| format!("writing {}", ini_path.display()))?;

    println!(
        "probe-overlay {preset}: wrote {} ({} bytes, {} block records) and {} ({} bytes)",
        cmp_path.display(),
        generated.cmp_bytes.len(),
        generated.cmp.blocks.len(),
        ini_path.display(),
        generated.ini_bytes.len(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ppc_sim::world::Start;

    #[test]
    fn arena_preset_is_valid_and_compact() {
        let g = build_arena().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].map().as_deref(), Some("test.cmp"));
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!(start.bx, 127);
        assert_eq!(start.by, 128);
        assert_eq!(start.angle, Some(64));
    }

    #[test]
    fn corners_preset_turns_the_pavement_every_three_blocks() {
        use ppc_formats::cmp::GroundType;
        let g = build_corners().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        let ground = |x, y| g.cmp.block(x, y, 2).unwrap().ground_type();
        // One step of a staircase north of the avenue: east along y=120,
        // a right turn south down x=123, a left turn east along y=123.
        for (x, y) in [(120, 120), (121, 120), (122, 120), (123, 120)] {
            assert_eq!(ground(x, y), GroundType::Pavement, "({x},{y})");
        }
        for (x, y) in [(123, 121), (123, 122), (123, 123), (124, 123)] {
            assert_eq!(ground(x, y), GroundType::Pavement, "({x},{y})");
        }
        // Inside the right turn: road. Beyond the corner: the road between.
        assert_eq!(ground(122, 121), GroundType::Road);
        assert_eq!(ground(124, 120), GroundType::Road);
        // The same step south of the avenue has a building inside the turn.
        assert_eq!(ground(141, 138), GroundType::Pavement);
        assert_eq!(ground(141, 139), GroundType::Pavement);
        assert_eq!(ground(140, 139), GroundType::Building);
        assert_eq!(ground(127, 128), GroundType::Road);
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (127, 128, Some(64)));
    }

    #[test]
    fn shooting_preset_is_valid_and_compact() {
        let g = build_shooting().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].map().as_deref(), Some("test.cmp"));
        assert_eq!(
            sections[0]
                .decls
                .iter()
                .filter(|d| d.kind == "POWERUP")
                .count(),
            4
        );
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!(start.bx, 127);
        assert_eq!(start.by, 128);
        assert_eq!(start.angle, Some(64));
    }

    #[test]
    fn getin_preset_is_valid_and_compact() {
        let g = build_getin().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].map().as_deref(), Some("test.cmp"));
        assert_eq!(
            sections[0]
                .decls
                .iter()
                .filter(|d| d.kind == "PARKED")
                .count(),
            4
        );
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!(start.bx, 127);
        assert_eq!(start.by, 128);
        assert_eq!(start.angle, Some(64));
    }

    #[test]
    fn vault_preset_is_valid_and_compact() {
        let g = build_vault().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].map().as_deref(), Some("test.cmp"));
        assert_eq!(g.cmp.objects.len(), 2);
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!(start.bx, 127);
        assert_eq!(start.by, 128);
        assert_eq!(start.angle, Some(64));
    }

    #[test]
    fn blocked_exit_preset_is_valid_and_compact() {
        let g = build_blocked_exit().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].map().as_deref(), Some("test.cmp"));
        assert_eq!(g.cmp.objects.len(), 3);
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!(start.bx, 126);
        assert_eq!(start.by, 127);
        assert_eq!(start.angle, Some(192));
    }

    #[test]
    fn combat_water_preset_is_valid_and_compact() {
        let g = build_combat_water().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(g.cmp.column_height(127, 130), 2);
        assert_eq!(
            g.cmp.block(127, 130, 1).unwrap().ground_type(),
            ppc_formats::cmp::GroundType::Water
        );
        assert_eq!(
            g.cmp.locations[1][0],
            BlockPos {
                x: 127,
                y: 124,
                z: 3
            }
        );
        assert!(g.cmp.block(127, 124, 3).unwrap().right());
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (127, 128, Some(0)));
    }

    #[test]
    fn combat_score_preset_is_valid_and_compact() {
        let g = build_combat_score().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(g.cmp.objects.len(), 2);
        assert!(sections[0].cmds.len() >= 15);
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (127, 128, Some(64)));
    }

    #[test]
    fn ped_decls_preset_declares_every_case() {
        let g = build_ped_decls().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        let peds: Vec<_> = sections[0]
            .decls
            .iter()
            .filter(|d| d.kind == "PED")
            .map(|d| d.id)
            .collect();
        assert_eq!(peds, (40..=49).collect::<Vec<_>>());
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (127, 129, Some(64)));
    }

    #[test]
    fn gang_fire_presets_make_their_gunmen_at_the_player() {
        let types = |g: GeneratedOverlay| {
            let sections = mission::parse(&g.ini_bytes).unwrap();
            assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
            sections[0]
                .cmds
                .iter()
                .filter(|c| c.name == "CHANGE_PED_TYPE")
                .map(|c| (c.p(4), c.p(5)))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            types(gang_fire_preset("gang_fire_22").unwrap().unwrap()),
            [(22, 2)]
        );
        assert_eq!(
            types(gang_fire_preset("gang_fire_21_n46").unwrap().unwrap()),
            [(21, 2)]
        );
        assert!(gang_fire_preset("gang_fire_21_x46").is_none());
        assert_eq!(
            types(build_gang_fire_peds(21, 70).unwrap()),
            [(21, 30), (21, 31), (21, 32), (21, 33), (21, 34), (21, 35)]
        );
        assert_eq!(types(build_gang_fire_offscreen().unwrap()), [(23, 2)]);
    }

    #[test]
    fn ped_score_presets_aim_each_type_as_the_stock_scripts_do() {
        let cpt = |preset: &str| {
            let g = ped_score_preset(preset).unwrap().unwrap();
            let sections = mission::parse(&g.ini_bytes).unwrap();
            sections[0]
                .cmds
                .iter()
                .filter(|c| c.name == "CHANGE_PED_TYPE")
                .map(|c| (c.p(4), c.p(5)))
                .collect::<Vec<_>>()
        };
        assert_eq!(cpt("ped_score_21"), [(21, 2); 3]);
        assert_eq!(cpt("ped_score_2"), [(2, 20); 3]);
        assert_eq!(cpt("ped_score_42_40"), [(42, 34); 3]);
        assert_eq!(cpt("ped_score_12"), [(12, 21); 3]);
        assert_eq!(cpt("ped_score_44"), [(44, 30); 3]);
        assert_eq!(cpt("ped_score_4"), [(4, 0); 3]);
        assert!(cpt("ped_score_none").is_empty());
        assert!(ped_score_preset("ped_score_x").is_none());
        assert!(ped_score_preset("arena").is_none());
    }

    #[test]
    fn combat_score_nonplayer_preset_is_valid_and_compact() {
        let g = build_combat_score_nonplayer().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert!(sections[0].cmds.len() >= 17);
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (127, 129, Some(128)));
    }

    #[test]
    fn combat_punch_preset_is_valid_and_compact() {
        let g = build_combat_punch().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(
            g.cmp.block(120, 127, 2).unwrap().ground_type(),
            ppc_formats::cmp::GroundType::Building
        );
        assert_eq!(
            g.cmp.block(120, 128, 2).unwrap().ground_type(),
            ppc_formats::cmp::GroundType::Pavement
        );
        assert_eq!(
            sections[0]
                .decls
                .iter()
                .filter(|d| d.kind == "FUTUREPED")
                .count(),
            1
        );
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (120, 128, Some(64)));
    }

    #[test]
    fn combat_tanker_preset_is_valid_and_compact() {
        let g = build_combat_tanker().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(
            sections[0]
                .decls
                .iter()
                .filter(|d| d.kind == "FUTURECAR")
                .count(),
            4
        );
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (127, 128, Some(64)));
    }

    #[test]
    fn combat_tanker_drive_preset_is_valid_and_compact() {
        let g = build_combat_tanker_drive().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(sections.len(), 1);
        assert_eq!(g.cmp.objects.len(), 1);
        assert_eq!(
            sections[0]
                .decls
                .iter()
                .filter(|d| d.kind == "FUTURECAR")
                .count(),
            2
        );
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (130, 130, Some(128)));
    }
    #[test]
    fn combat_tanker_bomb_preset_is_valid_and_compact() {
        let g = build_combat_tanker_bomb().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(g.cmp.objects.len(), 1);
        assert_eq!(
            sections[0]
                .decls
                .iter()
                .filter(|d| d.kind == "FUTURECAR")
                .count(),
            4
        );
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (125, 127, Some(128)));
    }
    #[test]
    fn combat_tank_preset_is_valid_and_compact() {
        let g = build_combat_tank().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(g.cmp.objects.len(), 2);
        assert_eq!(
            sections[0]
                .decls
                .iter()
                .filter(|d| d.kind == "PARKED")
                .count(),
            5
        );
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (123, 127, Some(128)));
    }
    #[test]
    fn tank_drive_preset_is_valid_and_compact() {
        let g = build_tank_drive().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        assert!(g.cmp.blocks.len() < 20, "blocks: {}", g.cmp.blocks.len());
        assert_eq!(g.cmp.objects.len(), 1);
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by, start.angle), (107, 127, Some(128)));
        let g = build_tank_turn().unwrap();
        let sections = mission::parse(&g.ini_bytes).unwrap();
        let start = Start::from_section(&sections[0]).unwrap();
        assert_eq!((start.bx, start.by), (128, 127));
    }
}
