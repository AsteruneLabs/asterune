#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct Entity {
    pub index: u32,
    pub generation: u32,
}

impl Entity {
    pub const NULL: Entity = Entity {
        index: 0,
        generation: 0,
    };

    pub const fn is_null(self) -> bool {
        self.generation == 0
    }

    pub const fn to_bits(self) -> u64 {
        ((self.generation as u64) << 32) | self.index as u64
    }

    pub const fn from_bits(bits: u64) -> Entity {
        Entity {
            index: bits as u32,
            generation: (bits >> 32) as u32,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OwnerId(pub u32);

impl OwnerId {
    pub const NONE: OwnerId = OwnerId(0);
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Meta {
    pub generation: u32,
    pub table: u32,
    pub row: u32,
}

impl Meta {
    pub const DEAD: u32 = u32::MAX;
}

#[derive(Default)]
pub(crate) struct Entities {
    pub metas: Vec<Meta>,
    free: Vec<u32>,
    alive: usize,
}

impl Entities {
    pub fn alive(&self) -> usize {
        self.alive
    }

    #[inline]
    pub fn allocate(&mut self, table: u32, row: u32) -> Entity {
        self.alive += 1;
        if let Some(index) = self.free.pop() {
            let meta = &mut self.metas[index as usize];
            meta.table = table;
            meta.row = row;
            Entity {
                index,
                generation: meta.generation,
            }
        } else {
            let index = u32::try_from(self.metas.len()).expect("fewer than 2^32 entities");
            self.metas.push(Meta {
                generation: 1,
                table,
                row,
            });
            Entity {
                index,
                generation: 1,
            }
        }
    }

    pub fn reserve(&mut self, additional: usize) {
        let reused = self.free.len().min(additional);
        self.metas.reserve(additional - reused);
    }

    #[inline]
    pub fn get(&self, entity: Entity) -> Option<&Meta> {
        let meta = self.metas.get(entity.index as usize)?;
        (meta.generation == entity.generation && meta.table != Meta::DEAD).then_some(meta)
    }

    #[inline]
    pub fn set_location(&mut self, index: u32, table: u32, row: u32) {
        let meta = &mut self.metas[index as usize];
        meta.table = table;
        meta.row = row;
    }

    pub fn generations(&self) -> (Vec<u32>, Vec<u32>) {
        (
            self.metas.iter().map(|meta| meta.generation).collect(),
            self.free.clone(),
        )
    }

    pub fn seed(&mut self, generations: &[u32], free: &[u32], order: &[Entity]) {
        self.metas = generations
            .iter()
            .map(|&generation| Meta {
                generation,
                table: Meta::DEAD,
                row: 0,
            })
            .collect();
        for entity in order {
            if let Some(meta) = self.metas.get_mut(entity.index as usize) {
                meta.generation = entity.generation;
            }
        }
        self.free = free.to_vec();
        self.free
            .extend(order.iter().rev().map(|entity| entity.index));
        self.alive = 0;
    }

    #[inline]
    pub fn free(&mut self, index: u32) {
        let meta = &mut self.metas[index as usize];
        meta.table = Meta::DEAD;
        meta.generation = meta.generation.wrapping_add(1).max(1);
        self.free.push(index);
        self.alive -= 1;
    }
}
