//! Payphone City for Android.
//!
//! A NativeActivity loads this library and calls [`android_main`], which
//! runs the same game shell as the desktop program (`ppc_app`). This crate
//! supplies only what differs on a phone:
//!
//! - folders: the app's private storage for settings, saves and pack
//!   records ([`ppc_assets::datapath::set_host_dirs`]);
//! - the bundled Windy City campaign, copied out of the APK on first run
//!   ([`windy`]);
//! - the launcher's setup actions, without desktop file dialogs ([`setup`]);
//! - the system file picker for the player's own packs ([`picker`]);
//! - gamepads and their rumble, which gilrs cannot reach here ([`pad`]);
//! - the phone's vibrator ([`vibrate`]); the touch controls are the game
//!   shell's own (`touch_controls`).
//!
//! Game data packs can be copied with `adb push` into the app's external
//! files folder (`/sdcard/Android/data/dev.hayton.payphonecity/files`); the
//! launcher finds them there.
#![cfg(target_os = "android")]
// `android_main` is exported unmangled for the activity glue to call, and
// the platform services (vibration, the file picker, gamepads) are reached
// through JNI.
#![allow(unsafe_code)]

mod browser;
mod jvm;
mod pad;
mod picker;
mod setup;
mod vibrate;
mod windy;

use ppc_app::{AndroidApp, AppConfig, NativeLoop};
use ppc_assets::Dataset;
use ppc_assets::datapath::{HostDirs, set_host_dirs};
use ppc_assets::packs;

/// What winit 0.30 logs, and otherwise ignores, when Android destroys the
/// activity. The activity's main thread then waits for `android_main` to
/// return, so the app would hang (and be reported as not responding) unless
/// the game ends. winit's `tracing` events reach `log` through tracing's
/// `log` feature.
const WINIT_DESTROY: &str = "forward onDestroy notification";

/// Logcat (tag `ppc`), watching for [`WINIT_DESTROY`] on the way.
struct Logger(android_logger::AndroidLogger);

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        self.0.enabled(metadata)
    }

    fn log(&self, record: &log::Record<'_>) {
        if record.target().starts_with("winit") && record.args().to_string().contains(WINIT_DESTROY)
        {
            ppc_app::request_exit();
        }
        self.0.log(record);
    }

    fn flush(&self) {
        self.0.flush();
    }
}

fn init_logging() {
    let logger = android_logger::AndroidLogger::new(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("ppc")
            .with_filter(
                android_logger::FilterBuilder::new()
                    .parse("info,wgpu_core=warn,wgpu_hal=warn,naga=warn")
                    .build(),
            ),
    );
    // A second `android_main` in one process finds the logger already set.
    if log::set_boxed_logger(Box::new(Logger(logger))).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    init_logging();
    std::panic::set_hook(Box::new(|info| log::error!("panic: {info}")));

    let Some(internal) = app.internal_data_path() else {
        log::error!("Android gave the app no internal storage");
        return;
    };
    let windy_city = windy::install(&app.asset_manager(), &internal.join("windy_city"));
    let drop = app.external_data_path();
    if let Some(d) = &drop
        && let Err(e) = std::fs::create_dir_all(d)
    {
        log::warn!("could not make {}: {e}", d.display());
    }
    set_host_dirs(HostDirs {
        app: internal.join("settings"),
        windy_city,
        drop,
    });

    let phone_buzz = vibrate::init(&app).then_some(vibrate::buzz as ppc_app::PhoneBuzz);
    let pad_host = pad::init(&app);
    let event_loop = match NativeLoop::android(app.clone()) {
        Ok(l) => l,
        Err(e) => {
            log::error!("could not start the event loop: {e}");
            return;
        }
    };
    picker::init(&app, event_loop.host_events());
    browser::init(&app);
    let cfg = packs::load_config();
    let config = AppConfig {
        data: None,
        game: Dataset::WindyCity,
        level: 1,
        show_menu: true,
        has_windy_bundle: ppc_app::host::windy_bundle().is_some(),
        launcher_entries: ppc_app::host::discover_launcher_entries(None, &cfg, None),
        initial_selected_id: cfg.last_selected,
        setup: Some(setup::setup),
        touch_controls: true,
        phone_buzz,
        pad_host: Some(pad_host),
        no_hd: false,
        screenshot: None,
        size: AppConfig::default().size,
    };
    if let Err(e) = event_loop.run(config) {
        log::error!("{e}");
    }
    // winit cannot make a second event loop in one process, and Android
    // keeps the process for the next launch: end it with the game.
    std::process::exit(0);
}
