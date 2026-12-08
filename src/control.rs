use std::{
    f32::consts::{FRAC_PI_2, TAU},
    time::Duration,
};

use glam::{DVec2, EulerRot, Mat3, Mat4, Quat, Vec3};

use crate::{
    atmos::AtmosUniform,
    cloud::CloudsUniform,
    sound::SoundSettings,
    terrain::TerrainSettings,
    wind::WindSettings,
    window::Input,
    world::{WorldGroup, WorldUniform},
};

const DAY_SECONDS: f32 = 86_400.0;
const MAX_SPEED: f32 = 1.0e5;
const MIN_DT: f32 = 1.0e-3;
const SPEED_SMOOTHING: f32 = 0.25;

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Control {
    pub character: Character,
    pub camera: Camera,
    pub cycle: Cycle,
    pub clouds: CloudsUniform,
    pub atmos: AtmosUniform,
    pub terrain: TerrainSettings,
    pub sound: SoundSettings,
    pub wind: WindSettings,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Character {
    pub speed: f32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Camera {
    pub translation: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov: f32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Cycle {
    pub time: Duration,
    pub time_paused: bool,
    pub time_scale: f32,
}

impl Default for Character {
    fn default() -> Self {
        Self { speed: 1000.0 }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            translation: Vec3::new(0.0, 0.0, 8_000.0),
            yaw: 0.0,
            pitch: 1.68,
            roll: 0.0,
            fov: 1.8,
        }
    }
}

impl Default for Cycle {
    fn default() -> Self {
        Self {
            time: Duration::ZERO,
            time_paused: false,
            time_scale: 1.0,
        }
    }
}

impl Camera {
    /// ndc -> world
    pub fn view(&self, aspect: f32) -> Mat4 {
        self.projection(aspect).inverse_or_zero()
    }

    /// ndc -> world
    pub fn world(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.rotation(), self.translation)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.world().inverse()
    }

    fn projection(&self, aspect: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective(self.fov, aspect, 10.0, 15_000_000.0)
    }

    fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::ZXZ, self.yaw, self.pitch, self.roll)
    }

    fn rotation_yaw(&self) -> Quat {
        Quat::from_euler(EulerRot::ZXZ, self.yaw, FRAC_PI_2, 0.0)
    }
}

impl Control {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn world(&self, aspect: f32) -> WorldGroup {
        WorldGroup {
            world: WorldUniform {
                view: self.camera.view(aspect),
                world: self.camera.world(),
                view_projection: self.camera.view_projection(aspect),
                time: self.cycle.time.as_secs_f32(),
                _pad: [0; 3],
            },
            clouds: self.clouds,
            atmos: self.atmos,
        }
    }

    pub fn mouse_delta(&mut self, delta: DVec2) {
        self.camera.yaw -= delta.x as f32 * 0.001;
        self.camera.pitch -= delta.y as f32 * 0.001;
    }

    pub fn update(&mut self, input: &Input, dt: Duration) {
        let mut dir = Vec3::ZERO;
        let scalar = |x: bool| if x { 1f32 } else { 0f32 };
        dir.z -= scalar(input.w);
        dir.z += scalar(input.s);
        dir.x -= scalar(input.a);
        dir.x += scalar(input.d);
        dir.y -= scalar(input.f);
        dir.y += scalar(input.r);

        let rot = Mat3::from_quat(self.camera.rotation_yaw());
        let vel = rot * dir * self.character.speed;
        self.camera.translation += vel * dt.as_secs_f32();

        let roll = scalar(input.q) - scalar(input.e);
        self.camera.roll += roll * dt.as_secs_f32();

        if input.x {
            self.cycle.time = self.cycle.time.saturating_add(dt * 100);
        }
        if input.z {
            self.cycle.time = self.cycle.time.saturating_sub(dt * 100);
        }

        self.clouds.noise_offset.x += dt.as_secs_f32() * 100.0;
        if !self.cycle.time_paused {
            let scaled = dt.mul_f32(self.cycle.time_scale);
            self.cycle.time = self.cycle.time.saturating_add(scaled);
        }

        let dt = dt.as_secs_f32().max(MIN_DT);
        let daylight = (self.cycle.time.as_secs_f32() / DAY_SECONDS * TAU).sin();

        self.wind.listener = self.camera.translation;
        self.wind.speed +=
            (vel.length().min(MAX_SPEED) - self.wind.speed) * (1.0 - (-dt / SPEED_SMOOTHING).exp());
        self.wind.altitude = self.camera.translation.z;
        self.wind.daylight = daylight;
        self.wind.cloud = if self.clouds.enabled > 0.5 {
            self.clouds.density
        } else {
            0.0
        };
        self.wind.yaw = self.camera.yaw;
    }
}
