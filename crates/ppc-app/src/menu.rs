//! The base game's title, player slots and chapter picker.
pub(crate) mod art;
use art::{Art, Canvas};
use egui::{Align, Key};
use ppc_assets::{AssetSource, Dataset, Datasets, level};
use ppc_audio::MenuSfx;
use ppc_render::atmosphere::EffectsQuality;

use crate::career::{self, NAMES, WINDY_NAMES};
use crate::controls::{Action, Bindings};
use crate::cutscene::{self, Cutscene, CutsceneAudio};
use crate::save::{CareerSave, SaveStore};
use winit::keyboard::KeyCode;

pub(crate) const SECTIONS: [u32; 6] = [1, 2, 102, 103, 202, 203];

/// Short commit hash baked in by release builds (`PPC_COMMIT_HASH`).
const BUILD_COMMIT: Option<&str> = option_env!("PPC_COMMIT_HASH");

#[derive(PartialEq)]
enum Page {
    Title,
    Player,
    Chapter,
    Continue,
    Loads,
    Options,
    Bindings,
    Rename,
    Reset,
}

/// A menu label that names its key, "Esc: Quit", as the original does; on
/// the touch screen, only what tapping it does, "Quit".
pub fn key_label(touch: bool, label: &str) -> &str {
    match label.split_once(": ") {
        Some((_, action)) if touch => action,
        _ => label,
    }
}

pub struct Menu {
    pub source: Box<dyn AssetSource>,
    pub dataset: Dataset,
    page: Page,
    pub player: usize,
    pub requested_load: Option<crate::checkpoint::Kind>,
    checkpoints: Vec<crate::checkpoint::Summary>,
    pub in_game: bool,
    pub options_done: bool,
    draft_filter: ppc_render::hud::HudFilter,
    draft_classic_controls: bool,
    draft_vibration: bool,
    /// A rumbling gamepad or a buzzing phone is present, so the Vibration
    /// option is shown.
    pub vibration_supported: bool,
    /// The player is on the touch screen: labels name what a tap does, not
    /// a key they have no keyboard for ([`key_label`]).
    pub touch_labels: bool,
    draft_effects: EffectsQuality,
    pub save: CareerSave,
    city_names: [String; 3],
    chapters: Vec<(u32, String)>,
    chapter: usize,
    pub(crate) art: Art,
    title_row: usize,
    option_row: usize,
    settings: [u8; 4],
    draft: [u8; 4],
    bindings: Bindings,
    capture: Option<Action>,
    binding_error: String,
    edit_name: String,
    reset_row: usize,
    sounds: Vec<MenuSfx>,
    pub quit: bool,
    error: String,
    /// A seen chapter's cut-scene, replayed by Space on the city map.
    cutscene: Option<Cutscene>,
    cutscene_audio: Option<CutsceneAudio>,
}

fn resolve_dataset(source: &dyn AssetSource, preferred: Option<Dataset>) -> Dataset {
    let detected = Datasets::detect(source);
    if let Some(p) = preferred
        && detected.has(p)
    {
        return p;
    }
    if detected.has(Dataset::Gta) {
        Dataset::Gta
    } else {
        detected.present.first().copied().unwrap_or(Dataset::Gta)
    }
}

impl Menu {
    pub fn new(source: Box<dyn AssetSource>, preferred: Option<Dataset>) -> Self {
        Self::with_store_for(source, crate::save::platform_store(), preferred)
    }

    #[cfg(test)]
    fn with_store(source: Box<dyn AssetSource>, store: Result<SaveStore, String>) -> Self {
        Self::with_store_for(source, store, None)
    }

    fn with_store_for(
        source: Box<dyn AssetSource>,
        store: Result<SaveStore, String>,
        preferred: Option<Dataset>,
    ) -> Self {
        let dataset = resolve_dataset(source.as_ref(), preferred);
        let save = CareerSave::open(source.as_ref(), store);
        let art = Art::load(source.as_ref(), dataset);
        Self::from_career(source, save, art, Some(dataset))
    }

    pub fn from_career(
        source: Box<dyn AssetSource>,
        save: CareerSave,
        art: Art,
        preferred: Option<Dataset>,
    ) -> Self {
        let career = &save.career;
        let dataset = resolve_dataset(source.as_ref(), preferred);
        let english = crate::hud::load_fxt(source.as_ref(), dataset);
        let o = &career.options;
        let settings = [o.sound_volume, o.music_volume, o.text_speed, o.music_mode];
        let bindings = o.keybindings.clone();
        let player = career.current_slot;
        let mut error = String::new();
        let mut chapters = Vec::new();
        match level::sections(source.as_ref(), dataset) {
            Ok(sections) => {
                if dataset == Dataset::Gta {
                    for id in SECTIONS {
                        if let Some(s) = sections.iter().find(|s| s.id == id && s.map().is_some()) {
                            chapters.push((
                                id,
                                english
                                    .as_ref()
                                    .and_then(|f| f.string(&format!("mission{id}")))
                                    .unwrap_or_else(|| s.name().to_owned()),
                            ));
                        }
                    }
                } else {
                    for s in sections.iter().filter(|s| s.id < 1000 && s.map().is_some()) {
                        chapters.push((
                            s.id,
                            english
                                .as_ref()
                                .and_then(|f| f.string(&format!("mission{}", s.id)))
                                .or_else(|| english.as_ref()?.string(&format!("miss{}", s.id)))
                                .unwrap_or_else(|| s.name().to_owned()),
                        ));
                    }
                }
                if chapters.is_empty() {
                    error = "No single-player chapters found".into();
                }
            }
            Err(e) => error = e.to_string(),
        }
        Self {
            requested_load: None,
            checkpoints: vec![],
            in_game: false,
            options_done: false,
            draft_filter: o.hud_filter,
            draft_classic_controls: o.classic_controls,
            draft_vibration: o.vibration,
            vibration_supported: false,
            touch_labels: false,
            draft_effects: o.effects,
            edit_name: String::new(),
            reset_row: 0,
            sounds: Vec::new(),
            source,
            dataset,
            page: Page::Title,
            save,
            player,
            city_names: std::array::from_fn(|i| {
                english
                    .as_ref()
                    .and_then(|f| f.string(&format!("city{i}")))
                    .unwrap_or_else(|| ["NYC", "SANB", "MIAMI"][i].to_owned())
            }),
            chapters,
            chapter: 0,
            art,
            title_row: 0,
            option_row: 0,
            settings,
            draft: settings,
            bindings,
            capture: None,
            binding_error: String::new(),
            quit: false,
            error,
            cutscene: None,
            cutscene_audio: None,
        }
    }

    /// The cut-scene's voice to start or stop, once.
    pub fn take_cutscene_audio(&mut self) -> Option<CutsceneAudio> {
        self.cutscene_audio.take()
    }

    pub fn open_options(&mut self) {
        self.page = Page::Options;
        self.option_row = 0;
        self.draft = self.settings;
        self.bindings = self.save.career.options.keybindings.clone();
        self.draft_filter = self.save.career.options.hud_filter;
        self.draft_classic_controls = self.save.career.options.classic_controls;
        self.draft_vibration = self.save.career.options.vibration;
        self.draft_effects = self.save.career.options.effects;
    }
    pub fn name(&self) -> String {
        let name = &self.save.career.players[self.player].name;
        // An untouched original-game default reads as the Windy City cast.
        if self.dataset == Dataset::WindyCity && name == NAMES[self.player] {
            return WINDY_NAMES[self.player].to_owned();
        }
        name.clone()
    }

    pub fn capture_key(&mut self, key: KeyCode) -> bool {
        let Some(action) = self.capture else {
            return false;
        };
        if key == KeyCode::Escape {
            self.capture = None;
            self.binding_error.clear();
        } else {
            match crate::controls::assign_binding(&mut self.bindings, action, key) {
                Ok(()) => {
                    self.capture = None;
                    self.binding_error.clear();
                }
                Err(msg) => self.binding_error = msg,
            }
        }
        true
    }

    pub fn sound_volume(&self) -> u8 {
        if self.page == Page::Options {
            self.draft[0]
        } else {
            self.settings[0]
        }
    }

    pub fn music_volume(&self) -> u8 {
        if self.page == Page::Options {
            self.draft[1]
        } else {
            self.settings[1]
        }
    }

    /// Whether the menu buzzes: the Vibration option, as being set on the
    /// Options page, so turning it on is felt at once.
    pub fn vibration(&self) -> bool {
        if self.page == Page::Options {
            self.draft_vibration
        } else {
            self.save.career.options.vibration
        }
    }

    pub fn drain_sounds(&mut self) -> Vec<MenuSfx> {
        std::mem::take(&mut self.sounds)
    }

    pub fn draw(&mut self, ui: &mut egui::Ui, status: &str) -> Option<u32> {
        if let Some(scene) = self.cutscene.as_mut() {
            let playing = scene.draw(ui, &mut self.art, self.source.as_ref());
            if let Some(a) = scene.take_audio() {
                self.cutscene_audio = Some(a);
            }
            if !playing {
                self.cutscene = None;
            }
            return None;
        }
        let launch = self.draw_inner(ui, status);
        if self.art.take_hover_tick() {
            self.sounds.push(MenuSfx::NavDown);
        }
        launch
    }

    fn draw_inner(&mut self, ui: &mut egui::Ui, status: &str) -> Option<u32> {
        use Align::{Center, Max, Min};
        let name = self.name();
        let mut c = Canvas::new(ui, &mut self.art, self.source.as_ref());
        let (frame, enter, esc, dx, dy, pointer_moved) = ui.input(|i| {
            (
                (i.time * 9.1) as usize,
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Escape),
                i32::from(i.key_pressed(Key::ArrowRight))
                    - i32::from(i.key_pressed(Key::ArrowLeft)),
                i32::from(i.key_pressed(Key::ArrowDown)) - i32::from(i.key_pressed(Key::ArrowUp)),
                i.pointer.delta().length_sq() > 0.0,
            )
        });
        let logo_stem = match self.dataset {
            Dataset::London61 => format!("F_LOGOE{}", frame % 8),
            _ => format!("F_LOGO{}", frame % 8),
        };
        c.background(
            &logo_stem,
            if self.page == Page::Chapter {
                "F_LOWER1"
            } else {
                "F_LOWER0"
            },
        );
        match self.page {
            Page::Title => {
                push_nav(&mut self.sounds, dy);
                self.title_row = cycle(self.title_row, dy, 2);
                let mut choose = enter;
                for (row, label) in ["Play", "Options"].iter().enumerate() {
                    let r = c.action("MHEAD", label, 196., 216. + 40. * row as f32, Min);
                    if r.hovered() && pointer_moved {
                        self.title_row = row;
                    }
                    if r.clicked() {
                        self.title_row = row;
                        choose = true;
                    }
                }
                c.icon("KEY", frame, 114., 198. + 40. * self.title_row as f32);
                c.picture_bottom_left("F_BMG", 27., 22.);
                c.picture_bottom_right("F_DMA", 24., 11.);
                if let Some(commit) = BUILD_COMMIT.filter(|s| !s.is_empty()) {
                    c.text("MMISS", commit, 632., 464., Max);
                }
                if c.action(
                    "MTEXT",
                    key_label(self.touch_labels, "Esc: Quit"),
                    320.,
                    450.,
                    Center,
                )
                .clicked()
                    || esc
                {
                    self.sounds.push(MenuSfx::Cancel);
                    self.quit = true;
                }
                if choose && self.title_row == 1 {
                    self.sounds.push(MenuSfx::Confirm);
                    self.page = Page::Options;
                    self.option_row = 0;
                    self.draft = self.settings;
                    self.bindings = self.save.career.options.keybindings.clone();
                    self.draft_filter = self.save.career.options.hud_filter;
                    self.draft_classic_controls = self.save.career.options.classic_controls;
                    self.draft_vibration = self.save.career.options.vibration;
                    self.draft_effects = self.save.career.options.effects;
                } else if choose && !self.chapters.is_empty() {
                    self.sounds.push(MenuSfx::Confirm);
                    self.page = Page::Player;
                }
            }
            Page::Options => {
                c.text("MHEAD", "Options", 320., 172., Center);
                push_nav(&mut self.sounds, dy);
                let rows = if self.vibration_supported { 8 } else { 7 };
                self.option_row = cycle(self.option_row.min(rows - 1), dy, rows);
                let mut labels = vec![
                    format!("Sound: {}", self.draft[0]),
                    format!("Music: {}", self.draft[1]),
                    format!(
                        "Text: {}",
                        ["Slow", "Normal", "Fast"][usize::from(self.draft[2] - 1)]
                    ),
                    format!(
                        "Music Mode: {}",
                        ["Radio", "Constant"][usize::from(self.draft[3])]
                    ),
                    format!("HUD: {}", self.draft_filter.name()),
                    format!(
                        "Classic Controls: {}",
                        if self.draft_classic_controls {
                            "On"
                        } else {
                            "Off"
                        }
                    ),
                    format!("Effects: {}", self.draft_effects.name()),
                ];
                if self.vibration_supported {
                    labels.push(format!(
                        "Vibration: {}",
                        if self.draft_vibration { "On" } else { "Off" }
                    ));
                }
                let mut adjust = dx;
                for (row, label) in labels.iter().enumerate() {
                    let r = c.action("MTEXT", label, 196., 210. + row as f32 * 24., Min);
                    if r.hovered() && pointer_moved {
                        self.option_row = row;
                    }
                    if r.clicked() {
                        self.option_row = row;
                        adjust = 1;
                    }
                }
                c.icon("KEY", frame, 114., 184. + self.option_row as f32 * 24.);
                let row = self.option_row;
                if row == 7 {
                    if adjust != 0 {
                        self.draft_vibration = !self.draft_vibration;
                        self.sounds.push(MenuSfx::Confirm);
                    }
                } else if row == 6 {
                    if adjust != 0 {
                        let i = usize::from(self.draft_effects.index());
                        self.draft_effects = EffectsQuality::ALL[cycle(i, adjust, 3)];
                        self.sounds.push(MenuSfx::Confirm);
                    }
                } else if row == 5 {
                    if adjust != 0 {
                        self.draft_classic_controls = !self.draft_classic_controls;
                        self.sounds.push(MenuSfx::Confirm);
                    }
                } else if row == 4 {
                    use ppc_render::hud::HudFilter::*;
                    let filters = [Original, Epx, SmoothHd];
                    let i = filters
                        .iter()
                        .position(|f| *f == self.draft_filter)
                        .unwrap_or(0);
                    self.draft_filter = filters[cycle(i, adjust, 3)];
                } else {
                    let (min, max) = [(0, 7), (0, 7), (1, 3), (0, 1)][row];
                    let prev = self.draft[row];
                    self.draft[row] = (i32::from(self.draft[row]) + adjust - min)
                        .rem_euclid(max - min + 1) as u8
                        + min as u8;
                    if adjust != 0 && self.draft[row] != prev {
                        match row {
                            0 => self.sounds.push(MenuSfx::SoundTest),
                            1 => {} // Music volume changes live with no SFX.
                            2 => self.sounds.push(MenuSfx::for_text_speed(self.draft[2])),
                            3 => self.sounds.push(MenuSfx::for_music_mode(self.draft[3])),
                            _ => {}
                        }
                    }
                }
                if c.action(
                    "MTEXT",
                    key_label(self.touch_labels, "K: Key bindings"),
                    196.,
                    412.,
                    Min,
                )
                .clicked()
                    || ui.input(|i| i.key_pressed(Key::K))
                {
                    self.binding_error.clear();
                    self.page = Page::Bindings;
                }
                if c.action(
                    "MTEXT",
                    key_label(self.touch_labels, "Enter: Save"),
                    640.,
                    450.,
                    Max,
                )
                .clicked()
                    || enter
                {
                    self.sounds.push(MenuSfx::Confirm);
                    self.settings = self.draft;
                    let options = &mut self.save.career.options;
                    [
                        options.sound_volume,
                        options.music_volume,
                        options.text_speed,
                        options.music_mode,
                    ] = self.settings;
                    options.hud_filter = self.draft_filter;
                    options.classic_controls = self.draft_classic_controls;
                    options.vibration = self.draft_vibration;
                    options.effects = self.draft_effects;
                    options.keybindings = self.bindings.clone();
                    self.save.commit();
                    self.options_done = self.in_game;
                    self.page = Page::Title;
                }
                if c.action(
                    "MTEXT",
                    key_label(self.touch_labels, "Esc: Cancel"),
                    0.,
                    450.,
                    Min,
                )
                .clicked()
                    || esc
                {
                    self.sounds.push(MenuSfx::Cancel);
                    self.options_done = self.in_game;
                    self.page = Page::Title;
                }
            }
            Page::Bindings => {
                egui::Window::new("Key bindings")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0., 0.])
                    .show(ui.ctx(), |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(340.0)
                            .show(ui, |ui| {
                                egui::Grid::new("game-keys").show(ui, |ui| {
                                    for action in Action::ALL {
                                        ui.label(action.layout().0);
                                        let label = if self.capture == Some(action) {
                                            "Press a key…".into()
                                        } else {
                                            action.label_for(&self.bindings)
                                        };
                                        if ui.button(label).clicked() {
                                            self.capture = Some(action);
                                            self.binding_error.clear();
                                        }
                                        ui.end_row();
                                    }
                                });
                            });
                        if !self.binding_error.is_empty() {
                            ui.label(&self.binding_error);
                        }
                        if ui.button("Restore default keys").clicked() {
                            self.bindings.clear();
                            self.capture = None;
                            self.binding_error.clear();
                        }
                        if ui.button("Back to options").clicked() || esc {
                            self.capture = None;
                            self.page = Page::Options;
                        }
                    });
            }
            Page::Reset => {
                c.picture(&format!("F_PLAY{}", self.player + 1), 396., 192.);
                c.picture("F_PLAYN", 356., 342.);
                c.text("MTEXT", &name, 446., 356., Center);
                push_nav(&mut self.sounds, dy);
                self.reset_row = cycle(self.reset_row, dy, 2);
                let mut confirm = enter;
                for (row, label) in ["Cancel", "Reset"].iter().enumerate() {
                    let r = c.action("MHEAD", label, 196., 216. + row as f32 * 40., Min);
                    if r.hovered() && pointer_moved {
                        self.reset_row = row;
                    }
                    if r.clicked() {
                        self.reset_row = row;
                        confirm = true;
                    }
                }
                c.icon("KEY", frame, 114., 198. + 40. * self.reset_row as f32);
                if confirm
                    && self.reset_row == 1
                    && let Err(e) = self.save.reset_player(self.player)
                {
                    self.error = e;
                }
                if confirm {
                    self.sounds.push(MenuSfx::Confirm);
                    self.page = Page::Player;
                } else if esc {
                    self.sounds.push(MenuSfx::Cancel);
                    self.page = Page::Player;
                }
            }
            Page::Player | Page::Rename => {
                c.picture(&format!("F_PLAY{}", self.player + 1), 268., 192.);
                c.text("MTEXT", "Scores", 500., 202., Center);
                {
                    let mut y = 226.;
                    for (id, title) in &self.chapters {
                        let key = crate::career::chapter_key(self.dataset, *id);
                        if let Some(score) = self.save.career.players[self.player].best.get(&key) {
                            c.text("MMISS", title, 414., y, Min);
                            c.text("MMISS", &score.to_string(), 612., y, Max);
                            y += 12.;
                        }
                    }
                }
                if self.page == Page::Rename {
                    let mut backspaced = false;
                    let mut typed = false;
                    ui.input(|i| {
                        if i.key_pressed(Key::Backspace) && self.edit_name.pop().is_some() {
                            backspaced = true;
                        }
                        for event in &i.events {
                            if let egui::Event::Text(s) = event {
                                for ch in s.chars().filter(|ch| ch.is_ascii_graphic() || *ch == ' ')
                                {
                                    if self.edit_name.len() < 14 {
                                        self.edit_name.push(ch);
                                        typed = true;
                                    }
                                }
                            }
                        }
                    });
                    if backspaced {
                        self.sounds.push(MenuSfx::Backspace);
                    }
                    if typed {
                        self.sounds.push(MenuSfx::TypeChar);
                    }
                    c.text("MHEAD", &self.edit_name, 318., 356., Center);
                    if c.action(
                        "MTEXT",
                        key_label(self.touch_labels, "Esc: Cancel"),
                        0.,
                        450.,
                        Min,
                    )
                    .clicked()
                        || esc
                    {
                        self.sounds.push(MenuSfx::Cancel);
                        self.page = Page::Player;
                    }
                    let finish = if self.edit_name.is_empty() {
                        "Enter: Reset"
                    } else {
                        "Enter: Finish"
                    };
                    if c.action(
                        "MTEXT",
                        key_label(self.touch_labels, finish),
                        640.,
                        450.,
                        Max,
                    )
                    .clicked()
                        || enter
                    {
                        self.sounds.push(MenuSfx::Confirm);
                        let new_name = if self.edit_name.is_empty() {
                            career::default_name(self.dataset, self.player)
                        } else {
                            &self.edit_name
                        };
                        self.save.career.players[self.player].name = new_name.to_owned();
                        self.save.commit();
                        self.page = Page::Player;
                    }
                    return None;
                }
                c.picture("F_PLAYN", 228., 342.);
                c.text("MTEXT", &name, 320., 356., Center);
                let prev = c.action("MTEXT", "<", 216., 356., Center).clicked();
                let next = c.action("MTEXT", ">", 420., 356., Center).clicked();
                if c.action(
                    "MMISS",
                    key_label(self.touch_labels, "Del: Rename"),
                    440.,
                    400.,
                    Min,
                )
                .clicked()
                    || ui.input(|i| i.key_pressed(Key::Delete))
                {
                    self.sounds.push(MenuSfx::Confirm);
                    self.edit_name.clear();
                    self.page = Page::Rename;
                }
                if c.action(
                    "MMISS",
                    key_label(self.touch_labels, "R: Reset"),
                    440.,
                    415.,
                    Min,
                )
                .clicked()
                    || ui.input(|i| i.key_pressed(Key::R))
                {
                    self.sounds.push(MenuSfx::Confirm);
                    self.reset_row = 0;
                    self.page = Page::Reset;
                }
                let player_delta = dx + i32::from(next) - i32::from(prev);
                if player_delta != 0 {
                    self.sounds.push(MenuSfx::PlayerSwitch);
                }
                self.player = cycle(self.player, player_delta, NAMES.len());
                if c.action(
                    "MTEXT",
                    key_label(self.touch_labels, "Enter: Play"),
                    640.,
                    450.,
                    Max,
                )
                .clicked()
                    || enter
                {
                    self.sounds.push(MenuSfx::Confirm);
                    self.save.career.current_slot = self.player;
                    self.save.commit();
                    self.checkpoints = match self.save.checkpoints(self.player, self.dataset) {
                        Ok(mut slots) => {
                            crate::checkpoint::check_slots(
                                &mut slots,
                                self.source.as_ref(),
                                self.dataset,
                                None,
                            );
                            slots
                        }
                        Err(e) => {
                            self.error = e;
                            vec![]
                        }
                    };
                    self.page = Page::Chapter;
                }
                if c.action(
                    "MTEXT",
                    key_label(self.touch_labels, "Esc: Cancel"),
                    0.,
                    450.,
                    Min,
                )
                .clicked()
                    || esc
                {
                    self.sounds.push(MenuSfx::Cancel);
                    self.page = Page::Title;
                }
            }
            Page::Continue | Page::Loads => {
                use crate::checkpoint::Kind;
                let chooser = self.page == Page::Loads;
                let section = self.chapters[self.chapter].0;
                let slots = || self.checkpoints.iter().filter(|s| s.section == section);
                let newest = slots().find(|s| s.incompatibility.is_none());
                self.option_row = cycle(self.option_row, dy, 3);
                let rows = if chooser {
                    ["Quicksave", "Mission autosave", "Back"]
                } else {
                    ["Continue", "Load checkpoint", "Start chapter"]
                };
                c.text("MHEAD", &name, 320., 125., Center);
                for (i, label) in rows.iter().enumerate() {
                    let y = 200. + 65. * i as f32;
                    let meta = if chooser && i < 2 {
                        slots().find(|s| s.kind == [Kind::Quick, Kind::Auto][i])
                    } else if !chooser && i == 0 {
                        newest
                    } else {
                        None
                    };
                    let resp = c.action("MTEXT", label, 180., y, Min);
                    if resp.hovered() && pointer_moved {
                        self.option_row = i;
                    }
                    let click = resp.clicked();
                    if (chooser && i < 2) || (!chooser && i == 0) {
                        let detail = meta.map_or_else(
                            || "No save for this chapter".to_string(),
                            |m| {
                                if let Some(reason) = m.incompatibility {
                                    reason.into()
                                } else {
                                    format!("{} · {}", m.kind.label(), m.description())
                                }
                            },
                        );
                        c.text("MMISS", &detail, 180., y + 22., Min);
                    }
                    if i == self.option_row {
                        c.icon("KEY", frame, 103., y - 18.);
                    }
                    if click || (enter && self.option_row == i) {
                        if let Some(m) = meta.filter(|m| m.incompatibility.is_none()) {
                            self.requested_load = Some(m.kind);
                        } else if !chooser && i == 1 {
                            self.page = Page::Loads;
                            self.option_row = 0;
                        } else if !chooser && i == 2 {
                            return Some(section);
                        } else if chooser && i == 2 {
                            self.page = Page::Continue;
                            self.option_row = 0;
                        }
                        break;
                    }
                }
                if c.action(
                    "MTEXT",
                    key_label(self.touch_labels, "Esc: Cancel"),
                    0.,
                    450.,
                    Min,
                )
                .clicked()
                    || esc
                {
                    self.page = if chooser {
                        Page::Continue
                    } else {
                        Page::Chapter
                    };
                    self.option_row = 0;
                }
            }
            Page::Chapter => {
                let group = |id: u32| id / 100;
                let mut cities: Vec<_> = self.chapters.iter().map(|(id, _)| group(*id)).collect();
                cities.sort_unstable();
                cities.dedup();
                let mut city = group(self.chapters[self.chapter].0);
                if dx != 0 {
                    self.sounds.push(if dx < 0 {
                        MenuSfx::CityLeft
                    } else {
                        MenuSfx::CityRight
                    });
                    let current = cities.iter().position(|g| *g == city).unwrap_or_default();
                    city = cities[cycle(current, dx, cities.len())];
                    self.chapter = self
                        .chapters
                        .iter()
                        .position(|(id, _)| group(*id) == city)
                        .unwrap();
                }
                let rows: Vec<_> = self
                    .chapters
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (id, _))| (group(*id) == city).then_some(i))
                    .collect();
                let row = rows
                    .iter()
                    .position(|&i| i == self.chapter)
                    .unwrap_or_default();
                if dy != 0 && rows.len() > 1 {
                    push_nav(&mut self.sounds, dy);
                }
                self.chapter = rows[cycle(row, dy, rows.len())];
                c.text("MTEXT", "Public Enemies", 532., 130., Center);
                if matches!(self.dataset, Dataset::London69 | Dataset::London61) {
                    let key =
                        crate::career::chapter_key(self.dataset, self.chapters[self.chapter].0);
                    let mut scores: Vec<_> = self
                        .save
                        .career
                        .players
                        .iter()
                        .filter_map(|p| Some((*p.best.get(&key)?, &p.name)))
                        .collect();
                    scores.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
                    for (line, (score, name)) in scores.into_iter().take(3).enumerate() {
                        let y = 154. + 12. * line as f32;
                        c.text("MMISS", name, 440., y, Min);
                        c.text("MMISS", &score.to_string(), 624., y, Max);
                    }
                } else {
                    let career = &self.save.career;
                    let index = SECTIONS
                        .iter()
                        .position(|&s| s == self.chapters[self.chapter].0)
                        .unwrap_or(self.chapter % career.high_scores.len());
                    for (line, row) in (0..3).rev().enumerate() {
                        let entry = &career.high_scores[index][row];
                        let y = 154. + 12. * line as f32;
                        c.text("MMISS", &entry.name, 440., y, Min);
                        c.text("MMISS", &entry.score.to_string(), 624., y, Max);
                    }
                }
                for city_id in cities {
                    let (name, icon, ix, iy, x, y, tx) = match (self.dataset, city_id) {
                        (Dataset::WindyCity, 0) => {
                            ("Chicago", "CITY4", 224., 240., 212., 308., 200.)
                        }
                        (Dataset::WindyCity, 1) => {
                            ("South Side", "CITY1", 82., 230., 80., 302., 88.)
                        }
                        (Dataset::WindyCity, _) => {
                            ("North Side", "CITY3", 374., 338., 368., 410., 368.)
                        }
                        (Dataset::London69, _) => {
                            ("London 1969", "CITY4", 252., 240., 212., 308., 200.)
                        }
                        (Dataset::London61, _) => {
                            ("London 1961", "CITY4", 252., 240., 212., 308., 200.)
                        }
                        (_, 0) => (
                            self.city_names[0].as_str(),
                            "CITY4",
                            470.,
                            242.,
                            470.,
                            306.,
                            488.,
                        ),
                        (_, 1) => (
                            self.city_names[1].as_str(),
                            "CITY1",
                            82.,
                            230.,
                            80.,
                            302.,
                            88.,
                        ),
                        (_, _) => (
                            self.city_names[2].as_str(),
                            "CITY3",
                            374.,
                            338.,
                            368.,
                            410.,
                            368.,
                        ),
                    };
                    c.icon(icon, frame, ix, iy);
                    if c.action("MTEXT", name, x, y, Min).clicked()
                        || ui
                            .interact(
                                c.rect(ix, iy, 64., 64.),
                                ui.scope_id().with(city_id),
                                egui::Sense::click(),
                            )
                            .clicked()
                    {
                        if city_id != city {
                            self.sounds.push(MenuSfx::CityRight);
                        }
                        self.chapter = self
                            .chapters
                            .iter()
                            .position(|(id, _)| group(*id) == city_id)
                            .unwrap();
                    }
                    if city_id == city {
                        for (r, &index) in rows.iter().enumerate() {
                            let ty = y + 30. + r as f32 * 15.;
                            if self.chapter == index {
                                c.icon("KEY", frame, tx - 70., ty - 31.);
                            }
                            if c.action(
                                "MMISS",
                                &format!("{}: {}", r + 1, self.chapters[index].1),
                                tx,
                                ty,
                                Min,
                            )
                            .clicked()
                            {
                                if self.chapter != index {
                                    self.sounds.push(MenuSfx::NavDown);
                                }
                                self.chapter = index;
                            }
                        }
                    }
                }
                // GTA8 offers a chapter's scene again once it has played.
                let section = self.chapters[self.chapter].0;
                let replay = self.save.career.players[self.player]
                    .seen
                    .contains(&crate::career::chapter_key(self.dataset, section))
                    .then(|| cutscene::index_of(self.dataset, section))
                    .flatten();
                let space = ui.input(|i| i.key_pressed(Key::Space));
                if let Some(index) = replay
                    && (c
                        .action(
                            "MTEXT",
                            key_label(self.touch_labels, "Space: Cut-scene"),
                            320.,
                            450.,
                            Center,
                        )
                        .clicked()
                        || space)
                {
                    self.sounds.push(MenuSfx::Confirm);
                    self.cutscene = Cutscene::load(self.source.as_ref(), self.dataset, index);
                } else if c
                    .action(
                        "MTEXT",
                        key_label(self.touch_labels, "Esc: Cancel"),
                        0.,
                        450.,
                        Min,
                    )
                    .clicked()
                    || esc
                {
                    self.sounds.push(MenuSfx::Cancel);
                    self.page = Page::Player;
                } else if c
                    .action(
                        "MTEXT",
                        key_label(self.touch_labels, "Enter: Play"),
                        640.,
                        450.,
                        Max,
                    )
                    .clicked()
                    || enter
                {
                    self.sounds.push(MenuSfx::Confirm);
                    let section = self.chapters[self.chapter].0;
                    if self
                        .checkpoints
                        .iter()
                        .any(|s| s.section == section && s.incompatibility.is_none())
                    {
                        self.option_row = 0;
                        self.page = Page::Continue;
                    } else {
                        return Some(section);
                    }
                }
            }
        }
        if !self.error.is_empty() || !status.is_empty() || !self.save.error.is_empty() {
            c.text(
                "MTEXT",
                if !self.save.error.is_empty() {
                    &self.save.error
                } else if status.is_empty() {
                    &self.error
                } else {
                    status
                },
                320.,
                420.,
                Center,
            );
        }
        None
    }
}
fn cycle(index: usize, delta: i32, len: usize) -> usize {
    (index as i32 + delta).rem_euclid(len as i32) as usize
}

fn push_nav(sounds: &mut Vec<MenuSfx>, dy: i32) {
    if dy < 0 {
        sounds.push(MenuSfx::NavUp);
    } else if dy > 0 {
        sounds.push(MenuSfx::NavDown);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_labels_drop_the_key() {
        assert_eq!(key_label(false, "Esc: Quit"), "Esc: Quit");
        assert_eq!(key_label(true, "Esc: Quit"), "Quit");
        assert_eq!(key_label(true, "Del: Rename"), "Rename");
        assert_eq!(key_label(true, "Play"), "Play");
    }

    fn two_chapter_menu() -> Menu {
        let mut source = ppc_assets::MemSource::new();
        source.insert(
            "GTADATA/MISSION.INI",
            b"[1]\nFirst,1,NYC.CMP\n0\n-1\n-1\n[102]\nSecond,1,SANB.CMP\n0\n-1\n-1\n[1001]\nMultiplayer,1,NYC.CMP\n0\n-1\n-1\n"
                .to_vec(),
        );
        let fxt = ppc_formats::fxt::Fxt::from_entries(vec![ppc_formats::fxt::FxtEntry {
            key: "city1".into(),
            text: b"Second City".to_vec(),
        }]);
        source.insert("GTADATA/ENGLISH.FXT", fxt.encode());
        Menu::with_store(Box::new(source), SaveStore::memory())
    }

    fn keyboard() -> impl Fn(&mut Menu, Key) -> Option<u32> {
        let ctx = egui::Context::default();
        move |menu, key| {
            let mut launch = None;
            for pressed in [true, false] {
                let mut input = egui::RawInput::default();
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
                let mut output = ctx.run_ui(input, |ui| {
                    launch = launch.or(menu.draw(ui, ""));
                });
                output.textures_delta.clear();
            }
            launch
        }
    }

    #[test]
    fn space_replays_a_seen_chapters_cut_scene_and_enter_ends_it() {
        let mut source = ppc_assets::MemSource::new();
        source.insert(
            "GTADATA/MISSION.INI",
            b"[1]\nFirst,1,NYC.CMP\n0\n-1\n-1\n[102]\nSecond,1,SANB.CMP\n0\n-1\n-1\n".to_vec(),
        );
        let fxt = ppc_formats::fxt::Fxt::from_entries(vec![ppc_formats::fxt::FxtEntry {
            key: "cut00".into(),
            text: b"A warning.".to_vec(),
        }]);
        source.insert("GTADATA/ENGLISH.FXT", fxt.encode());
        source.insert("GTADATA/CUT0.RAT", vec![1; 640 * 480]);
        source.insert("GTADATA/CUT0.ACT", vec![9; 768]);
        // Two seconds of silence at 1000 bytes a second.
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\xe8\x03\0\0\xe8\x03\0\0\x01\0\x08\0data\xd0\x07\0\0".to_vec();
        wav.resize(wav.len() + 2000, 128);
        source.insert("GTADATA/AUDIO/0.WAV", wav);
        let mut menu = Menu::with_store(Box::new(source), SaveStore::memory());
        let press = keyboard();
        press(&mut menu, Key::Enter);
        press(&mut menu, Key::Enter);
        assert!(menu.page == Page::Chapter);

        press(&mut menu, Key::Space);
        assert!(menu.cutscene.is_none(), "not seen yet");

        menu.save.career.players[menu.player].seen = vec![1];
        assert_eq!(press(&mut menu, Key::Space), None);
        assert!(menu.cutscene.is_some());
        assert!(matches!(
            menu.take_cutscene_audio(),
            Some(CutsceneAudio::Start(_))
        ));
        assert_eq!(
            press(&mut menu, Key::Enter),
            None,
            "Enter ends it, no launch"
        );
        assert!(menu.cutscene.is_none());
        assert!(matches!(
            menu.take_cutscene_audio(),
            Some(CutsceneAudio::Stop)
        ));
        assert!(menu.page == Page::Chapter);
    }

    #[test]
    fn checkpoint_choices_follow_the_selected_chapter() {
        use crate::checkpoint::{Kind, Summary, VERSION};
        let mut menu = two_chapter_menu();
        let press = keyboard();
        press(&mut menu, Key::Enter);
        press(&mut menu, Key::Enter);
        assert!(menu.page == Page::Chapter);

        // Inject validated summaries in newest-first order.
        let save = |kind, section, saved_at| Summary {
            kind,
            section,
            chapter: section.to_string(),
            job: None,
            tick: 0,
            score: 0,
            saved_at,
            version: VERSION,
            fingerprint: vec![],
            incompatibility: None,
        };
        menu.checkpoints = vec![save(Kind::Quick, 102, 2), save(Kind::Auto, 1, 1)];
        assert_eq!(press(&mut menu, Key::Enter), None);
        assert!(menu.page == Page::Continue);
        press(&mut menu, Key::Enter);
        assert_eq!(menu.requested_load.take(), Some(Kind::Auto));
        press(&mut menu, Key::ArrowDown);
        press(&mut menu, Key::Enter);
        assert!(menu.page == Page::Loads);
        press(&mut menu, Key::Enter);
        assert_eq!(menu.requested_load, None);
        press(&mut menu, Key::Escape);
        press(&mut menu, Key::Escape);
        assert!(menu.page == Page::Chapter);
        press(&mut menu, Key::ArrowRight);
        press(&mut menu, Key::Enter);
        press(&mut menu, Key::ArrowUp);
        assert_eq!(press(&mut menu, Key::Enter), Some(102));
        menu.checkpoints[0].incompatibility = Some("Incompatible version");
        press(&mut menu, Key::Escape);
        assert_eq!(press(&mut menu, Key::Enter), Some(102));
    }

    #[test]
    fn player_and_chapter_can_be_selected_before_launch() {
        let mut menu = two_chapter_menu();
        assert_eq!(menu.city_names, ["NYC", "Second City", "MIAMI"]);
        assert_eq!(menu.chapters.len(), 2);
        let keyboard = keyboard();
        let mut press = |key| keyboard(&mut menu, key);
        for key in [
            Key::Enter,
            Key::ArrowRight,
            Key::Enter,
            Key::Escape,
            Key::Enter,
            Key::ArrowRight,
        ] {
            assert_eq!(press(key), None);
        }
        assert_eq!(press(Key::Enter), Some(102));
        assert_eq!(menu.name(), "Katie");
        assert_eq!(
            menu.drain_sounds(),
            vec![
                MenuSfx::Confirm,
                MenuSfx::PlayerSwitch,
                MenuSfx::Confirm,
                MenuSfx::Cancel,
                MenuSfx::Confirm,
                MenuSfx::CityRight,
                MenuSfx::Confirm,
            ]
        );
    }

    #[test]
    fn windy_city_menu_detects_dataset_and_launches_chapter() {
        let mut source = ppc_assets::MemSource::new();
        source.insert(
            "GTADATA/MISSION.INI",
            b"[1]\nThe El Train Tail,22,windy.cmp,0,\n0\n-1\n-1\n[3]\nLower Wacker,22,windy.cmp,0,\n0\n-1\n-1\n[1001]\nMultiplayer,1,windy.cmp,0,\n0\n-1\n-1\n"
                .to_vec(),
        );
        source.insert("GTADATA/WINDY.CMP", vec![]);
        let mut menu =
            Menu::with_store_for(Box::new(source), SaveStore::memory(), Some(Dataset::Gta));
        assert_eq!(menu.dataset, Dataset::WindyCity);
        assert_eq!(menu.name(), "Ness");
        assert_eq!(
            menu.chapters,
            vec![
                (1, "The El Train Tail".to_string()),
                (3, "Lower Wacker".to_string()),
            ]
        );
        let ctx = egui::Context::default();
        let mut press = |key| {
            let mut launch = None;
            for pressed in [true, false] {
                let mut input = egui::RawInput::default();
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
                let mut output = ctx.run_ui(input, |ui| {
                    launch = launch.or(menu.draw(ui, ""));
                });
                output.textures_delta.clear();
            }
            launch
        };
        assert_eq!(press(Key::Enter), None);
        assert_eq!(press(Key::Enter), None);
        assert_eq!(press(Key::ArrowDown), None);
        assert_eq!(press(Key::Enter), Some(3));
    }

    #[test]
    fn options_menu_cycles_and_saves_effects_and_vibration() {
        let mut source = ppc_assets::MemSource::new();
        source.insert(
            "GTADATA/MISSION.INI",
            b"[1]\nFirst,1,NYC.CMP\n0\n-1\n-1\n".to_vec(),
        );
        let mut menu = Menu::with_store(Box::new(source), SaveStore::memory());
        assert_eq!(menu.save.career.options.effects, EffectsQuality::High);
        menu.open_options();

        let ctx = egui::Context::default();
        let press = |menu: &mut Menu, key| {
            for pressed in [true, false] {
                let mut input = egui::RawInput::default();
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
                let mut output = ctx.run_ui(input, |ui| {
                    let _ = menu.draw(ui, "");
                });
                output.textures_delta.clear();
            }
        };

        // Nothing can vibrate: ArrowUp wraps to Effects, the last row.
        press(&mut menu, Key::ArrowUp);
        assert_eq!(menu.option_row, 6);
        press(&mut menu, Key::ArrowDown);
        assert_eq!(menu.option_row, 0);

        // A rumbling pad appears: Vibration is shown below Effects.
        menu.vibration_supported = true;
        // Row 0 -> Row 7 (Vibration) via ArrowUp wrap, toggled off with the arrows.
        press(&mut menu, Key::ArrowUp);
        assert_eq!(menu.option_row, 7);
        assert!(menu.draft_vibration);
        assert!(menu.vibration());
        press(&mut menu, Key::ArrowRight);
        assert!(!menu.draft_vibration);
        // The menu stops buzzing as soon as the option is turned off.
        assert!(!menu.vibration());
        // Row 6 (Effects): cycle with the arrows, save both with Enter.
        press(&mut menu, Key::ArrowUp);
        assert_eq!(menu.option_row, 6);
        press(&mut menu, Key::ArrowRight);
        assert_eq!(menu.draft_effects, EffectsQuality::Low);
        press(&mut menu, Key::ArrowRight);
        assert_eq!(menu.draft_effects, EffectsQuality::Medium);
        press(&mut menu, Key::Enter);
        assert_eq!(menu.save.career.options.effects, EffectsQuality::Medium);
        assert!(!menu.save.career.options.vibration);
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires the original game data"]
fn original_menu_art_and_chapters_load() {
    let source = crate::DataPath::resolve(None).unwrap().open().unwrap();
    let mut menu = Menu::with_store(source, SaveStore::memory());
    assert_eq!(menu.chapters.len(), 6);
    assert!(menu.save.error.is_empty());
    let ctx = egui::Context::default();
    for slot in 0..8 {
        menu.page = Page::Player;
        menu.player = slot;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            menu.draw(ui, "");
        });
        output.textures_delta.clear();
    }
    assert!(menu.art.all_loaded());
}
