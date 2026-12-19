use std::{f64::consts::TAU, time::Duration};

use glam::Vec3;

use crate::window::Input;

const DEFAULT_PERIOD: f64 = 86_400.0;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Cycle {
    pub time: f64,
    pub period: f64,
    pub paused: bool,
    pub speed: f64,
}

impl Default for Cycle {
    fn default() -> Self {
        Self {
            time: 0.25 * DEFAULT_PERIOD,
            period: DEFAULT_PERIOD,
            paused: false,
            speed: 1.0,
        }
    }
}

impl Cycle {
    pub fn update(&mut self, input: &Input, real_dt: Duration) -> f64 {
        let real_dt = real_dt.as_secs_f64();
        let mut cycle_dt = 0.0;
        if !self.paused {
            cycle_dt += real_dt * self.speed;
        }
        if input.x || input.day > 0.5 {
            cycle_dt += real_dt * 100.0;
        }
        if input.z || input.day < -0.5 {
            cycle_dt -= real_dt * 100.0;
        }
        self.time += cycle_dt;
        cycle_dt
    }

    pub fn sun_dir(&self) -> Vec3 {
        let angle = self.phase() * TAU;
        Vec3::new(angle.sin() as f32, 0.0, -angle.cos() as f32)
    }

    pub fn daylight(&self) -> f32 {
        self.sun_dir().z
    }

    pub fn phase(&self) -> f64 {
        (self.time).rem_euclid(self.period) / self.period
    }

    pub fn set_phase(&mut self, phase: f64) {
        self.time = self.time - (self.time).rem_euclid(self.period) + phase * self.period;
    }
}
