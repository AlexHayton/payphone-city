//! The on-screen touch controls for hosts without a web page to draw them
//! (Android). A port of the page's `#touch` overlay
//! (`crates/ppc-web/index.html`): the same buttons, sizes, places and icons,
//! sending the same presses ([`crate::controls::touch_button`]) and stick
//! movements ([`crate::controls::Controls::touch_stick`]).
//!
//! - [`layout`]: where each control goes for a screen and what the player is
//!   doing (on foot, in a car or tank; Classic Controls or not). Sizes follow
//!   the page's CSS `clamp()`s, in points (CSS pixels, Android dp).
//! - [`TouchPad`]: which finger holds which control, and the sticks' state.
//!   A finger that goes down on a control keeps it until lifted, even if it
//!   slides off, as the page's pointer capture does.
//! - [`draw`]: paints the controls with egui.
//!
//! The page's Full screen button has no counterpart: the app is always
//! fullscreen.

use std::collections::HashMap;

use egui::epaint::{CubicBezierShape, PathShape, PathStroke};
use egui::{Color32, CornerRadius, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use ppc_sim::input::Buttons;

/// What the player is doing, which decides the controls shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Foot,
    Car,
    Tank,
}

/// The game's side of the layout.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Context {
    /// The Classic Controls option: a D-pad and four buttons.
    pub classic: bool,
    pub mode: Mode,
    /// There is another weapon to change to.
    pub weapon_choice: bool,
    /// Where the HUD wants the Map and weapon buttons, as a fraction of the
    /// screen's height ([`Layout::hud_row`] tells it how tall they are).
    pub hud_row_top: f32,
}

/// The screen in points, and the edges the system draws over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub width: f32,
    pub height: f32,
    /// Left, top, right, bottom.
    pub insets: [f32; 4],
}

/// One on-screen control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Id {
    Pause,
    Map,
    GunPrev,
    GunNext,
    // Classic.
    Up,
    Down,
    Left,
    Right,
    Special,
    Enter,
    Jump,
    Fire,
    // Modern.
    MoveStick,
    Wheel,
    AimStick,
    MiniSpecial,
    MiniJump,
    MiniEnter,
    Handbrake,
    Brake,
    Gas,
}

/// What a control does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Held while a finger is on it: the page's `data-key`.
    Key(&'static str),
    /// A thumbstick; `right` is the aim stick.
    Stick {
        right: bool,
    },
    /// Tapped: down and up on the control.
    Pause,
    Map,
}

impl Id {
    pub fn action(self) -> Action {
        use Id::*;
        match self {
            Pause => Action::Pause,
            Map => Action::Map,
            GunPrev => Action::Key("prev"),
            GunNext => Action::Key("next"),
            Up | Gas => Action::Key("up"),
            Down | Brake => Action::Key("down"),
            Left => Action::Key("left"),
            Right => Action::Key("right"),
            Special | MiniSpecial => Action::Key("special"),
            Enter | MiniEnter => Action::Key("enter"),
            Jump | MiniJump | Handbrake => Action::Key("jump"),
            Fire => Action::Key("fire"),
            MoveStick | Wheel => Action::Stick { right: false },
            AimStick => Action::Stick { right: true },
        }
    }
}

/// A control's outline, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outline {
    Circle { centre: Pos2, radius: f32 },
    Rounded { rect: Rect, radius: f32 },
}

impl Outline {
    fn circle(rect: Rect) -> Self {
        Outline::Circle {
            centre: rect.center(),
            radius: rect.width().min(rect.height()) * 0.5,
        }
    }

    pub fn rect(&self) -> Rect {
        match *self {
            Outline::Circle { centre, radius } => {
                Rect::from_center_size(centre, Vec2::splat(radius * 2.0))
            }
            Outline::Rounded { rect, .. } => rect,
        }
    }

    /// Whether `p` is inside, or within `slop` of the edge.
    pub fn contains(&self, p: Pos2, slop: f32) -> bool {
        match *self {
            Outline::Circle { centre, radius } => p.distance(centre) <= radius + slop,
            Outline::Rounded { rect, radius } => {
                let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
                let inner = rect.shrink(r);
                let dx = (inner.min.x - p.x).max(p.x - inner.max.x).max(0.0);
                let dy = (inner.min.y - p.y).max(p.y - inner.max.y).max(0.0);
                (dx * dx + dy * dy).sqrt() <= r + slop
            }
        }
    }
}

/// A control in its place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Control {
    pub id: Id,
    pub outline: Outline,
    /// Taken touches this far outside the outline (the small Pause button).
    pub slop: f32,
}

/// Every control shown, and what the HUD needs to know about them.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub controls: Vec<Control>,
    /// The share of the screen's height the bottom controls cover: mission
    /// briefs are drawn above it.
    pub brief_inset: f32,
    /// The Map and weapon buttons, as fractions of the screen's height: the
    /// highest their top may be, and their height.
    pub hud_row: [f32; 2],
}

impl Layout {
    pub fn get(&self, id: Id) -> Option<&Control> {
        self.controls.iter().find(|c| c.id == id)
    }

    /// The control under `p`, if any. Later controls are on top.
    pub fn hit(&self, p: Pos2) -> Option<&Control> {
        self.controls
            .iter()
            .rev()
            .find(|c| c.outline.contains(p, c.slop))
    }
}

/// The page's CSS `clamp(min, value, max)`.
fn clamp(min: f32, value: f32, max: f32) -> f32 {
    value.min(max).max(min)
}

/// The page's gaps and padding.
const EDGE: f32 = 12.0;
const GAP: f32 = 8.0;
const COLUMN_GAP: f32 = 10.0;

/// Place the controls for `screen` and `ctx`, as the page's CSS does.
pub fn layout(screen: Screen, ctx: Context) -> Layout {
    let (w, h) = (screen.width.max(1.0), screen.height.max(1.0));
    let (vw, vh) = (w / 100.0, h / 100.0);
    let [il, it, ir, ib] = screen.insets;
    let left = EDGE.max(il);
    let right = w - EDGE.max(ir);
    let bottom = h - EDGE.max(ib);
    let landscape = w >= h;
    let mut controls = Vec::new();
    let mut push = |id, outline| {
        controls.push(Control {
            id,
            outline,
            slop: 0.0,
        });
    };

    // The bottom row: the page's `#touch` bar.
    let content_height = if ctx.classic {
        let key = clamp(48.0, (13.0 * vw).min(15.0 * vh), 66.0);
        let step = key + GAP;
        let pad_top = bottom - (3.0 * key + 2.0 * GAP);
        let at = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), Vec2::splat(key));
        let rounded = |rect| Outline::Rounded { rect, radius: 14.0 };
        push(Id::Up, rounded(at(left + step, pad_top)));
        push(Id::Left, rounded(at(left, pad_top + step)));
        push(Id::Right, rounded(at(left + 2.0 * step, pad_top + step)));
        push(Id::Down, rounded(at(left + step, pad_top + 2.0 * step)));
        let acts_left = right - (2.0 * key + GAP);
        let acts_top = bottom - (2.0 * key + GAP);
        push(Id::Special, Outline::circle(at(acts_left, acts_top)));
        push(Id::Enter, Outline::circle(at(acts_left + step, acts_top)));
        push(Id::Jump, Outline::circle(at(acts_left, acts_top + step)));
        push(
            Id::Fire,
            Outline::circle(at(acts_left + step, acts_top + step)),
        );
        3.0 * key + 2.0 * GAP
    } else {
        let stick = clamp(120.0, 28.0 * vw, 152.0);
        let left_stick = Rect::from_min_size(pos2(left, bottom - stick), Vec2::splat(stick));
        let left_id = if ctx.mode == Mode::Car {
            Id::Wheel
        } else {
            Id::MoveStick
        };
        push(left_id, Outline::circle(left_stick));

        // The tank row: pedals in a car or tank, the aim stick on foot or in
        // a tank. Stacked (pedals below), or side by side on a short screen.
        let pedals = ctx.mode != Mode::Foot;
        let aim = ctx.mode != Mode::Car;
        let short = landscape && h <= 520.0;
        let pedal = if ctx.mode == Mode::Tank && short {
            clamp(52.0, (15.0 * vw).min(21.0 * vh), 76.0)
        } else {
            clamp(52.0, 15.0 * vw, 76.0)
        };
        let gas_height = clamp(78.0, 20.0 * vw, 102.0);
        let mut row_right = right;
        let mut row_top = bottom;
        if pedals {
            let pedals_left = right - (3.0 * pedal + 2.0 * COLUMN_GAP);
            let square = |i: f32| {
                Rect::from_min_size(
                    pos2(pedals_left + i * (pedal + COLUMN_GAP), bottom - pedal),
                    Vec2::splat(pedal),
                )
            };
            let rounded = |rect| Outline::Rounded { rect, radius: 16.0 };
            push(Id::Handbrake, rounded(square(0.0)));
            push(Id::Brake, rounded(square(1.0)));
            let gas = Rect::from_min_size(
                pos2(
                    pedals_left + 2.0 * (pedal + COLUMN_GAP),
                    bottom - gas_height,
                ),
                vec2(pedal, gas_height),
            );
            push(Id::Gas, rounded(gas));
            if short {
                row_right = pedals_left - COLUMN_GAP;
            } else {
                row_top = bottom - gas_height - COLUMN_GAP;
            }
        }
        let mut tank_row_top = if pedals { bottom - gas_height } else { bottom };
        if aim {
            let stick_bottom = if pedals && !short { row_top } else { bottom };
            let rect = Rect::from_min_size(
                pos2(row_right - stick, stick_bottom - stick),
                Vec2::splat(stick),
            );
            push(Id::AimStick, Outline::circle(rect));
            tank_row_top = tank_row_top.min(rect.min.y);
        }

        // The small buttons above it, right-aligned.
        let mini = clamp(48.0, (16.0 * vw).min(84.5 * vh - 225.0), 78.0);
        let mini_top = tank_row_top - COLUMN_GAP - mini;
        let mut minis = vec![Id::MiniSpecial];
        if ctx.mode != Mode::Car {
            minis.push(Id::MiniJump);
        }
        minis.push(Id::MiniEnter);
        let mut x = right - minis.len() as f32 * mini - (minis.len() - 1) as f32 * GAP;
        for id in minis {
            push(
                id,
                Outline::circle(Rect::from_min_size(pos2(x, mini_top), Vec2::splat(mini))),
            );
            x += mini + GAP;
        }
        (bottom - mini_top).max(stick)
    };
    let bar_height = content_height + EDGE + (h - bottom);

    // Pause, just under the score.
    let pause = clamp(38.0, (10.0 * vw).min(14.0 * vh), 51.0);
    let pause_top = if landscape { 0.155 * h } else { 0.13 * h };
    controls.push(Control {
        id: Id::Pause,
        outline: Outline::circle(Rect::from_min_size(
            pos2(w - EDGE - pause, pause_top),
            Vec2::splat(pause),
        )),
        slop: 5.0,
    });

    // Map, and the weapon buttons when there is a choice (not at the wheel
    // with the modern controls), under the HUD's weapon icon.
    let small = clamp(46.0, 12.2 * vw, 50.0);
    let guns = ctx.weapon_choice && !(ctx.mode == Mode::Car && !ctx.classic);
    let across = h <= 355.0 || (ctx.classic && h <= 430.0);
    let row_left = EDGE.max(il);
    let row_top = ctx.hud_row_top * h;
    let rounded = |x: f32, y: f32| Outline::Rounded {
        rect: Rect::from_min_size(pos2(x, y), Vec2::splat(small)),
        radius: 12.0,
    };
    let mut push = |id, outline| {
        controls.push(Control {
            id,
            outline,
            slop: 0.0,
        });
    };
    push(Id::Map, rounded(row_left, row_top));
    let row_height = if guns {
        let (x, y) = if across {
            (row_left + small + GAP, row_top)
        } else {
            (row_left, row_top + small + GAP)
        };
        push(Id::GunPrev, rounded(x, y));
        push(Id::GunNext, rounded(x + small + GAP, y));
        if across { small } else { 2.0 * small + GAP }
    } else {
        small
    };

    Layout {
        controls,
        brief_inset: (bar_height / h).clamp(0.0, 1.0),
        hud_row: [EDGE.max(it) / h, row_height / h],
    }
}

/// What the controls asked of the game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Output {
    /// An on-screen button went down or up.
    Button(Buttons, bool),
    /// A stick moved: `right` is the aim stick; `-1..=1`, +y down.
    Stick {
        right: bool,
        x: f32,
        y: f32,
    },
    Pause,
    Map,
}

/// A finger's stage, as winit reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

/// The aim stick fires past this share of its reach.
pub const FIRE_REACH: f32 = 0.65;
/// How far a stick's knob travels, as a share of the stick's width.
const STICK_REACH: f32 = 0.36;

/// Which finger holds which control, and where the sticks are.
#[derive(Debug, Default)]
pub struct TouchPad {
    fingers: HashMap<u64, Id>,
    /// Each stick's offset, `-1..=1`, while a finger holds it.
    sticks: HashMap<Id, Vec2>,
    /// A finger has touched the screen: the controls show from then on.
    pub seen: bool,
}

impl TouchPad {
    /// Whether `id` is held down.
    pub fn held(&self, id: Id) -> bool {
        self.fingers.values().any(|&held| held == id)
    }

    /// A held stick's offset.
    pub fn stick(&self, id: Id) -> Option<Vec2> {
        self.sticks.get(&id).copied()
    }

    /// Handle one finger. Returns what it did, and whether the controls took
    /// it (if not, it belongs to whatever is under the controls).
    pub fn touch(
        &mut self,
        layout: &Layout,
        finger: u64,
        phase: Phase,
        p: Pos2,
    ) -> (Vec<Output>, bool) {
        let mut out = Vec::new();
        match phase {
            Phase::Started => {
                self.seen = true;
                let Some(control) = layout.hit(p) else {
                    return (out, false);
                };
                // A second finger on a held control changes nothing.
                if self.held(control.id) {
                    return (out, true);
                }
                self.fingers.insert(finger, control.id);
                match control.id.action() {
                    Action::Key(key) => {
                        if let Some(b) = crate::controls::touch_button(key) {
                            out.push(Output::Button(b, true));
                        }
                    }
                    Action::Stick { right } => {
                        out.push(self.move_stick(control, right, p));
                    }
                    Action::Pause | Action::Map => {}
                }
                (out, true)
            }
            Phase::Moved => {
                let Some(&id) = self.fingers.get(&finger) else {
                    return (out, false);
                };
                if let Action::Stick { right } = id.action()
                    && let Some(control) = layout.get(id)
                {
                    out.push(self.move_stick(control, right, p));
                }
                (out, true)
            }
            Phase::Ended | Phase::Cancelled => {
                let Some(id) = self.fingers.remove(&finger) else {
                    return (out, false);
                };
                let inside = layout
                    .get(id)
                    .is_some_and(|c| c.outline.contains(p, c.slop));
                match id.action() {
                    Action::Pause if phase == Phase::Ended && inside => out.push(Output::Pause),
                    Action::Map if phase == Phase::Ended && inside => out.push(Output::Map),
                    _ => out.extend(release(id, &mut self.sticks)),
                }
                (out, true)
            }
        }
    }

    /// Let go of every control no longer in `layout` (the player got into a
    /// car, say), as the page does when a held button is hidden.
    pub fn sync(&mut self, layout: &Layout) -> Vec<Output> {
        let gone: Vec<u64> = self
            .fingers
            .iter()
            .filter(|(_, id)| layout.get(**id).is_none())
            .map(|(&f, _)| f)
            .collect();
        let mut out = Vec::new();
        for f in gone {
            if let Some(id) = self.fingers.remove(&f) {
                out.extend(release(id, &mut self.sticks));
            }
        }
        out
    }

    /// Let go of everything (the controls were hidden).
    pub fn release_all(&mut self) -> Vec<Output> {
        let mut out = Vec::new();
        for (_, id) in std::mem::take(&mut self.fingers) {
            out.extend(release(id, &mut self.sticks));
        }
        out
    }

    fn move_stick(&mut self, control: &Control, right: bool, p: Pos2) -> Output {
        let rect = control.outline.rect();
        let v = stick_offset(rect.center(), rect.width(), p);
        self.sticks.insert(control.id, v);
        Output::Stick {
            right,
            x: v.x,
            y: v.y,
        }
    }
}

fn release(id: Id, sticks: &mut HashMap<Id, Vec2>) -> Option<Output> {
    match id.action() {
        Action::Key(key) => crate::controls::touch_button(key).map(|b| Output::Button(b, false)),
        Action::Stick { right } => {
            sticks.remove(&id);
            Some(Output::Stick {
                right,
                x: 0.0,
                y: 0.0,
            })
        }
        Action::Pause | Action::Map => None,
    }
}

/// A finger at `p` on a stick `width` across centred on `centre`: the
/// knob's offset, `-1..=1` on each axis, limited to the stick's reach.
pub fn stick_offset(centre: Pos2, width: f32, p: Pos2) -> Vec2 {
    let reach = width * STICK_REACH;
    if reach <= 0.0 {
        return Vec2::ZERO;
    }
    let mut d = p - centre;
    let dist = d.length();
    if dist > reach {
        d *= reach / dist;
    }
    d / reach
}

/// The touch controls as the app keeps them: the pad, what the game last
/// said about the player, and this frame's layout.
#[derive(Debug, Default)]
pub struct TouchUi {
    pub pad: TouchPad,
    pub ctx: Context,
    /// A chapter is being played, with no menu over it: the page's
    /// `data-playing`. The controls show only then.
    pub playing: bool,
    /// A gamepad was the last thing used: the controls hide until the next
    /// touch, as the page's do (`data-pad`).
    pub pad_in_use: bool,
    /// The edges the system draws over, in points.
    pub insets: [f32; 4],
    layout: Option<Layout>,
}

// The web page draws its own controls: there, nothing makes a `TouchUi`.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl TouchUi {
    pub fn new() -> Self {
        Self::default()
    }

    /// This frame's layout, if the controls are showing.
    pub fn layout(&self) -> Option<&Layout> {
        self.layout.as_ref()
    }

    /// Lay the controls out for a `width` x `height` pixel screen at `scale`
    /// pixels per point. Returns the presses to undo for controls that
    /// went away.
    pub fn update(&mut self, width: u32, height: u32, scale: f32) -> Vec<Output> {
        if !self.playing || self.pad_in_use {
            self.layout = None;
            return self.pad.release_all();
        }
        let scale = scale.max(0.1);
        let screen = Screen {
            width: width as f32 / scale,
            height: height as f32 / scale,
            insets: self.insets,
        };
        let layout = layout(screen, self.ctx);
        let out = self.pad.sync(&layout);
        self.layout = Some(layout);
        out
    }

    /// A finger at `p` (pixels) at `scale` pixels per point. `None` if the
    /// controls are hidden or did not take it.
    pub fn touch(&mut self, finger: u64, phase: Phase, p: Pos2, scale: f32) -> Option<Vec<Output>> {
        let layout = self.layout.as_ref()?;
        let scale = scale.max(0.1);
        let p = pos2(p.x / scale, p.y / scale);
        let (out, took) = self.pad.touch(layout, finger, phase, p);
        took.then_some(out)
    }

    /// The share of the screen the bottom controls cover, and the Map and
    /// weapon row ([`Layout::hud_row`]); zeros while hidden.
    pub fn hud(&self) -> (f32, [f32; 2]) {
        self.layout
            .as_ref()
            .map_or((0.0, [0.0; 2]), |l| (l.brief_inset, l.hud_row))
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

const BUTTON_FILL: Color32 = Color32::from_rgba_unmultiplied_const(20, 22, 28, 115);
const BUTTON_EDGE: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 71);
const PRESSED_FILL: Color32 = Color32::from_rgba_unmultiplied_const(242, 193, 78, 166);
const PEDAL_PRESSED_FILL: Color32 = Color32::from_rgba_unmultiplied_const(242, 193, 78, 191);
const GAS_FILL: Color32 = Color32::from_rgba_unmultiplied_const(74, 180, 108, 107);
const BRAKE_FILL: Color32 = Color32::from_rgba_unmultiplied_const(220, 82, 74, 107);
const STICK_FILL: Color32 = Color32::from_rgba_unmultiplied_const(20, 22, 28, 97);
const STICK_EDGE: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 61);
const KNOB_FILL: Color32 = Color32::from_rgba_unmultiplied_const(242, 193, 78, 140);
const KNOB_EDGE: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 140);
const FIRING: Color32 = Color32::from_rgba_unmultiplied_const(255, 120, 70, 217);
const ICON: Color32 = Color32::WHITE;
const ICON_PRESSED: Color32 = Color32::from_rgb(17, 17, 17);
const ICON_SHADOW: Color32 = Color32::from_rgba_unmultiplied_const(0, 0, 0, 150);

/// Paint the controls in `layout`, as held in `pad`, for a player `mode`.
pub fn draw(painter: &egui::Painter, layout: &Layout, pad: &TouchPad, mode: Mode) {
    for c in &layout.controls {
        match c.id {
            Id::MoveStick | Id::AimStick => draw_stick(painter, c, pad),
            Id::Wheel => draw_wheel(painter, c, pad),
            _ => draw_button(painter, c, pad.held(c.id), mode),
        }
    }
}

fn draw_button(painter: &egui::Painter, c: &Control, pressed: bool, mode: Mode) {
    let fill = match (c.id, pressed) {
        (Id::Gas | Id::Brake | Id::Handbrake, true) => PEDAL_PRESSED_FILL,
        (_, true) => PRESSED_FILL,
        (Id::Gas, false) => GAS_FILL,
        (Id::Brake, false) => BRAKE_FILL,
        _ => BUTTON_FILL,
    };
    let edge = Stroke::new(1.0, BUTTON_EDGE);
    match c.outline {
        Outline::Circle { centre, radius } => {
            painter.circle(centre, radius, fill, edge);
        }
        Outline::Rounded { rect, radius } => {
            painter.rect(
                rect,
                CornerRadius::same(radius.round() as u8),
                fill,
                edge,
                egui::StrokeKind::Inside,
            );
        }
    }
    let rect = c.outline.rect();
    let (icon, share, turn) = match c.id {
        Id::Pause => (Icon::Pause, 0.6, 0),
        Id::Map => (Icon::Map, 0.6, 0),
        Id::GunPrev => (Icon::GunPrev, 0.7, 0),
        Id::GunNext => (Icon::GunNext, 0.7, 0),
        Id::Up => (Icon::Arrow, 0.6, 0),
        Id::Right => (Icon::Arrow, 0.6, 1),
        Id::Down => (Icon::Arrow, 0.6, 2),
        Id::Left => (Icon::Arrow, 0.6, 3),
        Id::Special | Id::MiniSpecial => (Icon::Horn, 0.6, 0),
        Id::Enter | Id::MiniEnter if mode == Mode::Foot => (Icon::CarIn, 0.6, 0),
        Id::Enter | Id::MiniEnter => (Icon::CarOut, 0.6, 0),
        Id::Jump | Id::MiniJump => (Icon::Jump, 0.6, 0),
        Id::Fire => (Icon::Aim, 0.6, 0),
        Id::Handbrake => (Icon::Drift, 0.6, 0),
        Id::Brake => (Icon::Brake, 0.6, 0),
        Id::Gas => (Icon::Gas, 0.54, 0),
        Id::MoveStick | Id::Wheel | Id::AimStick => return,
    };
    // The icon is square, `share` of the button's shorter side.
    let side = rect.width().min(rect.height()) * share;
    let at = Rect::from_center_size(rect.center(), Vec2::splat(side));
    let colour = if pressed { ICON_PRESSED } else { ICON };
    paint_icon(painter, icon, at, turn, colour, !pressed);
}

fn draw_stick(painter: &egui::Painter, c: &Control, pad: &TouchPad) {
    let Outline::Circle { centre, radius } = c.outline else {
        return;
    };
    let offset = pad.stick(c.id).unwrap_or(Vec2::ZERO);
    let firing = c.id == Id::AimStick && offset.length() > FIRE_REACH;
    let edge = if firing { FIRING } else { STICK_EDGE };
    painter.circle(centre, radius, STICK_FILL, Stroke::new(2.0, edge));
    if firing {
        painter.circle_stroke(
            centre,
            radius - 6.0,
            Stroke::new(8.0, Color32::from_rgba_unmultiplied(255, 120, 70, 50)),
        );
    }
    let reach = radius * 2.0 * STICK_REACH;
    let knob_centre = centre + offset * reach;
    // The page's knob: inset 27%, so 46% of the stick across.
    let knob = radius * 0.46;
    painter.circle_filled(
        knob_centre + vec2(0.0, 4.0),
        knob + 2.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 70),
    );
    let fill = if firing { FIRING } else { KNOB_FILL };
    painter.circle(knob_centre, knob, fill, Stroke::new(2.0, KNOB_EDGE));
    let icon = if c.id == Id::AimStick {
        Icon::Aim
    } else {
        Icon::Move
    };
    let side = knob * 2.0 * 0.6;
    paint_icon(
        painter,
        icon,
        Rect::from_center_size(knob_centre, Vec2::splat(side)),
        0,
        ICON,
        true,
    );
}

/// The page's steering wheel: a rim, three spokes, a brass hub and a gold
/// mark at the top, turned up to a quarter either way with the stick.
fn draw_wheel(painter: &egui::Painter, c: &Control, pad: &TouchPad) {
    let Outline::Circle { centre, radius } = c.outline else {
        return;
    };
    painter.circle(centre, radius, STICK_FILL, Stroke::new(2.0, STICK_EDGE));
    let turn = pad.stick(c.id).map_or(0.0, |v| v.x) * std::f32::consts::FRAC_PI_2;
    // The wheel's art is 100 units across, drawn at 92% of the stick.
    let unit = radius * 2.0 * 0.92 / 100.0;
    let (sin, cos) = turn.sin_cos();
    let at = |x: f32, y: f32| {
        let (dx, dy) = ((x - 50.0) * unit, (y - 50.0) * unit);
        centre + vec2(dx * cos - dy * sin, dx * sin + dy * cos)
    };
    let rim = Stroke::new(
        8.0 * unit,
        Color32::from_rgba_unmultiplied(255, 255, 255, 184),
    );
    painter.circle_stroke(centre, 43.0 * unit, rim);
    painter.add(Shape::line(
        vec![at(8.0, 42.0), at(50.0, 50.0), at(92.0, 42.0)],
        rim,
    ));
    painter.line_segment([at(50.0, 50.0), at(50.0, 93.0)], rim);
    painter.circle_filled(centre, 12.0 * unit, Color32::from_rgb(0xb8, 0x9a, 0x54));
    painter.line_segment(
        [at(50.0, 4.0), at(50.0, 11.0)],
        Stroke::new(6.0 * unit, Color32::from_rgb(0xf2, 0xc1, 0x4e)),
    );
}

/// The page's touch icons (`<symbol>`s), drawn on a 24-unit square.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Pause,
    Map,
    GunPrev,
    GunNext,
    Arrow,
    Move,
    Aim,
    Horn,
    CarIn,
    CarOut,
    Jump,
    Drift,
    Brake,
    Gas,
}

/// One stroke or fill of an icon, in the 24-unit square.
enum Mark {
    /// An open polyline, with a stroke width in units.
    Line(Vec<[f32; 2]>, f32),
    /// A closed outline.
    Loop(Vec<[f32; 2]>, f32),
    /// A filled convex polygon.
    Fill(Vec<[f32; 2]>),
    /// A circle's outline: centre, radius.
    Ring([f32; 2], f32),
    /// A filled circle.
    Dot([f32; 2], f32),
    /// A cubic curve: start, two control points, end.
    Curve([[f32; 2]; 4], f32),
}

/// Points along a circular arc, from `start` to `end` radians (0 = +x, y down).
fn arc(c: [f32; 2], r: f32, start: f32, end: f32) -> Vec<[f32; 2]> {
    const STEPS: usize = 8;
    (0..=STEPS)
        .map(|i| {
            let a = start + (end - start) * i as f32 / STEPS as f32;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// A rectangle with rounded corners as one closed outline.
fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<[f32; 2]> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let mut p = Vec::new();
    p.extend(arc([x + w - r, y + r], r, -FRAC_PI_2, 0.0));
    p.extend(arc([x + w - r, y + h - r], r, 0.0, FRAC_PI_2));
    p.extend(arc([x + r, y + h - r], r, FRAC_PI_2, PI));
    p.extend(arc([x + r, y + r], r, PI, PI + FRAC_PI_2));
    p
}

fn pistol(dx: f32) -> Vec<Mark> {
    let s = |pts: &[[f32; 2]]| pts.iter().map(|p| [p[0] + dx, p[1]]).collect::<Vec<_>>();
    vec![
        // The page fills one concave outline; here, the barrel and the grip.
        Mark::Fill(s(&[
            [1.5, 7.0],
            [16.0, 7.0],
            [16.0, 11.0],
            [9.8, 11.0],
            [7.0, 12.0],
            [3.3, 11.2],
            [1.5, 10.0],
        ])),
        Mark::Fill(s(&[[3.3, 11.2], [7.0, 12.0], [6.0, 17.5], [2.0, 17.5]])),
        Mark::Line(
            s(&[
                [7.0, 14.5],
                [9.2, 14.5],
                [10.26, 14.06],
                [10.7, 13.0],
                [10.7, 11.0],
            ]),
            1.5,
        ),
    ]
}

fn car() -> Vec<Mark> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let mut body = vec![[5.0, 19.0], [2.5, 19.0], [2.5, 15.8]];
    body.extend(arc([4.0, 15.8], 1.5, PI, PI + 0.9));
    body.extend([
        [6.0, 13.8],
        [8.0, 10.5],
        [15.0, 10.5],
        [18.0, 13.8],
        [20.3, 14.3],
    ]);
    body.extend(arc([20.0, 15.8], 1.5, -FRAC_PI_2 + 0.65, 0.0));
    body.extend([[21.5, 19.0], [19.0, 19.0]]);
    vec![
        Mark::Line(body, 2.0),
        Mark::Line(vec![[9.5, 19.0], [14.5, 19.0]], 2.0),
        Mark::Ring([7.25, 19.0], 2.0),
        Mark::Ring([16.75, 19.0], 2.0),
    ]
}

fn icon_marks(icon: Icon) -> Vec<Mark> {
    use Mark::*;
    use std::f32::consts::{FRAC_PI_2, PI};
    match icon {
        Icon::Pause => vec![
            Line(vec![[8.0, 5.0], [8.0, 19.0]], 4.0),
            Line(vec![[16.0, 5.0], [16.0, 19.0]], 4.0),
        ],
        Icon::Map => {
            let mut pin = vec![[17.5, 12.8], [15.2, 10.3], [13.8, 8.0]];
            pin.extend(arc([17.5, 6.1], 4.0, PI, 2.0 * PI));
            pin.extend([[21.2, 8.0], [19.8, 10.3]]);
            vec![
                Line(
                    vec![
                        [11.0, 5.8],
                        [9.0, 5.0],
                        [3.0, 7.5],
                        [3.0, 19.5],
                        [9.0, 17.0],
                        [15.0, 19.5],
                        [21.0, 17.0],
                        [21.0, 15.0],
                    ],
                    2.0,
                ),
                Line(vec![[9.0, 5.0], [9.0, 17.0]], 2.0),
                Line(vec![[15.0, 15.0], [15.0, 19.5]], 2.0),
                Loop(pin, 2.0),
                Dot([17.5, 6.2], 1.0),
            ]
        }
        Icon::GunNext => {
            let mut m = pistol(0.0);
            m.push(Line(vec![[19.0, 8.0], [22.5, 12.0], [19.0, 16.0]], 2.0));
            m
        }
        Icon::GunPrev => {
            let mut m = pistol(7.0);
            m.push(Line(vec![[5.0, 8.0], [1.5, 12.0], [5.0, 16.0]], 2.0));
            m
        }
        Icon::Arrow => vec![Fill(vec![[12.0, 5.0], [20.0, 18.0], [4.0, 18.0]])],
        Icon::Move => vec![
            Line(vec![[12.0, 2.0], [12.0, 22.0]], 2.0),
            Line(vec![[2.0, 12.0], [22.0, 12.0]], 2.0),
            Line(vec![[9.0, 5.0], [12.0, 2.0], [15.0, 5.0]], 2.0),
            Line(vec![[9.0, 19.0], [12.0, 22.0], [15.0, 19.0]], 2.0),
            Line(vec![[5.0, 9.0], [2.0, 12.0], [5.0, 15.0]], 2.0),
            Line(vec![[19.0, 9.0], [22.0, 12.0], [19.0, 15.0]], 2.0),
        ],
        Icon::Aim => vec![
            Ring([12.0, 12.0], 7.0),
            Line(vec![[12.0, 1.5], [12.0, 7.0]], 2.0),
            Line(vec![[12.0, 17.0], [12.0, 22.5]], 2.0),
            Line(vec![[1.5, 12.0], [7.0, 12.0]], 2.0),
            Line(vec![[17.0, 12.0], [22.5, 12.0]], 2.0),
            Dot([12.0, 12.0], 1.2),
        ],
        Icon::Horn => {
            let mut bell = vec![[12.0, 13.0]];
            bell.extend(arc([15.0, 15.5], 3.0, PI, FRAC_PI_2));
            bell.extend(arc([16.0, 15.5], 3.0, FRAC_PI_2, 0.0));
            bell.push([19.0, 13.0]);
            vec![
                Line(vec![[7.0, 5.0], [7.0, 17.0]], 2.0),
                Curve([[7.0, 17.0], [8.2, 14.2], [10.0, 13.0], [13.0, 13.0]], 2.0),
                Line(vec![[13.0, 13.0], [22.0, 13.0]], 2.0),
                Curve([[7.0, 5.0], [8.2, 7.8], [10.0, 9.0], [13.0, 9.0]], 2.0),
                Line(vec![[13.0, 9.0], [22.0, 9.0]], 2.0),
                Line(vec![[22.0, 7.5], [22.0, 14.5]], 2.0),
                Line(bell, 2.0),
                Line(vec![[3.5, 11.0], [1.5, 11.0]], 2.0),
                Line(vec![[3.8, 7.0], [2.0, 6.0]], 2.0),
                Line(vec![[3.8, 15.0], [2.0, 16.0]], 2.0),
            ]
        }
        Icon::CarIn => {
            let mut m = car();
            m.push(Line(vec![[11.5, 1.0], [11.5, 7.0]], 2.0));
            m.push(Line(vec![[8.8, 4.5], [11.5, 7.2], [14.2, 4.5]], 2.0));
            m
        }
        Icon::CarOut => {
            let mut m = car();
            m.push(Line(vec![[11.5, 7.5], [11.5, 1.5]], 2.0));
            m.push(Line(vec![[8.8, 4.0], [11.5, 1.3], [14.2, 4.0]], 2.0));
            m
        }
        Icon::Jump => vec![
            Dot([15.5, 3.8], 2.2),
            Line(vec![[13.0, 8.5], [10.5, 13.5]], 3.0),
            Line(vec![[13.0, 8.2], [16.8, 10.8], [20.5, 9.0]], 2.0),
            Line(vec![[13.0, 8.2], [8.5, 7.5], [6.0, 10.5]], 2.0),
            Line(vec![[10.5, 13.5], [15.2, 14.5], [16.5, 18.5]], 2.0),
            Line(vec![[10.5, 13.5], [7.5, 16.5], [3.0, 16.0]], 2.0),
            // The page's dashed ground line.
            Line(vec![[5.0, 22.0], [7.5, 22.0]], 2.0),
            Line(vec![[10.75, 22.0], [13.25, 22.0]], 2.0),
            Line(vec![[16.5, 22.0], [19.0, 22.0]], 2.0),
        ],
        Icon::Drift => {
            let mut roof = vec![[6.5, 7.5], [8.0, 3.3]];
            roof.extend(arc([9.9, 4.0], 2.0, PI + 0.35, PI + FRAC_PI_2));
            roof.extend(arc([14.1, 4.0], 2.0, -FRAC_PI_2, -0.35));
            roof.push([17.5, 7.5]);
            let mut body = arc([17.5, 9.5], 2.0, -FRAC_PI_2, 0.0);
            body.extend([[19.5, 13.5], [4.5, 13.5]]);
            body.extend(arc([6.5, 9.5], 2.0, PI, PI + FRAC_PI_2));
            vec![
                Line(roof, 2.0),
                Loop(body, 2.0),
                Dot([8.0, 10.5], 1.0),
                Dot([16.0, 10.5], 1.0),
                Curve([[7.5, 16.5], [10.5, 18.3], [5.0, 20.0], [8.0, 22.5]], 2.0),
                Curve(
                    [[15.5, 16.5], [18.5, 18.3], [13.0, 20.0], [16.0, 22.5]],
                    2.0,
                ),
            ]
        }
        Icon::Brake => vec![
            Line(vec![[12.0, 3.0], [12.0, 9.0]], 2.0),
            Loop(rounded_rect(2.0, 9.0, 20.0, 10.5, 2.5), 2.0),
            Line(vec![[7.0, 12.5], [7.0, 16.0]], 2.0),
            Line(vec![[12.0, 12.5], [12.0, 16.0]], 2.0),
            Line(vec![[17.0, 12.5], [17.0, 16.0]], 2.0),
        ],
        Icon::Gas => vec![
            Line(vec![[8.5, 4.5], [12.0, 1.5], [15.5, 4.5]], 2.0),
            Loop(rounded_rect(7.5, 8.0, 9.0, 14.5, 2.0), 2.0),
            Line(vec![[11.0, 12.0], [13.0, 12.0]], 2.0),
            Line(vec![[11.0, 15.25], [13.0, 15.25]], 2.0),
            Line(vec![[11.0, 18.5], [13.0, 18.5]], 2.0),
        ],
    }
}

/// Paint `icon` in `rect`, turned `quarter_turns` clockwise, with the page's
/// soft dark shadow behind it when `shadow`.
pub fn paint_icon(
    painter: &egui::Painter,
    icon: Icon,
    rect: Rect,
    quarter_turns: u8,
    colour: Color32,
    shadow: bool,
) {
    let unit = rect.width() / 24.0;
    let to = |p: [f32; 2]| -> Pos2 {
        let (x, y) = (p[0] - 12.0, p[1] - 12.0);
        let (x, y) = match quarter_turns % 4 {
            0 => (x, y),
            1 => (-y, x),
            2 => (-x, -y),
            _ => (y, -x),
        };
        rect.center() + vec2(x, y) * unit
    };
    let marks = icon_marks(icon);
    let passes: &[(Color32, f32)] = if shadow {
        &[(ICON_SHADOW, 1.5), (Color32::TRANSPARENT, 0.0)]
    } else {
        &[(Color32::TRANSPARENT, 0.0)]
    };
    for &(pass_colour, grow) in passes {
        let c = if pass_colour == Color32::TRANSPARENT {
            colour
        } else {
            pass_colour
        };
        for m in &marks {
            let stroke = |w: f32| Stroke::new(w * unit + grow, c);
            match m {
                Mark::Line(pts, w) => {
                    painter.add(Shape::line(
                        pts.iter().copied().map(to).collect(),
                        stroke(*w),
                    ));
                    for end in [pts[0], pts[pts.len() - 1]] {
                        painter.circle_filled(to(end), (w * unit + grow) * 0.5, c);
                    }
                }
                Mark::Loop(pts, w) => {
                    painter.add(Shape::closed_line(
                        pts.iter().copied().map(to).collect(),
                        stroke(*w),
                    ));
                }
                Mark::Fill(pts) => {
                    let mut shape = PathShape::convex_polygon(
                        pts.iter().copied().map(to).collect(),
                        c,
                        Stroke::NONE,
                    );
                    if grow > 0.0 {
                        shape.stroke = PathStroke::new(grow, c);
                    }
                    painter.add(shape);
                }
                Mark::Ring(centre, r) => {
                    painter.circle_stroke(to(*centre), r * unit, stroke(2.0));
                }
                Mark::Dot(centre, r) => {
                    painter.circle_filled(to(*centre), r * unit + grow * 0.5, c);
                }
                Mark::Curve(pts, w) => {
                    painter.add(CubicBezierShape::from_points_stroke(
                        pts.map(to),
                        false,
                        Color32::TRANSPARENT,
                        stroke(*w),
                    ));
                    for end in [pts[0], pts[3]] {
                        painter.circle_filled(to(end), (w * unit + grow) * 0.5, c);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2400 x 1080 phone at 2.625 dp per pixel, landscape.
    const PHONE: Screen = Screen {
        width: 914.3,
        height: 411.4,
        insets: [0.0; 4],
    };

    fn ctx(classic: bool, mode: Mode) -> Context {
        Context {
            classic,
            mode,
            weapon_choice: true,
            hud_row_top: 0.2,
        }
    }

    fn ids(l: &Layout) -> Vec<Id> {
        l.controls.iter().map(|c| c.id).collect()
    }

    fn centre(l: &Layout, id: Id) -> Pos2 {
        l.get(id).unwrap().outline.rect().center()
    }

    #[test]
    fn modern_controls_follow_what_the_player_is_doing() {
        let foot = ids(&layout(PHONE, ctx(false, Mode::Foot)));
        for id in [
            Id::MoveStick,
            Id::AimStick,
            Id::MiniJump,
            Id::GunPrev,
            Id::Map,
            Id::Pause,
        ] {
            assert!(foot.contains(&id), "{id:?} on foot");
        }
        for id in [Id::Wheel, Id::Gas, Id::Up, Id::Fire] {
            assert!(!foot.contains(&id), "{id:?} not on foot");
        }

        let car = ids(&layout(PHONE, ctx(false, Mode::Car)));
        for id in [Id::Wheel, Id::Gas, Id::Brake, Id::Handbrake, Id::MiniEnter] {
            assert!(car.contains(&id), "{id:?} in a car");
        }
        // No aim stick, jump or weapon change at the wheel.
        for id in [
            Id::MoveStick,
            Id::AimStick,
            Id::MiniJump,
            Id::GunPrev,
            Id::GunNext,
        ] {
            assert!(!car.contains(&id), "{id:?} not in a car");
        }

        let tank = ids(&layout(PHONE, ctx(false, Mode::Tank)));
        for id in [
            Id::MoveStick,
            Id::AimStick,
            Id::Gas,
            Id::MiniJump,
            Id::GunNext,
        ] {
            assert!(tank.contains(&id), "{id:?} in a tank");
        }
    }

    #[test]
    fn classic_controls_are_a_pad_and_four_buttons() {
        let l = layout(PHONE, ctx(true, Mode::Car));
        let got = ids(&l);
        for id in [
            Id::Up,
            Id::Down,
            Id::Left,
            Id::Right,
            Id::Special,
            Id::Enter,
            Id::Jump,
            Id::Fire,
            Id::GunPrev,
        ] {
            assert!(got.contains(&id), "{id:?}");
        }
        assert!(!got.contains(&Id::Wheel));
        // The pad's cross shape.
        assert!(centre(&l, Id::Up).y < centre(&l, Id::Left).y);
        assert!(centre(&l, Id::Left).x < centre(&l, Id::Right).x);
        assert!((centre(&l, Id::Up).x - centre(&l, Id::Down).x).abs() < 0.01);
        // Fire is the bottom-right one.
        let fire = centre(&l, Id::Fire);
        assert!(fire.x > centre(&l, Id::Jump).x && fire.y > centre(&l, Id::Enter).y);
    }

    #[test]
    fn no_weapon_buttons_without_a_choice() {
        let mut c = ctx(false, Mode::Foot);
        c.weapon_choice = false;
        let l = layout(PHONE, c);
        assert!(l.get(Id::GunPrev).is_none() && l.get(Id::Map).is_some());
    }

    #[test]
    fn controls_never_overlap() {
        for classic in [false, true] {
            for mode in [Mode::Foot, Mode::Car, Mode::Tank] {
                for screen in [
                    PHONE,
                    Screen {
                        width: 640.0,
                        height: 360.0,
                        insets: [0.0; 4],
                    },
                    Screen {
                        width: 1280.0,
                        height: 800.0,
                        insets: [24.0, 0.0, 24.0, 0.0],
                    },
                ] {
                    let l = layout(screen, ctx(classic, mode));
                    for (i, a) in l.controls.iter().enumerate() {
                        let ra = a.outline.rect();
                        assert!(
                            ra.min.x >= 0.0
                                && ra.min.y >= 0.0
                                && ra.max.x <= screen.width
                                && ra.max.y <= screen.height,
                            "{:?} off a {}x{} screen: {ra:?}",
                            a.id,
                            screen.width,
                            screen.height
                        );
                        for b in &l.controls[i + 1..] {
                            assert!(
                                !ra.intersects(b.outline.rect()),
                                "{:?} and {:?} overlap ({classic}, {mode:?}, {}x{})",
                                a.id,
                                b.id,
                                screen.width,
                                screen.height
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sizes_follow_the_page() {
        let l = layout(PHONE, ctx(false, Mode::Foot));
        // clamp(120px, 28vw, 152px) on a 914-wide screen: 152.
        assert!((l.get(Id::MoveStick).unwrap().outline.rect().width() - 152.0).abs() < 0.01);
        let classic = layout(PHONE, ctx(true, Mode::Foot));
        // clamp(48px, min(13vw, 15vh), 66px): 15vh = 61.7.
        let up = classic.get(Id::Up).unwrap().outline.rect();
        assert!((up.width() - 0.15 * PHONE.height).abs() < 0.01);
        // Pause sits at 15.5% of the height in landscape.
        let pause = l.get(Id::Pause).unwrap().outline.rect();
        assert!((pause.min.y - 0.155 * PHONE.height).abs() < 0.01);
    }

    #[test]
    fn the_hud_learns_where_the_buttons_are() {
        let l = layout(PHONE, ctx(false, Mode::Foot));
        // Two lines of 50-point buttons and a gap: the row is 108 tall.
        assert!((l.hud_row[1] * PHONE.height - 108.0).abs() < 0.01);
        assert!((l.hud_row[0] * PHONE.height - 12.0).abs() < 0.01);
        let map = l.get(Id::Map).unwrap().outline.rect();
        assert!((map.min.y - 0.2 * PHONE.height).abs() < 0.01);
        // The brief stays above the bottom controls.
        let lowest_top = l
            .controls
            .iter()
            .filter(|c| !matches!(c.id, Id::Pause | Id::Map | Id::GunPrev | Id::GunNext))
            .map(|c| c.outline.rect().min.y)
            .fold(f32::MAX, f32::min);
        assert!(PHONE.height * (1.0 - l.brief_inset) <= lowest_top);
    }

    #[test]
    fn a_held_button_stays_held_when_the_finger_slides_off() {
        let l = layout(PHONE, ctx(false, Mode::Car));
        let mut pad = TouchPad::default();
        let gas = centre(&l, Id::Gas);
        let (out, took) = pad.touch(&l, 1, Phase::Started, gas);
        assert!(took);
        assert_eq!(out, vec![Output::Button(Buttons::UP, true)]);
        let (out, took) = pad.touch(&l, 1, Phase::Moved, pos2(10.0, 10.0));
        assert!(took && out.is_empty() && pad.held(Id::Gas));
        let (out, _) = pad.touch(&l, 1, Phase::Ended, pos2(10.0, 10.0));
        assert_eq!(out, vec![Output::Button(Buttons::UP, false)]);
        assert!(!pad.held(Id::Gas));
    }

    #[test]
    fn fingers_work_controls_independently() {
        let l = layout(PHONE, ctx(false, Mode::Car));
        let mut pad = TouchPad::default();
        pad.touch(&l, 1, Phase::Started, centre(&l, Id::Gas));
        let wheel = centre(&l, Id::Wheel);
        let (out, _) = pad.touch(&l, 2, Phase::Started, wheel + vec2(200.0, 0.0));
        assert!(out.is_empty(), "missed the wheel");
        pad.touch(&l, 2, Phase::Ended, wheel + vec2(200.0, 0.0));
        let (out, _) = pad.touch(&l, 3, Phase::Started, wheel + vec2(20.0, 0.0));
        assert!(matches!(out[0], Output::Stick { right: false, x, .. } if x > 0.0));
        assert!(pad.held(Id::Gas) && pad.held(Id::Wheel));
    }

    #[test]
    fn sticks_clamp_to_their_reach_and_centre_on_release() {
        let l = layout(PHONE, ctx(false, Mode::Foot));
        let aim = *l.get(Id::AimStick).unwrap();
        let rect = aim.outline.rect();
        let mut pad = TouchPad::default();
        pad.touch(&l, 7, Phase::Started, rect.center());
        let (out, _) = pad.touch(&l, 7, Phase::Moved, rect.center() + vec2(0.0, -500.0));
        assert_eq!(
            out,
            vec![Output::Stick {
                right: true,
                x: 0.0,
                y: -1.0
            }]
        );
        assert!(pad.stick(Id::AimStick).unwrap().length() > FIRE_REACH);
        let (out, _) = pad.touch(&l, 7, Phase::Cancelled, rect.center());
        assert_eq!(
            out,
            vec![Output::Stick {
                right: true,
                x: 0.0,
                y: 0.0
            }]
        );
        assert!(pad.stick(Id::AimStick).is_none());
    }

    #[test]
    fn pause_and_map_are_taps() {
        let l = layout(PHONE, ctx(false, Mode::Foot));
        let mut pad = TouchPad::default();
        let pause = centre(&l, Id::Pause);
        let (out, took) = pad.touch(&l, 1, Phase::Started, pause);
        assert!(took && out.is_empty());
        let (out, _) = pad.touch(&l, 1, Phase::Ended, pause);
        assert_eq!(out, vec![Output::Pause]);
        // Dragged off before lifting: nothing.
        pad.touch(&l, 2, Phase::Started, centre(&l, Id::Map));
        let (out, _) = pad.touch(&l, 2, Phase::Ended, pos2(500.0, 200.0));
        assert!(out.is_empty());
        // Pause takes touches just outside its edge.
        let r = l.get(Id::Pause).unwrap().outline.rect();
        assert_eq!(
            l.hit(pos2(r.center().x, r.min.y - 4.0)).map(|c| c.id),
            Some(Id::Pause)
        );
    }

    #[test]
    fn touches_off_the_controls_pass_through() {
        let l = layout(PHONE, ctx(false, Mode::Foot));
        let mut pad = TouchPad::default();
        let (out, took) = pad.touch(&l, 1, Phase::Started, pos2(457.0, 150.0));
        assert!(!took && out.is_empty() && pad.seen);
        let (_, took) = pad.touch(&l, 1, Phase::Ended, pos2(457.0, 150.0));
        assert!(!took);
    }

    #[test]
    fn hidden_controls_let_go() {
        let car = layout(PHONE, ctx(false, Mode::Car));
        let mut pad = TouchPad::default();
        pad.touch(&car, 1, Phase::Started, centre(&car, Id::Gas));
        pad.touch(
            &car,
            2,
            Phase::Started,
            centre(&car, Id::Wheel) + vec2(10.0, 0.0),
        );
        let foot = layout(PHONE, ctx(false, Mode::Foot));
        let mut out = pad.sync(&foot);
        out.sort_by_key(|o| format!("{o:?}"));
        assert_eq!(
            out,
            vec![
                Output::Button(Buttons::UP, false),
                Output::Stick {
                    right: false,
                    x: 0.0,
                    y: 0.0
                },
            ]
        );
        assert!(!pad.held(Id::Gas) && !pad.held(Id::Wheel));
    }

    #[test]
    fn a_gamepad_hides_the_controls_until_the_next_touch() {
        let (w, h) = (PHONE.width as u32, PHONE.height as u32);
        let mut ui = TouchUi {
            playing: true,
            ctx: ctx(false, Mode::Car),
            ..TouchUi::default()
        };
        ui.update(w, h, 1.0);
        let gas = centre(ui.layout().unwrap(), Id::Gas);
        assert!(ui.touch(1, Phase::Started, gas, 1.0).is_some());

        // The pad takes over: the held button lets go, and nothing shows,
        // takes touches or reserves room for the HUD.
        ui.pad_in_use = true;
        assert_eq!(
            ui.update(w, h, 1.0),
            vec![Output::Button(Buttons::UP, false)]
        );
        assert!(ui.layout().is_none());
        assert_eq!(ui.hud(), (0.0, [0.0; 2]));
        assert!(ui.touch(2, Phase::Started, gas, 1.0).is_none());

        // A touch makes touch the last device again: they come back.
        ui.pad_in_use = false;
        ui.update(w, h, 1.0);
        assert!(ui.layout().is_some());
    }

    #[test]
    fn every_key_is_one_the_game_knows() {
        for id in [
            Id::GunPrev,
            Id::GunNext,
            Id::Up,
            Id::Down,
            Id::Left,
            Id::Right,
            Id::Special,
            Id::Enter,
            Id::Jump,
            Id::Fire,
            Id::MiniSpecial,
            Id::MiniJump,
            Id::MiniEnter,
            Id::Handbrake,
            Id::Brake,
            Id::Gas,
        ] {
            let Action::Key(key) = id.action() else {
                panic!("{id:?} is not a key");
            };
            assert!(crate::controls::touch_button(key).is_some(), "{key}");
        }
    }
}
