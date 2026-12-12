use std::{f32::consts::TAU, time::Duration};

use glam::Vec3;

use crate::window::Input;

const DEFAULT_PERIOD: f32 = 86_400.0;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Cycle {
    pub phase: f32,
    pub period: f32,
    pub paused: bool,
    pub speed: f32,
}

impl Default for Cycle {
    fn default() -> Self {
        Self {
            phase: 0.0,
            period: DEFAULT_PERIOD,
            paused: false,
            speed: 1.0,
        }
    }
}

impl Cycle {
    pub fn update(&mut self, input: &Input, dt: Duration) {
        let dt = dt.as_secs_f32();
        if input.x || input.day > 0.5 {
            self.phase += dt * 100.0 / self.period();
        }
        if input.z || input.day < -0.5 {
            self.phase -= dt * 100.0 / self.period();
        }
        if !self.paused {
            self.phase += dt * self.speed / self.period();
        }
        self.phase = self.phase.rem_euclid(1.0);
    }

    pub fn sun_dir(&self) -> Vec3 {
        let angle = self.phase.rem_euclid(1.0) * TAU;
        Vec3::new(angle.cos(), 0.0, angle.sin())
    }

    pub fn daylight(&self) -> f32 {
        self.sun_dir().z
    }

    /// 当前昼夜内的时刻，单位秒，0 为午夜。
    pub fn clock(&self) -> f64 {
        ((self.phase.rem_euclid(1.0) + 0.25) % 1.0) as f64 * self.period() as f64
    }

    fn period(&self) -> f32 {
        self.period.max(1.0)
    }
}
