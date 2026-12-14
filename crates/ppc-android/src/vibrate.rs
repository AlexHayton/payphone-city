//! The phone's vibrator, for the game's Vibration option: Android's
//! `Vibrator` service through JNI. [`init`] finds it once at start;
//! [`buzz`] is the game's [`ppc_app::PhoneBuzz`].

use std::sync::OnceLock;

use jni::objects::{Global, JObject};
use jni::{JValue, JavaVM, jni_sig, jni_str};
use ppc_app::AndroidApp;

struct Vibrator {
    vm: JavaVM,
    service: Global<JObject<'static>>,
    /// `AudioAttributes` with `USAGE_GAME`: the system files the buzzes as
    /// the game's (its media vibration setting), not as touch feedback.
    game: Global<JObject<'static>>,
    /// `hasAmplitudeControl()`: strengths other than the default are felt.
    amplitude: bool,
}

static VIBRATOR: OnceLock<Option<Vibrator>> = OnceLock::new();

/// Find the vibrator. Returns whether the phone has one.
pub fn init(app: &AndroidApp) -> bool {
    VIBRATOR
        .get_or_init(|| match find(app) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("no vibrator: {e}");
                None
            }
        })
        .is_some()
}

fn find(app: &AndroidApp) -> jni::errors::Result<Option<Vibrator>> {
    // SAFETY: android-activity hands out the process's JavaVM, valid for
    // as long as the process runs.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: the activity is a global reference android-activity holds
        // for the activity's life; it is only borrowed here.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let name = env.new_string("vibrator")?;
        let service = env
            .call_method(
                &activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&name)],
            )?
            .l()?;
        if service.is_null() {
            return Ok(None);
        }
        let has = env
            .call_method(&service, jni_str!("hasVibrator"), jni_sig!("()Z"), &[])?
            .z()?;
        if !has {
            return Ok(None);
        }
        let amplitude = env
            .call_method(
                &service,
                jni_str!("hasAmplitudeControl"),
                jni_sig!("()Z"),
                &[],
            )?
            .z()?;
        let builder = env.new_object(
            jni_str!("android/media/AudioAttributes$Builder"),
            jni_sig!("()V"),
            &[],
        )?;
        // AudioAttributes.USAGE_GAME.
        const USAGE_GAME: i32 = 14;
        let builder = env
            .call_method(
                &builder,
                jni_str!("setUsage"),
                jni_sig!("(I)Landroid/media/AudioAttributes$Builder;"),
                &[JValue::Int(USAGE_GAME)],
            )?
            .l()?;
        let game = env
            .call_method(
                &builder,
                jni_str!("build"),
                jni_sig!("()Landroid/media/AudioAttributes;"),
                &[],
            )?
            .l()?;
        let service = env.new_global_ref(&service)?;
        let game = env.new_global_ref(&game)?;
        log::info!("vibrator found (strength control: {amplitude})");
        Ok(Some(Vibrator {
            vm: vm.clone(),
            service,
            game,
            amplitude,
        }))
    })
}

/// Buzz for `ms` milliseconds at `amplitude` (`1..=255`).
pub fn buzz(ms: u32, amplitude: u8) {
    let Some(Some(v)) = VIBRATOR.get() else {
        return;
    };
    // VibrationEffect.DEFAULT_AMPLITUDE, where strength cannot be set.
    let amp = if v.amplitude {
        i32::from(amplitude)
    } else {
        -1
    };
    let result: jni::errors::Result<()> = v.vm.attach_current_thread(|env| {
        let effect = env
            .call_static_method(
                jni_str!("android/os/VibrationEffect"),
                jni_str!("createOneShot"),
                jni_sig!("(JI)Landroid/os/VibrationEffect;"),
                &[JValue::Long(i64::from(ms)), JValue::Int(amp)],
            )?
            .l()?;
        env.call_method(
            &v.service,
            jni_str!("vibrate"),
            jni_sig!("(Landroid/os/VibrationEffect;Landroid/media/AudioAttributes;)V"),
            &[JValue::Object(&effect), JValue::Object(&v.game)],
        )?;
        Ok(())
    });
    if let Err(e) = result {
        log::warn!("vibration failed: {e}");
    }
}
