pub fn block_coeff(dt: f32, tau: f32) -> f32 {
    1.0 - (-dt / tau).exp()
}
