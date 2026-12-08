use glam::Mat4;
use wgpu::*;

use crate::cloud::CloudsUniform;

pub struct World {
    pub buffer: Buffer,
    pub group: BindGroup,
}

pub struct WorldGroup {
    pub world: WorldUniform,
    pub clouds: CloudsUniform,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
pub struct WorldUniform {
    /// ndc -> camera
    pub view: Mat4,
    /// camera -> world
    pub world: Mat4,
    /// world -> ndc
    pub view_projection: Mat4,
    pub time: f32,
    pub _pad: [u32; 3],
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
            ],
        });

        Self { buffer, group }
    }

    pub fn write(&self, device: &Device, queue: &Queue, data: &WorldGroup) {
        let (offsets, _) = World::offset_size(device);
        queue.write_buffer(&self.buffer, offsets[0], bytemuck::bytes_of(&data.world));
        queue.write_buffer(&self.buffer, offsets[1], bytemuck::bytes_of(&data.clouds));
    }

    fn offset_size(device: &Device) -> ([u64; 2], u64) {
        let align = device.limits().min_uniform_buffer_offset_alignment;
        let mut offset = 0;
        (
            std::array::from_fn(|i| {
                let off = offset;
                let size = match i {
                    0 => size_of::<WorldUniform>(),
                    1 => size_of::<CloudsUniform>(),
                    _ => unreachable!(),
                };
                let size = ((((size as u32).saturating_sub(1)) / align) + align) as u64;
                offset += size;
                off
            }),
            offset,
        )
    }
}
