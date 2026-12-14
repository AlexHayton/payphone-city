//! Browser glue: the canvas, the game files the page hands over, and the
//! touch buttons.
//!
//! The page (`crates/ppc-web/index.html`) owns the pickers, the IndexedDB
//! cache and the touch buttons, since all are plain DOM work. For an archive
//! it calls [`ppc_unpack`], which reads only the members a level needs out
//! of the chosen `File`, a slice at a time; for a folder it asks
//! [`ppc_game_path`] which files to read. Either way it passes each file to
//! Rust with [`ppc_add_file`], then calls [`ppc_files_done`]. The files never
//! leave the user's browser.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use ppc_assets::{
    Archive, ArchiveError, AssetSource, Dataset, GameIndex, MemSource, ReadAt, is_play_file,
    split_at_game_dir,
};
use ppc_sim::input::Buttons;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};
use winit::platform::web::WindowAttributesExtWebSys;
use winit::window::WindowAttributes;

type Sink = Box<dyn Fn(Box<dyn AssetSource>)>;
type PackSink = Box<dyn Fn(String, String, Arc<MemSource>, Option<Dataset>)>;
type PackRemoveSink = Box<dyn Fn(String)>;
type ProgressSink = Box<dyn Fn(Option<String>, Option<f32>)>;
type TouchSink = Box<dyn Fn(Buttons, bool)>;
type TouchStickSink = Box<dyn Fn(bool, f32, f32)>;

thread_local! {
    static CANVAS_ID: RefCell<String> = RefCell::new(String::from("ppc-canvas"));
    static FILES: RefCell<Option<MemSource>> = const { RefCell::new(None) };
    static PACK_IN_FLIGHT: RefCell<Option<(String, String, MemSource)>> = const { RefCell::new(None) };
    static SINK: RefCell<Option<Sink>> = RefCell::new(None);
    static PACK_SINK: RefCell<Option<PackSink>> = RefCell::new(None);
    static PACK_REMOVE_SINK: RefCell<Option<PackRemoveSink>> = RefCell::new(None);
    static PROGRESS_SINK: RefCell<Option<ProgressSink>> = RefCell::new(None);
    static RETURN_LAUNCHER: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
    static START_LAUNCHER: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
    static PAUSE: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
    static MAP: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
    static ABOUT: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
    static TOUCH: RefCell<Option<TouchSink>> = RefCell::new(None);
    static TOUCH_STICK: RefCell<Option<TouchStickSink>> = RefCell::new(None);
    static BRIEF_INSET: Cell<f32> = const { Cell::new(0.0) };
    static HUD_ROW: Cell<[f32; 2]> = const { Cell::new([0.0; 2]) };
    static HUD_ROW_TOP: Cell<f32> = const { Cell::new(-1.0) };
}

pub fn set_canvas_id(id: &str) {
    CANVAS_ID.with(|c| *c.borrow_mut() = id.to_string());
}

/// Where finished file sets go: the event loop.
pub fn set_data_sink(sink: impl Fn(Box<dyn AssetSource>) + 'static) {
    SINK.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

pub fn set_pack_sink(sink: impl Fn(String, String, Arc<MemSource>, Option<Dataset>) + 'static) {
    PACK_SINK.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

pub fn set_pack_remove_sink(sink: impl Fn(String) + 'static) {
    PACK_REMOVE_SINK.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

pub fn set_progress_sink(sink: impl Fn(Option<String>, Option<f32>) + 'static) {
    PROGRESS_SINK.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

pub fn set_return_launcher_sink(sink: impl Fn() + 'static) {
    RETURN_LAUNCHER.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

pub fn set_start_launcher_sink(sink: impl Fn() + 'static) {
    START_LAUNCHER.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

/// Where the touch buttons go: the event loop.
pub fn set_touch_sink(sink: impl Fn(Buttons, bool) + 'static) {
    TOUCH.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

/// Where the virtual twin-stick axes go: the event loop.
pub fn set_touch_stick_sink(sink: impl Fn(bool, f32, f32) + 'static) {
    TOUCH_STICK.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

/// Options from the page's address: `?game=london69&level=2` or `?game=windy&level=1`.
pub fn config_from_url() -> crate::AppConfig {
    let mut config = crate::AppConfig::default();
    let search = web_sys::window()
        .and_then(|w| w.location().search().ok())
        .unwrap_or_default();
    for pair in search.trim_start_matches('?').split('&') {
        match pair.split_once('=') {
            Some(("level", v)) => {
                if let Ok(n) = v.parse() {
                    config.show_menu = false;
                    config.level = n;
                }
            }
            Some(("game", v)) => {
                config.show_menu = false;
                config.game = match v.to_ascii_lowercase().as_str() {
                    "windy" | "windy_city" | "windycity" => ppc_assets::Dataset::WindyCity,
                    _ => v.parse().unwrap_or(ppc_assets::Dataset::Gta),
                };
            }
            _ => {}
        }
    }
    config
}

/// Draw into the page's canvas if it has one, else let winit append one.
pub fn attach_canvas(attrs: WindowAttributes) -> WindowAttributes {
    let id = CANVAS_ID.with(|c| c.borrow().clone());
    let canvas = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(&id))
        .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok());
    match canvas {
        Some(c) => attrs
            .with_canvas(Some(c))
            .with_prevent_default(true)
            .with_focusable(true),
        None => attrs.with_append(true),
    }
}

/// Add one game file. `path` is relative to the folder that contains
/// `GTADATA/`, e.g. `GTADATA/NYC.CMP`.
#[wasm_bindgen]
pub fn ppc_add_file(path: &str, bytes: Vec<u8>) {
    FILES.with(|f| {
        f.borrow_mut()
            .get_or_insert_with(MemSource::new)
            .insert(path, bytes)
    });
}

/// The page has added every file: load the game from them.
#[wasm_bindgen]
pub fn ppc_files_done() {
    let Some(files) = FILES.with(|f| f.borrow_mut().take()) else {
        log::warn!("no game files were added");
        return;
    };
    SINK.with(|s| match s.borrow().as_ref() {
        Some(sink) => sink(Box::new(files)),
        None => log::error!("game files arrived before the game started"),
    });
}

/// Begin streaming a named pack into the All-Stars launcher registry.
#[wasm_bindgen]
pub fn ppc_begin_pack(source_key: &str, label: &str) {
    PACK_IN_FLIGHT.with(|p| {
        *p.borrow_mut() = Some((source_key.to_string(), label.to_string(), MemSource::new()));
    });
}

/// Add a file to the pack currently being staged via [`ppc_begin_pack`].
#[wasm_bindgen]
pub fn ppc_pack_add_file(path: &str, bytes: Vec<u8>) {
    PACK_IN_FLIGHT.with(|p| {
        if let Some((_, _, mem)) = p.borrow_mut().as_mut() {
            mem.insert(path, bytes);
        }
    });
}

/// Commit the staged pack to the All-Stars launcher, optionally auto-launching
/// a dataset (`"windy"`, `"gta"`, `"london69"`, `"london61"`).
#[wasm_bindgen]
pub fn ppc_pack_done(auto_launch_dataset: Option<String>) {
    let Some((key, label, mem)) = PACK_IN_FLIGHT.with(|p| p.borrow_mut().take()) else {
        log::warn!("ppc_pack_done called without ppc_begin_pack");
        return;
    };
    let ds = auto_launch_dataset
        .as_deref()
        .and_then(|s| s.parse::<Dataset>().ok());
    PACK_SINK.with(|s| {
        if let Some(sink) = s.borrow().as_ref() {
            sink(key, label, Arc::new(mem), ds);
        }
    });
}

/// Remove a pack from the web All-Stars launcher (e.g. when user clicks "Forget").
#[wasm_bindgen]
pub fn ppc_remove_pack(source_key: &str) {
    PACK_REMOVE_SINK.with(|s| {
        if let Some(sink) = s.borrow().as_ref() {
            sink(source_key.to_string());
        }
    });
}

/// Update or clear (`progress < 0.0`) the launcher progress indicator.
#[wasm_bindgen]
pub fn ppc_launcher_progress(message: Option<String>, progress: f32) {
    let msg = message.filter(|m| !m.is_empty());
    let prog = (progress >= 0.0).then_some(progress.clamp(0.0, 1.0));
    PROGRESS_SINK.with(|s| {
        if let Some(sink) = s.borrow().as_ref() {
            sink(msg, prog);
        }
    });
}

/// Return from a game or game title menu to the top-level All-Stars launcher.
#[wasm_bindgen]
pub fn ppc_return_to_launcher() {
    RETURN_LAUNCHER.with(|s| {
        if let Some(sink) = s.borrow().as_ref() {
            sink();
        }
    });
}

/// An on-screen button went down (`down`) or up: `up`, `down`, `left`,
/// `right`, `fire`, `enter`, `jump`, `special`, `prev` or `next`.
#[wasm_bindgen]
pub fn ppc_touch(button: &str, down: bool) {
    let Some(b) = crate::controls::touch_button(button) else {
        log::warn!("no touch button {button:?}");
        return;
    };
    TOUCH.with(|t| {
        if let Some(sink) = t.borrow().as_ref() {
            sink(b, down);
        }
    });
}

/// A virtual thumbstick moved: `right` is false for the left (movement/steer)
/// stick and true for the right (aim/fire) stick; `x` and `y` are in `-1..=1`.
#[wasm_bindgen]
pub fn ppc_touch_stick(right: bool, x: f32, y: f32) {
    TOUCH_STICK.with(|t| {
        if let Some(sink) = t.borrow().as_ref() {
            sink(right, x, y);
        }
    });
}

thread_local! {
    static PACK_SCAN_STATE: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((true, false)) };
}

pub(super) fn pack_scan_state() -> (bool, bool) {
    PACK_SCAN_STATE.with(|state| state.get())
}

#[wasm_bindgen]
pub fn ppc_pack_scan_done(needs_files: bool) {
    PACK_SCAN_STATE.with(|state| state.set((false, needs_files)));
}

/// Version of the cached file set expected by [`is_play_file`].
#[wasm_bindgen]
pub fn ppc_cache_version() -> u32 {
    ppc_assets::PLAY_FILES_VERSION
}

/// For a file in a chosen folder, its game path if the menu or a level needs
/// it: `"Games/GTA/GTADATA/NYC.CMP"` is `"GTADATA/NYC.CMP"`.
#[wasm_bindgen]
pub fn ppc_game_path(relative: &str) -> Option<String> {
    split_at_game_dir(relative)
        .map(|(_, path)| path)
        .filter(|p| is_play_file(p))
}

/// The `File` the player chose, read a slice at a time: the browser hands
/// back only the bytes asked for, so a 200 MB archive is never in memory.
struct BlobReader {
    blob: web_sys::Blob,
    size: u64,
}

impl ReadAt for BlobReader {
    fn size(&self) -> u64 {
        self.size
    }

    async fn read_at(&self, offset: u64, len: usize) -> Result<Vec<u8>, ArchiveError> {
        let io = |e: JsValue| ArchiveError::Io(e.as_string().unwrap_or_else(|| format!("{e:?}")));
        let slice = self
            .blob
            .slice_with_f64_and_f64(offset as f64, (offset + len as u64) as f64)
            .map_err(io)?;
        let buf = wasm_bindgen_futures::JsFuture::from(slice.array_buffer())
            .await
            .map_err(io)?;
        let bytes = js_sys::Uint8Array::new(&buf).to_vec();
        if bytes.len() != len {
            return Err(ArchiveError::Io(format!(
                "asked for {len} bytes, the browser gave {}",
                bytes.len()
            )));
        }
        Ok(bytes)
    }
}

fn js_error(e: impl std::fmt::Display) -> JsValue {
    js_sys::Error::new(&e.to_string()).into()
}

/// Unpack the files a level needs from the game archive the player chose:
/// a RAR 5 or ZIP `File` with `GTADATA/` somewhere inside. Resolves to
/// `[[path, bytes], ...]` with game paths (`GTADATA/NYC.CMP`), or rejects
/// with an `Error` whose message says what is wrong. `progress(done, total,
/// path)` is called before each file.
#[wasm_bindgen]
pub async fn ppc_unpack(
    file: web_sys::Blob,
    progress: js_sys::Function,
) -> Result<js_sys::Array, JsValue> {
    let reader = BlobReader {
        size: file.size() as u64,
        blob: file,
    };
    let archive = Archive::open(&reader).await.map_err(js_error)?;
    let game = GameIndex::new(&archive).map_err(js_error)?;
    let wanted: Vec<(String, usize)> = game
        .files()
        .filter(|(p, _)| is_play_file(p))
        .map(|(p, i)| (p.to_string(), i))
        .collect();
    if wanted.is_empty() {
        return Err(js_error(
            "the archive's GTADATA folder has no maps or mission scripts",
        ));
    }
    let total = wanted.len() as u32;
    let out = js_sys::Array::new();
    for (n, (path, i)) in wanted.iter().enumerate() {
        let _ = progress.call3(
            &JsValue::NULL,
            &JsValue::from(n as u32),
            &JsValue::from(total),
            &JsValue::from_str(path),
        );
        let bytes = archive
            .unpack(&reader, &archive.members[*i])
            .await
            .map_err(js_error)?;
        out.push(&js_sys::Array::of2(
            &JsValue::from_str(path),
            &js_sys::Uint8Array::from(bytes.as_slice()),
        ));
    }
    log::info!(
        "{} archive: {total} game files from {:?}",
        archive.format,
        game.root
    );
    Ok(out)
}

/// Have the page import the About screen's text, which is kept out of the
/// bundle (`window.ppcLoadNotices`), and hand it to `done`.
pub fn load_notices(done: impl FnOnce(Result<crate::notices::Texts, String>) + 'static) {
    let promise = web_sys::window()
        .and_then(|w| js_sys::Reflect::get(&w, &JsValue::from_str("ppcLoadNotices")).ok())
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or("the page cannot load them".to_string())
        .and_then(|f| {
            f.call0(&JsValue::NULL)
                .map_err(js_message)?
                .dyn_into::<js_sys::Promise>()
                .map_err(js_message)
        });
    let promise = match promise {
        Ok(p) => p,
        Err(e) => return done(Err(e)),
    };
    wasm_bindgen_futures::spawn_local(async move {
        let texts = wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .map_err(js_message)
            .and_then(|v| {
                let parts: Vec<String> = js_sys::Array::from(&v)
                    .iter()
                    .filter_map(|s| s.as_string())
                    .collect();
                let [story, license, third_party, music, crates] =
                    <[String; 5]>::try_from(parts)
                        .map_err(|_| "the module is incomplete".to_string())?;
                Ok(crate::notices::Texts {
                    story,
                    license,
                    third_party,
                    music,
                    crates,
                })
            });
        done(texts);
    });
}

fn js_message(e: JsValue) -> String {
    e.dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"))
}

/// Open an external HTTP(S) URL in a new browser tab.
pub fn open_url(url: &str) {
    if let Err(e) = crate::validate_http_url(url) {
        log::warn!("{e}");
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    if let Err(e) =
        window.open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer")
    {
        log::warn!("Could not open {url}: {}", js_message(e));
    }
}

/// The page owns the touch controls. Show them once a chapter starts.
pub fn set_playing(playing: bool) {
    set_root_attr("data-playing", if playing { "true" } else { "false" });
}

/// Tell the page whether a gamepad was the last thing used: it hides the
/// touch controls until the next touch.
pub fn set_pad_in_use(pad: bool) {
    set_root_attr("data-pad", if pad { "true" } else { "false" });
}

/// The fraction of the canvas height reserved for visible touch controls.
#[wasm_bindgen]
pub fn ppc_set_brief_inset(inset: f32) {
    BRIEF_INSET.set(inset);
}

pub fn brief_inset() -> f32 {
    BRIEF_INSET.get()
}

/// The button row under the weapon icon, in fractions of the canvas height:
/// the highest its top may be (clear of the screen's edge and any notch), and
/// its height, 0 when it is not shown.
#[wasm_bindgen]
pub fn ppc_set_hud_row(min_top: f32, height: f32) {
    HUD_ROW.set([min_top, height]);
}

pub fn hud_row() -> [f32; 2] {
    HUD_ROW.get()
}

/// Tell the page where the button row under the weapon icon goes, as a
/// fraction of the canvas height. Called every frame, so it reaches the page
/// only when the row moves.
pub fn set_hud_row_top(top: f32) {
    if HUD_ROW_TOP.replace(top) != top {
        call_window_fn("ppcSetHudRowTop", Some(JsValue::from(top)));
    }
}

/// Tell the page whether Classic Controls is active (classic D-pad vs modern twin-stick).
pub fn set_classic_controls(classic: bool) {
    set_root_attr(
        "data-classic-controls",
        if classic { "true" } else { "false" },
    );
}

/// Tell the page whether the player is on foot, driving a car, or driving a tank.
pub fn set_control_mode(mode: &str) {
    set_root_attr("data-control-mode", mode);
}

/// Tell the page whether the player has another weapon to change to.
pub fn set_weapon_choice(choice: bool) {
    set_root_attr("data-weapon-choice", if choice { "true" } else { "false" });
}

fn set_root_attr(name: &str, value: &str) {
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        && el.get_attribute(name).as_deref() != Some(value)
    {
        let _ = el.set_attribute(name, value);
    }
}

fn call_window_fn(name: &str, arg: Option<JsValue>) {
    let Some(win) = web_sys::window() else {
        return;
    };
    let Ok(val) = js_sys::Reflect::get(&win, &JsValue::from_str(name)) else {
        return;
    };
    let Ok(func) = val.dyn_into::<js_sys::Function>() else {
        return;
    };
    let _ = match arg {
        Some(a) => func.call1(&win, &a),
        None => func.call0(&win),
    };
}

/// The device can buzz: a touch screen whose browser has `navigator.vibrate`.
/// Desktop Chrome has the call too but no motor, hence the touch check.
pub fn can_vibrate() -> bool {
    let Some(nav) = web_sys::window().map(|w| w.navigator()) else {
        return false;
    };
    nav.max_touch_points() > 0
        && js_sys::Reflect::get(&nav, &JsValue::from_str("vibrate")).is_ok_and(|f| f.is_function())
}

/// Buzz the phone for `ms` milliseconds, where the browser has
/// `navigator.vibrate` (not iOS Safari). Looked up rather than bound, so a
/// browser without it is skipped instead of throwing into wasm.
pub fn vibrate(ms: u32) {
    let Some(nav) = web_sys::window().map(|w| w.navigator()) else {
        return;
    };
    let Ok(func) = js_sys::Reflect::get(&nav, &JsValue::from_str("vibrate")) else {
        return;
    };
    let Ok(func) = func.dyn_into::<js_sys::Function>() else {
        return;
    };
    let _ = func.call1(&nav, &JsValue::from(ms));
}

/// Signal to the web shell that WebGL2 + egui are ready to paint the launcher.
pub fn notify_ready() {
    call_window_fn("ppcReady", None);
}

/// Tell the web shell whether the top-level All-Stars launcher is visible.
pub fn set_in_launcher(in_launcher: bool) {
    set_root_attr(
        "data-in-launcher",
        if in_launcher { "true" } else { "false" },
    );
    call_window_fn("ppcSetInLauncher", Some(JsValue::from_bool(in_launcher)));
}

/// Open the native HTML `<dialog id="import-dialog">` from the All-Stars Import card.
pub fn open_import_modal() {
    call_window_fn("ppcOpenImportModal", None);
}

/// Ask the web shell to load/fetch the built-in Windy City '93 pack.
pub fn request_windy_launch() {
    call_window_fn("ppcLaunchWindy", None);
}

pub fn set_pause_sink(f: impl Fn() + 'static) {
    PAUSE.with(|s| *s.borrow_mut() = Some(Box::new(f)));
}
#[wasm_bindgen]
pub fn ppc_pause() {
    PAUSE.with(|s| {
        if let Some(f) = s.borrow().as_ref() {
            f();
        }
    });
}

pub fn set_map_sink(f: impl Fn() + 'static) {
    MAP.with(|s| *s.borrow_mut() = Some(Box::new(f)));
}

/// The on-screen Map button: open the city map, as its key does.
#[wasm_bindgen]
pub fn ppc_map() {
    MAP.with(|s| {
        if let Some(f) = s.borrow().as_ref() {
            f();
        }
    });
}

pub fn set_about_sink(f: impl Fn() + 'static) {
    ABOUT.with(|s| *s.borrow_mut() = Some(Box::new(f)));
}

/// The page's About button: open the launcher's About screen.
#[wasm_bindgen]
pub fn ppc_open_about() {
    ABOUT.with(|s| {
        if let Some(f) = s.borrow().as_ref() {
            f();
        }
    });
}

#[wasm_bindgen]
pub fn ppc_start_launcher() {
    START_LAUNCHER.with(|s| {
        if let Some(f) = s.borrow().as_ref() {
            f();
        }
    });
}
