//! Keys and mouse: the player's controls, and the camera.
//!
//! The original's keys do what they did in the DOS game's default layout
//! (its README, decision log 2026-11-21), and our own keys keep off them:
//! - Arrows: run forward and back, turn (WASD too). Shift walks (ours).
//! - Return gets in and out of cars; Space is the handbrake and jump;
//!   Ctrl fires; Tab is the special key (horn, siren); Z and X change
//!   weapon; F6 pauses; Esc quits.
//! - Keypad `*` gives every gun 99 rounds, which the original did only with
//!   a name-entry cheat on; until the cheats come (M8) it is always on.
//! - Kept for what they did there, not built yet: F5 retunes the radio
//!   (M8), F7 repeats the last pager message, F9 shows the area's name,
//!   F10 repeats the last message (M7), F8 the frame limiter and F11 the
//!   screen mode (M12). F1 to F4 sent messages in network games, which are
//!   out of scope.
//!
//! Ours, on keys the original leaves free:
//! - Scroll wheel, `+`/`-` or PageUp/PageDown zoom (camera height). In
//!   normal play the zoom-out stops where the picture would show more than
//!   the simulation's view; free look and flying are not capped.
//! - `F` toggles free look: drag with the right mouse button to tilt and
//!   turn. `R` returns to straight down.
//! - `C` detaches the camera to fly over the city with the movement keys
//!   (Shift is faster); the player stands still meanwhile.
//! - `` ` `` shows and hides the debug menu (in the app's event loop); it
//!   starts hidden. Its buttons reach the simulation as presses queued here
//!   ([`Controls::tap`]), held until a tick has run, so a recording replays
//!   them.
//!
//! On a touch screen the web page draws buttons along the bottom for the
//! keys above ([`touch_button`] names them) and holds them here
//! ([`Controls::touch`]) for as long as a finger is on them.
//!
//! The keys reach the simulation only as a [`TickInput`] per tick.

use std::collections::HashSet;

use ppc_render::camera::{Camera, FollowCamera};
use ppc_render::city_mesh::BLOCK_PX;
use ppc_render::glam::{Vec2, Vec3};
use ppc_sim::input::{Buttons, TickInput, TwinStick};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::gamepad::GamepadState;

/// Most recently used input device, used to coordinate mouse aim and reticle display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputDevice {
    #[default]
    KeyboardMouse,
    Gamepad,
    Touch,
}

/// Context from the simulation needed to translate modern controls into a [`TickInput`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PlayContext {
    pub driving: bool,
    pub vehicle_aim: bool,
}

/// On-screen aiming reticle drawn over gameplay in Modern mode.
#[derive(Debug, Clone, Copy)]
pub struct Reticle {
    /// Physical window pixel coordinates.
    pub pos: [f32; 2],
    pub firing: bool,
}

/// Convert a world/screen vector (`+x` east/right, `+y` south/down) to a
/// `0..256` GTA heading (`0` north, clockwise).
pub fn vec_to_angle256(dx: f32, dy: f32) -> u8 {
    let rad = dx.atan2(-dy);
    let steps = (rad * (256.0 / std::f32::consts::TAU))
        .round()
        .rem_euclid(256.0);
    (steps as i32 & 255) as u8
}

const PX: f32 = BLOCK_PX as f32;
/// Top of the tallest column: the eye never goes below the rooftops.
const ROOF_Z: f32 = 6.0 * PX;
/// The lowest the eye goes: a block above the rooftops.
pub(crate) const MIN_EYE_Z: f32 = ROOF_Z + PX;

/// Physical keys for game actions. Missing overrides use the default layout.
pub type Bindings = std::collections::BTreeMap<Action, KeyCode>;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Forward,
    Back,
    Left,
    Right,
    Walk,
    EnterCar,
    Handbrake,
    Fire,
    Special,
    PreviousWeapon,
    NextWeapon,
    Map,
    Quicksave,
    Quickload,
    RadioNext,
    Pause,
    RepeatPager,
    ShowArea,
    RepeatBrief,
    ZoomIn,
    ZoomOut,
    FreeLook,
    FlyCamera,
    ResetCamera,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionGroup {
    Movement,
    Combat,
    Hud,
    Camera,
}

impl ActionGroup {
    pub const ALL: [Self; 4] = [Self::Movement, Self::Combat, Self::Hud, Self::Camera];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Movement => "Movement",
            Self::Combat => "Vehicle & Combat",
            Self::Hud => "Map & HUD",
            Self::Camera => "Camera",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlPreset {
    Default,
    ClassicDos,
    WasdModern,
}

impl ControlPreset {
    pub const ALL: [Self; 3] = [Self::Default, Self::ClassicDos, Self::WasdModern];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default (Arrows + WASD)",
            Self::ClassicDos => "Classic DOS",
            Self::WasdModern => "WASD Modern",
        }
    }

    pub fn bindings(self) -> Bindings {
        use KeyCode::*;
        match self {
            Self::Default => Bindings::new(),
            Self::ClassicDos => Bindings::from([
                (Action::Forward, ArrowUp),
                (Action::Back, ArrowDown),
                (Action::Left, ArrowLeft),
                (Action::Right, ArrowRight),
                (Action::Walk, ShiftLeft),
                (Action::EnterCar, Enter),
                (Action::Handbrake, Space),
                (Action::Fire, ControlLeft),
                (Action::Special, Tab),
                (Action::PreviousWeapon, KeyZ),
                (Action::NextWeapon, KeyX),
            ]),
            Self::WasdModern => Bindings::from([
                (Action::Forward, KeyW),
                (Action::Back, KeyS),
                (Action::Left, KeyA),
                (Action::Right, KeyD),
                (Action::Walk, ShiftLeft),
                (Action::EnterCar, KeyE),
                (Action::Handbrake, Space),
                (Action::Fire, ControlLeft),
                (Action::Special, Tab),
                (Action::PreviousWeapon, KeyQ),
                (Action::NextWeapon, KeyX),
            ]),
        }
    }
}

impl Action {
    /// Simulation-bound actions (those that map to `ppc_sim::input::Buttons`).
    pub const SIM: [Self; 11] = [
        Self::Forward,
        Self::Back,
        Self::Left,
        Self::Right,
        Self::Walk,
        Self::EnterCar,
        Self::Handbrake,
        Self::Fire,
        Self::Special,
        Self::PreviousWeapon,
        Self::NextWeapon,
    ];

    /// Every rebindable action.
    pub const ALL: [Self; 24] = [
        Self::Forward,
        Self::Back,
        Self::Left,
        Self::Right,
        Self::Walk,
        Self::EnterCar,
        Self::Handbrake,
        Self::Fire,
        Self::Special,
        Self::PreviousWeapon,
        Self::NextWeapon,
        Self::Map,
        Self::Quicksave,
        Self::Quickload,
        Self::RadioNext,
        Self::Pause,
        Self::RepeatPager,
        Self::ShowArea,
        Self::RepeatBrief,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::FreeLook,
        Self::FlyCamera,
        Self::ResetCamera,
    ];

    pub const fn group(self) -> ActionGroup {
        match self {
            Self::Forward | Self::Back | Self::Left | Self::Right | Self::Walk => {
                ActionGroup::Movement
            }
            Self::EnterCar
            | Self::Handbrake
            | Self::Fire
            | Self::Special
            | Self::PreviousWeapon
            | Self::NextWeapon => ActionGroup::Combat,
            Self::Map
            | Self::Quicksave
            | Self::Quickload
            | Self::RadioNext
            | Self::Pause
            | Self::RepeatPager
            | Self::ShowArea
            | Self::RepeatBrief => ActionGroup::Hud,
            Self::ZoomIn | Self::ZoomOut | Self::FreeLook | Self::FlyCamera | Self::ResetCamera => {
                ActionGroup::Camera
            }
        }
    }

    pub fn layout(self) -> (&'static str, Buttons, &'static [KeyCode]) {
        use KeyCode::*;
        match self {
            Self::Forward => ("Forward", Buttons::UP, &Controls::UP),
            Self::Back => ("Back", Buttons::DOWN, &Controls::DOWN),
            Self::Left => ("Left", Buttons::LEFT, &Controls::LEFT),
            Self::Right => ("Right", Buttons::RIGHT, &Controls::RIGHT),
            Self::Walk => ("Walk", Buttons::WALK, &Controls::SHIFT),
            Self::EnterCar => ("Enter / exit car", Buttons::ENTER, &[Enter, NumpadEnter]),
            Self::Handbrake => ("Jump / handbrake", Buttons::HANDBRAKE, &[Space]),
            Self::Fire => ("Fire", Buttons::FIRE, &[ControlLeft, ControlRight]),
            Self::Special => ("Special / horn", Buttons::SPECIAL, &[Tab]),
            Self::PreviousWeapon => ("Previous weapon", Buttons::WEAPON_PREV, &[KeyZ]),
            Self::NextWeapon => ("Next weapon", Buttons::WEAPON_NEXT, &[KeyX]),
            Self::Map => ("City map", Buttons::NONE, &[KeyM]),
            Self::Quicksave => ("Quicksave", Buttons::NONE, &[F2]),
            Self::Quickload => ("Quickload", Buttons::NONE, &[F3]),
            Self::RadioNext => ("Next radio station", Buttons::NONE, &[F5]),
            Self::Pause => ("Quick pause", Buttons::NONE, &[F6]),
            Self::RepeatPager => ("Repeat pager", Buttons::NONE, &[F7]),
            Self::ShowArea => ("Show district name", Buttons::NONE, &[F9]),
            Self::RepeatBrief => ("Repeat mission brief", Buttons::NONE, &[F10]),
            Self::ZoomIn => ("Camera zoom in", Buttons::NONE, &[Equal, NumpadAdd, PageUp]),
            Self::ZoomOut => (
                "Camera zoom out",
                Buttons::NONE,
                &[Minus, NumpadSubtract, PageDown],
            ),
            Self::FreeLook => ("Toggle free look", Buttons::NONE, &[KeyF]),
            Self::FlyCamera => ("Toggle fly camera", Buttons::NONE, &[KeyC]),
            Self::ResetCamera => ("Reset camera", Buttons::NONE, &[KeyR]),
        }
    }

    pub fn keys(self, bindings: &Bindings) -> &[KeyCode] {
        bindings
            .get(&self)
            .map_or(self.layout().2, std::slice::from_ref)
    }

    pub fn matches(self, bindings: &Bindings, code: KeyCode) -> bool {
        self.keys(bindings).contains(&code)
    }

    pub fn label_for(self, bindings: &Bindings) -> String {
        self.keys(bindings)
            .iter()
            .map(|&k| key_label(k))
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

/// Human-readable short label for a physical key.
pub fn key_label(key: KeyCode) -> String {
    use KeyCode::*;
    let s = match key {
        ArrowUp => "Up",
        ArrowDown => "Down",
        ArrowLeft => "Left",
        ArrowRight => "Right",
        Space => "Space",
        Enter => "Enter",
        NumpadEnter => "Num Enter",
        Tab => "Tab",
        Backspace => "Backspace",
        Delete => "Del",
        ShiftLeft => "L-Shift",
        ShiftRight => "R-Shift",
        ControlLeft => "L-Ctrl",
        ControlRight => "R-Ctrl",
        AltLeft => "L-Alt",
        AltRight => "R-Alt",
        Equal => "+",
        Minus => "-",
        NumpadAdd => "Num +",
        NumpadSubtract => "Num -",
        NumpadMultiply => "Num *",
        PageUp => "PgUp",
        PageDown => "PgDn",
        Escape => "Esc",
        Backquote => "`",
        BracketLeft => "[",
        BracketRight => "]",
        Semicolon => ";",
        Quote => "'",
        Comma => ",",
        Period => ".",
        Slash => "/",
        Backslash => "\\",
        other => {
            let raw = format!("{other:?}");
            if let Some(ch) = raw.strip_prefix("Key") {
                return ch.to_string();
            }
            if let Some(d) = raw.strip_prefix("Digit") {
                return d.to_string();
            }
            return raw;
        }
    };
    s.to_string()
}

/// Bind `key` to `action`, rejecting only system-reserved keys and duplicates.
pub fn assign_binding(bindings: &mut Bindings, action: Action, key: KeyCode) -> Result<(), String> {
    if reserved_key(key) {
        return Err(format!("{} is reserved by the system.", key_label(key)));
    }
    if let Some(conflict) = Action::ALL
        .into_iter()
        .find(|&a| a != action && a.matches(bindings, key))
    {
        return Err(format!(
            "{} is already bound to {}.",
            key_label(key),
            conflict.layout().0
        ));
    }
    bindings.insert(action, key);
    Ok(())
}

pub struct Controls {
    held: HashSet<KeyCode>,
    pub bindings: Bindings,
    /// When true, uses authentic 1997 tank controls on foot and classic touch D-pad.
    pub classic_controls: bool,
    pub follow: FollowCamera,
    /// What the camera looks at, map pixels: the player, or in fly mode a
    /// point moved with the keys.
    pub target: Vec3,
    pub free_look: bool,
    /// The camera is detached from the player.
    pub flying: bool,
    /// F6: the simulation is stopped. The camera still moves.
    pub paused: bool,
    /// F5: cycle radio station (consumed once per press).
    radio_next: bool,
    /// M: toggle city map screen (consumed once per press).
    map_toggle: bool,
    /// F7 / F9 / F10: repeat last pager, show area name, repeat last brief.
    hud_repeat_pager: bool,
    hud_show_area: bool,
    hud_repeat_brief: bool,
    pub pitch: f32,
    pub yaw: f32,
    dragging: bool,
    last_cursor: Option<Vec2>,
    /// Cursor in window pixels, for the inspector and mouse aiming.
    pub cursor: Option<Vec2>,
    /// Left mouse button held during gameplay (fires in modern mouse+keyboard mode).
    mouse_fire: bool,
    /// World-space aim angle (`0..256`, 0 north, clockwise) computed from the mouse cursor.
    pub mouse_aim_angle: Option<u8>,
    /// Latest polled gamepad state.
    pub gamepad: GamepadState,
    /// Virtual twin-stick axes from the mobile touch overlay (`-1..=1`, `+x` right, `+y` down).
    touch_move: [f32; 2],
    touch_aim: [f32; 2],
    /// Which input device was used most recently.
    pub last_device: InputDevice,
    /// Buttons pressed from the debug menu, held until a tick has run
    /// with them, so they reach the simulation (and its recording) as a
    /// key press would.
    queued: Buttons,
    /// On-screen buttons a finger is holding.
    touched: Buttons,
}

/// The on-screen button for each key, by the name the page uses.
pub fn touch_button(name: &str) -> Option<Buttons> {
    Some(match name {
        "up" => Buttons::UP,
        "down" => Buttons::DOWN,
        "left" => Buttons::LEFT,
        "right" => Buttons::RIGHT,
        "fire" => Buttons::FIRE,
        "enter" => Buttons::ENTER,
        "jump" => Buttons::HANDBRAKE,
        "special" => Buttons::SPECIAL,
        "prev" => Buttons::WEAPON_PREV,
        "next" => Buttons::WEAPON_NEXT,
        _ => return None,
    })
}

pub fn reserved_key(key: KeyCode) -> bool {
    use KeyCode::*;
    matches!(key, Escape | Backquote | NumpadMultiply)
}

impl Controls {
    pub fn new(target: Vec3) -> Self {
        let mut follow = FollowCamera::new(target);
        follow.snap(MIN_EYE_Z);
        Controls {
            held: HashSet::new(),
            bindings: Bindings::new(),
            classic_controls: false,
            follow,
            target,
            free_look: false,
            flying: false,
            paused: false,
            radio_next: false,
            map_toggle: false,
            hud_repeat_pager: false,
            hud_show_area: false,
            hud_repeat_brief: false,
            pitch: 0.0,
            yaw: 0.0,
            dragging: false,
            last_cursor: None,
            cursor: None,
            mouse_fire: false,
            mouse_aim_angle: None,
            gamepad: GamepadState::default(),
            touch_move: [0.0, 0.0],
            touch_aim: [0.0, 0.0],
            last_device: InputDevice::KeyboardMouse,
            queued: Buttons::NONE,
            touched: Buttons::NONE,
        }
    }

    /// Release any held keys and active mouse drag (e.g. when opening the pause menu).
    pub fn clear_held(&mut self) {
        self.held.clear();
        self.queued = Buttons::NONE;
        self.map_toggle = false;
        self.radio_next = false;
        let _ = self.take_hud_keys();
        self.touched = Buttons::NONE;
        self.touch_move = [0.0, 0.0];
        self.touch_aim = [0.0, 0.0];
        self.mouse_fire = false;
        self.dragging = false;
        self.last_cursor = None;
    }

    /// Update the virtual thumbsticks from the mobile touch overlay.
    pub fn touch_stick(&mut self, right: bool, x: f32, y: f32) {
        let clamped = [x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0)];
        if right {
            self.touch_aim = clamped;
        } else {
            self.touch_move = clamped;
        }
        if clamped[0].abs() > 0.05 || clamped[1].abs() > 0.05 {
            self.last_device = InputDevice::Touch;
        }
    }

    /// Feed the latest polled gamepad snapshot.
    pub fn set_gamepad(&mut self, gp: GamepadState) {
        if gp.any_input() {
            self.last_device = InputDevice::Gamepad;
        }
        self.gamepad = gp;
    }

    /// Compute the mouse aim angle (`0..256`, 0 north, clockwise) by casting
    /// the cursor onto the player's horizontal plane.
    pub fn update_mouse_aim(&mut self, camera: &Camera, size: (u32, u32), player_pos: Vec3) {
        let Some(cursor) = self.cursor else {
            self.mouse_aim_angle = None;
            return;
        };
        let [x, y, w, h] = ppc_render::camera::pillarbox(size.0, size.1);
        let (w, h) = (w as f32, h.max(1) as f32);
        let (px, py) = (cursor.x - x as f32, cursor.y - y as f32);
        if !(0.0..w).contains(&px) || !(0.0..h).contains(&py) {
            self.mouse_aim_angle = None;
            return;
        }
        let aspect = w / h;
        let ndc = [px / w * 2.0 - 1.0, 1.0 - py / h * 2.0];
        let Some(hit) = camera.ray_to_plane(aspect, ndc, player_pos.z) else {
            self.mouse_aim_angle = None;
            return;
        };
        let dx = hit.x - player_pos.x;
        let dy = hit.y - player_pos.y;
        if dx * dx + dy * dy < 16.0 {
            return;
        }
        self.mouse_aim_angle = Some(vec_to_angle256(dx, dy));
    }

    /// Consume a pending map-screen hotkey press (`M` by default).
    pub fn take_map_toggle(&mut self) -> bool {
        std::mem::take(&mut self.map_toggle)
    }

    /// A finger went down on (`down`) or came off an on-screen button.
    pub fn touch(&mut self, b: Buttons, down: bool) {
        self.touched.set(b, down);
        if down {
            self.last_device = InputDevice::Touch;
        }
    }

    /// Press `b` for the next tick that runs (a debug menu button).
    pub fn tap(&mut self, b: Buttons) {
        self.queued.set(b, true);
    }

    /// Is a debug menu press waiting for a tick?
    pub fn tapped(&self, b: Buttons) -> bool {
        self.queued.contains(b)
    }

    /// Ticks have run with the queued presses: let them go.
    pub fn ticked(&mut self) {
        self.queued = Buttons::NONE;
    }

    /// Consume a pending F5 radio-station press.
    pub fn take_radio_next(&mut self) -> bool {
        std::mem::take(&mut self.radio_next)
    }

    /// Consume pending HUD hotkeys: `(F7 repeat_pager, F9 show_area, F10 repeat_brief)`.
    pub fn take_hud_keys(&mut self) -> (bool, bool, bool) {
        (
            std::mem::take(&mut self.hud_repeat_pager),
            std::mem::take(&mut self.hud_show_area),
            std::mem::take(&mut self.hud_repeat_brief),
        )
    }

    pub fn jump_to(&mut self, target: Vec3) {
        self.target = target;
        self.follow.target = target;
        self.follow.snap(MIN_EYE_Z);
    }

    /// Note which device a window event came from, whatever is on screen:
    /// the menus see touches and presses that [`Self::event`] does not.
    pub fn note_device(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::Touch(t) if t.phase == winit::event::TouchPhase::Started => {
                self.last_device = InputDevice::Touch;
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.last_device = InputDevice::KeyboardMouse;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => self.last_device = InputDevice::KeyboardMouse,
            _ => {}
        }
    }

    /// Feed a window event. Returns whether it was used.
    pub fn event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return false;
                };
                match event.state {
                    ElementState::Pressed => {
                        self.last_device = InputDevice::KeyboardMouse;
                        let first = self.held.insert(code);
                        if first {
                            self.pressed(code);
                        }
                    }
                    ElementState::Released => {
                        self.held.remove(&code);
                    }
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                self.follow.zoom(0.9f32.powf(lines));
                true
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let pressed = *state == ElementState::Pressed;
                if pressed {
                    self.last_device = InputDevice::KeyboardMouse;
                }
                self.mouse_fire = pressed;
                true
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                self.dragging = *state == ElementState::Pressed && self.free_look;
                self.last_cursor = None;
                true
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = Vec2::new(position.x as f32, position.y as f32);
                if self
                    .cursor
                    .is_none_or(|prev| prev.distance_squared(p) > 4.0)
                {
                    self.last_device = InputDevice::KeyboardMouse;
                }
                self.cursor = Some(p);
                if self.dragging {
                    if let Some(last) = self.last_cursor {
                        let d = p - last;
                        self.yaw += d.x * 0.005;
                        self.pitch = (self.pitch + d.y * 0.005).clamp(0.0, 1.3);
                    }
                    self.last_cursor = Some(p);
                }
                false
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.mouse_fire = false;
                false
            }
            WindowEvent::Focused(false) => {
                self.held.clear();
                self.touched = Buttons::NONE;
                self.touch_move = [0.0, 0.0];
                self.touch_aim = [0.0, 0.0];
                self.mouse_fire = false;
                self.dragging = false;
                false
            }
            _ => false,
        }
    }

    fn pressed(&mut self, code: KeyCode) {
        if Action::FreeLook.matches(&self.bindings, code) {
            self.free_look = !self.free_look;
            if !self.free_look {
                self.dragging = false;
            }
        } else if Action::ResetCamera.matches(&self.bindings, code) {
            self.pitch = 0.0;
            self.yaw = 0.0;
        } else if Action::FlyCamera.matches(&self.bindings, code) {
            self.flying = !self.flying;
        } else if Action::Map.matches(&self.bindings, code) {
            self.map_toggle = true;
        } else if Action::RadioNext.matches(&self.bindings, code) {
            self.radio_next = true;
        } else if Action::Pause.matches(&self.bindings, code) {
            self.paused = !self.paused;
        } else if Action::RepeatPager.matches(&self.bindings, code) {
            self.hud_repeat_pager = true;
        } else if Action::ShowArea.matches(&self.bindings, code) {
            self.hud_show_area = true;
        } else if Action::RepeatBrief.matches(&self.bindings, code) {
            self.hud_repeat_brief = true;
        } else if Action::ZoomIn.matches(&self.bindings, code) {
            self.follow.zoom(0.8);
        } else if Action::ZoomOut.matches(&self.bindings, code) {
            self.follow.zoom(1.25);
        }
    }

    fn any(&self, keys: &[KeyCode]) -> bool {
        keys.iter().any(|k| self.held.contains(k))
    }

    const UP: [KeyCode; 2] = [KeyCode::ArrowUp, KeyCode::KeyW];
    const DOWN: [KeyCode; 2] = [KeyCode::ArrowDown, KeyCode::KeyS];
    const LEFT: [KeyCode; 2] = [KeyCode::ArrowLeft, KeyCode::KeyA];
    const RIGHT: [KeyCode; 2] = [KeyCode::ArrowRight, KeyCode::KeyD];
    const SHIFT: [KeyCode; 2] = [KeyCode::ShiftLeft, KeyCode::ShiftRight];

    /// The player's buttons this tick. Nothing but the debug menu's while
    /// the camera flies.
    #[allow(dead_code)]
    pub fn input(&self) -> TickInput {
        self.input_for(PlayContext::default())
    }

    /// The player's full input for one tick, taking into account whether the
    /// player is on foot, driving a car, or driving a tank.
    pub fn input_for(&self, ctx: PlayContext) -> TickInput {
        if self.flying {
            return TickInput::new(self.queued);
        }
        let mut b = Buttons::NONE.with(Buttons::ALL_WEAPONS, self.any(&[KeyCode::NumpadMultiply]));
        for action in Action::SIM {
            b.set(action.layout().1, self.any(action.keys(&self.bindings)));
        }

        // In Modern controls, also allow `E` for Enter/Exit Car (unless bound elsewhere)
        // and Left Mouse Button for Fire.
        if !self.classic_controls {
            let e_used = self.bindings.values().any(|&k| k == KeyCode::KeyE);
            if !e_used && self.held.contains(&KeyCode::KeyE) {
                b.set(Buttons::ENTER, true);
            }
            if self.mouse_fire && (!ctx.driving || ctx.vehicle_aim) {
                b.set(Buttons::FIRE, true);
            }
        }

        let gp = self.gamepad;
        if gp.connected {
            b.set(Buttons::ENTER, b.contains(Buttons::ENTER) || gp.north);
            b.set(
                Buttons::SPECIAL,
                b.contains(Buttons::SPECIAL) || gp.east || gp.l3,
            );
            b.set(
                Buttons::WEAPON_PREV,
                b.contains(Buttons::WEAPON_PREV) || gp.lb,
            );
            b.set(
                Buttons::WEAPON_NEXT,
                b.contains(Buttons::WEAPON_NEXT) || (gp.rb && !ctx.driving),
            );
            if self.classic_controls {
                b.set(
                    Buttons::UP,
                    b.contains(Buttons::UP)
                        || gp.dpad_up
                        || gp.left_stick[1] < -0.35
                        || gp.right_trigger > 0.25,
                );
                b.set(
                    Buttons::DOWN,
                    b.contains(Buttons::DOWN)
                        || gp.dpad_down
                        || gp.left_stick[1] > 0.35
                        || gp.left_trigger > 0.25,
                );
                b.set(
                    Buttons::LEFT,
                    b.contains(Buttons::LEFT) || gp.dpad_left || gp.left_stick[0] < -0.35,
                );
                b.set(
                    Buttons::RIGHT,
                    b.contains(Buttons::RIGHT) || gp.dpad_right || gp.left_stick[0] > 0.35,
                );
                b.set(
                    Buttons::HANDBRAKE,
                    b.contains(Buttons::HANDBRAKE) || gp.south,
                );
                b.set(
                    Buttons::FIRE,
                    b.contains(Buttons::FIRE)
                        || gp.west
                        || (!ctx.driving && gp.right_trigger > 0.35),
                );
            } else if ctx.driving {
                // Modern driving: car-relative steering, RT accelerate, LT brake/reverse, A/RB handbrake.
                b.set(
                    Buttons::UP,
                    b.contains(Buttons::UP) || gp.right_trigger > 0.2,
                );
                b.set(
                    Buttons::DOWN,
                    b.contains(Buttons::DOWN) || gp.left_trigger > 0.2,
                );
                b.set(
                    Buttons::LEFT,
                    b.contains(Buttons::LEFT) || gp.left_stick[0] < -0.25 || gp.dpad_left,
                );
                b.set(
                    Buttons::RIGHT,
                    b.contains(Buttons::RIGHT) || gp.left_stick[0] > 0.25 || gp.dpad_right,
                );
                b.set(
                    Buttons::HANDBRAKE,
                    b.contains(Buttons::HANDBRAKE) || gp.south || gp.rb,
                );
                if ctx.vehicle_aim {
                    let r_len_sq = gp.right_stick[0] * gp.right_stick[0]
                        + gp.right_stick[1] * gp.right_stick[1];
                    b.set(
                        Buttons::FIRE,
                        b.contains(Buttons::FIRE) || gp.west || r_len_sq > 0.78 * 0.78,
                    );
                }
            } else {
                // Modern on-foot gamepad buttons.
                b.set(
                    Buttons::HANDBRAKE,
                    b.contains(Buttons::HANDBRAKE) || gp.south,
                );
                let r_len_sq =
                    gp.right_stick[0] * gp.right_stick[0] + gp.right_stick[1] * gp.right_stick[1];
                b.set(
                    Buttons::FIRE,
                    b.contains(Buttons::FIRE)
                        || gp.right_trigger > 0.35
                        || gp.west
                        || r_len_sq > 0.78 * 0.78,
                );
                b.set(
                    Buttons::WEAPON_PREV,
                    b.contains(Buttons::WEAPON_PREV) || gp.dpad_left,
                );
                b.set(
                    Buttons::WEAPON_NEXT,
                    b.contains(Buttons::WEAPON_NEXT) || gp.dpad_right,
                );
            }
        }

        // Mobile touch sticks when driving in modern mode: left stick steers left/right.
        if !self.classic_controls && ctx.driving {
            if self.touch_move[0] < -0.25 {
                b.set(Buttons::LEFT, true);
            } else if self.touch_move[0] > 0.25 {
                b.set(Buttons::RIGHT, true);
            }
            if ctx.vehicle_aim {
                let t_len_sq =
                    self.touch_aim[0] * self.touch_aim[0] + self.touch_aim[1] * self.touch_aim[1];
                if t_len_sq > 0.65 * 0.65 {
                    b.set(Buttons::FIRE, true);
                }
            }
        } else if !self.classic_controls && !ctx.driving {
            // On-foot mobile right stick auto-fires when pushed to the outer rim.
            let t_len_sq =
                self.touch_aim[0] * self.touch_aim[0] + self.touch_aim[1] * self.touch_aim[1];
            if t_len_sq > 0.65 * 0.65 {
                b.set(Buttons::FIRE, true);
            }
        }

        let b = Buttons(b.0 | self.queued.0 | self.touched.0);

        if self.classic_controls {
            return TickInput::new(b);
        }

        // Compute modern twin-stick movement & aim.
        let mut mx = 0.0f32;
        let mut my = 0.0f32;
        if !ctx.driving {
            // Keyboard world-space movement from Forward/Back/Left/Right bindings.
            let kx = f32::from(u8::from(self.any(Action::Right.keys(&self.bindings))))
                - f32::from(u8::from(self.any(Action::Left.keys(&self.bindings))));
            let ky = f32::from(u8::from(self.any(Action::Back.keys(&self.bindings))))
                - f32::from(u8::from(self.any(Action::Forward.keys(&self.bindings))));
            if kx != 0.0 || ky != 0.0 {
                let v = Vec2::new(kx, ky).normalize_or_zero();
                mx = v.x;
                my = v.y;
            }
            // Gamepad left stick overrides if deflected.
            if gp.connected && (gp.left_stick[0] != 0.0 || gp.left_stick[1] != 0.0) {
                mx = gp.left_stick[0];
                my = gp.left_stick[1];
            }
            // Touch left stick overrides if deflected.
            if self.touch_move[0].abs() > 0.05 || self.touch_move[1].abs() > 0.05 {
                mx = self.touch_move[0];
                my = self.touch_move[1];
            }
            // Rotate screen-space movement by free-look camera yaw if tilted/rotated.
            if (mx != 0.0 || my != 0.0) && self.yaw != 0.0 {
                let (s, c) = self.yaw.sin_cos();
                let rx = mx * c - my * s;
                let ry = mx * s + my * c;
                mx = rx;
                my = ry;
            }
        }

        // Aim angle: priority is touch right stick > gamepad right stick > mouse cursor (when KBM active).
        let mut aim_angle = None;
        if !ctx.driving || ctx.vehicle_aim {
            let touch_aim_sq =
                self.touch_aim[0] * self.touch_aim[0] + self.touch_aim[1] * self.touch_aim[1];
            let gp_aim_sq =
                gp.right_stick[0] * gp.right_stick[0] + gp.right_stick[1] * gp.right_stick[1];
            if touch_aim_sq > 0.2 * 0.2 {
                let (ax, ay) = self.rotate_by_yaw(self.touch_aim[0], self.touch_aim[1]);
                aim_angle = Some(vec_to_angle256(ax, ay));
            } else if gp.connected && gp_aim_sq > 0.22 * 0.22 {
                let (ax, ay) = self.rotate_by_yaw(gp.right_stick[0], gp.right_stick[1]);
                aim_angle = Some(vec_to_angle256(ax, ay));
            } else if self.last_device == InputDevice::KeyboardMouse && !self.dragging {
                aim_angle = self.mouse_aim_angle;
            }
        }

        let twin = TwinStick {
            move_x: (mx * 127.0).round().clamp(-127.0, 127.0) as i8,
            move_y: (my * 127.0).round().clamp(-127.0, 127.0) as i8,
            aim_angle,
        };
        TickInput::new(b).with_twin_stick(twin)
    }

    fn rotate_by_yaw(&self, x: f32, y: f32) -> (f32, f32) {
        if self.yaw == 0.0 {
            return (x, y);
        }
        let (s, c) = self.yaw.sin_cos();
        (x * c - y * s, x * s + y * c)
    }

    /// Screen-space reticle descriptor for the overlay, when aiming in Modern mode.
    pub fn reticle(&self, ctx: PlayContext, size: (u32, u32)) -> Option<Reticle> {
        if self.classic_controls || self.flying || (ctx.driving && !ctx.vehicle_aim) {
            return None;
        }
        let firing = self.mouse_fire
            || self.gamepad.right_trigger > 0.35
            || self.gamepad.west
            || (self.gamepad.right_stick[0].hypot(self.gamepad.right_stick[1]) > 0.78);
        if self.last_device == InputDevice::KeyboardMouse && !self.dragging {
            let cursor = self.cursor?;
            return Some(Reticle {
                pos: [cursor.x, cursor.y],
                firing,
            });
        }
        if self.last_device == InputDevice::Gamepad && self.gamepad.connected {
            let [rx, ry] = self.gamepad.right_stick;
            let len = rx.hypot(ry);
            if len > 0.22 {
                let cx = size.0 as f32 * 0.5;
                let cy = size.1 as f32 * 0.5;
                let radius = (size.0.min(size.1) as f32 * 0.14).clamp(64.0, 140.0);
                return Some(Reticle {
                    pos: [cx + (rx / len) * radius, cy + (ry / len) * radius],
                    firing,
                });
            }
        }
        None
    }

    /// Advance the camera by `dt` seconds, following `player` (the point
    /// to centre on, map pixels, and the simulation's zoom) unless flying.
    /// `ceiling` is the highest the eye may go in normal play.
    pub fn update(&mut self, dt: f32, player: Option<(Vec3, f32)>, ceiling: Option<f32>) {
        let (zoom, ceiling) = match player {
            Some((pos, zoom)) if !self.flying => {
                self.target = pos;
                (zoom, ceiling.filter(|_| !self.free_look))
            }
            _ => {
                self.fly(dt);
                (1.0, None)
            }
        };
        self.follow
            .update(self.target, zoom, ceiling, dt, MIN_EYE_Z);
    }

    fn fly(&mut self, dt: f32) {
        let axis = |neg: [KeyCode; 2], pos: [KeyCode; 2]| {
            f32::from(u8::from(self.any(&pos))) - f32::from(u8::from(self.any(&neg)))
        };
        let x = axis(Self::LEFT, Self::RIGHT);
        let y = axis(Self::UP, Self::DOWN);
        let fast = self.any(&Self::SHIFT);
        // Pan speed follows the zoom, so the screen moves at a steady rate.
        let speed = self.follow.height * if fast { 3.0 } else { 1.0 };
        let dir = Vec2::new(x, y).normalize_or_zero();
        // Screen directions turn with the free-look heading.
        let (s, c) = self.yaw.sin_cos();
        let world = Vec2::new(dir.x * c - dir.y * s, dir.x * s + dir.y * c);
        self.target += Vec3::new(world.x, world.y, 0.0) * speed * dt;
        let max = 256.0 * PX;
        self.target.x = self.target.x.clamp(0.0, max);
        self.target.y = self.target.y.clamp(0.0, max);
    }

    pub fn camera(&self) -> Camera {
        let mut cam = self.follow.camera();
        if self.free_look || self.pitch != 0.0 || self.yaw != 0.0 {
            // Orbit: keep looking at the target from the same distance.
            let dist = cam.eye.z - self.target.z;
            cam.pitch = self.pitch;
            cam.yaw = self.yaw;
            let back = Vec2::new(self.yaw.sin(), -self.yaw.cos()) * -(dist * self.pitch.sin());
            cam.eye = Vec3::new(
                self.target.x + back.x,
                self.target.y + back.y,
                self.target.z + dist * self.pitch.cos(),
            )
            .max(Vec3::new(f32::MIN, f32::MIN, MIN_EYE_Z));
        }
        cam
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remapped_fire_replaces_the_default_and_preserves_touch_input() {
        let mut controls = Controls::new(Vec3::ZERO);
        controls.bindings.insert(Action::Fire, KeyCode::KeyG);
        controls.held.insert(KeyCode::ControlLeft);
        assert!(!controls.input().held(Buttons::FIRE));
        controls.held.insert(KeyCode::KeyG);
        assert!(controls.input().held(Buttons::FIRE));
        controls.held.clear();
        controls.touch(Buttons::FIRE, true);
        assert!(controls.input().held(Buttons::FIRE));
    }

    #[test]
    fn map_hotkey_and_presets_work() {
        let mut controls = Controls::new(Vec3::ZERO);
        controls.pressed(KeyCode::KeyM);
        assert!(controls.take_map_toggle());
        assert!(!controls.take_map_toggle());

        // Rebind Map to N and verify M no longer triggers it.
        assign_binding(&mut controls.bindings, Action::Map, KeyCode::KeyN).unwrap();
        controls.pressed(KeyCode::KeyM);
        assert!(!controls.take_map_toggle());
        controls.pressed(KeyCode::KeyN);
        assert!(controls.take_map_toggle());

        // Presets populate valid non-conflicting bindings.
        for preset in ControlPreset::ALL {
            let b = preset.bindings();
            assert!(!Action::Forward.label_for(&b).is_empty());
        }
        assert!(assign_binding(&mut controls.bindings, Action::Fire, KeyCode::Escape).is_err());
    }

    #[test]
    fn a_menu_press_is_held_until_a_tick_has_run() {
        let mut c = Controls::new(Vec3::ZERO);
        assert!(!c.input().held(Buttons::ALL_WEAPONS));
        c.tap(Buttons::ALL_WEAPONS);
        assert!(c.tapped(Buttons::ALL_WEAPONS));
        assert!(c.input().held(Buttons::ALL_WEAPONS));
        // Flying, the keys are not the player's, but the menu's still are.
        c.flying = true;
        assert!(c.input().held(Buttons::ALL_WEAPONS));
        c.ticked();
        assert!(!c.input().held(Buttons::ALL_WEAPONS));
    }

    #[test]
    fn a_touched_button_is_held_until_the_finger_lifts() {
        let mut c = Controls::new(Vec3::ZERO);
        let up = touch_button("up").unwrap();
        let fire = touch_button("fire").unwrap();
        c.touch(up, true);
        c.touch(fire, true);
        assert!(c.input().held(Buttons::UP) && c.input().held(Buttons::FIRE));
        // Ticks do not release it, unlike a menu press.
        c.ticked();
        assert!(c.input().held(Buttons::UP));
        c.touch(up, false);
        assert!(!c.input().held(Buttons::UP) && c.input().held(Buttons::FIRE));
        assert_eq!(touch_button("jump"), Some(Buttons::HANDBRAKE));
        assert_eq!(touch_button("nope"), None);
    }

    #[test]
    fn modern_and_classic_controls_produce_expected_inputs() {
        let mut c = Controls::new(Vec3::ZERO);
        // Classic controls never emit TwinStick data.
        c.classic_controls = true;
        c.held.insert(KeyCode::KeyW);
        let classic = c.input_for(PlayContext::default());
        assert!(classic.held(Buttons::UP));
        assert!(classic.twin_stick.is_none());

        // Modern controls on foot emit world-space movement and mouse aim + LMB fire.
        c.classic_controls = false;
        c.mouse_fire = true;
        c.mouse_aim_angle = Some(64);
        let modern = c.input_for(PlayContext::default());
        assert!(modern.held(Buttons::FIRE));
        let ts = modern.twin_stick.unwrap();
        assert_eq!(ts.move_x, 0);
        assert_eq!(ts.move_y, -127);
        assert_eq!(ts.aim_angle, Some(64));

        // Only a tank or an enabled drive-by accepts mouse fire in a vehicle.
        for vehicle_aim in [false, true] {
            let input = c.input_for(PlayContext {
                driving: true,
                vehicle_aim,
            });
            assert_eq!(input.held(Buttons::FIRE), vehicle_aim);
            assert_eq!(
                input.twin_stick.unwrap().aim_angle,
                vehicle_aim.then_some(64)
            );
        }

        // Modern driving with gamepad: RT gas, left stick X steers, no on-foot move vector.
        c.held.clear();
        c.mouse_fire = false;
        c.set_gamepad(GamepadState {
            connected: true,
            left_stick: [-0.8, 0.0],
            right_trigger: 0.9,
            south: true,
            ..Default::default()
        });
        let drive = c.input_for(PlayContext {
            driving: true,
            vehicle_aim: false,
        });
        assert!(drive.held(Buttons::UP));
        assert!(drive.held(Buttons::LEFT));
        assert!(drive.held(Buttons::HANDBRAKE));
        assert!(!drive.held(Buttons::FIRE));
        assert_eq!(drive.twin_stick.unwrap().aim_angle, None);

        // Tank driving with gamepad right stick aims turret and auto-fires past rim.
        c.set_gamepad(GamepadState {
            connected: true,
            right_stick: [1.0, 0.0],
            right_trigger: 0.9,
            ..Default::default()
        });
        let tank = c.input_for(PlayContext {
            driving: true,
            vehicle_aim: true,
        });
        assert!(tank.held(Buttons::UP));
        assert!(tank.held(Buttons::FIRE));
        assert_eq!(tank.twin_stick.unwrap().aim_angle, Some(64));
    }
}
