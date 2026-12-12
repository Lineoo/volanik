use std::time::Duration;

use glam::{Mat4, Vec3};
use wgpu::*;

use crate::{camera::Camera, cloud::CloudsUniform, cycle::Cycle, skybox::SkyboxUniform};

pub struct World {
    pub buffer: Buffer,
    pub group: BindGroup,
}

pub struct WorldGroup {
    pub world: WorldUniform,
    pub clouds: CloudsUniform,
    pub skybox: SkyboxUniform,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
pub struct WorldUniform {
    pub ndc_to_local: Mat4,
    pub local_to_ndc: Mat4,
    pub local_to_world: Mat4,
    pub world_to_local: Mat4,
    pub sun_dir: Vec3,
    pub time: f32,
    pub camera: Vec3,
    _pad: f32,
}

impl World {
    pub fn layout(device: &Device) -> BindGroupLayout {
        device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("world"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        })
    }

    pub fn new(device: &Device, layout: &BindGroupLayout) -> Self {
        let (offsets, size) = World::offset_size(device);

        let buffer = device.create_buffer(&BufferDescriptor {
            label: Some("world"),
            size,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("world"),
            layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &buffer,
                        offset: offsets[0],
                        size: None,
                    }),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &buffer,
                        offset: offsets[1],
                        size: None,
                    }),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &buffer,
                        offset: offsets[2],
                        size: None,
                    }),
                },
            ],
        });

        Self { buffer, group }
    }

    pub fn write(&self, device: &Device, queue: &Queue, data: &WorldGroup) {
        let (offsets, _) = World::offset_size(device);
        queue.write_buffer(&self.buffer, offsets[0], bytemuck::bytes_of(&data.world));
        queue.write_buffer(&self.buffer, offsets[1], bytemuck::bytes_of(&data.clouds));
        queue.write_buffer(&self.buffer, offsets[2], bytemuck::bytes_of(&data.skybox));
    }

    fn offset_size(device: &Device) -> ([u64; 3], u64) {
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let sizes = [
            size_of::<WorldUniform>(),
            size_of::<CloudsUniform>(),
            size_of::<SkyboxUniform>(),
        ];
        let mut offset = 0;
        let offsets = std::array::from_fn(|i| {
            let off = offset;
            offset += (sizes[i] as u64).div_ceil(align) * align;
            off
        });
        (offsets, offset)
    }
}

impl WorldUniform {
    pub fn new(camera: &Camera, cycle: &Cycle, time: Duration, aspect: f32) -> Self {
        WorldUniform {
            ndc_to_local: camera.ndc_to_local(aspect),
            local_to_ndc: camera.local_to_ndc(aspect),
            local_to_world: camera.local_to_world(),
            world_to_local: camera.world_to_local(),
            sun_dir: cycle.sun_dir(),
            time: time.as_secs_f32(),
            camera: camera.translation,
            _pad: 0.0,
        }
    }
}
