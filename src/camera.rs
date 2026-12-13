use glam::{EulerRot, Mat4, Quat, Vec3};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Camera {
    pub translation: Vec3,
    pub rot: Quat,
    pub fov: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            translation: Vec3::new(0.0, 0.0, 1_000.0),
            rot: Quat::from_euler(EulerRot::ZXZ, 0.0, 1.68, 0.0),
            fov: 1.8,
            near: 10.0,
            far: 1_000_000.0,
        }
    }
}

impl Camera {
    pub fn local_to_ndc(&self, aspect: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective(self.fov, aspect, self.near, self.far)
    }

    pub fn ndc_to_local(&self, aspect: f32) -> Mat4 {
        self.local_to_ndc(aspect).inverse()
    }

    pub fn local_to_world(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.rot, self.translation)
    }

    pub fn world_to_local(&self) -> Mat4 {
        self.local_to_world().inverse()
    }

    pub fn world_to_ndc(&self, aspect: f32) -> Mat4 {
        self.local_to_ndc(aspect) * self.world_to_local()
    }
}
