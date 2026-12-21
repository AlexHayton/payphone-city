//! DOS front-end art drawn in the original 640 × 480 coordinate space.
use egui::{
    Align, Color32, ColorImage, CornerRadius, Rect, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2, pos2, vec2,
};
use ppc_assets::{AssetSource, Dataset};
use ppc_formats::{fon::Font, screen};
use std::collections::HashMap;

pub struct Art {
    base_dir: &'static str,
    palette: Option<screen::Palette>,
    fonts: HashMap<String, Font>,
    reflections: HashMap<String, TextureHandle>,
    textures: HashMap<String, Option<TextureHandle>>,
    last_hovered: Option<egui::Id>,
    pending_hover_tick: bool,
}

/// The front end's fonts, `F_<name>.FON`.
const MENU_FONTS: [&str; 7] = ["MHEAD", "MTEXT", "MMISS", "KEY", "CITY1", "CITY3", "CITY4"];

fn read_with_fallback(src: &dyn AssetSource, base_dir: &str, filename: &str) -> Option<Vec<u8>> {
    src.read(&format!("{base_dir}/{filename}"))
        .ok()
        .or_else(|| {
            (base_dir != "GTADATA")
                .then(|| src.read(&format!("GTADATA/{filename}")).ok())
                .flatten()
        })
}

impl Art {
    #[cfg(test)]
    pub fn all_loaded(&self) -> bool {
        self.textures.values().all(Option::is_some)
            && MENU_FONTS.iter().all(|f| self.fonts.contains_key(*f))
    }
    /// Whether the texture or text drawn under `key` has been made.
    #[cfg(test)]
    pub fn loaded(&self, key: &str) -> bool {
        self.textures.get(key).is_some_and(Option::is_some)
    }
    #[cfg(test)]
    pub fn has_font(&self, name: &str) -> bool {
        self.fonts.contains_key(name)
    }
    pub fn take_hover_tick(&mut self) -> bool {
        std::mem::take(&mut self.pending_hover_tick)
    }
    pub fn load(src: &dyn AssetSource, dataset: Dataset) -> Self {
        let base_dir = dataset.base_dir();
        let palette = read_with_fallback(src, base_dir, "F_PAL.RAW")
            .and_then(|b| screen::parse_palette(&b).ok());
        let mut fonts = HashMap::new();
        for name in MENU_FONTS {
            if let Some(f) = read_with_fallback(src, base_dir, &format!("F_{name}.FON"))
                .and_then(|b| Font::parse(&b).ok())
            {
                fonts.insert(name.into(), f);
            }
        }
        // The cut-scenes' subtitles.
        if let Some(f) =
            read_with_fallback(src, base_dir, "CUTTEXT.FON").and_then(|b| Font::parse(&b).ok())
        {
            fonts.insert("CUTTEXT".into(), f);
        }
        Self {
            base_dir,
            palette,
            fonts,
            reflections: HashMap::new(),
            textures: HashMap::new(),
            last_hovered: None,
            pending_hover_tick: false,
        }
    }
}

pub struct Canvas<'a> {
    pub ui: &'a Ui,
    art: &'a mut Art,
    src: &'a dyn AssetSource,
    scale: f32,
    origin: egui::Pos2,
    hovered_this_frame: Option<egui::Id>,
    hover_ticked: bool,
}

impl Drop for Canvas<'_> {
    fn drop(&mut self) {
        self.art.last_hovered = self.hovered_this_frame;
        if self.hover_ticked {
            self.art.pending_hover_tick = true;
        }
    }
}

impl<'a> Canvas<'a> {
    pub fn new(ui: &'a Ui, art: &'a mut Art, src: &'a dyn AssetSource) -> Self {
        Self::with_backdrop(ui, art, src, Color32::BLACK)
    }
    pub fn new_overlay(ui: &'a Ui, art: &'a mut Art, src: &'a dyn AssetSource) -> Self {
        Self::with_backdrop(ui, art, src, Color32::from_black_alpha(188))
    }
    fn with_backdrop(
        ui: &'a Ui,
        art: &'a mut Art,
        src: &'a dyn AssetSource,
        backdrop: Color32,
    ) -> Self {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0., backdrop);
        let scale = (area.width() / 640.).min(area.height() / 480.);
        Self {
            ui,
            art,
            src,
            scale,
            origin: area.center() - vec2(320., 240.) * scale,
            hovered_this_frame: None,
            hover_ticked: false,
        }
    }
    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(
            self.origin + vec2(x, y) * self.scale,
            vec2(w, h) * self.scale,
        )
    }
    fn paint(&self, id: egui::TextureId, rect: Rect) {
        self.ui.painter().image(
            id,
            rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
    }
    pub fn background(&mut self, logo: &str, lower: &str) {
        let area = self.ui.max_rect();
        let menu = self.rect(0., 0., 640., 480.);
        let top = self
            .load_picture(logo, false)
            .or_else(|| {
                logo.starts_with("F_LOGOE")
                    .then(|| self.load_picture("F_LOGOE0", false))
                    .flatten()
            })
            .or_else(|| self.load_picture("F_LOGO0", false));
        let bottom = self.load_picture(lower, true);

        if menu.is_positive()
            && !menu.contains_rect(area)
            && let Some(reflection) = self.art.reflections.get(lower)
        {
            // Only the lower panel contains scenery throughout. Align the
            // reflection with it and mirror its top edge beside the title.
            let scenery = self.rect(0., 168., 640., 312.);
            let uv = Rect::from_min_max(
                menu_normalized(area.min, scenery),
                menu_normalized(area.max, scenery),
            );
            self.ui
                .painter()
                .image(reflection.id(), area, uv, Color32::WHITE);
        }
        for (picture, y) in [(top, 0.), (bottom, 168.)] {
            if let Some((id, [w, h])) = picture {
                self.paint(id, self.rect(0., y, w as f32, h as f32));
            }
        }
    }
    pub fn picture(&mut self, stem: &str, x: f32, y: f32) {
        if let Some((id, [w, h])) = self.load_picture(stem, false) {
            self.paint(id, self.rect(x, y, w as f32, h as f32));
        }
    }
    /// A cut-scene's 640 × 480 still (`CUTn`): the `.RAT` through its own
    /// `CUTn.ACT`, as GTA8 shows it, or else the 24-bit `.RAW`.
    pub fn still(&mut self, stem: &str) {
        let base = self.art.base_dir;
        let key = format!("still/{stem}");
        let src = self.src;
        let t = self.art.textures.entry(key.clone()).or_insert_with(|| {
            let read = |ext: &str| src.read(&format!("{base}/{stem}.{ext}")).ok();
            let indexed = read("ACT")
                .and_then(|b| screen::parse_palette(&b).ok())
                .zip(read("RAT"))
                .and_then(|(pal, bytes)| {
                    let img = screen::parse_rat(&bytes, stem).ok()?;
                    let pixels = img
                        .pixels
                        .iter()
                        .map(|&v| {
                            let [r, g, b] = pal[usize::from(v)].map(|c| (c & 0xfc) | (c >> 6));
                            Color32::from_rgb(r, g, b)
                        })
                        .collect();
                    Some(ColorImage::new([img.width, img.height], pixels))
                });
            let img = indexed.or_else(|| {
                let img = screen::parse_raw(&read("RAW")?, stem).ok()?;
                let rgb: Vec<u8> = img.pixels.concat();
                Some(ColorImage::from_rgb([img.width, img.height], &rgb))
            })?;
            Some(self.ui.ctx().load_texture(key, img, TextureOptions::LINEAR))
        });
        if let Some(t) = t.as_ref().map(|t| (t.id(), t.size())) {
            let (id, [w, h]) = t;
            self.paint(id, self.rect(0., 0., w as f32, h as f32));
        }
    }
    /// Glyph `glyph` of a cut-scene overlay, `GTADATA/{font}T.FON` (the
    /// variant with a transparent ground, the one GTA8 draws), with its top
    /// left at (`x`, `y`) of the still. The font's palette goes through the
    /// VGA DAC as the still's does, so the two meet without a seam.
    pub fn cut_overlay(&mut self, font: &str, glyph: usize, x: f32, y: f32) {
        let key = format!("overlay/{font}/{glyph}");
        if !self.art.textures.contains_key(&key) {
            let f = self
                .src
                .read(&format!("{}/{font}T.FON", self.art.base_dir))
                .ok()
                .and_then(|b| Font::parse(&b).ok());
            let count = f.as_ref().map_or(0, |f| f.glyphs.len()).max(glyph + 1);
            for k in 0..count {
                let image = f.as_ref().and_then(|f| {
                    let g = f.glyphs.get(k)?;
                    let [w, h] = [usize::from(g.width), usize::from(f.height)];
                    let pixels = g
                        .pixels
                        .iter()
                        .map(|&v| match v {
                            0 => Color32::TRANSPARENT,
                            v => {
                                let [r, g, b] =
                                    f.palette[usize::from(v)].map(|c| (c & 0xfc) | (c >> 6));
                                Color32::from_rgb(r, g, b)
                            }
                        })
                        .collect();
                    Some(ColorImage::new([w, h], pixels))
                });
                let name = format!("overlay/{font}/{k}");
                let t = image.map(|i| self.ui.ctx().load_texture(&name, i, TextureOptions::LINEAR));
                self.art.textures.insert(name, t);
            }
        }
        if let Some((id, [w, h])) = self.art.textures[&key].as_ref().map(|t| (t.id(), t.size())) {
            self.paint(id, self.rect(x, y, w as f32, h as f32));
        }
    }
    pub fn picture_bottom_left(&mut self, stem: &str, x: f32, margin_bottom: f32) {
        if let Some((id, [w, h])) = self.load_picture(stem, false) {
            let y = 480. - h as f32 - margin_bottom;
            self.paint(id, self.rect(x, y, w as f32, h as f32));
        }
    }
    pub fn picture_bottom_right(&mut self, stem: &str, margin_right: f32, margin_bottom: f32) {
        if let Some((id, [w, h])) = self.load_picture(stem, false) {
            let x = 640. - w as f32 - margin_right;
            let y = 480. - h as f32 - margin_bottom;
            self.paint(id, self.rect(x, y, w as f32, h as f32));
        }
    }
    fn load_picture(
        &mut self,
        stem: &str,
        backdrop: bool,
    ) -> Option<(egui::TextureId, [usize; 2])> {
        let base_dir = self.art.base_dir;
        let t = self.art.textures.entry(stem.into()).or_insert_with(|| {
            // GTA8 blits indexed RATs through the VGA DAC. Old browser caches
            // containing only the RGB masters can still draw those pictures.
            let indexed = self.art.palette.as_ref().and_then(|pal| {
                let bytes = read_with_fallback(self.src, base_dir, &format!("{stem}.RAT"))?;
                let img = screen::parse_rat(&bytes, stem).ok()?;
                let pixels = img
                    .pixels
                    .iter()
                    .map(|&v| {
                        let [r, g, b] = pal[usize::from(v)].map(|c| (c & 0xfc) | (c >> 6));
                        Color32::from_rgb(r, g, b)
                    })
                    .collect();
                Some(ColorImage::new([img.width, img.height], pixels))
            });
            let img = indexed.or_else(|| {
                let b = read_with_fallback(self.src, base_dir, &format!("{stem}.RAW"))?;
                let (w, h) = screen::screen_size(stem, b.len() / 3)?;
                (b.len() == w * h * 3).then(|| ColorImage::from_rgb([w, h], &b))
            })?;
            if backdrop {
                let reflection = self.ui.ctx().load_texture(
                    "menu scenery reflection",
                    softened_tile(&img),
                    TextureOptions::LINEAR_MIRRORED_REPEAT,
                );
                self.art.reflections.insert(stem.into(), reflection);
            }
            Some(
                self.ui
                    .ctx()
                    .load_texture(stem, img, TextureOptions::NEAREST),
            )
        });
        t.as_ref().map(|t| (t.id(), t.size()))
    }
    fn prepare_text(&mut self, font: &str, text: &str) -> Option<(egui::TextureId, Vec2)> {
        let key = format!("{font}/{text}");
        let texture = self.art.textures.entry(key.clone()).or_insert_with(|| {
            let f = self.art.fonts.get(font)?;
            let glyphs: Vec<_> = text
                .chars()
                .map(|c| u8::try_from(c).ok().and_then(|c| f.glyph(c)))
                .collect();
            // The DOS menu advances a space by one ordinary letter (10
            // pixels in F_MTEXT, 6 in F_MMISS).
            let space = f.glyph(b'a').map_or(4, |g| usize::from(g.width));
            let width: usize = glyphs
                .iter()
                .map(|g| g.map_or(space, |g| usize::from(g.width)))
                .sum();
            let height = usize::from(f.height);
            if width == 0 || width > 4096 || height == 0 {
                return None;
            }
            let mut img = ColorImage::filled([width, height], Color32::TRANSPARENT);
            let mut dx = 0;
            for g in glyphs {
                let Some(g) = g else {
                    dx += space;
                    continue;
                };
                let w = usize::from(g.width);
                for (i, &v) in g.pixels.iter().enumerate().filter(|(_, v)| **v != 0) {
                    let [r, g, b] = f.palette[usize::from(v)];
                    img[(dx + i % w, i / w)] = Color32::from_rgb(r, g, b);
                }
                dx += w;
            }
            Some(
                self.ui
                    .ctx()
                    .load_texture(key, img, TextureOptions::NEAREST),
            )
        });
        texture.as_ref().map(|t| (t.id(), t.size_vec2()))
    }
    pub fn text(&mut self, font: &str, text: &str, x: f32, y: f32, align: Align) -> Rect {
        if let Some((id, Vec2 { x: w, y: h })) = self.prepare_text(font, text) {
            let rect = self.rect(x - w * align.to_factor(), y, w, h);
            self.paint(id, rect);
            rect
        } else {
            let size = match font {
                "MHEAD" => 32.,
                "MMISS" => 12.,
                _ => 21.,
            };
            self.ui.painter().text(
                self.rect(x, y, 0., 0.).min,
                egui::Align2([align, Align::Min]),
                text,
                egui::FontId::proportional(size * self.scale),
                Color32::GOLD,
            )
        }
    }
    pub fn action(
        &mut self,
        font: &str,
        text: &str,
        x: f32,
        y: f32,
        align: Align,
    ) -> egui::Response {
        let prepared = self.prepare_text(font, text);
        let (rect, fallback_galley) = if let Some((_, Vec2 { x: w, y: h })) = prepared {
            (self.rect(x - w * align.to_factor(), y, w, h), None)
        } else {
            let size = match font {
                "MHEAD" => 32.,
                "MMISS" => 12.,
                _ => 21.,
            };
            let galley = self.ui.painter().layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(size * self.scale),
                Color32::GOLD,
            );
            let anchor = self.rect(x, y, 0., 0.).min;
            let min = pos2(anchor.x - galley.size().x * align.to_factor(), anchor.y);
            (Rect::from_min_size(min, galley.size()), Some(galley))
        };
        let hit_rect = rect.expand2(vec2(8.0, 3.0) * self.scale);
        let id = self
            .ui
            .scope_id()
            .with((font, align as u8, x as i32, y as i32));
        let resp = self
            .ui
            .interact(hit_rect, id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let hovered = resp.hovered();
        if hovered {
            self.hovered_this_frame = Some(id);
            let pointer_moved = self.ui.input(|i| i.pointer.delta().length_sq() > 0.0);
            if self.art.last_hovered != Some(id) && pointer_moved {
                self.hover_ticked = true;
            }
            let painter = self.ui.painter();
            let gold = Color32::from_rgb(255, 214, 96);
            // Soft outer gold halo.
            painter.rect_filled(
                hit_rect.expand(2.5 * self.scale),
                CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(242, 193, 78, 42),
            );
            // Dark-tinted plate with crisp gold border.
            painter.rect(
                hit_rect,
                CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(26, 20, 8, 185),
                Stroke::new((1.8 * self.scale).max(1.5), gold),
                StrokeKind::Inside,
            );
            // Bright left accent bar + subtle top sheen.
            let bar_w = (3.5 * self.scale).max(2.5);
            let left_bar =
                Rect::from_min_max(hit_rect.min, pos2(hit_rect.min.x + bar_w, hit_rect.max.y));
            painter.rect_filled(
                left_bar,
                CornerRadius::same(2),
                Color32::from_rgb(255, 232, 138),
            );
            painter.line_segment(
                [
                    pos2(hit_rect.min.x + bar_w, hit_rect.min.y + 1.5),
                    pos2(hit_rect.max.x - 2.0, hit_rect.min.y + 1.5),
                ],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 246, 204, 110)),
            );
        }
        let draw_rect = if hovered {
            rect.translate(vec2(0.0, -self.scale))
        } else {
            rect
        };
        if let Some((tex_id, _)) = prepared {
            if hovered {
                self.ui.painter().image(
                    tex_id,
                    draw_rect.translate(vec2(1.5, 2.0) * self.scale),
                    Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                    Color32::from_black_alpha(165),
                );
            }
            self.paint(tex_id, draw_rect);
        } else if let Some(galley) = fallback_galley {
            let color = if hovered {
                Color32::from_rgb(255, 248, 210)
            } else {
                Color32::GOLD
            };
            self.ui.painter().galley(draw_rect.min, galley, color);
        }
        resp
    }
    pub fn icon(&mut self, font: &str, frame: usize, x: f32, y: f32) {
        let count = self.art.fonts.get(font).map_or(0, |f| f.glyphs.len());
        if count > 0 {
            let ch = (b'!' + (frame % count) as u8) as char;
            self.text(font, &ch.to_string(), x, y, Align::Min);
        } else if font == "KEY" {
            self.text("MTEXT", ">", x + 52., y + 20., Align::Min);
        }
    }
}

fn menu_normalized(point: egui::Pos2, menu: Rect) -> egui::Pos2 {
    ((point - menu.min) / menu.size()).to_pos2()
}

// Average 8 × 8 source pixels per texel. Linear sampling of this small
// backdrop softens the DOS dithering while retaining the edge colors.
fn softened_tile(image: &ColorImage) -> ColorImage {
    let size = [image.width() / 8, image.height() / 8];
    let mut tile = ColorImage::filled(size, Color32::BLACK);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let mut rgb = [0u32; 3];
            for row in y * 8..y * 8 + 8 {
                let start = row * image.width() + x * 8;
                for pixel in &image.pixels[start..start + 8] {
                    rgb[0] += u32::from(pixel.r());
                    rgb[1] += u32::from(pixel.g());
                    rgb[2] += u32::from(pixel.b());
                }
            }
            let [r, g, b] = rgb.map(|sum| (sum / 64) as u8);
            tile[(x, y)] = Color32::from_rgb(r, g, b);
        }
    }
    tile
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflection_covers_wide_and_tall_windows() {
        let mut src = ppc_assets::MemSource::new();
        src.insert("GTADATA/F_LOGO0.RAW", vec![32; 640 * 168 * 3]);
        src.insert("GTADATA/F_LOWER0.RAW", vec![96; 640 * 312 * 3]);
        let mut art = Art::load(&src, Dataset::Gta);
        let ctx = egui::Context::default();
        for (size, uv_min) in [
            (vec2(1280., 480.), pos2(-0.5, -168. / 312.)),
            (vec2(640., 960.), pos2(0., -408. / 312.)),
        ] {
            let area = Rect::from_min_size(egui::Pos2::ZERO, size);
            let input = egui::RawInput {
                screen_rect: Some(area),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                Canvas::new(ui, &mut art, &src).background("F_LOGO0", "F_LOWER0");
            });
            let id = art.reflections["F_LOWER0"].id();
            if let Some(deltas) = output.textures_delta.set.get(&id) {
                let egui::ImageData::Color(image) = &deltas[0].image;
                assert!(
                    image
                        .pixels
                        .iter()
                        .all(|&pixel| pixel == Color32::from_gray(96))
                );
            }
            output.textures_delta.clear();
            let mesh = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == id => Some(mesh),
                    _ => None,
                })
                .unwrap();
            assert_eq!(mesh.calc_bounds(), area);
            assert_eq!(mesh.vertices[0].uv, uv_min);
        }
    }

    #[test]
    fn hover_ticks_once_per_entered_action() {
        let src = ppc_assets::MemSource::new();
        let mut art = Art::load(&src, Dataset::Gta);
        let ctx = egui::Context::default();
        let area = Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 480.));

        let mut step = |pointer: Option<egui::Pos2>| -> bool {
            let events = pointer
                .map(|p| vec![egui::Event::PointerMoved(p)])
                .unwrap_or_default();
            let input = egui::RawInput {
                screen_rect: Some(area),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let mut c = Canvas::new(ui, &mut art, &src);
                c.action("MHEAD", "Play", 196., 216., Align::Min);
                c.action("MHEAD", "Options", 196., 256., Align::Min);
            });
            output.textures_delta.clear();
            art.take_hover_tick()
        };

        // Prime pointer away from menu items.
        assert!(!step(Some(pos2(10., 10.))));
        // Moving onto "Play" triggers one tick.
        assert!(step(Some(pos2(210., 228.))));
        // Staying on "Play" does not re-trigger.
        assert!(!step(Some(pos2(212., 228.))));
        // Moving onto "Options" triggers a new tick.
        assert!(step(Some(pos2(210., 268.))));
    }

    #[test]
    fn london_prefers_uk_art_and_palette_over_base_gtadata() {
        let mut src = ppc_assets::MemSource::new();
        // Base GTA palette & images (value 1 -> dark gray)
        let mut gta_pal = vec![0u8; 768];
        gta_pal[3..6].copy_from_slice(&[20, 20, 20]);
        src.insert("GTADATA/F_PAL.RAW", gta_pal);
        src.insert("GTADATA/F_LOGO0.RAT", vec![1; 640 * 168]);
        src.insert("GTADATA/F_LOWER0.RAT", vec![1; 640 * 312]);

        // London UK palette & images (value 1 -> crimson)
        let mut uk_pal = vec![0u8; 768];
        uk_pal[3..6].copy_from_slice(&[203, 40, 60]);
        src.insert("GTADATA/UK/F_PAL.RAW", uk_pal);
        src.insert("GTADATA/UK/F_LOGO0.RAT", vec![1; 640 * 168]);
        src.insert("GTADATA/UK/F_LOWER0.RAT", vec![1; 640 * 312]);
        // Fallback-only asset present in GTADATA/ but omitted from GTADATA/UK/
        src.insert("GTADATA/F_BMG.RAW", vec![64; 100 * 50 * 3]);

        let mut art = Art::load(&src, Dataset::London69);
        assert_eq!(art.base_dir, "GTADATA/UK");

        let ctx = egui::Context::default();
        let area = Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 480.));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(area),
                ..Default::default()
            },
            |ui| {
                let mut c = Canvas::new(ui, &mut art, &src);
                c.background("F_LOGO0", "F_LOWER0");
                c.picture_bottom_left("F_BMG", 27., 22.);
            },
        );
        let lower_id = art.reflections["F_LOWER0"].id();
        let all_crimson = output
            .textures_delta
            .set
            .get(&lower_id)
            .map(|deltas| {
                let egui::ImageData::Color(image) = &deltas[0].image;
                image
                    .pixels
                    .iter()
                    .all(|&px| px == Color32::from_rgb(203, 40, 60))
            })
            .unwrap_or(false);
        output.textures_delta.clear();
        assert!(all_crimson);
        assert!(art.textures.get("F_BMG").is_some_and(Option::is_some));
    }
}
