use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap},
    f32::consts::{FRAC_PI_2, TAU},
    mem::size_of,
};

use glam::{Mat3, Mat4, Vec3, Vec4};
use wgpu::*;

use crate::{
    control::{Camera, Cycle},
    render::RenderKit,
    shaders::Shaders,
};

const GRID: u32 = 16;
const MAX_CHUNKS: usize = 1024;
const MAX_CACHE: usize = 4096;

const FACES: [(Vec3, Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y, Vec3::Z),
    (Vec3::NEG_X, Vec3::Z, Vec3::Y),
    (Vec3::Y, Vec3::Z, Vec3::X),
    (Vec3::NEG_Y, Vec3::X, Vec3::Z),
    (Vec3::Z, Vec3::X, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y, Vec3::X),
];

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
            max_depth: 14,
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
    view_projection: [[f32; 4]; 4],
    camera_radius: [f32; 4],
    center_time: [f32; 4],
    sun_amplitude: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
}

struct Mesh {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Node {
    face: u8,
    depth: u8,
    x: u32,
    y: u32,
}

pub struct Terrain {
    layout: BindGroupLayout,
    pipeline: RenderPipeline,
    uniform: Buffer,
    group: BindGroup,

    vertices: Option<Buffer>,
    indices: Option<Buffer>,
    slot_size: u32,
    index_count: u32,
    slots: u32,
    next_slot: u32,
    free: Vec<u32>,

    settings: Option<TerrainSettings>,
    selected: Vec<Node>,
    cache: HashMap<Node, u32>,
    stats: TerrainStats,
}

impl Terrain {
    pub fn new(kit: RenderKit) -> Self {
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

        let pipeline = pipeline(kit, &layout, Shaders::Terrain.source());

        Self {
            layout,
            pipeline,
            uniform,
            group,
            vertices: None,
            indices: None,
            slot_size: 0,
            index_count: 0,
            slots: 0,
            next_slot: 0,
            free: Vec::new(),
            settings: None,
            selected: Vec::new(),
            cache: HashMap::new(),
            stats: TerrainStats::default(),
        }
    }

    pub fn reload(&mut self, kit: RenderKit) {
        let device = kit.device;
        let errors = device.push_error_scope(ErrorFilter::Validation);
        let new = pipeline(kit, &self.layout, Shaders::Terrain.source_fs());
        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
        } else {
            log::debug!("terrain reload");
            self.pipeline = new;
        }
    }

    pub fn stats(&self) -> TerrainStats {
        self.stats
    }

    pub fn prepare(
        &mut self,
        kit: RenderKit,
        camera: &Camera,
        settings: &TerrainSettings,
        cycle: &Cycle,
    ) {
        if !settings.enabled {
            self.selected.clear();
            self.stats = TerrainStats::default();
            return;
        }

        let view_projection = camera.view_projection(kit.aspect_ratio());
        let time = cycle.time.as_secs_f32();
        let uniform = Uniform {
            view_projection: view_projection.to_cols_array_2d(),
            camera_radius: [
                camera.translation.x,
                camera.translation.y,
                camera.translation.z,
                settings.radius,
            ],
            center_time: [0.0, 0.0, -settings.radius, time],
            sun_amplitude: [
                (time / 86_400.0 * TAU).cos(),
                0.0,
                (time / 86_400.0 * TAU).sin(),
                settings.amplitude,
            ],
        };
        kit.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));

        let changed = self.settings != Some(*settings);
        if changed {
            self.cache.clear();
            self.free.clear();
            self.next_slot = 0;
            self.settings = Some(*settings);
        }

        let selected = select(camera.translation, view_projection, settings);
        if !changed && selected == self.selected {
            return;
        }
        self.selected = selected;
        self.sync(kit.device, kit.queue, settings);
    }

    fn sync(&mut self, device: &Device, queue: &Queue, settings: &TerrainSettings) {
        if self.cache.len() > MAX_CACHE {
            let selected = &self.selected;
            let mut free = Vec::new();
            self.cache.retain(|node, slot| {
                let keep = selected.binary_search(node).is_ok();
                if !keep {
                    free.push(*slot);
                }
                keep
            });
            self.free.extend(free);
        }

        for index in 0..self.selected.len() {
            let node = self.selected[index];
            if self.cache.contains_key(&node) {
                continue;
            }
            let mesh = build(node, settings);
            if self.indices.is_none() {
                self.slot_size = mesh.vertices.len() as u32;
                self.index_count = mesh.indices.len() as u32;
                self.indices = Some(device.create_buffer(&BufferDescriptor {
                    label: Some("terrain_indices"),
                    size: (mesh.indices.len() * size_of::<u32>()) as u64,
                    usage: BufferUsages::INDEX | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
                queue.write_buffer(
                    self.indices.as_ref().unwrap(),
                    0,
                    bytemuck::cast_slice(&mesh.indices),
                );
            } else {
                debug_assert_eq!(self.slot_size as usize, mesh.vertices.len());
                debug_assert_eq!(self.index_count as usize, mesh.indices.len());
            }

            let slot = self.allocate(device, queue);
            queue.write_buffer(
                self.vertices.as_ref().unwrap(),
                slot as u64 * self.slot_size as u64 * size_of::<Vertex>() as u64,
                bytemuck::cast_slice(&mesh.vertices),
            );
            self.cache.insert(node, slot);
        }

        self.stats = TerrainStats {
            chunks: self.selected.len(),
            vertices: self.selected.len() * self.slot_size as usize,
            triangles: self.selected.len() * self.index_count as usize / 3,
        };
        log::debug!(
            "terrain: {} chunks, {} vertices, {} triangles",
            self.stats.chunks,
            self.stats.vertices,
            self.stats.triangles
        );
    }

    fn allocate(&mut self, device: &Device, queue: &Queue) -> u32 {
        if let Some(slot) = self.free.pop() {
            return slot;
        }
        if self.vertices.is_none() {
            self.slots = 256;
            self.vertices = Some(self.arena(device, self.slots));
        } else if self.next_slot == self.slots {
            let old = self.vertices.take().unwrap();
            let slots = self.slots * 2;
            let new = self.arena(device, slots);
            let size = self.slots as u64 * self.slot_size as u64 * size_of::<Vertex>() as u64;
            let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("terrain"),
            });
            encoder.copy_buffer_to_buffer(&old, 0, &new, 0, size);
            queue.submit([encoder.finish()]);
            self.vertices = Some(new);
            self.slots = slots;
        }
        let slot = self.next_slot;
        self.next_slot += 1;
        slot
    }

    fn arena(&self, device: &Device, slots: u32) -> Buffer {
        device.create_buffer(&BufferDescriptor {
            label: Some("terrain_vertices"),
            size: slots as u64 * self.slot_size as u64 * size_of::<Vertex>() as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    pub fn draw(&self, rpass: &mut RenderPass<'_>) {
        let (Some(vertices), Some(indices)) = (&self.vertices, &self.indices) else {
            return;
        };
        if self.index_count == 0 {
            return;
        }

        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &self.group, &[]);
        rpass.set_vertex_buffer(0, vertices.slice(..));
        rpass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
        for node in &self.selected {
            if let Some(slot) = self.cache.get(node) {
                let base = *slot as i32 * self.slot_size as i32;
                rpass.draw_indexed(0..self.index_count, base, 0..1);
            }
        }
    }
}

fn pipeline(
    options: RenderKit,
    layout: &BindGroupLayout,
    source: impl Into<std::borrow::Cow<'static, str>>,
) -> RenderPipeline {
    let device = options.device;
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
            buffers: &[Some(VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: VertexStepMode::Vertex,
                attributes: &[
                    VertexAttribute {
                        format: VertexFormat::Float32x3,
                        offset: 0,
                        shader_location: 0,
                    },
                    VertexAttribute {
                        format: VertexFormat::Float32x3,
                        offset: 12,
                        shader_location: 1,
                    },
                ],
            })],
        },
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: FrontFace::Ccw,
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
        multisample: options.multisample,
        fragment: Some(FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format: options.format,
                blend: None,
                write_mask: ColorWrites::default(),
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    fn new(view_projection: Mat4) -> Self {
        let row = |index: usize| view_projection.row(index);
        let mut planes = [
            row(3) + row(0),
            row(3) - row(0),
            row(3) + row(1),
            row(3) - row(1),
            row(2),
            row(3) - row(2),
        ];
        for plane in &mut planes {
            *plane /= plane.truncate().length().max(1e-6);
        }
        Self { planes }
    }

    fn intersects(&self, center: Vec3, radius: f32) -> bool {
        self.planes
            .iter()
            .all(|plane| plane.truncate().dot(center) + plane.w >= -radius)
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    node: Node,
    error: f32,
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.error == other.error && self.node == other.node
    }
}

impl Eq for Candidate {}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.error
            .total_cmp(&other.error)
            .then_with(|| other.node.cmp(&self.node))
    }
}

fn select(camera: Vec3, view_projection: Mat4, settings: &TerrainSettings) -> Vec<Node> {
    let frustum = Frustum::new(view_projection);
    let mut heap = BinaryHeap::new();
    for face in 0..6 {
        let node = Node {
            face,
            depth: 0,
            x: 0,
            y: 0,
        };
        if visible(node, &frustum, settings) {
            let error = split_error(node, camera, settings).unwrap_or(0.0);
            heap.push(Candidate { node, error });
        }
    }

    let mut leaves = Vec::new();
    while let Some(candidate) = heap.pop() {
        let node = candidate.node;
        let split = candidate.error > 0.0
            && (node.depth as u32) < settings.max_depth
            && leaves.len() + heap.len() + 4 <= MAX_CHUNKS;

        if split {
            for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let node = Node {
                    face: node.face,
                    depth: node.depth + 1,
                    x: node.x * 2 + x,
                    y: node.y * 2 + y,
                };
                if !visible(node, &frustum, settings) {
                    continue;
                }
                let error = split_error(node, camera, settings).unwrap_or(0.0);
                heap.push(Candidate { node, error });
            }
        } else {
            leaves.push(node);
        }
    }
    leaves.sort_unstable();
    leaves
}

fn visible(node: Node, frustum: &Frustum, settings: &TerrainSettings) -> bool {
    let center = Vec3::new(0.0, 0.0, -settings.radius) + node.center_dir() * settings.radius;
    let radius =
        2.0 * settings.radius * (node.angular_extent() * 0.5).sin() + settings.amplitude.abs();
    frustum.intersects(center, radius)
}

fn split_error(node: Node, camera: Vec3, settings: &TerrainSettings) -> Option<f32> {
    let radius = settings.radius;
    if radius <= 0.0 {
        return None;
    }

    let center = Vec3::new(0.0, 0.0, -radius);
    let relative = camera - center;
    let distance_to_center = relative.length();
    let camera_dir = relative / distance_to_center.max(1e-3);
    let patch_dir = node.center_dir();
    let angle = camera_dir.dot(patch_dir).clamp(-1.0, 1.0).acos();
    let angular = node.angular_extent();
    let amplitude = settings.amplitude.abs();

    let surface_distance = if angle <= angular {
        (distance_to_center - radius).max(0.0)
    } else {
        let t = (angle - angular) / angle;
        let boundary = camera_dir.lerp(patch_dir, t).normalize_or_zero();
        camera.distance(center + boundary * radius)
    };
    let distance = (surface_distance - amplitude).max(0.0);
    if distance < radius * 0.0005 {
        return Some(f32::MAX);
    }

    let edge = radius * FRAC_PI_2 / (1u32 << node.depth) as f32;
    let error = edge / distance;
    (error > settings.lod).then_some(error)
}

impl Node {
    fn dir(&self, u: f32, v: f32) -> Vec3 {
        let count = (1u32 << self.depth) as f32;
        let u = -1.0 + 2.0 * (self.x as f32 + u) / count;
        let v = -1.0 + 2.0 * (self.y as f32 + v) / count;
        let (normal, tangent, bitangent) = FACES[self.face as usize];
        (normal + tangent * u + bitangent * v).normalize()
    }

    fn center_dir(&self) -> Vec3 {
        self.dir(0.5, 0.5)
    }

    fn angular_extent(&self) -> f32 {
        let center = self.center_dir();
        let corners = [
            self.dir(0.0, 0.0),
            self.dir(1.0, 0.0),
            self.dir(0.0, 1.0),
            self.dir(1.0, 1.0),
        ];
        corners
            .iter()
            .map(|corner| center.dot(*corner).clamp(-1.0, 1.0).acos())
            .fold(0.0, f32::max)
    }
}

fn build(node: Node, settings: &TerrainSettings) -> Mesh {
    let radius = settings.radius;
    let center = Vec3::new(0.0, 0.0, -radius);
    let n = GRID as usize + 1;

    let mut positions = Vec::with_capacity(n * n);
    for j in 0..=GRID {
        for i in 0..=GRID {
            let dir = node.dir(i as f32 / GRID as f32, j as f32 / GRID as f32);
            let height = height(dir, settings);
            positions.push(center + dir * (radius + height));
        }
    }

    let mut vertices = Vec::with_capacity(n * n);
    for j in 0..=GRID as usize {
        for i in 0..=GRID as usize {
            let i0 = i.saturating_sub(1);
            let i1 = (i + 1).min(GRID as usize);
            let j0 = j.saturating_sub(1);
            let j1 = (j + 1).min(GRID as usize);

            let du = positions[j * n + i1] - positions[j * n + i0];
            let dv = positions[j1 * n + i] - positions[j0 * n + i];
            let normal = du.cross(dv).normalize_or_zero();
            vertices.push(Vertex {
                position: positions[j * n + i].to_array(),
                normal: normal.to_array(),
            });
        }
    }

    let mut indices = Vec::with_capacity(GRID as usize * GRID as usize * 6);
    for j in 0..GRID as usize {
        for i in 0..GRID as usize {
            let a = (j * n + i) as u32;
            let b = a + 1;
            let c = a + n as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }

    let cell = (positions[1] - positions[0])
        .length()
        .max((positions[n] - positions[0]).length());
    let skirt = (cell * 2.5).min(settings.amplitude.abs() * 0.8).max(0.5);

    let mut border = Vec::with_capacity(GRID as usize * 4);
    for i in 0..=GRID as usize {
        border.push(i);
    }
    for j in 1..=GRID as usize {
        border.push(j * n + GRID as usize);
    }
    for i in (0..GRID as usize).rev() {
        border.push(GRID as usize * n + i);
    }
    for j in (1..GRID as usize).rev() {
        border.push(j * n);
    }

    let border_vertices = border.len();
    for index in border.iter().copied() {
        let position = positions[index];
        let dir = (position - center).normalize_or_zero();
        let normal = vertices[index].normal;
        vertices.push(Vertex {
            position: (position - dir * skirt).to_array(),
            normal,
        });
    }

    for k in 0..border_vertices {
        let outer_a = border[k] as u32;
        let outer_b = border[(k + 1) % border_vertices] as u32;
        let inner_a = (vertices.len() - border_vertices + k) as u32;
        let inner_b = (vertices.len() - border_vertices + (k + 1) % border_vertices) as u32;
        indices.extend_from_slice(&[outer_a, inner_a, outer_b, outer_b, inner_a, inner_b]);
    }

    Mesh { vertices, indices }
}

fn height(dir: Vec3, settings: &TerrainSettings) -> f32 {
    let seed = settings.seed.to_bits();
    let p = dir * settings.frequency + Vec3::splat(settings.seed * 0.137);
    let base = fbm(p, 5, seed);
    let ridge = 1.0 - (fbm(p * 2.7 + Vec3::splat(11.3), 4, seed ^ 0x9e3779b9) * 2.0 - 1.0).abs();
    let shape = base * 0.7 + ridge * 0.3;
    (shape - 0.47) * 2.0 * settings.amplitude
}

fn fbm(mut p: Vec3, octaves: u32, seed: u32) -> f32 {
    const ROT: Mat3 = Mat3::from_cols(
        Vec3::new(0.00, 0.80, 0.60),
        Vec3::new(-0.80, 0.36, -0.48),
        Vec3::new(-0.60, -0.48, 0.64),
    );

    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    for octave in 0..octaves {
        sum += value_noise(p, seed ^ octave.wrapping_mul(0x85ebca6b)) * amp;
        norm += amp;
        p = ROT * p * 2.03 + Vec3::splat(17.17 + octave as f32 * 3.71);
        amp *= 0.5;
    }
    sum / norm
}

fn value_noise(p: Vec3, seed: u32) -> f32 {
    let cell = p.floor();
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let x = cell.x as i32;
    let y = cell.y as i32;
    let z = cell.z as i32;

    let n000 = hash(x, y, z, seed);
    let n100 = hash(x + 1, y, z, seed);
    let n010 = hash(x, y + 1, z, seed);
    let n110 = hash(x + 1, y + 1, z, seed);
    let n001 = hash(x, y, z + 1, seed);
    let n101 = hash(x + 1, y, z + 1, seed);
    let n011 = hash(x, y + 1, z + 1, seed);
    let n111 = hash(x + 1, y + 1, z + 1, seed);

    let x00 = n000 + (n100 - n000) * u.x;
    let x10 = n010 + (n110 - n010) * u.x;
    let x01 = n001 + (n101 - n001) * u.x;
    let x11 = n011 + (n111 - n011) * u.x;
    let y0 = x00 + (x10 - x00) * u.y;
    let y1 = x01 + (x11 - x01) * u.y;
    y0 + (y1 - y0) * u.z
}

fn hash(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8da6b343)
        .wrapping_add((y as u32).wrapping_mul(0xd8163841))
        .wrapping_add((z as u32).wrapping_mul(0xcb1ab31f))
        .wrapping_add(seed);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    (h & 0x00ff_ffff) as f32 / 0x00ff_ffff as f32
}
