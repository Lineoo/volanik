//! Static broad-phase BVH and vertical capsule resolution.
//!
//! The collision shapes themselves live in [`crate::math::shape`].

use glam::Vec3;

use crate::math::shape::{Bounds, Capsule, Obb};

/// Surfaces touched while resolving a capsule.
#[derive(Default)]
pub struct Contacts {
    pub grounded: bool,
    /// Normal of the most opposed non-floor surface, pointing away from it.
    pub wall: Option<Vec3>,
}

enum Node {
    Leaf {
        bounds: Bounds,
        start: u32,
        count: u32,
    },
    Branch {
        bounds: Bounds,
        children: [u32; 2],
    },
}

impl Node {
    fn bounds(&self) -> &Bounds {
        match self {
            Self::Leaf { bounds, .. } | Self::Branch { bounds, .. } => bounds,
        }
    }
}

/// Static collision scene. The broad phase is a bounding volume hierarchy over
/// shape AABBs and only rebuilds when the shape set changes.
pub struct World {
    pub ground: f32,
    shapes: Vec<Obb>,
    bounds: Vec<Bounds>,
    order: Vec<u32>,
    nodes: Vec<Node>,
}

impl World {
    pub fn new(ground: f32, shapes: impl IntoIterator<Item = Obb>) -> Self {
        let mut world = Self {
            ground,
            shapes: shapes.into_iter().collect(),
            bounds: Vec::new(),
            order: Vec::new(),
            nodes: Vec::new(),
        };
        world.rebuild();
        world
    }

    pub fn shapes(&mut self, shapes: &[Obb]) {
        if self.shapes == shapes {
            return;
        }
        self.shapes.clear();
        self.shapes.extend_from_slice(shapes);
        self.rebuild();
    }

    /// Resolves a capsule out of the world and cancels velocity into the
    /// surfaces it touches. `eye` is the top sphere center.
    pub fn resolve(&self, eye: &mut Vec3, velocity: &mut Vec3, body: Capsule) -> Contacts {
        let mut contacts = Contacts::default();
        let mut wall: Option<(Vec3, f32)> = None;
        for _ in 0..4 {
            let bounds = body.bounds(*eye);
            let mut hit = false;
            self.query(bounds, &mut |index| {
                let shape = &self.shapes[index];
                if let Some((normal, into)) = resolve_shape(shape, eye, velocity, body) {
                    hit = true;
                    if normal.z > 0.5 {
                        contacts.grounded = true;
                    } else if normal.z.abs() < 0.5 && wall.is_none_or(|(_, best)| into < best) {
                        wall = Some((normal, into));
                    }
                }
            });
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

    fn rebuild(&mut self) {
        self.order.clear();
        self.order.extend(0..self.shapes.len() as u32);
        self.nodes.clear();
        self.bounds.clear();
        if self.shapes.is_empty() {
            return;
        }
        self.bounds
            .extend(self.shapes.iter().copied().map(Obb::bounds));
        self.nodes.reserve(self.shapes.len() * 2);
        build(&self.bounds, &mut self.order, &mut self.nodes, 0);
    }

    fn query(&self, bounds: Bounds, visit: &mut impl FnMut(usize)) {
        if !self.nodes.is_empty() {
            self.visit(0, bounds, visit);
        }
    }

    fn visit(&self, node: u32, bounds: Bounds, visit: &mut impl FnMut(usize)) {
        let node = &self.nodes[node as usize];
        if !node.bounds().overlaps(bounds) {
            return;
        }
        match node {
            Node::Leaf { start, count, .. } => {
                for &index in &self.order[*start as usize..(*start + *count) as usize] {
                    if self.bounds[index as usize].overlaps(bounds) {
                        visit(index as usize);
                    }
                }
            }
            Node::Branch { children, .. } => {
                self.visit(children[0], bounds, visit);
                self.visit(children[1], bounds, visit);
            }
        }
    }
}

fn build(bounds: &[Bounds], order: &mut [u32], nodes: &mut Vec<Node>, offset: u32) -> u32 {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut centroid_min = min;
    let mut centroid_max = max;
    for &index in order.iter() {
        let bound = &bounds[index as usize];
        min = min.min(bound.min);
        max = max.max(bound.max);
        let centroid = (bound.min + bound.max) * 0.5;
        centroid_min = centroid_min.min(centroid);
        centroid_max = centroid_max.max(centroid);
    }

    let node = nodes.len() as u32;
    let node_bounds = Bounds { min, max };
    if order.len() <= 4 {
        nodes.push(Node::Leaf {
            bounds: node_bounds,
            start: offset,
            count: order.len() as u32,
        });
        return node;
    }

    let extent = centroid_max - centroid_min;
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };
    let centroid = |index: u32| {
        let bound = &bounds[index as usize];
        (bound.min[axis] + bound.max[axis]) * 0.5
    };
    order.sort_unstable_by(|a, b| centroid(*a).total_cmp(&centroid(*b)));

    let mid = order.len() / 2;
    nodes.push(Node::Leaf {
        bounds: node_bounds,
        start: 0,
        count: 0,
    });
    let (left, right) = order.split_at_mut(mid);
    let children = [
        build(bounds, left, nodes, offset),
        build(bounds, right, nodes, offset + mid as u32),
    ];
    nodes[node as usize] = Node::Branch {
        bounds: node_bounds,
        children,
    };
    node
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
    use glam::Quat;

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

    #[test]
    fn broad_phase_matches_linear_filter() {
        let shapes: Vec<_> = (0..64)
            .map(|i| {
                let angle = i as f32 * 0.7;
                Obb {
                    center: Vec3::new(angle.cos() * 6.0, angle.sin() * 6.0, (i % 5) as f32),
                    half: Vec3::new(1.0 + (i % 3) as f32 * 0.5, 0.8, 0.5),
                    rotation: Quat::from_rotation_z(angle),
                }
            })
            .collect();
        let world = World::new(0.0, shapes);
        for i in 0..32 {
            let angle = i as f32 * 0.7;
            let eye = Vec3::new(angle.cos() * 8.0, angle.sin() * 8.0, 1.5);
            let bounds = BODY.bounds(eye);
            let mut found = Vec::new();
            world.query(bounds, &mut |index| found.push(index));
            let mut expected: Vec<usize> = (0..world.shapes.len())
                .filter(|&index| world.shapes[index].bounds().overlaps(bounds))
                .collect();
            found.sort_unstable();
            expected.sort_unstable();
            assert_eq!(found, expected);
        }
    }

    #[test]
    fn set_shapes_rebuilds_the_broad_phase() {
        let mut world = World::new(0.0, []);
        world.shapes(&[pillar()]);
        let mut eye = Vec3::new(0.84, 0.0, BODY.eye_height);
        let mut velocity = Vec3::new(-1.0, 0.0, 0.0);
        assert!(world.resolve(&mut eye, &mut velocity, BODY).wall.is_some());
    }
}
