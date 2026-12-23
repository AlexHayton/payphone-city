//! The game shell shared by the native and web builds.
//!
//! It owns the window, the GPU surface and the frame loop. It loads a
//! level, runs the simulation at its fixed tick ([`game`]), and draws the
//! city with the player in it, followed by the camera. The backtick key shows the egui
//! debug overlay. The front end hands a selected chapter to the level loader.

mod career;
mod checkpoint;
mod controls;
mod cutscene;
mod game;
mod gamepad;
mod haptics;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
mod hud;
mod impact;
mod launcher;
mod map_view;
mod menu;
mod notices;
mod overlay;
mod pause;
#[cfg(test)]
mod popin;
mod save;
mod scene;
mod shadows;
mod sound;
mod touch_pad;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(target_arch = "wasm32")]
use std::collections::HashMap;
use std::sync::Arc;

use ppc_assets::level::{self, Level};
use ppc_assets::{AssetSource, Dataset};
use ppc_render::glam::Vec3;
use ppc_render::{FrameOutcome, Gpu, WindowSurface};
use web_time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

pub use gamepad::{GamepadState, PadHost, Rumble};
pub use launcher::preview::{PackPreview, generate_pack_preview};
pub use notices::validate_http_url;
pub use ppc_assets::DataPath;
/// The Android activity, as `android_main` receives it.
#[cfg(target_os = "android")]
pub use winit::platform::android::activity::AndroidApp;

use controls::Controls;
use game::Game;
use overlay::{Overlay, OverlayInfo, SimInfo};
use ppc_sim::input::Buttons;
use scene::Scene;

pub const TITLE: &str = "Payphone City";

/// A passively discovered or user-imported local pack shown on the native All-Stars launcher.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct LauncherEntry {
    pub source_key: String,
    pub source_label: String,
    pub data: DataPath,
    pub pack: ppc_assets::packs::DetectedPack,
    pub preview: Option<PackPreview>,
    pub removable: bool,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub enum HostSetupAction {
    PlayBuiltInWindy,
    OpenData {
        data: DataPath,
        dataset: Dataset,
        pack_id: String,
    },
    ChooseArchive,
    ChooseFolder,
    Dropped(std::path::PathBuf),
    RemovePath(std::path::PathBuf),
    OpenUrl(String),
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub enum HostSetupResult {
    Launch {
        data: DataPath,
        game: Dataset,
    },
    Imported {
        entries: Vec<LauncherEntry>,
        focus_id: Option<String>,
    },
    Removed,
}

#[cfg(not(target_arch = "wasm32"))]
pub type SetupHandler = fn(HostSetupAction) -> Result<Option<HostSetupResult>, String>;

/// What a host's own async work (Android's file picker) tells the game.
#[cfg(not(target_arch = "wasm32"))]
pub enum HostEvent {
    /// Show (or, with `None`, clear) the launcher's busy line and bar.
    Progress(Option<String>, Option<f32>),
    /// Game files arrived, as if dropped on the window: import them.
    Picked(std::path::PathBuf),
    /// The work failed: say why in the launcher.
    Failed(String),
}

/// Sends [`HostEvent`]s to the running game, from any thread.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct HostEvents(EventLoopProxy<UserEvent>);

#[cfg(not(target_arch = "wasm32"))]
impl HostEvents {
    /// Returns false once the game has ended.
    pub fn send(&self, event: HostEvent) -> bool {
        self.0.send_event(UserEvent::Host(event)).is_ok()
    }
}

/// A host's phone vibrator: buzz for `ms` milliseconds at `amplitude`
/// (`1..=255`; a vibrator without strength control ignores it).
pub type PhoneBuzz = fn(u32, u8);

/// Start-up options.
#[derive(Clone)]
pub struct AppConfig {
    /// The user's game data, if found: a folder or an archive. On the web
    /// it arrives later, from the archive or folder the player selects.
    pub data: Option<DataPath>,
    /// Which game, and which mission-file section, to load.
    pub game: Dataset,
    pub level: u32,
    pub show_menu: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub has_windy_bundle: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub launcher_entries: Vec<LauncherEntry>,
    #[cfg(not(target_arch = "wasm32"))]
    pub initial_selected_id: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    pub setup: Option<SetupHandler>,
    /// Draw the on-screen touch controls in the game (Android). The web
    /// page draws its own.
    #[cfg(not(target_arch = "wasm32"))]
    pub touch_controls: bool,
    /// The phone's vibrator (Android), for the Vibration option.
    #[cfg(not(target_arch = "wasm32"))]
    pub phone_buzz: Option<PhoneBuzz>,
    /// Gamepads the host reads itself (Android), in place of gilrs.
    #[cfg(not(target_arch = "wasm32"))]
    pub pad_host: Option<gamepad::PadHost>,
    /// `--nohd`: ignore HD packs even if present.
    pub no_hd: bool,
    /// Save the first frame of the city here as a PNG, then quit. Native only.
    pub screenshot: Option<std::path::PathBuf>,
    /// The window's size in logical pixels.
    pub size: (u32, u32),
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            data: None,
            game: Dataset::Gta,
            level: 1,
            show_menu: true,
            #[cfg(not(target_arch = "wasm32"))]
            has_windy_bundle: false,
            #[cfg(not(target_arch = "wasm32"))]
            launcher_entries: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            initial_selected_id: None,
            #[cfg(not(target_arch = "wasm32"))]
            setup: None,
            #[cfg(not(target_arch = "wasm32"))]
            touch_controls: false,
            #[cfg(not(target_arch = "wasm32"))]
            phone_buzz: None,
            #[cfg(not(target_arch = "wasm32"))]
            pad_host: None,
            no_hd: false,
            screenshot: None,
            size: (1280, 800),
        }
    }
}

/// Messages to the event loop from async work.
enum UserEvent {
    #[cfg(not(target_arch = "wasm32"))]
    FoldersScanned(Vec<LauncherEntry>),
    /// The GPU finished initialising (async on the web).
    GpuReady(Box<Result<(Gpu, WindowSurface), ppc_render::GpuError>>),
    /// The web build's archive or folder picker delivered the game files.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    DataReady(Box<dyn AssetSource>),
    #[cfg(target_arch = "wasm32")]
    WebPackReady {
        source_key: String,
        label: String,
        source: Arc<ppc_assets::MemSource>,
        auto_launch: Option<Dataset>,
    },
    #[cfg(target_arch = "wasm32")]
    WebPackRemoved(String),
    #[cfg(target_arch = "wasm32")]
    LauncherProgress(Option<String>, Option<f32>),
    #[cfg(target_arch = "wasm32")]
    ReturnToLauncher,
    #[cfg(target_arch = "wasm32")]
    StartLauncher,
    /// An on-screen button went down or up (the web page's touch buttons).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Touch(ppc_sim::input::Buttons, bool),
    /// A virtual thumbstick moved on the web page's twin-stick touch overlay.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    TouchStick(bool, f32, f32),
    #[cfg(target_arch = "wasm32")]
    Pause,
    #[cfg(target_arch = "wasm32")]
    Map,
    /// The web page's About button.
    #[cfg(target_arch = "wasm32")]
    About,
    #[cfg(not(target_arch = "wasm32"))]
    Host(HostEvent),
}

struct App {
    config: AppConfig,
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
    gfx: Option<(Gpu, WindowSurface)>,
    overlay: Option<Overlay>,
    in_launcher: bool,
    launcher: launcher::Launcher,
    #[cfg(not(target_arch = "wasm32"))]
    native_entries: Vec<LauncherEntry>,
    #[cfg(target_arch = "wasm32")]
    web_sources: HashMap<String, (String, Arc<ppc_assets::MemSource>)>,
    /// Loaded before the GPU was ready; becomes a [`Scene`] when it is.
    pending: Option<Level>,
    pending_hud: Option<(ppc_render::hud::HudFonts, Option<ppc_formats::fxt::Fxt>)>,
    menu: Option<menu::Menu>,
    pause: pause::PauseMenu,
    pause_art: Option<menu::art::Art>,
    playing_career: Option<save::CareerSave>,
    fingerprint: Vec<u8>,
    restored: Option<(Game, hud::HudState)>,
    retry_checkpoint: Option<checkpoint::Checkpoint>,
    notice_until: Option<Instant>,
    #[cfg(target_arch = "wasm32")]
    pending_ack: Option<(u32, checkpoint::Kind)>,
    /// Retained while in-game so radio tracks can be read on demand.
    source: Option<Box<dyn AssetSource>>,
    audio: ppc_audio::Audio,
    sound_state: sound::SoundState,
    music_mode: u8,
    text_speed: u8,
    scene: Option<Scene>,
    game: Option<Game>,
    hud: Option<hud::HudState>,
    controls: Controls,
    gamepad: gamepad::GamepadInput,
    /// The Vibration option: gamepad rumble and phone buzz for game events.
    vibration: bool,
    phone_haptics: haptics::PhoneHaptics,
    /// The on-screen touch controls, where the app draws them itself.
    touch: Option<touch_pad::TouchUi>,
    /// Shown in the overlay: why there is no city, for instance.
    status: String,
    started: Instant,
    last_frame: Instant,
    /// The window is hidden: draw nothing, and probe slowly in case the
    /// platform never says it is visible again.
    occluded: bool,
    stats: FrameStats,
    ssr_governor: SsrGovernor,
}

impl App {
    fn new(config: AppConfig, proxy: EventLoopProxy<UserEvent>) -> Self {
        let centre = 128.0 * 64.0;
        #[allow(unused_mut)]
        let mut audio = if config.screenshot.is_some() {
            ppc_audio::Audio::silent()
        } else {
            ppc_audio::Audio::new()
        };
        if config.screenshot.is_none() {
            match save::audio_volumes() {
                Ok(Some((sound, music))) => {
                    audio.set_sound_volume(sound);
                    audio.set_music_volume(music);
                }
                Ok(None) => {}
                Err(e) => log::warn!("could not load saved audio volumes: {e}"),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let in_launcher = config.data.is_none() && config.setup.is_some();
        #[cfg(target_arch = "wasm32")]
        let in_launcher = config.show_menu;

        let launcher = launcher::Launcher::new(cfg!(target_arch = "wasm32"));
        #[cfg(not(target_arch = "wasm32"))]
        let native_entries = {
            let entries = config.launcher_entries.clone();
            if config.has_windy_bundle
                && let Some(dir) = ppc_assets::find_windy_city_dir()
                && let Ok(dp) = DataPath::check(&dir, ppc_assets::DataPathOrigin::BesideProgram)
                && let Ok(src) = dp.open()
            {
                audio.load_frontend_sfx(src.as_ref(), Dataset::WindyCity);
            }
            entries
        };

        #[cfg(not(target_arch = "wasm32"))]
        let (phone_buzz, pad_host) = (config.phone_buzz, config.pad_host);
        #[cfg(target_arch = "wasm32")]
        let (phone_buzz, pad_host) = (None, None);
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut app = Self {
            config,
            proxy,
            window: None,
            gfx: None,
            overlay: None,
            in_launcher,
            launcher,
            #[cfg(not(target_arch = "wasm32"))]
            native_entries,
            #[cfg(target_arch = "wasm32")]
            web_sources: HashMap::new(),
            pending: None,
            pending_hud: None,
            menu: None,
            pause: pause::PauseMenu::new(),
            pause_art: None,
            playing_career: None,
            fingerprint: vec![],
            restored: None,
            retry_checkpoint: None,
            notice_until: None,
            #[cfg(target_arch = "wasm32")]
            pending_ack: None,
            source: None,
            audio,
            sound_state: sound::SoundState::default(),
            music_mode: 0,
            text_speed: 2,
            scene: None,
            game: None,
            hud: None,
            controls: Controls::new(Vec3::new(centre, centre, 128.0)),
            gamepad: gamepad::GamepadInput::new(pad_host),
            vibration: true,
            phone_haptics: haptics::PhoneHaptics::new(phone_buzz),
            touch: None,
            status: String::new(),
            started: Instant::now(),
            last_frame: Instant::now(),
            occluded: false,
            stats: FrameStats::new(),
            ssr_governor: SsrGovernor::default(),
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let focus = app.config.initial_selected_id.clone();
            app.rebuild_native_launcher(focus.as_deref());
            if app.config.touch_controls {
                app.touch = Some(touch_pad::TouchUi::new());
            }
        }
        app
    }

    /// A chapter is being played with nothing over it (or not): the touch
    /// controls show only then.
    fn set_playing(&mut self, playing: bool) {
        #[cfg(target_arch = "wasm32")]
        web::set_playing(playing);
        if let Some(t) = self.touch.as_mut() {
            t.playing = playing;
            if !playing {
                let out = t.pad.release_all();
                self.apply_touch(out);
            }
        }
    }

    /// Carry out what the on-screen controls asked for.
    fn apply_touch(&mut self, out: Vec<touch_pad::Output>) {
        use touch_pad::Output;
        for o in out {
            match o {
                Output::Button(b, down) => self.controls.touch(b, down),
                Output::Stick { right, x, y } => self.controls.touch_stick(right, x, y),
                Output::Pause => {
                    if self.game.is_some() && self.menu.is_none() && !self.in_launcher {
                        self.pause_game();
                    }
                }
                Output::Map => {
                    if !self.in_launcher {
                        self.open_map();
                    }
                }
            }
        }
    }

    fn create_window(&mut self, event_loop: &ActiveEventLoop) {
        let attrs = Window::default_attributes().with_title(TITLE);
        // A size only for a desktop window. On the web winit would pin the
        // canvas to it with an inline style, overriding the page's
        // full-window sizing: a phone then shows only the canvas's top-left
        // corner, as if zoomed in, with the player off-screen.
        #[cfg(not(target_arch = "wasm32"))]
        let attrs = attrs
            .with_inner_size(winit::dpi::LogicalSize::new(
                f64::from(self.config.size.0),
                f64::from(self.config.size.1),
            ))
            .with_window_icon(load_window_icon());
        #[cfg(target_arch = "wasm32")]
        let attrs = web::attach_canvas(attrs);

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("could not create the window: {e}");
                event_loop.exit();
                return;
            }
        };
        window.set_cursor_visible(false);
        let size = window.inner_size();
        let init = Gpu::new(window.clone(), size.width, size.height);
        self.window = Some(window);

        #[cfg(not(target_arch = "wasm32"))]
        {
            let result = pollster::block_on(init);
            let _ = self.proxy.send_event(UserEvent::GpuReady(Box::new(result)));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let proxy = self.proxy.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let _ = proxy.send_event(UserEvent::GpuReady(Box::new(init.await)));
            });
        }
    }

    fn has_launcher(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.config.setup.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            true
        }
    }

    fn return_to_launcher(&mut self) {
        self.audio.stop_music();
        self.audio.pause_game(false);
        self.menu = None;
        self.game = None;
        self.scene = None;
        self.hud = None;
        self.source = None;
        self.pause.close();
        self.pause_art = None;
        self.playing_career = None;
        self.retry_checkpoint = None;
        self.status.clear();
        self.in_launcher = true;
        if let Some(w) = &self.window {
            w.set_title(TITLE);
            w.request_redraw();
        }
        self.set_playing(false);
        #[cfg(target_arch = "wasm32")]
        {
            web::set_in_launcher(true);
            if let Some((_, src)) = self.web_sources.get("windy") {
                self.audio
                    .load_frontend_sfx(src.as_ref(), Dataset::WindyCity);
            }
            self.start_launcher_music();
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn start_launcher_music(&mut self) {
        let Some(card) = self.launcher.cards.get(self.launcher.selected) else {
            return;
        };
        let (source_key, dataset) = match &card.kind {
            launcher::LauncherCardKind::BuiltInWindy { .. } => ("windy", Dataset::WindyCity),
            launcher::LauncherCardKind::External {
                pack, source_key, ..
            } => (source_key.as_str(), pack.dataset),
            launcher::LauncherCardKind::ImportExternal => return,
        };
        let Some((_, source)) = self.web_sources.get(source_key) else {
            return;
        };
        self.audio.load_frontend_sfx(source.as_ref(), dataset);
        if let Some(bytes) = ppc_audio::frontend::load_menu_music(source.as_ref(), dataset) {
            self.audio.play_music_ogg(bytes, true, 0.0);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn rebuild_native_launcher(&mut self, select_id: Option<&str>) {
        let mut linked_seen = std::collections::BTreeSet::new();
        let mut linked = Vec::new();
        let mut cards = Vec::new();
        for entry in &self.native_entries {
            if linked_seen.insert(entry.source_key.clone()) {
                linked.push(launcher::LinkedPathEntry {
                    source_key: entry.source_key.clone(),
                    path_display: entry.data.root.display().to_string(),
                    removable: entry.removable,
                });
            }
            cards.push((
                launcher::LauncherCard {
                    id: entry.pack.id.clone(),
                    kind: launcher::LauncherCardKind::External {
                        pack: Box::new(entry.pack.clone()),
                        source_key: entry.source_key.clone(),
                        source_label: entry.source_label.clone(),
                        removable: entry.removable,
                    },
                    preview: None,
                },
                entry.preview.clone(),
            ));
        }
        self.launcher
            .rebuild_cards(self.config.has_windy_bundle, cards, linked, select_id);
    }

    #[cfg(target_arch = "wasm32")]
    fn rebuild_web_launcher(&mut self, select_id: Option<&str>) {
        let mut cards = Vec::new();
        let mut linked = Vec::new();
        let mut has_windy = false;
        let mut keys: Vec<String> = self.web_sources.keys().cloned().collect();
        keys.sort();
        for key in keys {
            let Some((label, src)) = self.web_sources.get(&key) else {
                continue;
            };
            let packs = ppc_assets::packs::inspect_source(src.as_ref());
            for pack in packs {
                if pack.dataset == Dataset::WindyCity {
                    has_windy = true;
                    continue;
                }
                let prev = launcher::preview::generate_pack_preview(src.as_ref(), &pack);
                cards.push((
                    launcher::LauncherCard {
                        id: pack.id.clone(),
                        kind: launcher::LauncherCardKind::External {
                            pack: Box::new(pack),
                            source_key: key.clone(),
                            source_label: label.clone(),
                            removable: true,
                        },
                        preview: None,
                    },
                    Some(prev),
                ));
            }
            if key != "windy" {
                linked.push(launcher::LinkedPathEntry {
                    source_key: key,
                    path_display: label.clone(),
                    removable: true,
                });
            }
        }
        self.launcher
            .rebuild_cards(has_windy, cards, linked, select_id);
    }

    fn handle_launcher_action(
        &mut self,
        action: launcher::LauncherAction,
        event_loop: &ActiveEventLoop,
    ) {
        use launcher::LauncherAction;
        match action {
            LauncherAction::None => {}
            LauncherAction::Quit => {
                self.audio.stop_music();
                #[cfg(not(target_arch = "wasm32"))]
                event_loop.exit();
                #[cfg(target_arch = "wasm32")]
                let _ = event_loop;
            }
            LauncherAction::LaunchBuiltInWindy => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.run_host_action(HostSetupAction::PlayBuiltInWindy);
                }
                #[cfg(target_arch = "wasm32")]
                {
                    if let Some((_, src)) = self.web_sources.get("windy").cloned() {
                        self.in_launcher = false;
                        self.config.game = Dataset::WindyCity;
                        self.config.show_menu = true;
                        web::set_in_launcher(false);
                        self.accept_data(Box::new(src));
                    } else {
                        self.launcher
                            .set_loading(Some("Loading Windy City '93…".into()), Some(0.05));
                        web::request_windy_launch();
                    }
                }
            }
            LauncherAction::LaunchExternal {
                source_key,
                dataset,
            } => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if let Some(entry) = self
                        .native_entries
                        .iter()
                        .find(|e| e.source_key == source_key && e.pack.dataset == dataset)
                        .cloned()
                    {
                        self.run_host_action(HostSetupAction::OpenData {
                            data: entry.data,
                            dataset,
                            pack_id: entry.pack.id,
                        });
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    if let Some((_, src)) = self.web_sources.get(&source_key).cloned() {
                        self.in_launcher = false;
                        self.config.game = dataset;
                        self.config.show_menu = true;
                        web::set_in_launcher(false);
                        self.accept_data(Box::new(src));
                    }
                }
            }
            LauncherAction::OpenImport => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.launcher.import_modal_open = true;
                }
                #[cfg(target_arch = "wasm32")]
                {
                    web::open_import_modal();
                }
            }
            LauncherAction::ImportChooseFolder => {
                #[cfg(not(target_arch = "wasm32"))]
                self.run_host_action(HostSetupAction::ChooseFolder);
            }
            LauncherAction::ImportChooseArchive => {
                #[cfg(not(target_arch = "wasm32"))]
                self.run_host_action(HostSetupAction::ChooseArchive);
            }
            LauncherAction::RemovePack(source_key) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if let Some(pos) = self
                        .native_entries
                        .iter()
                        .position(|e| e.source_key == source_key)
                    {
                        let path = self.native_entries[pos].data.root.clone();
                        self.native_entries.retain(|e| e.source_key != source_key);
                        self.run_host_action(HostSetupAction::RemovePath(path));
                        self.rebuild_native_launcher(None);
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.web_sources.remove(&source_key);
                    self.rebuild_web_launcher(None);
                }
            }
            LauncherAction::OpenUrl(url) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.run_host_action(HostSetupAction::OpenUrl(url));
                }
                #[cfg(target_arch = "wasm32")]
                {
                    web::open_url(&url);
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run_host_action(&mut self, action: HostSetupAction) {
        let Some(handler) = self.config.setup else {
            return;
        };
        match handler(action) {
            Ok(Some(HostSetupResult::Launch { data, game })) => match data.open() {
                Ok(src) => {
                    self.in_launcher = false;
                    self.launcher.import_modal_open = false;
                    self.config.game = game;
                    self.config.show_menu = true;
                    self.config.data = Some(data);
                    self.accept_data(src);
                }
                Err(e) => self.status = e.to_string(),
            },
            Ok(Some(HostSetupResult::Imported { entries, focus_id })) => {
                self.status.clear();
                self.launcher.import_modal_open = false;
                for e in entries {
                    let exists = self.native_entries.iter().any(|existing| {
                        existing.source_key == e.source_key
                            && existing.pack.dataset == e.pack.dataset
                    });
                    if !exists {
                        self.native_entries.push(e);
                    }
                }
                self.rebuild_native_launcher(focus_id.as_deref());
            }
            Ok(Some(HostSetupResult::Removed)) => {
                self.status.clear();
            }
            Ok(None) => {}
            Err(e) => self.status = e,
        }
    }

    /// Play a menu's sounds, each with its buzz on the pad or phone in hand
    /// when `vibration` is on.
    fn menu_feedback(&mut self, sounds: Vec<ppc_audio::MenuSfx>, vibration: bool) {
        let route = haptics::menu_route(vibration, self.controls.last_device);
        for sfx in sounds {
            self.audio.play_menu(sfx);
            let r = haptics::menu_rumble(sfx);
            if route.pad {
                self.gamepad.rumble(r);
            }
            if route.phone {
                self.phone_haptics.buzz(r);
            }
        }
    }

    fn apply_options(&mut self, options: &career::Options) {
        self.controls.bindings.clone_from(&options.keybindings);
        self.controls.classic_controls = options.classic_controls;
        self.vibration = options.vibration;
        #[cfg(target_arch = "wasm32")]
        web::set_classic_controls(options.classic_controls);
        if let Some(t) = self.touch.as_mut() {
            t.ctx.classic = options.classic_controls;
        }
        self.music_mode = options.music_mode;
        self.audio.radio.music_mode = options.music_mode;
        self.text_speed = options.text_speed;
        self.audio.set_sound_volume(options.sound_volume);
        self.audio.set_music_volume(options.music_volume);
        if let Some(overlay) = &mut self.overlay {
            overlay.hud_filter = options.hud_filter;
            overlay.atmosphere.set_quality(options.effects);
        }
    }

    fn accept_data(&mut self, src: Box<dyn AssetSource>) {
        self.audio.pause_game(false);
        self.playing_career = None;
        self.retry_checkpoint = None;
        self.pause.retry = false;
        self.notice_until = None;
        self.pause.close();
        self.pause.map.invalidate_texture();
        self.pause_art = None;
        if self.config.show_menu {
            self.game = None;
            self.scene = None;
            self.hud = None;
            self.source = None;
            self.status.clear();
            self.set_playing(false);
            let menu = menu::Menu::new(src, Some(self.config.game));
            self.config.game = menu.dataset;
            self.apply_options(&menu.save.career.options);
            self.audio.start_menu(
                menu.source.as_ref(),
                menu.dataset,
                menu.sound_volume(),
                menu.music_volume(),
            );
            self.menu = Some(menu);
        } else {
            let detected = ppc_assets::Datasets::detect(src.as_ref());
            if !detected.has(self.config.game)
                && let Some(&first) = detected.present.first()
            {
                self.config.game = first;
            }
            if self.config.screenshot.is_none() {
                let save = save::CareerSave::open(src.as_ref(), save::platform_store());
                self.apply_options(&save.career.options);
                self.playing_career = Some(save);
            }
            self.pause_art = Some(menu::art::Art::load(src.as_ref(), self.config.game));
            self.load_level(src.as_ref());
            self.source = Some(src);
        }
    }

    /// Read the configured level from `src`. Errors become the overlay's
    /// status line.
    fn load_level(&mut self, src: &dyn AssetSource) {
        let result = level::find(src, self.config.game, self.config.level)
            .and_then(|files| Level::load(src, files));
        match result {
            Ok(level) => {
                self.fingerprint = checkpoint::identity(src, &level).unwrap_or_default();
                self.install_level(src, level);
            }
            Err(e) => {
                log::error!("{e}");
                self.status = e.to_string();
            }
        }
    }

    fn install_level(&mut self, src: &dyn AssetSource, level: Level) {
        log::info!(
            "level [{}] {}: {} with {}",
            level.files.section,
            level.files.name,
            level.files.map,
            level.style_path
        );
        if let Some(w) = &self.window {
            w.set_title(&format!("{TITLE}: {}", level.files.name));
        }
        self.status.clear();
        self.audio.load_level(
            src,
            self.config.game,
            level.map.sample_number,
            self.music_mode,
        );
        self.sound_state.reset();
        self.pending_hud = Some((
            hud::load_fonts(src, self.config.game),
            hud::load_fxt(src, self.config.game),
        ));
        self.pending = Some(level);
        self.build_scene();
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.status = text.into();
        self.notice_until =
            Some(Instant::now() + Duration::from_secs(if error { 86400 } else { 4 }));
    }

    fn refresh_slots(&mut self) {
        if let Some(save) = &self.playing_career {
            match save.checkpoints(save.career.current_slot, self.config.game) {
                Ok(mut slots) => {
                    if let Some(src) = self.source.as_deref() {
                        checkpoint::check_slots(
                            &mut slots,
                            src,
                            self.config.game,
                            Some((self.config.level, &self.fingerprint)),
                        );
                    }
                    self.pause.slots = slots;
                }
                Err(e) => {
                    self.pause.slots.clear();
                    self.notify(e, true);
                }
            }
        }
    }

    fn resume(&mut self) {
        self.pause.close();
        self.controls.clear_held();
        self.audio.pause_game(false);
        self.controls.paused = false;
        self.last_frame = Instant::now();
        self.set_playing(true);
    }

    fn pause_game(&mut self) {
        self.controls.clear_held();
        self.controls.paused = false;
        self.audio.pause_game(true);
        self.pause.open_root();
        self.refresh_slots();
        self.set_playing(false);
    }

    /// Open the Map Screen straight from gameplay; closing it returns to play.
    fn open_map(&mut self) {
        if self.menu.is_none()
            && !self.pause.open
            && let Some(g) = &self.game
        {
            self.controls.clear_held();
            self.audio.pause_game(true);
            self.pause.open_map(&g.world, true);
            self.set_playing(false);
        }
    }

    /// The result screen, once the chapter has ended. A chapter passed just
    /// now (`fresh`) shows its cut-scene first, as GTA8 does.
    fn show_result(&mut self, fresh: bool) {
        let Some(result) = self.game.as_ref().and_then(|g| g.world.chapter_result) else {
            return;
        };
        self.pause_game();
        self.pause.page = pause::PausePage::Result;
        let scene = cutscene::index_of(self.config.game, self.config.level).filter(|_| result == 1);
        self.pause.cutscene_replay = scene.is_some();
        if fresh && let Some(i) = scene {
            self.play_cutscene(i);
        }
    }

    /// Load and start chapter `index`'s cut-scene over the paused game.
    fn play_cutscene(&mut self, index: usize) {
        let scene = self
            .source
            .as_deref()
            .and_then(|src| cutscene::Cutscene::load(src, self.config.game, index));
        match scene {
            Some(scene) => self.pause.play_cutscene(scene),
            None => self.pause.cutscene_replay = false,
        }
    }

    fn cutscene_audio(&mut self, audio: cutscene::CutsceneAudio) {
        match audio {
            cutscene::CutsceneAudio::Start(wav) => {
                self.audio.play_cutscene(wav);
            }
            cutscene::CutsceneAudio::Stop => self.audio.stop_cutscene(),
        }
    }

    fn title(&mut self) {
        if let Some(src) = self.source.take() {
            self.audio.stop_music();
            self.config.show_menu = true;
            // Menu::resolve_dataset handles missing packs. Keep the active
            // expansion when the same source also contains the base game.
            self.accept_data(src);
        }
    }
    fn capture(&mut self, job: Option<i32>) {
        let (Some(g), Some(hud), Some(scene)) = (&self.game, &self.hud, &self.scene) else {
            return;
        };
        if job.is_none()
            && let Some(reason) = checkpoint::unavailable(&g.world)
        {
            self.notify(reason, true);
            return;
        }
        if self.fingerprint.is_empty() {
            self.notify("Cannot identify the game data", true);
            return;
        }
        match checkpoint::Checkpoint::capture(&g.world, hud, &scene.level, &self.fingerprint, job) {
            Ok(cp) => {
                self.retry_checkpoint = Some(cp);
                self.persist_checkpoint();
            }
            Err(e) => self.notify(e, true),
        }
    }

    fn persist_checkpoint(&mut self) {
        let (Some(cp), Some(save)) = (&self.retry_checkpoint, &mut self.playing_career) else {
            return;
        };
        let kind = cp.meta.kind;
        match save.write_checkpoint(self.config.game, cp) {
            Ok(()) => {
                self.pause.retry = false;
                #[cfg(target_arch = "wasm32")]
                {
                    self.pending_ack = Some((save::browser::ticket(), kind));
                    self.notify("Saving…", false);
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.retry_checkpoint = None;
                    self.notify(
                        if kind == checkpoint::Kind::Quick {
                            "Quicksaved"
                        } else {
                            "Mission autosaved"
                        },
                        false,
                    );
                }
                self.refresh_slots();
            }
            Err(e) => {
                self.pause.retry = true;
                self.notify(format!("Save failed: {e}"), true);
            }
        }
    }

    fn load_checkpoint(&mut self, choice: Option<checkpoint::Kind>) -> Result<(), String> {
        let (src, save) = if let Some(menu) = &self.menu {
            (menu.source.as_ref(), &menu.save)
        } else {
            (
                self.source.as_deref().ok_or("No game data")?,
                self.playing_career.as_ref().ok_or("No career")?,
            )
        };
        let dataset = if let Some(menu) = &self.menu {
            menu.dataset
        } else {
            self.config.game
        };
        let kind = match choice {
            Some(kind) => kind,
            None => {
                let slots = save.checkpoints(save.career.current_slot, dataset)?;
                if slots.iter().any(|s| s.kind == checkpoint::Kind::Quick) {
                    checkpoint::Kind::Quick
                } else {
                    checkpoint::Kind::Auto
                }
            }
        };
        let cp = save.read_checkpoint(dataset, kind)?;
        let level = level::find(src, dataset, cp.meta.section)
            .and_then(|f| Level::load(src, f))
            .map_err(|e| e.to_string())?;
        let fingerprint = checkpoint::identity(src, &level)?;
        let restored = cp.restore(&level, &fingerprint)?;
        if let Some(m) = self.menu.take() {
            self.apply_options(&m.save.career.options);
            self.source = Some(m.source);
            self.playing_career = Some(m.save);
            self.pause_art = Some(m.art);
        }
        self.config.game = dataset;
        self.config.level = cp.meta.section;
        self.fingerprint = fingerprint;
        self.restored = Some(restored);
        let src = self.source.take().ok_or("No game data")?;
        self.install_level(src.as_ref(), level);
        self.source = Some(src);
        self.resume();
        self.show_result(false);
        self.notify(format!("Loaded {}", kind.label()), false);
        Ok(())
    }

    fn request_load(&mut self, choice: Option<checkpoint::Kind>) {
        #[cfg(target_arch = "wasm32")]
        if self.pending_ack.is_some() {
            self.notify("Finish saving before loading", false);
            return;
        }
        if let Err(e) = self.load_checkpoint(choice) {
            self.notify(format!("Load failed: {e}"), true);
        }
    }

    /// Turn a pending level into a scene once the GPU is up.
    fn build_scene(&mut self) {
        // Check the GPU first: taking the level when there is no GPU yet
        // would drop it.
        let Some((gpu, surface)) = self.gfx.as_ref() else {
            return;
        };
        let Some(level) = self.pending.take() else {
            return;
        };
        let started = Instant::now();
        let (game, restored_hud) = match self.restored.take() {
            Some((g, h)) => (g, Some(h)),
            None => (Game::new(&level), None),
        };
        self.controls.jump_to(game.frame().follow.pos);
        self.audio.pause_game(false);
        self.controls.clear_held();
        self.controls.paused = false;
        self.pause.close();
        self.pause.map.invalidate_texture();
        self.game = Some(game);
        // `set_playing`, inline: the GPU is borrowed.
        #[cfg(target_arch = "wasm32")]
        web::set_playing(true);
        if let Some(t) = self.touch.as_mut() {
            t.playing = true;
        }
        let (hud_fonts, fxt) = self.pending_hud.take().unwrap_or_default();
        let hud_filter = self
            .overlay
            .as_ref()
            .map_or(ppc_render::hud::HudFilter::SmoothHd, |o| o.hud_filter);
        self.hud = Some(if let Some(mut h) = restored_hud {
            h.fxt = fxt;
            h.text_speed = self.text_speed.into();
            h
        } else {
            hud::HudState::new(fxt, self.text_speed)
        });
        let world = &self.game.as_ref().expect("the game is made above").world;
        let mut scene = Scene::new(
            gpu,
            surface.format(),
            surface.size(),
            level,
            world,
            hud_fonts,
            hud_filter,
        );
        if let Some(img) = scene.map_image.take() {
            self.pause
                .map
                .set_city_image(scene.level.files.name.clone(), img);
        }
        self.scene = Some(scene);
        // Every level starts in clear weather, however long the menus took.
        if let Some(o) = &mut self.overlay {
            o.atmosphere
                .restart_weather(self.started.elapsed().as_secs_f64());
        }
        log::info!("city uploaded in {} ms", started.elapsed().as_millis());
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// How often to retry drawing while the window is hidden.
    const OCCLUDED_PROBE: Duration = Duration::from_millis(250);

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_arch = "wasm32")]
        if let Some((ticket, kind)) = self.pending_ack {
            match save::browser::status(ticket) {
                1 => {
                    self.pending_ack = None;
                    self.retry_checkpoint = None;
                    self.pause.retry = false;
                    self.notify(
                        if kind == checkpoint::Kind::Quick {
                            "Quicksaved"
                        } else {
                            "Mission autosaved"
                        },
                        false,
                    );
                }
                -1 if !self.pause.retry => {
                    self.pause.retry = true;
                    self.notify("Save failed. Open the pause menu to retry.", true);
                }
                _ => {}
            }
        }
        let now = Instant::now();
        let elapsed = now - self.last_frame;
        self.last_frame = now;
        let mut gp_nav = self.gamepad.poll();
        if gp_nav.any() || self.gamepad.state.any_input() {
            self.audio.unlock();
        }
        self.controls.set_gamepad(self.gamepad.state);
        // The Vibration option shows only where something can vibrate.
        if let Some(menu) = &mut self.menu {
            menu.vibration_supported = self.gamepad.state.rumble || self.phone_haptics.supported;
        }
        // Gamepad Start toggles pause during gameplay.
        if gp_nav.pause && self.menu.is_none() && !self.pause.open && self.game.is_some() {
            self.pause_game();
            // The press opened the menu: it must not reach the menu as
            // Escape this frame, and close it again.
            gp_nav.pause = false;
        }
        // Direct Map hotkey (`M` by default) or gamepad Select: open the Map Screen straight from gameplay.
        if self.controls.take_map_toggle() || gp_nav.map {
            self.open_map();
        }
        let pause_open = self.pause.open;
        let effective_paused = self.controls.paused || pause_open;
        // Paused, no time reaches the simulation, so none is owed after.
        let sim_us = if effective_paused {
            0
        } else {
            elapsed.as_micros() as u64
        };
        let play_ctx =
            self.game
                .as_ref()
                .map_or_else(Default::default, |g| controls::PlayContext {
                    driving: g.world.doing == ppc_sim::world::Doing::Driving,
                    vehicle_aim: g.world.driving_tank() || g.world.can_drive_by(),
                });
        if self.menu.is_none()
            && !pause_open
            && let Some(g) = &self.game
        {
            let mode = if play_ctx.vehicle_aim {
                touch_pad::Mode::Tank
            } else if play_ctx.driving {
                touch_pad::Mode::Car
            } else {
                touch_pad::Mode::Foot
            };
            #[cfg(target_arch = "wasm32")]
            {
                web::set_weapon_choice(g.world.arms.can_cycle());
                web::set_control_mode(match mode {
                    touch_pad::Mode::Tank => "tank",
                    touch_pad::Mode::Car => "car",
                    touch_pad::Mode::Foot => "foot",
                });
            }
            if let Some(t) = self.touch.as_mut() {
                t.ctx.mode = mode;
                t.ctx.weapon_choice = g.world.arms.can_cycle();
            }
        }
        if let (Some(g), Some((_, surface))) = (self.game.as_ref(), self.gfx.as_ref()) {
            let pos = ppc_render::sprites::from_sim(g.world.player_pos());
            self.controls.update_mouse_aim(
                &self.controls.camera(),
                surface.size(),
                Vec3::from(pos),
            );
        }
        let input = self.controls.input_for(play_ctx);
        let radio_next = self.controls.take_radio_next()
            || (gp_nav.radio_next && self.menu.is_none() && !pause_open);
        let (rep_pager, show_area, rep_brief) = self.controls.take_hud_keys();
        let mut completed_job = None;
        let mut frame_rumble = gamepad::Rumble::default();
        let frame = self.game.as_mut().map(|g| {
            let was_over = g.world.game_over;
            let ticks = if effective_paused {
                0
            } else {
                g.advance(sim_us, input)
            };
            completed_job = g.world.completed_job.take();
            if !was_over
                && g.world.game_over
                && self.config.show_menu
                && let Some(save) = &mut self.playing_career
            {
                if matches!(self.config.game, Dataset::London69 | Dataset::London61) {
                    save.career.record_london(
                        self.config.game,
                        self.config.level,
                        g.world.score.score,
                        false,
                    );
                } else if let Some(level) = menu::SECTIONS
                    .iter()
                    .position(|&id| id == self.config.level)
                {
                    save.career.record_result(level, g.world.score.score, false);
                }
                save.commit();
                if !save.error.is_empty() {
                    self.status.clone_from(&save.error);
                }
            }
            let (brief_chatter, brief_speaking) =
                if let (Some(hud), Some(scene)) = (self.hud.as_mut(), self.scene.as_ref()) {
                    if rep_pager {
                        hud.repeat_pager();
                    }
                    if show_area {
                        hud.show_area(&g.world);
                    }
                    if rep_brief {
                        hud.repeat_brief();
                    }
                    hud.tick(&mut g.world, &scene.hud_renderer, ticks);
                    (hud.take_brief_chatter(), hud.is_voice_brief_active())
                } else {
                    (None, false)
                };
            frame_rumble = sound::tick(
                &mut self.audio,
                &mut self.sound_state,
                &mut g.world,
                self.source.as_deref(),
                elapsed.as_secs_f64(),
                effective_paused,
                radio_next,
            );
            sound::tick_brief(
                &mut self.audio,
                &mut self.sound_state,
                brief_chatter,
                brief_speaking,
                effective_paused,
            );
            (g.frame(), g.floor_z(), ticks)
        });
        let route = haptics::route(self.vibration, effective_paused, self.controls.last_device);
        if route.pad {
            self.gamepad.rumble(frame_rumble);
        }
        if route.phone {
            self.phone_haptics.buzz(frame_rumble);
        }
        if let Some(job) = completed_job {
            self.capture(Some(job));
        }
        if !pause_open {
            self.show_result(true);
        }
        // A debug menu press is let go once a tick has run with it.
        if frame.is_some_and(|f| f.2 > 0) {
            self.controls.ticked();
        }
        let frame = frame.map(|(f, floor, _)| (f, floor));
        let dt = elapsed.as_secs_f32().min(0.1);
        // The zoom cap: no higher than shows the simulation's view, at the
        // shape the scene is drawn (pillarboxed past 21:9).
        let ceiling = match (frame, self.gfx.as_ref()) {
            (Some((f, floor)), Some((_, surface))) => {
                let (w, h) = surface.size();
                let [_, _, vw, vh] = ppc_render::camera::pillarbox(w, h);
                let aspect = vw as f32 / vh.max(1) as f32;
                Some(floor + ppc_render::camera::max_depth(f.view.0, f.view.1, aspect))
            }
            _ => None,
        };
        if !effective_paused {
            self.controls
                .update(dt, frame.map(|(f, _)| (f.follow.pos, f.zoom)), ceiling);
        }

        if self.touch.is_some()
            && let (Some((_, surface)), Some(window)) = (self.gfx.as_ref(), self.window.as_ref())
        {
            let (w, h) = surface.size();
            let scale = window.scale_factor() as f32;
            #[cfg(target_os = "android")]
            let insets = android_insets(event_loop, w, h, scale);
            let pad_in_use = self.controls.last_device == controls::InputDevice::Gamepad;
            if let Some(t) = self.touch.as_mut() {
                #[cfg(target_os = "android")]
                {
                    t.insets = insets;
                }
                t.pad_in_use = pad_in_use;
                let out = t.update(w, h, scale);
                self.apply_touch(out);
            }
        }

        // While a gamepad is in use the touch controls hide, until the next
        // touch. The native ones are told above.
        #[cfg(target_arch = "wasm32")]
        web::set_pad_in_use(self.controls.last_device == controls::InputDevice::Gamepad);

        // The menus name keys only for a player who has them.
        let touch_labels = self.controls.last_device == controls::InputDevice::Touch;
        self.pause.touch_labels = touch_labels;
        if let Some(menu) = self.menu.as_mut() {
            menu.touch_labels = touch_labels;
        }

        let in_launcher = self.in_launcher;
        let Some((gpu, surface)) = self.gfx.as_mut() else {
            return;
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = surface.size();
        let camera = self.controls.camera();
        let seconds = self.started.elapsed().as_secs_f64();
        let scene = &mut self.scene;
        let overlay = &mut self.overlay;
        if let (Some(scene), Some(o)) = (scene.as_mut(), overlay.as_ref()) {
            scene.city.debug_view = o.debug_view;
            scene.atmosphere = o.atmosphere;
            // The saved option stays as the player set it; only this session's drawing drops it.
            scene.atmosphere.reflections = self.ssr_governor.allow(o.atmosphere.reflections);
            scene.set_hud_filter(gpu, o.hud_filter);
        }
        let inspect = match (scene.as_ref(), self.controls.cursor) {
            (Some(s), Some(c)) if overlay.as_ref().is_some_and(|o| o.visible) => {
                s.inspect(&camera, size, c.to_array())
            }
            _ => None,
        };
        let sim = self.game.as_ref().map(|g| {
            let w = &g.world;
            SimInfo {
                tick: w.tick,
                cars: w.traffic.live().count(),
                peds: w.peds.count(),
                shots: w.weapons.alive(),
                fires: w.weapons.fires.iter().filter(|f| f.ticks > 0).count(),
                blasts: w.weapons.blasts.iter().filter(|b| b.frame > 0).count(),
                player: w.player_summary(),
                status: w.status_summary(),
            }
        });
        let top_up_waiting = self.controls.tapped(Buttons::ALL_WEAPONS);
        let paused = self.controls.paused;
        let frames = self.stats.total;
        let frame_ms = elapsed.as_secs_f32() * 1000.0;
        let mut actions = overlay::OverlayActions::default();
        let fps = self.stats.fps;
        let show_notice = self.notice_until.is_some_and(|until| until > now);
        let status = self.status.clone();
        let target = self.controls.target;
        let free_look = self.controls.free_look;
        let flying = self.controls.flying;
        let reticle = self.controls.reticle(play_ctx, size);
        let hud = self.hud.as_ref();
        let game = self.game.as_ref();
        let pause = &mut self.pause;
        let pause_art = &mut self.pause_art;
        let source = self.source.as_deref();
        let bindings = &mut self.controls.bindings;
        let can_return_to_title = source.is_some();
        #[cfg(target_arch = "wasm32")]
        let touch_hud = (web::brief_inset(), web::hud_row());
        #[cfg(not(target_arch = "wasm32"))]
        let touch_hud = self.touch.as_ref().map_or((0.0, [0.0; 2]), |t| t.hud());
        let touch_draw = self
            .touch
            .as_ref()
            .and_then(|t| t.layout().map(|l| (l, &t.pad, t.ctx.mode)));
        let mut hud_row_top = None;
        let outcome = surface.frame(gpu, |encoder, view| {
            match scene.as_mut() {
                Some(s) => {
                    if let Some(g) = game {
                        // The pause map's picture is of the map as it was.
                        if s.sync_map(gpu, &g.world) {
                            pause.map.invalidate_texture();
                        }
                        s.sync_doors(gpu, &g.world);
                        s.sync_lights(g, &camera, seconds);
                    }
                    let extra = game.map(|g| s.game_sprites(g)).unwrap_or_default();
                    s.draw(gpu, encoder, view, size, &camera, seconds, &extra);
                    if let (Some(h), Some(g)) = (hud, game) {
                        let top = s.draw_hud(
                            gpu,
                            encoder,
                            view,
                            size,
                            h,
                            &g.world,
                            paused && !pause.open,
                            touch_hud,
                        );
                        // Hidden, the row keeps its last place, so it is
                        // right when it returns.
                        if touch_hud.1[1] > 0.0 {
                            hud_row_top = Some(top);
                        }
                    }
                }
                None => ppc_render::clear(encoder, view, scene::SKY),
            }
            if let Some(o) = overlay.as_mut() {
                let info = OverlayInfo {
                    in_launcher,
                    show_notice,
                    fps,
                    frames,
                    frame_ms,
                    render_seconds: seconds,
                    paused: effective_paused,
                    sim,
                    top_up_waiting,
                    level: scene.as_ref().map(|s| s.level.files.name.as_str()),
                    status: &status,
                    camera: camera.eye.to_array(),
                    target: target.to_array(),
                    free_look,
                    flying,
                    draw: scene.as_ref().map(|s| s.city.last_draw),
                    mesh: scene.as_ref().map(|s| s.city.mesh_stats),
                    inspect,
                    reticle,
                    cursor: self.controls.cursor.map(|p| p.to_array()),
                    gamepad_nav: gp_nav,
                    touch: touch_draw,
                };
                let pause_draw = match (pause_art.as_mut(), source, game, scene.as_ref()) {
                    (Some(art), Some(src), Some(g), Some(s)) if pause.open => {
                        Some(overlay::PauseDraw {
                            pause,
                            art,
                            source: src,
                            world: &g.world,
                            style: &s.level.style,
                            level_name: &s.level.files.name,
                            bindings,
                            can_return_to_title,
                        })
                    }
                    _ => None,
                };
                actions = o.draw(
                    &window,
                    gpu,
                    encoder,
                    view,
                    size,
                    &info,
                    Some(&mut self.launcher),
                    self.menu.as_mut(),
                    pause_draw,
                );
            }
        });
        if let Some(top) = hud_row_top {
            #[cfg(target_arch = "wasm32")]
            web::set_hud_row_top(top);
            if let Some(t) = self.touch.as_mut() {
                t.ctx.hud_row_top = top;
            }
        }
        let sounds = self.pause.drain_sounds();
        self.menu_feedback(sounds, self.vibration);
        if let Some(a) = self.pause.take_cutscene_audio() {
            self.cutscene_audio(a);
        }
        if self.pause.take_bindings_changed()
            && let Some(save) = &mut self.playing_career
        {
            save.career.options.keybindings = self.controls.bindings.clone();
            save.commit();
            if !save.error.is_empty() {
                self.status.clone_from(&save.error);
            }
        }
        #[cfg(target_arch = "wasm32")]
        if self.pending_ack.is_some()
            && matches!(
                actions.pause,
                pause::PauseAction::Restart
                    | pause::PauseAction::NextChapter
                    | pause::PauseAction::ReturnToTitle
                    | pause::PauseAction::Load(_)
            )
        {
            self.notify(
                if self.pause.retry {
                    "Retry the failed save before leaving"
                } else {
                    "Waiting for the save to finish"
                },
                self.pause.retry,
            );
            return;
        }
        match actions.pause {
            pause::PauseAction::None => {}
            pause::PauseAction::Resume => self.resume(),
            pause::PauseAction::Retry => {
                #[cfg(target_arch = "wasm32")]
                if let Some((_, kind)) = self.pending_ack {
                    save::browser::retry();
                    self.pending_ack = Some((save::browser::ticket(), kind));
                    self.pause.retry = false;
                } else {
                    self.persist_checkpoint();
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.persist_checkpoint();
            }
            pause::PauseAction::Cutscene => {
                if let Some(i) = cutscene::index_of(self.config.game, self.config.level) {
                    self.play_cutscene(i);
                }
            }
            pause::PauseAction::NextChapter => {
                if let Some(src) = self.source.take() {
                    let next = match self.config.game {
                        Dataset::Gta => menu::SECTIONS
                            .iter()
                            .position(|s| *s == self.config.level)
                            .and_then(|i| menu::SECTIONS.get(i + 1))
                            .copied(),
                        Dataset::WindyCity | Dataset::London69 | Dataset::London61 => {
                            level::sections(src.as_ref(), self.config.game)
                                .ok()
                                .and_then(|ss| {
                                    let ids: Vec<u32> = ss
                                        .into_iter()
                                        .filter(|s| s.id < 1000 && s.map().is_some())
                                        .map(|s| s.id)
                                        .collect();
                                    ids.iter()
                                        .position(|&id| id == self.config.level)
                                        .and_then(|i| ids.get(i + 1))
                                        .copied()
                                })
                        }
                    };
                    if let Some(next) = next {
                        self.config.level = next;
                        self.load_level(src.as_ref());
                        self.source = Some(src);
                        self.last_frame = Instant::now();
                    } else {
                        self.source = Some(src);
                        self.title();
                    }
                }
            }
            pause::PauseAction::Save => self.capture(None),
            pause::PauseAction::Load(kind) => self.request_load(Some(kind)),
            pause::PauseAction::Restart => {
                if let Some(src) = self.source.take() {
                    self.load_level(src.as_ref());
                    self.source = Some(src);
                    self.controls.clear_held();
                    self.last_frame = Instant::now();
                }
            }
            pause::PauseAction::Options => {
                if let (Some(src), Some(save), Some(art)) = (
                    self.source.take(),
                    self.playing_career.take(),
                    self.pause_art.take(),
                ) {
                    let mut m = menu::Menu::from_career(src, save, art, Some(self.config.game));
                    m.in_game = true;
                    m.open_options();
                    self.menu = Some(m);
                }
            }
            pause::PauseAction::ReturnToTitle => {
                self.title();
                window.request_redraw();
                return;
            }
            #[cfg(not(target_arch = "wasm32"))]
            pause::PauseAction::Quit => {
                self.audio.stop_music();
                #[cfg(not(target_arch = "wasm32"))]
                event_loop.exit();
                return;
            }
        }
        let sounds = self.launcher.drain_sounds();
        self.menu_feedback(sounds, self.vibration);
        if !matches!(actions.launcher, launcher::LauncherAction::None) {
            self.handle_launcher_action(actions.launcher, event_loop);
            if self.gfx.is_none() {
                return;
            }
        }
        if let (Some(overlay), Some(save)) = (&self.overlay, &mut self.playing_career) {
            let mut changed = false;
            if overlay.hud_filter != save.career.options.hud_filter {
                save.career.options.hud_filter = overlay.hud_filter;
                changed = true;
            }
            if changed {
                save.commit();
                if !save.error.is_empty() {
                    self.status.clone_from(&save.error);
                }
            }
        }
        if let Some(menu) = self.menu.as_mut() {
            self.audio.set_sound_volume(menu.sound_volume());
            self.audio.set_music_volume(menu.music_volume());
            let vibration = menu.vibration();
            let sounds = menu.drain_sounds();
            self.menu_feedback(sounds, vibration);
            if let Some(a) = self.menu.as_mut().and_then(menu::Menu::take_cutscene_audio) {
                self.cutscene_audio(a);
            }
        }
        if self.menu.as_ref().is_some_and(|m| m.options_done)
            && let Some(m) = self.menu.take()
        {
            self.apply_options(&m.save.career.options);
            if let Some(h) = &mut self.hud {
                h.text_speed = self.text_speed.into();
            }
            self.source = Some(m.source);
            self.pause_art = Some(m.art);
            self.playing_career = Some(m.save);
            self.pause_game();
        }
        if let Some(kind) = self.menu.as_mut().and_then(|m| m.requested_load.take()) {
            self.request_load(Some(kind));
        }
        if self.menu.as_ref().is_some_and(|m| m.quit) {
            if self.has_launcher() {
                self.return_to_launcher();
                return;
            }
            self.audio.stop_music();
            #[cfg(not(target_arch = "wasm32"))]
            event_loop.exit();
            return;
        }
        if let Some(section) = actions.launch
            && let Some(menu) = self.menu.take()
        {
            self.config.game = menu.dataset;
            self.config.level = section;
            self.apply_options(&menu.save.career.options);
            self.load_level(menu.source.as_ref());
            self.last_frame = Instant::now();
            if let (Some(scene), Some(w)) = (&self.scene, &self.window) {
                w.set_title(&format!(
                    "{TITLE} — {} — {}",
                    menu.name(),
                    scene.level.files.name
                ));
                self.playing_career = Some(menu.save);
                self.pause_art = Some(menu.art);
                self.source = Some(menu.source);
            } else {
                self.menu = Some(menu);
            }
        }
        if actions.top_up {
            self.controls.tap(Buttons::ALL_WEAPONS);
        }
        match outcome {
            FrameOutcome::Presented => {
                self.stats.frame();
                let ssr = self.scene.as_ref().is_some_and(Scene::ssr_drawn);
                if self.ssr_governor.frame(elapsed, ssr) {
                    log::info!("reflections below 30 fps for a while; turning them off");
                    self.notify("Reflections off: frame rate too low", false);
                }
            }
            FrameOutcome::Skipped => {}
            FrameOutcome::Occluded => {
                if !self.occluded {
                    log::debug!("window hidden; pausing drawing");
                }
                self.set_occluded(event_loop, true);
                return;
            }
        }
        self.set_occluded(event_loop, false);
        #[cfg(not(target_arch = "wasm32"))]
        if self.scene.is_some()
            && let Some(path) = self.config.screenshot.take()
        {
            match self.screenshot(&path) {
                Ok(()) => log::info!("saved {}", path.display()),
                Err(e) => log::error!("screenshot: {e}"),
            }
            event_loop.exit();
            return;
        }
        window.request_redraw();
    }

    /// Draw the current view offscreen and save it as a PNG.
    #[cfg(not(target_arch = "wasm32"))]
    fn screenshot(&mut self, path: &std::path::Path) -> Result<(), String> {
        let (Some((gpu, surface)), Some(scene)) = (self.gfx.as_ref(), self.scene.as_mut()) else {
            return Err("nothing to draw".into());
        };
        let (w, h) = surface.size();
        let target =
            ppc_render::offscreen::Offscreen::with_format(&gpu.device, w, h, surface.format());
        let mut encoder =
            gpu.device
                .create_command_encoder(&ppc_render::wgpu::CommandEncoderDescriptor {
                    label: Some("screenshot"),
                });
        let camera = self.controls.camera();
        let seconds = self.started.elapsed().as_secs_f64();
        if let Some(g) = self.game.as_ref() {
            if scene.sync_map(gpu, &g.world) {
                self.pause.map.invalidate_texture();
            }
            scene.sync_doors(gpu, &g.world);
            scene.sync_lights(g, &camera, seconds);
        }
        let extra = self
            .game
            .as_ref()
            .map(|g| scene.game_sprites(g))
            .unwrap_or_default();
        scene.draw(
            gpu,
            &mut encoder,
            target.view(),
            (w, h),
            &camera,
            seconds,
            &extra,
        );
        if let (Some(hud), Some(game)) = (self.hud.as_ref(), self.game.as_ref()) {
            scene.draw_hud(
                gpu,
                &mut encoder,
                target.view(),
                (w, h),
                hud,
                &game.world,
                self.controls.paused,
                (0.0, [0.0; 2]),
            );
        }
        gpu.queue.submit([encoder.finish()]);
        let rgba = target.read(gpu);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .and_then(|mut wr| wr.write_image_data(&rgba))
            .map_err(|e| e.to_string())
    }

    fn set_occluded(&mut self, event_loop: &ActiveEventLoop, occluded: bool) {
        self.occluded = occluded;
        event_loop.set_control_flow(if occluded {
            ControlFlow::WaitUntil(Instant::now() + Self::OCCLUDED_PROBE)
        } else {
            ControlFlow::Wait
        });
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Android: back from the background, with a new native window
        // behind the same winit window.
        if let (Some(w), Some((gpu, surface))) = (self.window.clone(), self.gfx.as_mut())
            && !surface.is_attached()
        {
            let size = w.inner_size();
            match surface.attach(gpu, w.clone(), size.width, size.height) {
                Ok(()) => {
                    self.audio.set_suspended(false);
                    self.last_frame = Instant::now();
                    self.set_occluded(event_loop, false);
                    w.request_redraw();
                }
                Err(e) => log::error!("could not draw to the window again: {e}"),
            }
            return;
        }
        if self.window.is_none() {
            if self.config.no_hd {
                log::info!("HD packs disabled (--nohd)");
            }
            self.create_window(event_loop);
            match self.config.data.clone() {
                Some(d) => {
                    log::info!("game data: {} (from {})", d.root.display(), d.origin);
                    match d.open() {
                        Ok(src) => self.accept_data(src),
                        Err(e) => {
                            log::error!("{e}");
                            self.status = e.to_string();
                        }
                    }
                }
                None if self.in_launcher => {}
                None => {
                    self.status = if cfg!(target_arch = "wasm32") {
                        "select your game archive to begin".into()
                    } else {
                        "no game data: put the game's .rar or .zip beside the program, \
                         or pass --data"
                            .into()
                    };
                    log::warn!("{}", self.status);
                }
            }
        }
    }

    /// Android: the app went to the background and its native window is
    /// going away. Drop the swapchain, silence the sound, and pause a game
    /// in progress so the player comes back to the pause menu.
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        if let Some((_, surface)) = self.gfx.as_mut() {
            surface.detach();
        }
        if self.game.is_some() && self.menu.is_none() && !self.in_launcher && !self.pause.open {
            self.pause_game();
        }
        self.controls.clear_held();
        self.audio.set_suspended(true);
        self.occluded = true;
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::GpuReady(result) => match *result {
                Ok(gfx) if self.gfx.is_some() => drop(gfx),
                Ok((gpu, mut surface)) => {
                    log::debug!("GPU ready");
                    if let Some(w) = &self.window {
                        // On the web the canvas may have been laid out (and
                        // Resized delivered) while the GPU was still starting.
                        let size = w.inner_size();
                        surface.resize(&gpu, size.width, size.height);
                        let mut overlay = Overlay::new(w, &gpu.device, surface.format());
                        if let Some(save) = self
                            .menu
                            .as_ref()
                            .map(|m| &m.save)
                            .or(self.playing_career.as_ref())
                        {
                            overlay.hud_filter = save.career.options.hud_filter;
                            overlay.atmosphere.set_quality(save.career.options.effects);
                        }
                        self.overlay = Some(overlay);
                        w.request_redraw();
                    }
                    self.gfx = Some((gpu, surface));
                    self.build_scene();
                    #[cfg(target_arch = "wasm32")]
                    {
                        web::set_in_launcher(self.in_launcher);
                        web::notify_ready();
                    }
                }
                Err(e) => {
                    log::error!("{e}");
                    event_loop.exit();
                }
            },
            #[cfg(not(target_arch = "wasm32"))]
            UserEvent::FoldersScanned(entries) => {
                self.launcher.scanning_folders = false;
                let focus = if self.launcher.selected == 0 {
                    self.config.initial_selected_id.clone()
                } else {
                    self.launcher
                        .cards
                        .get(self.launcher.selected)
                        .map(|c| c.id.clone())
                };
                for entry in entries {
                    if !self.native_entries.iter().any(|e| {
                        e.pack.dataset == entry.pack.dataset && e.pack.hash == entry.pack.hash
                    }) {
                        self.native_entries.push(entry);
                    }
                }
                self.rebuild_native_launcher(focus.as_deref());
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            UserEvent::DataReady(src) => {
                self.in_launcher = false;
                #[cfg(target_arch = "wasm32")]
                web::set_in_launcher(false);
                self.accept_data(src);
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::WebPackReady {
                source_key,
                label,
                source,
                auto_launch,
            } => {
                let packs = ppc_assets::packs::inspect_source(source.as_ref());
                if packs.is_empty() {
                    self.launcher.set_loading(None, None);
                    self.status =
                        "No valid game data pack found in the selected files.".to_string();
                } else {
                    if source_key == "windy" {
                        self.audio
                            .load_frontend_sfx(source.as_ref(), Dataset::WindyCity);
                    }
                    let first_id = packs
                        .iter()
                        .find(|p| p.dataset != Dataset::WindyCity)
                        .or_else(|| packs.first())
                        .map(|p| p.id.clone());
                    self.web_sources.insert(source_key, (label, source.clone()));
                    self.rebuild_web_launcher(first_id.as_deref());
                    self.launcher.set_loading(None, None);
                    self.status.clear();
                    if let Some(ds) = auto_launch {
                        self.in_launcher = false;
                        self.config.game = ds;
                        self.config.show_menu = true;
                        web::set_in_launcher(false);
                        self.accept_data(Box::new(source));
                    } else {
                        self.start_launcher_music();
                    }
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::WebPackRemoved(source_key) => {
                self.web_sources.remove(&source_key);
                self.rebuild_web_launcher(None);
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            UserEvent::Host(event) => {
                match event {
                    HostEvent::Progress(msg, progress) => {
                        // The copy's progress shows under the cards, which
                        // the import dialog would hide.
                        if msg.is_some() {
                            self.launcher.import_modal_open = false;
                        }
                        self.launcher.set_loading(msg, progress);
                    }
                    HostEvent::Picked(path) => {
                        self.launcher.set_loading(None, None);
                        self.run_host_action(HostSetupAction::Dropped(path));
                    }
                    HostEvent::Failed(msg) => {
                        self.launcher.set_loading(None, None);
                        self.status = msg;
                    }
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::LauncherProgress(msg, progress) => {
                self.launcher.set_loading(msg, progress);
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::ReturnToLauncher => {
                self.return_to_launcher();
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::StartLauncher => {
                self.start_launcher_music();
                self.audio.unlock();
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::Pause => {
                if self.game.is_some() && self.menu.is_none() && !self.in_launcher {
                    self.pause_game();
                }
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::Map => {
                if !self.in_launcher {
                    self.open_map();
                }
            }
            #[cfg(target_arch = "wasm32")]
            UserEvent::About => {
                if self.in_launcher {
                    self.launcher.open_about_from_page();
                }
            }
            UserEvent::Touch(b, down) => {
                if !self.in_launcher && self.menu.is_none() && !self.pause.open {
                    self.controls.touch(b, down)
                }
            }
            UserEvent::TouchStick(right, x, y) => {
                if !self.in_launcher && self.menu.is_none() && !self.pause.open {
                    self.controls.touch_stick(right, x, y);
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        #[cfg(target_os = "android")]
        let event = back_is_escape(event);
        if matches!(
            event,
            WindowEvent::KeyboardInput {
                event: KeyEvent {
                    state: ElementState::Pressed,
                    ..
                },
                ..
            } | WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } | WindowEvent::Touch(_)
        ) {
            self.audio.unlock();
        }
        if matches!(event, WindowEvent::CursorLeft { .. }) {
            self.controls.cursor = None;
        }
        self.controls.note_device(&event);
        let in_launcher = self.in_launcher;
        #[cfg(not(target_arch = "wasm32"))]
        if in_launcher && let WindowEvent::DroppedFile(path) = &event {
            self.run_host_action(HostSetupAction::Dropped(path.clone()));
            return;
        }
        if let WindowEvent::PinchGesture { delta, .. } = &event
            && self.pause.open
            && self.pause.page == pause::PausePage::Map
        {
            self.pause.map.push_pinch_gesture(*delta);
            return;
        }
        if let WindowEvent::KeyboardInput { event, .. } = &event
            && event.state == ElementState::Pressed
            && !event.repeat
            && let PhysicalKey::Code(key) = event.physical_key
        {
            if self.menu.as_mut().is_some_and(|menu| menu.capture_key(key)) {
                return;
            }
            if self
                .pause
                .handle_physical_key(key, &mut self.controls.bindings)
            {
                if !self.pause.open {
                    self.resume();
                    self.set_playing(true);
                }
                return;
            }
        }
        if self.game.is_some()
            && self.menu.is_none()
            && let WindowEvent::KeyboardInput { event, .. } = &event
            && event.state == ElementState::Pressed
            && !event.repeat
            && let PhysicalKey::Code(key) = event.physical_key
        {
            use controls::Action;
            if Action::Pause.matches(&self.controls.bindings, key) {
                if matches!(
                    self.pause.page,
                    pause::PausePage::Result | pause::PausePage::Cutscene
                ) {
                    return;
                }
                if self.pause.open {
                    self.resume();
                } else {
                    self.pause_game();
                }
                return;
            }
            if !self.pause.open {
                if Action::Quicksave.matches(&self.controls.bindings, key) {
                    self.capture(None);
                    return;
                }
                if Action::Quickload.matches(&self.controls.bindings, key) {
                    self.request_load(None);
                    return;
                }
            }
        }
        if let WindowEvent::Touch(t) = &event
            && let Some(ui) = self.touch.as_mut()
        {
            let phase = match t.phase {
                winit::event::TouchPhase::Started => touch_pad::Phase::Started,
                winit::event::TouchPhase::Moved => touch_pad::Phase::Moved,
                winit::event::TouchPhase::Ended => touch_pad::Phase::Ended,
                winit::event::TouchPhase::Cancelled => touch_pad::Phase::Cancelled,
            };
            let scale = self
                .window
                .as_ref()
                .map_or(1.0, |w| w.scale_factor() as f32);
            let at = egui::pos2(t.location.x as f32, t.location.y as f32);
            if let Some(out) = ui.touch(t.id, phase, at, scale) {
                self.apply_touch(out);
                return;
            }
        }
        if let (Some(o), Some(w)) = (self.overlay.as_mut(), self.window.as_ref())
            && (o.visible || in_launcher || self.menu.is_some() || self.pause.open)
            && o.event(w, &event)
        {
            return;
        }
        if (in_launcher || self.menu.is_some() || self.pause.open)
            && matches!(
                event,
                WindowEvent::KeyboardInput { .. }
                    | WindowEvent::MouseWheel { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::PinchGesture { .. }
                    | WindowEvent::Touch(_)
            )
        {
            return;
        }
        match &event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Escape),
                        state: ElementState::Pressed,
                        repeat: false,
                        ..
                    },
                ..
            } => {
                if self.game.is_some() && self.menu.is_none() {
                    self.pause_game();
                    return;
                }
                #[cfg(not(target_arch = "wasm32"))]
                event_loop.exit();
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        // Off the original's keys: its F1 to F4 were
                        // network messages (controls.rs).
                        physical_key: PhysicalKey::Code(KeyCode::Backquote),
                        state: ElementState::Pressed,
                        repeat: false,
                        ..
                    },
                ..
            } => {
                if let Some(o) = self.overlay.as_mut() {
                    o.visible = !o.visible;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some((gpu, surface)) = self.gfx.as_mut() {
                    surface.resize(gpu, size.width, size.height);
                }
            }
            WindowEvent::Occluded(false) if self.occluded => {
                self.set_occluded(event_loop, false);
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            _ => {}
        }
        if !in_launcher && self.menu.is_none() && !self.pause.open {
            self.controls.event(&event);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "android")]
        if EXIT_REQUESTED.load(std::sync::atomic::Ordering::SeqCst) {
            log::info!("activity destroyed; ending the game");
            _event_loop.exit();
            return;
        }
        // While hidden, the loop wakes every OCCLUDED_PROBE to try again;
        // not while suspended (Android), when there is nothing to draw to
        // until `resumed`.
        let attached = self.gfx.as_ref().is_none_or(|(_, s)| s.is_attached());
        if self.occluded
            && attached
            && let Some(w) = &self.window
        {
            w.request_redraw();
        }
    }
}

/// Turns screen-space reflections off for the session once frames drawing
/// them have stayed under 30 fps for a while. Turning reflections back on in
/// the options gives them another chance.
#[derive(Default)]
struct SsrGovernor {
    /// The player's setting last frame, to see it turned back on.
    wanted: bool,
    /// Reflections are off for now.
    tripped: bool,
    window: Duration,
    frames: u32,
    /// How long the reflections have been slow without a break.
    slow_for: Duration,
}

impl SsrGovernor {
    const MIN_FPS: f64 = 30.0;
    const WINDOW: Duration = Duration::from_millis(500);
    const PATIENCE: Duration = Duration::from_secs(5);
    /// A frame this long is a hitch (loading, a hidden window), not a rate.
    const STALL: Duration = Duration::from_millis(500);

    /// Whether to draw reflections this frame, given the player's setting.
    fn allow(&mut self, wanted: bool) -> bool {
        if wanted && !self.wanted {
            *self = Self::default();
        }
        self.wanted = wanted;
        wanted && !self.tripped
    }

    /// Counts a presented frame that took `dt`. True on the frame that
    /// turns reflections off.
    fn frame(&mut self, dt: Duration, ssr: bool) -> bool {
        if self.tripped || dt >= Self::STALL {
            return false;
        }
        if !ssr {
            // Only an unbroken slow stretch with reflections on counts.
            self.window = Duration::ZERO;
            self.frames = 0;
            self.slow_for = Duration::ZERO;
            return false;
        }
        self.window += dt;
        self.frames += 1;
        if self.window < Self::WINDOW {
            return false;
        }
        let fps = f64::from(self.frames) / self.window.as_secs_f64();
        if fps < Self::MIN_FPS {
            self.slow_for += self.window;
        } else {
            self.slow_for = Duration::ZERO;
        }
        self.window = Duration::ZERO;
        self.frames = 0;
        self.tripped = self.slow_for >= Self::PATIENCE;
        self.tripped
    }
}

/// Measures the frame rate.
struct FrameStats {
    since: Instant,
    frames: u32,
    total: u64,
    fps: f32,
}

impl FrameStats {
    const EVERY: Duration = Duration::from_millis(500);

    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            total: 0,
            fps: 0.0,
        }
    }

    fn frame(&mut self) {
        if self.total == 0 {
            log::info!("first frame presented");
        }
        self.frames += 1;
        self.total += 1;
        let elapsed = self.since.elapsed();
        if elapsed >= Self::EVERY {
            self.fps = (f64::from(self.frames) / elapsed.as_secs_f64()) as f32;
            self.since = Instant::now();
            self.frames = 0;
        }
    }
}

/// The native event loop. Make it first: on macOS it must own the
/// application object before anything else touches it, the file dialog
/// that asks for the game included.
#[cfg(not(target_arch = "wasm32"))]
pub struct NativeLoop(EventLoop<UserEvent>);

#[cfg(not(target_arch = "wasm32"))]
impl NativeLoop {
    pub fn new() -> Result<Self, winit::error::EventLoopError> {
        EventLoop::<UserEvent>::with_user_event()
            .build()
            .map(NativeLoop)
    }

    /// The event loop of the Android activity `app`.
    #[cfg(target_os = "android")]
    pub fn android(app: AndroidApp) -> Result<Self, winit::error::EventLoopError> {
        use winit::platform::android::EventLoopBuilderExtAndroid;
        EventLoop::<UserEvent>::with_user_event()
            .with_android_app(app)
            .build()
            .map(NativeLoop)
    }

    /// A sender for the host's own async work to reach the game.
    pub fn host_events(&self) -> HostEvents {
        HostEvents(self.0.create_proxy())
    }

    pub fn run_with_folder_scan(
        self,
        config: AppConfig,
        scan: impl FnOnce() -> Vec<LauncherEntry> + Send + 'static,
    ) -> Result<(), winit::error::EventLoopError> {
        let proxy = self.0.create_proxy();
        let mut app = App::new(config, proxy.clone());
        app.launcher.scanning_folders = true;
        std::thread::spawn(move || {
            let _ = proxy.send_event(UserEvent::FoldersScanned(scan()));
        });
        self.0.run_app(&mut app)
    }

    /// Run the game in a native window until it closes.
    pub fn run(self, config: AppConfig) -> Result<(), winit::error::EventLoopError> {
        let mut app = App::new(config, self.0.create_proxy());
        self.0.run_app(&mut app)
    }
}

#[cfg(target_os = "android")]
static EXIT_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// End the event loop at its next turn: Android is destroying the activity,
/// and its main thread waits for `android_main` to return (winit 0.30 does
/// not pass that on). Safe to call from any thread.
#[cfg(target_os = "android")]
pub fn request_exit() {
    EXIT_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Run the game in a native window until it closes.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_native(config: AppConfig) -> Result<(), winit::error::EventLoopError> {
    NativeLoop::new()?.run(config)
}

/// Start the game in the page's `<canvas id="{canvas_id}">`. Returns at once;
/// the browser drives the loop.
#[cfg(target_arch = "wasm32")]
pub fn run_web(canvas_id: &str) {
    use winit::platform::web::EventLoopExtWebSys;
    web::set_canvas_id(canvas_id);
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            log::error!("could not start the event loop: {e}");
            return;
        }
    };
    let proxy = event_loop.create_proxy();
    web::set_data_sink(move |src| {
        let _ = proxy.send_event(UserEvent::DataReady(src));
    });
    let proxy = event_loop.create_proxy();
    web::set_pack_sink(move |source_key, label, source, auto_launch| {
        let _ = proxy.send_event(UserEvent::WebPackReady {
            source_key,
            label,
            source,
            auto_launch,
        });
    });
    let proxy = event_loop.create_proxy();
    web::set_pack_remove_sink(move |source_key| {
        let _ = proxy.send_event(UserEvent::WebPackRemoved(source_key));
    });
    let proxy = event_loop.create_proxy();
    web::set_progress_sink(move |msg, prog| {
        let _ = proxy.send_event(UserEvent::LauncherProgress(msg, prog));
    });
    let proxy = event_loop.create_proxy();
    web::set_return_launcher_sink(move || {
        let _ = proxy.send_event(UserEvent::ReturnToLauncher);
    });
    let proxy = event_loop.create_proxy();
    web::set_start_launcher_sink(move || {
        let _ = proxy.send_event(UserEvent::StartLauncher);
    });
    let proxy = event_loop.create_proxy();
    web::set_pause_sink(move || {
        let _ = proxy.send_event(UserEvent::Pause);
    });
    let proxy = event_loop.create_proxy();
    web::set_map_sink(move || {
        let _ = proxy.send_event(UserEvent::Map);
    });
    let proxy = event_loop.create_proxy();
    web::set_about_sink(move || {
        let _ = proxy.send_event(UserEvent::About);
    });
    let proxy = event_loop.create_proxy();
    web::set_touch_sink(move |b, down| {
        let _ = proxy.send_event(UserEvent::Touch(b, down));
    });
    let proxy = event_loop.create_proxy();
    web::set_touch_stick_sink(move |right, x, y| {
        let _ = proxy.send_event(UserEvent::TouchStick(right, x, y));
    });
    let app = App::new(web::config_from_url(), event_loop.create_proxy());
    event_loop.spawn_app(app);
}

/// The edges of the window the system draws over (status and navigation
/// bars, a display cutout), in points: left, top, right, bottom.
#[cfg(target_os = "android")]
fn android_insets(event_loop: &ActiveEventLoop, width: u32, height: u32, scale: f32) -> [f32; 4] {
    use winit::platform::android::ActiveEventLoopExtAndroid;
    let r = event_loop.android_app().content_rect();
    if r.right <= r.left || r.bottom <= r.top {
        return [0.0; 4];
    }
    let scale = scale.max(0.1);
    [
        r.left as f32,
        r.top as f32,
        width as f32 - r.right as f32,
        height as f32 - r.bottom as f32,
    ]
    .map(|v| v.max(0.0) / scale)
}

/// Android's Back button (or gesture) does what Escape does: pause, and
/// back out of menus.
#[cfg(target_os = "android")]
fn back_is_escape(event: WindowEvent) -> WindowEvent {
    match event {
        WindowEvent::KeyboardInput {
            device_id,
            mut event,
            is_synthetic,
        } if event.logical_key == Key::Named(NamedKey::BrowserBack) => {
            event.logical_key = Key::Named(NamedKey::Escape);
            event.physical_key = PhysicalKey::Code(KeyCode::Escape);
            WindowEvent::KeyboardInput {
                device_id,
                event,
                is_synthetic,
            }
        }
        other => other,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_window_icon() -> Option<winit::window::Icon> {
    const ICON_PNG: &[u8] = include_bytes!("../../../assets/icon/payphone-city-64.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &[r, g, b] in buf[..info.buffer_size()].as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        _ => return None,
    };
    winit::window::Icon::from_rgba(rgba, info.width, info.height).ok()
}

#[cfg(test)]
mod ssr_governor_tests {
    use super::SsrGovernor;
    use web_time::Duration;

    const SLOW: Duration = Duration::from_millis(50); // 20 fps
    const FAST: Duration = Duration::from_millis(16); // 60 fps

    /// Runs frames of `dt` with reflections drawn for `secs`; true if any tripped.
    fn run(g: &mut SsrGovernor, dt: Duration, ssr: bool, secs: f32) -> bool {
        let n = (secs / dt.as_secs_f32()).round() as u32;
        (0..n).fold(false, |hit, _| g.frame(dt, ssr) | hit)
    }

    #[test]
    fn sustained_slow_frames_turn_reflections_off() {
        let mut g = SsrGovernor::default();
        assert!(g.allow(true));
        assert!(!run(&mut g, SLOW, true, 4.0));
        assert!(g.allow(true));
        assert!(run(&mut g, SLOW, true, 1.5));
        assert!(!g.allow(true));
    }

    #[test]
    fn a_fast_stretch_or_dry_weather_restarts_the_count() {
        let mut g = SsrGovernor::default();
        g.allow(true);
        run(&mut g, SLOW, true, 4.0);
        run(&mut g, FAST, true, 1.0);
        assert!(!run(&mut g, SLOW, true, 4.0));
        run(&mut g, SLOW, false, 1.0);
        assert!(!run(&mut g, SLOW, true, 4.0));
        assert!(g.allow(true));
    }

    #[test]
    fn hitches_do_not_count() {
        let mut g = SsrGovernor::default();
        g.allow(true);
        assert!(!run(&mut g, Duration::from_secs(1), true, 10.0));
        assert!(g.allow(true));
    }

    #[test]
    fn turning_reflections_back_on_rearms() {
        let mut g = SsrGovernor::default();
        g.allow(true);
        run(&mut g, SLOW, true, 6.0);
        assert!(!g.allow(true));
        assert!(!g.allow(false));
        assert!(g.allow(true));
    }
}
