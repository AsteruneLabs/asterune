use crate::component::{ComponentId, FieldKind, Registry};
use crate::world::TableId;

pub const CHUNK_BYTES: usize = 64 * 1024;

pub const MAX_COLUMNS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ArchetypeId(pub u32);

#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub component: ComponentId,
    pub field: u16,
    pub kind: FieldKind,
    pub size: u32,
    pub offset: u32,
    pub component_index: u16,
}

pub struct Archetype {
    pub(crate) id: ArchetypeId,
    pub(crate) components: Box<[ComponentId]>,
    pub(crate) starts: Box<[u16]>,
    pub(crate) counts: Box<[u16]>,
    pub(crate) columns: Box<[Column]>,
    pub(crate) offsets: Box<[u32]>,
    pub(crate) capacity: u32,
    pub(crate) entities_offset: u32,
    pub(crate) chunk_bytes: usize,
    pub(crate) spatial: Option<u16>,
    pub(crate) tables: Vec<TableId>,
    pub(crate) add_edges: Vec<(ComponentId, ArchetypeId)>,
    pub(crate) remove_edges: Vec<(ComponentId, ArchetypeId)>,
}

impl Archetype {
    pub(crate) fn new(
        id: ArchetypeId,
        components: Box<[ComponentId]>,
        registry: &Registry,
        spatial: Option<(ComponentId, u16)>,
    ) -> Archetype {
        debug_assert!(components.windows(2).all(|w| w[0] < w[1]));
        let mut starts = Vec::with_capacity(components.len());
        let mut counts = Vec::with_capacity(components.len());
        let mut columns = Vec::new();
        for (component_index, &component) in components.iter().enumerate() {
            let info = registry.info(component);
            starts.push(columns.len() as u16);
            counts.push(info.fields.len() as u16);
            for (field, f) in info.fields.iter().enumerate() {
                columns.push(Column {
                    component,
                    field: field as u16,
                    kind: f.kind,
                    size: f.kind.size() as u32,
                    offset: 0,
                    component_index: component_index as u16,
                });
            }
        }
        assert!(
            columns.len() <= MAX_COLUMNS,
            "an archetype may have at most {MAX_COLUMNS} fields over all its components"
        );
        let ticks_bytes = (components.len() + 1 + columns.len()) * 8;
        let row_bytes: usize = columns.iter().map(|c| c.size as usize).sum::<usize>()
            + std::mem::size_of::<crate::Entity>();
        let max_align = columns
            .iter()
            .map(|c| c.kind.align())
            .max()
            .unwrap_or(4)
            .max(8);
        let mut order: Vec<usize> = (0..columns.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(columns[i].kind.align()));
        let layout = |capacity: usize, columns: &mut [Column]| -> (usize, usize) {
            let mut offset = ticks_bytes.next_multiple_of(max_align);
            for &i in &order {
                offset = offset.next_multiple_of(columns[i].kind.align());
                columns[i].offset = offset as u32;
                offset += columns[i].size as usize * capacity;
            }
            let entities = offset.next_multiple_of(4);
            (
                entities,
                entities + capacity * std::mem::size_of::<crate::Entity>(),
            )
        };
        let usable = CHUNK_BYTES.saturating_sub(ticks_bytes.next_multiple_of(max_align));
        let mut capacity = (usable / row_bytes).max(1);
        let (mut entities_offset, mut total) = layout(capacity, &mut columns);
        while total > CHUNK_BYTES && capacity > 1 {
            capacity -= 1;
            (entities_offset, total) = layout(capacity, &mut columns);
        }
        let chunk_bytes = total.max(CHUNK_BYTES).next_multiple_of(64);
        let spatial = spatial.and_then(|(component, field)| {
            let index = components.binary_search(&component).ok()?;
            Some(starts[index] + field)
        });
        let offsets = columns.iter().map(|c| c.offset).collect();
        Archetype {
            id,
            offsets,
            components,
            starts: starts.into(),
            counts: counts.into(),
            columns: columns.into(),
            capacity: capacity as u32,
            entities_offset: entities_offset as u32,
            chunk_bytes,
            spatial,
            tables: Vec::new(),
            add_edges: Vec::new(),
            remove_edges: Vec::new(),
        }
    }

    pub fn id(&self) -> ArchetypeId {
        self.id
    }

    pub fn components(&self) -> &[ComponentId] {
        &self.components
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    pub fn capacity(&self) -> usize {
        self.capacity as usize
    }

    pub fn tables(&self) -> &[TableId] {
        &self.tables
    }

    #[inline]
    pub fn component_index(&self, component: ComponentId) -> Option<usize> {
        self.components.iter().position(|&c| c == component)
    }

    #[inline]
    pub fn contains(&self, component: ComponentId) -> bool {
        self.component_index(component).is_some()
    }

    #[inline]
    pub fn column_index(&self, component: ComponentId, field: u16) -> Option<usize> {
        let index = self.component_index(component)?;
        (field < self.counts[index]).then(|| (self.starts[index] + field) as usize)
    }

    #[inline]
    pub(crate) fn component_columns(&self, index: usize) -> std::ops::Range<usize> {
        let start = self.starts[index] as usize;
        start..start + self.counts[index] as usize
    }

    pub(crate) fn edge(&self, component: ComponentId, add: bool) -> Option<ArchetypeId> {
        let edges = if add {
            &self.add_edges
        } else {
            &self.remove_edges
        };
        edges.iter().find(|(c, _)| *c == component).map(|(_, a)| *a)
    }
}
