//! The egui debug menu: the frame counter and frame rate, the simulation's
//! and the renderer's counts, the player's state with an ammunition
//! top-up, the camera, the view mode and a block inspector. The backtick
//! key (`` ` ``) shows and hides it.

use std::sync::Arc;

use ppc_render::atmosphere::{AtmosphereSettings, TimeOfDay, VisualMode, Weather};
use ppc_render::city::DebugView;
use ppc_render::hud::HudFilter;
use winit::window::Window;

/// The simulation's counts for the menu.
pub struct SimInfo {
    pub tick: u32,
    pub cars: usize,
    pub peds: usize,
    pub shots: usize,
    pub fires: usize,
    pub blasts: usize,
    /// Where he is and what he is doing.
    pub player: String,
    /// Health, gun, score and wanted level.
    pub status: String,
}

/// What the overlay shows this frame.
pub struct OverlayInfo<'a> {
    pub in_launcher: bool,
    pub show_notice: bool,
    pub fps: f32,
    /// Frames presented since the start.
    pub frames: u64,
    /// The last frame's time, milliseconds.
    pub frame_ms: f32,
    /// Elapsed render time in seconds (for displaying the day/night clock).
    pub render_seconds: f64,
    pub paused: bool,
    pub sim: Option<SimInfo>,
    /// The top-up is pressed and waiting for a tick (none run while paused).
    pub top_up_waiting: bool,
    pub level: Option<&'a str>,
    pub status: &'a str,
    pub camera: [f32; 3],
    pub target: [f32; 3],
    pub free_look: bool,
    pub flying: bool,
    pub draw: Option<ppc_render::city::DrawStats>,
    pub mesh: Option<ppc_render::city_mesh::MeshStats>,
    pub inspect: Option<String>,
    pub reticle: Option<crate::controls::Reticle>,
    /// Last mouse cursor position in physical window pixels (fallback when opening a menu via keyboard).
    pub cursor: Option<[f32; 2]>,
    pub gamepad_nav: crate::gamepad::GamepadNav,
    /// The on-screen touch controls to paint, if the app draws them: their
    /// layout, which are held, and what the player is doing.
    pub touch: Option<(
        &'a crate::touch_pad::Layout,
        &'a crate::touch_pad::TouchPad,
        crate::touch_pad::Mode,
    )>,
}

/// What the menu's buttons asked for this frame.
#[derive(Debug)]
pub struct OverlayActions {
    /// Every gun with 99 rounds (keypad `*`).
    pub top_up: bool,
    pub launch: Option<u32>,
    pub launcher: crate::launcher::LauncherAction,
    pub pause: crate::pause::PauseAction,
}

impl Default for OverlayActions {
    fn default() -> Self {
        Self {
            top_up: false,
            launch: None,
            launcher: crate::launcher::LauncherAction::None,
            pause: crate::pause::PauseAction::None,
        }
    }
}

/// Everything the in-game Esc pause menu needs to draw this frame.
pub struct PauseDraw<'a> {
    pub pause: &'a mut crate::pause::PauseMenu,
    pub art: &'a mut crate::menu::art::Art,
    pub source: &'a dyn ppc_assets::AssetSource,
    pub world: &'a ppc_sim::world::World,
    pub style: &'a ppc_formats::style::Style,
    pub level_name: &'a str,
    pub bindings: &'a mut crate::controls::Bindings,
    pub can_return_to_title: bool,
}

pub struct Overlay {
    ctx: egui::Context,
    state: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    pub visible: bool,
    pub debug_view: DebugView,
    pub hud_filter: HudFilter,
    pub atmosphere: AtmosphereSettings,
}

impl Overlay {
    pub fn new(
        window: &Arc<Window>,
        device: &ppc_render::wgpu::Device,
        format: ppc_render::wgpu::TextureFormat,
    ) -> Self {
        let ctx = egui::Context::default();
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            None,
            Some(device.limits().max_texture_dimension_2d as usize),
        );
        let renderer = egui_wgpu::Renderer::new(
            device,
            format,
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                dithering: false,
                ..Default::default()
            },
        );
        let mut atmosphere = AtmosphereSettings::enhanced();
        if let Ok(d) = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH) {
            atmosphere.weather_seed = d.as_nanos() as u64 ^ (d.as_secs().rotate_left(29));
        }
        Overlay {
            ctx,
            state,
            renderer,
            visible: false,
            debug_view: DebugView::Normal,
            hud_filter: HudFilter::SmoothHd,
            atmosphere,
        }
    }

    /// Feed a window event. Returns whether egui wants it to itself.
    pub fn event(&mut self, window: &Window, event: &winit::event::WindowEvent) -> bool {
        self.state.on_window_event(window, event).consumed
    }

    /// Build the overlay and draw it over `view`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        window: &Window,
        gpu: &ppc_render::Gpu,
        encoder: &mut ppc_render::wgpu::CommandEncoder,
        view: &ppc_render::wgpu::TextureView,
        size: (u32, u32),
        info: &OverlayInfo<'_>,
        mut launcher: Option<&mut crate::launcher::Launcher>,
        mut menu: Option<&mut crate::menu::Menu>,
        mut pause: Option<PauseDraw<'_>>,
    ) -> OverlayActions {
        let mut actions = OverlayActions::default();
        let pause_open = pause.as_ref().is_some_and(|p| p.pause.open);
        let launcher_open = info.in_launcher && launcher.is_some();
        let draw_reticle =
            info.reticle.is_some() && menu.is_none() && !pause_open && !launcher_open;
        if !self.visible
            && menu.is_none()
            && !launcher_open
            && !pause_open
            && !info.show_notice
            && !draw_reticle
            && info.touch.is_none()
        {
            return actions;
        }
        let (device, queue) = (&gpu.device, &gpu.queue);
        let mut input = self.state.take_egui_input(window);
        if launcher_open || menu.is_some() || pause_open {
            inject_gamepad_nav(&mut input.events, info.gamepad_nav);
        }
        let mut debug_view = self.debug_view;
        let mut hud_filter = self.hud_filter;
        let mut atmosphere = self.atmosphere;
        let show_debug = self.visible;
        let show_ui_cursor = launcher_open || menu.is_some() || pause_open || show_debug;
        let mut output = self.ctx.run_ui(input, |ui| {
            if let Some((layout, pad, mode)) = info.touch {
                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("touch-controls"),
                ));
                crate::touch_pad::draw(&painter, layout, pad, mode);
            }
            if draw_reticle
                && !show_debug
                && let Some(reticle) = info.reticle
            {
                draw_aim_reticle(ui.ctx(), reticle);
            }
            if info.show_notice {
                egui::Area::new(egui::Id::unique("checkpoint-status"))
                    .order(egui::Order::Tooltip)
                    .anchor(egui::Align2::CENTER_TOP, [0., 12.])
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(info.status));
                    });
            }
            if let Some(l) = launcher.as_deref_mut()
                && info.in_launcher
            {
                actions.launcher = l.draw(ui, info.status);
            } else if let Some(menu) = menu.as_deref_mut() {
                actions.launch = menu.draw(ui, info.status);
            } else {
                if let Some(p) = pause.as_mut()
                    && p.pause.open
                {
                    actions.pause = p.pause.draw(
                        ui,
                        p.art,
                        p.source,
                        p.world,
                        p.style,
                        p.level_name,
                        p.bindings,
                        p.can_return_to_title,
                    );
                }
                if show_debug {
                    let ctx = ui.ctx().clone();
                    egui::Window::new("debug")
                        .default_pos([12.0, 12.0])
                        .resizable(false)
                        .show(&ctx, |ui| {
                            panel(
                                ui,
                                info,
                                &mut debug_view,
                                &mut hud_filter,
                                &mut atmosphere,
                                &mut actions,
                            )
                        });
                }
            }
            if show_ui_cursor && !ui.ctx().input(|i| i.any_touches()) {
                let (hover_pos, primary_down) = ui
                    .ctx()
                    .input(|i| (i.pointer.hover_pos(), i.pointer.primary_down()));
                let cursor_pos = hover_pos.or_else(|| {
                    info.cursor.map(|p| {
                        let ppp = ui.ctx().pixels_per_point().max(1.0);
                        egui::pos2(p[0] / ppp, p[1] / ppp)
                    })
                });
                if let Some(pos) = cursor_pos {
                    draw_custom_cursor(ui.ctx(), pos, primary_down);
                }
            }
        });
        self.debug_view = debug_view;
        self.hud_filter = hud_filter;
        self.atmosphere = atmosphere;
        // Keep the OS cursor hidden over our window; we render our own cursor / aim reticle.
        output.platform_output.cursor_icon = egui::CursorIcon::None;
        self.state
            .handle_platform_output(window, output.platform_output);

        let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.0, size.1],
            pixels_per_point: output.pixels_per_point,
        };
        // epaint insists every delta is consumed, so drain them.
        let mut textures = output.textures_delta;
        for (id, deltas) in textures.set.drain() {
            for delta in &deltas {
                self.renderer.update_texture(device, queue, id, delta);
            }
        }
        let extra = self
            .renderer
            .update_buffers(device, queue, encoder, &jobs, &screen);
        if !extra.is_empty() {
            queue.submit(extra);
        }
        {
            let pass = encoder.begin_render_pass(&ppc_render::wgpu::RenderPassDescriptor {
                label: Some("overlay"),
                color_attachments: &[Some(ppc_render::wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: ppc_render::wgpu::Operations {
                        load: ppc_render::wgpu::LoadOp::Load,
                        store: ppc_render::wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        for id in textures.free.drain() {
            self.renderer.free_texture(&id);
        }
        actions
    }
}

fn inject_gamepad_nav(events: &mut Vec<egui::Event>, nav: crate::gamepad::GamepadNav) {
    let mut tap = |key: egui::Key| {
        for pressed in [true, false] {
            events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
    };
    if nav.dx < 0 {
        tap(egui::Key::ArrowLeft);
    } else if nav.dx > 0 {
        tap(egui::Key::ArrowRight);
    }
    if nav.dy < 0 {
        tap(egui::Key::ArrowUp);
    } else if nav.dy > 0 {
        tap(egui::Key::ArrowDown);
    }
    if nav.confirm {
        tap(egui::Key::Enter);
    }
    if nav.cancel || nav.pause {
        tap(egui::Key::Escape);
    }
}

fn draw_aim_reticle(ctx: &egui::Context, reticle: crate::controls::Reticle) {
    let ppp = ctx.pixels_per_point().max(1.0);
    let center = egui::pos2(reticle.pos[0] / ppp, reticle.pos[1] / ppp);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("aim-reticle"),
    ));
    let (inner, outer) = if reticle.firing {
        (6.0, 14.0)
    } else {
        (4.5, 11.5)
    };
    let color = if reticle.firing {
        egui::Color32::from_rgb(255, 120, 70)
    } else {
        egui::Color32::from_rgb(242, 193, 78)
    };
    let shadow = egui::Stroke::new(3.0, egui::Color32::from_black_alpha(170));
    let stroke = egui::Stroke::new(1.6, color);
    let dirs = [
        egui::vec2(1.0, 0.0),
        egui::vec2(-1.0, 0.0),
        egui::vec2(0.0, 1.0),
        egui::vec2(0.0, -1.0),
    ];
    for d in dirs {
        let a = center + d * inner;
        let b = center + d * outer;
        painter.line_segment([a, b], shadow);
        painter.line_segment([a, b], stroke);
    }
    painter.circle_filled(center, 2.2, egui::Color32::from_black_alpha(180));
    painter.circle_filled(center, 1.4, color);
}

/// Custom GTA-styled pointer cursor drawn on top of menus, pause screens, maps, and debug UI.
fn draw_custom_cursor(ctx: &egui::Context, pos: egui::Pos2, primary_down: bool) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Debug,
        egui::Id::unique("custom-cursor"),
    ));
    let scale = if primary_down { 0.92 } else { 1.0 };
    let fill = if primary_down {
        egui::Color32::from_rgb(255, 168, 66)
    } else {
        egui::Color32::from_rgb(242, 193, 78)
    };
    let pt = |dx: f32, dy: f32| pos + egui::vec2(dx, dy) * scale;
    let p0 = pt(0.0, 0.0);
    let p1 = pt(13.0, 11.5);
    let p2 = pt(7.2, 12.2);
    let p3 = pt(10.2, 18.8);
    let p4 = pt(7.4, 20.0);
    let p5 = pt(4.4, 13.4);
    let p6 = pt(0.0, 16.8);

    // Subtle drop shadow for contrast over bright menu/map pixels.
    let shadow_off = egui::vec2(1.5, 2.0);
    let shadow_color = egui::Color32::from_black_alpha(130);
    let shadow_parts = [
        vec![p0 + shadow_off, p1 + shadow_off, p2 + shadow_off],
        vec![p0 + shadow_off, p5 + shadow_off, p6 + shadow_off],
        vec![
            p0 + shadow_off,
            p2 + shadow_off,
            p3 + shadow_off,
            p4 + shadow_off,
            p5 + shadow_off,
        ],
    ];
    for pts in shadow_parts {
        painter.add(egui::Shape::convex_polygon(
            pts,
            shadow_color,
            egui::Stroke::NONE,
        ));
    }

    // Main arrow body composed of 3 strictly convex polygons.
    let body_parts = [vec![p0, p1, p2], vec![p0, p5, p6], vec![p0, p2, p3, p4, p5]];
    for pts in body_parts {
        painter.add(egui::Shape::convex_polygon(pts, fill, egui::Stroke::NONE));
    }

    // Crisp black outline around the entire arrow.
    painter.add(egui::Shape::closed_line(
        vec![p0, p1, p2, p3, p4, p5, p6],
        egui::Stroke::new(1.8, egui::Color32::BLACK),
    ));

    // Subtle warm highlight along the inner spine.
    painter.line_segment(
        [pt(2.4, 3.6), pt(5.5, 10.6)],
        egui::Stroke::new(
            1.2,
            egui::Color32::from_rgba_unmultiplied(255, 248, 214, 190),
        ),
    );
}

fn panel(
    ui: &mut egui::Ui,
    info: &OverlayInfo<'_>,
    debug_view: &mut DebugView,
    hud_filter: &mut HudFilter,
    atmosphere: &mut AtmosphereSettings,
    actions: &mut OverlayActions,
) {
    // The counter line: frames drawn, the simulation's tick, the rate.
    let tick = info
        .sim
        .as_ref()
        .map_or(String::new(), |s| format!("  tick {}", s.tick));
    ui.monospace(format!(
        "frame {}{tick}  {:.0} fps  {:.1} ms{}",
        info.frames,
        info.fps,
        info.frame_ms,
        if info.paused { "  PAUSED" } else { "" }
    ));
    ui.label(info.level.unwrap_or("no level loaded"));
    if !info.status.is_empty() {
        ui.colored_label(egui::Color32::YELLOW, info.status);
    }

    if let Some(sim) = &info.sim {
        ui.separator();
        ui.label(&sim.player);
        ui.label(&sim.status);
        ui.horizontal(|ui| {
            let button = ui
                .button("Top up ammo")
                .on_hover_text("Every gun with 99 rounds, as keypad * does");
            if button.clicked() {
                actions.top_up = true;
            }
            if info.top_up_waiting {
                ui.weak("waiting for a tick");
            }
        });
    }

    egui::CollapsingHeader::new("stats")
        .default_open(true)
        .show(ui, |ui| {
            if let Some(sim) = &info.sim {
                ui.label(format!(
                    "sim: {} cars, {} people, {} shots, {} fires, {} explosions",
                    sim.cars, sim.peds, sim.shots, sim.fires, sim.blasts
                ));
            }
            if let Some(d) = info.draw {
                ui.label(format!(
                    "draw: {} chunks in {} draws, {} triangles",
                    d.chunks, d.draws, d.triangles
                ));
            }
            if let Some(m) = info.mesh {
                ui.label(format!(
                    "map: {} faces, {} flat, {} sloped blocks",
                    m.faces, m.flat_blocks, m.sloped_blocks
                ));
            }
        });

    egui::CollapsingHeader::new("atmosphere")
        .default_open(true)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("mode");
                for m in [VisualMode::Classic, VisualMode::Enhanced] {
                    ui.selectable_value(&mut atmosphere.mode, m, m.name());
                }
            });
            ui.add_enabled_ui(atmosphere.is_enhanced(), |ui| {
                let (hh, mm, stage) = atmosphere.clock(info.render_seconds);
                let (wx_cur, wx_next) = atmosphere.weather_state(info.render_seconds);
                let wx_label = match wx_next {
                    Some(next) => format!("{} -> {}", wx_cur.name(), next.name()),
                    None => wx_cur.name().to_owned(),
                };
                ui.monospace(format!("clock: {hh:02}:{mm:02} ({stage})  |  {wx_label}"));
                ui.horizontal(|ui| {
                    ui.label("time");
                    for tod in TimeOfDay::ALL {
                        let selected =
                            atmosphere.time_override.is_none() && atmosphere.time_of_day == tod;
                        if ui.selectable_label(selected, tod.name()).clicked() {
                            atmosphere.time_of_day = tod;
                            atmosphere.time_override = None;
                        }
                    }
                });
                let mut hours = atmosphere.clock_hours(info.render_seconds);
                if ui
                    .add(
                        egui::Slider::new(&mut hours, 0.0..=24.0)
                            .text("time of day")
                            .custom_formatter(|v, _| {
                                let mins = (v.rem_euclid(24.0) * 60.0).floor() as u32 % (24 * 60);
                                format!("{:02}:{:02}", mins / 60, mins % 60)
                            }),
                    )
                    .changed()
                {
                    atmosphere.time_override = Some(hours);
                }
                ui.horizontal(|ui| {
                    ui.label("weather");
                    for w in Weather::ALL {
                        let selected =
                            atmosphere.weather_override.is_none() && atmosphere.weather == w;
                        if ui.selectable_label(selected, w.name()).clicked() {
                            atmosphere.weather = w;
                            atmosphere.weather_override = None;
                        }
                    }
                });
                let mut wx_pos = atmosphere.weather_slider_value(info.render_seconds);
                if ui
                    .add(
                        egui::Slider::new(&mut wx_pos, 0.0..=3.0)
                            .text("weather blend")
                            .custom_formatter(|v, _| {
                                const NAMES: [&str; 4] = ["Clear", "Misty", "Rain", "Storm"];
                                let v = v.clamp(0.0, 3.0);
                                let i = (v.floor() as usize).min(2);
                                let f = v - i as f64;
                                if f < 0.05 {
                                    NAMES[i].to_owned()
                                } else if f > 0.95 {
                                    NAMES[i + 1].to_owned()
                                } else {
                                    format!("{} -> {}", NAMES[i], NAMES[i + 1])
                                }
                            }),
                    )
                    .changed()
                {
                    atmosphere.weather_override = Some(wx_pos);
                }
                ui.horizontal(|ui| {
                    ui.checkbox(&mut atmosphere.shadows, "shadows");
                    ui.checkbox(&mut atmosphere.canyon_ao, "canyon AO");
                    ui.checkbox(&mut atmosphere.reflections, "reflections");
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut atmosphere.dynamic_lights, "lights");
                    ui.checkbox(&mut atmosphere.micro_normals, "micro normals");
                    ui.checkbox(&mut atmosphere.bloom, "bloom");
                });
            });
        });

    egui::CollapsingHeader::new("camera")
        .default_open(false)
        .show(ui, |ui| {
            let blocks =
                |p: [f32; 3]| format!("{:.2}, {:.2}, {:.2}", p[0] / 64.0, p[1] / 64.0, p[2] / 64.0);
            ui.label(format!("camera {}", blocks(info.camera)));
            ui.label(format!("target {}", blocks(info.target)));
            ui.label(match (info.flying, info.free_look) {
                (_, true) => "free look: right-drag to tilt and turn, R resets",
                (true, false) => "flying: arrows/WASD pan, C returns to the player",
                (false, false) => "arrows/WASD run, Shift walks, wheel zooms, F free look, C fly",
            });
            ui.horizontal(|ui| {
                ui.label("view");
                ui.selectable_value(debug_view, DebugView::Normal, "normal");
                ui.selectable_value(debug_view, DebugView::Faces, "faces");
                ui.selectable_value(debug_view, DebugView::Flat, "flat");
            });
            ui.horizontal(|ui| {
                ui.label("HUD fonts");
                for mode in [HudFilter::Original, HudFilter::Epx, HudFilter::SmoothHd] {
                    ui.selectable_value(hud_filter, mode, mode.name());
                }
            });
        });

    if let Some(text) = &info.inspect {
        ui.separator();
        ui.monospace(text);
    }
}
