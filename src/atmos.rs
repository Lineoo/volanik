use glam::Vec3A;

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct AtmosUniform {
    pub beta_ray: Vec3A,
    pub irradiation: Vec3A,
    pub radius: f32,
    pub scale_height: f32,
    pub _pad: [f32; 2],
}

impl Default for AtmosUniform {
    fn default() -> Self {
        Self {
            beta_ray: Vec3A::new(5.5e-6, 13.0e-6, 22.4e-6),
            irradiation: Vec3A::splat(20.0),
            radius: 100e3,
            scale_height: 8000.0,
            _pad: [0.0; 2],
        }
    }
}
