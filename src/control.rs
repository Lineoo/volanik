use std::{f32::consts::*, time::Duration};

use glam::{DVec2, EulerRot, Mat3, Quat, Vec3};

use crate::{
    camera::Camera,
    math::{lpc, shape::Capsule},
    physics::Physics,
    window::Input,
};

const AIR_SCALE_HEIGHT: f32 = 8_000.0;
const LIFT_ZERO: f32 = 0.4;
const LIFT_SLOPE: f32 = 4.0;
const LIFT_LIMIT: f32 = 1.5;
const INDUCED_DRAG: f32 = 0.1;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Control {
    pub camera_level_speed: f32,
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
    pub wall_speed: f32,
    pub climb_speed: f32,
    pub gravity: f32,
    pub jump_speed: f32,
    pub wall_jump_speed: Vec3,
    pub air_recover: f32,
    pub grab_vel: f32,
    pub climb: f32,
    // runtime
    pub velocity: Vec3,
    pub jump_held: bool,
    pub mode: WalkingMode,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum WalkingMode {
    Air { add: Vec3, auth: f32 },
    Grounded { normal: Vec3 },
    WallLeft { normal: Vec3 },
    WallRight { normal: Vec3 },
    WallFront { normal: Vec3 },
    WallBack { normal: Vec3 },
}

impl Default for Floating {
    fn default() -> Self {
        Self { speed: 100.0 }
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
            speed: 6.0,
            wall_speed: 8.0,
            climb_speed: 0.2,
            gravity: 9.81,
            jump_speed: 3.5,
            wall_jump_speed: Vec3::new(6.0, 4.5, 0.0),
            air_recover: 0.3,
            grab_vel: 1.0,
            climb: 2.5,
            velocity: Vec3::ZERO,
            jump_held: false,
            mode: WalkingMode::Air {
                add: Vec3::ZERO,
                auth: 0.0,
            },
        }
    }
}

impl Default for Control {
    fn default() -> Self {
        Self {
            camera_level_speed: 0.05,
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
        physics: &Physics,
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
                camera.rot = keep_level(camera.rot, self.camera_level_speed);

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
                camera.rot *= Quat::from_euler(EulerRot::YXZ, 0.0, 0.0, -roll);
                camera.rot = keep_level(camera.rot, self.camera_level_speed);

                // plane move
                match self.walking.mode {
                    WalkingMode::Air { add, auth } => {
                        let wish_dir = horizon(camera.rot) * dir.with_y(0.0);
                        let wish_vel = wish_dir * self.walking.speed * (1.0 - auth) + add * auth;
                        let vert_vel = self.walking.velocity.z - self.walking.gravity * dt;
                        self.walking.velocity = wish_vel.with_z(vert_vel);
                    }
                    WalkingMode::Grounded { normal } => {
                        let left = (normal).cross(horizon(camera.rot) * Vec3::NEG_Z);
                        let front = (left).cross(normal);
                        let wish_dir = Mat3::from_cols(-left, Vec3::ZERO, -front) * dir;
                        let wish_vel =
                            wish_dir * self.walking.speed - normal * self.walking.grab_vel;
                        self.walking.velocity = wish_vel;
                    }
                    WalkingMode::WallLeft { normal } => {
                        let back = (normal).cross(Vec3::Z);
                        let up = (back).cross(normal);
                        let wish_dir = Mat3::from_cols(normal, up, back) * dir;
                        let wish_vel =
                            wish_dir * self.walking.wall_speed - normal * self.walking.grab_vel;
                        self.walking.velocity = wish_vel;
                    }
                    WalkingMode::WallRight { normal } => {
                        let front = (normal).cross(Vec3::Z);
                        let up = (front).cross(normal);
                        let wish_dir = Mat3::from_cols(-normal, up, -front) * dir;
                        let wish_vel =
                            wish_dir * self.walking.wall_speed - normal * self.walking.grab_vel;
                        self.walking.velocity = wish_vel;
                    }
                    WalkingMode::WallFront { normal } => {
                        let left = normal.cross(Vec3::Z);
                        let up = left.cross(normal);
                        let wish_dir = Mat3::from_cols(-left, Vec3::ZERO, -up) * dir;
                        let wish_vel =
                            wish_dir * self.walking.wall_speed - normal * self.walking.grab_vel;
                        self.walking.velocity = wish_vel;
                    }
                    WalkingMode::WallBack { normal } => {
                        let right = normal.cross(Vec3::Z);
                        let up = right.cross(normal);
                        let wish_dir = Mat3::from_cols(right, Vec3::ZERO, up) * dir;
                        let wish_vel =
                            wish_dir * self.walking.wall_speed - normal * self.walking.grab_vel;
                        self.walking.velocity = wish_vel;
                    }
                }

                let jump_pressed = input.space || input.pad_jump;
                let just_jumped = jump_pressed && !self.walking.jump_held;
                self.walking.jump_held = jump_pressed;

                // jump
                match just_jumped.then_some(self.walking.mode) {
                    Some(WalkingMode::Air { .. }) => {
                        // cannot jump
                    }
                    Some(WalkingMode::Grounded { normal }) => {
                        self.walking.velocity = normal * self.walking.jump_speed;
                        self.walking.mode = WalkingMode::Air {
                            add: Vec3::ZERO,
                            auth: 0.0,
                        };
                    }
                    Some(WalkingMode::WallLeft { normal }) => {
                        let back = (normal).cross(Vec3::Z);
                        let up = (back).cross(normal);
                        let mat = Mat3::from_cols(normal, up, back);
                        let add = mat * self.walking.wall_jump_speed
                            + self.walking.velocity.project_onto(-back);
                        self.walking.velocity = add;
                        self.walking.mode = WalkingMode::Air { add, auth: 1.0 };
                    }
                    Some(WalkingMode::WallRight { normal }) => {
                        let front = (normal).cross(Vec3::Z);
                        let up = (front).cross(normal);
                        let mat = Mat3::from_cols(normal, up, -front);
                        let add = mat * self.walking.wall_jump_speed
                            + self.walking.velocity.project_onto(front);
                        self.walking.velocity = add;
                        self.walking.mode = WalkingMode::Air { add, auth: 1.0 };
                    }
                    Some(WalkingMode::WallFront { normal }) => {
                        let left = normal.cross(Vec3::Z);
                        let up = left.cross(normal);
                        let mat = Mat3::from_cols(normal, up, Vec3::ZERO);
                        let add = mat * self.walking.wall_jump_speed;
                        self.walking.velocity = add;
                        self.walking.mode = WalkingMode::Air { add, auth: 1.0 };
                    }
                    Some(WalkingMode::WallBack { normal }) => {
                        let right = normal.cross(Vec3::Z);
                        let up = right.cross(normal);
                        let mat = Mat3::from_cols(normal, up, Vec3::ZERO);
                        let add = mat * self.walking.wall_jump_speed;
                        self.walking.velocity = add;
                        self.walking.mode = WalkingMode::Air { add, auth: 1.0 };
                    }
                    None => {}
                }

                // TODO sweep sematic
                let motion = physics.sweep(self.body(camera), self.walking.velocity * dt);
                camera.translation += motion.translation;

                for &normal in &motion.normals {
                    if normal.dot(horizon(camera.rot) * Vec3::Z) > 0.1 {
                        self.walking.mode = WalkingMode::WallFront { normal }
                    } else if normal.dot(horizon(camera.rot) * Vec3::NEG_Z) > 0.1 {
                        self.walking.mode = WalkingMode::WallBack { normal }
                    }
                }

                for &normal in &motion.normals {
                    if normal.dot(horizon(camera.rot) * Vec3::X) > 0.8 {
                        self.walking.mode = WalkingMode::WallLeft { normal }
                    } else if normal.dot(horizon(camera.rot) * Vec3::NEG_X) > 0.8 {
                        self.walking.mode = WalkingMode::WallRight { normal }
                    }
                }

                for &normal in &motion.normals {
                    if normal.z > 0.5 {
                        self.walking.mode = WalkingMode::Grounded { normal };
                    }
                }

                if motion.normals.is_empty() {
                    if let WalkingMode::Air { add, auth } = self.walking.mode {
                        self.walking.mode = WalkingMode::Air {
                            add,
                            auth: auth * (1.0 - lpc(dt, self.walking.air_recover)),
                        }
                    } else {
                        self.walking.mode = WalkingMode::Air {
                            add: Vec3::ZERO,
                            auth: 0.0,
                        }
                    }
                }

                self.walking.velocity
            }
        }
    }

    fn body(&self, camera: &Camera) -> Capsule {
        Capsule {
            center: camera.translation - Vec3::Z * 0.600,
            radius: 0.35,
            half: 0.675,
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
