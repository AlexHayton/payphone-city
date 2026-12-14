//! The Java side of the app: the process's JavaVM and our activity,
//! `PayphoneActivity`, for calls into Java.

use jni::JavaVM;
use jni::objects::{Global, JObject};
use ppc_app::AndroidApp;

/// The VM and a reference of our own to the activity.
pub fn activity(app: &AndroidApp) -> jni::errors::Result<(JavaVM, Global<JObject<'static>>)> {
    // SAFETY: android-activity hands out the process's JavaVM, valid for as
    // long as the process runs.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = vm.attach_current_thread(|env| {
        // SAFETY: android-activity holds the activity as a global reference
        // for the activity's life; it is only borrowed here, to take a
        // reference of our own.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        env.new_global_ref(&activity)
    })?;
    Ok((vm, activity))
}
