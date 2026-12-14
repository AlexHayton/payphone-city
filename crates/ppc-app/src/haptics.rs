//! The rules for haptic feedback on game events, kept free of any device so
//! they are tested on every platform.
//!
//! - [`route`]: which devices a frame's rumble goes to.
//! - [`RumbleGate`]: gamepad rumble, where a weaker rumble never cuts into a
//!   stronger one still playing.
//! - [`PhoneHaptics`]: phone vibration through `navigator.vibrate` on the web,
//!   or the host's [`crate::PhoneBuzz`] (Android's vibrator). The web call has
//!   no strength, only a length, so a stronger rumble buzzes longer, and
//!   faint ones (distant gunfire) are left out. Browsers without the call
//!   (iOS Safari) stay still. Android also takes a strength ([`amplitude`]).
//! - [`PadHapticsCheck`] and [`EngineRumble`]: macOS gamepad rumble through
//!   Core Haptics, used by `gamepad.rs` there.
use crate::controls::InputDevice;
use crate::gamepad::Rumble;
use ppc_audio::MenuSfx;
use web_time::{Duration, Instant};

/// Where a frame's rumble goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub pad: bool,
    pub phone: bool,
}

/// Nothing vibrates with the Vibration option off or the game paused. The
/// pad rumbles otherwise (if one is connected); the phone buzzes only while
/// touch is the input in use, so a pad in hand never doubles up with it.
pub fn route(vibration: bool, paused: bool, device: InputDevice) -> Route {
    let on = vibration && !paused;
    Route {
        pad: on,
        phone: on && device == InputDevice::Touch,
    }
}

/// Where a menu's buzz goes: only to the device being used to move about
/// the menu, so a mouse never rumbles a pad left connected, and nowhere with
/// the Vibration option off.
pub fn menu_route(vibration: bool, device: InputDevice) -> Route {
    Route {
        pad: vibration && device == InputDevice::Gamepad,
        phone: vibration && device == InputDevice::Touch,
    }
}

/// The buzz for a menu sound: a light tick for moving between choices (and
/// typing), a firm one for choosing, a softer one for backing out.
pub fn menu_rumble(sfx: MenuSfx) -> Rumble {
    let (strong, weak, duration_ms) = match sfx {
        MenuSfx::Confirm | MenuSfx::PlayerSwitch => (0.5, 0.4, 50),
        MenuSfx::Cancel => (0.35, 0.25, 40),
        MenuSfx::NavUp
        | MenuSfx::NavDown
        | MenuSfx::CityLeft
        | MenuSfx::CityRight
        | MenuSfx::MusicConstant
        | MenuSfx::MusicRadio
        | MenuSfx::TextSlow
        | MenuSfx::TextNormal
        | MenuSfx::TextFast
        | MenuSfx::TypeChar
        | MenuSfx::Backspace
        | MenuSfx::SoundTest => (0.0, 0.3, 20),
    };
    Rumble {
        strong,
        weak,
        duration_ms,
    }
}

/// Gamepad rumble: a new rumble plays unless a stronger one is still going.
#[derive(Default)]
pub struct RumbleGate {
    until: Option<Instant>,
    strength: f32,
}

impl RumbleGate {
    pub fn admit(&mut self, r: Rumble, now: Instant) -> bool {
        if !r.is_nonzero() {
            return false;
        }
        let strength = r.strong.max(r.weak);
        if self.until.is_some_and(|until| now < until) && strength < self.strength {
            return false;
        }
        self.until = Some(now + Duration::from_millis(u64::from(r.duration_ms)));
        self.strength = strength;
        true
    }
}

/// Rumbles weaker than this do not buzz the phone.
const MIN_STRENGTH: f32 = 0.2;
/// The shortest and longest buzz, in milliseconds.
const MIN_MS: u32 = 15;
const MAX_MS: u32 = 300;

#[derive(Default)]
pub struct PhoneHaptics {
    /// This device can buzz (a touch screen with `navigator.vibrate`, or a
    /// host vibrator).
    pub supported: bool,
    /// The host's vibrator, where it has one (Android).
    buzzer: Option<crate::PhoneBuzz>,
    busy_until: Option<Instant>,
    strength: f32,
}

/// A buzz's strength as Android's vibration amplitude, `1..=255` (0 would
/// be no buzz at all).
pub fn amplitude(strength: f32) -> u8 {
    (strength.clamp(0.0, 1.0) * 255.0).round().clamp(1.0, 255.0) as u8
}

impl PhoneHaptics {
    pub fn new(buzzer: Option<crate::PhoneBuzz>) -> Self {
        Self {
            #[cfg(target_arch = "wasm32")]
            supported: crate::web::can_vibrate(),
            #[cfg(not(target_arch = "wasm32"))]
            supported: buzzer.is_some(),
            buzzer,
            ..Self::default()
        }
    }

    /// The length of buzz to play for `r` now, if any. A buzz still running
    /// is cut short only by a stronger one.
    pub fn plan(&mut self, r: Rumble, now: Instant) -> Option<u32> {
        let strength = r.strong.max(r.weak).min(1.0);
        if !r.is_nonzero() || strength < MIN_STRENGTH {
            return None;
        }
        if self.busy_until.is_some_and(|until| now < until) && strength <= self.strength {
            return None;
        }
        let ms = ((r.duration_ms as f32 * (0.5 + 0.5 * strength)) as u32).clamp(MIN_MS, MAX_MS);
        self.busy_until = Some(now + Duration::from_millis(u64::from(ms)));
        self.strength = strength;
        Some(ms)
    }

    /// Buzz the phone for `r`, where the browser or host can.
    pub fn buzz(&mut self, r: Rumble) {
        if !self.supported {
            return;
        }
        let Some(ms) = self.plan(r, Instant::now()) else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        crate::web::vibrate(ms);
        if let Some(buzz) = self.buzzer {
            buzz(ms, amplitude(r.strong.max(r.weak)));
        }
    }
}

/// Whether the macOS GameController framework sees a pad with haptics. It is
/// asked once per pad, and again every [`Self::RECHECK`] while the answer is
/// no, since the framework can find a pad a moment after gilrs does.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct PadHapticsCheck<P> {
    pad: Option<P>,
    haptics: bool,
    checked_at: Option<Instant>,
}

impl<P> Default for PadHapticsCheck<P> {
    fn default() -> Self {
        Self {
            pad: None,
            haptics: false,
            checked_at: None,
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl<P: PartialEq + Copy> PadHapticsCheck<P> {
    pub const RECHECK: Duration = Duration::from_secs(5);

    /// Whether `pad` has haptics, calling `probe` only when an answer is due.
    pub fn supported(&mut self, pad: P, now: Instant, probe: impl FnOnce() -> bool) -> bool {
        if self.pad != Some(pad) {
            self.pad = Some(pad);
            self.checked_at = None;
        }
        let due = self
            .checked_at
            .is_none_or(|at| !self.haptics && now.duration_since(at) >= Self::RECHECK);
        if due {
            self.checked_at = Some(now);
            self.haptics = probe();
        }
        self.haptics
    }

    pub fn haptics(&self) -> bool {
        self.haptics
    }
}

/// One Core Haptics rumble: strength and sharpness in `0..=1`, and seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnginePlay {
    pub strength: f32,
    pub sharpness: f32,
    pub seconds: f64,
}

/// macOS gamepad rumble. Each rumble starts a Core Haptics engine, so rapid
/// fire is thinned to one every [`Self::MIN_GAP`] unless a stronger hit comes.
#[derive(Default)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct EngineRumble {
    last: Option<(Instant, f32)>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl EngineRumble {
    pub const MIN_GAP: Duration = Duration::from_millis(120);

    pub fn plan(&mut self, r: Rumble, now: Instant) -> Option<EnginePlay> {
        if !r.is_nonzero() {
            return None;
        }
        let strength = r.strong.max(r.weak).clamp(0.0, 1.0);
        if let Some((at, last)) = self.last
            && now.duration_since(at) < Self::MIN_GAP
            && strength <= last
        {
            return None;
        }
        self.last = Some((now, strength));
        // The weak motor is the high, buzzy one: more of it is sharper.
        let total = r.strong + r.weak;
        let sharpness = if total > 0.0 {
            (r.weak / total).clamp(0.0, 1.0)
        } else {
            0.5
        };
        Some(EnginePlay {
            strength,
            sharpness,
            seconds: f64::from(r.duration_ms.clamp(20, 600)) / 1000.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rumble(strong: f32, weak: f32, duration_ms: u32) -> Rumble {
        Rumble {
            strong,
            weak,
            duration_ms,
        }
    }

    #[test]
    fn faint_rumbles_do_not_buzz() {
        let mut h = PhoneHaptics::default();
        let now = Instant::now();
        assert_eq!(h.plan(rumble(0.1, 0.15, 60), now), None);
        assert_eq!(h.plan(Rumble::default(), now), None);
    }

    #[test]
    fn strength_sets_the_length_within_bounds() {
        let mut h = PhoneHaptics::default();
        let now = Instant::now();
        // A full-strength explosion buzzes its whole length.
        assert_eq!(h.plan(rumble(1.0, 0.65, 260), now), Some(260));
        let later = now + Duration::from_secs(1);
        // A half-strength one buzzes three quarters of it.
        assert_eq!(h.plan(rumble(0.5, 0.3, 200), later), Some(150));
        let later = later + Duration::from_secs(1);
        assert_eq!(h.plan(rumble(1.0, 1.0, 900), later), Some(MAX_MS));
        let later = later + Duration::from_secs(1);
        assert_eq!(h.plan(rumble(0.3, 0.0, 10), later), Some(MIN_MS));
    }

    #[test]
    fn strength_maps_to_a_vibration_amplitude() {
        assert_eq!(amplitude(1.0), 255);
        assert_eq!(amplitude(2.0), 255);
        assert_eq!(amplitude(0.5), 128);
        // Never 0: Android would refuse it.
        assert_eq!(amplitude(0.0), 1);
        assert_eq!(amplitude(-1.0), 1);
    }

    #[test]
    fn a_host_vibrator_gets_the_length_and_strength() {
        use std::sync::Mutex;
        static GOT: Mutex<Vec<(u32, u8)>> = Mutex::new(Vec::new());
        fn record(ms: u32, amp: u8) {
            GOT.lock().unwrap().push((ms, amp));
        }
        let mut h = PhoneHaptics::new(Some(record));
        assert!(h.supported);
        h.buzz(rumble(1.0, 0.65, 260));
        h.buzz(rumble(0.1, 0.1, 60));
        assert_eq!(*GOT.lock().unwrap(), vec![(260, 255)]);
        assert!(!PhoneHaptics::new(None).supported);
    }

    #[test]
    fn only_a_stronger_rumble_cuts_into_a_running_buzz() {
        let mut h = PhoneHaptics::default();
        let now = Instant::now();
        assert!(h.plan(rumble(0.5, 0.3, 160), now).is_some());
        let soon = now + Duration::from_millis(20);
        assert_eq!(h.plan(rumble(0.3, 0.3, 60), soon), None);
        assert_eq!(h.plan(rumble(0.5, 0.3, 60), soon), None);
        assert!(h.plan(rumble(0.85, 0.65, 260), soon).is_some());
        // Once it ends, anything strong enough buzzes again.
        let after = soon + Duration::from_secs(1);
        assert!(h.plan(rumble(0.25, 0.45, 70), after).is_some());
    }

    #[test]
    fn route_respects_the_option_pause_and_input_device() {
        use InputDevice::*;
        let both = Route {
            pad: true,
            phone: true,
        };
        let pad = Route {
            pad: true,
            phone: false,
        };
        let none = Route {
            pad: false,
            phone: false,
        };
        assert_eq!(route(true, false, Touch), both);
        assert_eq!(route(true, false, Gamepad), pad);
        assert_eq!(route(true, false, KeyboardMouse), pad);
        for device in [Touch, Gamepad, KeyboardMouse] {
            assert_eq!(route(false, false, device), none, "option off");
            assert_eq!(route(true, true, device), none, "paused");
        }
    }

    #[test]
    fn menu_buzzes_only_the_device_in_hand() {
        use InputDevice::*;
        let pad = menu_route(true, Gamepad);
        assert!(pad.pad && !pad.phone);
        let phone = menu_route(true, Touch);
        assert!(phone.phone && !phone.pad);
        let mouse = menu_route(true, KeyboardMouse);
        assert!(!mouse.pad && !mouse.phone);
        for device in [Touch, Gamepad, KeyboardMouse] {
            let off = menu_route(false, device);
            assert!(!off.pad && !off.phone, "option off");
        }
    }

    #[test]
    fn choosing_buzzes_firmer_than_backing_out_or_moving() {
        let strength = |s| {
            let r = menu_rumble(s);
            r.strong.max(r.weak)
        };
        assert!(strength(MenuSfx::Confirm) > strength(MenuSfx::Cancel));
        assert!(strength(MenuSfx::Cancel) > strength(MenuSfx::NavDown));
        // Every menu sound is felt on a phone, the lightest tick included.
        let now = Instant::now();
        for (i, s) in [
            MenuSfx::NavUp,
            MenuSfx::TypeChar,
            MenuSfx::Cancel,
            MenuSfx::Confirm,
        ]
        .into_iter()
        .enumerate()
        {
            let mut h = PhoneHaptics::default();
            let at = now + Duration::from_secs(i as u64);
            assert!(h.plan(menu_rumble(s), at).is_some(), "{s:?}");
        }
    }

    #[test]
    fn rumble_gate_lets_equal_or_stronger_rumbles_through() {
        let mut g = RumbleGate::default();
        let now = Instant::now();
        assert!(!g.admit(Rumble::default(), now));
        assert!(g.admit(rumble(0.6, 0.4, 160), now));
        let soon = now + Duration::from_millis(50);
        assert!(!g.admit(rumble(0.2, 0.3, 60), soon), "weaker waits");
        assert!(g.admit(rumble(0.6, 0.1, 60), soon), "equal plays");
        assert!(g.admit(rumble(0.9, 0.5, 260), soon), "stronger plays");
        let after = soon + Duration::from_secs(1);
        assert!(
            g.admit(rumble(0.1, 0.15, 60), after),
            "anything once it ends"
        );
    }

    #[test]
    fn pad_check_probes_once_per_pad_and_rechecks_only_a_no() {
        let mut c = PadHapticsCheck::<u32>::default();
        let now = Instant::now();
        let mut probes = 0;
        let mut ask = |c: &mut PadHapticsCheck<u32>, pad, at, answer| {
            c.supported(pad, at, || {
                probes += 1;
                answer
            })
        };
        // Not found yet: no, and no second probe until RECHECK has passed.
        assert!(!ask(&mut c, 1, now, false));
        assert!(!ask(&mut c, 1, now + Duration::from_secs(1), true));
        // Found on the recheck, then kept without asking again.
        let later = now + PadHapticsCheck::<u32>::RECHECK;
        assert!(ask(&mut c, 1, later, true));
        assert!(ask(&mut c, 1, later + Duration::from_secs(60), false));
        assert!(c.haptics());
        // Another pad is asked about straight away.
        assert!(!ask(&mut c, 2, later + Duration::from_secs(61), false));
        drop(ask);
        assert_eq!(probes, 3);
    }

    #[test]
    fn engine_rumble_maps_motors_to_strength_sharpness_and_seconds() {
        let mut e = EngineRumble::default();
        let now = Instant::now();
        assert_eq!(e.plan(Rumble::default(), now), None);
        let p = e.plan(rumble(0.85, 0.65, 260), now).unwrap();
        assert!((p.strength - 0.85).abs() < 1e-6);
        assert!((p.sharpness - 0.65 / 1.5).abs() < 1e-6);
        assert!((p.seconds - 0.26).abs() < 1e-9);
        // The buzzy weak motor alone is fully sharp; lengths are clamped.
        let later = now + Duration::from_secs(1);
        let p = e.plan(rumble(0.0, 0.4, 5), later).unwrap();
        assert!((p.sharpness - 1.0).abs() < 1e-6);
        assert!((p.seconds - 0.02).abs() < 1e-9);
        let later = later + Duration::from_secs(1);
        let p = e.plan(rumble(2.0, 0.0, 5000), later).unwrap();
        assert!((p.strength - 1.0).abs() < 1e-6 && p.sharpness.abs() < 1e-6);
        assert!((p.seconds - 0.6).abs() < 1e-9);
    }

    #[test]
    fn engine_rumble_thins_rapid_fire_but_not_stronger_hits() {
        let mut e = EngineRumble::default();
        let now = Instant::now();
        let gun = rumble(0.18, 0.35, 55);
        assert!(e.plan(gun, now).is_some());
        // Machine-gun rounds every 55 ms: only one per MIN_GAP plays.
        let played = (1..=10)
            .filter(|i| e.plan(gun, now + Duration::from_millis(55 * i)).is_some())
            .count();
        assert_eq!(played, 3, "every third round, 165 ms apart");
        // An explosion mid-burst still plays at once.
        let blast = now + Duration::from_millis(560);
        assert!(e.plan(rumble(0.85, 0.65, 260), blast).is_some());
    }
}
