//! Collision shape primitives.

use glam::{Quat, Vec3};

#[derive(Clone, Copy, PartialEq)]
pub struct Obb {
    pub center: Vec3,
    pub half: Vec3,
    pub rotation: Quat,
}

#[derive(Clone, Copy)]
pub struct Capsule {
    pub center: Vec3,
    pub half: f32,
    pub radius: f32,
}

impl Obb {
    pub fn bounds(self) -> Bounds {
        let extent = (self.rotation * Vec3::X).abs() * self.half.x
            + (self.rotation * Vec3::Y).abs() * self.half.y
            + (self.rotation * Vec3::Z).abs() * self.half.z;
        Bounds {
            min: self.center - extent,
            max: self.center + extent,
        }
    }
}

impl Capsule {
    pub fn bounds(self) -> Bounds {
        let extent = Vec3::new(self.radius, self.radius, self.half + self.radius);
        Bounds {
            min: self.center - extent,
            max: self.center + extent,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    pub fn overlaps(&self, rhs: Bounds) -> bool {
        (self.min).cmple(rhs.max).all() && (self.max).cmpge(rhs.min).all()
    }
}
