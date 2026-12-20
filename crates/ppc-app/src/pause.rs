//! In-game Esc pause menu: GTA 1 front-end art over the paused city,
//! interactive City Map screen, and full Controls keybinding screen.

use egui::{Align, Color32, CornerRadius, FontId, Key, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use ppc_assets::AssetSource;
use ppc_audio::MenuSfx;
use ppc_formats::style::Style;
use ppc_sim::world::World;
use winit::keyboard::KeyCode;

use crate::checkpoint::{Kind, Summary};
use crate::controls::{self, Action, ActionGroup, Bindings, ControlPreset};
use crate::cutscene::{Cutscene, CutsceneAudio};
use crate::map_view::{
    GTA_GOLD, MapScreen, PANEL_BG, PANEL_BORDER, PANEL_CARD, TEXT_MAIN, TEXT_MUTED, gta_button,
};
use crate::menu::art::{Art, Canvas};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PausePage {
    Root,
    Map,
    Controls,
    Loads,
    Confirm(PauseAction),
    Result,
    /// The chapter's cut-scene, before or from the result screen.
    Cutscene,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PauseAction {
    #[default]
    None,
    Resume,
    Save,
    Load(Kind),
    Options,
    Restart,
    NextChapter,
    /// Play the passed chapter's cut-scene again (Space on the result screen).
    Cutscene,
    Retry,
    ReturnToTitle,
    #[cfg(not(target_arch = "wasm32"))]
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootItem {
    Resume,
    Save,
    Loads,
    Options,
    Restart,
    Retry,
    Map,
    Controls,
    Title,
    #[cfg(not(target_arch = "wasm32"))]
    Quit,
}

impl RootItem {
    const fn label(self) -> &'static str {
        match self {
            Self::Resume => "Resume",
            Self::Save => "Quicksave",
            Self::Loads => "Load checkpoint",
            Self::Options => "Options",
            Self::Restart => "Restart chapter",
            Self::Retry => "Retry save",
            Self::Map => "City Map",
            Self::Controls => "Controls",
            Self::Title => "Main Menu",
            #[cfg(not(target_arch = "wasm32"))]
            Self::Quit => "Quit",
        }
    }
}

pub struct PauseMenu {
    pub open: bool,
    pub slots: Vec<Summary>,
    pub retry: bool,
    pub page: PausePage,
    /// True when opened directly via the Map hotkey (`M`), so closing returns straight to play.
    opened_directly_to_map: bool,
    row: usize,
    pub map: MapScreen,
    capture: Option<Action>,
    binding_error: String,
    pub bindings_changed: bool,
    sounds: Vec<MenuSfx>,
    /// The player is on the touch screen: no key names in the labels, and
    /// no "Esc: Resume" under a menu that starts with Resume.
    pub touch_labels: bool,
    cutscene: Option<Cutscene>,
    cutscene_audio: Option<CutsceneAudio>,
    /// The result screen offers the passed chapter's cut-scene again.
    pub cutscene_replay: bool,
}

impl Default for PauseMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl PauseMenu {
    pub fn new() -> Self {
        Self {
            open: false,
            slots: vec![],
            retry: false,
            page: PausePage::Root,
            opened_directly_to_map: false,
            row: 0,
            map: MapScreen::new(),
            capture: None,
            binding_error: String::new(),
            bindings_changed: false,
            sounds: Vec::new(),
            touch_labels: false,
            cutscene: None,
            cutscene_audio: None,
            cutscene_replay: false,
        }
    }

    /// Show `scene`, then the result screen.
    pub fn play_cutscene(&mut self, scene: Cutscene) {
        self.open = true;
        self.page = PausePage::Cutscene;
        self.cutscene = Some(scene);
    }

    /// The cut-scene's voice to start or stop, once.
    pub fn take_cutscene_audio(&mut self) -> Option<CutsceneAudio> {
        self.cutscene_audio.take()
    }

    pub fn open_root(&mut self) {
        self.open = true;
        self.page = PausePage::Root;
        self.opened_directly_to_map = false;
        self.row = 0;
        self.capture = None;
        self.binding_error.clear();
        self.sounds.push(MenuSfx::Confirm);
    }

    pub fn open_map(&mut self, world: &World, direct: bool) {
        self.open = true;
        self.page = PausePage::Map;
        self.opened_directly_to_map = direct;
        self.capture = None;
        self.binding_error.clear();
        self.map.open_for_world(world);
        self.sounds.push(MenuSfx::Confirm);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.page = PausePage::Root;
        self.opened_directly_to_map = false;
        self.capture = None;
        self.binding_error.clear();
    }

    #[cfg(test)]
    pub fn is_capturing_key(&self) -> bool {
        self.open && self.page == PausePage::Controls && self.capture.is_some()
    }

    /// Handle a raw physical key press when capturing a binding or toggling Map directly.
    /// Returns `true` if the key was consumed.
    pub fn handle_physical_key(&mut self, key: KeyCode, bindings: &mut Bindings) -> bool {
        if !self.open {
            return false;
        }
        if self.page == PausePage::Controls
            && let Some(action) = self.capture
        {
            if key == KeyCode::Escape {
                self.capture = None;
                self.binding_error.clear();
                self.sounds.push(MenuSfx::Cancel);
            } else if matches!(key, KeyCode::Backspace | KeyCode::Delete) {
                bindings.remove(&action);
                self.capture = None;
                self.binding_error.clear();
                self.bindings_changed = true;
                self.sounds.push(MenuSfx::Confirm);
            } else {
                match controls::assign_binding(bindings, action, key) {
                    Ok(()) => {
                        self.capture = None;
                        self.binding_error.clear();
                        self.bindings_changed = true;
                        self.sounds.push(MenuSfx::Confirm);
                    }
                    Err(msg) => {
                        self.binding_error = msg;
                        self.sounds.push(MenuSfx::Cancel);
                    }
                }
            }
            return true;
        }
        // Pressing the bound Map key (`M`) while on the Map screen closes it cleanly.
        if self.page == PausePage::Map && Action::Map.matches(bindings, key) {
            self.sounds.push(MenuSfx::Cancel);
            if self.opened_directly_to_map {
                self.close();
            } else {
                self.page = PausePage::Root;
            }
            return true;
        }
        false
    }

    pub fn drain_sounds(&mut self) -> Vec<MenuSfx> {
        std::mem::take(&mut self.sounds)
    }

    pub fn take_bindings_changed(&mut self) -> bool {
        std::mem::take(&mut self.bindings_changed)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        art: &mut Art,
        src: &dyn AssetSource,
        world: &World,
        style: &Style,
        level_name: &str,
        bindings: &mut Bindings,
        can_return_to_title: bool,
    ) -> PauseAction {
        let action = self.draw_inner(
            ui,
            art,
            src,
            world,
            style,
            level_name,
            bindings,
            can_return_to_title,
        );
        if art.take_hover_tick() {
            self.sounds.push(MenuSfx::NavDown);
        }
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_inner(
        &mut self,
        ui: &mut Ui,
        art: &mut Art,
        src: &dyn AssetSource,
        world: &World,
        style: &Style,
        level_name: &str,
        bindings: &mut Bindings,
        can_return_to_title: bool,
    ) -> PauseAction {
        if !self.open {
            return PauseAction::None;
        }

        let esc = ui.input(|i| i.key_pressed(Key::Escape));

        match self.page {
            PausePage::Cutscene => {
                let playing = self.cutscene.as_mut().is_some_and(|c| c.draw(ui, art, src));
                if let Some(a) = self.cutscene.as_mut().and_then(Cutscene::take_audio) {
                    self.cutscene_audio = Some(a);
                }
                if !playing {
                    self.cutscene = None;
                    self.page = PausePage::Result;
                }
                PauseAction::None
            }
            PausePage::Result => {
                let passed = world.chapter_result == Some(1);
                let mut c = Canvas::new_overlay(ui, art, src);
                c.text(
                    "MHEAD",
                    if passed {
                        "Chapter complete"
                    } else {
                        "Chapter ended"
                    },
                    320.,
                    135.,
                    Align::Center,
                );
                c.text(
                    "MTEXT",
                    &format!("Final score: {}", world.score.score),
                    320.,
                    195.,
                    Align::Center,
                );
                if c.action(
                    "MTEXT",
                    if passed {
                        "Continue"
                    } else {
                        "Restart chapter"
                    },
                    320.,
                    272.,
                    Align::Center,
                )
                .clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter))
                {
                    return if passed {
                        PauseAction::NextChapter
                    } else {
                        PauseAction::Restart
                    };
                }
                if c.action("MTEXT", "Main menu", 320., 322., Align::Center)
                    .clicked()
                    || esc
                {
                    return PauseAction::ReturnToTitle;
                }
                let mut y = 372.;
                if self.retry {
                    if c.action("MTEXT", "Retry save", 320., y, Align::Center)
                        .clicked()
                    {
                        return PauseAction::Retry;
                    }
                    y += 50.;
                }
                if passed && self.cutscene_replay {
                    let label = if self.touch_labels {
                        "Cut-scene"
                    } else {
                        "Space: Cut-scene"
                    };
                    if c.action("MTEXT", label, 320., y, Align::Center).clicked()
                        || ui.input(|i| i.key_pressed(Key::Space))
                    {
                        return PauseAction::Cutscene;
                    }
                }
                PauseAction::None
            }
            PausePage::Loads | PausePage::Confirm(_) => {
                let confirm = if let PausePage::Confirm(action) = self.page {
                    Some(action)
                } else {
                    None
                };
                let mut c = Canvas::new_overlay(ui, art, src);
                let title = match confirm {
                    Some(PauseAction::Restart) => "Restart this chapter?",
                    Some(PauseAction::ReturnToTitle) => "Return to title?",
                    Some(_) => "Quit to desktop?",
                    None => "Load checkpoint",
                };
                c.text("MHEAD", title, 320., 108., Align::Center);
                let (dy, enter, pointer_moved) = ui.input(|i| {
                    (
                        i32::from(i.key_pressed(Key::ArrowDown))
                            - i32::from(i.key_pressed(Key::ArrowUp)),
                        i.key_pressed(Key::Enter),
                        i.pointer.delta().length_sq() > 0.0,
                    )
                });
                let count = if confirm.is_some() { 2 } else { 3 };
                self.row = (self.row as i32 + dy).rem_euclid(count) as usize;
                for i in 0..count as usize {
                    let kind = if i == 0 { Kind::Quick } else { Kind::Auto };
                    let meta = self.slots.iter().find(|m| m.kind == kind);
                    let (label, enabled) = if confirm.is_some() {
                        (if i == 0 { "Cancel" } else { "Confirm" }, true)
                    } else if i == 2 {
                        ("Back", true)
                    } else {
                        (
                            kind.label(),
                            meta.is_some_and(|m| m.incompatibility.is_none()),
                        )
                    };
                    let y = 190. + 70. * i as f32;
                    let resp = c.action("MTEXT", label, 180., y, Align::Min);
                    if resp.hovered() && pointer_moved {
                        self.row = i;
                    }
                    let clicked = resp.clicked();
                    if confirm.is_none() && i < 2 {
                        let desc = meta.map_or_else(
                            || "Empty".into(),
                            |m| {
                                m.incompatibility
                                    .map_or_else(|| m.description(), String::from)
                            },
                        );
                        c.text("MMISS", &desc, 180., y + 24., Align::Min);
                    }
                    if self.row == i {
                        c.icon("KEY", 0, 103., y - 18.);
                    }
                    if enabled && (clicked || (enter && self.row == i)) {
                        self.page = PausePage::Root;
                        self.row = 0;
                        return match confirm {
                            Some(a) if i == 1 => a,
                            None if i < 2 => PauseAction::Load(kind),
                            _ => PauseAction::None,
                        };
                    }
                }
                if confirm.is_some() {
                    c.text(
                        "MMISS",
                        "Progress since your last save will be lost.",
                        320.,
                        355.,
                        Align::Center,
                    );
                }
                if esc {
                    self.page = PausePage::Root;
                    self.row = 0;
                }
                PauseAction::None
            }
            PausePage::Root => {
                self.draw_root(ui, art, src, world, bindings, can_return_to_title, esc)
            }
            PausePage::Map => {
                let back = self
                    .map
                    .draw(ui, world, style, level_name, self.opened_directly_to_map);
                if back || esc {
                    self.sounds.push(MenuSfx::Cancel);
                    if self.opened_directly_to_map {
                        self.close();
                        return PauseAction::Resume;
                    }
                    self.page = PausePage::Root;
                }
                PauseAction::None
            }
            PausePage::Controls => {
                let back = self.draw_controls(ui, bindings);
                if back || (esc && self.capture.is_none()) {
                    self.capture = None;
                    self.binding_error.clear();
                    self.sounds.push(MenuSfx::Cancel);
                    self.page = PausePage::Root;
                }
                PauseAction::None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_root(
        &mut self,
        ui: &mut Ui,
        art: &mut Art,
        src: &dyn AssetSource,
        world: &World,
        bindings: &Bindings,
        can_return_to_title: bool,
        esc: bool,
    ) -> PauseAction {
        use Align::{Center, Min};
        let mut items = vec![
            RootItem::Resume,
            RootItem::Save,
            RootItem::Loads,
            RootItem::Map,
            RootItem::Options,
            RootItem::Controls,
            RootItem::Restart,
        ];
        if self.retry {
            items.push(RootItem::Retry);
        }
        if can_return_to_title {
            items.push(RootItem::Title);
        }
        #[cfg(not(target_arch = "wasm32"))]
        items.push(RootItem::Quit);

        let (frame, enter, dy) = ui.input(|i| {
            (
                (i.time * 9.1) as usize,
                i.key_pressed(Key::Enter),
                i32::from(i.key_pressed(Key::ArrowDown)) - i32::from(i.key_pressed(Key::ArrowUp)),
            )
        });
        if dy < 0 {
            self.sounds.push(MenuSfx::NavUp);
        } else if dy > 0 {
            self.sounds.push(MenuSfx::NavDown);
        }
        self.row = (self.row as i32 + dy).rem_euclid(items.len() as i32) as usize;

        let mut c = Canvas::new_overlay(ui, art, src);
        c.text("MHEAD", "Paused", 320., 58., Center);

        let mut choose = enter;
        let start_y = 108.;
        let step_y = 32.;
        for (i, item) in items.iter().enumerate() {
            let y = start_y + step_y * i as f32;
            let hotkey = if self.touch_labels {
                "Quicksave".to_string()
            } else {
                format!("Quicksave ({})", Action::Quicksave.label_for(bindings))
            };
            let label = match item {
                RootItem::Save => crate::checkpoint::unavailable(world).unwrap_or(&hotkey),
                _ => item.label(),
            };
            let resp = c.action("MTEXT", label, 196., y, Min);
            if resp.hovered() && ui.input(|inp| inp.pointer.delta().length_sq() > 0.0) {
                self.row = i;
            }
            if resp.clicked() {
                self.row = i;
                choose = true;
            }
        }
        c.icon("KEY", frame, 114., start_y - 18. + step_y * self.row as f32);

        let tapped = !self.touch_labels
            && c.action("MTEXT", "Esc: Resume", 320., 442., Center)
                .clicked();
        if tapped || esc {
            self.sounds.push(MenuSfx::Cancel);
            self.close();
            return PauseAction::Resume;
        }

        if choose {
            match items[self.row] {
                RootItem::Resume => {
                    self.sounds.push(MenuSfx::Confirm);
                    self.close();
                    return PauseAction::Resume;
                }
                RootItem::Save if crate::checkpoint::unavailable(world).is_none() => {
                    return PauseAction::Save;
                }
                RootItem::Save => {}
                RootItem::Retry => return PauseAction::Retry,
                RootItem::Options => return PauseAction::Options,
                RootItem::Loads => {
                    self.page = PausePage::Loads;
                    self.row = 0;
                }
                RootItem::Restart => {
                    self.page = PausePage::Confirm(PauseAction::Restart);
                    self.row = 0;
                }
                RootItem::Map => {
                    self.open_map(world, false);
                }
                RootItem::Controls => {
                    self.sounds.push(MenuSfx::Confirm);
                    self.capture = None;
                    self.binding_error.clear();
                    self.page = PausePage::Controls;
                }
                RootItem::Title => {
                    self.sounds.push(MenuSfx::Confirm);
                    self.page = PausePage::Confirm(PauseAction::ReturnToTitle);
                    self.row = 0;
                }
                #[cfg(not(target_arch = "wasm32"))]
                RootItem::Quit => {
                    self.sounds.push(MenuSfx::Cancel);
                    self.page = PausePage::Confirm(PauseAction::Quit);
                    self.row = 0;
                }
            }
        }
        PauseAction::None
    }

    fn draw_controls(&mut self, ui: &mut Ui, bindings: &mut Bindings) -> bool {
        let area = ui.max_rect();
        ui.painter()
            .rect_filled(area, 0.0, Color32::from_black_alpha(206));

        let panel_w = (area.width() - 36.0).clamp(320.0, 820.0);
        let panel_h = (area.height() - 36.0).clamp(320.0, 620.0);
        let frame_rect = Rect::from_center_size(area.center(), vec2(panel_w, panel_h));

        ui.painter().rect(
            frame_rect,
            CornerRadius::same(6),
            PANEL_BG,
            Stroke::new(2.0, GTA_GOLD),
            StrokeKind::Inside,
        );

        let header_h = 46.0;
        let preset_h = 42.0;
        let footer_h = 40.0;

        let header_rect = Rect::from_min_max(
            frame_rect.min,
            pos2(frame_rect.max.x, frame_rect.min.y + header_h),
        );
        let preset_rect = Rect::from_min_max(
            pos2(frame_rect.min.x + 12.0, header_rect.max.y + 4.0),
            pos2(frame_rect.max.x - 12.0, header_rect.max.y + preset_h),
        );
        let footer_rect = Rect::from_min_max(
            pos2(frame_rect.min.x, frame_rect.max.y - footer_h),
            frame_rect.max,
        );
        let body_rect = Rect::from_min_max(
            pos2(frame_rect.min.x + 12.0, preset_rect.max.y + 6.0),
            pos2(frame_rect.max.x - 12.0, footer_rect.min.y - 6.0),
        );

        // Header bar.
        ui.painter()
            .rect_filled(header_rect, CornerRadius::same(4), PANEL_CARD);
        ui.painter().line_segment(
            [
                pos2(header_rect.min.x, header_rect.max.y),
                pos2(header_rect.max.x, header_rect.max.y),
            ],
            Stroke::new(1.0, PANEL_BORDER),
        );

        let mut go_back = false;
        let mut hui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(header_rect.shrink2(vec2(14.0, 4.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        hui.label(
            egui::RichText::new("CONTROLS  —  KEY BINDINGS")
                .font(FontId::proportional(17.0))
                .strong()
                .color(GTA_GOLD),
        );
        hui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if gta_button(ui, "Back [Esc]").clicked() {
                go_back = true;
            }
            if gta_button(ui, "Reset Defaults").clicked() {
                bindings.clear();
                self.capture = None;
                self.binding_error.clear();
                self.bindings_changed = true;
                self.sounds.push(MenuSfx::Confirm);
            }
        });

        // Presets row.
        let mut pui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(preset_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        pui.label(
            egui::RichText::new("Presets:")
                .font(FontId::proportional(13.0))
                .strong()
                .color(TEXT_MUTED),
        );
        pui.add_space(6.0);
        for preset in ControlPreset::ALL {
            if gta_button(&mut pui, preset.name()).clicked() {
                *bindings = preset.bindings();
                self.capture = None;
                self.binding_error.clear();
                self.bindings_changed = true;
                self.sounds.push(MenuSfx::Confirm);
            }
        }

        // Scrollable categorized action bindings.
        ui.painter().rect(
            body_rect,
            CornerRadius::same(4),
            PANEL_CARD,
            Stroke::new(1.0, PANEL_BORDER),
            StrokeKind::Inside,
        );
        let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(body_rect.shrink(10.0)));
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut bui, |ui| {
                for group in ActionGroup::ALL {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(group.title().to_uppercase())
                            .font(FontId::proportional(12.5))
                            .strong()
                            .color(GTA_GOLD),
                    );
                    ui.separator();
                    egui::Grid::new(format!("pause_keys_{}", group.title()))
                        .num_columns(2)
                        .min_col_width(240.0)
                        .spacing(vec2(16.0, 6.0))
                        .show(ui, |ui| {
                            for action in Action::ALL.into_iter().filter(|a| a.group() == group) {
                                ui.label(
                                    egui::RichText::new(action.layout().0)
                                        .font(FontId::proportional(13.5))
                                        .color(TEXT_MAIN),
                                );
                                let capturing = self.capture == Some(action);
                                let text = if capturing {
                                    "PRESS A KEY…".to_string()
                                } else {
                                    action.label_for(bindings)
                                };
                                let fill = if capturing {
                                    GTA_GOLD
                                } else {
                                    Color32::from_rgb(36, 40, 50)
                                };
                                let fg = if capturing { Color32::BLACK } else { TEXT_MAIN };
                                let stroke = if capturing {
                                    Stroke::new(1.5, Color32::WHITE)
                                } else {
                                    Stroke::new(1.0, PANEL_BORDER)
                                };
                                let btn = egui::Button::new(
                                    egui::RichText::new(text)
                                        .font(FontId::monospace(13.0))
                                        .strong()
                                        .color(fg),
                                )
                                .min_size(vec2(180.0, 26.0))
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(4));
                                if ui.add(btn).clicked() {
                                    self.capture = Some(action);
                                    self.binding_error.clear();
                                    self.sounds.push(MenuSfx::Confirm);
                                }
                                ui.end_row();
                            }
                        });
                    ui.add_space(8.0);
                }
            });

        // Footer: error message or usage hint.
        let mut fui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(footer_rect.shrink2(vec2(14.0, 4.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        if !self.binding_error.is_empty() {
            fui.label(
                egui::RichText::new(&self.binding_error)
                    .font(FontId::proportional(13.0))
                    .strong()
                    .color(Color32::from_rgb(245, 96, 82)),
            );
        } else {
            fui.label(
                egui::RichText::new(
                    "Click an action to rebind   •   Backspace: Reset action to default   •   Esc: Cancel / Back",
                )
                .font(FontId::proportional(12.0))
                .color(TEXT_MUTED),
            );
        }

        go_back
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_menu_capture_binds_resets_and_rejects_duplicates() {
        let mut pause = PauseMenu::new();
        let mut bindings = Bindings::new();
        pause.open_root();
        pause.page = PausePage::Controls;
        pause.capture = Some(Action::Fire);

        // Bind Fire to G.
        assert!(pause.handle_physical_key(KeyCode::KeyG, &mut bindings));
        assert_eq!(bindings.get(&Action::Fire), Some(&KeyCode::KeyG));
        assert!(pause.take_bindings_changed());
        assert!(!pause.is_capturing_key());

        // Reject binding Special to G (duplicate).
        pause.capture = Some(Action::Special);
        assert!(pause.handle_physical_key(KeyCode::KeyG, &mut bindings));
        assert!(pause.is_capturing_key());
        assert!(!pause.binding_error.is_empty());

        // Escape cancels capture.
        assert!(pause.handle_physical_key(KeyCode::Escape, &mut bindings));
        assert!(!pause.is_capturing_key());

        // Backspace resets Fire back to default.
        pause.capture = Some(Action::Fire);
        assert!(pause.handle_physical_key(KeyCode::Backspace, &mut bindings));
        assert!(!bindings.contains_key(&Action::Fire));
    }

    #[test]
    fn direct_map_toggle_closes_on_map_key() {
        let mut pause = PauseMenu::new();
        let mut bindings = Bindings::new();
        pause.open = true;
        pause.page = PausePage::Map;
        pause.opened_directly_to_map = true;

        assert!(pause.handle_physical_key(KeyCode::KeyM, &mut bindings));
        assert!(!pause.open);
    }
}
