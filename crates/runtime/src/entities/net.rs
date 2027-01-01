use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{Cell, ComponentId, Entity, OwnerId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::host::{CELL_SIZE, Entities};
use super::meshes::{MeshAsset, MeshPart, MeshSource};
use crate::instance::InstanceId;
use crate::instance::object::Shape;

pub const RELEVANT_RINGS: i32 = 2;
pub const SERVER_BYTES_PER_SECOND: usize = 128 * 1024;
const SPAWN_SHARE: f32 = 0.75;
pub const CORRECTIONS_PER_PASS: usize = 512;
const LARGEST_ENTRY: usize = 48;
const SMALLEST_SPAWN: usize = 11;
const SMALLEST_CORRECTION: usize = 14;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NetMode {
    #[default]
    Local,
    Saved,
    Server,
}

impl NetMode {
    pub fn from_name(name: &str) -> Option<NetMode> {
        match name {
            "Local" => Some(NetMode::Local),
            "Saved" => Some(NetMode::Saved),
            "Server" => Some(NetMode::Server),
            _ => None,
        }
    }
}

const TEMPLATE: u8 = 1;
const SPAWN: u8 = 2;
const DESPAWN: u8 = 3;
const CORRECT: u8 = 4;
const FOLIAGE_REMOVED: u8 = 5;
const MESH: u8 = 6;

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn get_varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    let mut shift = 0;
    loop {
        let byte = *bytes.get(*at)?;
        *at += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn get_f32(bytes: &[u8], at: &mut usize) -> Option<f32> {
    let v = f32::from_le_bytes(bytes.get(*at..*at + 4)?.try_into().ok()?);
    *at += 4;
    Some(v)
}

fn put_vec3(out: &mut Vec<u8>, v: Vec3) {
    for c in v.to_array() {
        put_f32(out, c);
    }
}

fn get_vec3(bytes: &[u8], at: &mut usize) -> Option<Vec3> {
    Some(Vec3::new(
        get_f32(bytes, at)?,
        get_f32(bytes, at)?,
        get_f32(bytes, at)?,
    ))
}

fn put_cell(out: &mut Vec<u8>, cell: Cell) {
    put_varint(out, zigzag(i64::from(cell.x)));
    put_varint(out, zigzag(i64::from(cell.z)));
}

fn get_cell(bytes: &[u8], at: &mut usize) -> Option<Cell> {
    let x = i32::try_from(unzigzag(get_varint(bytes, at)?)).ok()?;
    let z = i32::try_from(unzigzag(get_varint(bytes, at)?)).ok()?;
    Some(Cell::new(x, z))
}

fn put_position(out: &mut Vec<u8>, cell: Cell, p: Vec3) {
    let (min, _) = cell.bounds(CELL_SIZE);
    let q = |v: f32| (v * 1000.0).round().clamp(0.0, 65535.0) as u16;
    out.extend_from_slice(&q(p.x - min.x).to_le_bytes());
    let band = ((p.y + 32.768) / 65.536).floor();
    put_varint(out, zigzag(band as i64));
    out.extend_from_slice(&q(p.y + 32.768 - band * 65.536).to_le_bytes());
    out.extend_from_slice(&q(p.z - min.y).to_le_bytes());
}

fn get_position(bytes: &[u8], at: &mut usize, cell: Cell) -> Option<Vec3> {
    let (min, _) = cell.bounds(CELL_SIZE);
    let u = |bytes: &[u8], at: &mut usize| -> Option<f32> {
        let v = u16::from_le_bytes(bytes.get(*at..*at + 2)?.try_into().ok()?);
        *at += 2;
        Some(f32::from(v) / 1000.0)
    };
    let x = u(bytes, at)?;
    let band = unzigzag(get_varint(bytes, at)?) as f32;
    let y = u(bytes, at)? - 32.768 + band * 65.536;
    let z = u(bytes, at)?;
    Some(Vec3::new(min.x + x, y, min.y + z))
}

fn put_velocity(out: &mut Vec<u8>, v: Vec3) {
    for c in v.to_array() {
        let q = (c * 100.0).round().clamp(-32767.0, 32767.0) as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
}

fn get_velocity(bytes: &[u8], at: &mut usize) -> Option<Vec3> {
    let mut v = [0.0f32; 3];
    for c in &mut v {
        let q = i16::from_le_bytes(bytes.get(*at..*at + 2)?.try_into().ok()?);
        *at += 2;
        *c = f32::from(q) / 100.0;
    }
    Some(Vec3::from_array(v))
}

fn put_rotation(out: &mut Vec<u8>, q: Quat) {
    let q = q.normalize();
    let a = q.to_array();
    let (largest, _) = a.iter().enumerate().fold((0, 0.0f32), |best, (i, v)| {
        if v.abs() > best.1 { (i, v.abs()) } else { best }
    });
    let sign = if a[largest] < 0.0 { -1.0 } else { 1.0 };
    out.push(largest as u8);
    for (i, v) in a.iter().enumerate() {
        if i != largest {
            let q = (v * sign * std::f32::consts::SQRT_2 * 32767.0)
                .round()
                .clamp(-32767.0, 32767.0) as i16;
            out.extend_from_slice(&q.to_le_bytes());
        }
    }
}

fn get_rotation(bytes: &[u8], at: &mut usize) -> Option<Quat> {
    let largest = *bytes.get(*at)? as usize;
    *at += 1;
    if largest > 3 {
        return None;
    }
    let mut a = [0.0f32; 4];
    let mut sum = 0.0;
    for (i, slot) in a.iter_mut().enumerate() {
        if i == largest {
            continue;
        }
        let q = i16::from_le_bytes(bytes.get(*at..*at + 2)?.try_into().ok()?);
        *at += 2;
        *slot = f32::from(q) / 32767.0 / std::f32::consts::SQRT_2;
        sum += *slot * *slot;
    }
    a[largest] = (1.0 - sum).max(0.0).sqrt();
    Some(Quat::from_array(a).normalize())
}

fn put_mesh(out: &mut Vec<u8>, mesh: &MeshAsset) {
    match &mesh.source {
        MeshSource::Shape(shape) => {
            out.push(0);
            out.push(*shape as u8);
        }
        MeshSource::Asset(id) => {
            out.push(1);
            put_varint(out, id.len() as u64);
            out.extend_from_slice(id.as_bytes());
        }
        MeshSource::Parts(parts) => {
            out.push(2);
            put_varint(out, parts.len() as u64);
            for part in parts {
                out.push(part.shape as u8);
                put_vec3(out, part.size);
                put_vec3(out, Vec3::from_array(part.color));
                put_vec3(out, part.offset);
                for c in part.rotation.to_array() {
                    put_f32(out, c);
                }
                out.push(u8::from(part.sways));
            }
        }
    }
    put_vec3(out, mesh.size);
    put_vec3(out, Vec3::from_array(mesh.color));
    out.push(mesh.material);
    out.push(u8::from(mesh.casts_shadow));
    put_f32(out, mesh.cull_distance);
    put_f32(out, mesh.shadow_distance);
    put_f32(out, mesh.impostor_distance);
}

fn get_mesh(bytes: &[u8], at: &mut usize) -> Option<MeshAsset> {
    let byte = |at: &mut usize| -> Option<u8> {
        let b = *bytes.get(*at)?;
        *at += 1;
        Some(b)
    };
    let source = match byte(at)? {
        0 => MeshSource::Shape(Shape::from_wire_id(byte(at)?)),
        1 => {
            let len = get_varint(bytes, at)? as usize;
            let id = std::str::from_utf8(bytes.get(*at..at.checked_add(len)?)?)
                .ok()?
                .to_owned();
            *at += len;
            MeshSource::Asset(id)
        }
        2 => {
            let n = get_varint(bytes, at)? as usize;
            let mut parts = Vec::with_capacity(n.min(256));
            for _ in 0..n {
                let shape = Shape::from_wire_id(byte(at)?);
                let size = get_vec3(bytes, at)?;
                let color = get_vec3(bytes, at)?.to_array();
                let offset = get_vec3(bytes, at)?;
                let rotation = Quat::from_array([
                    get_f32(bytes, at)?,
                    get_f32(bytes, at)?,
                    get_f32(bytes, at)?,
                    get_f32(bytes, at)?,
                ]);
                let sways = byte(at)? != 0;
                parts.push(MeshPart {
                    shape,
                    size,
                    color,
                    offset,
                    rotation,
                    sways,
                    geometry: None,
                    material: None,
                    worn: None,
                });
            }
            MeshSource::Parts(parts)
        }
        _ => return None,
    };
    Some(MeshAsset {
        source,
        size: get_vec3(bytes, at)?,
        color: get_vec3(bytes, at)?.to_array(),
        material: byte(at)?,
        casts_shadow: byte(at)? != 0,
        cull_distance: get_f32(bytes, at)?,
        shadow_distance: get_f32(bytes, at)?,
        impostor_distance: get_f32(bytes, at)?,
    })
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct TemplateKey(Vec<(u32, Vec<u8>)>);

#[derive(Default)]
struct PlayerView {
    known: FxHashMap<u32, u32>,
    pass: u32,
    templates: FxHashMap<TemplateKey, u32>,
    meshes: FxHashSet<u32>,
    correct_from: u32,
    scratch: PublishScratch,
}

#[derive(Default)]
pub struct EntityPublisher {
    active: bool,
    next_id: u32,
    players: FxHashMap<i64, PlayerView>,
    foliage_removed: Vec<(InstanceId, u32, u32)>,
}

#[derive(Default)]
struct PublishScratch {
    held: Vec<(u32, Entity, Cell)>,
    fresh: Vec<((i32, Cell, u32), Entity)>,
    gone: Vec<u32>,
    body: Vec<u8>,
    entries: Vec<(Cell, std::ops::Range<usize>)>,
}

impl PublishScratch {
    fn clear(&mut self) {
        self.held.clear();
        self.fresh.clear();
        self.gone.clear();
        self.body.clear();
        self.entries.clear();
    }
}

impl EntityPublisher {
    pub fn assign(&mut self) -> u32 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.next_id
    }

    pub fn forget(&mut self, player: i64) {
        self.players.remove(&player);
    }

    pub fn note_foliage_removed(&mut self, foliage: InstanceId, cell: u32, row: u32) {
        if self.active {
            self.foliage_removed.push((foliage, cell, row));
        }
    }

    pub fn activate(&mut self) {
        self.active = true;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn take_foliage_payload(&mut self) -> Vec<u8> {
        if self.foliage_removed.is_empty() {
            return Vec::new();
        }
        self.foliage_removed.sort_unstable();
        let mut out = Vec::new();
        out.push(FOLIAGE_REMOVED);
        put_varint(&mut out, self.foliage_removed.len() as u64);
        for &(foliage, cell, row) in &self.foliage_removed {
            put_varint(&mut out, foliage);
            put_varint(&mut out, u64::from(cell));
            put_varint(&mut out, u64::from(row));
        }
        self.foliage_removed.clear();
        out
    }
}

fn put_grouped(
    out: &mut Vec<u8>,
    tag: u8,
    entries: &[(Cell, std::ops::Range<usize>)],
    body: &[u8],
) {
    if entries.is_empty() {
        return;
    }
    out.push(tag);
    let cells = 1 + entries.windows(2).filter(|w| w[0].0 != w[1].0).count();
    put_varint(out, cells as u64);
    let mut i = 0;
    while i < entries.len() {
        let cell = entries[i].0;
        let n = entries[i..].iter().take_while(|e| e.0 == cell).count();
        put_cell(out, cell);
        put_varint(out, n as u64);
        for (_, range) in &entries[i..i + n] {
            out.extend_from_slice(&body[range.clone()]);
        }
        i += n;
    }
}

impl Entities {
    pub fn publish(&mut self, player: i64, focus: Option<Vec3>, budget: usize) -> Vec<u8> {
        let (ids, f) = (self.ids(), self.fields());
        let mut publisher = std::mem::take(&mut self.publisher);
        let view = publisher.players.entry(player).or_default();
        let out = publish_view(self.world(), self.meshes(), ids, f, view, focus, budget);
        self.publisher = publisher;
        out
    }

    pub fn publish_all(&mut self, requests: &[(i64, Option<Vec3>)], budget: usize) -> Vec<Vec<u8>> {
        use rayon::prelude::*;
        let (ids, f) = (self.ids(), self.fields());
        let mut publisher = std::mem::take(&mut self.publisher);
        let mut views: Vec<(i64, PlayerView)> = requests
            .iter()
            .map(|(player, _)| {
                (
                    *player,
                    publisher.players.remove(player).unwrap_or_default(),
                )
            })
            .collect();
        let (world, meshes) = (self.world(), self.meshes());
        let out = super::pool().install(|| {
            views
                .par_iter_mut()
                .zip(requests.par_iter())
                .map(|((_, view), (_, focus))| {
                    publish_view(world, meshes, ids, f, view, *focus, budget)
                })
                .collect()
        });
        publisher.players.extend(views);
        self.publisher = publisher;
        out
    }
}

fn publish_view(
    world: &asterune_entities::EntityWorld,
    meshes: &super::MeshTable,
    ids: super::BuiltinIds,
    f: super::BuiltinFields,
    view: &mut PlayerView,
    focus: Option<Vec3>,
    budget: usize,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut scratch = std::mem::take(&mut view.scratch);
    scratch.clear();
    view.pass = view.pass.wrapping_add(1);
    let pass = view.pass;
    if let Some(at) = focus {
        let centre = Cell::of(at, CELL_SIZE);
        let mut cells = Vec::with_capacity(((2 * RELEVANT_RINGS + 1) as usize).pow(2));
        for dz in -RELEVANT_RINGS..=RELEVANT_RINGS {
            for dx in -RELEVANT_RINGS..=RELEVANT_RINGS {
                cells.push(Cell::new(centre.x + dx, centre.z + dz));
            }
        }
        let mut query = world.read_query(&[ids.replicated], &[]);
        query.set_region(asterune_entities::Region::Cells(cells));
        let field = f.replicated;
        let (held, fresh) = (&mut scratch.held, &mut scratch.fresh);
        query.for_each_chunk_ref(world, |chunk| {
            let cell = chunk.cell();
            let ring = (cell.x - centre.x).abs().max((cell.z - centre.z).abs());
            if ring > RELEVANT_RINGS {
                return;
            }
            for (entity, id) in chunk.entities().iter().zip(chunk.read(field)) {
                match view.known.get_mut(id) {
                    Some(seen) => {
                        *seen = pass;
                        held.push((*id, *entity, cell));
                    }
                    None => fresh.push(((ring, cell, *id), *entity)),
                }
            }
        });
    }
    let gone = &mut scratch.gone;
    gone.extend(
        view.known
            .iter()
            .filter(|(_, seen)| **seen != pass)
            .map(|(id, _)| *id),
    );
    gone.sort_unstable();
    if !gone.is_empty() {
        out.push(DESPAWN);
        put_varint(&mut out, gone.len() as u64);
        let mut last = 0u32;
        for id in gone.iter() {
            put_varint(&mut out, u64::from(id - last));
            last = *id;
            view.known.remove(id);
        }
    }
    let spawn_limit = (budget as f32 * SPAWN_SHARE) as usize;
    let fresh = &mut scratch.fresh;
    let most = (spawn_limit.saturating_sub(out.len()) / SMALLEST_SPAWN).min(fresh.len());
    if most > 0 && most < fresh.len() {
        fresh.select_nth_unstable_by_key(most - 1, |e| e.0);
    }
    fresh.truncate(most);
    fresh.sort_unstable_by_key(|e| e.0);
    let (body, entries) = (&mut scratch.body, &mut scratch.entries);
    let mut last = 0u32;
    let mut spawned = 0;
    for &((_, cell, id), entity) in fresh.iter() {
        if out.len() + body.len() + LARGEST_ENTRY > spawn_limit {
            break;
        }
        let Some(components) = world.components_of(entity) else {
            continue;
        };
        let mut key = Vec::with_capacity(components.len());
        for &component in components {
            if component == ids.transform
                || component == ids.velocity
                || component == ids.lifetime
                || component == ids.replicated
            {
                continue;
            }
            let info = world.registry().info(component);
            let mut bytes = vec![0u8; info.size];
            for (index, field) in info.fields.iter().enumerate() {
                let size = field.kind.size();
                world.read_field_raw(
                    entity,
                    component,
                    index as u16,
                    &mut bytes[field.offset..field.offset + size],
                );
            }
            if component == ids.mesh {
                let handle = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
                if handle != 0
                    && view.meshes.insert(handle)
                    && let Some(asset) = meshes.get(handle)
                {
                    out.push(MESH);
                    put_varint(&mut out, u64::from(handle));
                    put_mesh(&mut out, asset);
                }
            }
            key.push((component.0, bytes));
        }
        let key = TemplateKey(key);
        let template = match view.templates.get(&key) {
            Some(&t) => t,
            None => {
                let t = view.templates.len() as u32 + 1;
                out.push(TEMPLATE);
                put_varint(&mut out, u64::from(t));
                put_varint(&mut out, key.0.len() as u64);
                for (component, bytes) in &key.0 {
                    let name = &world.registry().info(ComponentId(*component)).name;
                    put_varint(&mut out, name.len() as u64);
                    out.extend_from_slice(name.as_bytes());
                    put_varint(&mut out, bytes.len() as u64);
                    out.extend_from_slice(bytes);
                }
                view.templates.insert(key, t);
                t
            }
        };
        let transform = world
            .get::<super::Transform>(entity)
            .unwrap_or(super::Transform::IDENTITY);
        let velocity = world.get::<super::Velocity>(entity);
        let lifetime = world.get::<super::Lifetime>(entity);
        let start = body.len();
        put_varint(body, zigzag(i64::from(id) - i64::from(last)));
        last = id;
        put_varint(body, u64::from(template));
        let flags = u8::from(velocity.is_some())
            | (u8::from(transform.rotation != Quat::IDENTITY) << 1)
            | (u8::from(transform.scale != 1.0) << 2)
            | (u8::from(velocity.is_some_and(|v| v.angular != Vec3::ZERO)) << 3)
            | (u8::from(lifetime.is_some()) << 4);
        body.push(flags);
        put_position(body, cell, transform.position);
        if let Some(v) = velocity {
            put_velocity(body, v.linear);
            if v.angular != Vec3::ZERO {
                put_velocity(body, v.angular);
            }
        }
        if transform.rotation != Quat::IDENTITY {
            put_rotation(body, transform.rotation);
        }
        if transform.scale != 1.0 {
            put_f32(body, transform.scale);
        }
        if let Some(lifetime) = lifetime {
            let q = (lifetime.remaining * 100.0).round().clamp(0.0, 65535.0) as u16;
            body.extend_from_slice(&q.to_le_bytes());
        }
        entries.push((cell, start..body.len()));
        view.known.insert(id, pass);
        spawned += 1;
    }
    let _ = spawned;
    put_grouped(&mut out, SPAWN, entries, body);
    body.clear();
    entries.clear();
    let held = &mut scratch.held;
    let from = view.correct_from;
    let room = budget.saturating_sub(out.len()) / SMALLEST_CORRECTION;
    let most = room.min(CORRECTIONS_PER_PASS).min(held.len());
    if most > 0 && most < held.len() {
        held.select_nth_unstable_by_key(most - 1, |h| h.0.wrapping_sub(from));
    }
    let wrapped = most == held.len();
    held.truncate(most);
    held.sort_unstable_by_key(|h| h.0.wrapping_sub(from));
    view.correct_from = match held.last() {
        Some(h) if !wrapped => h.0.wrapping_add(1),
        _ => 0,
    };
    held.sort_unstable_by_key(|h| (h.2, h.0));
    let mut last = 0u32;
    for &(id, entity, cell) in held.iter() {
        if out.len() + body.len() + LARGEST_ENTRY > budget {
            break;
        }
        let Some(transform) = world.get::<super::Transform>(entity) else {
            continue;
        };
        let velocity = world
            .get::<super::Velocity>(entity)
            .map_or(Vec3::ZERO, |v| v.linear);
        let start = body.len();
        put_varint(body, zigzag(i64::from(id) - i64::from(last)));
        last = id;
        put_position(body, cell, transform.position);
        put_velocity(body, velocity);
        entries.push((cell, start..body.len()));
    }
    put_grouped(&mut out, CORRECT, entries, body);
    view.scratch = scratch;
    out
}

#[derive(Default)]
pub struct EntityMirror {
    entities: FxHashMap<u32, Entity>,
    templates: FxHashMap<u32, Vec<(ComponentId, Vec<u8>)>>,
    meshes: FxHashMap<u32, u32>,
}

impl EntityMirror {
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<Entity> {
        self.entities.get(&id).copied()
    }
}

#[derive(Debug)]
pub struct PayloadError(pub &'static str);

impl std::fmt::Display for PayloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "an entity payload has a bad {}", self.0)
    }
}

impl Entities {
    pub fn apply_payload(&mut self, payload: &[u8], owner: OwnerId) -> Result<(), PayloadError> {
        let mut mirror = std::mem::take(&mut self.mirror);
        let result = self.apply_into(&mut mirror, payload, owner);
        self.mirror = mirror;
        result
    }

    pub fn mirror(&self) -> &EntityMirror {
        &self.mirror
    }

    fn apply_into(
        &mut self,
        mirror: &mut EntityMirror,
        bytes: &[u8],
        owner: OwnerId,
    ) -> Result<(), PayloadError> {
        let bad = PayloadError;
        let ids = self.ids();
        let mut at = 0usize;
        while at < bytes.len() {
            let tag = bytes[at];
            at += 1;
            match tag {
                MESH => {
                    let handle = get_varint(bytes, &mut at).ok_or(bad("mesh"))? as u32;
                    let asset = get_mesh(bytes, &mut at).ok_or(bad("mesh"))?;
                    let local = self.meshes_mut().intern(asset);
                    mirror.meshes.insert(handle, local);
                }
                TEMPLATE => {
                    let t = get_varint(bytes, &mut at).ok_or(bad("template"))? as u32;
                    let n = get_varint(bytes, &mut at).ok_or(bad("template"))? as usize;
                    let mut parts = Vec::with_capacity(n.min(64));
                    for _ in 0..n {
                        let len = get_varint(bytes, &mut at).ok_or(bad("name"))? as usize;
                        let name = std::str::from_utf8(
                            bytes.get(at..at.saturating_add(len)).ok_or(bad("name"))?,
                        )
                        .map_err(|_| bad("name"))?;
                        at += len;
                        let len = get_varint(bytes, &mut at).ok_or(bad("bytes"))? as usize;
                        let mut data = bytes
                            .get(at..at.saturating_add(len))
                            .ok_or(bad("bytes"))?
                            .to_vec();
                        at += len;
                        let Some(id) = self.component_named(name) else {
                            continue;
                        };
                        if self.world().registry().info(id).size != data.len() {
                            continue;
                        }
                        if id == ids.transform
                            || id == ids.velocity
                            || id == ids.lifetime
                            || id == ids.replicated
                            || parts.iter().any(|(p, _)| *p == id)
                        {
                            continue;
                        }
                        if id == ids.mesh && data.len() >= 4 {
                            let server = u32::from_le_bytes(data[0..4].try_into().unwrap());
                            let local = mirror.meshes.get(&server).copied().unwrap_or(0);
                            data[0..4].copy_from_slice(&local.to_le_bytes());
                        }
                        parts.push((id, data));
                    }
                    mirror.templates.insert(t, parts);
                }
                SPAWN => {
                    let cells = get_varint(bytes, &mut at).ok_or(bad("spawn"))? as usize;
                    let mut last = 0i64;
                    for _ in 0..cells {
                        let cell = get_cell(bytes, &mut at).ok_or(bad("cell"))?;
                        let n = get_varint(bytes, &mut at).ok_or(bad("spawn"))? as usize;
                        for _ in 0..n {
                            let id =
                                last + unzigzag(get_varint(bytes, &mut at).ok_or(bad("spawn id"))?);
                            last = id;
                            let id = u32::try_from(id).map_err(|_| bad("spawn id"))?;
                            self.apply_spawn(mirror, bytes, &mut at, id, cell, owner)?;
                        }
                    }
                }
                DESPAWN => {
                    let n = get_varint(bytes, &mut at).ok_or(bad("despawn"))? as usize;
                    let mut last = 0u32;
                    for _ in 0..n {
                        let id = last + get_varint(bytes, &mut at).ok_or(bad("despawn id"))? as u32;
                        last = id;
                        if let Some(entity) = mirror.entities.remove(&id) {
                            self.world_mut().despawn(entity);
                        }
                    }
                }
                CORRECT => {
                    let cells = get_varint(bytes, &mut at).ok_or(bad("correct"))? as usize;
                    let mut last = 0i64;
                    for _ in 0..cells {
                        let cell = get_cell(bytes, &mut at).ok_or(bad("cell"))?;
                        let n = get_varint(bytes, &mut at).ok_or(bad("correct"))? as usize;
                        for _ in 0..n {
                            let id = last
                                + unzigzag(get_varint(bytes, &mut at).ok_or(bad("correct id"))?);
                            last = id;
                            let position =
                                get_position(bytes, &mut at, cell).ok_or(bad("position"))?;
                            let linear = get_velocity(bytes, &mut at).ok_or(bad("velocity"))?;
                            let Some(&entity) = mirror.entities.get(&(id as u32)) else {
                                continue;
                            };
                            let world = self.world_mut();
                            if !world.contains(entity) {
                                continue;
                            }
                            world.write_field_raw(entity, ids.transform, 0, as_bytes(&position));
                            if world.has_id(entity, ids.velocity) {
                                world.write_field_raw(entity, ids.velocity, 0, as_bytes(&linear));
                            }
                        }
                    }
                }
                FOLIAGE_REMOVED => {
                    let n = get_varint(bytes, &mut at).ok_or(bad("foliage"))? as usize;
                    for _ in 0..n {
                        let foliage = get_varint(bytes, &mut at).ok_or(bad("foliage"))?;
                        let cell = get_varint(bytes, &mut at).ok_or(bad("foliage"))? as u32;
                        let row = get_varint(bytes, &mut at).ok_or(bad("foliage"))? as u32;
                        self.remove_foliage_row(foliage, cell, row);
                    }
                }
                _ => return Err(bad("section")),
            }
        }
        Ok(())
    }

    fn apply_spawn(
        &mut self,
        mirror: &mut EntityMirror,
        bytes: &[u8],
        at: &mut usize,
        id: u32,
        cell: Cell,
        owner: OwnerId,
    ) -> Result<(), PayloadError> {
        let bad = PayloadError;
        let ids = self.ids();
        let t = get_varint(bytes, at).ok_or(bad("spawn"))? as u32;
        let flags = *bytes.get(*at).ok_or(bad("flags"))?;
        *at += 1;
        let position = get_position(bytes, at, cell).ok_or(bad("position"))?;
        let mut velocity = None;
        if flags & 1 != 0 {
            let linear = get_velocity(bytes, at).ok_or(bad("velocity"))?;
            let angular = if flags & 8 != 0 {
                get_velocity(bytes, at).ok_or(bad("spin"))?
            } else {
                Vec3::ZERO
            };
            velocity = Some(super::Velocity { linear, angular });
        }
        let rotation = if flags & 2 != 0 {
            get_rotation(bytes, at).ok_or(bad("rotation"))?
        } else {
            Quat::IDENTITY
        };
        let scale = if flags & 4 != 0 {
            get_f32(bytes, at).ok_or(bad("scale"))?
        } else {
            1.0
        };
        let lifetime = if flags & 16 != 0 {
            let q = u16::from_le_bytes(
                bytes
                    .get(*at..*at + 2)
                    .ok_or(bad("lifetime"))?
                    .try_into()
                    .unwrap(),
            );
            *at += 2;
            Some(super::Lifetime {
                remaining: f32::from(q) / 100.0,
            })
        } else {
            None
        };
        let transform = super::Transform {
            position,
            rotation,
            scale,
        };
        if let Some(old) = mirror.entities.remove(&id) {
            self.world_mut().despawn(old);
        }
        let template = mirror.templates.get(&t).ok_or(bad("template number"))?;
        let replicated = super::Replicated { id };
        let mut row: Vec<(ComponentId, &[u8])> = Vec::with_capacity(template.len() + 4);
        row.push((ids.transform, as_bytes(&transform)));
        row.push((ids.replicated, as_bytes(&replicated)));
        if let Some(v) = &velocity {
            row.push((ids.velocity, as_bytes(v)));
        }
        if let Some(l) = &lifetime {
            row.push((ids.lifetime, as_bytes(l)));
        }
        for (component, data) in template {
            row.push((*component, data));
        }
        let entity = self.world_mut().spawn_dynamic(owner, &row);
        mirror.entities.insert(id, entity);
        Ok(())
    }
}

fn as_bytes<T: Copy>(value: &T) -> &[u8] {
    // SAFETY: plain `repr(C)` data of the entity world, borrowed for as
    // long as the value.
    unsafe {
        std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_transforms_velocities_and_meshes_round_trip() {
        let cell = Cell::new(-3, 7);
        let (min, _) = cell.bounds(CELL_SIZE);
        for p in [
            Vec3::new(min.x + 0.0, -40.0, min.y + 63.9),
            Vec3::new(min.x + 31.25, 0.0, min.y + 0.001),
            Vec3::new(min.x + 63.0, 812.5, min.y + 12.0),
        ] {
            let mut out = Vec::new();
            put_position(&mut out, cell, p);
            let back = get_position(&out, &mut 0, cell).unwrap();
            assert!(
                (back - p).abs().max_element() < 0.001,
                "{p} came back {back}"
            );
        }
        let v = Vec3::new(-15.37, 4.0, 299.99);
        let mut out = Vec::new();
        put_velocity(&mut out, v);
        assert!(
            (get_velocity(&out, &mut 0).unwrap() - v)
                .abs()
                .max_element()
                < 0.006
        );
        let q = Quat::from_euler(asterune_entities::glam::EulerRot::YXZ, 2.0, -0.4, 1.1);
        let mut out = Vec::new();
        put_rotation(&mut out, q);
        assert!(get_rotation(&out, &mut 0).unwrap().dot(q).abs() > 0.9999);
        let mesh = MeshAsset::parts(vec![MeshPart {
            shape: Shape::Wedge,
            size: Vec3::new(1.0, 2.0, 3.0),
            color: [0.1, 0.2, 0.3],
            offset: Vec3::Y,
            rotation: q,
            sways: true,
            geometry: None,
            material: None,
            worn: None,
        }]);
        let mut out = Vec::new();
        put_mesh(&mut out, &mesh);
        let mut at = 0;
        assert_eq!(get_mesh(&out, &mut at), Some(mesh));
        assert_eq!(at, out.len());
        for cell in [Cell::new(0, 0), Cell::new(-70000, 123456)] {
            let mut out = Vec::new();
            put_cell(&mut out, cell);
            assert_eq!(get_cell(&out, &mut 0), Some(cell));
        }
    }
}
