//! GPU storage for terrain chunks: a shared index buffer and a vertex-slot arena.

use std::collections::HashMap;

use wgpu::{
    util::{BufferInitDescriptor, DeviceExt},
    *,
};

use super::{
    TerrainSettings, TerrainStats,
    chunk::{self, Chunk, VERTEX_SIZE},
    lod::Node,
};

const INITIAL_SLOTS: u32 = 256;
const MAX_CACHE: usize = 4096;

/// Vertex-slot pool with one shared index buffer.
#[derive(Default)]
pub struct ChunkPool {
    vertices: Option<Buffer>,
    indices: Option<Buffer>,
    slot_size: u32,
    index_count: u32,
    capacity: u32,
    next_slot: u32,
    free: Vec<u32>,
    resident: HashMap<Node, u32>,
}

impl ChunkPool {
    pub fn is_empty(&self) -> bool {
        self.indices.is_none()
    }

    pub fn invalidate(&mut self) {
        self.resident.clear();
        self.free.clear();
        self.next_slot = 0;
    }

    pub fn sync(
        &mut self,
        device: &Device,
        queue: &Queue,
        nodes: &[Node],
        settings: &TerrainSettings,
    ) -> TerrainStats {
        self.evict(nodes);

        for &node in nodes {
            if self.resident.contains_key(&node) {
                continue;
            }
            let slot = self.upload(device, queue, &chunk::build(node, settings));
            self.resident.insert(node, slot);
        }

        self.stats(nodes.len())
    }

    pub fn draw(&self, rpass: &mut RenderPass<'_>, nodes: &[Node]) {
        let (Some(vertices), Some(indices)) = (&self.vertices, &self.indices) else {
            return;
        };
        if self.index_count == 0 {
            return;
        }

        rpass.set_vertex_buffer(0, vertices.slice(..));
        rpass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
        for node in nodes {
            if let Some(slot) = self.resident.get(node) {
                let base = *slot as i32 * self.slot_size as i32;
                rpass.draw_indexed(0..self.index_count, base, 0..1);
            }
        }
    }

    fn stats(&self, chunks: usize) -> TerrainStats {
        TerrainStats {
            chunks,
            vertices: chunks * self.slot_size as usize,
            triangles: chunks * self.index_count as usize / 3,
        }
    }

    fn evict(&mut self, nodes: &[Node]) {
        if self.resident.len() <= MAX_CACHE {
            return;
        }

        let mut free = Vec::new();
        self.resident.retain(|node, slot| {
            let keep = nodes.binary_search(node).is_ok();
            if !keep {
                free.push(*slot);
            }
            keep
        });
        self.free.extend(free);
    }

    fn upload(&mut self, device: &Device, queue: &Queue, chunk: &Chunk) -> u32 {
        if self.indices.is_none() {
            self.slot_size = chunk.vertex_count();
            self.index_count = chunk.index_count();
            self.indices = Some(device.create_buffer_init(&BufferInitDescriptor {
                label: Some("terrain_indices"),
                contents: chunk.index_bytes(),
                usage: BufferUsages::INDEX,
            }));
        }

        let slot = self.allocate(device, queue);
        let offset = slot as u64 * self.slot_size as u64 * VERTEX_SIZE;
        queue.write_buffer(
            self.vertices.as_ref().unwrap(),
            offset,
            chunk.vertex_bytes(),
        );
        slot
    }

    fn allocate(&mut self, device: &Device, queue: &Queue) -> u32 {
        if let Some(slot) = self.free.pop() {
            return slot;
        }
        if self.vertices.is_none() {
            self.capacity = INITIAL_SLOTS;
            self.vertices = Some(self.arena(device, self.capacity));
        } else if self.next_slot == self.capacity {
            self.grow(device, queue);
        }

        let slot = self.next_slot;
        self.next_slot += 1;
        slot
    }

    fn grow(&mut self, device: &Device, queue: &Queue) {
        let old = self.vertices.take().unwrap();
        let capacity = self.capacity * 2;
        let new = self.arena(device, capacity);
        let size = self.capacity as u64 * self.slot_size as u64 * VERTEX_SIZE;
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("terrain"),
        });
        encoder.copy_buffer_to_buffer(&old, 0, &new, 0, size);
        queue.submit([encoder.finish()]);
        self.vertices = Some(new);
        self.capacity = capacity;
    }

    fn arena(&self, device: &Device, slots: u32) -> Buffer {
        device.create_buffer(&BufferDescriptor {
            label: Some("terrain_vertices"),
            size: slots as u64 * self.slot_size as u64 * VERTEX_SIZE,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }
}
