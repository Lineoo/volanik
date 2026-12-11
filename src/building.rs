use std::f32::consts::TAU;

use glam::{Quat, Vec2, Vec3};
use wgpu::*;

use crate::{
    material::Material,
    math::{self, noise},
    mesh::{self, Geometry, Mesh},
    physics::Obb,
    render::RenderKit,
    shaders::Shaders,
    world::World,
};

const TEXTURE_SIZE: u32 = 512;
const TEXTURE_WORLD_SIZE: f32 = 900.0;
const MAX_PILLARS: u32 = 2048;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BuildingSettings {
    pub enabled: bool,
    pub count: u32,
    pub azimuth: f32,
    pub spread: f32,
    pub inner: f32,
    pub outer: f32,
    pub width: f32,
    pub height: f32,
    pub randomness: f32,
    pub seed: f32,
}

impl Default for BuildingSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            count: 48,
            azimuth: 0.0,
            spread: TAU,
            inner: 1_200.0,
            outer: 4_200.0,
            width: 260.0,
            height: 2_400.0,
            randomness: 0.4,
            seed: 7.0,
        }
    }
}

pub struct Building {
    layout: PipelineLayout,
    pipeline: RenderPipeline,
    material: Material,
    mesh: Option<Mesh>,
    shapes: Vec<Obb>,
    built: Option<BuildingSettings>,
}

impl Building {
    pub fn new(kit: RenderKit, world: &BindGroupLayout) -> Self {
        let device = kit.device;
        let material = Material::new(
            device,
            kit.queue,
            "concrete",
            TEXTURE_SIZE,
            TEXTURE_SIZE,
            &concrete(TEXTURE_SIZE),
        );

        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("building"),
            bind_group_layouts: &[Some(world), Some(material.layout())],
            immediate_size: 0,
        });
        let pipeline = create_pipeline(kit, &layout, Shaders::Building.source());

        Self {
            layout,
            pipeline,
            material,
            mesh: None,
            shapes: Vec::new(),
            built: None,
        }
    }

    pub fn prepare(&mut self, kit: RenderKit, settings: &BuildingSettings) {
        if !settings.enabled {
            self.mesh = None;
            self.shapes.clear();
            self.built = None;
            return;
        }
        if self.built.as_ref() == Some(settings) {
            return;
        }

        let mut geometry = Geometry::default();
        self.shapes.clear();
        for pillar in scatter(settings) {
            pillar_geometry(&mut geometry, &pillar);
            self.shapes.push(pillar.shape());
        }
        self.mesh = (!geometry.is_empty()).then(|| Mesh::new(kit.device, "building", &geometry));
        self.built = Some(*settings);
    }

    pub fn shapes(&self) -> &[Obb] {
        &self.shapes
    }

    pub fn reload(&mut self, kit: RenderKit) {
        let device = kit.device;
        let errors = device.push_error_scope(ErrorFilter::Validation);
        let pipeline = create_pipeline(kit, &self.layout, Shaders::Building.source_fs());
        if let Some(errors) = pollster::block_on(errors.pop()) {
            log::warn!("{errors}");
        } else {
            log::debug!("building reload");
            self.pipeline = pipeline;
        }
    }

    pub fn draw(&self, rpass: &mut RenderPass<'_>, world: &World) {
        let Some(mesh) = &self.mesh else {
            return;
        };
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &world.group, &[]);
        rpass.set_bind_group(1, self.material.group(), &[]);
        mesh.draw(rpass);
    }
}

fn create_pipeline(
    kit: RenderKit,
    layout: &PipelineLayout,
    source: std::borrow::Cow<'static, str>,
) -> RenderPipeline {
    let device = kit.device;
    let errors = device.push_error_scope(ErrorFilter::Validation);
    let mut shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("building"),
        source: ShaderSource::Wgsl(source),
    });

    if let Some(errors) = pollster::block_on(errors.pop()) {
        log::warn!("{errors}");
        shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("building"),
            source: ShaderSource::Wgsl(Shaders::Fallback.source()),
        });
    }

    mesh::pipeline(kit, "building", layout, &shader)
}

struct Pillar {
    base: Vec3,
    rotation: Quat,
    width: f32,
    depth: f32,
    height: f32,
}

impl Pillar {
    fn shape(&self) -> Obb {
        Obb {
            center: self.base + self.rotation * Vec3::new(0.0, 0.0, self.height * 0.5),
            half: Vec3::new(self.width * 0.5, self.depth * 0.5, self.height * 0.5),
            rotation: self.rotation,
        }
    }
}

fn scatter(settings: &BuildingSettings) -> Vec<Pillar> {
    let mut rng = Rng::new(settings.seed.to_bits() ^ 0x9e37_79b9);
    let randomness = settings.randomness.clamp(0.0, 1.0);
    let count = settings.count.min(MAX_PILLARS);
    let mut pillars = Vec::with_capacity(count as usize);

    for _ in 0..count {
        let angle = settings.azimuth + (rng.next() - 0.5) * settings.spread;
        let radius = settings.inner + (settings.outer - settings.inner).max(0.0) * rng.next();
        let center = Vec2::new(angle.cos(), angle.sin()) * radius;

        let width = (settings.width * (1.0 + (rng.next() - 0.5) * 1.2 * randomness)).max(1.0);
        let depth = (settings.width * (1.0 + (rng.next() - 0.5) * 1.2 * randomness)).max(1.0);
        let height = (settings.height * (1.0 + (rng.next() - 0.5) * 0.8 * randomness)).max(1.0);

        let yaw = rng.next() * TAU;
        let tilt = (rng.next() - 0.5) * 0.16 * randomness;
        let tilt_angle = rng.next() * TAU;
        let tilt_axis = Vec3::new(tilt_angle.cos(), tilt_angle.sin(), 0.0);
        let rotation = Quat::from_axis_angle(tilt_axis, tilt) * Quat::from_rotation_z(yaw);
        let sink = width.hypot(depth) * 0.5 * tilt.sin().abs();

        pillars.push(Pillar {
            base: Vec3::new(center.x, center.y, -sink),
            rotation,
            width,
            depth,
            height,
        });
    }

    pillars
}

fn pillar_geometry(out: &mut Geometry, pillar: &Pillar) {
    let half_width = pillar.width * 0.5;
    let half_depth = pillar.depth * 0.5;
    let top = pillar.height;
    let scale = 1.0 / TEXTURE_WORLD_SIZE;
    let place = |point: Vec3| pillar.base + pillar.rotation * point;
    let side_uv = |width: f32| {
        [
            [0.0, 0.0],
            [width * scale, 0.0],
            [width * scale, top * scale],
            [0.0, top * scale],
        ]
    };

    let x = half_width;
    let y = half_depth;
    out.quad(
        [
            place(Vec3::new(x, -y, 0.0)),
            place(Vec3::new(x, y, 0.0)),
            place(Vec3::new(x, y, top)),
            place(Vec3::new(x, -y, top)),
        ],
        pillar.rotation * Vec3::X,
        side_uv(pillar.depth * 2.0),
    );
    out.quad(
        [
            place(Vec3::new(-x, y, 0.0)),
            place(Vec3::new(-x, -y, 0.0)),
            place(Vec3::new(-x, -y, top)),
            place(Vec3::new(-x, y, top)),
        ],
        pillar.rotation * Vec3::NEG_X,
        side_uv(pillar.depth * 2.0),
    );
    out.quad(
        [
            place(Vec3::new(x, y, 0.0)),
            place(Vec3::new(-x, y, 0.0)),
            place(Vec3::new(-x, y, top)),
            place(Vec3::new(x, y, top)),
        ],
        pillar.rotation * Vec3::Y,
        side_uv(pillar.width * 2.0),
    );
    out.quad(
        [
            place(Vec3::new(-x, -y, 0.0)),
            place(Vec3::new(x, -y, 0.0)),
            place(Vec3::new(x, -y, top)),
            place(Vec3::new(-x, -y, top)),
        ],
        pillar.rotation * Vec3::NEG_Y,
        side_uv(pillar.width * 2.0),
    );
    out.quad(
        [
            place(Vec3::new(-x, -y, top)),
            place(Vec3::new(x, -y, top)),
            place(Vec3::new(x, y, top)),
            place(Vec3::new(-x, y, top)),
        ],
        pillar.rotation * Vec3::Z,
        [
            [0.0, 0.0],
            [pillar.width * scale, 0.0],
            [pillar.width * scale, pillar.depth * scale],
            [0.0, pillar.depth * scale],
        ],
    );
}

fn concrete(size: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; (size * size * 4) as usize];

    for y in 0..size {
        for x in 0..size {
            let uv = Vec2::new(
                (x as f32 + 0.5) / size as f32,
                (y as f32 + 0.5) / size as f32,
            );
            let broad = noise::fbm_vnoise2c(uv, 3, 5, 11);
            let mottle = noise::fbm_vnoise2c(uv, 6, 4, 23);
            let fine = noise::fbm_vnoise2c(uv, 16, 3, 37);
            let aggregate = noise::worley(uv, 96, 51);
            let pore = noise::worley(uv, 160, 83);
            let grain = noise::hash12s(x as i32, y as i32, 97);

            let mut value = 0.55;
            value += (broad - 0.5) * 0.10;
            value += (mottle - 0.5) * 0.06;
            value += (fine - 0.5) * 0.03;
            value -= math::smoothstep(0.62, 0.86, broad) * 0.06;
            value += math::smoothstep(0.22, 0.0, aggregate) * 0.05;
            value -= math::smoothstep(0.08, 0.0, pore) * 0.10;
            value += (grain - 0.5) * 0.04;

            let value = value.clamp(0.0, 1.0);
            let index = ((y * size + x) * 4) as usize;
            pixels[index] = (value * 255.0 * 1.01).min(255.0) as u8;
            pixels[index + 1] = (value * 255.0 * 0.99) as u8;
            pixels[index + 2] = (value * 255.0 * 0.96) as u8;
            pixels[index + 3] = 255;
        }
    }

    pixels
}

struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / 16_777_216.0
    }
}
