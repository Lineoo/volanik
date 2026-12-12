use std::time::Duration;

use glam::Vec3A;
use wgpu::*;

use crate::{render::RenderKit, shaders::Shaders, world::World};

pub struct Cloud {
    layout: PipelineLayout,
    pipeline: RenderPipeline,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct CloudsUniform {
    pub noise_scale: Vec3A,
    pub noise_offset: Vec3A,
    pub density: f32,
    pub step: i32,
    pub dist: f32,
    pub scatter: f32,
    pub absorb: f32,
    pub ior: f32,
    pub light_step: i32,
    pub light_dist: f32,
    pub atmos_step: i32,
    pub edge: f32,
    pub random: f32,
    pub enabled: f32,
}

impl Default for CloudsUniform {
    fn default() -> Self {
        CloudsUniform {
            noise_scale: Vec3A::splat(0.22e-3),
            noise_offset: Vec3A::ZERO,
            density: 0.22,
            step: 6,
            dist: 67.3e3,
            scatter: 1e-3,
            absorb: 0.0,
            ior: 0.35,
            light_step: 4,
            light_dist: 2e3,
            atmos_step: 2,
            edge: 0.1,
            random: 1.0,
            enabled: 0.0,
        }
    }
}

impl Cloud {
    pub fn new(kit: RenderKit, world: &BindGroupLayout) -> Cloud {
        let device = kit.device;

        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("cloud"),
            bind_group_layouts: &[Some(world)],
            immediate_size: 0,
        });

        let errors = device.push_error_scope(ErrorFilter::Validation);
        let mut shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("cloud"),
            source: ShaderSource::Wgsl(Shaders::Cloud.source()),
        });

        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
            shader = device.create_shader_module(ShaderModuleDescriptor {
                label: Some("cloud"),
                source: ShaderSource::Wgsl(Shaders::Fallback.source()),
            });
        }

        let pipeline = pipeline(kit, &layout, &shader);

        Cloud { layout, pipeline }
    }

    pub fn reload(&mut self, kit: RenderKit) {
        let device = kit.device;
        let errors = device.push_error_scope(ErrorFilter::Validation);

        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("cloud"),
            source: ShaderSource::Wgsl(Shaders::Cloud.source_fs()),
        });

        let pipeline = pipeline(kit, &self.layout, &shader);

        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
        } else {
            log::debug!("cloud reload");
            self.pipeline = pipeline;
        }
    }

    pub fn draw(&self, rpass: &mut RenderPass<'_>, world: &World) {
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &world.group, &[]);
        rpass.draw(0..3, 0..1);
    }
}

impl CloudsUniform {
    pub fn update(&mut self, dt: Duration) {
        self.noise_offset.x += dt.as_secs_f32() * 100.0;
    }
}

fn pipeline(kit: RenderKit, layout: &PipelineLayout, shader: &ShaderModule) -> RenderPipeline {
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
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::Less),
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: kit.multisample,
            fragment: Some(FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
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
