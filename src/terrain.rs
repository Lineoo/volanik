//! Procedural terrain: quadtree LOD over a cube-sphere, with chunk meshes
//! packed into a reusable vertex-slot pool.

mod chunk;
mod lod;
mod pool;

use std::{borrow::Cow, f32::consts::TAU, mem::size_of};

use glam::{Mat4, Vec3, Vec4};
use wgpu::*;

use crate::{camera::Camera, control::Cycle, render::RenderKit, shaders::Shaders};

use lod::{Change, Selection};
use pool::ChunkPool;

#[derive(Clone, Copy, Debug, PartialEq)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct TerrainSettings {
    pub enabled: bool,
    pub radius: f32,
    pub amplitude: f32,
    pub frequency: f32,
    pub seed: f32,
    pub lod: f32,
    pub max_depth: u32,
}

impl Default for TerrainSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            radius: 6_371_000.0,
            amplitude: 8_000.0,
            frequency: 100.0,
            seed: 0.0,
            lod: 0.45,
            max_depth: 6,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TerrainStats {
    pub chunks: usize,
    pub vertices: usize,
    pub triangles: usize,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    world_to_ndc: Mat4,
    camera_radius: Vec4,
    center_time: Vec4,
    sun_amplitude: Vec4,
}

impl Uniform {
    fn new(camera: &Camera, settings: &TerrainSettings, cycle: &Cycle, aspect: f32) -> Self {
        let time = cycle.time.as_secs_f32();
        let sun = time / 86_400.0 * TAU;
        Self {
            world_to_ndc: camera.world_to_ndc(aspect),
            camera_radius: camera.translation.extend(settings.radius),
            center_time: Vec3::new(0.0, 0.0, -settings.radius).extend(time),
            sun_amplitude: Vec4::new(sun.cos(), 0.0, sun.sin(), settings.amplitude),
        }
    }
}

pub struct Terrain {
    renderer: Renderer,
    chunks: ChunkPool,
    selection: Selection,
}

impl Terrain {
    pub fn new(kit: RenderKit) -> Self {
        Self {
            renderer: Renderer::new(kit),
            chunks: ChunkPool::default(),
            selection: Selection::default(),
        }
    }

    pub fn reload(&mut self, kit: RenderKit) {
        self.renderer.reload(kit);
    }

    pub fn stats(&self) -> TerrainStats {
        self.selection.stats()
    }

    pub fn prepare(
        &mut self,
        kit: RenderKit,
        camera: &Camera,
        settings: &TerrainSettings,
        cycle: &Cycle,
    ) {
        if !settings.enabled {
            self.selection.clear();
            return;
        }

        let uniform = Uniform::new(camera, settings, cycle, kit.aspect_ratio());
        self.renderer.write(kit.queue, &uniform);

        match self
            .selection
            .update(camera.translation, uniform.world_to_ndc, settings)
        {
            Change::None => return,
            Change::Settings => self.chunks.invalidate(),
            Change::Nodes => {}
        }

        let stats = self
            .chunks
            .sync(kit.device, kit.queue, self.selection.nodes(), settings);
        self.selection.set_stats(stats);
    }

    pub fn draw(&self, rpass: &mut RenderPass<'_>) {
        if self.chunks.is_empty() {
            return;
        }
        self.renderer.bind(rpass);
        self.chunks.draw(rpass, self.selection.nodes());
    }
}

/// Terrain pipeline, uniform and bind group.
struct Renderer {
    layout: BindGroupLayout,
    pipeline: RenderPipeline,
    uniform: Buffer,
    group: BindGroup,
}

impl Renderer {
    fn new(kit: RenderKit) -> Self {
        let device = kit.device;
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("terrain"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform = device.create_buffer(&BufferDescriptor {
            label: Some("terrain"),
            size: size_of::<Uniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("terrain"),
            layout: &layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });

        let pipeline = create_pipeline(kit, &layout, Shaders::Terrain.source());

        Self {
            layout,
            pipeline,
            uniform,
            group,
        }
    }

    fn reload(&mut self, kit: RenderKit) {
        let errors = kit.device.push_error_scope(ErrorFilter::Validation);
        let pipeline = create_pipeline(kit, &self.layout, Shaders::Terrain.source_fs());
        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
        } else {
            log::debug!("terrain reload");
            self.pipeline = pipeline;
        }
    }

    fn write(&self, queue: &Queue, uniform: &Uniform) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(uniform));
    }

    fn bind(&self, rpass: &mut RenderPass<'_>) {
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &self.group, &[]);
    }
}

fn create_pipeline(
    kit: RenderKit,
    layout: &BindGroupLayout,
    source: impl Into<Cow<'static, str>>,
) -> RenderPipeline {
    let device = kit.device;
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("terrain"),
        source: ShaderSource::Wgsl(source.into()),
    });

    let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label: Some("terrain"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });

    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("terrain"),
        layout: Some(&pipeline_layout),
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            buffers: &[Some(chunk::layout())],
        },
        primitive: PrimitiveState {
            cull_mode: Some(Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::LessEqual),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        multisample: kit.multisample,
        fragment: Some(FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format: kit.format,
                blend: None,
                write_mask: ColorWrites::default(),
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
