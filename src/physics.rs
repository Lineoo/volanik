//! Static broad-phase BVH and vertical capsule sweeps.
//!
//! The collision shapes themselves live in [`crate::math::shape`].

use glam::Vec3;
use smallvec::SmallVec;

use crate::math::shape::{Bounds, Capsule, Obb};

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
pub struct Physics {
    shapes: Vec<Obb>,
    bounds: Vec<Bounds>,
    order: Vec<u32>,
    nodes: Vec<Node>,
}

/// Capsule movement through the static scene.
pub struct Motion {
    /// Displacement returned by the sweep.
    pub translation: Vec3,
    /// Contact normals pointing away from each touched surface.
    pub normals: SmallVec<[Vec3; 4]>,
}

fn push_normal(normals: &mut SmallVec<[Vec3; 4]>, normal: Vec3) {
    if !normals.iter().any(|&known| known.dot(normal) > 0.99) {
        normals.push(normal);
    }
}

impl Physics {
    pub fn new(shapes: impl IntoIterator<Item = Obb>) -> Self {
        let mut world = Self {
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

    #[cfg_attr(not(test), expect(unused))]
    pub fn sweep(&self, mut body: Capsule, delta: Vec3) -> Motion {
        let start = body.center;
        let mut normals = SmallVec::new();
        self.touch(&body, &mut normals);
        if !normals.is_empty() {
            return Motion {
                translation: Vec3::ZERO,
                normals,
            };
        }

        let steps = (delta.length() / (body.radius * 0.5))
            .ceil()
            .clamp(1.0, 256.0) as u32;
        let step = delta / steps as f32;
        for _ in 0..steps {
            let from = body.center;
            body.center = from + step;
            let mut hit = SmallVec::new();
            self.touch(&body, &mut hit);
            if hit.is_empty() {
                continue;
            }

            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..16 {
                let mid = (low + high) * 0.5;
                body.center = from + step * mid;
                let mut test = SmallVec::new();
                self.touch(&body, &mut test);
                if test.is_empty() {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            body.center = from + step * high;
            self.touch(&body, &mut normals);
            body.center = from + step * low;
            break;
        }
        Motion {
            translation: body.center - start,
            normals,
        }
    }

    pub fn slide(&self, mut body: Capsule, delta: Vec3) -> Motion {
        let start = body.center;
        let steps = (delta.length() / (body.radius * 0.5))
            .ceil()
            .clamp(1.0, 256.0) as u32;
        let step = delta / steps as f32;
        let mut normals = SmallVec::new();
        for _ in 0..steps {
            body.center += step;
            self.query(body.bounds(), &mut |index| {
                if let Some((normal, depth)) = penetration(&self.shapes[index], &mut body) {
                    body.center += normal * depth;
                    push_normal(&mut normals, normal);
                }
            });
        }
        Motion {
            translation: body.center - start,
            normals,
        }
    }

    #[cfg_attr(not(test), expect(unused))]
    fn touch(&self, body: &Capsule, normals: &mut SmallVec<[Vec3; 4]>) {
        self.query(body.bounds(), &mut |index| {
            if let Some((normal, _)) = penetration(&self.shapes[index], body) {
                push_normal(normals, normal);
            }
        });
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

fn penetration(shape: &Obb, body: &Capsule) -> Option<(Vec3, f32)> {
    let to_local = shape.rotation.conjugate();
    let a = to_local * (body.center - Vec3::Z * body.half - shape.center);
    let b = to_local * (body.center + Vec3::Z * body.half - shape.center);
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
    Some((normal, body.radius - signed_distance))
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
    use std::f32::consts::FRAC_PI_6;

    const BODY: Capsule = Capsule {
        radius: 0.35,
        half: 0.675,
        center: Vec3::ZERO,
    };

    fn body(x: f32, y: f32) -> Capsule {
        Capsule {
            center: Vec3::new(x, y, BODY.half + BODY.radius),
            ..BODY
        }
    }

    fn pillar() -> Obb {
        Obb {
            center: Vec3::new(0.0, 0.0, 1.35),
            half: Vec3::new(0.5, 0.5, 1.35),
            rotation: Quat::IDENTITY,
        }
    }

    fn ground() -> Obb {
        Obb {
            center: Vec3::new(0.0, 0.0, -0.5),
            half: Vec3::new(4.0, 4.0, 0.51),
            rotation: Quat::IDENTITY,
        }
    }

    #[test]
    fn ground_contact_reports_up_normal() {
        let world = Physics::new([ground()]);
        let motion = world.sweep(body(0.0, 0.0), Vec3::ZERO);
        assert!(motion.normals.iter().any(|&normal| normal.z > 0.99));
        assert_eq!(motion.translation, Vec3::ZERO);
    }

    #[test]
    fn first_contact_stops_without_sliding() {
        let world = Physics::new([pillar()]);
        let motion = world.sweep(body(1.0, 0.0), Vec3::new(-0.2, 0.3, 0.0));
        assert!(motion.normals.iter().any(|&normal| normal.x > 0.99));
        assert!(motion.translation.x > -0.16);
        assert!((motion.translation.y - 0.225).abs() < 1e-2);
    }

    #[test]
    fn slide_pushes_out_and_moves_along_surface() {
        let world = Physics::new([pillar()]);
        let motion = world.slide(body(1.0, 0.0), Vec3::new(-0.2, 0.3, 0.0));
        assert!(motion.normals.iter().any(|&normal| normal.x > 0.99));
        assert!(motion.translation.x > -0.2);
        assert!((motion.translation.y - 0.3).abs() < 1e-4);
    }

    #[test]
    fn slope_contact_does_not_push_along_normal() {
        let world = Physics::new([Obb {
            rotation: Quat::from_rotation_y(-FRAC_PI_6),
            half: Vec3::new(0.5, 0.5, 3.0),
            ..pillar()
        }]);
        let motion = world.sweep(body(1.8, 0.0), Vec3::new(-0.5, 0.0, 0.0));
        assert!(motion.normals.iter().any(|&normal| normal.z > 0.4));
        assert!(motion.translation.x > -0.5);
        assert!(motion.translation.z.abs() < 1e-4);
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
        let world = Physics::new(shapes);
        for i in 0..32 {
            let angle = i as f32 * 0.7;
            let bounds = Capsule {
                center: Vec3::new(angle.cos() * 8.0, angle.sin() * 8.0, 1.5),
                ..BODY
            }
            .bounds();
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
        let mut world = Physics::new([]);
        world.shapes(&[pillar()]);
        let motion = world.sweep(body(1.0, 0.0), Vec3::new(-0.2, 0.0, 0.0));
        assert!(motion.normals.iter().any(|&normal| normal.x > 0.99));
    }
}
