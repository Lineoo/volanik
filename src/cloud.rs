use std::{mem::size_of, time::Duration};

use glam::{Mat4, Vec2, Vec3, Vec3A};
use wgpu::*;

use crate::{
    camera::Camera,
    material::Volume,
    math::noise::{fbm_pnoise3c, fbm_vnoise3c, worley3c},
    render::{RenderFrame, RenderKit},
    shaders::Shaders,
    world::World,
};

const INTERMEDIATE_TEXTURE_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const NOISE_SIZE: u32 = 64;

pub struct Cloud {
    pipeline: RenderPipeline,
    resolve: RenderPipeline,
    composite: RenderPipeline,

    cloud_layout: PipelineLayout,
    resolve_pipeline_layout: PipelineLayout,
    composite_pipeline_layout: PipelineLayout,
    resolve_bind_layout: BindGroupLayout,
    composite_bind_layout: BindGroupLayout,

    runtime: Buffer,
    runtime_cloud: BindGroup,
    noise: Volume,

    targets: Option<Targets>,
    enabled: bool,
    parity: usize,
    frame: u32,
    prev: Mat4,
    prev_jitter: Vec2,
    valid: bool,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct CloudsUniform {
    pub noise_scale: Vec3A,
    pub noise_offset: Vec3A,
    pub density: f32,
    pub albedo: f32,
    pub coverage: f32,
    pub detail: f32,
    pub edge: f32,
    pub dist: f32,
    pub step: i32,
    pub light_step: i32,
    pub light_dist: f32,
    pub base: f32,
    pub top: f32,
    pub ior: f32,
    pub dual: f32,
    pub lobe: f32,
    pub octave: i32,
    pub atten: f32,
    pub random: f32,
    pub enabled: f32,
    pub taa: f32,
    pub resolution: f32,
    pub _pad: [f32; 4],
}

impl Default for CloudsUniform {
    fn default() -> Self {
        CloudsUniform {
            noise_scale: Vec3A::new(4e-5, 4e-5, 1.2e-4),
            noise_offset: Vec3A::ZERO,
            density: 5e-3,
            albedo: 0.9,
            coverage: 0.18,
            detail: 0.6,
            edge: 0.03,
            dist: 50e3,
            step: 48,
            light_step: 6,
            light_dist: 3e3,
            base: 4e3,
            top: 12e3,
            ior: 0.8,
            dual: -0.2,
            lobe: 0.25,
            octave: 4,
            atten: 0.7,
            random: 1.0,
            enabled: 1.0,
            taa: 0.9,
            resolution: 0.5,
            _pad: [0.0; 4],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
struct Runtime {
    ndc_to_local: Mat4,
    local_to_world: Mat4,
    prev_world_to_ndc: Mat4,
    jitter: Vec2,
    prev_jitter: Vec2,
    taa: f32,
    history_valid: f32,
    frame: f32,
    _pad: f32,
}

struct Targets {
    size: (u32, u32),
    current: TextureView,
    current_dist: TextureView,
    history: [TextureView; 2],
    resolve_groups: [BindGroup; 2],
}

impl Cloud {
    pub fn new(kit: RenderKit, world: &BindGroupLayout) -> Cloud {
        let device = kit.device;
        let noise = Volume::new(kit.device, kit.queue, "noise", NOISE_SIZE, &noise_data());

        let runtime_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("cloud_runtime"),
            entries: &[uniform_entry(0)],
        });
        let resolve_bind_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("cloud_resolve"),
            entries: &[
                uniform_entry(0),
                texture_entry(1),
                texture_entry(2),
                texture_entry(3),
            ],
        });
        let composite_bind_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("cloud_composite"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let cloud_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("cloud"),
            bind_group_layouts: &[Some(world), Some(&runtime_layout), Some(noise.layout())],
            immediate_size: 0,
        });
        let resolve_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("cloud_resolve"),
            bind_group_layouts: &[Some(&resolve_bind_layout)],
            immediate_size: 0,
        });
        let composite_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("cloud_composite"),
            bind_group_layouts: &[Some(world), Some(&composite_bind_layout)],
            immediate_size: 0,
        });

        let runtime = device.create_buffer(&BufferDescriptor {
            label: Some("cloud_runtime"),
            size: size_of::<Runtime>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let runtime_entry = || BindGroupEntry {
            binding: 0,
            resource: BindingResource::Buffer(BufferBinding {
                buffer: &runtime,
                offset: 0,
                size: None,
            }),
        };
        let runtime_cloud = device.create_bind_group(&BindGroupDescriptor {
            label: Some("cloud_runtime"),
            layout: &runtime_layout,
            entries: &[runtime_entry()],
        });
        let errors = device.push_error_scope(ErrorFilter::Validation);
        let cloud_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("cloud"),
            source: ShaderSource::Wgsl(Shaders::Cloud.source()),
        });
        let taa_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("cloud_taa"),
            source: ShaderSource::Wgsl(Shaders::CloudTaa.source()),
        });

        let pipeline = cloud_pipeline(kit, &cloud_layout, &cloud_shader);
        let resolve = resolve_pipeline(kit, &resolve_pipeline_layout, &taa_shader);
        let composite = composite_pipeline(kit, &composite_pipeline_layout, &taa_shader);

        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
        }

        Cloud {
            pipeline,
            resolve,
            composite,
            cloud_layout,
            resolve_pipeline_layout,
            composite_pipeline_layout,
            resolve_bind_layout,
            composite_bind_layout,
            runtime,
            runtime_cloud,
            noise,
            targets: None,
            enabled: false,
            parity: 0,
            frame: 0,
            prev: Mat4::IDENTITY,
            prev_jitter: Vec2::ZERO,
            valid: false,
        }
    }

    pub fn prepare(&mut self, kit: RenderKit, camera: &Camera, clouds: &CloudsUniform) {
        let device = kit.device;
        let scale = clouds.resolution.clamp(0.25, 1.0);
        let size = (
            ((kit.size.width as f32 * scale).round() as u32).max(1),
            ((kit.size.height as f32 * scale).round() as u32).max(1),
        );

        if self
            .targets
            .as_ref()
            .is_none_or(|targets| targets.size != size)
        {
            self.targets = Some(Targets::new(
                device,
                &self.resolve_bind_layout,
                &self.runtime,
                size,
            ));
            self.parity = 1;
            self.valid = false;
        }

        let aspect = kit.aspect_ratio();
        let world_to_ndc = camera.local_to_ndc(aspect) * camera.world_to_local();
        let enabled = clouds.enabled > 0.5;
        let temporal = enabled && clouds.taa > 0.0;
        let jitter = if temporal {
            let (x, y) = (
                radical_inverse(self.frame % 16 + 1, 2),
                radical_inverse(self.frame % 16 + 1, 3),
            );
            Vec2::new(
                (x - 0.5) * 2.0 / size.0 as f32,
                (y - 0.5) * 2.0 / size.1 as f32,
            )
        } else {
            Vec2::ZERO
        };

        let runtime = Runtime {
            ndc_to_local: camera.ndc_to_local(aspect),
            local_to_world: camera.local_to_world(),
            prev_world_to_ndc: self.prev,
            jitter,
            prev_jitter: self.prev_jitter,
            taa: clouds.taa,
            history_valid: if temporal && self.valid { 1.0 } else { 0.0 },
            frame: self.frame as f32,
            _pad: 0.0,
        };
        kit.queue
            .write_buffer(&self.runtime, 0, bytemuck::bytes_of(&runtime));

        self.prev = world_to_ndc;
        self.prev_jitter = jitter;
        self.enabled = enabled;
        self.valid = enabled;
        self.parity ^= 1;
        self.frame = self.frame.wrapping_add(1);
    }

    pub fn reload(&mut self, kit: RenderKit) {
        let device = kit.device;
        let errors = device.push_error_scope(ErrorFilter::Validation);

        let cloud_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("cloud"),
            source: ShaderSource::Wgsl(Shaders::Cloud.source_fs()),
        });
        let taa_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("cloud_taa"),
            source: ShaderSource::Wgsl(Shaders::CloudTaa.source_fs()),
        });

        let pipeline = cloud_pipeline(kit, &self.cloud_layout, &cloud_shader);
        let resolve = resolve_pipeline(kit, &self.resolve_pipeline_layout, &taa_shader);
        let composite = composite_pipeline(kit, &self.composite_pipeline_layout, &taa_shader);

        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
        } else {
            log::debug!("cloud reload");
            self.pipeline = pipeline;
            self.resolve = resolve;
            self.composite = composite;
        }
    }

    pub fn cloud_pass<'f>(&self, frame: &'f mut RenderFrame<'_>) -> Option<RenderPass<'f>> {
        if !self.enabled {
            return None;
        }
        let targets = self.targets.as_ref()?;
        Some(frame.encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("cloud"),
            color_attachments: &[
                Some(RenderPassColorAttachment {
                    view: &targets.current,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
                Some(RenderPassColorAttachment {
                    view: &targets.current_dist,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
            ],
            ..Default::default()
        }))
    }

    pub fn draw_cloud(&self, rpass: &mut RenderPass<'_>, world: &World) {
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &world.group, &[]);
        rpass.set_bind_group(1, &self.runtime_cloud, &[]);
        rpass.set_bind_group(2, self.noise.group(), &[]);
        rpass.draw(0..3, 0..1);
    }

    pub fn resolve_pass<'f>(&self, frame: &'f mut RenderFrame<'_>) -> Option<RenderPass<'f>> {
        if !self.enabled {
            return None;
        }
        let targets = self.targets.as_ref()?;
        Some(frame.encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("cloud_taa"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &targets.history[self.parity ^ 1],
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::BLACK),
                    store: StoreOp::Store,
                },
                depth_slice: None,
            })],
            ..Default::default()
        }))
    }

    pub fn draw_resolve(&self, rpass: &mut RenderPass<'_>) {
        let Some(targets) = &self.targets else {
            return;
        };
        rpass.set_pipeline(&self.resolve);
        rpass.set_bind_group(0, &targets.resolve_groups[self.parity], &[]);
        rpass.draw(0..3, 0..1);
    }

    pub fn composite_group(&self, frame: &mut RenderFrame<'_>) -> Option<BindGroup> {
        if !self.enabled {
            return None;
        }
        let Some(targets) = &self.targets else {
            return None;
        };
        let (device, depth) = (frame.device, frame.depth);
        let write = self.parity ^ 1;
        let bind = device.create_bind_group(&BindGroupDescriptor {
            label: Some("cloud_composite"),
            layout: &self.composite_bind_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&targets.history[write]),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&targets.current_dist),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(depth),
                },
            ],
        });
        Some(bind)
    }

    pub fn composite(&self, rpass: &mut RenderPass<'_>, composite: &BindGroup, world: &World) {
        rpass.set_pipeline(&self.composite);
        rpass.set_bind_group(0, &world.group, &[]);
        rpass.set_bind_group(1, composite, &[]);
        rpass.draw(0..3, 0..1);
    }
}

impl Targets {
    fn new(
        device: &Device,
        resolve_layout: &BindGroupLayout,
        runtime: &Buffer,
        (width, height): (u32, u32),
    ) -> Targets {
        let current = target_texture(
            device,
            width,
            height,
            "cloud_current",
            INTERMEDIATE_TEXTURE_FORMAT,
        );
        let current_dist = target_texture(
            device,
            width,
            height,
            "cloud_current_dist",
            TextureFormat::R32Float,
        );
        let history: [TextureView; 2] = std::array::from_fn(|i| {
            target_texture(
                device,
                width,
                height,
                &format!("cloud_history_{i}"),
                INTERMEDIATE_TEXTURE_FORMAT,
            )
        });
        let resolve_groups: [BindGroup; 2] = std::array::from_fn(|i| {
            device.create_bind_group(&BindGroupDescriptor {
                label: Some("cloud_resolve"),
                layout: resolve_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::Buffer(BufferBinding {
                            buffer: runtime,
                            offset: 0,
                            size: None,
                        }),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::TextureView(&current),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::TextureView(&current_dist),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: BindingResource::TextureView(&history[i]),
                    },
                ],
            })
        });

        Targets {
            size: (width, height),
            current,
            current_dist,
            history,
            resolve_groups,
        }
    }
}

impl CloudsUniform {
    pub fn update(&mut self, dt: Duration) {
        self.noise_offset.x += dt.as_secs_f32() * 100.0;
    }
}

fn target_texture(
    device: &Device,
    width: u32,
    height: u32,
    label: &str,
    format: TextureFormat,
) -> TextureView {
    device
        .create_texture(&TextureDescriptor {
            label: Some(label),
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&TextureViewDescriptor::default())
}

fn uniform_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: false },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn cloud_pipeline(
    kit: RenderKit,
    layout: &PipelineLayout,
    shader: &ShaderModule,
) -> RenderPipeline {
    kit.device
        .create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("cloud"),
            layout: Some(layout),
            vertex: VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[
                    Some(ColorTargetState {
                        format: INTERMEDIATE_TEXTURE_FORMAT,
                        blend: None,
                        write_mask: ColorWrites::default(),
                    }),
                    Some(ColorTargetState {
                        format: TextureFormat::R32Float,
                        blend: None,
                        write_mask: ColorWrites::default(),
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        })
}

fn resolve_pipeline(
    kit: RenderKit,
    layout: &PipelineLayout,
    shader: &ShaderModule,
) -> RenderPipeline {
    kit.device
        .create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("cloud_taa"),
            layout: Some(layout),
            vertex: VertexState {
                module: shader,
                entry_point: Some("vs_full"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: shader,
                entry_point: Some("fs_taa"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: INTERMEDIATE_TEXTURE_FORMAT,
                    blend: None,
                    write_mask: ColorWrites::default(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
}

fn composite_pipeline(
    kit: RenderKit,
    layout: &PipelineLayout,
    shader: &ShaderModule,
) -> RenderPipeline {
    kit.device
        .create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("cloud_composite"),
            layout: Some(layout),
            vertex: VertexState {
                module: shader,
                entry_point: Some("vs_full"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: shader,
                entry_point: Some("fs_composite"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: kit.format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::default(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
}

fn radical_inverse(mut index: u32, base: u32) -> f32 {
    let mut result = 0.0;
    let mut fraction = 1.0;
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}

fn noise_data() -> Vec<u8> {
    let mut data = vec![0u8; (NOISE_SIZE * NOISE_SIZE * NOISE_SIZE * 4) as usize];
    for z in 0..NOISE_SIZE {
        for y in 0..NOISE_SIZE {
            for x in 0..NOISE_SIZE {
                let p =
                    Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5) / NOISE_SIZE as f32;
                let perlin = (fbm_pnoise3c(p, 4, 4, 0x51ed_270b) * 0.5 + 0.5).clamp(0.0, 1.0);
                let low = worley_fbm(p, 4, 0x1b87_3593);
                let high = worley_fbm(p, 8, 0x2c1b_3c6d);
                let weather = fbm_vnoise3c(p, 3, 3, 0x6c8e_9cf5).clamp(0.0, 1.0);
                let perlin_worley = (perlin + (1.0 - perlin) * low).clamp(0.0, 1.0);
                let index = ((z * NOISE_SIZE + y) * NOISE_SIZE + x) as usize * 4;
                data[index] = (perlin_worley * 255.0).round() as u8;
                data[index + 1] = (low * 255.0).round() as u8;
                data[index + 2] = (high * 255.0).round() as u8;
                data[index + 3] = (weather * 255.0).round() as u8;
            }
        }
    }
    data
}

fn worley_fbm(p: Vec3, cells: u32, seed: u32) -> f32 {
    let mut amplitude = 0.625;
    let mut period = cells;
    let mut sum = 0.0;
    let mut norm = 0.0;
    for octave in 0..3 {
        let distance = 1.0 - worley3c(p, period, seed.wrapping_add(octave));
        sum += distance.clamp(0.0, 1.0) * amplitude;
        norm += amplitude;
        amplitude *= 0.5;
        period *= 2;
    }
    sum / norm
}
