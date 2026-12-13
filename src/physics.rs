//! Collision geometry: oriented boxes and vertical capsule resolution.

use glam::{Quat, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct Obb {
    pub center: Vec3,
    pub half: Vec3,
    pub rotation: Quat,
}

/// Vertical capsule used as a character's collision proxy.
#[derive(Clone, Copy, Debug)]
pub struct Capsule {
    /// Distance from the bottom of the capsule to the eye.
    pub eye_height: f32,
    pub radius: f32,
}

/// Surfaces touched while resolving a capsule.
#[derive(Default)]
pub struct Contacts {
    pub grounded: bool,
    /// Normal of the most opposed non-floor surface, pointing away from it.
    pub wall: Option<Vec3>,
}

pub struct World {
    pub ground: f32,
    pub shapes: Vec<Obb>,
}

impl World {
    pub fn new(ground: f32, shapes: impl IntoIterator<Item = Obb>) -> Self {
        Self {
            ground,
            shapes: shapes.into_iter().collect(),
        }
    }

    /// Resolves a capsule out of the world and cancels velocity into the
    /// surfaces it touches. `eye` is the top sphere center.
    pub fn resolve(&self, eye: &mut Vec3, velocity: &mut Vec3, body: Capsule) -> Contacts {
        let mut contacts = Contacts::default();
        let mut wall: Option<(Vec3, f32)> = None;
        for _ in 0..4 {
            let mut hit = false;
            for shape in &self.shapes {
                if let Some((normal, into)) = resolve_shape(shape, eye, velocity, body) {
                    hit = true;
                    if normal.z > 0.5 {
                        contacts.grounded = true;
                    } else if normal.z.abs() < 0.5 && wall.is_none_or(|(_, best)| into < best) {
                        wall = Some((normal, into));
                    }
                }
            }
            if !hit {
                break;
            }
        }
        contacts.wall = wall.map(|(normal, _)| normal);
        if eye.z - body.eye_height <= self.ground {
            eye.z = self.ground + body.eye_height;
            if velocity.z < 0.0 {
                velocity.z = 0.0;
            }
            contacts.grounded = true;
        }
        contacts
    }
}

fn resolve_shape(
    shape: &Obb,
    eye: &mut Vec3,
    velocity: &mut Vec3,
    body: Capsule,
) -> Option<(Vec3, f32)> {
    let torso = *eye - Vec3::Z * (body.eye_height - body.radius);
    let to_local = shape.rotation.conjugate();
    let a = to_local * (torso - shape.center);
    let b = to_local * (*eye - shape.center);
    let (point, box_point) = segment_box(a, b, shape.half);
    let offset = point - box_point;
    let distance = offset.length();

    if distance >= body.radius {
        return None;
    }

    let (normal, signed_distance) = match distance > 1e-4 {
        true => (shape.rotation * (offset / distance), distance),
        false => {
            let (local, depth) = inside_normal(point, shape.half);
            (shape.rotation * local, -depth)
        }
    };

    *eye += normal * (body.radius - signed_distance);
    let into = velocity.dot(normal);
    if into < 0.0 {
        *velocity -= normal * into;
    }
    Some((normal, into))
}

fn segment_box(a: Vec3, b: Vec3, half: Vec3) -> (Vec3, Vec3) {
    let distance = |t: f32| {
        let point = a.lerp(b, t);
        point.distance_squared(point.clamp(-half, half))
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let m1 = low + (high - low) / 3.0;
        let m2 = high - (high - low) / 3.0;
        if distance(m1) <= distance(m2) {
            high = m2;
        } else {
            low = m1;
        }
    }
    let point = a.lerp(b, (low + high) * 0.5);
    (point, point.clamp(-half, half))
}

fn inside_normal(point: Vec3, half: Vec3) -> (Vec3, f32) {
    let mut normal = Vec3::ZERO;
    let mut depth = f32::INFINITY;
    for axis in 0..3 {
        let d = half[axis] - point[axis].abs();
        if d < depth {
            depth = d;
            normal = Vec3::ZERO;
            normal[axis] = if point[axis] >= 0.0 { 1.0 } else { -1.0 };
        }
    }
    (normal, depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: Capsule = Capsule {
        eye_height: 1.7,
        radius: 0.35,
    };

    fn pillar() -> Obb {
        Obb {
            center: Vec3::new(0.0, 0.0, 1.35),
            half: Vec3::new(0.5, 0.5, 1.35),
            rotation: Quat::IDENTITY,
        }
    }

    #[test]
    fn ground_contact_has_no_wall() {
        let world = World::new(0.0, []);
        let mut eye = Vec3::new(0.0, 0.0, BODY.eye_height);
        let mut velocity = Vec3::ZERO;
        let contacts = world.resolve(&mut eye, &mut velocity, BODY);
        assert!(contacts.grounded);
        assert!(contacts.wall.is_none());
    }

    #[test]
    fn side_contact_reports_wall_normal() {
        let world = World::new(0.0, [pillar()]);
        let mut eye = Vec3::new(0.84, 0.0, BODY.eye_height);
        let mut velocity = Vec3::new(-1.0, 0.0, 0.0);
        let contacts = world.resolve(&mut eye, &mut velocity, BODY);
        let wall = contacts.wall.unwrap();
        assert!(wall.x > 0.99);
        assert!(velocity.x >= 0.0);
    }
}
