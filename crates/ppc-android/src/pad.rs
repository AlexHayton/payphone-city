//! Gamepads on Android. gilrs finds none here, so the activity reads them:
//! winit, patched (`patches/winit+0.30.13.patch`), leaves pad input
//! unhandled, Android passes it on to `PayphoneActivity`, and Java calls in
//! here with the pad's buttons and axes. The game polls them through the
//! [`PadHost`] that [`init`] returns. Rumble goes back to Java, to the pad's
//! own vibrators.
//!
//! One pad is active at a time: the last one used, as with gilrs.

use std::sync::{Mutex, MutexGuard, OnceLock};

use jni::objects::{Global, JClass, JObject};
use jni::{EnvUnowned, JValue, JavaVM, jni_sig, jni_str};
use ppc_app::{AndroidApp, GamepadState, PadHost, Rumble};

/// The buttons the game reads, as bits of [`Pad::held`].
#[derive(Clone, Copy)]
enum Button {
    South,
    East,
    West,
    North,
    Lb,
    Rb,
    Lt,
    Rt,
    L3,
    Start,
    Select,
    Up,
    Down,
    Left,
    Right,
}

/// An Android key code's button. Other pad buttons are read and ignored.
fn button(keycode: i32) -> Option<Button> {
    use Button::*;
    Some(match keycode {
        96 | 23 => South, // KEYCODE_BUTTON_A, KEYCODE_DPAD_CENTER
        97 => East,       // BUTTON_B
        99 => West,       // BUTTON_X
        100 => North,     // BUTTON_Y
        102 => Lb,        // BUTTON_L1
        103 => Rb,        // BUTTON_R1
        104 => Lt,        // BUTTON_L2, on pads whose triggers are buttons
        105 => Rt,        // BUTTON_R2
        106 => L3,        // BUTTON_THUMBL
        108 => Start,     // BUTTON_START
        109 => Select,    // BUTTON_SELECT
        19 => Up,         // DPAD_UP
        20 => Down,       // DPAD_DOWN
        21 => Left,       // DPAD_LEFT
        22 => Right,      // DPAD_RIGHT
        _ => return None,
    })
}

struct Pad {
    /// The active pad's Android device id, once it has been used.
    device: Option<i32>,
    /// It has a vibrator.
    rumble: bool,
    held: u32,
    /// Pressed since the game last looked, so a press that ends between
    /// two frames still counts.
    pressed: u32,
    left: [f32; 2],
    right: [f32; 2],
    triggers: [f32; 2],
    /// The hat (a D-pad that reports as axes), `+y` down.
    hat: [f32; 2],
}

const IDLE: Pad = Pad {
    device: None,
    rumble: false,
    held: 0,
    pressed: 0,
    left: [0.0; 2],
    right: [0.0; 2],
    triggers: [0.0; 2],
    hat: [0.0; 2],
};

static PAD: Mutex<Pad> = Mutex::new(IDLE);

struct Java {
    vm: JavaVM,
    activity: Global<JObject<'static>>,
}

static JAVA: OnceLock<Java> = OnceLock::new();

fn pad() -> MutexGuard<'static, Pad> {
    PAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The pad `device` is in use: it becomes the active one.
fn active(device: i32, vibrates: bool) -> MutexGuard<'static, Pad> {
    let mut pad = pad();
    if pad.device != Some(device) {
        *pad = Pad {
            device: Some(device),
            ..IDLE
        };
    }
    pad.rumble = vibrates;
    pad
}

/// Get ready for pads, and rumble through the activity.
pub fn init(app: &AndroidApp) -> PadHost {
    match crate::jvm::activity(app) {
        Ok((vm, activity)) => {
            let _ = JAVA.set(Java { vm, activity });
        }
        Err(e) => log::warn!("no gamepad rumble: {e}"),
    }
    PadHost { poll, rumble }
}

fn poll() -> GamepadState {
    let mut pad = pad();
    if pad.device.is_none() {
        return GamepadState::default();
    }
    let bits = pad.held | std::mem::take(&mut pad.pressed);
    let held = |b: Button| bits & (1 << b as u32) != 0;
    let pull = |axis: f32, b: Button| axis.max(if held(b) { 1.0 } else { 0.0 });
    GamepadState {
        connected: true,
        rumble: pad.rumble,
        left_stick: pad.left,
        right_stick: pad.right,
        left_trigger: pull(pad.triggers[0], Button::Lt),
        right_trigger: pull(pad.triggers[1], Button::Rt),
        dpad_up: held(Button::Up) || pad.hat[1] < -0.5,
        dpad_down: held(Button::Down) || pad.hat[1] > 0.5,
        dpad_left: held(Button::Left) || pad.hat[0] < -0.5,
        dpad_right: held(Button::Right) || pad.hat[0] > 0.5,
        south: held(Button::South),
        east: held(Button::East),
        west: held(Button::West),
        north: held(Button::North),
        lb: held(Button::Lb),
        rb: held(Button::Rb),
        l3: held(Button::L3),
        start: held(Button::Start),
        select: held(Button::Select),
    }
}

/// A rumble strength as a vibration amplitude, `0` (off) to `255`.
fn amplitude(strength: f32) -> i32 {
    (strength.clamp(0.0, 1.0) * 255.0).round() as i32
}

fn rumble(r: Rumble) {
    let device = {
        let pad = pad();
        match pad.device {
            Some(device) if pad.rumble => device,
            _ => return,
        }
    };
    let Some(java) = JAVA.get() else {
        return;
    };
    let result: jni::errors::Result<()> = java.vm.attach_current_thread(|env| {
        env.call_method(
            &java.activity,
            jni_str!("padRumble"),
            jni_sig!("(IIII)V"),
            &[
                JValue::Int(device),
                JValue::Int(r.duration_ms.clamp(20, 600) as i32),
                JValue::Int(amplitude(r.strong)),
                JValue::Int(amplitude(r.weak)),
            ],
        )?;
        Ok(())
    });
    if let Err(e) = result {
        log::warn!("pad rumble: {e}");
    }
}

/// `PayphoneActivity.nativePadKey(int device, boolean vibrates, int keyCode,
/// boolean down)`: a pad button went down or up.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_hayton_payphonecity_PayphoneActivity_nativePadKey<'caller>(
    _env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    device: i32,
    vibrates: bool,
    keycode: i32,
    down: bool,
) {
    let mut pad = active(device, vibrates);
    if let Some(b) = button(keycode) {
        let bit = 1 << b as u32;
        if down {
            pad.held |= bit;
            pad.pressed |= bit;
        } else {
            pad.held &= !bit;
        }
    }
}

/// `PayphoneActivity.nativePadAxes(...)`: a pad's sticks (`+y` down),
/// triggers (`0..=1`) and hat moved.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_dev_hayton_payphonecity_PayphoneActivity_nativePadAxes<'caller>(
    _env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    device: i32,
    vibrates: bool,
    lx: f32,
    ly: f32,
    rx: f32,
    ry: f32,
    lt: f32,
    rt: f32,
    hat_x: f32,
    hat_y: f32,
) {
    let mut pad = active(device, vibrates);
    pad.left = [lx, ly];
    pad.right = [rx, ry];
    pad.triggers = [lt, rt];
    pad.hat = [hat_x, hat_y];
}

/// `PayphoneActivity.nativePadGone(int device)`: a pad was unplugged.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_hayton_payphonecity_PayphoneActivity_nativePadGone<'caller>(
    _env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    device: i32,
) {
    let mut pad = pad();
    if pad.device == Some(device) {
        *pad = IDLE;
    }
}
