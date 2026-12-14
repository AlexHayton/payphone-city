//! Super Mario All-Stars style responsive launcher menu (Desktop + Web + Mobile)
//! with a 1997 CRT arcade / nocturnal street-grid aesthetic.

pub mod preview;

use std::collections::HashMap;

use egui::{
    Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use ppc_assets::Dataset;
use ppc_assets::packs::{DetectedPack, PackKind};
use ppc_audio::MenuSfx;

use preview::PackPreview;

const BUILD_COMMIT: Option<&str> = option_env!("PPC_COMMIT_HASH");

pub const IMPORT_DISCLAIMER: &str = "Select a local folder or archive containing a Payphone City mod pack, or user-supplied data files from the 1997 PC release of Grand Theft Auto and its 1969/1961 mission packs. No third-party game files are included; Payphone City is an independent project not affiliated with Take-Two Interactive or Rockstar Games.";

/// Exact layout mode chosen from the current viewport dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    WideDesktop,
    CompactTablet,
    MobilePortrait,
    MobileLandscape,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutMetrics {
    pub mode: LayoutMode,
    pub header_h: f32,
    pub footer_h: f32,
    pub card_size: Vec2,
    pub card_stride: f32,
    pub chevron_size: f32,
    pub compact_side_peeks: bool,
}

impl LayoutMetrics {
    pub fn compute(avail: Vec2) -> Self {
        let w = avail.x.max(280.0);
        let h = avail.y.max(240.0);
        if h < 520.0 {
            let header_h = 44.0;
            let footer_h = 42.0;
            let card_h = (h - header_h - footer_h - 18.0).clamp(156.0, 260.0);
            let card_w = (w * 0.72).clamp(320.0, 560.0);
            Self {
                mode: LayoutMode::MobileLandscape,
                header_h,
                footer_h,
                card_size: vec2(card_w, card_h),
                card_stride: card_w * 0.90,
                chevron_size: 40.0,
                compact_side_peeks: w >= 540.0,
            }
        } else if w < 600.0 {
            let header_h = 62.0;
            let footer_h = 104.0;
            let card_w = (w * 0.78).clamp(236.0, 360.0);
            let max_h = (h - header_h - footer_h - 24.0).max(240.0);
            let card_h = (card_w * 1.24).min(max_h);
            Self {
                mode: LayoutMode::MobilePortrait,
                header_h,
                footer_h,
                card_size: vec2(card_w, card_h),
                card_stride: card_w * 0.92,
                chevron_size: 42.0,
                compact_side_peeks: true,
            }
        } else if w < 900.0 {
            let header_h = 70.0;
            let footer_h = 92.0;
            let max_h = (h - header_h - footer_h - 28.0).max(260.0);
            let card_w = (w * 0.44).clamp(256.0, 320.0);
            let card_h = (card_w * 1.24).min(max_h);
            Self {
                mode: LayoutMode::CompactTablet,
                header_h,
                footer_h,
                card_size: vec2(card_w, card_h),
                card_stride: card_w * 0.95,
                chevron_size: 44.0,
                compact_side_peeks: true,
            }
        } else {
            let header_h = 78.0;
            let footer_h = 96.0;
            let max_h = (h - header_h - footer_h - 32.0).max(300.0);
            let card_w = (w * 0.27).clamp(290.0, 356.0);
            let card_h = (card_w * 1.22).min(max_h);
            Self {
                mode: LayoutMode::WideDesktop,
                header_h,
                footer_h,
                card_size: vec2(card_w, card_h),
                card_stride: card_w * 0.96,
                chevron_size: 48.0,
                compact_side_peeks: true,
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum LauncherCardKind {
    BuiltInWindy {
        available_locally: bool,
    },
    External {
        pack: Box<DetectedPack>,
        source_key: String,
        source_label: String,
        removable: bool,
    },
    ImportExternal,
}

pub struct LauncherCard {
    pub id: String,
    pub kind: LauncherCardKind,
    pub preview: Option<PackPreview>,
}

#[derive(Debug, Clone)]
pub struct LinkedPathEntry {
    pub source_key: String,
    pub path_display: String,
    pub removable: bool,
}

#[derive(Debug, Clone)]
pub enum LauncherAction {
    None,
    LaunchBuiltInWindy,
    LaunchExternal {
        source_key: String,
        dataset: Dataset,
    },
    OpenImport,
    ImportChooseFolder,
    ImportChooseArchive,
    RemovePack(String),
    OpenUrl(String),
    Quit,
}

struct CardPalette {
    accent: Color32,
    secondary: Color32,
    chassis: Color32,
    badge_text: &'static str,
    serial: String,
}

struct UploadedTextures {
    city_thumb: Option<TextureHandle>,
    logo_banner: Option<TextureHandle>,
}

pub struct Launcher {
    pub cards: Vec<LauncherCard>,
    pub linked_paths: Vec<LinkedPathEntry>,
    pub selected: usize,
    pub visual_pos: f32,
    pub drag_offset_px: f32,
    pub import_modal_open: bool,
    /// The About screen, when open: its lines, wrapped to `.0` columns.
    about: Option<AboutView>,
    pub loading_message: Option<String>,
    pub loading_progress: Option<f32>,
    pub is_web: bool,
    last_spotlight: [f32; 3],
    backdrop_tex: Option<TextureHandle>,
    backdrop_attempted: bool,
    textures: HashMap<String, UploadedTextures>,
    sounds: Vec<MenuSfx>,
    last_time: Option<f64>,
}

impl Launcher {
    pub fn new(is_web: bool) -> Self {
        let mut launcher = Self {
            cards: Vec::new(),
            linked_paths: Vec::new(),
            selected: 0,
            visual_pos: 0.0,
            drag_offset_px: 0.0,
            import_modal_open: false,
            about: None,
            loading_message: None,
            loading_progress: None,
            is_web,
            last_spotlight: [242.0, 193.0, 78.0],
            backdrop_tex: None,
            backdrop_attempted: false,
            textures: HashMap::new(),
            sounds: Vec::new(),
            last_time: None,
        };
        launcher.rebuild_cards(false, Vec::new(), Vec::new(), None);
        launcher
    }

    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn set_loading(&mut self, msg: Option<String>, progress: Option<f32>) {
        self.loading_message = msg;
        self.loading_progress = progress;
    }

    pub fn drain_sounds(&mut self) -> Vec<MenuSfx> {
        std::mem::take(&mut self.sounds)
    }

    pub fn rebuild_cards(
        &mut self,
        windy_available_locally: bool,
        mut externals: Vec<(LauncherCard, Option<PackPreview>)>,
        linked_paths: Vec<LinkedPathEntry>,
        select_id: Option<&str>,
    ) {
        self.textures.clear();
        self.linked_paths = linked_paths;

        let mut cards = Vec::new();
        cards.push(LauncherCard {
            id: PackKind::BuiltInWindy.slug().to_string(),
            kind: LauncherCardKind::BuiltInWindy {
                available_locally: windy_available_locally,
            },
            preview: Some(preview::embedded_windy_cover()),
        });

        // Sort external packs in All-Stars canonical order:
        // Classic 1997 -> London 1969 -> London 1961 -> Custom Mods.
        externals.sort_by_key(|(c, _)| match &c.kind {
            LauncherCardKind::External { pack, .. } => match pack.kind {
                PackKind::BuiltInWindy => 0,
                PackKind::Classic1997 => 1,
                PackKind::London1969 => 2,
                PackKind::London1961 => 3,
                PackKind::CustomMod => 4,
            },
            _ => 5,
        });

        for (mut card, prev) in externals {
            if prev.is_some() {
                card.preview = prev;
            }
            cards.push(card);
        }

        cards.push(LauncherCard {
            id: "import-external".to_string(),
            kind: LauncherCardKind::ImportExternal,
            preview: None,
        });

        self.cards = cards;
        if let Some(id) = select_id
            && let Some(pos) = self.cards.iter().position(|c| c.id == id)
        {
            self.selected = pos;
        } else if self.selected >= self.cards.len() {
            self.selected = 0;
        }
        self.visual_pos = self.selected as f32;
    }

    fn move_selection(&mut self, delta: isize) {
        if self.cards.is_empty() {
            return;
        }
        let len = self.cards.len() as isize;
        let next = (self.selected as isize + delta).clamp(0, len - 1) as usize;
        if next != self.selected {
            self.selected = next;
            self.sounds.push(if delta > 0 {
                MenuSfx::NavDown
            } else {
                MenuSfx::NavUp
            });
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        if !self.backdrop_attempted {
            self.backdrop_attempted = true;
            if let Some(img) = preview::embedded_launcher_backdrop() {
                self.backdrop_tex =
                    Some(ctx.load_texture("launcher_stage_backdrop", img, TextureOptions::LINEAR));
            }
        }
        for card in &mut self.cards {
            if self.textures.contains_key(&card.id) {
                continue;
            }
            let Some(prev) = card.preview.take() else {
                continue;
            };
            let city_thumb = prev.city_thumb.map(|img| {
                ctx.load_texture(
                    format!("launcher_thumb_{}", card.id),
                    img,
                    TextureOptions::NEAREST,
                )
            });
            let logo_banner = prev.logo_banner.map(|img| {
                ctx.load_texture(
                    format!("launcher_logo_{}", card.id),
                    img,
                    TextureOptions::NEAREST,
                )
            });
            self.textures.insert(
                card.id.clone(),
                UploadedTextures {
                    city_thumb,
                    logo_banner,
                },
            );
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, status_notice: &str) -> LauncherAction {
        let ctx = ui.ctx().clone();
        self.ensure_textures(&ctx);

        let now = ctx.input(|i| i.time);
        let dt = self
            .last_time
            .map_or(1.0 / 60.0, |prev| ((now - prev) as f32).clamp(0.001, 0.05));
        self.last_time = Some(now);

        let mut action = LauncherAction::None;
        let busy = self.loading_message.is_some();

        // Keyboard / gamepad input when import modal is closed.
        if !self.modal_open() && !busy {
            let (left, right, confirm, esc, scroll_x, scroll_y, num_key, about) = ctx.input(|i| {
                let left = i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::A);
                let right = i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::D);
                let confirm = i.key_pressed(Key::Enter) || i.key_pressed(Key::Space);
                let esc = i.key_pressed(Key::Escape);
                let scroll = i.smooth_scroll_delta;
                let num = [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                    Key::Num8,
                    Key::Num9,
                ]
                .iter()
                .position(|&k| i.key_pressed(k));
                // F1 opens About; in a browser it belongs to the browser.
                let about = !self.is_web && i.key_pressed(Key::F1);
                (left, right, confirm, esc, scroll.x, scroll.y, num, about)
            });

            if left {
                self.move_selection(-1);
            }
            if right {
                self.move_selection(1);
            }
            if let Some(n) = num_key
                && n < self.cards.len()
                && n != self.selected
            {
                self.selected = n;
                self.sounds.push(MenuSfx::NavDown);
            }
            if scroll_y.abs() > 14.0 {
                self.move_selection(if scroll_y < 0.0 { 1 } else { -1 });
            } else if scroll_x.abs() > 14.0 {
                self.move_selection(if scroll_x < 0.0 { 1 } else { -1 });
            }
            if about {
                self.open_about();
            } else if confirm {
                action = self.activate_selected();
            } else if esc && !self.is_web {
                self.sounds.push(MenuSfx::Cancel);
                action = LauncherAction::Quit;
            }
        }

        // Smooth carousel spring interpolation.
        let target_pos = self.selected as f32;
        let diff = target_pos - self.visual_pos;
        if diff.abs() > 0.001 {
            let alpha = 1.0 - (-13.0 * dt).exp();
            self.visual_pos += diff * alpha;
            ctx.request_repaint();
        } else {
            self.visual_pos = target_pos;
        }

        // Smooth spotlight color transition.
        let pal = self
            .cards
            .get(self.selected)
            .map_or_else(default_palette, |c| card_palette(c, self.selected));
        let target_rgb = [
            f32::from(pal.accent.r()),
            f32::from(pal.accent.g()),
            f32::from(pal.accent.b()),
        ];
        for i in 0..3 {
            self.last_spotlight[i] +=
                (target_rgb[i] - self.last_spotlight[i]) * (1.0 - (-8.0 * dt).exp());
        }
        let spotlight_color = Color32::from_rgb(
            self.last_spotlight[0].clamp(0.0, 255.0) as u8,
            self.last_spotlight[1].clamp(0.0, 255.0) as u8,
            self.last_spotlight[2].clamp(0.0, 255.0) as u8,
        );

        // Request continuous subtle animation for neon horizon beacons & glow pulse.
        ctx.request_repaint_after(std::time::Duration::from_millis(33));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::from_rgb(7, 9, 16)))
            .show(ui, |ui| {
                let area = ui.max_rect();
                let metrics = LayoutMetrics::compute(area.size());
                let painter = ui.painter_at(area);

                draw_1997_stage_backdrop(
                    &painter,
                    area,
                    now,
                    spotlight_color,
                    metrics,
                    self.backdrop_tex.as_ref(),
                );

                // Top Marquee Bar. On a phone held upright the web page's
                // corner buttons take the top row, so the title goes below.
                let page_row = if self.is_web && metrics.mode == LayoutMode::MobilePortrait {
                    44.0
                } else {
                    0.0
                };
                let header_rect = Rect::from_min_size(
                    area.min + vec2(0.0, page_row),
                    vec2(area.width(), metrics.header_h),
                );
                // About sits in the top-right corner. The web page has its
                // own row of buttons there and puts About in it.
                let about_size = vec2(68.0, 26.0);
                let count_right = if self.is_web {
                    None
                } else {
                    Some(header_rect.max.x - 24.0 - about_size.x)
                };
                draw_marquee_header(&painter, header_rect, metrics, &self.cards, count_right);
                if !self.is_web {
                    let cy = if metrics.mode == LayoutMode::MobileLandscape {
                        header_rect.center().y
                    } else {
                        header_rect.min.y + 12.0 + about_size.y * 0.5
                    };
                    let about_rect = Rect::from_center_size(
                        pos2(header_rect.max.x - 12.0 - about_size.x * 0.5, cy),
                        about_size,
                    );
                    if draw_text_btn(ui, about_rect, "About", !busy) && !self.modal_open() {
                        self.open_about();
                    }
                }

                // Carousel Stage
                let stage_rect = Rect::from_min_max(
                    pos2(area.min.x, header_rect.max.y),
                    pos2(area.max.x, area.max.y - metrics.footer_h),
                );
                let carousel_action =
                    self.draw_carousel(ui, stage_rect, metrics, now, busy, &spotlight_color);
                if !matches!(carousel_action, LauncherAction::None) {
                    action = carousel_action;
                }

                // Bottom Action Bar & Slot LEDs
                let footer_rect = Rect::from_min_max(
                    pos2(area.min.x, stage_rect.max.y),
                    pos2(area.max.x, area.max.y),
                );
                let footer_action = self.draw_footer(
                    ui,
                    footer_rect,
                    metrics,
                    status_notice,
                    busy,
                    spotlight_color,
                );
                if !matches!(footer_action, LauncherAction::None) {
                    action = footer_action;
                }

                // Subtle CRT scanlines on top of backdrop/carousel chrome.
                draw_crt_scanlines(&painter, area);
            });

        if self.about.is_some() {
            let about_action = self.draw_about(&ctx);
            if !matches!(about_action, LauncherAction::None) {
                action = about_action;
            }
        }
        if self.import_modal_open {
            let modal_action = self.draw_desktop_import_modal(&ctx);
            if !matches!(modal_action, LauncherAction::None) {
                action = modal_action;
            }
        }

        action
    }

    /// The import window or the About screen is up: the launcher behind
    /// takes no input.
    fn modal_open(&self) -> bool {
        self.import_modal_open || self.about.is_some()
    }

    /// The web page's About button.
    #[cfg(target_arch = "wasm32")]
    pub fn open_about_from_page(&mut self) {
        if !self.modal_open() {
            self.open_about();
        }
    }

    fn open_about(&mut self) {
        self.sounds.push(MenuSfx::Confirm);
        // On the web the text arrives a moment later, the first time.
        crate::notices::load();
        self.about = Some(AboutView::default());
    }

    /// Our licence and the notices for everything else in the build
    /// ([`crate::notices`]), in a scrolling window.
    fn draw_about(&mut self, ctx: &egui::Context) -> LauncherAction {
        let mut action = LauncherAction::None;
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        egui::Area::new(egui::Id::unique("about-backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                let screen = ui.ctx().content_rect();
                let resp = ui.allocate_rect(screen, Sense::click());
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(192));
                if resp.clicked() {
                    close = true;
                }
            });

        let screen = ctx.content_rect();
        let margin = 16.0;
        let size = vec2(
            (screen.width() - 24.0).min(760.0) - 2.0 * margin,
            (screen.height() - 24.0).min(720.0) - 2.0 * margin,
        );
        let font = FontId::monospace(12.0);
        let (glyph, row) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
        egui::Window::new("About Payphone City")
            .id(egui::Id::unique("about-window"))
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(size)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(20, 23, 30))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(64, 70, 84)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(margin as i8)),
            )
            .show(ctx, |ui| {
                // The section buttons sit beside the title, or under it
                // where they would not fit.
                let narrow = ui.available_width() < 480.0;
                let mut section = None;
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("ABOUT")
                            .size(15.0)
                            .color(Color32::from_rgb(242, 193, 78)),
                    );
                    if !narrow {
                        ui.add_space(8.0);
                        section = section_buttons(ui);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
                if narrow {
                    section = ui.horizontal_wrapped(section_buttons).inner;
                }
                ui.add_space(8.0);
                // Leave room for the scroll bar.
                let cols = ((ui.available_width() - 14.0) / glyph.max(1.0)) as usize;
                let Some(view) = self.about.as_mut() else {
                    return;
                };
                if view.wrapped != cols {
                    use crate::notices::Notices;
                    let waiting = match crate::notices::lines(cols) {
                        Notices::Ready(ready) => {
                            view.wrapped = cols;
                            view.lines = ready;
                            None
                        }
                        Notices::Loading => Some("Loading…".to_string()),
                        #[cfg(target_arch = "wasm32")]
                        Notices::Failed(e) => Some(format!("The notices could not be loaded: {e}")),
                    };
                    if let Some(message) = waiting {
                        ui.label(
                            egui::RichText::new(message)
                                .size(13.0)
                                .color(Color32::from_rgb(212, 216, 226)),
                        );
                        return;
                    }
                }
                use crate::notices::{Style, Target};
                let lines = &view.lines;
                // Each section starts at a title line; a link clicked last
                // frame goes to its anchor.
                let jump = section
                    .and_then(|n| {
                        lines
                            .iter()
                            .enumerate()
                            .filter(|(_, l)| l.style == Style::Title)
                            .nth(n)
                            .map(|(at, _)| at)
                    })
                    .or(view.jump.take());
                let mut scroll = egui::ScrollArea::vertical().auto_shrink(false);
                if let Some(at) = jump {
                    let step = row + ui.spacing().item_spacing.y;
                    scroll = scroll.vertical_scroll_offset(at as f32 * step);
                }
                let mut follow = None;
                let mut open_url: Option<String> = None;
                let mut clicked_link = false;
                let link_color = Color32::from_rgb(76, 206, 238);
                scroll.show_rows(ui, row, lines.len(), |ui, range| {
                    let add_span = |ui: &mut Ui,
                                    span: &crate::notices::Span,
                                    base_color: Color32,
                                    follow: &mut Option<usize>,
                                    open_url: &mut Option<String>,
                                    clicked_link: &mut bool| {
                        let color = if span.link.is_some() {
                            link_color
                        } else {
                            base_color
                        };
                        let mut text = egui::RichText::new(&span.text)
                            .font(font.clone())
                            .color(color);
                        if span.link.is_some() {
                            text = text.underline();
                        }
                        let label = egui::Label::new(text).extend().selectable(false);
                        match &span.link {
                            Some(target) => {
                                let mut resp = ui
                                    .add(label.sense(Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if let Target::Url(url) = target {
                                    resp = resp.on_hover_text(url);
                                }
                                if resp.clicked() {
                                    *clicked_link = true;
                                    match target {
                                        Target::Anchor(to) => {
                                            *follow = crate::notices::find(lines, to);
                                        }
                                        Target::Url(url) => {
                                            *open_url = Some(url.clone());
                                        }
                                    }
                                }
                            }
                            None => {
                                ui.add(label);
                            }
                        }
                    };

                    for line in &lines[range] {
                        let base_color = match line.style {
                            Style::Title => Color32::from_rgb(242, 193, 78),
                            Style::Heading => Color32::from_rgb(76, 206, 238),
                            Style::Text => Color32::from_rgb(212, 216, 226),
                            Style::Code => Color32::from_rgb(160, 166, 182),
                        };
                        match line.spans.as_slice() {
                            [] => {
                                ui.add(
                                    egui::Label::new(egui::RichText::new("").font(font.clone()))
                                        .extend()
                                        .selectable(false),
                                );
                            }
                            [only] => {
                                add_span(
                                    ui,
                                    only,
                                    base_color,
                                    &mut follow,
                                    &mut open_url,
                                    &mut clicked_link,
                                );
                            }
                            spans => {
                                ui.allocate_ui_with_layout(
                                    vec2(ui.available_width(), row),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        for span in spans {
                                            add_span(
                                                ui,
                                                span,
                                                base_color,
                                                &mut follow,
                                                &mut open_url,
                                                &mut clicked_link,
                                            );
                                        }
                                    },
                                );
                            }
                        }
                    }
                });
                if clicked_link {
                    self.sounds.push(MenuSfx::Confirm);
                }
                if follow.is_some() {
                    view.jump = follow;
                    ui.ctx().request_repaint();
                }
                if let Some(url) = open_url {
                    action = LauncherAction::OpenUrl(url);
                }
            });
        if close {
            self.sounds.push(MenuSfx::Cancel);
            self.about = None;
        }
        action
    }

    fn activate_selected(&mut self) -> LauncherAction {
        let Some(card) = self.cards.get(self.selected) else {
            return LauncherAction::None;
        };
        self.sounds.push(MenuSfx::Confirm);
        match &card.kind {
            LauncherCardKind::BuiltInWindy { .. } => LauncherAction::LaunchBuiltInWindy,
            LauncherCardKind::External {
                pack, source_key, ..
            } => LauncherAction::LaunchExternal {
                source_key: source_key.clone(),
                dataset: pack.dataset,
            },
            LauncherCardKind::ImportExternal => LauncherAction::OpenImport,
        }
    }

    fn draw_carousel(
        &mut self,
        ui: &mut Ui,
        stage: Rect,
        metrics: LayoutMetrics,
        now: f64,
        busy: bool,
        spotlight_color: &Color32,
    ) -> LauncherAction {
        let mut action = LauncherAction::None;

        // Touch / mouse horizontal swipe on the stage background.
        let stage_id = ui.scope_id().with("carousel-swipe");
        let swipe_resp = ui.interact(stage, stage_id, Sense::drag());
        if !self.modal_open() && !busy {
            if swipe_resp.dragged() {
                self.drag_offset_px += swipe_resp.drag_delta().x;
            }
            if swipe_resp.drag_stopped() {
                let threshold = metrics.card_stride * 0.18;
                if self.drag_offset_px < -threshold {
                    self.move_selection(1);
                } else if self.drag_offset_px > threshold {
                    self.move_selection(-1);
                }
                self.drag_offset_px = 0.0;
            }
        } else {
            self.drag_offset_px = 0.0;
        }

        // Draw cards back-to-front so the center hero card renders cleanly on top.
        let mut draw_order: Vec<usize> = (0..self.cards.len()).collect();
        draw_order.sort_by(|&a, &b| {
            let da = (a as f32 - self.visual_pos).abs();
            let db = (b as f32 - self.visual_pos).abs();
            db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
        });

        let drag_norm = self.drag_offset_px / metrics.card_stride.max(1.0);
        let center_x = stage.center().x;
        let center_y = stage.center().y
            - if metrics.mode == LayoutMode::MobileLandscape {
                0.0
            } else {
                4.0
            };

        for idx in draw_order {
            let rel = (idx as f32 - self.visual_pos) + drag_norm;
            let abs_rel = rel.abs();
            if abs_rel > 2.4 {
                continue;
            }
            if !metrics.compact_side_peeks && abs_rel > 0.65 {
                continue;
            }

            let scale = (1.0 - abs_rel * 0.19).clamp(0.68, 1.0);
            let card_size = metrics.card_size * scale;
            let x_shift = rel * metrics.card_stride;
            let y_shift = abs_rel * 16.0;
            let card_center = pos2(center_x + x_shift, center_y + y_shift);
            let card_rect = Rect::from_center_size(card_center, card_size);

            if !stage.expand(120.0).intersects(card_rect) {
                continue;
            }

            let is_focused = idx == self.selected && abs_rel < 0.45;
            let dim_alpha = if is_focused {
                1.0
            } else {
                (1.0 - abs_rel * 0.36).clamp(0.42, 0.85)
            };

            let card_id = ui.scope_id().with(("card", &self.cards[idx].id));
            let resp = ui
                .interact(card_rect, card_id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hovered = resp.hovered() && !self.modal_open();
            let hover_lift = if hovered && is_focused { -4.0 } else { 0.0 };
            let draw_rect = card_rect.translate(vec2(0.0, hover_lift));

            let card = &self.cards[idx];
            let pal = card_palette(card, idx);
            let tex = self.textures.get(&card.id);

            draw_cartridge_card(
                ui,
                draw_rect,
                card,
                &pal,
                tex,
                metrics.mode,
                is_focused,
                hovered,
                dim_alpha,
                now,
                if is_focused && busy {
                    self.loading_progress
                } else {
                    None
                },
                if is_focused && busy {
                    self.loading_message.as_deref()
                } else {
                    None
                },
            );

            if resp.clicked() && !self.modal_open() && !busy {
                if idx == self.selected {
                    action = self.activate_selected();
                } else {
                    let delta = idx as isize - self.selected as isize;
                    self.move_selection(delta);
                }
            }
        }

        // Flanking ◀ / ▶ navigation chevrons
        if !self.cards.is_empty() {
            let chev = metrics.chevron_size;
            let pad_x = (stage.width() * 0.025).clamp(8.0, 26.0);
            let left_rect = Rect::from_center_size(
                pos2(stage.min.x + pad_x + chev * 0.5, center_y),
                vec2(chev, chev * 1.15),
            );
            let right_rect = Rect::from_center_size(
                pos2(stage.max.x - pad_x - chev * 0.5, center_y),
                vec2(chev, chev * 1.15),
            );
            if self.selected > 0 && draw_chevron_btn(ui, left_rect, "<", *spotlight_color, !busy) {
                self.move_selection(-1);
            }
            if self.selected + 1 < self.cards.len()
                && draw_chevron_btn(ui, right_rect, ">", *spotlight_color, !busy)
            {
                self.move_selection(1);
            }
        }

        action
    }

    fn draw_footer(
        &mut self,
        ui: &mut Ui,
        footer: Rect,
        metrics: LayoutMetrics,
        status_notice: &str,
        busy: bool,
        accent: Color32,
    ) -> LauncherAction {
        let mut action = LauncherAction::None;
        let painter = ui.painter_at(footer);

        // Slot indicator strip (01, 02, ..., +)
        let pill_y = footer.min.y
            + if metrics.mode == LayoutMode::MobileLandscape {
                10.0
            } else {
                14.0
            };
        let count = self.cards.len();
        if count > 0 {
            let pill_w = 22.0;
            let pill_h = 8.0;
            let gap = 7.0;
            let total_w = count as f32 * pill_w + (count.saturating_sub(1)) as f32 * gap;
            let start_x = footer.center().x - total_w * 0.5;
            for i in 0..count {
                let is_sel = i == self.selected;
                let p_rect = Rect::from_min_size(
                    pos2(start_x + i as f32 * (pill_w + gap), pill_y - pill_h * 0.5),
                    vec2(pill_w, pill_h),
                );
                let pal = card_palette(&self.cards[i], i);
                let fill = if is_sel {
                    pal.accent
                } else {
                    Color32::from_rgb(38, 44, 58)
                };
                painter.rect_filled(p_rect, CornerRadius::same(4), fill);
                if is_sel {
                    painter.rect_stroke(
                        p_rect.expand(1.5),
                        CornerRadius::same(5),
                        Stroke::new(1.0, pal.accent.gamma_multiply(0.5)),
                        StrokeKind::Outside,
                    );
                }
                let hit = p_rect.expand2(vec2(3.0, 6.0));
                let resp = ui
                    .interact(hit, ui.scope_id().with(("slot-dot", i)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() && !self.modal_open() && !busy && i != self.selected {
                    let delta = i as isize - self.selected as isize;
                    self.move_selection(delta);
                }
            }
        }

        // Primary CTA button (hidden in MobileLandscape because the wide horizontal card embeds it)
        if metrics.mode != LayoutMode::MobileLandscape {
            let cta_label = match self.cards.get(self.selected) {
                Some(LauncherCard {
                    kind: LauncherCardKind::BuiltInWindy { .. },
                    ..
                }) => "PLAY WINDY CITY '93".to_string(),
                Some(LauncherCard {
                    kind: LauncherCardKind::External { pack, .. },
                    ..
                }) => format!("PLAY {}", pack.title.to_uppercase()),
                _ => "+  LOAD EXTERNAL DATA PACK".to_string(),
            };
            let btn_w = (footer.width() - 40.0).clamp(220.0, 340.0);
            let btn_h = if metrics.mode == LayoutMode::MobilePortrait {
                44.0
            } else {
                40.0
            };
            let btn_rect = Rect::from_center_size(
                pos2(footer.center().x, footer.min.y + 46.0),
                vec2(btn_w, btn_h),
            );
            let btn_resp = ui
                .interact(btn_rect, ui.scope_id().with("primary-cta"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hovered = btn_resp.hovered() && !busy;
            let fill = if busy {
                Color32::from_rgb(60, 65, 78)
            } else if hovered {
                Color32::from_rgb(
                    accent.r().saturating_add(18),
                    accent.g().saturating_add(18),
                    accent.b().saturating_add(18),
                )
            } else {
                accent
            };
            painter.rect_filled(
                btn_rect.translate(vec2(0.0, 3.0)),
                CornerRadius::same(7),
                Color32::from_black_alpha(150),
            );
            painter.rect(
                btn_rect,
                CornerRadius::same(7),
                fill,
                Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 110)),
                StrokeKind::Inside,
            );
            painter.text(
                btn_rect.center(),
                Align2::CENTER_CENTER,
                &cta_label,
                FontId::proportional(14.5),
                Color32::from_rgb(14, 16, 22),
            );
            if btn_resp.clicked() && !self.modal_open() && !busy {
                action = self.activate_selected();
            }
        }

        // Bottom hints / status / remove pointer button
        let show_commit = self.is_web && BUILD_COMMIT.is_some_and(|s| !s.is_empty());
        let info_y = footer.max.y - if show_commit { 24.0 } else { 16.0 };
        let selected_removable = match self.cards.get(self.selected) {
            Some(LauncherCard {
                kind:
                    LauncherCardKind::External {
                        source_key,
                        removable: true,
                        ..
                    },
                ..
            }) => Some(source_key.clone()),
            _ => None,
        };

        if !status_notice.is_empty() {
            painter.text(
                pos2(footer.center().x, info_y),
                Align2::CENTER_CENTER,
                status_notice,
                FontId::proportional(12.5),
                Color32::from_rgb(255, 196, 120),
            );
        } else if let Some(msg) = &self.loading_message {
            painter.text(
                pos2(footer.center().x, info_y),
                Align2::CENTER_CENTER,
                msg,
                FontId::proportional(12.5),
                Color32::from_rgb(230, 232, 240),
            );
        } else {
            let hint = match metrics.mode {
                LayoutMode::MobilePortrait | LayoutMode::MobileLandscape => {
                    "Swipe or tap arrows to browse"
                }
                _ if self.is_web => "A/D Browse   |   Enter Launch   |   1-9 Quick Select",
                _ => "A/D Browse   |   Enter Launch   |   Esc Quit",
            };
            painter.text(
                pos2(footer.center().x, info_y),
                Align2::CENTER_CENTER,
                hint,
                FontId::proportional(12.0),
                Color32::from_rgb(140, 148, 168),
            );
        }

        if show_commit && let Some(commit) = BUILD_COMMIT {
            painter.text(
                pos2(footer.center().x, footer.max.y - 7.0),
                Align2::CENTER_CENTER,
                format!("BUILD {commit}"),
                FontId::proportional(9.5),
                Color32::from_rgb(112, 121, 142),
            );
        }

        if let Some(key) = selected_removable
            && metrics.mode != LayoutMode::MobileLandscape
        {
            let unlink_rect = Rect::from_min_size(
                pos2(footer.max.x - 108.0, footer.max.y - 28.0),
                vec2(96.0, 22.0),
            );
            let r = ui
                .interact(
                    unlink_rect,
                    ui.scope_id().with("unlink-pack"),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let col = if r.hovered() {
                Color32::from_rgb(245, 140, 130)
            } else {
                Color32::from_rgb(142, 148, 165)
            };
            painter.text(
                unlink_rect.center(),
                Align2::CENTER_CENTER,
                "Unlink pack",
                FontId::proportional(11.5),
                col,
            );
            if r.clicked() && !busy {
                action = LauncherAction::RemovePack(key);
            }
        }

        action
    }

    fn draw_desktop_import_modal(&mut self, ctx: &egui::Context) -> LauncherAction {
        let mut action = LauncherAction::None;
        let mut close_requested = ctx.input(|i| i.key_pressed(Key::Escape));

        // Strict nominative/indicative compliance: plain text only — zero logos,
        // zero custom fonts, zero brand icons.
        egui::Area::new(egui::Id::unique("import-modal-backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                let screen = ui.ctx().content_rect();
                let resp = ui.allocate_rect(screen, Sense::click());
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(192));
                if resp.clicked() {
                    close_requested = true;
                }
            });

        let mut open = self.import_modal_open;
        egui::Window::new("Import External Data Pack")
            .order(egui::Order::Foreground)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(vec2(
                ctx.content_rect().width().min(540.0) - 24.0,
                0.0,
            ))
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(20, 23, 30))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(64, 70, 84)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(IMPORT_DISCLAIMER)
                        .size(13.5)
                        .color(Color32::from_rgb(212, 216, 226)),
                );
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_sized([165.0, 34.0], egui::Button::new("Choose Folder…"))
                        .clicked()
                    {
                        action = LauncherAction::ImportChooseFolder;
                    }
                    if ui
                        .add_sized([200.0, 34.0], egui::Button::new("Choose .zip / .rar Archive…"))
                        .clicked()
                    {
                        action = LauncherAction::ImportChooseArchive;
                    }
                });
                // A phone has no window to drop files on.
                if !cfg!(target_os = "android") {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            "You can also drag and drop a folder, .zip, or .rar archive onto this window.",
                        )
                        .size(12.5)
                        .color(Color32::from_rgb(152, 158, 174)),
                    );
                }

                if !self.linked_paths.is_empty() {
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("Linked Local Paths (config.ron)")
                            .size(13.0)
                            .strong()
                            .color(Color32::from_rgb(225, 228, 236)),
                    );
                    ui.add_space(4.0);
                    for entry in &self.linked_paths {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&entry.path_display)
                                    .size(12.0)
                                    .monospace()
                                    .color(Color32::from_rgb(180, 186, 200)),
                            );
                            if entry.removable && ui.small_button("Remove").clicked() {
                                action = LauncherAction::RemovePack(entry.source_key.clone());
                            }
                        });
                    }
                }

                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close (Esc)").clicked() {
                        close_requested = true;
                    }
                });
            });

        if !open || close_requested {
            self.import_modal_open = false;
        }
        action
    }
}

/// The About screen while open: its text wrapped `wrapped` columns wide
/// (0 until the text is here), and the line a clicked link goes to.
#[derive(Default)]
struct AboutView {
    wrapped: usize,
    lines: Vec<crate::notices::Line>,
    jump: Option<usize>,
}

/// The About screen's buttons for its sections; the one clicked.
fn section_buttons(ui: &mut Ui) -> Option<usize> {
    let mut jump = None;
    for (i, name) in crate::notices::SECTIONS.iter().enumerate() {
        if ui.button(*name).clicked() {
            jump = Some(i);
        }
    }
    jump
}

fn default_palette() -> CardPalette {
    CardPalette {
        accent: Color32::from_rgb(242, 193, 78),
        secondary: Color32::from_rgb(60, 200, 232),
        chassis: Color32::from_rgb(22, 26, 36),
        badge_text: "READY",
        serial: "01".to_string(),
    }
}

fn card_palette(card: &LauncherCard, index: usize) -> CardPalette {
    let serial = if matches!(card.kind, LauncherCardKind::ImportExternal) {
        "EXT".to_string()
    } else {
        format!("{:02}", index + 1)
    };
    match &card.kind {
        LauncherCardKind::BuiltInWindy { available_locally } => CardPalette {
            accent: Color32::from_rgb(242, 193, 78),
            secondary: Color32::from_rgb(60, 200, 232),
            chassis: Color32::from_rgb(22, 26, 38),
            badge_text: if *available_locally {
                "READY TO PLAY"
            } else {
                "BUILT-IN"
            },
            serial,
        },
        LauncherCardKind::External { pack, .. } => match pack.kind {
            PackKind::Classic1997 => CardPalette {
                accent: Color32::from_rgb(255, 158, 44),
                secondary: Color32::from_rgb(255, 92, 66),
                chassis: Color32::from_rgb(28, 22, 24),
                badge_text: "LOCAL PACK",
                serial,
            },
            PackKind::London1969 => CardPalette {
                accent: Color32::from_rgb(232, 72, 85),
                secondary: Color32::from_rgb(59, 125, 216),
                chassis: Color32::from_rgb(24, 22, 34),
                badge_text: "LOCAL PACK",
                serial,
            },
            PackKind::London1961 => CardPalette {
                accent: Color32::from_rgb(201, 166, 107),
                secondary: Color32::from_rgb(72, 184, 192),
                chassis: Color32::from_rgb(22, 27, 30),
                badge_text: "LOCAL PACK",
                serial,
            },
            _ => CardPalette {
                accent: Color32::from_rgb(76, 224, 138),
                secondary: Color32::from_rgb(72, 196, 220),
                chassis: Color32::from_rgb(20, 28, 26),
                badge_text: "CUSTOM PACK",
                serial,
            },
        },
        LauncherCardKind::ImportExternal => CardPalette {
            accent: Color32::from_rgb(154, 166, 190),
            secondary: Color32::from_rgb(242, 193, 78),
            chassis: Color32::from_rgb(20, 23, 30),
            badge_text: "DATA BAY",
            serial,
        },
    }
}

fn draw_1997_stage_backdrop(
    painter: &egui::Painter,
    area: Rect,
    now: f64,
    spotlight: Color32,
    metrics: LayoutMetrics,
    backdrop: Option<&TextureHandle>,
) {
    if let Some(tex) = backdrop {
        let tex_size = tex.size_vec2();
        let area_aspect = (area.width() / area.height().max(1.0)).max(0.01);
        let tex_aspect = (tex_size.x / tex_size.y.max(1.0)).max(0.01);
        let uv = if area_aspect > tex_aspect {
            let v_span = (tex_aspect / area_aspect).clamp(0.0, 1.0);
            let v_pad = (1.0 - v_span) * 0.5;
            Rect::from_min_max(pos2(0.0, v_pad), pos2(1.0, 1.0 - v_pad))
        } else {
            let u_span = (area_aspect / tex_aspect).clamp(0.0, 1.0);
            let u_pad = (1.0 - u_span) * 0.5;
            Rect::from_min_max(pos2(u_pad, 0.0), pos2(1.0 - u_pad, 1.0))
        };
        painter.image(tex.id(), area, uv, Color32::WHITE);
        // Subtle nocturnal scrim so carousel cards and header/footer controls stay legible
        painter.rect_filled(area, 0.0, Color32::from_rgba_unmultiplied(7, 9, 16, 115));
        // Soft radial spotlight halo behind the center hero cartridge
        let spot_center = pos2(area.center().x, area.center().y - 10.0);
        let base_r = metrics.card_size.x.max(metrics.card_size.y) * 0.85;
        for (scale, alpha) in [(1.35, 10), (1.0, 18), (0.68, 28)] {
            painter.circle_filled(
                spot_center,
                base_r * scale,
                Color32::from_rgba_unmultiplied(spotlight.r(), spotlight.g(), spotlight.b(), alpha),
            );
        }
        return;
    }

    // Deep nocturnal sky gradient bands
    let bands = 14usize;
    let top = [6.0_f32, 8.0, 16.0];
    let horizon = [17.0_f32, 23.0, 42.0];
    let horizon_y = area.min.y + area.height() * 0.66;
    for i in 0..bands {
        let t0 = i as f32 / bands as f32;
        let t1 = (i + 1) as f32 / bands as f32;
        let y0 = egui::lerp(area.min.y..=horizon_y, t0);
        let y1 = egui::lerp(area.min.y..=horizon_y, t1);
        let col = Color32::from_rgb(
            egui::lerp(top[0]..=horizon[0], t0) as u8,
            egui::lerp(top[1]..=horizon[1], t0) as u8,
            egui::lerp(top[2]..=horizon[2], t0) as u8,
        );
        painter.rect_filled(
            Rect::from_min_max(pos2(area.min.x, y0), pos2(area.max.x, y1 + 1.0)),
            0.0,
            col,
        );
    }

    // Lower street-grid floor
    painter.rect_filled(
        Rect::from_min_max(pos2(area.min.x, horizon_y), area.max),
        0.0,
        Color32::from_rgb(9, 12, 20),
    );

    // Subtle twinkling stars in upper night sky
    for i in 0..36 {
        let hx = ((i * 7919 + 104_729) % 1000) as f32 / 1000.0;
        let hy = ((i * 6271 + 49_999) % 1000) as f32 / 1000.0;
        let sx = egui::lerp(area.min.x..=area.max.x, hx);
        let sy = egui::lerp(area.min.y..=(horizon_y - 24.0), hy * 0.72);
        let pulse = 0.45 + 0.55 * ((now * 1.4 + i as f64 * 0.9).sin() as f32);
        let alpha = (pulse * 110.0) as u8;
        painter.circle_filled(
            pos2(sx, sy),
            if i % 5 == 0 { 1.4 } else { 1.0 },
            Color32::from_rgba_unmultiplied(210, 224, 255, alpha),
        );
    }

    // Distant minimalist city skyline silhouette along the horizon
    let tower_w = 28.0;
    let count = (area.width() / tower_w).ceil() as usize + 1;
    for i in 0..count {
        let h_seed = ((i * 37 + 13) % 17) as f32;
        let th = 16.0 + h_seed * 3.4;
        let x = area.min.x + i as f32 * tower_w;
        let r = Rect::from_min_max(pos2(x, horizon_y - th), pos2(x + tower_w - 3.0, horizon_y));
        painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(10, 14, 24, 210));
        if i % 3 == 0 {
            let beacon = 0.5 + 0.5 * (now * 2.2 + i as f64).sin() as f32;
            painter.circle_filled(
                pos2(r.center().x, r.min.y - 2.0),
                1.5,
                Color32::from_rgba_unmultiplied(
                    spotlight.r(),
                    spotlight.g(),
                    spotlight.b(),
                    (beacon * 160.0) as u8,
                ),
            );
        }
    }

    // Perspective 1997 street-grid lines receding to horizon
    let vanish = pos2(area.center().x, horizon_y);
    let floor_h = (area.max.y - horizon_y).max(1.0);
    let grid_col = Color32::from_rgba_unmultiplied(spotlight.r(), spotlight.g(), spotlight.b(), 34);
    for k in -9..=9 {
        let bottom_x = area.center().x + k as f32 * (area.width() / 11.0);
        painter.line_segment(
            [vanish, pos2(bottom_x, area.max.y)],
            Stroke::new(1.0, grid_col),
        );
    }
    let scroll = (now as f32 * 0.45).fract();
    for step in 0..8 {
        let t = ((step as f32 + scroll) / 8.0).powi(2);
        let y = horizon_y + t * floor_h;
        let alpha = ((0.1 + t * 0.45) * 70.0) as u8;
        painter.line_segment(
            [pos2(area.min.x, y), pos2(area.max.x, y)],
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(spotlight.r(), spotlight.g(), spotlight.b(), alpha),
            ),
        );
    }
    // Glowing horizon divider
    painter.line_segment(
        [pos2(area.min.x, horizon_y), pos2(area.max.x, horizon_y)],
        Stroke::new(
            1.5,
            Color32::from_rgba_unmultiplied(spotlight.r(), spotlight.g(), spotlight.b(), 90),
        ),
    );

    // Soft radial spotlight halo behind the center hero cartridge
    let spot_center = pos2(area.center().x, area.center().y - 10.0);
    let base_r = metrics.card_size.x.max(metrics.card_size.y) * 0.85;
    for (scale, alpha) in [(1.35, 10), (1.0, 18), (0.68, 28)] {
        painter.circle_filled(
            spot_center,
            base_r * scale,
            Color32::from_rgba_unmultiplied(spotlight.r(), spotlight.g(), spotlight.b(), alpha),
        );
    }
}

fn draw_crt_scanlines(painter: &egui::Painter, area: Rect) {
    let line_col = Color32::from_black_alpha(18);
    let mut y = area.min.y;
    while y < area.max.y {
        painter.line_segment(
            [pos2(area.min.x, y), pos2(area.max.x, y)],
            Stroke::new(1.0, line_col),
        );
        y += 3.0;
    }
}

/// The launcher's title. On a phone held sideways the pack count sits on
/// the right, ending at `count_right`, or is left out where the web page's
/// corner buttons cover that spot (`None`).
fn draw_marquee_header(
    painter: &egui::Painter,
    header: Rect,
    metrics: LayoutMetrics,
    cards: &[LauncherCard],
    count_right: Option<f32>,
) {
    let gold = Color32::from_rgb(242, 193, 78);
    let cyan = Color32::from_rgb(76, 206, 238);
    let ready_count = cards
        .iter()
        .filter(|c| !matches!(c.kind, LauncherCardKind::ImportExternal))
        .count();

    if metrics.mode == LayoutMode::MobileLandscape {
        painter.text(
            pos2(header.min.x + 18.0, header.center().y),
            Align2::LEFT_CENTER,
            "PAYPHONE CITY",
            FontId::proportional(19.0),
            gold,
        );
        if let Some(right) = count_right {
            painter.text(
                pos2(right, header.center().y),
                Align2::RIGHT_CENTER,
                format!(
                    "{ready_count} PACK{} READY",
                    if ready_count == 1 { "" } else { "S" }
                ),
                FontId::monospace(11.5),
                cyan,
            );
        }
        return;
    }

    let title_size = if metrics.mode == LayoutMode::MobilePortrait {
        22.0
    } else {
        28.0
    };
    let cy = header.min.y
        + if metrics.mode == LayoutMode::MobilePortrait {
            22.0
        } else {
            28.0
        };

    // Drop shadow + crisp 1997 arcade title
    painter.text(
        pos2(header.center().x + 2.0, cy + 2.0),
        Align2::CENTER_CENTER,
        "PAYPHONE CITY",
        FontId::proportional(title_size),
        Color32::from_black_alpha(200),
    );
    painter.text(
        pos2(header.center().x, cy),
        Align2::CENTER_CENTER,
        "PAYPHONE CITY",
        FontId::proportional(title_size),
        gold,
    );

    let sub_y = cy + title_size * 0.72;
    painter.text(
        pos2(header.center().x, sub_y),
        Align2::CENTER_CENTER,
        format!(
            "ALL-STARS LAUNCHER  •  {ready_count} CARTRIDGE{} READY",
            if ready_count == 1 { "" } else { "S" }
        ),
        FontId::monospace(if metrics.mode == LayoutMode::MobilePortrait {
            10.5
        } else {
            11.5
        }),
        Color32::from_rgb(176, 186, 208),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_cartridge_card(
    ui: &mut Ui,
    rect: Rect,
    card: &LauncherCard,
    pal: &CardPalette,
    tex: Option<&UploadedTextures>,
    mode: LayoutMode,
    is_focused: bool,
    hovered: bool,
    dim_alpha: f32,
    now: f64,
    progress: Option<f32>,
    loading_msg: Option<&str>,
) {
    let painter = ui.painter();
    let fade = |c: Color32| -> Color32 { c.gamma_multiply(dim_alpha) };

    // Ground drop shadow
    painter.rect_filled(
        rect.translate(vec2(0.0, if is_focused { 10.0 } else { 6.0 })),
        CornerRadius::same(12),
        Color32::from_black_alpha(if is_focused { 160 } else { 105 }),
    );

    // Outer cartridge glow on focused / hovered card
    if is_focused || hovered {
        let pulse = 0.72 + 0.28 * (now * 3.2).sin() as f32;
        painter.rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(13),
            Stroke::new(
                if is_focused { 2.5 } else { 1.5 },
                Color32::from_rgba_unmultiplied(
                    pal.accent.r(),
                    pal.accent.g(),
                    pal.accent.b(),
                    (pulse * 140.0) as u8,
                ),
            ),
            StrokeKind::Outside,
        );
    }

    // Cartridge outer chassis
    let border_col = if is_focused {
        pal.accent
    } else if hovered {
        pal.accent.gamma_multiply(0.75)
    } else {
        Color32::from_rgb(56, 62, 78)
    };
    painter.rect(
        rect,
        CornerRadius::same(10),
        fade(pal.chassis),
        Stroke::new(if is_focused { 2.2 } else { 1.2 }, fade(border_col)),
        StrokeKind::Inside,
    );

    // Top metallic cartridge grip bar
    let top_strip = Rect::from_min_max(
        pos2(rect.min.x + 8.0, rect.min.y + 7.0),
        pos2(rect.max.x - 8.0, rect.min.y + 31.0),
    );
    painter.rect_filled(
        top_strip,
        CornerRadius::same(5),
        fade(Color32::from_rgb(13, 16, 24)),
    );
    painter.text(
        pos2(top_strip.min.x + 8.0, top_strip.center().y),
        Align2::LEFT_CENTER,
        format!("CH-{}", pal.serial),
        FontId::monospace(11.0),
        fade(Color32::from_rgb(165, 174, 194)),
    );

    // Status LED pill on top right
    let led_color = if is_focused {
        pal.accent
    } else {
        pal.secondary
    };
    let badge_w = (pal.badge_text.len() as f32 * 6.8 + 18.0).min(top_strip.width() * 0.65);
    let badge_rect = Rect::from_min_max(
        pos2(top_strip.max.x - badge_w - 4.0, top_strip.min.y + 3.0),
        pos2(top_strip.max.x - 4.0, top_strip.max.y - 3.0),
    );
    painter.rect(
        badge_rect,
        CornerRadius::same(4),
        fade(Color32::from_rgba_unmultiplied(
            led_color.r(),
            led_color.g(),
            led_color.b(),
            28,
        )),
        Stroke::new(1.0, fade(led_color.gamma_multiply(0.65))),
        StrokeKind::Inside,
    );
    painter.text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        pal.badge_text,
        FontId::monospace(9.8),
        fade(led_color),
    );

    // Body area below top strip
    let body = Rect::from_min_max(
        pos2(rect.min.x + 10.0, top_strip.max.y + 8.0),
        pos2(rect.max.x - 10.0, rect.max.y - 10.0),
    );

    if mode == LayoutMode::MobileLandscape {
        let preview_w = body.width() * 0.48;
        let preview_rect = Rect::from_min_max(body.min, pos2(body.min.x + preview_w, body.max.y));
        let info_rect = Rect::from_min_max(pos2(preview_rect.max.x + 12.0, body.min.y), body.max);
        draw_card_preview(painter, preview_rect, card, pal, tex, dim_alpha, now);
        let meta_painter = ui.painter_at(info_rect);
        draw_card_metadata(&meta_painter, info_rect, card, pal, dim_alpha, true);
    } else {
        let meta_h = (body.height() * 0.30).clamp(74.0, 102.0);
        let preview_rect =
            Rect::from_min_max(body.min, pos2(body.max.x, body.max.y - meta_h - 8.0));
        let meta_rect = Rect::from_min_max(pos2(body.min.x, preview_rect.max.y + 8.0), body.max);
        draw_card_preview(painter, preview_rect, card, pal, tex, dim_alpha, now);
        let meta_painter = ui.painter_at(meta_rect);
        draw_card_metadata(&meta_painter, meta_rect, card, pal, dim_alpha, false);
    }

    // Loading progress overlay on the active card
    if let Some(msg) = loading_msg {
        painter.rect_filled(
            rect.shrink(4.0),
            CornerRadius::same(8),
            Color32::from_black_alpha(190),
        );
        painter.text(
            rect.center() - vec2(0.0, 12.0),
            Align2::CENTER_CENTER,
            msg,
            FontId::proportional(13.5),
            Color32::WHITE,
        );
        let bar_rect = Rect::from_center_size(
            rect.center() + vec2(0.0, 14.0),
            vec2(rect.width() * 0.68, 8.0),
        );
        painter.rect_filled(
            bar_rect,
            CornerRadius::same(4),
            Color32::from_rgb(40, 46, 60),
        );
        let frac =
            progress.unwrap_or_else(|| (0.5 + 0.45 * (now * 3.0).sin() as f32).clamp(0.1, 0.95));
        let fill_w = (bar_rect.width() * frac.clamp(0.0, 1.0)).max(6.0);
        painter.rect_filled(
            Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_rect.height())),
            CornerRadius::same(4),
            pal.accent,
        );
    }
}

fn draw_card_preview(
    painter: &egui::Painter,
    rect: Rect,
    card: &LauncherCard,
    pal: &CardPalette,
    tex: Option<&UploadedTextures>,
    dim_alpha: f32,
    now: f64,
) {
    let fade = |c: Color32| -> Color32 { c.gamma_multiply(dim_alpha) };
    painter.rect(
        rect,
        CornerRadius::same(6),
        Color32::from_rgb(8, 10, 16),
        Stroke::new(1.2, fade(Color32::from_rgb(48, 54, 70))),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(2.0);
    let tint = Color32::from_rgba_unmultiplied(255, 255, 255, (dim_alpha * 255.0) as u8);

    match &card.kind {
        LauncherCardKind::ImportExternal => {
            draw_import_slot_graphic(painter, inner, pal, dim_alpha, now);
            return;
        }
        LauncherCardKind::BuiltInWindy { .. } => {
            // Top 36%: F_LOGO0 skyline; bottom 64%: F_LOWER0 nocturnal Chicago map.
            let split_y = inner.min.y + inner.height() * 0.36;
            if let Some(t) = tex.and_then(|u| u.logo_banner.as_ref()) {
                let top_r = Rect::from_min_max(inner.min, pos2(inner.max.x, split_y));
                painter.image(
                    t.id(),
                    top_r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint,
                );
            }
            if let Some(t) = tex.and_then(|u| u.city_thumb.as_ref()) {
                let bot_r = Rect::from_min_max(pos2(inner.min.x, split_y), inner.max);
                painter.image(
                    t.id(),
                    bot_r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint,
                );
            }
            // Subtle animated El-train / Chicago Loop pulse beacon on the map
            let pulse = 0.5 + 0.5 * (now * 3.4).sin() as f32;
            let beacon = pos2(
                inner.center().x - inner.width() * 0.14,
                split_y + inner.height() * 0.25,
            );
            painter.circle_filled(
                beacon,
                5.0,
                Color32::from_rgba_unmultiplied(242, 193, 78, (pulse * 85.0 * dim_alpha) as u8),
            );
            painter.circle_filled(
                beacon,
                2.2,
                Color32::from_rgba_unmultiplied(255, 232, 150, (220.0 * dim_alpha) as u8),
            );
        }
        LauncherCardKind::External { pack, .. } => {
            let has_logo = tex.and_then(|u| u.logo_banner.as_ref()).is_some();
            let split_y = if has_logo {
                inner.min.y + inner.height() * 0.30
            } else {
                inner.min.y
            };
            if let Some(t) = tex.and_then(|u| u.logo_banner.as_ref()) {
                let top_r = Rect::from_min_max(inner.min, pos2(inner.max.x, split_y));
                painter.image(
                    t.id(),
                    top_r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint,
                );
            }
            let map_r = Rect::from_min_max(pos2(inner.min.x, split_y), inner.max);
            if let Some(t) = tex.and_then(|u| u.city_thumb.as_ref()) {
                painter.image(
                    t.id(),
                    map_r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint,
                );
            } else {
                draw_wireframe_city_fallback(painter, map_r, pal, pack.city_count, dim_alpha);
            }
        }
    }

    // Corner CRT bezel ticks
    let tick_col = fade(pal.accent.gamma_multiply(0.5));
    let len = 8.0;
    for (p, dx, dy) in [
        (inner.left_top(), 1.0, 1.0),
        (inner.right_top(), -1.0, 1.0),
        (inner.left_bottom(), 1.0, -1.0),
        (inner.right_bottom(), -1.0, -1.0),
    ] {
        painter.line_segment([p, p + vec2(dx * len, 0.0)], Stroke::new(1.2, tick_col));
        painter.line_segment([p, p + vec2(0.0, dy * len)], Stroke::new(1.2, tick_col));
    }
}

fn draw_import_slot_graphic(
    painter: &egui::Painter,
    rect: Rect,
    pal: &CardPalette,
    dim_alpha: f32,
    now: f64,
) {
    let fade = |c: Color32| -> Color32 { c.gamma_multiply(dim_alpha) };
    let grid = fade(Color32::from_rgba_unmultiplied(90, 108, 138, 36));
    let step = 18.0;
    let mut x = rect.min.x + step;
    while x < rect.max.x {
        painter.line_segment(
            [pos2(x, rect.min.y), pos2(x, rect.max.y)],
            Stroke::new(1.0, grid),
        );
        x += step;
    }
    let mut y = rect.min.y + step;
    while y < rect.max.y {
        painter.line_segment(
            [pos2(rect.min.x, y), pos2(rect.max.x, y)],
            Stroke::new(1.0, grid),
        );
        y += step;
    }

    let c = rect.center();
    let box_size = vec2(
        rect.width().min(rect.height()) * 0.56,
        rect.width().min(rect.height()) * 0.44,
    );
    let slot = Rect::from_center_size(c, box_size);
    let pulse = 0.65 + 0.35 * (now * 2.6).sin() as f32;
    painter.rect(
        slot,
        CornerRadius::same(8),
        fade(Color32::from_rgb(18, 22, 32)),
        Stroke::new(1.6, fade(pal.secondary.gamma_multiply(pulse))),
        StrokeKind::Inside,
    );
    // Cartridge pins at bottom of icon
    for i in 0..5 {
        let px = slot.min.x + 12.0 + i as f32 * ((slot.width() - 24.0) / 4.0);
        painter.line_segment(
            [pos2(px, slot.max.y - 7.0), pos2(px, slot.max.y - 2.0)],
            Stroke::new(2.0, fade(pal.accent.gamma_multiply(0.75))),
        );
    }
    // Crisp '+' symbol inside the slot
    let arm = (slot.width().min(slot.height()) * 0.24).clamp(10.0, 18.0);
    let plus_col = fade(pal.secondary);
    painter.line_segment(
        [pos2(c.x - arm, c.y - 2.0), pos2(c.x + arm, c.y - 2.0)],
        Stroke::new(3.0, plus_col),
    );
    painter.line_segment(
        [pos2(c.x, c.y - 2.0 - arm), pos2(c.x, c.y - 2.0 + arm)],
        Stroke::new(3.0, plus_col),
    );
}

fn draw_wireframe_city_fallback(
    painter: &egui::Painter,
    rect: Rect,
    pal: &CardPalette,
    city_count: usize,
    dim_alpha: f32,
) {
    let fade = |c: Color32| -> Color32 { c.gamma_multiply(dim_alpha) };
    let line = fade(pal.accent.gamma_multiply(0.35));
    let step = 20.0;
    let mut x = rect.min.x + 12.0;
    while x < rect.max.x {
        painter.line_segment(
            [pos2(x, rect.min.y), pos2(x, rect.max.y)],
            Stroke::new(1.0, line),
        );
        x += step;
    }
    let mut y = rect.min.y + 12.0;
    while y < rect.max.y {
        painter.line_segment(
            [pos2(rect.min.x, y), pos2(rect.max.x, y)],
            Stroke::new(1.0, line),
        );
        y += step;
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        format!(
            "{city_count} CIT{}",
            if city_count == 1 { "Y" } else { "IES" }
        ),
        FontId::monospace(14.0),
        fade(pal.accent),
    );
}

fn draw_card_metadata(
    painter: &egui::Painter,
    rect: Rect,
    card: &LauncherCard,
    pal: &CardPalette,
    dim_alpha: f32,
    landscape: bool,
) {
    let fade = |c: Color32| -> Color32 { c.gamma_multiply(dim_alpha) };
    let (title, subtitle, tags): (String, String, Vec<String>) = match &card.kind {
        LauncherCardKind::BuiltInWindy { .. } => (
            "WINDY CITY '93".to_string(),
            "Chicago Loop • Elevated El • Lower Wacker".to_string(),
            vec!["5 MISSIONS".into(), "5-STATION RADIO".into()],
        ),
        LauncherCardKind::External {
            pack, source_label, ..
        } => {
            let cities = if pack.cities.is_empty() {
                source_label.clone()
            } else {
                pack.cities.join(" • ")
            };
            let mut tags = vec![format!(
                "{} CHAPTER{}",
                pack.chapter_count,
                if pack.chapter_count == 1 { "" } else { "S" }
            )];
            if pack.has_music {
                tags.push("CD RADIO".into());
            }
            (pack.title.to_uppercase(), cities, tags)
        }
        LauncherCardKind::ImportExternal => (
            "+ LOAD EXTERNAL DATA PACK".to_string(),
            "Select a local folder, .zip, or .rar pack".to_string(),
            vec!["PASSIVE SCAN".into(), "LOCAL PATH ONLY".into()],
        ),
    };

    painter.text(
        pos2(rect.min.x + 2.0, rect.min.y + 4.0),
        Align2::LEFT_TOP,
        &title,
        FontId::proportional(if landscape { 15.5 } else { 16.5 }),
        fade(Color32::from_rgb(242, 244, 250)),
    );

    painter.text(
        pos2(rect.min.x + 2.0, rect.min.y + 27.0),
        Align2::LEFT_TOP,
        &subtitle,
        FontId::proportional(12.0),
        fade(Color32::from_rgb(166, 174, 194)),
    );

    let mut tx = rect.min.x + 2.0;
    let ty = rect.min.y + 48.0;
    for tag in tags {
        let tw = tag.len() as f32 * 6.5 + 14.0;
        if tx + tw > rect.max.x {
            break;
        }
        let tag_r = Rect::from_min_size(pos2(tx, ty), vec2(tw, 20.0));
        painter.rect(
            tag_r,
            CornerRadius::same(4),
            fade(Color32::from_rgb(14, 17, 26)),
            Stroke::new(1.0, fade(pal.secondary.gamma_multiply(0.45))),
            StrokeKind::Inside,
        );
        painter.text(
            tag_r.center(),
            Align2::CENTER_CENTER,
            &tag,
            FontId::monospace(9.8),
            fade(pal.secondary),
        );
        tx += tw + 6.0;
    }

    if landscape {
        let cta_r = Rect::from_min_max(
            pos2(rect.min.x + 2.0, rect.max.y - 34.0),
            pos2(rect.max.x - 2.0, rect.max.y),
        );
        let label = match &card.kind {
            LauncherCardKind::ImportExternal => "+ LOAD PACK",
            _ => "PLAY NOW",
        };
        painter.rect_filled(cta_r, CornerRadius::same(6), fade(pal.accent));
        painter.text(
            cta_r.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.5),
            Color32::from_rgb(14, 16, 22),
        );
    }
}

/// A small button with a word on it, drawn like the carousel's arrows.
fn draw_text_btn(ui: &mut Ui, rect: Rect, label: &str, enabled: bool) -> bool {
    let resp = ui
        .interact(
            rect,
            ui.scope_id().with(("text-btn", label)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered() && enabled;
    let gold = Color32::from_rgb(242, 193, 78);
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        if hovered {
            Color32::from_rgba_unmultiplied(36, 42, 58, 235)
        } else {
            Color32::from_rgba_unmultiplied(16, 20, 28, 205)
        },
        Stroke::new(
            1.2,
            if hovered {
                gold
            } else {
                Color32::from_rgb(66, 74, 94)
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.5),
        if hovered {
            gold
        } else {
            Color32::from_rgb(220, 224, 235)
        },
    );
    resp.clicked() && enabled
}

fn draw_chevron_btn(ui: &mut Ui, rect: Rect, symbol: &str, accent: Color32, enabled: bool) -> bool {
    let resp = ui
        .interact(rect, ui.scope_id().with(("chev", symbol)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered() && enabled;
    let fill = if hovered {
        Color32::from_rgba_unmultiplied(36, 42, 58, 235)
    } else {
        Color32::from_rgba_unmultiplied(16, 20, 28, 205)
    };
    let stroke = if hovered {
        accent
    } else {
        Color32::from_rgb(66, 74, 94)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.5, stroke),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        symbol,
        FontId::monospace(20.0),
        if hovered {
            accent
        } else {
            Color32::from_rgb(220, 224, 235)
        },
    );
    resp.clicked() && enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responsive_layout_covers_desktop_tablet_portrait_and_landscape() {
        let desktop = LayoutMetrics::compute(vec2(1280.0, 800.0));
        assert_eq!(desktop.mode, LayoutMode::WideDesktop);
        assert!(desktop.compact_side_peeks);

        let tablet = LayoutMetrics::compute(vec2(768.0, 1024.0));
        assert_eq!(tablet.mode, LayoutMode::CompactTablet);
        assert!(tablet.compact_side_peeks);

        let portrait = LayoutMetrics::compute(vec2(390.0, 844.0));
        assert_eq!(portrait.mode, LayoutMode::MobilePortrait);
        assert!(portrait.card_size.x <= 360.0);

        let landscape = LayoutMetrics::compute(vec2(844.0, 390.0));
        assert_eq!(landscape.mode, LayoutMode::MobileLandscape);
        assert!(landscape.card_size.y <= 260.0);
    }

    #[test]
    fn launcher_defaults_to_windy_city_and_generic_import_only() {
        let launcher = Launcher::new(false);
        assert_eq!(launcher.cards.len(), 2);
        assert!(matches!(
            launcher.cards[0].kind,
            LauncherCardKind::BuiltInWindy { .. }
        ));
        assert!(matches!(
            launcher.cards[1].kind,
            LauncherCardKind::ImportExternal
        ));
    }
}
