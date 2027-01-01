use crate::bundle::Bundle;
use crate::component::{Component, ComponentId};
use crate::entity::{Entity, OwnerId};
use crate::events::EventStream;
use crate::world::EntityWorld;

const MAX_DYNAMIC: usize = 32;

type Apply = unsafe fn(&mut EntityWorld, Entity, OwnerId, *const u8);

#[derive(Clone, Copy)]
enum Op {
    Despawn(Entity),
    DespawnOwner(OwnerId),
    Typed {
        apply: Apply,
        entity: Entity,
        owner: OwnerId,
        offset: u32,
    },
    Dynamic {
        owner: OwnerId,
        offset: u32,
        count: u32,
    },
    Remove {
        entity: Entity,
        component: ComponentId,
    },
    Insert {
        entity: Entity,
        component: ComponentId,
        offset: u32,
        len: u32,
    },
}

#[derive(Default)]
pub struct CommandBuffer {
    ops: Vec<Op>,
    data: Vec<u8>,
}

// SAFETY: the buffer holds plain bytes of `Send` values and function pointers.
unsafe impl Send for CommandBuffer {}

impl CommandBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn clear(&mut self) {
        self.ops.clear();
        self.data.clear();
    }

    pub fn held(&self) -> (usize, usize) {
        (self.ops.len(), self.data.len())
    }

    pub fn room(&self) -> (usize, usize) {
        (self.ops.capacity(), self.data.capacity())
    }

    pub fn keep_room(&mut self, ops: usize, bytes: usize) {
        if self.ops.capacity() < ops {
            self.ops.reserve(ops - self.ops.len());
        }
        if self.data.capacity() < bytes {
            self.data.reserve(bytes - self.data.len());
        }
    }

    fn push_value<T: Copy>(&mut self, value: &T) -> u32 {
        let offset = u32::try_from(self.data.len()).expect("a command buffer under 4 GiB");
        // SAFETY: a `Copy` value's bytes; read back with `read_unaligned`.
        let bytes = unsafe {
            std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
        };
        self.data.extend_from_slice(bytes);
        offset
    }

    pub fn despawn(&mut self, entity: Entity) {
        self.ops.push(Op::Despawn(entity));
    }

    pub fn despawn_owner(&mut self, owner: OwnerId) {
        self.ops.push(Op::DespawnOwner(owner));
    }

    pub fn spawn<B: Bundle>(&mut self, bundle: B) {
        self.spawn_owned(OwnerId::NONE, bundle);
    }

    pub fn spawn_owned<B: Bundle>(&mut self, owner: OwnerId, bundle: B) {
        unsafe fn apply<B: Bundle>(
            world: &mut EntityWorld,
            _: Entity,
            owner: OwnerId,
            data: *const u8,
        ) {
            // SAFETY: written by `push_value::<B>`.
            let bundle = unsafe { data.cast::<B>().read_unaligned() };
            world.spawn_owned(owner, bundle);
        }
        let offset = self.push_value(&bundle);
        self.ops.push(Op::Typed {
            apply: apply::<B>,
            entity: Entity::NULL,
            owner,
            offset,
        });
    }

    pub fn insert<C: Component>(&mut self, entity: Entity, value: C) {
        unsafe fn apply<C: Component>(
            world: &mut EntityWorld,
            entity: Entity,
            _: OwnerId,
            data: *const u8,
        ) {
            // SAFETY: written by `push_value::<C>`.
            let value = unsafe { data.cast::<C>().read_unaligned() };
            world.insert(entity, value);
        }
        let offset = self.push_value(&value);
        self.ops.push(Op::Typed {
            apply: apply::<C>,
            entity,
            owner: OwnerId::NONE,
            offset,
        });
    }

    pub fn remove<C: Component>(&mut self, entity: Entity) {
        unsafe fn apply<C: Component>(
            world: &mut EntityWorld,
            entity: Entity,
            _: OwnerId,
            _: *const u8,
        ) {
            world.remove::<C>(entity);
        }
        self.ops.push(Op::Typed {
            apply: apply::<C>,
            entity,
            owner: OwnerId::NONE,
            offset: 0,
        });
    }

    pub fn remove_id(&mut self, entity: Entity, component: ComponentId) {
        self.ops.push(Op::Remove { entity, component });
    }

    pub fn insert_dynamic(&mut self, entity: Entity, component: ComponentId, bytes: &[u8]) {
        let offset = u32::try_from(self.data.len()).expect("a command buffer under 4 GiB");
        self.data.extend_from_slice(bytes);
        self.ops.push(Op::Insert {
            entity,
            component,
            offset,
            len: bytes.len() as u32,
        });
    }

    /// # Panics
    ///
    /// With more than 32 components.
    pub fn spawn_dynamic(&mut self, owner: OwnerId, components: &[(ComponentId, &[u8])]) {
        assert!(
            components.len() <= MAX_DYNAMIC,
            "at most {MAX_DYNAMIC} components per spawn"
        );
        let offset = u32::try_from(self.data.len()).expect("a command buffer under 4 GiB");
        for (id, bytes) in components {
            self.data.extend_from_slice(&id.0.to_le_bytes());
            self.data
                .extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            self.data.extend_from_slice(bytes);
        }
        self.ops.push(Op::Dynamic {
            owner,
            offset,
            count: components.len() as u32,
        });
    }

    pub fn send<T: Copy + Send + Sync + 'static>(&mut self, stream: EventStream<T>, event: T) {
        unsafe fn apply<T: Copy + Send + Sync + 'static>(
            world: &mut EntityWorld,
            entity: Entity,
            _: OwnerId,
            data: *const u8,
        ) {
            // SAFETY: written by `push_value::<T>`.
            let event = unsafe { data.cast::<T>().read_unaligned() };
            world
                .events
                .push(EventStream::<T>::from_index(entity.index), event);
        }
        let offset = self.push_value(&event);
        self.ops.push(Op::Typed {
            apply: apply::<T>,
            entity: Entity {
                index: stream.index(),
                generation: 0,
            },
            owner: OwnerId::NONE,
            offset,
        });
    }

    pub fn apply(&mut self, world: &mut EntityWorld) {
        for op in self.ops.drain(..) {
            match op {
                Op::Despawn(entity) => {
                    world.despawn(entity);
                }
                Op::DespawnOwner(owner) => {
                    world.despawn_owner(owner);
                }
                Op::Typed {
                    apply,
                    entity,
                    owner,
                    offset,
                } => {
                    // SAFETY: `apply` was paired with the value at `offset`.
                    unsafe {
                        apply(
                            world,
                            entity,
                            owner,
                            self.data.as_ptr().add(offset as usize),
                        )
                    };
                }
                Op::Dynamic {
                    owner,
                    offset,
                    count,
                } => {
                    let mut components: [(ComponentId, &[u8]); MAX_DYNAMIC] =
                        [(ComponentId(0), &[]); MAX_DYNAMIC];
                    let mut at = offset as usize;
                    for slot in components.iter_mut().take(count as usize) {
                        let id =
                            u32::from_le_bytes(self.data[at..at + 4].try_into().expect("4 bytes"));
                        let len = u32::from_le_bytes(
                            self.data[at + 4..at + 8].try_into().expect("4 bytes"),
                        ) as usize;
                        *slot = (ComponentId(id), &self.data[at + 8..at + 8 + len]);
                        at += 8 + len;
                    }
                    world.spawn_dynamic(owner, &components[..count as usize]);
                }
                Op::Remove { entity, component } => {
                    world.remove_id(entity, component);
                }
                Op::Insert {
                    entity,
                    component,
                    offset,
                    len,
                } => {
                    let (offset, len) = (offset as usize, len as usize);
                    world.insert_dynamic(entity, component, &self.data[offset..offset + len]);
                }
            }
        }
        self.data.clear();
    }
}

impl EntityWorld {
    pub fn apply(&mut self, commands: &mut CommandBuffer) {
        commands.apply(self);
    }
}
