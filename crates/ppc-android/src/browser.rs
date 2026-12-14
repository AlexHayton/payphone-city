//! Opening external web links from the About screen on Android, via
//! `PayphoneActivity.openUrl` in Java. [`init`] saves the activity once at
//! start; [`open_url`] validates the URL and hands it off to the UI thread.

use std::sync::OnceLock;

use jni::objects::{Global, JObject};
use jni::{JValue, JavaVM, jni_sig, jni_str};
use ppc_app::AndroidApp;

struct Browser {
    vm: JavaVM,
    activity: Global<JObject<'static>>,
}

static BROWSER: OnceLock<Browser> = OnceLock::new();

/// Save the activity for opening web links later.
pub fn init(app: &AndroidApp) {
    match crate::jvm::activity(app) {
        Ok((vm, activity)) => {
            let _ = BROWSER.set(Browser { vm, activity });
        }
        Err(e) => log::warn!("no browser opener: {e}"),
    }
}

/// Ask Android to open `url` in the user's browser.
pub fn open_url(url: &str) -> Result<(), String> {
    ppc_app::validate_http_url(url)?;
    let b = BROWSER.get().ok_or("This device cannot open links.")?;
    let result: jni::errors::Result<()> = b.vm.attach_current_thread(|env| {
        let url = env.new_string(url)?;
        env.call_method(
            &b.activity,
            jni_str!("openUrl"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&url)],
        )?;
        Ok(())
    });
    result.map_err(|e| format!("Could not open link: {e}"))
}
