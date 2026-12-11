use std::{f32::consts::*, time::Duration};

use glam::{DVec2, EulerRot, Quat, Vec3};

use crate::{
    camera::Camera,
    math::lpc,
    physics::{self, Walker},
    window::Input,
};

const AIR_SCALE_HEIGHT: f32 = 8_000.0;
const LIFT_ZERO: f32 = 0.4;
const LIFT_SLOPE: f32 = 4.0;
const LIFT_LIMIT: f32 = 1.5;
const INDUCED_DRAG: f32 = 0.1;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Control {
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
    Floating {
        speed: f32,
    },
    Gliding {
        thrust: f32,
        gravity: f32,
        lift: f32,
        drag: f32,
        momentum: Vec3,
    },
    Walking {
        speed: f32,
        gravity: f32,
        jump: f32,
        momentum: Vec3,
        grounded: bool,
        jump_held: bool,
    },
}

impl Default for Control {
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

impl Control {
    pub fn switch_control(&mut self) {
        self.control = match self.control {
            ControlMode::Floating { .. } => ControlMode::Gliding {
                thrust: 20.0,
                gravity: 9.81,
                lift: 0.05,
                drag: 0.02,
                momentum: Vec3::ZERO,
            },
            ControlMode::Gliding { .. } => ControlMode::Walking {
                speed: 1.5,
                gravity: 9.81,
                jump: 3.5,
                momentum: Vec3::ZERO,
                grounded: false,
                jump_held: false,
            },
            ControlMode::Walking { .. } => ControlMode::Floating { speed: 1000.0 },
        };
    }

    pub fn mouse_scroll(&mut self, delta: f32) {
        let factor = (delta * self.scroll_sensitivity).exp();
        match &mut self.control {
            ControlMode::Floating { speed } => {
                *speed *= factor;
            }
            ControlMode::Gliding { thrust, .. } => {
                *thrust *= factor;
            }
            ControlMode::Walking { speed, .. } => {
                *speed *= factor;
            }
        }
    }

    pub fn mouse_delta(&self, camera: &mut Camera, delta: DVec2) {
        let yaw = delta.x as f32 * self.mouse_sensitivity;
        let pitch = delta.y as f32 * self.mouse_sensitivity;
        camera.rot *= Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
    }

    pub fn update(
        &mut self,
        camera: &mut Camera,
        input: &Input,
        dt: Duration,
        world: &physics::World,
    ) -> Vec3 {
        let scalar = |x: bool| if x { 1f32 } else { 0f32 };
        let dir = Vec3::new(
            scalar(input.d) - scalar(input.a),
            scalar(input.r) - scalar(input.f),
            scalar(input.s) - scalar(input.w),
        );

        let target_fov = match self.focus {
            true => self.focus_fov,
            false => self.base_fov,
        };
        camera.fov += (target_fov - camera.fov) * lpc(dt.as_secs_f32(), self.focus_tau);

        let dt = dt.as_secs_f32();
        match &mut self.control {
            ControlMode::Floating { speed } => {
                level_horizon(&mut camera.rot, self.camera_hold_speed);

                let roll = (scalar(input.q) - scalar(input.e)) * self.roll_speed;
                camera.rot *= Quat::from_euler(EulerRot::YXZ, 0.0, 0.0, roll);

                let horizon = horizon(camera.rot);

                let vel = horizon * dir * *speed;
                camera.translation += vel * dt;
                vel
            }
            ControlMode::Gliding {
                thrust,
                gravity,
                lift,
                drag,
                momentum,
            } => {
                let roll = (scalar(input.q) - scalar(input.e)) * self.roll_speed;
                camera.rot *= Quat::from_euler(EulerRot::YXZ, 0.0, 0.0, roll);

                let speed = momentum.length();
                let heading = *momentum / speed.max(1.0e-3);
                let up = camera.rot * Vec3::Y;

                let alpha = (-up.dot(heading)).clamp(-1.0, 1.0).asin();
                let cl = (LIFT_ZERO + LIFT_SLOPE * alpha).clamp(-LIFT_LIMIT, LIFT_LIMIT);
                let stall = alpha.cos();
                let density = (-camera.translation.z.max(0.0) / AIR_SCALE_HEIGHT).exp();
                let drag_coeff = *drag + INDUCED_DRAG * cl * cl;
                let lift_dir = (up - heading * up.dot(heading)).normalize_or_zero();
                let thrust_dir = camera.rot * dir * *thrust;

                let steps = (dt / 0.05).ceil().max(1.0) as u32;
                let step = dt / steps as f32;
                for _ in 0..steps {
                    let q = 0.5 * density * momentum.length_squared();
                    *momentum += (lift_dir * (q * *lift * cl * stall)
                        - heading * (q * *lift * drag_coeff)
                        - Vec3::Z * *gravity)
                        * step;
                    *momentum += thrust_dir * step;
                    camera.translation += *momentum * step;
                }
                *momentum
            }
            ControlMode::Walking {
                speed,
                gravity,
                jump,
                momentum,
                grounded,
                jump_held,
            } => {
                level_horizon(&mut camera.rot, self.camera_hold_speed);

                let dir = Vec3::new(
                    scalar(input.d) - scalar(input.a),
                    0.0,
                    scalar(input.s) - scalar(input.w),
                );
                let jumped = input.space && !*jump_held;
                *jump_held = input.space;

                let mut walker = Walker::new(camera.translation);
                walker.velocity = *momentum;
                walker.grounded = *grounded;
                walker.step(
                    world,
                    horizon(camera.rot) * dir,
                    physics::Walk {
                        speed: *speed,
                        gravity: *gravity,
                        jump: *jump,
                    },
                    jumped,
                    dt,
                );
                camera.translation = walker.position;
                *momentum = walker.velocity;
                *grounded = walker.grounded;
                walker.velocity
            }
        }
    }
}

fn horizon(rot: Quat) -> Quat {
    let angle = (rot * Vec3::Y).angle_to(Vec3::Z, rot * Vec3::X);
    rot * Quat::from_axis_angle(Vec3::X, angle)
}

fn level_horizon(rot: &mut Quat, speed: f32) {
    let lean = (*rot * Vec3::X).dot(Vec3::Z);
    *rot *= Quat::from_axis_angle(Vec3::Z, -lean * FRAC_PI_2 * speed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_levels_horizon() {
        let mut rot = Quat::from_rotation_x(1.2) * Quat::from_rotation_z(0.5);
        let lean = |rot: Quat| (rot * Vec3::X).dot(Vec3::Z).abs();
        let before = lean(rot);
        assert!(before > 0.1);

        for _ in 0..600 {
            level_horizon(&mut rot, 0.01);
        }
        assert!(lean(rot) < before * 1e-3, "{} -> {}", before, lean(rot));
    }
}
