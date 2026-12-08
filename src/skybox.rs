use wgpu::*;

use crate::{render::RenderKit, shaders::Shaders, world::World};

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

    pub fn reload(&mut self, options: RenderKit) {
        let device = options.device;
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
            multisample: options.multisample,
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: options.format,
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
