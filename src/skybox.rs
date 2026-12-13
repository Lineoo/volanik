use glam::Vec3A;
use wgpu::*;

use crate::{render::RenderKit, shaders::Shaders, world::World};

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SkyboxUniform {
    pub beta_ray: Vec3A,
    pub irradiation: Vec3A,
    pub radius: f32,
    pub scale_height: f32,
    pub fog: f32,
    _pad: f32,
}

impl Default for SkyboxUniform {
    fn default() -> Self {
        Self {
            // (realistic) beta_ray: Vec3A::new(5.5e-6, 13.0e-6, 22.4e-6),
            beta_ray: Vec3A::new(2.0e-6, 13.0e-6, 28.0e-6),
            irradiation: Vec3A::splat(20.0),
            radius: 100e3,
            scale_height: 8000.0,
            fog: 1.0,
            _pad: 0.0,
        }
    }
}

pub struct Skybox {
    layout: PipelineLayout,
    pipeline: RenderPipeline,
}

impl Skybox {
    pub fn new(kit: RenderKit, camera: &BindGroupLayout) -> Skybox {
        let device = kit.device;
        let errors = device.push_error_scope(ErrorFilter::Validation);

        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("skybox"),
            bind_group_layouts: &[Some(camera)],
            immediate_size: 0,
        });

        let mut shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("skybox"),
            source: ShaderSource::Wgsl(Shaders::Skybox.source()),
        });

        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
            shader = device.create_shader_module(ShaderModuleDescriptor {
                label: Some("skybox"),
                source: ShaderSource::Wgsl(Shaders::Fallback.source()),
            });
        }

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("skybox"),
            layout: Some(&layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::Always),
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
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::default(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Skybox { layout, pipeline }
    }

    pub fn reload(&mut self, kit: RenderKit) {
        let device = kit.device;
        let errors = device.push_error_scope(ErrorFilter::Validation);

        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("skybox"),
            source: ShaderSource::Wgsl(Shaders::Skybox.source_fs()),
        });

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("skybox"),
            layout: Some(&self.layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::Always),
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
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::default(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
        } else {
            log::debug!("skybox reload");
            self.pipeline = pipeline;
        }
    }

    pub fn draw(&self, rpass: &mut RenderPass<'_>, camera: &World) {
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &camera.group, &[]);
        rpass.draw(0..3, 0..1);
    }
}
