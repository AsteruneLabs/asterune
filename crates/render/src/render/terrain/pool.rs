use std::collections::BTreeMap;
use std::ops::Range;

struct Free {
    parts: BTreeMap<u32, u32>,
}

impl Free {
    fn new(size: u32) -> Self {
        Self {
            parts: BTreeMap::from([(0, size)]),
        }
    }

    fn take(&mut self, size: u32) -> Option<u32> {
        let (&start, &room) = self
            .parts
            .iter()
            .filter(|(_, room)| **room >= size)
            .min_by_key(|(_, room)| **room)?;
        self.parts.remove(&start);
        if room > size {
            self.parts.insert(start + size, room - size);
        }
        Some(start)
    }

    fn give(&mut self, mut start: u32, mut size: u32) {
        if let Some((&before, &room)) = self.parts.range(..start).next_back()
            && before + room == start
        {
            self.parts.remove(&before);
            start = before;
            size += room;
        }
        if let Some(room) = self.parts.remove(&(start + size)) {
            size += room;
        }
        self.parts.insert(start, size);
    }
}

struct Page {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    free_vertices: Free,
    free_indices: Free,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Place {
    pub(crate) page: usize,
    pub(crate) vertices: Range<u32>,
    pub(crate) indices: Range<u32>,
}

#[derive(Default)]
pub(crate) struct Pool {
    pages: Vec<Page>,
}

const PAGE_VERTICES: u32 = 256 * 1024;
const PAGE_INDICES: u32 = PAGE_VERTICES * 6;

impl Pool {
    pub(crate) fn add(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[u8],
        stride: usize,
        indices: &[u16],
    ) -> Place {
        let count = (vertices.len() / stride) as u32;
        let room = (indices.len() as u32).next_multiple_of(2);
        let found = self.pages.iter_mut().enumerate().find_map(|(at, page)| {
            let first = page.free_vertices.take(count)?;
            match page.free_indices.take(room) {
                Some(index) => Some((at, first, index)),
                None => {
                    page.free_vertices.give(first, count);
                    None
                }
            }
        });
        let (page, first, index) = found.unwrap_or_else(|| {
            let buffer = |label, size: u64, usage| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            };
            let mut page = Page {
                vertices: buffer(
                    "terrain_vertices",
                    u64::from(PAGE_VERTICES) * stride as u64,
                    wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
                ),
                indices: buffer(
                    "terrain_indices",
                    u64::from(PAGE_INDICES) * 2,
                    wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE,
                ),
                free_vertices: Free::new(PAGE_VERTICES),
                free_indices: Free::new(PAGE_INDICES),
            };
            let first = page.free_vertices.take(count).unwrap_or(0);
            let index = page.free_indices.take(room).unwrap_or(0);
            self.pages.push(page);
            (self.pages.len() - 1, first, index)
        });
        let held = &self.pages[page];
        queue.write_buffer(&held.vertices, u64::from(first) * stride as u64, vertices);
        let mut padded = indices.to_vec();
        padded.resize(room as usize, 0);
        queue.write_buffer(
            &held.indices,
            u64::from(index) * 2,
            bytemuck::cast_slice(&padded),
        );
        Place {
            page,
            vertices: first..first + count,
            indices: index..index + indices.len() as u32,
        }
    }

    pub(crate) fn remove(&mut self, place: &Place) {
        let page = &mut self.pages[place.page];
        page.free_vertices
            .give(place.vertices.start, place.vertices.len() as u32);
        page.free_indices.give(
            place.indices.start,
            (place.indices.len() as u32).next_multiple_of(2),
        );
    }

    pub(crate) fn bind(&self, pass: &mut wgpu::RenderPass<'_>, page: usize) {
        let page = &self.pages[page];
        pass.set_vertex_buffer(0, Some(page.vertices.slice(..)));
        pass.set_index_buffer(page.indices.slice(..), wgpu::IndexFormat::Uint16);
    }

    pub(crate) fn page(&self, page: usize) -> (&wgpu::Buffer, &wgpu::Buffer) {
        let page = &self.pages[page];
        (&page.vertices, &page.indices)
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.pages
            .iter()
            .map(|page| page.vertices.size() + page.indices.size())
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_merges_adjacent_ranges() {
        let mut free = Free::new(100);
        let parts = [free.take(30), free.take(30), free.take(40)];
        assert_eq!(parts, [Some(0), Some(30), Some(60)]);
        assert_eq!(free.take(1), None);
        free.give(0, 30);
        free.give(60, 40);
        assert_eq!(free.take(41), None, "in two parts");
        free.give(30, 30);
        assert_eq!(free.take(100), Some(0));
    }

    #[test]
    fn allocation_uses_best_fit() {
        let mut free = Free::new(100);
        for _ in 0..4 {
            free.take(25);
        }
        free.give(0, 50);
        free.give(75, 25);
        assert_eq!(free.take(20), Some(75));
        assert_eq!(free.take(50), Some(0));
    }
}
