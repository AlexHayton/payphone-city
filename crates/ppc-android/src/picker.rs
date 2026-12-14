//! The launcher's "choose archive" and "choose folder" on Android: the
//! system file picker (the Storage Access Framework), run by
//! `PayphoneActivity.pickPack` in Java. Java copies what the player picks
//! into the app's packs folder on a thread of its own, then calls back here.
//! The copy reaches the game as if dropped on its window. The game's thread
//! never waits for the picker: while it is open, the activity pauses, and
//! the pause waits on the game's thread.

use std::path::PathBuf;
use std::sync::OnceLock;

use jni::errors::LogErrorAndDefault;
use jni::objects::{Global, JClass, JObject, JString};
use jni::{EnvUnowned, JValue, JavaVM, jni_sig, jni_str};
use ppc_app::{AndroidApp, HostEvent, HostEvents};

struct Picker {
    vm: JavaVM,
    activity: Global<JObject<'static>>,
    events: HostEvents,
}

static PICKER: OnceLock<Picker> = OnceLock::new();

/// Get ready to pick, sending what arrives to `events`.
pub fn init(app: &AndroidApp, events: HostEvents) {
    match crate::jvm::activity(app) {
        Ok((vm, activity)) => {
            let _ = PICKER.set(Picker {
                vm,
                activity,
                events,
            });
        }
        Err(e) => log::warn!("no file picker: {e}"),
    }
}

/// Open the picker for an archive or (with `folder`) a folder, to be
/// copied into `dest`. Returns at once; the result arrives as a
/// [`HostEvent`].
pub fn pick(folder: bool, dest: PathBuf) -> Result<(), String> {
    let p = PICKER.get().ok_or("This device has no file picker.")?;
    std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let result: jni::errors::Result<()> = p.vm.attach_current_thread(|env| {
        let dest = env.new_string(dest.to_string_lossy())?;
        env.call_method(
            &p.activity,
            jni_str!("pickPack"),
            jni_sig!("(ZLjava/lang/String;)V"),
            &[JValue::Bool(folder), JValue::Object(&dest)],
        )?;
        Ok(())
    });
    result.map_err(|e| format!("Could not open the file picker: {e}"))
}

fn send(event: HostEvent) {
    if let Some(p) = PICKER.get() {
        p.events.send(event);
    }
}

fn string(env: &jni::Env, s: &JString) -> String {
    s.try_to_string(env).unwrap_or_default()
}

/// `PayphoneActivity.nativeProgress(String message, float progress)`:
/// a copy is under way. A progress below 0 is unknown.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_hayton_payphonecity_PayphoneActivity_nativeProgress<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    message: JString<'caller>,
    progress: f32,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let progress = (progress >= 0.0).then_some(progress.min(1.0));
        send(HostEvent::Progress(Some(string(env, &message)), progress));
        Ok(())
    })
    .resolve::<LogErrorAndDefault>();
}

/// `PayphoneActivity.nativePicked(String path)`: the copy is done.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_hayton_payphonecity_PayphoneActivity_nativePicked<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    path: JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        send(HostEvent::Picked(PathBuf::from(string(env, &path))));
        Ok(())
    })
    .resolve::<LogErrorAndDefault>();
}

/// `PayphoneActivity.nativeFailed(String message)`: the picker or the copy
/// failed. An empty message is a cancel: nothing to say.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_hayton_payphonecity_PayphoneActivity_nativeFailed<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    message: JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let message = string(env, &message);
        send(if message.is_empty() {
            HostEvent::Progress(None, None)
        } else {
            HostEvent::Failed(message)
        });
        Ok(())
    })
    .resolve::<LogErrorAndDefault>();
}
