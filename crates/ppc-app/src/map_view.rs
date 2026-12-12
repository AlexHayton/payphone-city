//! Interactive top-down City Map screen: satellite tile rendering from the
//! level's `.CMP` and `.G24`/`.GRY` style, pinch-to-zoom & mousewheel zoom,
//! panning, district labels, and GTA world markers (player, payphones, respray,
//! bomb shops, mission objective, cranes, and city services).

use egui::{
    Align2, Color32, ColorImage, CornerRadius, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use ppc_formats::cmp::{Cmp, Face, GroundType, MAP_DIM, MAP_LAYERS};
use ppc_formats::style::{Style, TILE_DIM, TileKind};
use ppc_render::style_tables::StyleTables;
use ppc_sim::world::World;

/// Samples per map block along each axis (`256 * 4 = 1024` px square).
pub const BLOCK_SAMPLES: usize = 4;
pub const MAP_TEX_DIM: usize = MAP_DIM * BLOCK_SAMPLES;

/// Minimum and maximum map zoom in logical pixels per city block.
const MAX_ZOOM_PX_PER_BLOCK: f32 = 28.0;

/// Side of a map screen button, and the space above and below their row.
const MAP_BUTTON: f32 = 40.0;
const TOOLS_PAD: f32 = 6.0;

/// Theme colours harmonized with the GTA 1 HUD and front-end.
pub(crate) const PANEL_BG: Color32 = Color32::from_rgba_premultiplied(16, 18, 24, 236);
pub(crate) const PANEL_CARD: Color32 = Color32::from_rgba_premultiplied(24, 27, 35, 244);
pub(crate) const PANEL_BORDER: Color32 = Color32::from_rgb(56, 62, 74);
pub(crate) const GTA_GOLD: Color32 = Color32::from_rgb(242, 193, 78);
pub(crate) const TEXT_MAIN: Color32 = Color32::from_rgb(236, 234, 228);
pub(crate) const TEXT_MUTED: Color32 = Color32::from_rgb(154, 151, 143);

/// A world marker rendered on the city map.
#[derive(Debug, Clone, PartialEq)]
pub struct MapMarker {
    /// Block coordinates (`0.0..256.0`, where `.5` is block centre).
    pub bx: f32,
    pub by: f32,
    pub kind: MarkerKind,
    pub label: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarkerKind {
    /// Player position and heading in radians clockwise from north (`0` = north).
    Player { heading_rad: f32, in_car: bool },
    /// Active mission arrow objective.
    MissionObjective,
    /// Available mission payphone bank (shown when no mission arrow is active).
    Payphone,
    /// Pay 'n' Spray / respray garage.
    SprayShop,
    /// Car bomb shop.
    BombShop,
    /// Export crane.
    Crane,
    /// Police station (`cmp.locations[0]`).
    Police,
    /// Hospital (`cmp.locations[1]`).
    Hospital,
    /// Fire station (`cmp.locations[4]`).
    FireStation,
}

/// Interactive state for the City Map screen.
pub struct MapScreen {
    /// Map centre in block coordinates (`0.0..256.0`).
    pub center: Vec2,
    /// Zoom level in logical pixels per city block.
    pub zoom: f32,
    /// Whether the map has been fitted/centred for the current open session.
    initialized: bool,
    /// Accumulated pinch delta from native trackpad `WindowEvent::PinchGesture`.
    pending_pinch: f32,
    /// Layer visibility toggles.
    pub show_districts: bool,
    pub show_services: bool,
    /// Lazily built top-down satellite texture for the current level.
    texture: Option<(String, TextureHandle)>,
    /// Pre-built CPU image ready to upload without stalling when the map opens.
    pending_image: Option<(String, ColorImage)>,
}

impl Default for MapScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl MapScreen {
    pub fn new() -> Self {
        Self {
            center: vec2(128.0, 128.0),
            zoom: 4.0,
            initialized: false,
            pending_pinch: 0.0,
            show_districts: true,
            show_services: true,
            texture: None,
            pending_image: None,
        }
    }

    /// Drop any cached city texture (e.g. when loading a different level).
    pub fn invalidate_texture(&mut self) {
        self.texture = None;
        self.pending_image = None;
        self.initialized = false;
    }

    /// Stage a pre-built satellite image from level load so opening the map is instant.
    pub fn set_city_image(&mut self, level_name: String, image: ColorImage) {
        self.texture = None;
        self.pending_image = Some((level_name, image));
        self.initialized = false;
    }

    /// Centre the view on the player and choose a comfortable street-level zoom.
    pub fn open_for_world(&mut self, world: &World) {
        let (px, py) = player_block_pos(world);
        self.center = vec2(px, py);
        self.zoom = 5.5;
        self.initialized = true;
        self.pending_pinch = 0.0;
    }

    /// Centre the view on the player without changing the current zoom level.
    pub fn center_on_player(&mut self, world: &World) {
        let (px, py) = player_block_pos(world);
        self.center = vec2(px, py);
    }

    /// Accumulate a `winit::event::WindowEvent::PinchGesture` delta (macOS / precision touchpad).
    pub fn push_pinch_gesture(&mut self, delta: f64) {
        self.pending_pinch += delta as f32;
    }

    /// Minimum zoom so the full 256×256 city fits inside `map_rect`.
    pub fn min_zoom(map_rect: Rect) -> f32 {
        (map_rect.width().min(map_rect.height()) / MAP_DIM as f32).max(1.0)
    }

    /// Convert a block coordinate `(bx, by)` to screen position inside `map_rect`.
    pub fn block_to_screen(&self, bx: f32, by: f32, map_rect: Rect) -> Pos2 {
        let c = map_rect.center();
        pos2(
            c.x + (bx - self.center.x) * self.zoom,
            c.y + (by - self.center.y) * self.zoom,
        )
    }

    /// Convert a screen position inside `map_rect` to block coordinates `(bx, by)`.
    pub fn screen_to_block(&self, screen: Pos2, map_rect: Rect) -> Vec2 {
        let c = map_rect.center();
        vec2(
            self.center.x + (screen.x - c.x) / self.zoom,
            self.center.y + (screen.y - c.y) / self.zoom,
        )
    }

    /// Zoom by `factor` while keeping the block under `anchor` stationary on screen.
    pub fn zoom_around(&mut self, factor: f32, anchor: Pos2, map_rect: Rect) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let min_z = Self::min_zoom(map_rect);
        let before = self.screen_to_block(anchor, map_rect);
        let new_zoom = (self.zoom * factor).clamp(min_z, MAX_ZOOM_PX_PER_BLOCK);
        if (new_zoom - self.zoom).abs() < 1e-5 {
            return;
        }
        self.zoom = new_zoom;
        let c = map_rect.center();
        self.center = vec2(
            before.x - (anchor.x - c.x) / self.zoom,
            before.y - (anchor.y - c.y) / self.zoom,
        );
        self.clamp_center(map_rect);
    }

    /// Keep the map centre within reasonable bounds so the city never drifts off-screen.
    pub fn clamp_center(&mut self, map_rect: Rect) {
        let half_w = (map_rect.width() * 0.5) / self.zoom;
        let half_h = (map_rect.height() * 0.5) / self.zoom;
        let dim = MAP_DIM as f32;
        if half_w * 2.0 >= dim {
            self.center.x = dim * 0.5;
        } else {
            self.center.x = self.center.x.clamp(half_w, dim - half_w);
        }
        if half_h * 2.0 >= dim {
            self.center.y = dim * 0.5;
        } else {
            self.center.y = self.center.y.clamp(half_h, dim - half_h);
        }
    }

    /// Draw the full interactive City Map screen. Returns `true` if the user clicked Back.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        world: &World,
        style: &Style,
        level_name: &str,
        opened_directly: bool,
    ) -> bool {
        if !self.initialized {
            self.open_for_world(world);
        }

        // Upload pre-built satellite texture (or build on demand if not staged).
        let need_tex = self
            .texture
            .as_ref()
            .is_none_or(|(name, _)| name != level_name);
        if need_tex {
            let img = self
                .pending_image
                .take()
                .filter(|(name, _)| name == level_name)
                .map(|(_, img)| img)
                .unwrap_or_else(|| {
                    let tables = StyleTables::new(style);
                    generate_city_image(world.map.cmp(), style, &tables)
                });
            let handle = ui.ctx().load_texture(
                format!("city_satellite_{level_name}"),
                img,
                TextureOptions::LINEAR,
            );
            self.texture = Some((level_name.to_string(), handle));
        }

        let area = ui.max_rect();
        ui.painter()
            .rect_filled(area, 0.0, Color32::from_black_alpha(206));

        let margin = (area.width().min(area.height()) * 0.025).clamp(10.0, 22.0);
        let frame_rect = area.shrink(margin);

        // Outer arcade-styled frame.
        ui.painter().rect(
            frame_rect,
            CornerRadius::same(6),
            PANEL_BG,
            Stroke::new(2.0, GTA_GOLD),
            StrokeKind::Inside,
        );

        let header_h = 44.0;
        let footer_h = 30.0;
        let header_rect = Rect::from_min_max(
            frame_rect.min,
            pos2(frame_rect.max.x, frame_rect.min.y + header_h),
        );
        // The buttons have a row of their own under the title: in the browser the
        // page puts its Full screen button over the title's right end.
        let tools_rect = Rect::from_min_max(
            pos2(frame_rect.min.x, header_rect.max.y),
            pos2(
                frame_rect.max.x,
                header_rect.max.y + MAP_BUTTON + 2.0 * TOOLS_PAD,
            ),
        );
        let footer_rect = Rect::from_min_max(
            pos2(frame_rect.min.x, frame_rect.max.y - footer_h),
            frame_rect.max,
        );
        let body_rect = Rect::from_min_max(
            pos2(frame_rect.min.x + 8.0, tools_rect.max.y),
            pos2(frame_rect.max.x - 8.0, footer_rect.min.y - 4.0),
        );

        let wide = body_rect.width() >= 760.0;
        let legend_w = if wide { 205.0 } else { 0.0 };
        let map_rect = if wide {
            Rect::from_min_max(
                body_rect.min,
                pos2(body_rect.max.x - legend_w - 8.0, body_rect.max.y),
            )
        } else {
            Rect::from_min_max(
                body_rect.min,
                pos2(
                    body_rect.max.x,
                    (body_rect.max.y - 78.0).max(body_rect.min.y + 120.0),
                ),
            )
        };
        let legend_rect = if wide {
            Rect::from_min_max(pos2(map_rect.max.x + 8.0, body_rect.min.y), body_rect.max)
        } else {
            Rect::from_min_max(pos2(body_rect.min.x, map_rect.max.y + 6.0), body_rect.max)
        };

        // Header bar.
        let mut go_back = false;
        ui.painter()
            .rect_filled(header_rect, CornerRadius::same(4), PANEL_CARD);
        ui.painter().line_segment(
            [
                pos2(header_rect.min.x, header_rect.max.y),
                pos2(header_rect.max.x, header_rect.max.y),
            ],
            Stroke::new(1.0, PANEL_BORDER),
        );

        let (px, py) = player_block_pos(world);
        let player_district = district_at(world.map.cmp(), px as usize, py as usize).unwrap_or("");
        // A phone held upright has no room for the place names.
        let title = if !wide {
            "CITY MAP".to_string()
        } else if player_district.is_empty() {
            format!("CITY MAP  —  {}", level_name.to_uppercase())
        } else {
            format!(
                "CITY MAP  —  {}  ({})",
                level_name.to_uppercase(),
                player_district.to_uppercase()
            )
        };

        let mut header_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(header_rect.shrink2(vec2(12.0, 4.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        header_ui.label(
            egui::RichText::new(title)
                .font(FontId::proportional(17.0))
                .strong()
                .color(GTA_GOLD),
        );

        let mut tools_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(tools_rect.shrink2(vec2(8.0, TOOLS_PAD)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        tools_ui.spacing_mut().item_spacing.x = 8.0;
        if map_button(&mut tools_ui, MapIcon::ZoomOut, "Zoom out [-]").clicked() {
            self.zoom_around(1.0 / 1.35, map_rect.center(), map_rect);
        }
        if map_button(&mut tools_ui, MapIcon::ZoomIn, "Zoom in [+]").clicked() {
            self.zoom_around(1.35, map_rect.center(), map_rect);
        }
        if map_button(&mut tools_ui, MapIcon::WholeCity, "Show the whole city").clicked() {
            self.zoom = Self::min_zoom(map_rect);
            self.center = vec2(MAP_DIM as f32 * 0.5, MAP_DIM as f32 * 0.5);
        }
        if map_button(
            &mut tools_ui,
            MapIcon::Player,
            "Center map on player [Space / C]",
        )
        .clicked()
        {
            self.center_on_player(world);
            self.clamp_center(map_rect);
        }
        tools_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (icon, name) = if opened_directly {
                (MapIcon::Close, "Close [Esc / M]")
            } else {
                (MapIcon::Back, "Back [Esc]")
            };
            if map_button(ui, icon, name).clicked() {
                go_back = true;
            }
        });

        // Map viewport interaction: pan, mousewheel zoom, pinch-to-zoom, keyboard pan/zoom.
        let response = ui.interact(
            map_rect,
            ui.scope_id().with("city_map_canvas"),
            Sense::click_and_drag(),
        );
        let pointer_in_map = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| map_rect.contains(*p));

        // 1. Multi-touch pinch-to-zoom + two-finger pan (touchscreens).
        let multi_touch = ui.input(|i| i.multi_touch());
        if let Some(mt) = multi_touch {
            let anchor = if map_rect.contains(mt.center_pos) {
                mt.center_pos
            } else {
                map_rect.center()
            };
            if (mt.zoom_delta - 1.0).abs() > 1e-4 {
                self.zoom_around(mt.zoom_delta, anchor, map_rect);
            }
            if mt.translation_delta.length_sq() > 0.0 {
                self.center -= mt.translation_delta / self.zoom;
                self.clamp_center(map_rect);
            }
        } else {
            // 2. Single-finger / mouse drag pan.
            if response.dragged() {
                let delta = response.drag_delta();
                self.center -= delta / self.zoom;
                self.clamp_center(map_rect);
            }

            // 3. Trackpad pinch-to-zoom (egui zoom_delta + explicit winit PinchGesture bridge).
            let egui_zoom = ui.input(|i| i.zoom_delta());
            let native_pinch = std::mem::take(&mut self.pending_pinch);
            let anchor = pointer_in_map.unwrap_or_else(|| map_rect.center());
            if (egui_zoom - 1.0).abs() > 1e-4 {
                self.zoom_around(egui_zoom, anchor, map_rect);
            } else if native_pinch.abs() > 1e-4 {
                let factor = (1.0 + native_pinch).clamp(0.5, 2.0);
                self.zoom_around(factor, anchor, map_rect);
            }

            // 4. Mousewheel scroll zoom (anchored at cursor).
            if pointer_in_map.is_some() {
                let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.01 {
                    let factor = 1.003_f32.powf(scroll_y).clamp(0.5, 2.0);
                    self.zoom_around(factor, anchor, map_rect);
                }
            }
        }

        // 5. Keyboard pan (Arrows / WASD) and zoom (+/-) while on the map screen.
        let (dt, pan_x, pan_y, kb_zoom_in, kb_zoom_out, kb_center) = ui.input(|i| {
            let right = i.key_down(Key::ArrowRight) || i.key_down(Key::D);
            let left = i.key_down(Key::ArrowLeft) || i.key_down(Key::A);
            let down = i.key_down(Key::ArrowDown) || i.key_down(Key::S);
            let up = i.key_down(Key::ArrowUp) || i.key_down(Key::W);
            (
                i.stable_dt.min(0.1),
                f32::from(right) - f32::from(left),
                f32::from(down) - f32::from(up),
                i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals),
                i.key_pressed(Key::Minus),
                i.key_pressed(Key::Space) || i.key_pressed(Key::C),
            )
        });
        if pan_x != 0.0 || pan_y != 0.0 {
            let speed_blocks = (340.0 / self.zoom).clamp(16.0, 140.0);
            self.center += vec2(pan_x, pan_y).normalized() * speed_blocks * dt;
            self.clamp_center(map_rect);
        }
        if kb_zoom_in {
            self.zoom_around(1.3, map_rect.center(), map_rect);
        }
        if kb_zoom_out {
            self.zoom_around(1.0 / 1.3, map_rect.center(), map_rect);
        }
        if kb_center {
            self.center_on_player(world);
            self.clamp_center(map_rect);
        }

        // Keep zoom & centre valid if the window resized.
        self.zoom = self
            .zoom
            .clamp(Self::min_zoom(map_rect), MAX_ZOOM_PX_PER_BLOCK);
        self.clamp_center(map_rect);

        // Paint the clipped city map canvas.
        let painter = ui.painter_at(map_rect);
        painter.rect_filled(
            map_rect,
            CornerRadius::same(4),
            Color32::from_rgb(8, 10, 14),
        );

        if let Some((_, tex)) = &self.texture {
            let tl = self.block_to_screen(0.0, 0.0, map_rect);
            let br = self.block_to_screen(MAP_DIM as f32, MAP_DIM as f32, map_rect);
            let img_rect = Rect::from_min_max(tl, br);
            painter.image(
                tex.id(),
                img_rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.rect_stroke(
                img_rect,
                CornerRadius::ZERO,
                Stroke::new(1.5, GTA_GOLD.gamma_multiply(0.55)),
                StrokeKind::Outside,
            );
        }

        // District labels.
        if self.show_districts {
            let font_size = (self.zoom * 2.8).clamp(12.5, 22.0);
            let font = FontId::proportional(font_size);
            let pad = vec2(
                (font_size * 0.5).clamp(6.0, 11.0),
                (font_size * 0.24).clamp(3.0, 5.5),
            );
            let label_bg = Color32::from_rgba_unmultiplied(10, 12, 18, 220);
            let label_border = Stroke::new(1.5, GTA_GOLD.gamma_multiply(0.85));
            let label_fg = Color32::from_rgb(255, 244, 204);
            for d in &world.map.cmp().districts {
                if d.is_empty() || d.name.trim().is_empty() {
                    continue;
                }
                let cx = f32::from(d.x) + f32::from(d.w) * 0.5;
                let cy = f32::from(d.y) + f32::from(d.h) * 0.5;
                let p = self.block_to_screen(cx, cy, map_rect);
                if !map_rect.expand(120.0).contains(p) {
                    continue;
                }
                let text = d.name.trim().to_uppercase();
                let galley = painter.layout_no_wrap(text.clone(), font.clone(), label_fg);
                let pill_rect = Rect::from_center_size(p, galley.size() + pad * 2.0);
                painter.rect(
                    pill_rect,
                    CornerRadius::same(4),
                    label_bg,
                    label_border,
                    StrokeKind::Inside,
                );
                let text_pos = pill_rect.min + pad;
                let shadow = painter.layout_no_wrap(text, font.clone(), Color32::BLACK);
                painter.galley(text_pos + vec2(1.0, 1.0), shadow, Color32::BLACK);
                painter.galley(text_pos, galley, label_fg);
            }
        }

        // Collect & draw markers.
        let markers = collect_markers(world, self.show_services);
        let time = ui.input(|i| i.time) as f32;
        let mut hovered_marker: Option<(&MapMarker, Pos2)> = None;
        let mut best_dist_sq = 18.0_f32 * 18.0;

        for marker in &markers {
            let pos = self.block_to_screen(marker.bx, marker.by, map_rect);
            if !map_rect.expand(20.0).contains(pos) {
                continue;
            }
            draw_marker_icon(&painter, pos, marker.kind, time, 1.0);
            if let Some(hp) = pointer_in_map {
                let d2 = pos.distance_sq(hp);
                if d2 < best_dist_sq {
                    best_dist_sq = d2;
                    hovered_marker = Some((marker, pos));
                }
            }
        }

        // Hover tooltip plate for markers.
        if let Some((m, pos)) = hovered_marker {
            let text = match &m.detail {
                Some(d) => format!("{}  •  {}", m.label, d),
                None => m.label.clone(),
            };
            let galley = painter.layout_no_wrap(text, FontId::proportional(13.0), TEXT_MAIN);
            let pad = vec2(8.0, 5.0);
            let tip_size = galley.size() + pad * 2.0;
            let mut tip_pos = pos + vec2(14.0, -tip_size.y * 0.5);
            if tip_pos.x + tip_size.x > map_rect.max.x - 6.0 {
                tip_pos.x = pos.x - tip_size.x - 14.0;
            }
            tip_pos.y = tip_pos
                .y
                .clamp(map_rect.min.y + 6.0, map_rect.max.y - tip_size.y - 6.0);
            let tip_rect = Rect::from_min_size(tip_pos, tip_size);
            painter.rect(
                tip_rect,
                CornerRadius::same(4),
                PANEL_CARD,
                Stroke::new(1.5, GTA_GOLD),
                StrokeKind::Inside,
            );
            painter.galley(tip_pos + pad, galley, TEXT_MAIN);
        }

        painter.rect_stroke(
            map_rect,
            CornerRadius::same(4),
            Stroke::new(1.5, PANEL_BORDER),
            StrokeKind::Inside,
        );

        // Legend & layer toggles.
        self.draw_legend(ui, legend_rect, &markers, wide, time);

        // Footer readout: hovered block / district & controls hint.
        let mut footer_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(footer_rect.shrink2(vec2(12.0, 2.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let cursor_text = if let Some(hp) = pointer_in_map {
            let b = self.screen_to_block(hp, map_rect);
            let bx = b.x.floor().clamp(0.0, 255.0) as usize;
            let by = b.y.floor().clamp(0.0, 255.0) as usize;
            match district_at(world.map.cmp(), bx, by) {
                Some(d) => format!("Block ({bx}, {by})  •  {}", d.to_uppercase()),
                None => format!("Block ({bx}, {by})"),
            }
        } else {
            format!("Player ({:.0}, {:.0})", px, py)
        };
        footer_ui.label(
            egui::RichText::new(cursor_text)
                .font(FontId::monospace(12.0))
                .color(TEXT_MAIN),
        );
        if wide {
            footer_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(
                        "Drag / Arrows: Pan   •   Wheel / Pinch / +/-: Zoom   •   Space: Center",
                    )
                    .font(FontId::proportional(11.5))
                    .color(TEXT_MUTED),
                );
            });
        }

        go_back
    }

    fn draw_legend(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        markers: &[MapMarker],
        vertical: bool,
        time: f32,
    ) {
        ui.painter().rect(
            rect,
            CornerRadius::same(4),
            PANEL_CARD,
            Stroke::new(1.0, PANEL_BORDER),
            StrokeKind::Inside,
        );
        let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(10.0)));
        if vertical {
            // A phone held sideways is too short for all of it. Dragging is always
            // on: by default egui waits for a first touch, and the finger that
            // opened the map was on the page's button, not here.
            egui::ScrollArea::vertical()
                .id_salt("city_map_legend")
                .scroll_source(egui::scroll_area::ScrollSource::ALL)
                .auto_shrink(false)
                .show(&mut lui, |lui| {
                    lui.label(
                        egui::RichText::new("LEGEND")
                            .font(FontId::proportional(13.0))
                            .strong()
                            .color(GTA_GOLD),
                    );
                    lui.add_space(6.0);
                    let items: &[(MarkerKind, &str, usize)] = &[
                        (
                            MarkerKind::Player {
                                heading_rad: 0.0,
                                in_car: false,
                            },
                            "Player",
                            1,
                        ),
                        (
                            MarkerKind::MissionObjective,
                            "Objective",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::MissionObjective))
                                .count(),
                        ),
                        (
                            MarkerKind::Payphone,
                            "Payphone",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::Payphone))
                                .count(),
                        ),
                        (
                            MarkerKind::SprayShop,
                            "Respray Shop",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::SprayShop))
                                .count(),
                        ),
                        (
                            MarkerKind::BombShop,
                            "Bomb Shop",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::BombShop))
                                .count(),
                        ),
                        (
                            MarkerKind::Crane,
                            "Export Crane",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::Crane))
                                .count(),
                        ),
                        (
                            MarkerKind::Police,
                            "Police",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::Police))
                                .count(),
                        ),
                        (
                            MarkerKind::Hospital,
                            "Hospital",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::Hospital))
                                .count(),
                        ),
                        (
                            MarkerKind::FireStation,
                            "Fire Station",
                            markers
                                .iter()
                                .filter(|m| matches!(m.kind, MarkerKind::FireStation))
                                .count(),
                        ),
                    ];
                    for &(kind, name, count) in items {
                        lui.horizontal(|ui| {
                            let (icon_rect, _) =
                                ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                            draw_marker_icon(ui.painter(), icon_rect.center(), kind, time, 0.78);
                            let text = if count > 1 {
                                format!("{name} ({count})")
                            } else if count == 0 {
                                format!("{name} (—)")
                            } else {
                                name.to_string()
                            };
                            let color = if count > 0 { TEXT_MAIN } else { TEXT_MUTED };
                            ui.label(
                                egui::RichText::new(text)
                                    .font(FontId::proportional(12.5))
                                    .color(color),
                            );
                        });
                        lui.add_space(2.0);
                    }
                    lui.add_space(8.0);
                    lui.separator();
                    lui.add_space(6.0);
                    lui.label(
                        egui::RichText::new("LAYERS")
                            .font(FontId::proportional(12.0))
                            .strong()
                            .color(GTA_GOLD),
                    );
                    lui.add_space(4.0);
                    lui.checkbox(&mut self.show_districts, "District Names");
                    lui.checkbox(&mut self.show_services, "Police / Hospital / Fire");
                });
        } else {
            lui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.show_districts, "Districts");
                ui.checkbox(&mut self.show_services, "Services");
            });
        }
    }
}

pub(crate) fn gta_button(ui: &mut Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .font(FontId::proportional(13.0))
            .strong()
            .color(TEXT_MAIN),
    )
    .fill(Color32::from_rgb(34, 38, 48))
    .stroke(Stroke::new(1.0, PANEL_BORDER))
    .corner_radius(CornerRadius::same(4));
    ui.add(btn)
}

/// The pictures on the map screen's buttons.
#[derive(Debug, Clone, Copy, PartialEq)]
enum MapIcon {
    ZoomOut,
    ZoomIn,
    WholeCity,
    Player,
    Close,
    Back,
}

impl MapIcon {
    /// Lines to draw, in points from the button's centre.
    fn lines(self) -> &'static [[(f32, f32); 2]] {
        match self {
            Self::ZoomOut => &[[(-7.0, 0.0), (7.0, 0.0)]],
            Self::ZoomIn => &[[(-7.0, 0.0), (7.0, 0.0)], [(0.0, -7.0), (0.0, 7.0)]],
            // A city: its limits, and the streets between the blocks.
            Self::WholeCity => &[
                [(-9.0, -9.0), (9.0, -9.0)],
                [(9.0, -9.0), (9.0, 9.0)],
                [(9.0, 9.0), (-9.0, 9.0)],
                [(-9.0, 9.0), (-9.0, -9.0)],
                [(-3.0, -9.0), (-3.0, 9.0)],
                [(-9.0, 2.0), (9.0, 2.0)],
                [(3.5, 2.0), (3.5, 9.0)],
            ],
            // Crosshair ticks, round the circle `map_button` adds.
            Self::Player => &[
                [(-10.0, 0.0), (-5.0, 0.0)],
                [(5.0, 0.0), (10.0, 0.0)],
                [(0.0, -10.0), (0.0, -5.0)],
                [(0.0, 5.0), (0.0, 10.0)],
            ],
            Self::Close => &[[(-6.5, -6.5), (6.5, 6.5)], [(6.5, -6.5), (-6.5, 6.5)]],
            Self::Back => &[
                [(-8.0, 0.0), (8.0, 0.0)],
                [(-8.0, 0.0), (-2.0, -6.0)],
                [(-8.0, 0.0), (-2.0, 6.0)],
            ],
        }
    }
}

/// An icon button big enough for a finger. `name` is what it does, shown on
/// hover and given to screen readers. Centring on the player is in gold.
fn map_button(ui: &mut Ui, icon: MapIcon, name: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(MAP_BUTTON), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(name);

    if ui.is_rect_visible(rect) {
        let gold = icon == MapIcon::Player;
        let down = response.is_pointer_button_down_on();
        let hovered = response.hovered();
        let fill = match (gold, down, hovered) {
            (true, true, _) => Color32::from_rgb(218, 168, 54),
            (true, false, true) => Color32::from_rgb(255, 214, 102),
            (true, false, false) => GTA_GOLD,
            (false, true, _) => Color32::from_rgb(24, 27, 35),
            (false, false, true) => Color32::from_rgb(48, 54, 68),
            (false, false, false) => Color32::from_rgb(34, 38, 48),
        };
        let border = if hovered { GTA_GOLD } else { PANEL_BORDER };
        let ink = if gold {
            Color32::from_rgb(16, 18, 24)
        } else {
            TEXT_MAIN
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        let centre = rect.center();
        let stroke = Stroke::new(2.0, ink);
        for &[a, b] in icon.lines() {
            painter.line_segment([centre + vec2(a.0, a.1), centre + vec2(b.0, b.1)], stroke);
        }
        if icon == MapIcon::Player {
            painter.circle_stroke(centre, 6.5, stroke);
            painter.circle_filled(centre, 1.8, ink);
        }
    }
    response
}

/// Player block coordinates `(bx, by)` in `0.0..256.0`.
pub fn player_block_pos(world: &World) -> (f32, f32) {
    let [px, py, _] = world.player_pos();
    // World sim positions are 16.16 with 32 pixels per block (1 << 21 per block).
    const SIM_BLOCK: f32 = (1u32 << 21) as f32;
    (
        (px as f32 / SIM_BLOCK).clamp(0.0, MAP_DIM as f32),
        (py as f32 / SIM_BLOCK).clamp(0.0, MAP_DIM as f32),
    )
}

/// District name at block `(bx, by)`, if any.
pub fn district_at(cmp: &Cmp, bx: usize, by: usize) -> Option<&str> {
    cmp.districts
        .iter()
        .rev()
        .find(|d| {
            !d.is_empty()
                && (d.x as usize..d.x as usize + d.w as usize).contains(&bx)
                && (d.y as usize..d.y as usize + d.h as usize).contains(&by)
        })
        .map(|d| d.name.as_str())
}

/// Collect all live markers from the simulation world.
pub fn collect_markers(world: &World, include_services: bool) -> Vec<MapMarker> {
    let mut out = Vec::new();
    let cmp = world.map.cmp();

    // 1. City services (drawn first so shops/objective/player sit on top).
    if include_services {
        let groups: &[(usize, MarkerKind, &str)] = &[
            (0, MarkerKind::Police, "Police Station"),
            (1, MarkerKind::Hospital, "Hospital"),
            (4, MarkerKind::FireStation, "Fire Station"),
        ];
        for &(group, kind, label) in groups {
            if let Some(locs) = cmp.locations.get(group) {
                for loc in locs {
                    if loc.x == 0 && loc.y == 0 && loc.z == 0 {
                        continue;
                    }
                    let bx = f32::from(loc.x) + 0.5;
                    let by = f32::from(loc.y) + 0.5;
                    out.push(MapMarker {
                        bx,
                        by,
                        kind,
                        label: label.to_string(),
                        detail: district_at(cmp, loc.x as usize, loc.y as usize)
                            .map(|s| s.to_uppercase()),
                    });
                }
            }
        }
    }

    // 2. Export cranes from the loaded mission section.
    if let Some(section) = &world.section {
        for d in &section.decls {
            if d.kind == "CRANE" {
                let bx = d.pos[0] as f32 + 0.5;
                let by = d.pos[1] as f32 + 0.5;
                out.push(MapMarker {
                    bx,
                    by,
                    kind: MarkerKind::Crane,
                    label: "Export Crane".into(),
                    detail: district_at(cmp, d.pos[0] as usize, d.pos[1] as usize)
                        .map(|s| s.to_uppercase()),
                });
            }
        }
    }

    // 3. Respray shops.
    for sp in &world.sprays {
        out.push(MapMarker {
            bx: sp.bx as f32 + 0.5,
            by: sp.by as f32 + 0.5,
            kind: MarkerKind::SprayShop,
            label: "Respray Shop".into(),
            detail: Some("Repairs & clears wanted level".into()),
        });
    }

    // 5. Bomb shops.
    for bs in &world.bombshops {
        out.push(MapMarker {
            bx: bs.bx as f32 + 0.5,
            by: bs.by as f32 + 0.5,
            kind: MarkerKind::BombShop,
            label: "Bomb Shop".into(),
            detail: Some(format!("Fit car bomb (${})", world.bomb_cost)),
        });
    }

    // 6. Active mission objective arrow, or available payphone banks when idle.
    if let Some(vm) = &world.mission {
        if let Some(arrow) = &vm.arrow {
            // Arrow target is in original 16.16 pixels (64 pixels per block = 1 << 22).
            const ORIG_BLOCK: f32 = (1u32 << 22) as f32;
            let bx = (arrow.target[0] as f32 / ORIG_BLOCK).clamp(0.0, MAP_DIM as f32);
            let by = (arrow.target[1] as f32 / ORIG_BLOCK).clamp(0.0, MAP_DIM as f32);
            out.push(MapMarker {
                bx,
                by,
                kind: MarkerKind::MissionObjective,
                label: "Mission Objective".into(),
                detail: district_at(cmp, bx as usize, by as usize).map(|s| s.to_uppercase()),
            });
        } else if vm.red_arrow.is_none() && !vm.mission_active() {
            for bank in vm.available_phone_banks() {
                let bx = (bank.block[0] as f32 + 0.5).clamp(0.0, MAP_DIM as f32);
                let by = (bank.block[1] as f32 + 0.5).clamp(0.0, MAP_DIM as f32);
                let district = district_at(
                    cmp,
                    bank.block[0].max(0) as usize,
                    bank.block[1].max(0) as usize,
                )
                .map(|s| s.to_uppercase());
                let count_note = if bank.remaining == 1 {
                    "1 mission".to_string()
                } else {
                    format!("{} missions", bank.remaining)
                };
                let detail = Some(match district {
                    Some(d) => format!("{d}  •  {count_note}"),
                    None => count_note,
                });
                out.push(MapMarker {
                    bx,
                    by,
                    kind: MarkerKind::Payphone,
                    label: "Payphone".into(),
                    detail,
                });
            }
        }
    }

    // 7. Player (always drawn last / on top).
    let (px, py) = player_block_pos(world);
    let (angle_256, in_car) = match &world.driven {
        Some(d) => (d.veh.angle(), true),
        None => (world.player.angle, false),
    };
    let heading_rad = (angle_256 as f32) * std::f32::consts::TAU / 256.0;
    out.push(MapMarker {
        bx: px,
        by: py,
        kind: MarkerKind::Player {
            heading_rad,
            in_car,
        },
        label: if in_car {
            "Player (Driving)".into()
        } else {
            "Player (On Foot)".into()
        },
        detail: district_at(cmp, px as usize, py as usize).map(|s| s.to_uppercase()),
    });

    out
}

/// Draw a crisp black-outlined icon badge for a map marker.
fn draw_marker_icon(
    painter: &egui::Painter,
    center: Pos2,
    kind: MarkerKind,
    time: f32,
    scale: f32,
) {
    let black = Color32::BLACK;
    match kind {
        MarkerKind::Player { heading_rad, .. } => {
            let pulse = 0.5 + 0.5 * (time * 4.5).sin();
            let ring_r = (11.0 + pulse * 4.0) * scale;
            painter.circle_stroke(
                center,
                ring_r,
                Stroke::new(
                    2.0 * scale,
                    Color32::from_rgba_unmultiplied(
                        255,
                        224,
                        96,
                        (180.0 * (1.0 - pulse * 0.5)) as u8,
                    ),
                ),
            );
            // Directional arrow chevron pointing along heading_rad (0 = north / -Y).
            let (s, c) = heading_rad.sin_cos();
            let rot = |dx: f32, dy: f32| {
                pos2(
                    center.x + (dx * c - dy * s) * scale,
                    center.y + (dx * s + dy * c) * scale,
                )
            };
            let pts = vec![rot(0.0, -9.5), rot(7.0, 7.5), rot(0.0, 3.5), rot(-7.0, 7.5)];
            painter.add(egui::Shape::convex_polygon(
                pts,
                Color32::from_rgb(255, 232, 82),
                Stroke::new(2.0 * scale, black),
            ));
        }
        MarkerKind::MissionObjective => {
            let pulse = 0.5 + 0.5 * (time * 6.0).sin();
            let r = (8.5 + pulse * 3.5) * scale;
            painter.circle_stroke(center, r + 2.0 * scale, Stroke::new(2.5 * scale, black));
            painter.circle_stroke(center, r, Stroke::new(2.2 * scale, GTA_GOLD));
            painter.circle_filled(center, 4.5 * scale, Color32::from_rgb(235, 58, 48));
            painter.circle_stroke(center, 4.5 * scale, Stroke::new(1.5 * scale, black));
        }
        MarkerKind::Payphone => {
            let pulse = 0.5 + 0.5 * (time * 4.5).sin();
            let ring_r = (9.2 + pulse * 2.8) * scale;
            painter.circle_stroke(
                center,
                ring_r,
                Stroke::new(
                    1.8 * scale,
                    Color32::from_rgba_unmultiplied(
                        56,
                        214,
                        118,
                        (185.0 * (1.0 - pulse * 0.45)) as u8,
                    ),
                ),
            );
            let r = 7.5 * scale;
            painter.circle_filled(center, r, Color32::from_rgb(44, 192, 104));
            painter.circle_stroke(center, r, Stroke::new(2.0 * scale, black));
            // Classic telephone handset silhouette.
            let left_cap = center + vec2(-3.2 * scale, 1.2 * scale);
            let right_cap = center + vec2(3.2 * scale, 1.2 * scale);
            painter.circle_filled(left_cap, 1.6 * scale, Color32::WHITE);
            painter.circle_filled(right_cap, 1.6 * scale, Color32::WHITE);
            let arch = [
                center + vec2(-3.2 * scale, 0.4 * scale),
                center + vec2(-1.5 * scale, -2.0 * scale),
                center + vec2(1.5 * scale, -2.0 * scale),
                center + vec2(3.2 * scale, 0.4 * scale),
            ];
            let arch_stroke = Stroke::new(1.9 * scale, Color32::WHITE);
            for pair in arch.windows(2) {
                painter.line_segment([pair[0], pair[1]], arch_stroke);
            }
        }
        MarkerKind::SprayShop => {
            let r = 8.0 * scale;
            painter.circle_filled(center, r, Color32::from_rgb(42, 184, 236));
            painter.circle_stroke(center, r, Stroke::new(2.0 * scale, black));
            // Miniature spray can silhouette.
            let body =
                Rect::from_center_size(center + vec2(0.0, 1.5 * scale), vec2(5.5, 7.5) * scale);
            painter.rect_filled(body, CornerRadius::same(1), Color32::WHITE);
            let cap =
                Rect::from_center_size(center + vec2(0.0, -3.5 * scale), vec2(3.0, 2.2) * scale);
            painter.rect_filled(cap, CornerRadius::ZERO, Color32::from_rgb(255, 224, 96));
        }
        MarkerKind::BombShop => {
            let r = 8.0 * scale;
            painter.circle_filled(center, r, Color32::from_rgb(228, 68, 48));
            painter.circle_stroke(center, r, Stroke::new(2.0 * scale, black));
            // Classic round bomb + spark.
            painter.circle_filled(center + vec2(0.0, 1.2 * scale), 4.0 * scale, black);
            painter.line_segment(
                [
                    center + vec2(1.5 * scale, -2.5 * scale),
                    center + vec2(4.2 * scale, -5.0 * scale),
                ],
                Stroke::new(1.6 * scale, Color32::from_rgb(255, 224, 96)),
            );
            painter.circle_filled(
                center + vec2(4.4 * scale, -5.2 * scale),
                1.8 * scale,
                Color32::from_rgb(255, 240, 120),
            );
        }
        MarkerKind::Crane => {
            let half = 6.8 * scale;
            let rect = Rect::from_center_size(center, vec2(half * 2.0, half * 2.0));
            painter.rect_filled(rect, CornerRadius::same(2), Color32::from_rgb(232, 184, 42));
            painter.rect_stroke(
                rect,
                CornerRadius::same(2),
                Stroke::new(1.8 * scale, black),
                StrokeKind::Inside,
            );
            painter.text(
                center,
                Align2::CENTER_CENTER,
                "C",
                FontId::proportional(10.0 * scale),
                black,
            );
        }
        MarkerKind::Police => {
            let r = 6.8 * scale;
            painter.circle_filled(center, r, Color32::from_rgb(48, 102, 224));
            painter.circle_stroke(center, r, Stroke::new(1.8 * scale, black));
            painter.text(
                center,
                Align2::CENTER_CENTER,
                "P",
                FontId::proportional(9.5 * scale),
                Color32::WHITE,
            );
        }
        MarkerKind::Hospital => {
            let r = 6.8 * scale;
            painter.circle_filled(center, r, Color32::WHITE);
            painter.circle_stroke(center, r, Stroke::new(1.8 * scale, black));
            let red = Color32::from_rgb(220, 38, 38);
            painter.line_segment(
                [
                    center + vec2(-3.5 * scale, 0.0),
                    center + vec2(3.5 * scale, 0.0),
                ],
                Stroke::new(2.2 * scale, red),
            );
            painter.line_segment(
                [
                    center + vec2(0.0, -3.5 * scale),
                    center + vec2(0.0, 3.5 * scale),
                ],
                Stroke::new(2.2 * scale, red),
            );
        }
        MarkerKind::FireStation => {
            let r = 6.8 * scale;
            painter.circle_filled(center, r, Color32::from_rgb(232, 114, 34));
            painter.circle_stroke(center, r, Stroke::new(1.8 * scale, black));
            painter.text(
                center,
                Align2::CENTER_CENTER,
                "F",
                FontId::proportional(9.5 * scale),
                Color32::WHITE,
            );
        }
    }
}

/// Build a `1024×1024` (4×4 px/block) top-down satellite `ColorImage` from the
/// level's actual lid tiles and style palettes, with subtle rooftop height
/// shading and building drop-edges.
///
/// Each unique `(lid, remap, flat)` tile is downsampled to `4×4` once and
/// cached, avoiding millions of redundant atlas/palette lookups.
pub fn generate_city_image(cmp: &Cmp, style: &Style, tables: &StyleTables) -> ColorImage {
    let mut heights = vec![0u8; MAP_DIM * MAP_DIM];

    // Pass 1: find the top visible layer per (bx, by) column.
    for by in 0..MAP_DIM {
        for bx in 0..MAP_DIM {
            let mut top_z = 0usize;
            for z in (0..MAP_LAYERS).rev() {
                if let Some(b) = cmp.block(bx, by, z)
                    && b.face(Face::Lid) != 0
                {
                    top_z = z;
                    break;
                }
            }
            heights[by * MAP_DIM + bx] = top_z as u8;
        }
    }

    // Cache of 4×4 RGBA stamps indexed by `((lid * 4 + remap) * 2 + flat)`.
    // Alpha = 0 marks a transparent quadrant on a flat block so we fall through.
    type Stamp = [[[u8; 4]; BLOCK_SAMPLES]; BLOCK_SAMPLES];
    let cache_len = style.lid_tiles.max(1) * 8;
    let mut stamps: Vec<Option<Stamp>> = vec![None; cache_len];
    let step = TILE_DIM / BLOCK_SAMPLES; // 16

    let mut get_stamp = |lid: usize, remap: usize, flat: bool| -> Option<Stamp> {
        let key = (lid * 4 + remap) * 2 + usize::from(flat);
        if key >= stamps.len() {
            return None;
        }
        if stamps[key].is_none() {
            let tile = style.tile_linear(TileKind::Lid, lid)?;
            let (ax, ay) = ppc_render::style_tables::atlas_origin(tile);
            let pal = &tables.palettes[tables.tile_palettes[tile][remap] as usize];
            let mut stamp: Stamp = [[[0; 4]; BLOCK_SAMPLES]; BLOCK_SAMPLES];
            for (sy, row) in stamp.iter_mut().enumerate() {
                for (sx, cell) in row.iter_mut().enumerate() {
                    let mut sum = [0u32; 3];
                    let mut count = 0u32;
                    for oy in [step / 4, (step * 3) / 4] {
                        let atlas_row =
                            (ay + sy * step + oy) * ppc_render::style_tables::ATLAS_WIDTH + ax;
                        for ox in [step / 4, (step * 3) / 4] {
                            let idx = tables.atlas[atlas_row + sx * step + ox];
                            if flat && idx == 0 {
                                continue;
                            }
                            let rgba = pal[usize::from(idx)];
                            sum[0] += u32::from(rgba[0]);
                            sum[1] += u32::from(rgba[1]);
                            sum[2] += u32::from(rgba[2]);
                            count += 1;
                        }
                    }
                    if let Some(n) = std::num::NonZeroU32::new(count) {
                        *cell = [
                            (sum[0] / n) as u8,
                            (sum[1] / n) as u8,
                            (sum[2] / n) as u8,
                            255,
                        ];
                    }
                }
            }
            stamps[key] = Some(stamp);
        }
        stamps[key]
    };

    // Pass 2: composite each block's 4×4 stamp with rotation, height shading,
    // and south/east drop-edges.
    let mut pixels = vec![Color32::from_rgb(10, 14, 22); MAP_TEX_DIM * MAP_TEX_DIM];

    for by in 0..MAP_DIM {
        for bx in 0..MAP_DIM {
            let top_z = heights[by * MAP_DIM + bx] as usize;
            let east_lower = bx + 1 < MAP_DIM && (heights[by * MAP_DIM + bx + 1] as usize) < top_z;
            let south_lower =
                by + 1 < MAP_DIM && (heights[(by + 1) * MAP_DIM + bx] as usize) < top_z;

            let shade = match top_z {
                0 => 0.88_f32,
                1 => 0.94,
                2 => 1.00,
                3 => 1.05,
                4 => 1.09,
                _ => 1.13,
            };

            let top_block = cmp.block(bx, by, top_z).copied();
            let fallback = fallback_ground_rgb(top_block);

            // Fast path: non-flat top block with a valid lid tile (99% of blocks).
            let mut block_rgb = [[fallback; BLOCK_SAMPLES]; BLOCK_SAMPLES];
            let mut resolved = [[false; BLOCK_SAMPLES]; BLOCK_SAMPLES];
            let mut remaining = BLOCK_SAMPLES * BLOCK_SAMPLES;

            for z in (0..=top_z).rev() {
                if remaining == 0 {
                    break;
                }
                let Some(b) = cmp.block(bx, by, z) else {
                    continue;
                };
                let lid = b.face(Face::Lid) as usize;
                if lid == 0 {
                    continue;
                }
                let remap = (b.remap() as usize).min(3);
                let rot = b.lid_rotation() & 3;
                let flat = b.is_flat();
                let Some(stamp) = get_stamp(lid, remap, flat) else {
                    continue;
                };
                for sy in 0..BLOCK_SAMPLES {
                    for sx in 0..BLOCK_SAMPLES {
                        if resolved[sy][sx] {
                            continue;
                        }
                        let (u, v) = rotate_stamp_uv(sx, sy, rot);
                        let px = stamp[v][u];
                        if px[3] != 0 {
                            block_rgb[sy][sx] = [px[0], px[1], px[2]];
                            resolved[sy][sx] = true;
                            remaining -= 1;
                        }
                    }
                }
            }

            let base_px = bx * BLOCK_SAMPLES;
            let base_py = by * BLOCK_SAMPLES;
            for (sy, row) in block_rgb.iter().enumerate() {
                let py_off = (base_py + sy) * MAP_TEX_DIM + base_px;
                let south_edge = south_lower && sy == BLOCK_SAMPLES - 1;
                for (sx, rgb) in row.iter().enumerate() {
                    let edge_dark = if south_edge || (east_lower && sx == BLOCK_SAMPLES - 1) {
                        0.62
                    } else {
                        1.0
                    };
                    let m = shade * edge_dark;
                    let r = (f32::from(rgb[0]) * m).clamp(0.0, 255.0) as u8;
                    let g = (f32::from(rgb[1]) * m).clamp(0.0, 255.0) as u8;
                    let b = (f32::from(rgb[2]) * m).clamp(0.0, 255.0) as u8;
                    pixels[py_off + sx] = Color32::from_rgb(r, g, b);
                }
            }
        }
    }

    ColorImage::new([MAP_TEX_DIM, MAP_TEX_DIM], pixels)
}

fn rotate_stamp_uv(x: usize, y: usize, rot: u8) -> (usize, usize) {
    let max = BLOCK_SAMPLES - 1;
    match rot & 3 {
        0 => (x, y),
        1 => (y, max - x),
        2 => (max - x, max - y),
        _ => (max - y, x),
    }
}

fn fallback_ground_rgb(block: Option<ppc_formats::cmp::Block>) -> [u8; 3] {
    match block.map(|b| b.ground_type()) {
        Some(GroundType::Water) => [18, 42, 74],
        Some(GroundType::Road) => [54, 56, 62],
        Some(GroundType::Pavement) => [92, 92, 96],
        Some(GroundType::Field) => [44, 78, 42],
        Some(GroundType::Building) => [116, 108, 100],
        _ => [14, 18, 26],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ppc_formats::cmp::{Block, CmpBuilder};
    use ppc_sim::map::{SimMap, WallTiles};
    use ppc_sim::view::SimView;
    use ppc_sim::world::{BombShop, SprayShop, Start};

    #[test]
    fn cursor_anchored_zoom_keeps_world_point_under_cursor() {
        let mut map = MapScreen::new();
        map.center = vec2(120.0, 90.0);
        map.zoom = 6.0;
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let cursor = pos2(550.0, 210.0);

        let before = map.screen_to_block(cursor, rect);
        map.zoom_around(1.5, cursor, rect);
        let after = map.screen_to_block(cursor, rect);

        assert!(
            (before.x - after.x).abs() < 1e-3,
            "x drifted: {before:?} vs {after:?}"
        );
        assert!(
            (before.y - after.y).abs() < 1e-3,
            "y drifted: {before:?} vs {after:?}"
        );
    }

    #[test]
    fn zoom_clamps_to_min_and_max_bounds() {
        let mut map = MapScreen::new();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(512.0, 512.0));
        map.zoom = 4.0;
        map.zoom_around(0.001, rect.center(), rect);
        assert!((map.zoom - MapScreen::min_zoom(rect)).abs() < 1e-4);

        map.zoom_around(1000.0, rect.center(), rect);
        assert!((map.zoom - MAX_ZOOM_PX_PER_BLOCK).abs() < 1e-4);
    }

    #[test]
    fn collect_markers_includes_player_and_shops() {
        let mut b = CmpBuilder::new(1);
        b.set(
            10,
            10,
            1,
            Block {
                faces: [0, 0, 0, 0, 1],
                ..Block::default()
            },
        );
        let cmp = Cmp::parse(&b.build()).unwrap();
        let start = Start {
            bx: 10,
            by: 10,
            angle: Some(0),
        };
        let mut world = World::with_map_cars(
            SimMap::new(cmp, WallTiles::gta(1)),
            Vec::new(),
            SimView::GAME,
            start,
            false,
        );
        world.sprays.push(SprayShop {
            line: 1,
            bx: 20,
            by: 25,
            color: 0,
            used: false,
        });
        world.bombshops.push(BombShop {
            line: 2,
            bx: 40,
            by: 45,
            used: false,
        });

        let markers = collect_markers(&world, true);
        assert!(
            markers
                .iter()
                .any(|m| matches!(m.kind, MarkerKind::Player { .. }))
        );
        assert!(
            markers
                .iter()
                .any(|m| matches!(m.kind, MarkerKind::SprayShop) && m.bx == 20.5)
        );
        assert!(
            markers
                .iter()
                .any(|m| matches!(m.kind, MarkerKind::BombShop) && m.by == 45.5)
        );
    }

    #[test]
    fn collect_markers_shows_payphones_only_when_no_mission_arrow_is_active() {
        use ppc_sim::mission::vm::{Arrow, Follows};

        let mut b = CmpBuilder::new(1);
        b.set(
            10,
            10,
            1,
            Block {
                faces: [0, 0, 0, 0, 1],
                ..Block::default()
            },
        );
        let cmp = Cmp::parse(&b.build()).unwrap();
        let section = ppc_formats::mission::parse(
            b"[202]\nTest, 22, miami.cmp, 0,\n100 1 1 1 1 0\n\
              4 1 (144,116,4) TELEPHONE 0 256\n\
              5 1 (145,116,4) TELEPHONE 0 256\n\
              174 1 (144,117,4) MPHONES 110 2\n\
              -1\n\
              0 DONOWT 0 0 0 0 0\n\
              110 MPHONE 4 120 2 30 0\n\
              -1\n",
        )
        .unwrap();
        let start = Start {
            bx: 10,
            by: 10,
            angle: Some(0),
        };
        let mut world = World::with_map_cars(
            SimMap::new(cmp, WallTiles::gta(1)),
            Vec::new(),
            SimView::GAME,
            start,
            false,
        );
        world.load_section(&section[0]);
        world.start_mission();

        let markers = collect_markers(&world, false);
        let payphone = markers
            .iter()
            .find(|m| matches!(m.kind, MarkerKind::Payphone))
            .expect("payphone marker should appear when no mission arrow is active");
        assert_eq!((payphone.bx, payphone.by), (144.5, 117.5));
        assert!(
            payphone
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("2 missions")),
            "unexpected detail: {:?}",
            payphone.detail
        );

        let vm = world.mission.as_mut().unwrap();
        vm.arrow = Some(Arrow {
            follows: Follows::Point,
            target: [50 << 22, 60 << 22, 0],
            ease: 0,
            at: None,
            from: (0, 0),
        });
        let with_arrow = collect_markers(&world, false);
        assert!(
            with_arrow
                .iter()
                .any(|m| matches!(m.kind, MarkerKind::MissionObjective))
        );
        assert!(
            !with_arrow
                .iter()
                .any(|m| matches!(m.kind, MarkerKind::Payphone))
        );

        let vm = world.mission.as_mut().unwrap();
        vm.arrow = None;
        vm.red_arrow = Some(Arrow {
            follows: Follows::Point,
            target: [50 << 22, 60 << 22, 0],
            ease: 0,
            at: None,
            from: (0, 0),
        });
        let with_red_arrow = collect_markers(&world, false);
        assert!(
            !with_red_arrow
                .iter()
                .any(|m| matches!(m.kind, MarkerKind::Payphone))
        );
    }
}
