//! Small DSP building blocks shared by sound patches.

use std::f32::consts::PI;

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
    pub fn set(&mut self, cutoff: f32, q: f32, sample_rate: f32) {
        let cutoff = cutoff.clamp(10.0, sample_rate * 0.45);
        let g = (PI * cutoff / sample_rate).tan();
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

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn sample_coeff(tau: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (tau * sample_rate)).exp()
}

pub fn block_coeff(dt: f32, tau: f32) -> f32 {
    1.0 - (-dt / tau).exp()
}
