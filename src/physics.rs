//! Character physics: gravity, jumping and capsule collision against oriented boxes.

use glam::{Quat, Vec3};

const EYE_HEIGHT: f32 = 1.7;
const RADIUS: f32 = 0.35;
const MAX_STEP: f32 = 0.02;

#[derive(Clone, Copy, Debug)]
pub struct Obb {
    pub center: Vec3,
    pub half: Vec3,
    pub rotation: Quat,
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
}

#[derive(Clone, Copy)]
pub struct Walk {
    pub speed: f32,
    pub gravity: f32,
    pub jump: f32,
}

pub struct Walker {
    pub position: Vec3,
    pub velocity: Vec3,
    pub grounded: bool,
}

impl Walker {
    pub fn new(position: Vec3) -> Self {
        Self {
            position,
            velocity: Vec3::ZERO,
            grounded: false,
        }
    }

    pub fn step(&mut self, world: &World, wish: Vec3, walk: Walk, jump: bool, dt: f32) {
        if dt <= 0.0 {
            return;
        }

        let travel = self.velocity.length().max(walk.speed) * dt;
        let steps = (dt / MAX_STEP)
            .ceil()
            .max(travel / (RADIUS * 0.5))
            .clamp(1.0, 256.0) as u32;
        let step = dt / steps as f32;
        let wish = wish.normalize_or_zero() * walk.speed;
        let jump = jump && self.grounded;

        self.grounded = false;
        for i in 0..steps {
            self.velocity.x = wish.x;
            self.velocity.y = wish.y;
            if i == 0 && jump {
                self.velocity.z = walk.jump;
            }
            self.velocity.z -= walk.gravity * step;
            self.position += self.velocity * step;

            for _ in 0..4 {
                let mut hit = false;
                for shape in &world.shapes {
                    hit |= self.resolve(shape);
                }
                if !hit {
                    break;
                }
            }
            self.contact_ground(world);
        }
    }

    fn contact_ground(&mut self, world: &World) {
        if self.position.z - EYE_HEIGHT <= world.ground {
            self.position.z = world.ground + EYE_HEIGHT;
            if self.velocity.z < 0.0 {
                self.velocity.z = 0.0;
            }
            self.grounded = true;
        }
    }

    fn resolve(&mut self, shape: &Obb) -> bool {
        let torso = self.position - Vec3::Z * (EYE_HEIGHT - RADIUS);
        let to_local = shape.rotation.conjugate();
        let a = to_local * (torso - shape.center);
        let b = to_local * (self.position - shape.center);
        let (point, box_point) = segment_box(a, b, shape.half);
        let offset = point - box_point;
        let distance = offset.length();

        if distance >= RADIUS {
            return false;
        }

        let (normal, signed_distance) = match distance > 1e-4 {
            true => (shape.rotation * (offset / distance), distance),
            false => {
                let (local, depth) = inside_normal(point, shape.half);
                (shape.rotation * local, -depth)
            }
        };

        self.position += normal * (RADIUS - signed_distance);
        let into = self.velocity.dot(normal);
        if into < 0.0 {
            self.velocity -= normal * into;
        }
        if normal.z > 0.5 {
            self.grounded = true;
        }
        true
    }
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

    fn grounded_walker() -> Walker {
        Walker::new(Vec3::Z * EYE_HEIGHT)
    }

    fn walk(speed: f32, gravity: f32, jump: f32) -> Walk {
        Walk {
            speed,
            gravity,
            jump,
        }
    }

    #[test]
    fn falls_and_lands() {
        let world = World::new(0.0, []);
        let mut walker = Walker::new(Vec3::Z * 200.0);
        for _ in 0..600 {
            walker.step(&world, Vec3::ZERO, walk(10.0, 9.81, 0.0), false, 1.0 / 60.0);
        }
        assert!((walker.position.z - EYE_HEIGHT).abs() < 1e-3);
        assert!(walker.grounded);
    }

    #[test]
    fn jumps() {
        let world = World::new(0.0, []);
        let mut walker = grounded_walker();
        walker.grounded = true;
        walker.step(
            &world,
            Vec3::ZERO,
            walk(10.0, 20.0, 100.0),
            true,
            1.0 / 60.0,
        );
        assert!(walker.position.z > EYE_HEIGHT);

        for _ in 0..700 {
            walker.step(
                &world,
                Vec3::ZERO,
                walk(10.0, 20.0, 100.0),
                false,
                1.0 / 60.0,
            );
        }
        assert!(walker.grounded);
        assert!((walker.position.z - EYE_HEIGHT).abs() < 1e-3);
    }

    #[test]
    fn stops_at_box() {
        let shape = Obb {
            center: Vec3::new(100.0, 0.0, 50.0),
            half: Vec3::new(10.0, 100.0, 50.0),
            rotation: Quat::IDENTITY,
        };
        let world = World::new(0.0, [shape]);
        let mut walker = grounded_walker();
        for _ in 0..120 {
            walker.step(&world, Vec3::X, walk(100.0, 9.81, 0.0), false, 1.0 / 60.0);
        }
        let expected = 100.0 - 10.0 - RADIUS;
        assert!(
            (walker.position.x - expected).abs() < 0.5,
            "{:?}",
            walker.position
        );
    }
}
