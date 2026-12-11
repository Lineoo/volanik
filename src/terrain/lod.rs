//! Quadtree LOD selection over the six cube-sphere faces.

use std::{cmp::Ordering, collections::BinaryHeap, f32::consts::FRAC_PI_2};

use glam::{Mat4, Vec3, Vec4};

use super::{TerrainSettings, TerrainStats};

const MAX_CHUNKS: usize = 1024;

const FACES: [(Vec3, Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y, Vec3::Z),
    (Vec3::NEG_X, Vec3::Z, Vec3::Y),
    (Vec3::Y, Vec3::Z, Vec3::X),
    (Vec3::NEG_Y, Vec3::X, Vec3::Z),
    (Vec3::Z, Vec3::X, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y, Vec3::X),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Node {
    face: u8,
    depth: u8,
    x: u32,
    y: u32,
}

impl Node {
    pub fn dir(&self, u: f32, v: f32) -> Vec3 {
        let count = (1u32 << self.depth) as f32;
        let u = -1.0 + 2.0 * (self.x as f32 + u) / count;
        let v = -1.0 + 2.0 * (self.y as f32 + v) / count;
        let (normal, tangent, bitangent) = FACES[self.face as usize];
        (normal + tangent * u + bitangent * v).normalize()
    }
}

/// Current LOD selection and the stats of its uploaded chunks.
#[derive(Default)]
pub struct Selection {
    settings: Option<TerrainSettings>,
    nodes: Vec<Node>,
    stats: TerrainStats,
}

/// What an LOD update invalidated.
pub enum Change {
    None,
    Nodes,
    Settings,
}

impl Selection {
    pub fn update(
        &mut self,
        camera: Vec3,
        view_projection: Mat4,
        settings: &TerrainSettings,
    ) -> Change {
        let reset = self.settings != Some(*settings);
        self.settings = Some(*settings);

        let nodes = select(camera, view_projection, settings);
        if !reset && nodes == self.nodes {
            return Change::None;
        }

        self.nodes = nodes;
        if reset {
            Change::Settings
        } else {
            Change::Nodes
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.stats = TerrainStats::default();
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn stats(&self) -> TerrainStats {
        self.stats
    }

    pub fn set_stats(&mut self, stats: TerrainStats) {
        self.stats = stats;
    }
}

pub fn select(camera: Vec3, view_projection: Mat4, settings: &TerrainSettings) -> Vec<Node> {
    let frustum = Frustum::new(view_projection);
    let mut heap = BinaryHeap::new();
    for face in 0..FACES.len() as u8 {
        push(
            &mut heap,
            Node {
                face,
                depth: 0,
                x: 0,
                y: 0,
            },
            camera,
            settings,
            &frustum,
        );
    }

    let mut leaves = Vec::new();
    while let Some(Candidate { node, error }) = heap.pop() {
        let split = error > 0.0
            && (node.depth as u32) < settings.max_depth
            && leaves.len() + heap.len() + 4 <= MAX_CHUNKS;

        if !split {
            leaves.push(node);
            continue;
        }

        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            push(
                &mut heap,
                Node {
                    face: node.face,
                    depth: node.depth + 1,
                    x: node.x * 2 + x,
                    y: node.y * 2 + y,
                },
                camera,
                settings,
                &frustum,
            );
        }
    }

    leaves.sort_unstable();
    leaves
}

fn push(
    heap: &mut BinaryHeap<Candidate>,
    node: Node,
    camera: Vec3,
    settings: &TerrainSettings,
    frustum: &Frustum,
) {
    let extent = Extent::of(node);
    if !visible(&extent, frustum, settings) {
        return;
    }
    heap.push(Candidate {
        node,
        error: split_error(node, &extent, camera, settings),
    });
}

/// Angular size of a node around its center, shared by culling and error.
struct Extent {
    center: Vec3,
    angular: f32,
}

impl Extent {
    fn of(node: Node) -> Self {
        let center = node.dir(0.5, 0.5);
        let corners = [
            node.dir(0.0, 0.0),
            node.dir(1.0, 0.0),
            node.dir(0.0, 1.0),
            node.dir(1.0, 1.0),
        ];
        let angular = corners
            .into_iter()
            .map(|corner| center.dot(corner).clamp(-1.0, 1.0).acos())
            .fold(0.0f32, f32::max);
        Self { center, angular }
    }
}

fn visible(extent: &Extent, frustum: &Frustum, settings: &TerrainSettings) -> bool {
    let center = origin(settings) + extent.center * settings.radius;
    let radius = 2.0 * settings.radius * (extent.angular * 0.5).sin() + settings.amplitude.abs();
    frustum.intersects(center, radius)
}

fn split_error(node: Node, extent: &Extent, camera: Vec3, settings: &TerrainSettings) -> f32 {
    let radius = settings.radius;
    if radius <= 0.0 {
        return 0.0;
    }

    let center = origin(settings);
    let relative = camera - center;
    let distance_to_center = relative.length();
    let camera_dir = relative / distance_to_center.max(1e-3);
    let angle = camera_dir.dot(extent.center).clamp(-1.0, 1.0).acos();
    let angular = extent.angular;
    let amplitude = settings.amplitude.abs();

    let surface_distance = if angle <= angular {
        (distance_to_center - radius).max(0.0)
    } else {
        let t = (angle - angular) / angle;
        let boundary = camera_dir.lerp(extent.center, t).normalize_or_zero();
        camera.distance(center + boundary * radius)
    };
    let distance = (surface_distance - amplitude).max(0.0);
    if distance < radius * 0.0005 {
        return f32::MAX;
    }

    let edge = radius * FRAC_PI_2 / (1u32 << node.depth) as f32;
    let error = edge / distance;
    if error > settings.lod { error } else { 0.0 }
}

fn origin(settings: &TerrainSettings) -> Vec3 {
    Vec3::new(0.0, 0.0, -settings.radius)
}

struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    fn new(view_projection: Mat4) -> Self {
        let row = |index: usize| view_projection.row(index);
        let mut planes = [
            row(3) + row(0),
            row(3) - row(0),
            row(3) + row(1),
            row(3) - row(1),
            row(2),
            row(3) - row(2),
        ];
        for plane in &mut planes {
            *plane /= plane.truncate().length().max(1e-6);
        }
        Self { planes }
    }

    fn intersects(&self, center: Vec3, radius: f32) -> bool {
        self.planes
            .iter()
            .all(|plane| plane.truncate().dot(center) + plane.w >= -radius)
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    node: Node,
    error: f32,
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.error == other.error && self.node == other.node
    }
}

impl Eq for Candidate {}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.error
            .total_cmp(&other.error)
            .then_with(|| other.node.cmp(&self.node))
    }
}
