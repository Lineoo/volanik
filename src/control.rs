use std::{f32::consts::*, time::Duration};

use glam::{DVec2, EulerRot, Quat, Vec3};

use crate::{camera::Camera, math::lpc, physics, window::Input};

const AIR_SCALE_HEIGHT: f32 = 8_000.0;
const LIFT_ZERO: f32 = 0.4;
const LIFT_SLOPE: f32 = 4.0;
const LIFT_LIMIT: f32 = 1.5;
const INDUCED_DRAG: f32 = 0.1;
const MAX_STEP: f32 = 0.02;
const BODY: physics::Capsule = physics::Capsule {
    eye_height: 1.7,
    radius: 0.35,
};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Control {
    pub camera_hold_speed: f32,
    pub roll_speed: f32,
    pub scroll_sensitivity: f32,
    pub mouse_sensitivity: f32,
    pub stick_sensitivity: f32,
    pub stick_deadzone: f32,
    pub control: ControlMode,
    pub floating: Floating,
    pub gliding: Gliding,
    pub walking: Walking,
    pub focus: bool,
    pub focus_tau: f32,
    pub base_fov: f32,
    pub focus_fov: f32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum ControlMode {
    Floating,
    Gliding,
    Walking,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Floating {
    pub speed: f32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Gliding {
    pub thrust: f32,
    pub gravity: f32,
    pub lift: f32,
    pub drag: f32,
    pub momentum: Vec3,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Walking {
    pub speed: f32,
    pub gravity: f32,
    pub jump: f32,
    pub velocity: Vec3,
    pub grounded: bool,
    pub jump_held: bool,
}

impl Default for Floating {
    fn default() -> Self {
        Self { speed: 1000.0 }
    }
}

impl Default for Gliding {
    fn default() -> Self {
        Self {
            thrust: 20.0,
            gravity: 9.81,
            lift: 0.05,
            drag: 0.02,
            momentum: Vec3::ZERO,
        }
    }
}

impl Default for Walking {
    fn default() -> Self {
        Self {
            speed: 1.5,
            gravity: 9.81,
            jump: 3.5,
            velocity: Vec3::ZERO,
            grounded: false,
            jump_held: false,
        }
    }
}

impl Default for Control {
    fn default() -> Self {
        Self {
            camera_hold_speed: 0.01,
            roll_speed: 0.01,
            scroll_sensitivity: 0.001,
            mouse_sensitivity: 0.001,
            stick_sensitivity: 2.2,
            stick_deadzone: 0.15,
            control: ControlMode::Floating,
            floating: Floating::default(),
            gliding: Gliding::default(),
            walking: Walking::default(),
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
            ControlMode::Floating => ControlMode::Gliding,
            ControlMode::Gliding => ControlMode::Walking,
            ControlMode::Walking => ControlMode::Floating,
        };
    }

    pub fn mouse_scroll(&mut self, delta: f32) {
        let factor = (delta * self.scroll_sensitivity).exp();
        let speed = match self.control {
            ControlMode::Floating => &mut self.floating.speed,
            ControlMode::Gliding => &mut self.gliding.thrust,
            ControlMode::Walking => &mut self.walking.speed,
        };
        *speed *= factor;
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
            scalar(input.d) - scalar(input.a) + input.stick.x,
            scalar(input.r) - scalar(input.f) + input.lift,
            scalar(input.s) - scalar(input.w) - input.stick.y,
        );

        let target_fov = match self.focus || input.pad_focus {
            true => self.focus_fov,
            false => self.base_fov,
        };
        camera.fov += (target_fov - camera.fov) * lpc(dt.as_secs_f32(), self.focus_tau);

        let dt = dt.as_secs_f32();
        let look = input.look * (self.stick_sensitivity * dt);
        camera.rot *= Quat::from_euler(EulerRot::YXZ, -look.x, look.y, 0.0);
        let roll = (scalar(input.q) - scalar(input.e) + input.roll) * self.roll_speed;
        match self.control {
            ControlMode::Floating => {
                let speed = self.floating.speed;
                camera.rot *= Quat::from_euler(EulerRot::YXZ, 0.0, 0.0, roll);
                camera.rot = keep_level(camera.rot, self.camera_hold_speed);

                let vel = horizon(camera.rot) * dir * speed;
                camera.translation += vel * dt;
                vel
            }
            ControlMode::Gliding => {
                let Gliding {
                    thrust,
                    gravity,
                    lift,
                    drag,
                    momentum,
                } = &mut self.gliding;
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
            ControlMode::Walking => {
                let Walking {
                    jump_held,
                    speed,
                    gravity,
                    jump,
                    velocity,
                    grounded,
                } = &mut self.walking;
                camera.rot *= Quat::from_euler(EulerRot::YXZ, 0.0, 0.0, -roll);
                camera.rot = keep_level(camera.rot, self.camera_hold_speed);

                let jump_pressed = input.space || input.pad_jump;
                let jumped = jump_pressed && !*jump_held;
                *jump_held = jump_pressed;

                let travel = velocity.length().max(*speed) * dt;
                let steps = (dt / MAX_STEP)
                    .ceil()
                    .max(travel / (BODY.radius * 0.5))
                    .clamp(1.0, 256.0) as u32;
                let step = dt / steps as f32;
                let wish_dir = dir.with_y(0.0);
                let wish = horizon(camera.rot)
                    * wish_dir.normalize_or_zero()
                    * (*speed * wish_dir.length().min(1.0));
                let jumped = jumped && *grounded;

                *grounded = false;
                for i in 0..steps {
                    velocity.x = wish.x;
                    velocity.y = wish.y;
                    if i == 0 && jumped {
                        velocity.z = *jump;
                    }
                    velocity.z -= *gravity * step;
                    camera.translation += *velocity * step;
                    *grounded |= world.resolve(&mut camera.translation, velocity, BODY);
                }

                *velocity
            }
        }
    }
}

fn horizon(rot: Quat) -> Quat {
    let angle = (rot * Vec3::Y).angle_to(Vec3::Z, rot * Vec3::X);
    rot * Quat::from_axis_angle(Vec3::X, angle)
}

fn keep_level(rot: Quat, speed: f32) -> Quat {
    let lean = (rot * Vec3::X).dot(Vec3::Z);
    rot * Quat::from_axis_angle(Vec3::Z, -lean * FRAC_PI_2 * speed)
}
