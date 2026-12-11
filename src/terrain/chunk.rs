//! Chunk mesh generation for one quadtree node.

use std::mem::size_of;

use glam::Vec3;
use wgpu::{VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode};

use crate::math::noise::fbm_voise3;

use super::{TerrainSettings, lod::Node};

const GRID: usize = 16;
const BORDER: usize = GRID * 4;

pub const VERTEX_SIZE: u64 = size_of::<Vertex>() as u64;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: Vec3,
    normal: Vec3,
}

pub struct Chunk {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

impl Chunk {
    pub fn vertex_count(&self) -> u32 {
        self.vertices.len() as u32
    }

    pub fn index_count(&self) -> u32 {
        self.indices.len() as u32
    }

    pub fn vertex_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.vertices)
    }

    pub fn index_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.indices)
    }
}

pub fn layout() -> VertexBufferLayout<'static> {
    VertexBufferLayout {
        array_stride: VERTEX_SIZE,
        step_mode: VertexStepMode::Vertex,
        attributes: &[
            VertexAttribute {
                format: VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            VertexAttribute {
                format: VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
        ],
    }
}

pub fn build(node: Node, settings: &TerrainSettings) -> Chunk {
    let radius = settings.radius;
    let center = Vec3::new(0.0, 0.0, -radius);
    let n = GRID + 1;

    let mut positions = Vec::with_capacity(n * n);
    for j in 0..=GRID {
        for i in 0..=GRID {
            let dir = node.dir(i as f32 / GRID as f32, j as f32 / GRID as f32);
            positions.push(center + dir * (radius + height(dir, settings)));
        }
    }

    let mut vertices = Vec::with_capacity(n * n + BORDER);
    for j in 0..=GRID {
        for i in 0..=GRID {
            let i0 = i.saturating_sub(1);
            let i1 = (i + 1).min(GRID);
            let j0 = j.saturating_sub(1);
            let j1 = (j + 1).min(GRID);

            let du = positions[j * n + i1] - positions[j * n + i0];
            let dv = positions[j1 * n + i] - positions[j0 * n + i];
            vertices.push(Vertex {
                position: positions[j * n + i],
                normal: du.cross(dv).normalize_or_zero(),
            });
        }
    }

    let mut indices = Vec::with_capacity(GRID * GRID * 6 + BORDER * 6);
    for j in 0..GRID {
        for i in 0..GRID {
            let a = (j * n + i) as u32;
            let b = a + 1;
            let c = a + n as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }

    let cell = (positions[1] - positions[0])
        .length()
        .max((positions[n] - positions[0]).length());
    let skirt = (cell * 2.5).min(settings.amplitude.abs() * 0.8).max(0.5);

    let border = perimeter();
    let skirt_base = vertices.len() as u32;
    for &index in &border {
        let position = positions[index];
        let dir = (position - center).normalize_or_zero();
        vertices.push(Vertex {
            position: position - dir * skirt,
            normal: vertices[index].normal,
        });
    }

    for k in 0..border.len() {
        let next = (k + 1) % border.len();
        let outer_a = border[k] as u32;
        let outer_b = border[next] as u32;
        let inner_a = skirt_base + k as u32;
        let inner_b = skirt_base + next as u32;
        indices.extend_from_slice(&[outer_a, inner_a, outer_b, outer_b, inner_a, inner_b]);
    }

    Chunk { vertices, indices }
}

fn perimeter() -> Vec<usize> {
    let n = GRID + 1;
    let mut border = Vec::with_capacity(BORDER);
    border.extend(0..=GRID);
    border.extend((1..=GRID).map(|j| j * n + GRID));
    border.extend((0..GRID).rev().map(|i| GRID * n + i));
    border.extend((1..GRID).rev().map(|j| j * n));
    border
}

fn height(dir: Vec3, settings: &TerrainSettings) -> f32 {
    let seed = settings.seed.to_bits();
    let p = dir * settings.frequency + Vec3::splat(settings.seed * 0.137);
    let base = fbm_voise3(p, 5, seed);
    let ridge =
        1.0 - (fbm_voise3(p * 2.7 + Vec3::splat(11.3), 4, seed ^ 0x9e37_79b9) * 2.0 - 1.0).abs();
    let shape = base * 0.7 + ridge * 0.3;
    (shape - 0.47) * 2.0 * settings.amplitude
}
