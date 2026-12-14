//! Cross-platform twin-stick gamepad input, menu navigation, and rumble.
//!
//! - Native (`not(target_arch = "wasm32")`): backed by `gilrs`. gilrs has no
//!   force feedback on macOS, so there rumble goes through Apple's
//!   GameController framework (the `gamecontroller` crate) instead.
//! - Web (`target_arch = "wasm32"`): backed by `navigator.getGamepads()` and
//!   `vibrationActuator.playEffect("dual-rumble", ...)`.
//! - Android: gilrs finds no pads there, so the host reads them itself and
//!   hands them in as a [`PadHost`].
//!
//! Both backends normalize sticks to `+x` right/east, `+y` down/south with a
//! radial deadzone so callers never deal with platform axis inversions.

use web_time::{Duration, Instant};

const STICK_DEADZONE: f32 = 0.18;
const NAV_THRESHOLD: f32 = 0.55;
const NAV_INITIAL_DELAY: Duration = Duration::from_millis(340);
const NAV_REPEAT_DELAY: Duration = Duration::from_millis(120);

/// Edge-triggered navigation and UI actions from the gamepad for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GamepadNav {
    pub dx: i32,
    pub dy: i32,
    pub confirm: bool,
    pub cancel: bool,
    pub pause: bool,
    pub map: bool,
    pub radio_next: bool,
}

impl GamepadNav {
    pub fn any(self) -> bool {
        self.dx != 0
            || self.dy != 0
            || self.confirm
            || self.cancel
            || self.pause
            || self.map
            || self.radio_next
    }
}

/// Snapshot of the active gamepad's current state.
#[derive(Debug, Clone, Copy, Default)]
pub struct GamepadState {
    pub connected: bool,
    /// The pad can rumble (force feedback, or a web vibration actuator).
    pub rumble: bool,
    /// Left stick in `-1.0..=1.0` (`+x` right, `+y` down).
    pub left_stick: [f32; 2],
    /// Right stick in `-1.0..=1.0` (`+x` right, `+y` down).
    pub right_stick: [f32; 2],
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub dpad_up: bool,
    pub dpad_down: bool,
    pub dpad_left: bool,
    pub dpad_right: bool,
    pub south: bool,
    pub east: bool,
    pub west: bool,
    pub north: bool,
    pub lb: bool,
    pub rb: bool,
    pub l3: bool,
    pub start: bool,
    pub select: bool,
}

impl GamepadState {
    pub fn any_input(&self) -> bool {
        self.left_stick[0] != 0.0
            || self.left_stick[1] != 0.0
            || self.right_stick[0] != 0.0
            || self.right_stick[1] != 0.0
            || self.left_trigger > 0.15
            || self.right_trigger > 0.15
            || self.dpad_up
            || self.dpad_down
            || self.dpad_left
            || self.dpad_right
            || self.south
            || self.east
            || self.west
            || self.north
            || self.lb
            || self.rb
            || self.l3
            || self.start
            || self.select
    }
}

/// A one-shot rumble request (intensities in `0.0..=1.0`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Rumble {
    pub strong: f32,
    pub weak: f32,
    pub duration_ms: u32,
}

impl Rumble {
    pub fn merge(self, other: Self) -> Self {
        Self {
            strong: self.strong.max(other.strong),
            weak: self.weak.max(other.weak),
            duration_ms: self.duration_ms.max(other.duration_ms),
        }
    }

    pub fn is_nonzero(self) -> bool {
        (self.strong > 0.01 || self.weak > 0.01) && self.duration_ms > 0
    }
}

/// A gamepad the host reads itself, where gilrs finds none (Android).
#[derive(Debug, Clone, Copy)]
pub struct PadHost {
    /// The active pad's state, with raw sticks: the deadzone is applied
    /// here, as for the other backends.
    pub poll: fn() -> GamepadState,
    /// Rumble the active pad, if it can.
    pub rumble: fn(Rumble),
}

/// Apply a radial deadzone and rescale the remaining range smoothly to `0..=1`.
fn apply_deadzone(x: f32, y: f32) -> [f32; 2] {
    let len = (x * x + y * y).sqrt();
    if len <= STICK_DEADZONE || !len.is_finite() {
        return [0.0, 0.0];
    }
    let scaled = ((len - STICK_DEADZONE) / (1.0 - STICK_DEADZONE)).min(1.0);
    [x / len * scaled, y / len * scaled]
}

#[derive(Default)]
struct RepeatAxis {
    held: i32,
    next_at: Option<Instant>,
}

impl RepeatAxis {
    fn update(&mut self, dir: i32, now: Instant) -> i32 {
        if dir == 0 {
            self.held = 0;
            self.next_at = None;
            return 0;
        }
        if dir != self.held {
            self.held = dir;
            self.next_at = Some(now + NAV_INITIAL_DELAY);
            return dir;
        }
        if self.next_at.is_some_and(|t| now >= t) {
            self.next_at = Some(now + NAV_REPEAT_DELAY);
            return dir;
        }
        0
    }
}

pub struct GamepadInput {
    backend: Backend,
    pub state: GamepadState,
    prev: GamepadState,
    repeat_x: RepeatAxis,
    repeat_y: RepeatAxis,
    rumble_gate: crate::haptics::RumbleGate,
}

impl GamepadInput {
    pub fn new(host: Option<PadHost>) -> Self {
        Self {
            backend: Backend::new(host),
            state: GamepadState::default(),
            prev: GamepadState::default(),
            repeat_x: RepeatAxis::default(),
            repeat_y: RepeatAxis::default(),
            rumble_gate: crate::haptics::RumbleGate::default(),
        }
    }

    /// Poll connected controllers and return edge-triggered navigation events.
    pub fn poll(&mut self) -> GamepadNav {
        self.prev = self.state;
        self.state = self.backend.poll();
        let now = Instant::now();
        let raw_dx = i32::from(self.state.dpad_right || self.state.left_stick[0] > NAV_THRESHOLD)
            - i32::from(self.state.dpad_left || self.state.left_stick[0] < -NAV_THRESHOLD);
        let raw_dy = i32::from(self.state.dpad_down || self.state.left_stick[1] > NAV_THRESHOLD)
            - i32::from(self.state.dpad_up || self.state.left_stick[1] < -NAV_THRESHOLD);
        GamepadNav {
            dx: self.repeat_x.update(raw_dx, now),
            dy: self.repeat_y.update(raw_dy, now),
            confirm: self.state.south && !self.prev.south,
            cancel: self.state.east && !self.prev.east,
            pause: self.state.start && !self.prev.start,
            map: self.state.select && !self.prev.select,
            radio_next: self.state.dpad_up && !self.prev.dpad_up,
        }
    }

    /// Trigger subtle dual-motor rumble if a gamepad is connected.
    pub fn rumble(&mut self, r: Rumble) {
        if self.state.connected && self.rumble_gate.admit(r, Instant::now()) {
            self.backend.rumble(r);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Backend {
    host: Option<PadHost>,
    gilrs: Option<gilrs::Gilrs>,
    active_id: Option<gilrs::GamepadId>,
    active_effect: Option<gilrs::ff::Effect>,
    #[cfg(target_os = "macos")]
    mac: MacRumble,
}

#[cfg(not(target_arch = "wasm32"))]
impl Backend {
    fn new(host: Option<PadHost>) -> Self {
        let gilrs = match host {
            Some(_) => None,
            None => match gilrs::Gilrs::new() {
                Ok(g) => Some(g),
                Err(e) => {
                    log::warn!("gamepad support unavailable: {e}");
                    None
                }
            },
        };
        Self {
            host,
            gilrs,
            active_id: None,
            active_effect: None,
            #[cfg(target_os = "macos")]
            mac: MacRumble::default(),
        }
    }

    fn poll(&mut self) -> GamepadState {
        if let Some(host) = self.host {
            let mut state = (host.poll)();
            state.left_stick = apply_deadzone(state.left_stick[0], state.left_stick[1]);
            state.right_stick = apply_deadzone(state.right_stick[0], state.right_stick[1]);
            return state;
        }
        let Some(gilrs) = self.gilrs.as_mut() else {
            return GamepadState::default();
        };
        while let Some(ev) = gilrs.next_event() {
            if matches!(
                ev.event,
                gilrs::EventType::ButtonPressed(_, _)
                    | gilrs::EventType::AxisChanged(_, _, _)
                    | gilrs::EventType::Connected
            ) {
                self.active_id = Some(ev.id);
            } else if matches!(ev.event, gilrs::EventType::Disconnected)
                && self.active_id == Some(ev.id)
            {
                self.active_id = None;
            }
        }
        let gp = self
            .active_id
            .and_then(|id| {
                let g = gilrs.gamepad(id);
                g.is_connected().then_some(g)
            })
            .or_else(|| {
                let found = gilrs.gamepads().find(|(_, g)| g.is_connected());
                if let Some((id, _)) = found {
                    self.active_id = Some(id);
                }
                found.map(|(_, g)| g)
            });
        let Some(gp) = gp else {
            return GamepadState::default();
        };
        use gilrs::{Axis, Button};
        let lx = gp.value(Axis::LeftStickX);
        // gilrs reports +Y as up; invert to screen/world +Y down.
        let ly = -gp.value(Axis::LeftStickY);
        let rx = gp.value(Axis::RightStickX);
        let ry = -gp.value(Axis::RightStickY);
        let lt = gp
            .button_data(Button::LeftTrigger2)
            .map(|d| d.value())
            .unwrap_or(0.0)
            .max(if gp.is_pressed(Button::LeftTrigger2) {
                1.0
            } else {
                0.0
            });
        let rt = gp
            .button_data(Button::RightTrigger2)
            .map(|d| d.value())
            .unwrap_or(0.0)
            .max(if gp.is_pressed(Button::RightTrigger2) {
                1.0
            } else {
                0.0
            });
        #[cfg(target_os = "macos")]
        let rumble = gp.is_ff_supported()
            || self.mac.check.supported(gp.id(), Instant::now(), || {
                matches!(gamecontroller::first_controller_haptics(), Ok(Some(_)))
            });
        #[cfg(not(target_os = "macos"))]
        let rumble = gp.is_ff_supported();
        GamepadState {
            connected: true,
            rumble,
            left_stick: apply_deadzone(lx, ly),
            right_stick: apply_deadzone(rx, ry),
            left_trigger: lt,
            right_trigger: rt,
            dpad_up: gp.is_pressed(Button::DPadUp),
            dpad_down: gp.is_pressed(Button::DPadDown),
            dpad_left: gp.is_pressed(Button::DPadLeft),
            dpad_right: gp.is_pressed(Button::DPadRight),
            south: gp.is_pressed(Button::South),
            east: gp.is_pressed(Button::East),
            west: gp.is_pressed(Button::West),
            north: gp.is_pressed(Button::North),
            lb: gp.is_pressed(Button::LeftTrigger),
            rb: gp.is_pressed(Button::RightTrigger),
            l3: gp.is_pressed(Button::LeftThumb),
            start: gp.is_pressed(Button::Start),
            select: gp.is_pressed(Button::Select),
        }
    }

    fn rumble(&mut self, r: Rumble) {
        if let Some(host) = self.host {
            (host.rumble)(r);
            return;
        }
        let (Some(gilrs), Some(id)) = (self.gilrs.as_mut(), self.active_id) else {
            return;
        };
        if !gilrs.gamepad(id).is_ff_supported() {
            #[cfg(target_os = "macos")]
            self.mac.play(r);
            return;
        }
        use gilrs::ff::{BaseEffect, BaseEffectType, EffectBuilder, Repeat, Replay, Ticks};
        let duration = Ticks::from_ms(r.duration_ms.clamp(20, 600));
        let scheduling = Replay {
            play_for: duration,
            ..Default::default()
        };
        let strong = (r.strong.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
        let weak = (r.weak.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
        let mut builder = EffectBuilder::new();
        if strong > 0 {
            builder.add_effect(BaseEffect {
                kind: BaseEffectType::Strong { magnitude: strong },
                scheduling,
                ..Default::default()
            });
        }
        if weak > 0 {
            builder.add_effect(BaseEffect {
                kind: BaseEffectType::Weak { magnitude: weak },
                scheduling,
                ..Default::default()
            });
        }
        if let Ok(effect) = builder
            .repeat(Repeat::For(duration))
            .gamepads(&[id])
            .finish(gilrs)
        {
            let _ = effect.play();
            self.active_effect = Some(effect);
        }
    }
}

/// Rumble through Apple's GameController framework, for macOS, where gilrs
/// has none. It plays on the first GameController pad, which is the one gilrs
/// reads unless several are plugged in.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct MacRumble {
    check: crate::haptics::PadHapticsCheck<gilrs::GamepadId>,
    engine: crate::haptics::EngineRumble,
}

#[cfg(target_os = "macos")]
impl MacRumble {
    fn play(&mut self, r: Rumble) {
        if !self.check.haptics() {
            return;
        }
        if let Some(p) = self.engine.plan(r, Instant::now()) {
            let _ = gamecontroller::rumble_first_controller(p.strength, p.sharpness, p.seconds);
        }
    }
}

#[cfg(target_arch = "wasm32")]
struct Backend {
    active_index: Option<u32>,
}

#[cfg(target_arch = "wasm32")]
impl Backend {
    fn new(_host: Option<PadHost>) -> Self {
        Self { active_index: None }
    }

    fn poll(&mut self) -> GamepadState {
        use wasm_bindgen::JsCast;
        let Some(pads) = web_sys::window().and_then(|w| w.navigator().get_gamepads().ok()) else {
            return GamepadState::default();
        };
        let mut chosen: Option<web_sys::Gamepad> = None;
        for i in 0..pads.length() {
            let val = pads.get(i);
            let Ok(gp) = val.dyn_into::<web_sys::Gamepad>() else {
                continue;
            };
            if !gp.connected() {
                continue;
            }
            if chosen.is_none() || self.active_index == Some(gp.index()) {
                chosen = Some(gp);
            }
        }
        let Some(gp) = chosen else {
            self.active_index = None;
            return GamepadState::default();
        };
        self.active_index = Some(gp.index());
        let axes = gp.axes();
        let axis = |idx: u32| axes.get(idx).as_f64().unwrap_or(0.0) as f32;
        let buttons = gp.buttons();
        let btn_val = |idx: u32| -> f32 {
            buttons
                .get(idx)
                .dyn_into::<web_sys::GamepadButton>()
                .map(|b| b.value() as f32)
                .unwrap_or(0.0)
        };
        let btn = |idx: u32| -> bool {
            buttons
                .get(idx)
                .dyn_into::<web_sys::GamepadButton>()
                .map(|b| b.pressed())
                .unwrap_or(false)
        };
        // W3C Standard Gamepad layout:
        // Axes: 0=LX, 1=LY (+down), 2=RX, 3=RY (+down)
        // Buttons: 0=A, 1=B, 2=X, 3=Y, 4=LB, 5=RB, 6=LT, 7=RT, 8=Select, 9=Start,
        //          10=L3, 12=Up, 13=Down, 14=Left, 15=Right.
        GamepadState {
            connected: true,
            rumble: dual_rumble(&gp).is_some(),
            left_stick: apply_deadzone(axis(0), axis(1)),
            right_stick: apply_deadzone(axis(2), axis(3)),
            left_trigger: btn_val(6),
            right_trigger: btn_val(7),
            south: btn(0),
            east: btn(1),
            west: btn(2),
            north: btn(3),
            lb: btn(4),
            rb: btn(5),
            select: btn(8),
            start: btn(9),
            l3: btn(10),
            dpad_up: btn(12),
            dpad_down: btn(13),
            dpad_left: btn(14),
            dpad_right: btn(15),
        }
    }

    fn rumble(&mut self, r: Rumble) {
        use wasm_bindgen::{JsCast, JsValue};
        let Some(idx) = self.active_index else {
            return;
        };
        let Some(pads) = web_sys::window().and_then(|w| w.navigator().get_gamepads().ok()) else {
            return;
        };
        for i in 0..pads.length() {
            let Ok(gp) = pads.get(i).dyn_into::<web_sys::Gamepad>() else {
                continue;
            };
            if gp.index() != idx || !gp.connected() {
                continue;
            }
            let Some((actuator, play_fn)) = dual_rumble(&gp) else {
                return;
            };
            let params = js_sys::Object::new();
            let _ = js_sys::Reflect::set(
                &params,
                &JsValue::from_str("startDelay"),
                &JsValue::from_f64(0.0),
            );
            let _ = js_sys::Reflect::set(
                &params,
                &JsValue::from_str("duration"),
                &JsValue::from_f64(f64::from(r.duration_ms.clamp(20, 600))),
            );
            let _ = js_sys::Reflect::set(
                &params,
                &JsValue::from_str("strongMagnitude"),
                &JsValue::from_f64(f64::from(r.strong.clamp(0.0, 1.0))),
            );
            let _ = js_sys::Reflect::set(
                &params,
                &JsValue::from_str("weakMagnitude"),
                &JsValue::from_f64(f64::from(r.weak.clamp(0.0, 1.0))),
            );
            let _ = play_fn.call2(&actuator, &JsValue::from_str("dual-rumble"), &params);
            return;
        }
    }
}

/// The pad's vibration actuator and its `playEffect`, where the browser has them.
#[cfg(target_arch = "wasm32")]
fn dual_rumble(gp: &web_sys::Gamepad) -> Option<(wasm_bindgen::JsValue, js_sys::Function)> {
    use wasm_bindgen::{JsCast, JsValue};
    let actuator = js_sys::Reflect::get(gp, &JsValue::from_str("vibrationActuator")).ok()?;
    if actuator.is_null() || actuator.is_undefined() {
        return None;
    }
    let play_fn = js_sys::Reflect::get(&actuator, &JsValue::from_str("playEffect")).ok()?;
    let play_fn = play_fn.dyn_into::<js_sys::Function>().ok()?;
    Some((actuator, play_fn))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadzone_zeroes_small_deflections_and_rescales_outer_range() {
        assert_eq!(apply_deadzone(0.05, -0.05), [0.0, 0.0]);
        let [x, y] = apply_deadzone(1.0, 0.0);
        assert!((x - 1.0).abs() < 1e-5 && y.abs() < 1e-5);
        let [dx, dy] = apply_deadzone(0.5, 0.0);
        assert!(dx > 0.0 && dx < 0.5 && dy.abs() < 1e-5);
    }
}
