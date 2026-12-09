use std::{f32::consts::*, time::Duration};

use glam::{DVec2, EulerRot, Mat4, Quat, Vec3};

use crate::{math::block_coeff, window::Input};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Character {
    pub camera_hold_speed: f32,
    pub roll_speed: f32,
    pub scroll_sensitivity: f32,
    pub mouse_sensitivity: f32,
    pub control: ControlMode,
    pub focus: bool,
    pub focus_tau: f32,
    pub base_fov: f32,
    pub focus_fov: f32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum ControlMode {
    Floating { speed: f32 },
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Camera {
    pub translation: Vec3,
    pub rot: Quat,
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
        Self {
            camera_hold_speed: 0.01,
            roll_speed: 0.01,
            scroll_sensitivity: 0.001,
            mouse_sensitivity: 0.001,
            control: ControlMode::Floating { speed: 1000.0 },
            focus: false,
            focus_tau: 0.1,
            base_fov: 1.8,
            focus_fov: 0.4,
        }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            translation: Vec3::new(0.0, 0.0, 8_000.0),
            rot: Quat::from_euler(EulerRot::ZXZ, 0.0, 1.68, 0.0),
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
        Mat4::from_rotation_translation(self.rot, self.translation)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.world().inverse()
    }

    fn projection(&self, aspect: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective(self.fov, aspect, 10.0, 15_000_000.0)
    }

    pub fn mouse_delta(&mut self, character: &Character, delta: DVec2) {
        let yaw = delta.x as f32 * character.mouse_sensitivity;
        let pitch = delta.y as f32 * character.mouse_sensitivity;
        self.rot *= Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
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

        self.rot *= Quat::from_axis_angle(
            Vec3::Z,
            -(self.rot * Vec3::X).dot(Vec3::Z) * FRAC_PI_2 * character.camera_hold_speed,
        );

        let roll = (scalar(input.q) - scalar(input.e)) * character.roll_speed;
        self.rot *= Quat::from_euler(EulerRot::YXZ, 0.0, 0.0, roll);

        let target_fov = match character.focus {
            true => character.focus_fov,
            false => character.base_fov,
        };
        self.fov += (target_fov - self.fov) * block_coeff(dt.as_secs_f32(), character.focus_tau);

        let angle = (self.rot * Vec3::Y).angle_to(Vec3::Z, self.rot * Vec3::X);
        let horizon = self.rot * Quat::from_axis_angle(Vec3::X, angle);

        match character.control {
            ControlMode::Floating { speed } => {
                let vel = horizon * dir * speed;
                self.translation += vel * dt.as_secs_f32();
                vel
            }
        }
    }
}

impl Character {
    pub fn mouse_scroll(&mut self, delta: f32) {
        match &mut self.control {
            ControlMode::Floating { speed } => {
                *speed *= (delta * self.scroll_sensitivity).exp();
            }
        }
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
