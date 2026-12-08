use std::{f32::consts::FRAC_PI_2, time::Duration};

use glam::{DVec2, EulerRot, Mat3, Mat4, Quat, Vec3};

use crate::window::Input;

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

    pub fn mouse_delta(&mut self, delta: DVec2) {
        self.yaw -= delta.x as f32 * 0.001;
        self.pitch -= delta.y as f32 * 0.001;
    }

    pub fn update(&mut self, character: &Character, input: &Input, dt: Duration) -> Vec3 {
        let mut dir = Vec3::ZERO;
        let scalar = |x: bool| if x { 1f32 } else { 0f32 };
        dir.z -= scalar(input.w);
        dir.z += scalar(input.s);
        dir.x -= scalar(input.a);
        dir.x += scalar(input.d);
        dir.y -= scalar(input.f);
        dir.y += scalar(input.r);

        let rot = Mat3::from_quat(self.rotation_yaw());
        let vel = rot * dir * character.speed;
        self.translation += vel * dt.as_secs_f32();

        let roll = scalar(input.q) - scalar(input.e);
        self.roll += roll * dt.as_secs_f32();

        vel
    }
}

impl Cycle {
    pub fn update(&mut self, input: &Input, dt: Duration) {
        if input.x {
            self.time = self.time.saturating_add(dt * 100);
        }
        if input.z {
            self.time = self.time.saturating_sub(dt * 100);
        }
        if !self.time_paused {
            let scaled = dt.mul_f32(self.time_scale);
            self.time = self.time.saturating_add(scaled);
        }
    }
}
