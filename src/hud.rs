//! View-space HUD markers: two translucent rectangles that trail the camera
//! orientation and react to wall contact in walking mode.

use std::{
    f32::consts::{FRAC_PI_2, PI, TAU},
    mem::size_of,
    time::Duration,
};

use glam::{Quat, Vec2, Vec3};
use wgpu::*;

use crate::{
    camera::Camera,
    control::{Control, ControlMode},
    math::lpc,
    render::RenderKit,
    shaders::Shaders,
    world::World,
};

const MARKER_COUNT: usize = 2;
const QUAD_VERTICES: usize = 6;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct HudSettings {
    pub enabled: bool,
    pub opacity: f32,
    pub distance: f32,
    pub spacing: f32,
    pub follow_tau: f32,
    pub wall_gain: f32,
    pub kick_gain: f32,
    pub kick_tau: f32,
    pub left: HudMarker,
    pub right: HudMarker,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct HudMarker {
    pub offset: Vec2,
    pub size: Vec2,
}

impl Default for HudMarker {
    fn default() -> Self {
        Self {
            offset: Vec2::ZERO,
            size: Vec2::new(2.0, 7.0),
        }
    }
}

impl Default for HudSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 0.4,
            distance: 30.0,
            spacing: 80.0,
            follow_tau: 0.06,
            wall_gain: 0.18,
            kick_gain: 0.5,
            kick_tau: 0.16,
            left: HudMarker::default(),
            right: HudMarker::default(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct HudVertex {
    position: [f32; 3],
    alpha: f32,
}

pub struct Hud {
    layout: PipelineLayout,
    pipeline: RenderPipeline,
    vertices: Buffer,
    cpu: [HudVertex; MARKER_COUNT * QUAD_VERTICES],
    yaw: f32,
    pitch: f32,
    contact: f32,
    kick: [f32; MARKER_COUNT],
    wall_jumps: u32,
    initialized: bool,
}

impl Hud {
    pub fn new(kit: RenderKit, world: &BindGroupLayout) -> Self {
        let device = kit.device;
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("hud"),
            bind_group_layouts: &[Some(world)],
            immediate_size: 0,
        });
        let shader =
            shader(device, Shaders::Hud.source()).unwrap_or_else(|| fallback_shader(device));
        let pipeline = pipeline(kit, &layout, &shader);
        let vertices = device.create_buffer(&BufferDescriptor {
            label: Some("hud"),
            size: size_of::<[HudVertex; MARKER_COUNT * QUAD_VERTICES]>() as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            layout,
            pipeline,
            vertices,
            cpu: [HudVertex {
                position: [0.0; 3],
                alpha: 0.0,
            }; MARKER_COUNT * QUAD_VERTICES],
            yaw: 0.0,
            pitch: 0.0,
            contact: 0.0,
            kick: [0.0; MARKER_COUNT],
            wall_jumps: 0,
            initialized: false,
        }
    }

    pub fn update(
        &mut self,
        camera: &Camera,
        control: &Control,
        settings: &HudSettings,
        dt: Duration,
    ) {
        let dt = dt.as_secs_f32().clamp(0.0, 0.1);
        let forward = camera.rot * Vec3::NEG_Z;
        let yaw = (-forward.x).atan2(forward.y);
        let pitch = forward.z.clamp(-1.0, 1.0).asin();

        if self.initialized {
            let follow = lpc(dt, settings.follow_tau.max(1.0e-4));
            self.yaw += wrap_angle(yaw - self.yaw) * follow;
            self.pitch += (pitch - self.pitch) * follow;
        } else {
            self.yaw = yaw;
            self.pitch = pitch;
            self.wall_jumps = control.walking.wall_jumps;
            self.initialized = true;
        }

        let rotation = level_rotation(self.yaw, self.pitch);
        let right = rotation * Vec3::X;
        let up = rotation * Vec3::Y;
        let forward = rotation * Vec3::NEG_Z;

        let wall = match control.control {
            ControlMode::Walking => control.walking.wall,
            _ => None,
        };
        let contact = wall.map_or(0.0, |normal| (-normal).dot(right).clamp(-1.0, 1.0));
        self.contact += (contact - self.contact) * lpc(dt, 0.06);

        if control.walking.wall_jumps != self.wall_jumps {
            self.wall_jumps = control.walking.wall_jumps;
            let side = (-control.walking.wall_jump_normal).dot(right);
            if side > 0.0 {
                self.kick[1] = 1.0;
            } else if side < 0.0 {
                self.kick[0] = 1.0;
            }
        }
        let decay = (-dt / settings.kick_tau.max(1.0e-3)).exp();
        self.kick[0] *= decay;
        self.kick[1] *= decay;

        let origin = camera.translation + forward * settings.distance.max(camera.near + 1.0);
        let markers = [
            (
                -settings.spacing * 0.5,
                &settings.left,
                1.0 - settings.wall_gain * self.contact + settings.kick_gain * self.kick[0],
            ),
            (
                settings.spacing * 0.5,
                &settings.right,
                1.0 + settings.wall_gain * self.contact + settings.kick_gain * self.kick[1],
            ),
        ];

        for (index, (side, marker, scale)) in markers.into_iter().enumerate() {
            let center = origin + right * (side + marker.offset.x) + up * marker.offset.y;
            let half = marker.size * 0.5 * scale.max(0.01);
            let corners = [
                center - right * half.x - up * half.y,
                center + right * half.x - up * half.y,
                center + right * half.x + up * half.y,
                center - right * half.x + up * half.y,
            ];
            let order = [0, 1, 2, 0, 2, 3];
            let alpha = settings.opacity.clamp(0.0, 1.0);

            for (slot, corner) in order.into_iter().enumerate() {
                self.cpu[index * QUAD_VERTICES + slot] = HudVertex {
                    position: corners[corner].to_array(),
                    alpha,
                };
            }
        }
    }

    pub fn reload(&mut self, kit: RenderKit) {
        if let Some(shader) = shader(kit.device, Shaders::Hud.source_fs()) {
            self.pipeline = pipeline(kit, &self.layout, &shader);
            log::debug!("hud reload");
        }
    }

    pub fn prepare(&self, kit: RenderKit) {
        kit.queue
            .write_buffer(&self.vertices, 0, bytemuck::cast_slice(&self.cpu));
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, world: &World, settings: &HudSettings) {
        if !settings.enabled {
            return;
        }

        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &world.group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(0..(MARKER_COUNT * QUAD_VERTICES) as u32, 0..1);
    }
}

fn wrap_angle(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

fn level_rotation(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_z(yaw) * Quat::from_rotation_x(pitch + FRAC_PI_2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_rotation_faces_the_camera_and_stays_upright() {
        for forward in [Vec3::Y, Vec3::X, Vec3::NEG_Y, Vec3::NEG_X] {
            let rot = level_rotation((-forward.x).atan2(forward.y), 0.0);
            assert!((rot * Vec3::NEG_Z - forward).length() < 1.0e-5);
            assert!((rot * Vec3::Y).dot(Vec3::Z) > 0.999);
        }
    }
}

fn vertex_layout() -> VertexBufferLayout<'static> {
    VertexBufferLayout {
        array_stride: size_of::<HudVertex>() as u64,
        step_mode: VertexStepMode::Vertex,
        attributes: &[
            VertexAttribute {
                format: VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            VertexAttribute {
                format: VertexFormat::Float32,
                offset: 12,
                shader_location: 1,
            },
        ],
    }
}

fn shader(device: &Device, source: std::borrow::Cow<'static, str>) -> Option<ShaderModule> {
    let errors = device.push_error_scope(ErrorFilter::Validation);
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("hud"),
        source: ShaderSource::Wgsl(source),
    });
    match pollster::block_on(errors.pop()) {
        Some(errors) => {
            log::warn!("{errors}");
            None
        }
        None => Some(shader),
    }
}

fn fallback_shader(device: &Device) -> ShaderModule {
    device.create_shader_module(ShaderModuleDescriptor {
        label: Some("hud"),
        source: ShaderSource::Wgsl(Shaders::Fallback.source()),
    })
}

fn pipeline(kit: RenderKit, layout: &PipelineLayout, shader: &ShaderModule) -> RenderPipeline {
    kit.device
        .create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("hud"),
            layout: Some(layout),
            vertex: VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[Some(vertex_layout())],
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: kit.multisample,
            fragment: Some(FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: kit.format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
}
