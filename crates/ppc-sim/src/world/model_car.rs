//! The model car: `START_MODEL`'s session (`docs/MISSION_VM.md`, "The
//! model car"; measured in DOSBox-X, `docs/M6B_PROBES.md`).
//!
//! He is put at the wheel of a model car (model 47) made exactly where his
//! own car is, with its heading. His own car waits in the fleet, under the
//! model car, until he has it back. Fire sets the model car off as an
//! ordinary car wreck, his blast. The camera stays on the wreck for
//! [`WATCH_FRAMES`] game frames, then he is back in his own car. Enter in
//! the model car ends the session at once and puts him out of his own car
//! on foot. While he is away his own car is not protected: wrecked, it
//! takes him with it.

use super::{Doing, World};
use crate::cars::{self, Driven};
use crate::hash::{SimHash, StateHasher};
use crate::vehicle::Veh;
use crate::weapons::Target;
use ppc_fixed::fx::{BLOCK_SHIFT, FP};

/// 16.16 pixels to blocks.
const TO_BLOCK: u32 = FP + BLOCK_SHIFT;

/// The model car's model number in the style's car table.
pub const MODEL_CAR: u8 = 47;

/// Game frames the camera stays on the model car's wreck before he is
/// back in his own car: 4.35–4.45 s in each of the three blasts that left
/// him alive (DOSBox-X, `model_car.probe`).
pub const WATCH_FRAMES: i32 = 101;

/// Where a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ModelState {
    /// He drives the model car.
    Alive,
    /// It went off; the camera is on its wreck and he waits.
    Watching,
    /// It went off and he is back in his own car (or dead with it).
    Dead,
    /// He got out of it, and so out of his own car.
    Cancel,
}

/// A `START_MODEL` session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelCar {
    pub state: ModelState,
    /// His own car's serial, standing in the fleet; 0 if the fleet had no
    /// room for it.
    pub van: u64,
    /// Where his own car stands (16.16) and its layer: where he is put if
    /// it is gone when he comes back.
    pub van_at: (i64, i64, i32),
    /// The flags his own car had in the fleet, given back with it.
    pub van_locked: bool,
    pub van_resident: bool,
    /// The model car's serial: the car at his wheel, then its wreck.
    pub car: u64,
    /// The model car has driven clear of his own car.
    pub clear: bool,
    /// Game frames left watching the wreck.
    pub watch: i32,
    /// Where the wreck is (16.16).
    pub wreck: (i64, i64),
}

impl SimHash for ModelCar {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u8(self.state as u8);
        h.bytes(&self.van.to_le_bytes());
        h.bytes(&self.car.to_le_bytes());
        for v in [self.van_at.0, self.van_at.1, self.wreck.0, self.wreck.1] {
            h.bytes(&v.to_le_bytes());
        }
        h.i32(self.van_at.2);
        h.bool(self.van_locked);
        h.bool(self.van_resident);
        h.bool(self.clear);
        h.i32(self.watch);
    }
}

impl World {
    /// Is he at the wheel of the model car?
    pub(crate) fn in_model_car(&self) -> bool {
        self.doing == Doing::Driving
            && self.model_car.is_some_and(|m| {
                m.state == ModelState::Alive
                    && self.driven.as_ref().is_some_and(|d| d.serial == m.car)
            })
    }

    /// Is the camera on a model car's wreck, with him waiting?
    pub(crate) fn model_watching(&self) -> bool {
        self.model_car
            .is_some_and(|m| m.state == ModelState::Watching)
    }

    /// `START_MODEL`: once he drives a car and no model car is out, his
    /// car is left standing and he drives a model car made where it is.
    /// False when not now: on foot, getting in or out, a model car out, or
    /// a style without one.
    pub fn start_model_car(&mut self) -> bool {
        if self.doing != Doing::Driving
            || self.bust_timer > 0
            || self
                .model_car
                .is_some_and(|m| matches!(m.state, ModelState::Alive | ModelState::Watching))
        {
            return false;
        }
        let Some(model) = self.cars.iter().position(|c| c.model == MODEL_CAR) else {
            self.say(format!("model car: the style has no model {MODEL_CAR}"));
            return false;
        };
        let Some(d) = self.driven.as_ref() else {
            return false;
        };
        let (x, y, face, layer) = (d.veh.ox, d.veh.oy, d.veh.angle(), d.layer);
        // His car stays where it is, kept in the fleet however far he
        // drives, and nobody gets into it.
        let van = self.park_driven(face).unwrap_or(0);
        let (mut van_locked, mut van_resident) = (false, false);
        if let Some(c) = self.traffic.car_mut(van) {
            (van_locked, van_resident) = (c.locked, c.resident);
            c.locked = true;
            c.resident = true;
        }
        let car = self.traffic.fresh_serial();
        self.driven = Some(Driven {
            veh: Veh::new(&self.cars[model], model, x, y, face),
            layer,
            air: None,
            door_tick: -1,
            serial: car,
            mission: false,
            siren: cars::Siren::Off,
            horn: false,
            turret: 0,
            blood_tyres: 0,
            blood_x: 0,
            blood_y: 0,
        });
        self.doing = Doing::Driving;
        self.model_car = Some(ModelCar {
            state: ModelState::Alive,
            van,
            van_at: (x, y, layer),
            van_locked,
            van_resident,
            car,
            clear: false,
            watch: 0,
            wreck: (0, 0),
        });
        self.say(format!(
            "model car: his car {van} left at ({},{}); he drives model car {car}",
            x >> TO_BLOCK,
            y >> TO_BLOCK
        ));
        true
    }

    /// Where the session is, as `DO_MODEL` reads it: the wait on the wreck
    /// counts as the car still out.
    pub fn model_car_state(&self) -> Option<ModelState> {
        self.model_car.map(|m| match m.state {
            ModelState::Watching => ModelState::Alive,
            s => s,
        })
    }

    /// `RETURN_CONTROL`: he has his own car back and the session is over.
    /// A model car still out is taken away with him (AmiGTA1; not
    /// measured); a wreck stays.
    pub fn return_control(&mut self) {
        let Some(m) = self.model_car.take() else {
            return;
        };
        match m.state {
            ModelState::Alive => {
                if self.driven.as_ref().is_some_and(|d| d.serial == m.car) {
                    self.driven = None;
                } else {
                    self.traffic.remove_car(m.car);
                }
                self.model_board_van(&m);
            }
            ModelState::Watching => self.model_camera_home(),
            ModelState::Dead | ModelState::Cancel => self.model_release_van(&m),
        }
        self.say("model car: control returned".into());
    }

    /// Fire in the model car: it goes up as a car wreck does, the player's
    /// blast, and leaves its wreck. He is in his own car again; if that is
    /// wrecked too, he dies with it.
    pub(crate) fn model_car_blast(&mut self) {
        let Some(mut m) = self.model_car else {
            return;
        };
        let Some(d) = self.driven.take() else {
            return;
        };
        let v = &d.veh;
        let (x, y, face, layer, model) = (v.ox, v.oy, v.angle(), d.layer, v.model);
        if let Some(wreck) = self
            .traffic
            .leave_wreck(&self.cars, model, x, y, face, layer, -1)
        {
            self.traffic.rename_car(wreck, m.car);
        }
        // He is in his own car: the blast does not find him here.
        self.player.x = m.van_at.0 as i32;
        self.player.y = m.van_at.1 as i32;
        self.player.layer = m.van_at.2;
        self.weapons.target = None;
        let cars = std::mem::take(&mut self.cars);
        self.street(|w, st| w.wreck_car(st, &cars[model], x, y, face, layer, true));
        self.cars = cars;
        self.say(format!(
            "model car: {} went off at ({},{})",
            m.car,
            x >> TO_BLOCK,
            y >> TO_BLOCK
        ));
        m.wreck = (x, y);
        if self.model_van_wrecked(&m) {
            m.state = ModelState::Dead;
            self.model_car = Some(m);
            self.model_die_with_van(&m);
            return;
        }
        self.model_board_van(&m);
        m.state = ModelState::Watching;
        m.watch = WATCH_FRAMES;
        self.model_car = Some(m);
    }

    /// Enter in the model car: the session ends at once, the model car
    /// stays where it stopped, and he is out of his own car on foot by its
    /// door (DOSBox-X).
    pub(crate) fn model_car_cancel(&mut self) {
        let Some(mut m) = self.model_car else {
            return;
        };
        let face = self.driven.as_ref().map_or(0, |d| d.veh.angle());
        self.park_driven(face);
        self.model_board_van(&m);
        if self.doing == Doing::Driving {
            self.try_exit();
        }
        m.state = ModelState::Cancel;
        self.model_car = Some(m);
        self.say("model car: he got out - the session is over".into());
    }

    /// Each tick: a model car written off goes up at once; his own car
    /// wrecked while he is away takes him with it; and the wait on a wreck
    /// counts down in game frames.
    pub(crate) fn model_car_tick(&mut self, dos_frame: bool) {
        let Some(mut m) = self.model_car else {
            return;
        };
        match m.state {
            ModelState::Alive => {
                if self.model_van_wrecked(&m) {
                    if self.driven.as_ref().is_some_and(|d| d.serial == m.car) {
                        let face = self.driven.as_ref().map_or(0, |d| d.veh.angle());
                        self.park_driven(face);
                    }
                    m.state = ModelState::Dead;
                    self.model_car = Some(m);
                    self.model_die_with_van(&m);
                    return;
                }
                if let Some(d) = self.driven.as_ref().filter(|d| d.serial == m.car) {
                    if d.veh.damage >= cars::WRECKED {
                        self.model_car_blast();
                        return;
                    }
                    let (dx, dy) = ((d.veh.ox - m.van_at.0).abs(), (d.veh.oy - m.van_at.1).abs());
                    if !m.clear && dx.max(dy) > 1 << TO_BLOCK {
                        m.clear = true;
                        self.model_car = Some(m);
                    }
                }
            }
            ModelState::Watching if dos_frame => {
                m.watch -= 1;
                if m.watch <= 0 {
                    m.state = ModelState::Dead;
                    self.model_camera_home();
                }
                self.model_car = Some(m);
            }
            _ => {}
        }
    }

    /// While he waits, the camera is on the wreck.
    pub(crate) fn model_car_camera(&mut self) {
        if let Some(m) = self.model_car.filter(|m| m.state == ModelState::Watching)
            && let Some(d) = self.driven.as_ref()
        {
            self.camera.lock_centre((d.veh.ox, d.veh.oy), m.wreck);
        }
    }

    /// The fleet slot of his own car while the model car, just made, is
    /// still over it: the model car does not run into it.
    pub(crate) fn model_van_under(&self) -> Option<usize> {
        let m = self
            .model_car
            .filter(|m| m.state == ModelState::Alive && !m.clear)?;
        self.driven.as_ref().filter(|d| d.serial == m.car)?;
        self.traffic.slot_of(m.van)
    }

    /// A busted or wasted card ended: the session goes with it and his own
    /// car is his again.
    pub(crate) fn model_car_end(&mut self) {
        if let Some(m) = self.model_car.take() {
            self.model_release_van(&m);
        }
    }

    /// Is his own car written off?
    fn model_van_wrecked(&self, m: &ModelCar) -> bool {
        self.traffic.slot_of(m.van).is_some_and(|i| {
            let c = &self.traffic.cars[i];
            c.wrecked || c.damage >= cars::WRECKED
        })
    }

    /// His own car gets its fleet flags back.
    fn model_release_van(&mut self, m: &ModelCar) {
        if let Some(c) = self.traffic.car_mut(m.van) {
            c.locked = m.van_locked;
            c.resident = m.van_resident;
        }
    }

    /// He is at the wheel of his own car again; if it is gone, on foot
    /// where it stood.
    fn model_board_van(&mut self, m: &ModelCar) {
        self.model_release_van(m);
        let slot = self
            .traffic
            .slot_of(m.van)
            .filter(|&i| !self.traffic.cars[i].wrecked);
        let Some(slot) = slot else {
            self.player.x = m.van_at.0 as i32;
            self.player.y = m.van_at.1 as i32;
            self.player.layer = m.van_at.2;
            self.doing = Doing::OnFoot;
            self.say("model car: his own car is gone - on foot".into());
            return;
        };
        let t = self.traffic.take_car(slot);
        let mut veh = Veh::new(&self.cars[t.model], t.model, t.x, t.y, t.face);
        let remap = (t.remap + 1) as u8;
        veh.remap = (remap > 0).then_some(remap);
        veh.damage = t.damage;
        veh.dmg_bits = t.dmg_bits;
        self.weapons.set_target(Target {
            x: veh.ox,
            y: veh.oy,
            layer: t.layer,
            car: Some((veh.len / 2, veh.wid / 2)),
        });
        self.driven = Some(Driven {
            veh,
            layer: t.layer,
            air: None,
            door_tick: -1,
            serial: t.serial,
            mission: t.mission,
            siren: cars::Siren::Off,
            horn: false,
            turret: 0,
            blood_tyres: 0,
            blood_x: 0,
            blood_y: 0,
        });
        self.player.x = t.x as i32;
        self.player.y = t.y as i32;
        self.player.layer = t.layer;
        self.player.angle = t.face & 255;
        self.doing = Doing::Driving;
        self.say(format!("model car: back in his own car {}", t.serial));
    }

    /// His own car was wrecked with him in it: wasted where it stands.
    fn model_die_with_van(&mut self, m: &ModelCar) {
        self.player.x = m.van_at.0 as i32;
        self.player.y = m.van_at.1 as i32;
        self.player.layer = m.van_at.2;
        self.doing = Doing::OnFoot;
        self.health = 0;
        self.say("model car: his own car is wrecked with him in it".into());
        self.wasted();
    }

    /// The camera back on him, at once.
    fn model_camera_home(&mut self) {
        if let Some(d) = self.driven.as_ref() {
            let at = (d.veh.ox, d.veh.oy);
            self.camera.lock_centre(at, at);
        }
    }
}
