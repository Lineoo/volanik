use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

use wgpu::*;
use winit::dpi::PhysicalSize;

use crate::overlay::Overlay;

const MSAA_SAMPLE_COUNT: u32 = 1;

pub struct Render {
    surface: Surface<'static>,
    config: SurfaceConfiguration,
    resolve: Option<Texture>,
    depth: Texture,
    export: Option<Buffer>,
    scale: f64,

    instance: Instance,
    adapter: Adapter,
    device: Device,
    queue: Queue,

    clear_color: Color,
    requests: Vec<ExportRequest>,
}

#[derive(Debug, Clone, Copy)]
pub struct RenderKit<'r> {
    pub device: &'r Device,
    pub queue: &'r Queue,
    pub multisample: MultisampleState,
    pub format: TextureFormat,
    pub size: PhysicalSize<u32>,
    pub scale: f64,
}

pub struct ExportRequest {
    pub path: PathBuf,
    pub frame: i64,
    pub reply: mpsc::Sender<ExportReply>,
}

pub struct ExportReply {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

pub struct RenderFrame<'r> {
    pub device: &'r Device,
    pub encoder: &'r mut CommandEncoder,
    pub surface: &'r TextureView,
    pub depth: &'r TextureView,
    pub msaa: Option<&'r TextureView>,
    pub clear_color: Color,
}

impl ExportRequest {
    pub fn succeed(self, width: u32, height: u32) {
        let _ = self.reply.send(ExportReply {
            path: self.path,
            width,
            height,
        });
    }
}

impl<'a> RenderFrame<'a> {
    pub fn scene(&mut self) -> RenderPass<'_> {
        if let Some(msaa) = self.msaa {
            msaa_rpass(
                self.clear_color,
                msaa,
                self.surface,
                self.depth,
                self.encoder,
            )
        } else {
            plain_rpass(self.clear_color, self.surface, self.depth, self.encoder)
        }
    }
}

impl RenderKit<'_> {
    pub fn aspect_ratio(&self) -> f32 {
        self.size.width as f32 / self.size.height as f32
    }
}

impl Render {
    pub async fn new(
        window: impl Into<SurfaceTarget<'static>>,
        size: PhysicalSize<u32>,
        scale: f64,
    ) -> Render {
        let instance = Instance::new(InstanceDescriptor {
            backends: Backends::all(),
            flags: InstanceFlags::default(),
            memory_budget_thresholds: MemoryBudgetThresholds::default(),
            backend_options: BackendOptions::default(),
            display: None,
        });

        let surface = instance.create_surface(window).unwrap();

        let adapter = instance
            .request_adapter(&RequestAdapterOptions {
                power_preference: PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                apply_limit_buckets: false,
            })
            .await
            .unwrap();

        log::debug!("wgpu adapter: {:?}", adapter.get_info());

        let (device, queue) = adapter
            .request_device(&DeviceDescriptor {
                label: None,
                required_features: Features::default(),
                required_limits: Limits::defaults(),
                experimental_features: ExperimentalFeatures::default(),
                memory_hints: MemoryHints::MemoryUsage,
                trace: Trace::Off,
            })
            .await
            .unwrap();

        let config = configuration(&surface, &adapter, size);
        surface.configure(&device, &config);

        let resolve =
            (MSAA_SAMPLE_COUNT > 1).then(|| device.create_texture(&msaa_texture(&config)));
        let depth = device.create_texture(&depth_texture(&config));

        let export = Some(device.create_buffer(&export_buffer(&config)));

        Render {
            surface,
            config,
            resolve,
            depth,
            export,
            scale,
            instance,
            adapter,
            device,
            queue,
            clear_color: Color::WHITE,
            requests: Vec::new(),
        }
    }

    #[expect(unused)]
    pub fn recreate(&mut self, window: impl Into<SurfaceTarget<'static>>, size: PhysicalSize<u32>) {
        self.surface = self.instance.create_surface(window).unwrap();
        self.config = configuration(&self.surface, &self.adapter, size);
        self.surface.configure(&self.device, &self.config);
        if let Some(resolve) = &mut self.resolve {
            *resolve = self.device.create_texture(&msaa_texture(&self.config));
        }
        self.depth = self.device.create_texture(&depth_texture(&self.config));
        if let Some(export) = &mut self.export {
            *export = self.device.create_buffer(&export_buffer(&self.config));
        }
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        self.config = configuration(&self.surface, &self.adapter, size);
        self.surface.configure(&self.device, &self.config);
        if let Some(resolve) = &mut self.resolve {
            *resolve = self.device.create_texture(&msaa_texture(&self.config));
        }
        self.depth = self.device.create_texture(&depth_texture(&self.config));
        if let Some(export) = &mut self.export {
            *export = self.device.create_buffer(&export_buffer(&self.config));
        }
    }

    pub fn kit(&self) -> RenderKit<'_> {
        RenderKit {
            device: &self.device,
            queue: &self.queue,
            multisample: {
                MultisampleState {
                    count: MSAA_SAMPLE_COUNT,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                }
            },
            format: self.config.format,
            size: PhysicalSize::new(self.config.width, self.config.height),
            scale: self.scale,
        }
    }

    pub fn request(&mut self, request: ExportRequest) {
        self.requests.push(request);
    }

    pub fn has_requests(&self) -> bool {
        !self.requests.is_empty()
    }

    pub fn render(&mut self, overlay: &mut Overlay, f: impl FnOnce(&mut RenderFrame<'_>)) {
        let surface = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(surface_texture) => Ok(surface_texture),
            CurrentSurfaceTexture::Suboptimal(surface_texture) => Ok(surface_texture),
            config @ CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                Err(config)
            }
            skip @ (CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Lost
            | CurrentSurfaceTexture::Validation) => Err(skip),
        };

        let surface = match surface {
            Ok(surface) => surface,
            Err(err) => {
                log::warn!("{err:?}");
                if overlay.has_content() {
                    let mut encoder =
                        self.device
                            .create_command_encoder(&CommandEncoderDescriptor {
                                label: Some("main_encoder"),
                            });

                    overlay.prepare(&self.device, &self.queue, &mut encoder);
                    self.queue.submit([encoder.finish()]);
                }
                return;
            }
        };

        let msaa_view = self
            .resolve
            .as_ref()
            .map(|x| x.create_view(&TextureViewDescriptor::default()));
        let surface_view = surface
            .texture
            .create_view(&TextureViewDescriptor::default());
        let depth_view = self.depth.create_view(&TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("main_encoder"),
            });

        if overlay.has_content() {
            overlay.prepare(&self.device, &self.queue, &mut encoder);
        }

        {
            let mut frame = RenderFrame {
                device: &self.device,
                encoder: &mut encoder,
                surface: &surface_view,
                depth: &depth_view,
                msaa: msaa_view.as_ref(),
                clear_color: self.clear_color,
            };
            f(&mut frame);
        }

        if overlay.has_content() {
            let rpass = overlay_rpass(&surface_view, &depth_view, &mut encoder);
            let mut rpass = rpass.forget_lifetime();
            overlay.draw(&mut rpass);
            overlay.finish();
        }

        if let Some(buffer) = &self.export
            && !self.requests.is_empty()
        {
            export(buffer, &self.config, &surface.texture, &mut encoder);
            self.queue.submit([encoder.finish()]);
            self.queue.present(surface);
            let requests = self.requests.extract_if(.., |req| {
                req.frame = req.frame.saturating_sub(1);
                req.frame <= 0
            });
            for request in requests {
                save(buffer, &self.config, &self.device, &request.path);
                request.succeed(self.config.width, self.config.height);
            }
        } else {
            self.queue.submit([encoder.finish()]);
            self.queue.present(surface);
        }
    }
}

fn export(
    buffer: &Buffer,
    config: &SurfaceConfiguration,
    surface: &Texture,
    encoder: &mut CommandEncoder,
) {
    let (bytes_per_row, rows_per_image) = export_extend(config);
    encoder.copy_texture_to_buffer(
        TexelCopyTextureInfo {
            texture: surface,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        TexelCopyBufferInfo {
            buffer,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(rows_per_image),
            },
        },
        Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
    );
}

fn save(buffer: &Buffer, config: &SurfaceConfiguration, device: &Device, path: &Path) {
    let (row, col) = export_extend(config);
    let (row_png, col_png) = (config.width * 4, config.height);
    let (row, _col) = (row as usize, col as usize);
    let (row_png, col_png) = (row_png as usize, col_png as usize);

    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(MapMode::Read, move |result| tx.send(result).unwrap());
    device.poll(PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();

    let data = slice.get_mapped_range().unwrap();
    let mut pixels = Vec::with_capacity(row_png * col_png);
    for line in data.chunks(row) {
        pixels.extend_from_slice(&line[..row_png]);
    }
    drop(data);
    buffer.unmap();

    // The surface is usually BGRA, but the PNG writer expects RGBA.
    if matches!(
        config.format,
        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb
    ) {
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }

    if let Some(parent) = path.parent().filter(|parent| !parent.is_empty()) {
        std::fs::create_dir_all(parent).unwrap();
    }

    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), config.width, config.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();

    log::info!("exported frame to {}", path.display());
}

fn configuration(
    surface: &Surface,
    adapter: &Adapter,
    size: PhysicalSize<u32>,
) -> SurfaceConfiguration {
    let caps = surface.get_capabilities(&adapter);
    let config = SurfaceConfiguration {
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        format: (caps.formats.iter().copied())
            .max_by_key(|format| match format {
                TextureFormat::Rgba8UnormSrgb => 100,
                TextureFormat::Bgra8UnormSrgb => 90,
                _ if format.is_srgb() => 10,
                _ => 0,
            })
            .unwrap(),
        width: size.width.max(1),
        height: size.height.max(1),
        desired_maximum_frame_latency: 2,
        present_mode: (caps.present_modes.iter().copied())
            .max_by_key(|mode| match mode {
                PresentMode::AutoVsync => 10,
                PresentMode::Fifo => 10,
                PresentMode::FifoRelaxed => 10,
                _ => 0,
            })
            .unwrap(),
        alpha_mode: (caps.alpha_modes.iter().copied())
            .max_by_key(|mode| match mode {
                CompositeAlphaMode::Opaque => 10,
                _ => 0,
            })
            .unwrap(),
        color_space: SurfaceColorSpace::Auto,
        view_formats: vec![],
    };

    log::debug!("surface size {}x{}", config.width, config.height);
    log::debug!("texture format {:?}", config.format);
    log::debug!("present mode {:?}", config.present_mode);
    log::debug!("alpha mode {:?}", config.alpha_mode);

    config
}

fn msaa_rpass<'encoder>(
    clear_color: Color,
    msaa_view: &TextureView,
    surface_view: &TextureView,
    depth_view: &TextureView,
    encoder: &'encoder mut CommandEncoder,
) -> RenderPass<'encoder> {
    encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("main_rpass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &msaa_view,
            resolve_target: Some(surface_view),
            ops: Operations {
                load: LoadOp::Clear(clear_color),
                store: StoreOp::Discard,
            },
            depth_slice: None,
        })],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(Operations {
                load: LoadOp::Clear(1.0),
                store: StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        ..Default::default()
    })
}

fn plain_rpass<'encoder>(
    clear_color: Color,
    surface_view: &TextureView,
    depth_view: &TextureView,
    encoder: &'encoder mut CommandEncoder,
) -> RenderPass<'encoder> {
    encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("main_rpass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: surface_view,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(clear_color),
                store: StoreOp::Store,
            },
            depth_slice: None,
        })],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(Operations {
                load: LoadOp::Clear(1.0),
                store: StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        ..Default::default()
    })
}

fn overlay_rpass<'encoder>(
    surface_view: &TextureView,
    depth_view: &TextureView,
    encoder: &'encoder mut CommandEncoder,
) -> RenderPass<'encoder> {
    encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("overlay_rpass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: surface_view,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Load,
                store: StoreOp::Store,
            },
            depth_slice: None,
        })],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(Operations {
                load: LoadOp::Load,
                store: StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        ..Default::default()
    })
}

fn depth_texture(config: &SurfaceConfiguration) -> TextureDescriptor<'static> {
    TextureDescriptor {
        label: Some("render_depth"),
        size: Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: MSAA_SAMPLE_COUNT,
        dimension: TextureDimension::D2,
        format: TextureFormat::Depth32Float,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    }
}

fn msaa_texture(config: &SurfaceConfiguration) -> TextureDescriptor<'static> {
    assert!(
        MSAA_SAMPLE_COUNT > 1,
        "msaa texture should be created only when msaa sample count > 1"
    );
    TextureDescriptor {
        label: Some("render_msaa"),
        size: Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: MSAA_SAMPLE_COUNT,
        dimension: TextureDimension::D2,
        format: config.format,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TRANSIENT_ATTACHMENT,
        view_formats: &[],
    }
}

fn export_buffer(config: &SurfaceConfiguration) -> BufferDescriptor<'static> {
    let (bytes_per_row, rows_per_image) = export_extend(config);
    BufferDescriptor {
        label: Some("export_readback"),
        size: (bytes_per_row as u64) * (rows_per_image as u64),
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    }
}

fn export_extend(config: &SurfaceConfiguration) -> (u32, u32) {
    let bytes_per_row =
        (config.width * 4).div_ceil(COPY_BYTES_PER_ROW_ALIGNMENT) * COPY_BYTES_PER_ROW_ALIGNMENT;
    let rows_per_image = config.height;
    (bytes_per_row, rows_per_image)
}
