//! Device and surface setup, shared by the native and web builds.

use std::sync::Arc;

/// The wgpu instance, adapter, device and queue.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub(crate) shadow_limit: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("could not create a surface: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    #[error("no suitable GPU adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("could not open the GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("the surface is not supported by the adapter")]
    UnsupportedSurface,
}

/// A window's swapchain and its current configuration. On Android the
/// system takes the native window away whenever the app goes to the
/// background: [`WindowSurface::detach`] drops the swapchain then, and
/// [`WindowSurface::attach`] makes a new one when the window comes back.
pub struct WindowSurface {
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
}

/// What happened to one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameOutcome {
    Presented,
    /// Nothing drawn this time (timed out, reconfigured, error).
    Skipped,
    /// The window is hidden; stop drawing until it is visible again.
    Occluded,
}

impl Gpu {
    /// A new instance for whichever backends this build enables.
    pub fn instance() -> wgpu::Instance {
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
    }

    /// Check a real depth attachment once per device.
    pub(crate) async fn probe_shadow_map(
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> u32 {
        use crate::atmosphere::SHADOW_MAP_SIZE;
        let info = adapter.get_info();
        if device.limits().max_texture_dimension_2d < 4096
            || info.device_type == wgpu::DeviceType::Cpu
        {
            log::info!(
                "Using 2048 sun shadows on {:?} (texture limit or software adapter)",
                info.backend
            );
            return SHADOW_MAP_SIZE;
        }
        if let Some(e) = Self::check_depth_attachment(device, queue, 4096).await {
            log::warn!(
                "4096 sun shadow probe failed on {:?}, using 2048: {e}",
                info.backend
            );
            SHADOW_MAP_SIZE
        } else {
            log::info!("4096 sun shadow probe passed on {:?}", info.backend);
            4096
        }
    }

    async fn check_depth_attachment(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: u32,
    ) -> Option<wgpu::Error> {
        let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let texture = crate::atmosphere::shadow_texture(device, size);
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sun shadow capacity check"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
        }
        queue.submit([encoder.finish()]);
        let errors = [
            validation.pop().await,
            internal.pop().await,
            oom.pop().await,
        ];
        texture.destroy();
        errors.into_iter().flatten().next()
    }

    /// Create a surface for `target`, then an adapter and device that can
    /// draw to it. Async because adapter and device requests are async on
    /// the web; natively, block on it.
    pub async fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<(Gpu, WindowSurface), GpuError> {
        let instance = wgpu::util::new_instance_with_webgpu_detection(
            wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        )
        .await;
        let surface = instance.create_surface(target)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        let info = adapter.get_info();
        log::info!(
            "GPU: {} ({:?}, {:?})",
            info.name,
            info.backend,
            info.device_type
        );

        let required_limits =
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("ppc"),
                required_features: wgpu::Features::empty(),
                required_limits,
                ..Default::default()
            })
            .await?;
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| log::error!("wgpu: {e}")));

        let shadow_limit = Self::probe_shadow_map(&adapter, &device, &queue).await;
        let config = surface_config(&surface, &adapter, width, height)?;
        surface.configure(&device, &config);

        Ok((
            Gpu {
                shadow_limit,
                instance,
                adapter,
                device,
                queue,
            },
            WindowSurface {
                surface: Some(surface),
                config,
            },
        ))
    }
}

/// The configuration for drawing to `surface`: a non-sRGB format (the
/// shaders write display values) and vsync.
fn surface_config(
    surface: &wgpu::Surface<'_>,
    adapter: &wgpu::Adapter,
    width: u32,
    height: u32,
) -> Result<wgpu::SurfaceConfiguration, GpuError> {
    let mut config = surface
        .get_default_config(adapter, width.max(1), height.max(1))
        .ok_or(GpuError::UnsupportedSurface)?;
    let caps = surface.get_capabilities(adapter);
    if let Some(f) = caps.formats.iter().find(|f| !f.is_srgb()) {
        config.format = *f;
    }
    // Vsync everywhere; the simulation runs on its own fixed tick.
    config.present_mode = wgpu::PresentMode::AutoVsync;
    log::info!(
        "surface: {:?} {}x{}",
        config.format,
        config.width,
        config.height
    );
    Ok(config)
}

/// `width` by `height` scaled down, keeping its shape, until neither side
/// exceeds `max`: the browser stretches the surface over the whole canvas,
/// so capping one side alone would squash the picture.
pub fn fit(width: u32, height: u32, max: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= max {
        return (width, height);
    }
    let scale = |v: u32| ((u64::from(v) * u64::from(max) / u64::from(longest)) as u32).max(1);
    (scale(width), scale(height))
}

impl WindowSurface {
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let (w, h) = fit(width, height, gpu.device.limits().max_texture_dimension_2d);
        if (w, h) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        if let Some(surface) = &self.surface {
            surface.configure(&gpu.device, &self.config);
        }
        log::info!("surface resized to {w}x{h}");
    }

    /// Whether there is a swapchain to draw to.
    pub fn is_attached(&self) -> bool {
        self.surface.is_some()
    }

    /// Drop the swapchain: the window it drew to is going away. Frames are
    /// [`FrameOutcome::Occluded`] until [`Self::attach`].
    pub fn detach(&mut self) {
        if self.surface.take().is_some() {
            log::info!("surface detached");
        }
    }

    /// Make a new swapchain for `target`, `width` by `height`, keeping the
    /// format everything else was built for.
    pub fn attach(
        &mut self,
        gpu: &Gpu,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        let surface = gpu.instance.create_surface(target)?;
        let fresh = surface_config(&surface, &gpu.adapter, width, height)?;
        let caps = surface.get_capabilities(&gpu.adapter);
        if !caps.formats.contains(&self.config.format) {
            // Pipelines are built for the old format; drawing would fail.
            log::error!(
                "the new surface cannot use {:?} (offers {:?})",
                self.config.format,
                caps.formats
            );
            return Err(GpuError::UnsupportedSurface);
        }
        let (w, h) = fit(
            fresh.width,
            fresh.height,
            gpu.device.limits().max_texture_dimension_2d,
        );
        self.config.width = w;
        self.config.height = h;
        surface.configure(&gpu.device, &self.config);
        self.surface = Some(surface);
        log::info!("surface attached at {w}x{h}");
        Ok(())
    }

    /// Acquire the next frame, run `draw` on it and present it.
    pub fn frame(
        &mut self,
        gpu: &Gpu,
        draw: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) -> FrameOutcome {
        let Some(surface) = &self.surface else {
            return FrameOutcome::Occluded;
        };
        let (texture, reconfigure) = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => (t, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => (t, true),
            wgpu::CurrentSurfaceTexture::Occluded => return FrameOutcome::Occluded,
            wgpu::CurrentSurfaceTexture::Timeout => return FrameOutcome::Skipped,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&gpu.device, &self.config);
                return FrameOutcome::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                log::error!("surface validation error");
                return FrameOutcome::Skipped;
            }
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        draw(&mut encoder, &view);
        gpu.queue.submit([encoder.finish()]);
        gpu.queue.present(texture);
        if reconfigure {
            surface.configure(&gpu.device, &self.config);
        }
        FrameOutcome::Presented
    }
}

/// Record a pass that clears `view` to `color`.
pub fn clear(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, color: wgpu::Color) {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(color),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn rejected_depth_probe_leaves_device_usable() {
        use super::{Gpu, GpuError};
        let gpu = match pollster::block_on(Gpu::headless()) {
            Ok(gpu) => gpu,
            Err(GpuError::Adapter(_)) => return,
            Err(e) => panic!("headless GPU: {e}"),
        };
        let check =
            |size| pollster::block_on(Gpu::check_depth_attachment(&gpu.device, &gpu.queue, size));
        assert!(check(0).is_some());
        assert!(check(2048).is_none());
    }

    #[test]
    fn a_capped_surface_keeps_its_shape() {
        assert_eq!(fit(2532, 1170, 4096), (2532, 1170));
        assert_eq!(fit(4096, 2048, 2048), (2048, 1024));
        assert_eq!(fit(1170, 2532, 2048), (946, 2048));
    }
}
