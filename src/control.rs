use std::{f32::consts::*, time::Duration};

use glam::{DVec2, EulerRot, Quat, Vec3};

use crate::{camera::Camera, math::lpc, physics, window::Input};

const AIR_SCALE_HEIGHT: f32 = 8_000.0;
const LIFT_ZERO: f32 = 0.4;
const LIFT_SLOPE: f32 = 4.0;
const LIFT_LIMIT: f32 = 1.5;
const INDUCED_DRAG: f32 = 0.1;
const MAX_STEP: f32 = 0.02;
const WALL_RUN_TIME: f32 = 1.5;
const WALL_RUN_GRAVITY: f32 = 0.25;
const WALL_SLIDE: f32 = 1.0;
const WALL_STICK: f32 = 0.5;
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
    pub wall_jump: f32,
    pub climb: f32,
    pub velocity: Vec3,
    pub grounded: bool,
    pub jump_held: bool,
    pub wall_time: f32,
    pub wall: Option<Vec3>,
    pub wall_jumps: u32,
    pub wall_jump_normal: Vec3,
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
            wall_jump: 4.5,
            climb: 2.5,
            velocity: Vec3::ZERO,
            grounded: false,
            jump_held: false,
            wall_time: WALL_RUN_TIME,
            wall: None,
            wall_jumps: 0,
            wall_jump_normal: Vec3::ZERO,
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
                    wall_jump,
                    climb,
                    velocity,
                    grounded,
                    wall_time,
                    wall,
                    wall_jumps,
                    wall_jump_normal,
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
                let climb_intent = dir.y.clamp(0.0, 1.0);

                let standing = *grounded;
                let mut contact = None;
                *grounded = false;
                for i in 0..steps {
                    let wall = contact.or(*wall).map(|n| n.with_z(0.0).normalize_or_zero());
                    let normal = wall.unwrap_or(Vec3::ZERO);
                    let pressing = wall.is_some_and(|n| wish.dot(n) < -0.05);
                    let support = *grounded || (i == 0 && standing);
                    let climbing = pressing && climb_intent > 0.0 && !support;
                    let running = pressing && !climbing && !support && *wall_time > 0.0;
                    let kick = i == 0 && jumped && !support && normal.length_squared() > 0.0;

                    if kick {
                        velocity.x = normal.x * *wall_jump;
                        velocity.y = normal.y * *wall_jump;
                        velocity.z = *jump;
                        *wall_jumps = wall_jumps.wrapping_add(1);
                        *wall_jump_normal = normal;
                    } else if climbing {
                        let tangent = wish - normal * wish.dot(normal);
                        velocity.x = tangent.x - normal.x * WALL_STICK;
                        velocity.y = tangent.y - normal.y * WALL_STICK;
                        velocity.z = *climb * climb_intent;
                    } else if running {
                        let tangent = wish - normal * wish.dot(normal);
                        velocity.x = tangent.x - normal.x * WALL_STICK;
                        velocity.y = tangent.y - normal.y * WALL_STICK;
                        velocity.z =
                            (velocity.z - *gravity * step * WALL_RUN_GRAVITY).max(-WALL_SLIDE);
                        *wall_time = (*wall_time - step).max(0.0);
                    } else {
                        velocity.x = wish.x;
                        velocity.y = wish.y;
                        velocity.z -= *gravity * step;
                        if i == 0 && jumped && standing {
                            velocity.z = *jump;
                        }
                    }

                    camera.translation += *velocity * step;
                    let contacts = world.resolve(&mut camera.translation, velocity, BODY);
                    *grounded |= contacts.grounded;
                    contact = contacts.wall.or(contact);
                }

                if *grounded {
                    *wall_time = WALL_RUN_TIME;
                }
                *wall = contact;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{camera::Camera, window::Input};
    use std::time::Duration;

    fn pillar() -> physics::Obb {
        physics::Obb {
            center: Vec3::new(0.0, 0.0, 1.35),
            half: Vec3::new(0.5, 0.5, 1.35),
            rotation: Quat::IDENTITY,
        }
    }

    fn rig() -> (Control, Camera) {
        let mut control = Control::default();
        control.control = ControlMode::Walking;
        let mut camera = Camera::default();
        camera.translation = Vec3::new(0.84, 0.0, 2.0);
        camera.rot = Quat::from_rotation_z(FRAC_PI_2);
        (control, camera)
    }

    fn step(control: &mut Control, camera: &mut Camera, input: &Input, world: &physics::World) {
        control.update(camera, input, Duration::from_secs_f32(1.0 / 60.0), world);
    }

    #[test]
    fn wall_run_slows_fall_and_spends_time() {
        let world = physics::World::new(0.0, [pillar()]);
        let (mut control, mut camera) = rig();
        let mut input = Input::default();
        input.w = true;
        for _ in 0..10 {
            step(&mut control, &mut camera, &input, &world);
        }
        assert!(control.walking.wall.is_some());
        assert!(control.walking.velocity.z > -WALL_SLIDE - 0.1);
        assert!(control.walking.wall_time < WALL_RUN_TIME);
    }

    #[test]
    fn climbing_raises_the_eye() {
        let world = physics::World::new(0.0, [pillar()]);
        let (mut control, mut camera) = rig();
        let mut input = Input::default();
        input.w = true;
        input.r = true;
        let start = camera.translation.z;
        for _ in 0..10 {
            step(&mut control, &mut camera, &input, &world);
        }
        assert!(control.walking.velocity.z > 0.0);
        assert!(camera.translation.z > start);
    }

    #[test]
    fn wall_jump_kicks_away_from_the_wall() {
        let world = physics::World::new(0.0, [pillar()]);
        let (mut control, mut camera) = rig();
        let mut input = Input::default();
        input.w = true;
        for _ in 0..5 {
            step(&mut control, &mut camera, &input, &world);
        }
        input.space = true;
        step(&mut control, &mut camera, &input, &world);
        assert!(control.walking.velocity.x > 1.0);
        assert!(control.walking.velocity.z > 0.0);
    }
}
