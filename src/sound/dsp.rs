//! Small DSP building blocks shared by sound patches.

use std::f32::consts::PI;

use crate::math::lpc;

pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

#[derive(Default)]
pub struct PinkNoise {
    b0: f32,
    b1: f32,
    b2: f32,
}

impl PinkNoise {
    pub fn next(&mut self, white: f32) -> f32 {
        self.b0 = 0.99765 * self.b0 + white * 0.099046;
        self.b1 = 0.96300 * self.b1 + white * 0.296516;
        self.b2 = 0.57000 * self.b2 + white * 1.052691;
        (self.b0 + self.b1 + self.b2 + white * 0.1848) * 0.25
    }
}

/// Topology-preserving state-variable filter (Cytomic form).
#[derive(Default)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
    g: f32,
    k: f32,
    a1: f32,
    a2: f32,
}

impl Svf {
    pub fn set(&mut self, cutoff: f32, q: f32, dt: f32) {
        let cutoff = cutoff.clamp(10.0, 0.45 / dt);
        let g = (PI * cutoff * dt).tan();
        let k = 1.0 / q.max(0.05);
        self.g = g;
        self.k = k;
        self.a1 = 1.0 / (1.0 + g * (g + k));
        self.a2 = g * self.a1;
    }

    pub fn run(&mut self, input: f32) -> (f32, f32, f32) {
        let v3 = input - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a1 * self.g * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        let low = v2;
        let band = v1;
        let high = input - self.k * v1 - v2;
        (low, band, high)
    }
}

#[derive(Default)]
pub struct DcBlocker {
    x: f32,
    y: f32,
}

impl DcBlocker {
    pub fn run(&mut self, x: f32) -> f32 {
        let y = x - self.x + 0.995 * self.y;
        self.x = x;
        self.y = y;
        y
    }
}

/// Stereo echo with cross-fed feedback, returning dry and wet mixed.
pub struct Delay {
    left: Vec<f32>,
    right: Vec<f32>,
    pos: usize,
    time: f32,
    feedback: f32,
    mix: f32,
}

impl Delay {
    pub fn new(time: f32, feedback: f32, mix: f32) -> Self {
        Self {
            left: Vec::new(),
            right: Vec::new(),
            pos: 0,
            time,
            feedback,
            mix,
        }
    }

    pub fn frame(&mut self, left: f32, right: f32, dt: f32) -> (f32, f32) {
        let len = ((self.time / dt) as usize).max(1);
        self.left.resize(len, 0.0);
        self.right.resize(len, 0.0);
        if self.pos >= len {
            self.pos = 0;
        }

        let pos = self.pos;
        let echo_left = self.left[pos];
        let echo_right = self.right[pos];
        self.left[pos] = left + echo_right * self.feedback;
        self.right[pos] = right + echo_left * self.feedback;
        self.pos = (pos + 1) % len;

        (left + echo_left * self.mix, right + echo_right * self.mix)
    }
}

/// Two-octave smoothed random signal in `[-1, 1]`.
pub struct Drift {
    rng: Noise,
    fast: f32,
    fast_target: f32,
    fast_timer: f32,
    slow: f32,
    slow_target: f32,
    slow_timer: f32,
}

impl Drift {
    pub fn new(seed: u32) -> Self {
        Self {
            rng: Noise::new(seed),
            fast: 0.0,
            fast_target: 0.0,
            fast_timer: 0.0,
            slow: 0.0,
            slow_target: 0.0,
            slow_timer: 0.0,
        }
    }

    /// Re-rolls the targets, meant for control-rate updates.
    pub fn block(&mut self, dt: f32) {
        self.fast_timer -= dt;
        if self.fast_timer <= 0.0 {
            self.fast_target = self.rng.next();
            self.fast_timer = 0.4 + self.rng.next().abs() * 1.6;
        }

        self.slow_timer -= dt;
        if self.slow_timer <= 0.0 {
            self.slow_target = self.rng.next();
            self.slow_timer = 3.0 + self.rng.next().abs() * 7.0;
        }
    }

    pub fn frame(&mut self, dt: f32) -> f32 {
        self.fast += (self.fast_target - self.fast) * lpc(dt, 0.55);
        self.slow += (self.slow_target - self.slow) * lpc(dt, 2.5);
        self.fast * 0.55 + self.slow * 0.45
    }
}
