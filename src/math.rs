pub mod noise;
pub mod shape;

/// `value += (target - value) * lpc(dt, tau);`
pub fn lpc(dt: f32, tau: f32) -> f32 {
    1.0 - (-dt / tau).exp()
}

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
