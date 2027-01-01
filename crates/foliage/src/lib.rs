use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{Entity, OwnerId, Region};
use rustc_hash::{FxHashMap, FxHashSet};

use asterune_runtime::entities::{
    Collider, Entities, LodRange, Mesh, MeshAsset, MeshPart, Promotable, SavedRow, Transform, Wind,
    foliage::{Chopped, FoliageBackend, FoliageRegistration},
};
use asterune_runtime::instance::object::Shape;
use asterune_runtime::instance::{
    ComponentClass, FOLIAGE_CELL, FoliageCell, FoliageComponent, FoliageType, InstanceArena,
    InstanceComponent, InstanceId,
};

const CELLS_PER_FRAME: usize = 64;
const HYSTERESIS: f32 = 1.15;

#[derive(Clone, Copy)]
struct Kind {
    mesh: u32,
    scale_min: f32,
    scale_span: f32,
    wind: f32,
    cull: f32,
    trunk: Option<(f32, f32)>,
    promotable: bool,
}

#[derive(Default)]
struct State {
    revision: u64,
    types: Vec<FoliageType>,
    seen: std::sync::Arc<
        std::collections::BTreeMap<FoliageCell, asterune_runtime::instance::CellBlob>,
    >,
    kinds: Vec<Kind>,
    cells: Vec<FoliageCell>,
    index: FxHashMap<FoliageCell, u32>,
    loaded: FxHashSet<FoliageCell>,
    removed: FxHashMap<u32, FxHashSet<u32>>,
    looks: Vec<u64>,
}

#[derive(Default)]
struct Foliages {
    states: FxHashMap<InstanceId, State>,
    live: Vec<InstanceId>,
    wanted: Vec<(f32, FoliageCell)>,
}

inventory::submit! {
    FoliageRegistration(|| Box::new(Foliages::default()))
}

fn part_key(cell: FoliageCell) -> u64 {
    (u64::from(cell.x as u32) << 32) | u64::from(cell.z as u32)
}

const MAX_MESH_FOLIAGE_PARTS: usize = 16;

fn mesh_parts(arena: &InstanceArena, root: InstanceId, path: &str) -> Option<Vec<MeshPart>> {
    let id = asterune_runtime::instance::paths::resolve_path(arena, root, path)?;
    let (base, turn) = asterune_runtime::entities::template_base(arena, id)?;
    let inverse = turn.inverse();
    struct Found<'a> {
        object: &'a asterune_runtime::instance::object::ObjectComponent,
        pose: asterune_runtime::instance::object::Pose,
        size: Vec3,
        bounds: asterune_runtime::world::Aabb,
    }
    let mut found: Vec<(InstanceId, Found<'_>)> = std::iter::once(id)
        .chain(arena.descendants(id))
        .filter_map(|each| {
            let object = arena.object(each)?;
            let geometry = object.geometry.as_ref()?;
            object
                .renderable
                .as_ref()
                .filter(|look| look.transparency < 0.999)?;
            let pose = arena.world_pose(each)?;
            let bounds = asterune_runtime::world::collision_bounds_of(pose, geometry.size);
            Some((
                each,
                Found {
                    object,
                    pose,
                    size: geometry.size,
                    bounds,
                },
            ))
        })
        .collect();
    if found.is_empty() {
        return None;
    }
    found.sort_by(|(_, a), (_, b)| {
        let volume = |s: Vec3| s.x * s.y * s.z;
        volume(b.size).total_cmp(&volume(a.size))
    });
    found.truncate(MAX_MESH_FOLIAGE_PARTS);
    let height = found
        .iter()
        .map(|(_, part)| part.bounds.max.y - base.y)
        .fold(0.0f32, f32::max)
        .max(0.01);
    Some(
        found
            .into_iter()
            .filter_map(|(_, part)| {
                let mut mesh = MeshPart::of_object(
                    part.object,
                    inverse * (part.pose.position - base),
                    inverse * part.pose.rotation,
                )?;
                mesh.sways = part.bounds.min.y - base.y > height * 0.25;
                Some(mesh)
            })
            .collect(),
    )
}

fn looks_of(arena: &InstanceArena, root: Option<InstanceId>, types: &[FoliageType]) -> Vec<u64> {
    use std::hash::{Hash, Hasher};
    types
        .iter()
        .map(|kind| {
            if kind.mesh.is_empty() {
                return 0;
            }
            let mut hasher = rustc_hash::FxHasher::default();
            if let Some(id) = root.and_then(|root| {
                asterune_runtime::instance::paths::resolve_path(arena, root, &kind.mesh)
            }) {
                for each in std::iter::once(id).chain(arena.descendants(id)) {
                    each.hash(&mut hasher);
                    arena.mutation_revision(each).hash(&mut hasher);
                }
            }
            hasher.finish() | 1
        })
        .collect()
}

fn top_of(arena: &InstanceArena, id: InstanceId) -> InstanceId {
    let mut top = id;
    while let Some(parent) = arena.get(top).and_then(|node| node.parent) {
        top = parent;
    }
    top
}

fn kind_of(
    entities: &mut Entities,
    arena: &InstanceArena,
    root: InstanceId,
    foliage: &FoliageType,
) -> Kind {
    let from_mesh = (!foliage.mesh.is_empty())
        .then(|| mesh_parts(arena, root, &foliage.mesh))
        .flatten();
    let parts = from_mesh.unwrap_or_else(|| {
        foliage
            .shapes
            .iter()
            .map(|p| MeshPart {
                shape: Shape::from_wire_id(p.shape),
                size: Vec3::from_array(p.size),
                color: p.color,
                offset: Vec3::from_array(p.offset),
                rotation: Quat::from_array(p.rotation),
                sways: p.sways,
                geometry: None,
                material: None,
                worn: None,
            })
            .collect()
    });
    let mut asset = MeshAsset::parts(parts);
    asset.cull_distance = foliage.cull_distance;
    asset.shadow_distance = foliage.shadow_distance;
    asset.impostor_distance = foliage.impostor_distance;
    Kind {
        mesh: entities.meshes_mut().intern(asset),
        scale_min: foliage.scale_min,
        scale_span: foliage.scale_max - foliage.scale_min,
        wind: foliage.wind,
        cull: foliage.cull_distance,
        trunk: (foliage.trunk_radius > 0.0 && foliage.trunk_height > 0.0)
            .then_some((foliage.trunk_radius, foliage.trunk_height)),
        promotable: !foliage.template.is_empty(),
    }
}

fn load_cell(
    entities: &mut Entities,
    id: InstanceId,
    foliage: &FoliageComponent,
    state: &State,
    cell: FoliageCell,
) {
    let Some(blob) = foliage.cells.get(&cell) else {
        return;
    };
    let Some(&index) = state.index.get(&cell) else {
        return;
    };
    let owner = entities.owner_for_part(id, part_key(cell));
    let removed = state.removed.get(&index);
    let mut rows: Vec<(u32, asterune_runtime::instance::FoliagePlacement)> =
        Vec::with_capacity(blob.len());
    let mut row = 0u32;
    if blob
        .decode(cell, |placement| {
            if removed.is_none_or(|r| !r.contains(&row))
                && (placement.kind as usize) < state.kinds.len()
            {
                rows.push((row, placement));
            }
            row += 1;
        })
        .is_err()
    {
        return;
    }
    rows.sort_by_key(|(_, p)| p.kind);
    for group in rows.chunk_by(|a, b| a.1.kind == b.1.kind) {
        let index_of_kind = u32::from(group[0].1.kind);
        let kind = state.kinds[index_of_kind as usize];
        spawn_group(entities, owner, index, index_of_kind, kind, group);
    }
}

fn spawn_group(
    entities: &mut Entities,
    owner: OwnerId,
    cell: u32,
    kind_index: u32,
    kind: Kind,
    rows: &[(u32, asterune_runtime::instance::FoliagePlacement)],
) {
    let base = move |(row, p): &(u32, asterune_runtime::instance::FoliagePlacement)| {
        let scale = kind.scale_min + kind.scale_span * f32::from(p.scale) / 255.0;
        let phase = (p.position.x * 0.37 + p.position.z * 0.61).rem_euclid(std::f32::consts::TAU);
        (
            Transform {
                position: p.position,
                rotation: p.rotation,
                scale,
            },
            Mesh {
                asset: kind.mesh,
                variant: 0,
            },
            Wind {
                stiffness: kind.wind,
                phase,
            },
            LodRange {
                cull_distance: kind.cull,
            },
            SavedRow { cell, row: *row },
        )
    };
    let collider = |(_, p): &(u32, asterune_runtime::instance::FoliagePlacement)| {
        let (radius, height) = kind.trunk.expect("a trunk");
        let scale = kind.scale_min + kind.scale_span * f32::from(p.scale) / 255.0;
        Collider {
            shape: Collider::CAPSULE,
            size: Vec3::new(radius * 2.0, height, 0.0) * scale,
        }
    };
    let promotable = Promotable {
        template: kind_index,
    };
    let world = entities.world_mut();
    match (kind.trunk.is_some(), kind.promotable) {
        (false, false) => {
            world.spawn_batch(owner, rows.iter().map(base), None);
        }
        (true, false) => {
            world.spawn_batch(
                owner,
                rows.iter().map(|r| {
                    let (t, m, w, l, s) = base(r);
                    (t, m, w, l, s, collider(r))
                }),
                None,
            );
        }
        (false, true) => {
            world.spawn_batch(
                owner,
                rows.iter().map(|r| {
                    let (t, m, w, l, s) = base(r);
                    (t, m, w, l, s, promotable)
                }),
                None,
            );
        }
        (true, true) => {
            world.spawn_batch(
                owner,
                rows.iter().map(|r| {
                    let (t, m, w, l, s) = base(r);
                    (t, m, w, l, s, collider(r), promotable)
                }),
                None,
            );
        }
    }
}

impl FoliageBackend for Foliages {
    fn step(&mut self, entities: &mut Entities, arena: &InstanceArena, focus: Option<Vec3>) {
        let ids = arena.component_ids(ComponentClass::Foliage);
        if ids.is_empty() && self.states.is_empty() {
            return;
        }
        self.live.clear();
        for &id in ids.iter() {
            let Some(InstanceComponent::Foliage(foliage)) = arena.get(id).map(|n| &n.component)
            else {
                continue;
            };
            if !asterune_runtime::entities::in_tree(arena, id) {
                continue;
            }
            self.live.push(id);
            let state = self.states.entry(id).or_default();
            let fresh = state.kinds.is_empty() && state.cells.is_empty();
            let changed = state.revision != foliage.revision
                || !std::sync::Arc::ptr_eq(&state.seen, &foliage.cells);
            let root = top_of(arena, id);
            let looks = if foliage.types.iter().any(|kind| !kind.mesh.is_empty()) {
                looks_of(arena, Some(root), &foliage.types)
            } else {
                Vec::new()
            };
            let looks_changed = !fresh && state.looks != looks;
            if !fresh && changed && !looks_changed && state.types == foliage.types {
                let (old, new) = (&state.seen, &foliage.cells);
                let changed: Vec<FoliageCell> = old
                    .iter()
                    .filter(|(cell, blob)| {
                        new.get(cell)
                            .is_none_or(|b| !std::sync::Arc::ptr_eq(&b.0, &blob.0))
                    })
                    .map(|(cell, _)| *cell)
                    .chain(new.keys().filter(|cell| !old.contains_key(cell)).copied())
                    .collect();
                for cell in changed {
                    if state.loaded.remove(&cell) {
                        let owner = entities.owner_for_part(id, part_key(cell));
                        entities.world_mut().despawn_owner(owner);
                    }
                    match state.index.get(&cell) {
                        Some(&index) => {
                            state.removed.remove(&index);
                        }
                        None => {
                            state.index.insert(cell, state.cells.len() as u32);
                            state.cells.push(cell);
                        }
                    }
                }
                state.revision = foliage.revision;
                state.seen = foliage.cells.clone();
            } else if fresh || changed || looks_changed {
                for &cell in &state.loaded {
                    let owner = entities.owner_for_part(id, part_key(cell));
                    entities.world_mut().despawn_owner(owner);
                }
                *state = State {
                    revision: foliage.revision,
                    types: foliage.types.clone(),
                    seen: foliage.cells.clone(),
                    ..State::default()
                };
                state.kinds = foliage
                    .types
                    .iter()
                    .map(|t| kind_of(entities, arena, root, t))
                    .collect();
                state.looks = looks;
                state.cells = foliage.cells.keys().copied().collect();
                state.index = state
                    .cells
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (*c, i as u32))
                    .collect();
            }
            let reach = foliage.stream_distance;
            let streaming = reach > 0.0 && focus.is_some();
            let distance = |cell: FoliageCell| {
                focus.map_or(0.0, |f| {
                    let c = cell.centre();
                    Vec3::new(c.x - f.x, 0.0, c.z - f.z).length()
                })
            };
            let wanted = &mut self.wanted;
            wanted.clear();
            wanted.extend(
                state
                    .cells
                    .iter()
                    .filter(|c| !state.loaded.contains(c) && foliage.cells.contains_key(c))
                    .map(|&c| (distance(c), c))
                    .filter(|(d, _)| !streaming || *d <= reach + FOLIAGE_CELL * 0.71),
            );
            if streaming {
                wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
                let gone: Vec<FoliageCell> = state
                    .loaded
                    .iter()
                    .copied()
                    .filter(|&c| distance(c) > reach * HYSTERESIS + FOLIAGE_CELL * 0.71)
                    .collect();
                for cell in gone {
                    let owner = entities.owner_for_part(id, part_key(cell));
                    entities.world_mut().despawn_owner(owner);
                    state.loaded.remove(&cell);
                }
            }
            let budget = if streaming && !fresh {
                CELLS_PER_FRAME
            } else {
                usize::MAX
            };
            let take: Vec<FoliageCell> = wanted.iter().take(budget).map(|(_, c)| *c).collect();
            for cell in take {
                load_cell(entities, id, foliage, state, cell);
                state.loaded.insert(cell);
            }
        }
        let live = &self.live;
        let gone: Vec<InstanceId> = self
            .states
            .keys()
            .copied()
            .filter(|id| !live.contains(id))
            .collect();
        for id in gone {
            self.states.remove(&id);
            let owners = entities.owners_of_instance(id).to_vec();
            for owner in owners {
                entities.world_mut().despawn_owner(owner);
            }
        }
    }

    fn foliage_kind_of(&self, foliage: InstanceId, asset: u32) -> Option<u32> {
        self.states
            .get(&foliage)?
            .kinds
            .iter()
            .position(|kind| kind.mesh == asset)
            .map(|index| index as u32)
    }

    fn foliage_cell_at(&self, foliage: InstanceId, index: u32) -> Option<FoliageCell> {
        self.states
            .get(&foliage)?
            .cells
            .get(index as usize)
            .copied()
    }

    fn chop_foliage(
        &mut self,
        entities: &mut Entities,
        foliage: InstanceId,
        near: Vec3,
        radius: f32,
        choppable: &[bool],
    ) -> Option<(Chopped, SavedRow)> {
        let owners: FxHashSet<OwnerId> = entities
            .owners_of_instance(foliage)
            .iter()
            .copied()
            .collect();
        let fields = entities.fields();
        let (row_cell, row_row, template) = (
            fields.saved_cell,
            fields.saved_row,
            fields.promotable_template,
        );
        let mut query = entities
            .world_mut()
            .query()
            .read::<Transform>()
            .read::<SavedRow>()
            .read::<Promotable>()
            .region(Region::Near {
                centre: near,
                radius,
            })
            .build();
        let mut best: Option<(f32, Entity, Vec3, Quat, f32, u32, u32, u32)> = None;
        query.for_each_chunk_ref(entities.world(), |chunk| {
            if !owners.contains(&chunk.owner()) {
                return;
            }
            let chunk_entities = chunk.entities();
            let (position, rotation, scale) = (
                chunk.read(fields.position),
                chunk.read(fields.rotation),
                chunk.read(fields.scale),
            );
            let (cells, rows, kinds) = (
                chunk.read(row_cell),
                chunk.read(row_row),
                chunk.read(template),
            );
            for i in 0..chunk.len() {
                if !choppable.get(kinds[i] as usize).copied().unwrap_or(false) {
                    continue;
                }
                let d = position[i].distance(near);
                if d <= radius && best.is_none_or(|b| d < b.0) {
                    best = Some((
                        d,
                        chunk_entities[i],
                        position[i],
                        rotation[i],
                        scale[i],
                        cells[i],
                        rows[i],
                        kinds[i],
                    ));
                }
            }
        });
        let (_, entity, position, rotation, scale, cell, row, kind) = best?;
        let state = self.states.get_mut(&foliage)?;
        entities.world_mut().despawn(entity);
        state.removed.entry(cell).or_default().insert(row);
        let kind = kind as usize;
        let chopped = Chopped {
            entity,
            kind,
            position,
            rotation,
            scale,
        };
        Some((chopped, SavedRow { cell, row }))
    }

    fn remove_foliage_row(
        &mut self,
        entities: &mut Entities,
        foliage: InstanceId,
        cell: u32,
        row: u32,
    ) {
        let Some(state) = self.states.get_mut(&foliage) else {
            return;
        };
        if !state.removed.entry(cell).or_default().insert(row) {
            return;
        }
        let owners: FxHashSet<OwnerId> = entities
            .owners_of_instance(foliage)
            .iter()
            .copied()
            .collect();
        let fields = entities.fields();
        let mut query = entities.world_mut().query().read::<SavedRow>().build();
        let mut found = None;
        query.for_each_chunk_ref(entities.world(), |chunk| {
            if found.is_some() || !owners.contains(&chunk.owner()) {
                return;
            }
            let (cells, rows) = (chunk.read(fields.saved_cell), chunk.read(fields.saved_row));
            for i in 0..chunk.len() {
                if cells[i] == cell && rows[i] == row {
                    found = Some(chunk.entities()[i]);
                    return;
                }
            }
        });
        if let Some(entity) = found {
            entities.world_mut().despawn(entity);
        }
    }

    fn foliage_owners_into(&self, entities: &Entities, out: &mut Vec<OwnerId>) {
        out.extend(
            self.states
                .keys()
                .flat_map(|foliage| entities.owners_of_instance(*foliage).iter().copied()),
        );
    }

    fn foliage_removed(&self, foliage: InstanceId) -> Vec<(FoliageCell, Vec<u32>)> {
        let Some(state) = self.states.get(&foliage) else {
            return Vec::new();
        };
        let mut out: Vec<(FoliageCell, Vec<u32>)> = state
            .removed
            .iter()
            .map(|(&cell, rows)| {
                let mut rows: Vec<u32> = rows.iter().copied().collect();
                rows.sort_unstable();
                (state.cells[cell as usize], rows)
            })
            .collect();
        out.sort_by_key(|(cell, _)| *cell);
        out
    }

    fn foliage_cells_loaded(&self, foliage: InstanceId) -> usize {
        self.states.get(&foliage).map_or(0, |s| s.loaded.len())
    }
}
