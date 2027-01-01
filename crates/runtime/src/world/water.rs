pub mod waves;

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use asterune_core_types::terrain::algorithms;
use asterune_core_types::terrain::boxes::BoxRow;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::water::{
    LiveWater, RiverPoint, WaterOrder, WaterPoint, WaterSurface,
};
use asterune_game_protocol::WaterLook;
use glam::{Vec3, Vec3Swizzles};
use parking_lot::Mutex;
use rayon::prelude::*;
use rustc_hash::FxHashSet;

use crate::instance::object::{ComponentKind, Water, WaterForm};
use crate::instance::{InstanceArena, InstanceId};
use crate::world::ground::Ground;
use waves::{Sea, Waves};

const UNDER_CURVE: f32 = 0.2;

pub(crate) fn under_curve(water: &Water) -> f32 {
    water.depth * UNDER_CURVE
}

pub(crate) fn river_source(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    crate::instance::object::curve_source(arena, id, arena.object(id)?.water()?.curve)
}

pub(crate) fn river_course(arena: &InstanceArena, id: InstanceId) -> Option<Vec<RiverPoint>> {
    let water = arena.object(id)?.water()?;
    let source = river_source(arena, id)?;
    let curve = arena.object(source)?.curve()?;
    let pose = arena.world_pose(source)?;
    let half = (water.width * 0.5).max(0.25);
    let mut points: Vec<RiverPoint> = curve
        .table()
        .samples((half * 0.5).clamp(0.5, 4.0))
        .into_iter()
        .map(|sample| RiverPoint {
            position: pose.transform_point(sample.position),
            half_width: half * sample.scale.max(0.0),
            depth: water.depth,
        })
        .collect();
    let height = |point: Option<&RiverPoint>| point.map_or(0.0, |point| point.position.y);
    if height(points.last()) > height(points.first()) {
        points.reverse();
    }
    let mut lowest = f32::INFINITY;
    for point in &mut points {
        lowest = lowest.min(point.position.y);
        point.position.y = lowest;
    }
    Some(points)
}

#[derive(Clone, Debug)]
pub struct WaterBody {
    pub id: InstanceId,
    pub form: WaterForm,
    pub look: WaterLook,
    pub sound_volume: f32,
    pub surface: Arc<WaterSurface>,
    pub version: u64,
    pub spilt: bool,
    pub footing: u64,
    pub waves: Option<Waves>,
}

fn next_version() -> u64 {
    static VERSIONS: AtomicU64 = AtomicU64::new(1);
    VERSIONS.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterSample {
    pub object: InstanceId,
    pub height: f32,
    pub depth: f32,
    pub velocity: Vec3,
}

const TICK: f32 = 1.0 / 30.0;
const ANOTHER_PLACE: f32 = 96.0;

#[derive(Default)]
struct Stream {
    water: Option<Box<dyn LiveWater>>,
    done: Arc<Mutex<Option<Box<dyn LiveWater>>>>,
    owed: f32,
    boxes: Vec<(Vec3, Vec3)>,
    others: Option<Vec<Arc<WaterSurface>>>,
    told: Vec<Arc<[u8]>>,
    stood: f32,
    told_at: Option<f64>,
    asked: bool,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stream")
            .field("owed", &self.owed)
            .field("boxes", &self.boxes)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Entry {
    body: WaterBody,
    spill: Option<WaterBody>,
    stream: Option<Stream>,
    order: WaterOrder,
    bounds: (Vec3, Vec3),
    own: u64,
    key: u64,
    ground: Option<Ground>,
    pending: Option<(u64, Arc<Mutex<Option<WaterSurface>>>)>,
}

#[derive(Debug, Default)]
pub struct Waters {
    entries: Vec<Entry>,
    met: u64,
    places: Places,
    sea: Sea,
    pools: Vec<(InstanceId, Waves)>,
}

#[derive(Debug, Default)]
struct Places {
    of: Vec<u64>,
    boxes: BoxRow,
    bodies: Vec<(u32, bool)>,
}

struct Met {
    surface: Arc<WaterSurface>,
    footing: u64,
}

struct Changes<'g> {
    now: Option<&'g Ground>,
    since: Vec<((u64, u64), Arc<[(Vec3, Vec3)]>)>,
}

impl Changes<'_> {
    fn since(&mut self, old: &Ground) -> Arc<[(Vec3, Vec3)]> {
        let Some(now) = self.now else {
            return Arc::default();
        };
        let version = old.version();
        if let Some((_, known)) = self.since.iter().find(|(since, _)| *since == version) {
            return Arc::clone(known);
        }
        let changes = now.field().changes_since(version.0, version.1);
        let boxes: Arc<[_]> = if changes.full {
            now.field().differing_boxes(old.field()).into()
        } else {
            changes.boxes().collect()
        };
        self.since.push((version, Arc::clone(&boxes)));
        boxes
    }
}

fn on_ground<R>(
    ground: Option<&Ground>,
    order: &WaterOrder,
    work: impl FnOnce(&TerrainField) -> R,
) -> R {
    match (ground, order) {
        (None, _) => work(&TerrainField::new()),
        (Some(ground), WaterOrder::Lake { .. }) => work(ground.without_beds()),
        (Some(ground), _) => work(ground.field()),
    }
}

fn solve(ground: Option<&Ground>, order: &WaterOrder) -> WaterSurface {
    algorithms().map_or_else(
        || WaterSurface::none(1.0),
        |algorithms| on_ground(ground, order, |field| (algorithms.settle)(field, order)),
    )
}

struct Ordered {
    order: WaterOrder,
    own: u64,
    key: u64,
}

fn own_key(arena: &InstanceArena, id: InstanceId) -> Option<u64> {
    let water = arena.object(id)?.water().filter(|water| water.enabled)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut note = |values: &[f32]| {
        for value in values {
            value.to_bits().hash(&mut hasher);
        }
    };
    match water.form {
        WaterForm::Pool => return None,
        WaterForm::Lake => {
            note(&[0.0, water.reach]);
            note(&arena.world_pose(id)?.position.to_array());
        }
        WaterForm::Sea => note(&[1.0, arena.world_pose(id)?.position.y]),
        WaterForm::River => {
            let source = river_source(arena, id)?;
            let pose = arena.world_pose(source)?;
            note(&[2.0, water.width, water.depth, water.speed]);
            note(&pose.position.to_array());
            note(&pose.rotation.to_array());
            let curve = arena.object(source)?.curve()?;
            curve.fingerprint().hash(&mut hasher);
        }
    }
    Some(hasher.finish())
}

fn ordered(arena: &InstanceArena, id: InstanceId) -> Option<WaterOrder> {
    let water = arena.object(id)?.water()?;
    match water.form {
        WaterForm::Pool => None,
        WaterForm::Lake => Some(WaterOrder::Lake {
            seed: arena.world_pose(id)?.position,
            reach: water.reach,
        }),
        WaterForm::Sea => Some(WaterOrder::Sea {
            level: arena.world_pose(id)?.position.y,
        }),
        WaterForm::River => {
            let mut points = river_course(arena, id)?;
            for point in &mut points {
                point.position.y -= under_curve(water);
            }
            Some(WaterOrder::River {
                points: points.into(),
                speed: water.speed,
                still: Vec::new(),
            })
        }
    }
}

fn meet(order: &mut WaterOrder, (low, high): (Vec3, Vec3), all: &[Met]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let WaterOrder::River { still, .. } = order {
        still.clear();
        for Met { surface, footing } in all {
            if surface.min.cmple(high).all() && surface.max.cmpge(low).all() {
                footing.hash(&mut hasher);
                still.push(Arc::clone(surface));
            }
        }
    }
    hasher.finish()
}

enum Change {
    Nothing,
    In(Vec<(Vec3, Vec3)>),
    Everything,
}

fn ground_change(
    bounds: (Vec3, Vec3),
    old: Option<&Ground>,
    changes: &mut Changes,
    spread: Option<(Vec3, Vec3)>,
) -> Change {
    let (Some(old), Some(new)) = (old, changes.now) else {
        return if old.is_some() == changes.now.is_some() {
            Change::Nothing
        } else {
            Change::Everything
        };
    };
    if old.version() == new.version() {
        return Change::Nothing;
    }
    let (low, high) = spread.unwrap_or(bounds);
    let meets = |(min, max): &(Vec3, Vec3)| min.cmple(high).all() && max.cmpge(low).all();
    let boxes = changes.since(old);
    let boxes = boxes.iter().copied();
    let boxes: Vec<(Vec3, Vec3)> = boxes
        .filter(|area| spread.is_some() || meets(area))
        .collect();
    if boxes.is_empty() {
        return Change::Nothing;
    }
    let vast = |(min, max): &(Vec3, Vec3)| (*max - *min).xz().min_element() > ANOTHER_PLACE;
    if boxes.iter().any(|area| vast(area) && meets(area)) {
        Change::Everything
    } else {
        Change::In(boxes)
    }
}

impl WaterBody {
    fn show(&mut self, surface: Arc<WaterSurface>) {
        if !Arc::ptr_eq(&self.surface, &surface) {
            self.surface = surface;
            self.version = next_version();
        }
    }
}

impl Entry {
    fn is_river(&self) -> bool {
        matches!(self.order, WaterOrder::River { .. })
    }

    fn spread(&self) -> Option<(Vec3, Vec3)> {
        const PAST: f32 = 32.0;
        self.stream.as_ref()?;
        let (mut min, mut max) = self.bounds;
        for body in std::iter::once(&self.body).chain(&self.spill) {
            if !body.surface.is_empty() {
                min = min.min(body.surface.min - PAST);
                max = max.max(body.surface.max + PAST);
            }
        }
        Some((min.with_y(f32::NEG_INFINITY), max.with_y(f32::INFINITY)))
    }

    fn stream_to_tell(&mut self) -> Option<&mut Stream> {
        self.collect();
        let stream = self.stream.as_mut()?;
        stream.asked = stream.water.is_none();
        (!stream.asked).then_some(stream)
    }

    fn collect(&mut self) {
        const FOOTING: f32 = 0.15;
        let river = self.is_river();
        let Some(stream) = &mut self.stream else {
            return;
        };
        let Some(water) = stream.done.lock().take() else {
            return;
        };
        let running = water.running();
        if river {
            self.body.show(running);
        } else {
            if let Some(still) = water.still() {
                if (still.level - stream.stood).abs() > FOOTING {
                    stream.stood = still.level;
                    self.body.footing = next_version();
                }
                self.body.show(still);
            }
            if running.is_empty() {
                self.spill = None;
            } else {
                let spill = self.spill.get_or_insert_with(|| WaterBody {
                    version: 0,
                    surface: Arc::new(WaterSurface::none(1.0)),
                    spilt: true,
                    ..self.body.clone()
                });
                spill.show(running);
            }
        }
        stream.water = Some(water);
    }

    fn flow(&mut self, dt: f32) {
        let Some(stream) = &mut self.stream else {
            return;
        };
        stream.owed = (stream.owed + dt).min(TICK * 3.0);
        if stream.water.is_some() && std::mem::take(&mut stream.asked) {
            return;
        }
        let news = !stream.boxes.is_empty() || stream.others.is_some() || !stream.told.is_empty();
        if stream.owed < TICK && !news {
            return;
        }
        let Some(mut water) = stream.water.take() else {
            return;
        };
        if !news && water.is_resting() {
            stream.owed = 0.0;
            stream.water = Some(water);
            return;
        }
        let owed = std::mem::take(&mut stream.owed);
        let boxes = std::mem::take(&mut stream.boxes);
        let others = stream.others.take();
        let told = std::mem::take(&mut stream.told);
        let done = Arc::clone(&stream.done);
        let (order, ground) = (self.order.clone(), self.ground.clone());
        rayon::spawn(move || {
            on_ground(ground.as_ref(), &order, |field| {
                if !boxes.is_empty() || others.is_some() {
                    water.disturb(field, &boxes, others.as_deref());
                }
                for told in told {
                    if let Err(error) = water.take(field, &told) {
                        tracing::warn!("water the server told of cannot be read: {error}");
                    }
                }
                water.step(field, owed);
            });
            *done.lock() = Some(water);
        });
    }

    fn enliven(&mut self) {
        let Some(algorithms) = algorithms() else {
            return;
        };
        let stream = Stream {
            stood: self.body.surface.level,
            ..Stream::default()
        };
        let done = Arc::clone(&stream.done);
        self.stream = Some(stream);
        let (order, ground) = (self.order.clone(), self.ground.clone());
        let settled = Arc::clone(&self.body.surface);
        rayon::spawn(move || {
            let made = on_ground(ground.as_ref(), &order, |field| {
                (algorithms.enliven)(field, &order, &settled)
            });
            *done.lock() = Some(made);
        });
    }
}

impl Waters {
    pub(crate) fn sync(&mut self, arena: &InstanceArena, ground: Option<&Ground>, dt: f32) {
        let ids = arena.builtin_ids(ComponentKind::Water);
        if ids.is_empty() && self.entries.is_empty() {
            return;
        }
        let asked: FxHashSet<InstanceId> = ids.iter().copied().collect();
        self.entries.retain(|entry| asked.contains(&entry.body.id));
        let runs = |id: &InstanceId| {
            let water = arena.object(*id).and_then(|object| object.water());
            water.is_some_and(|water| water.form == WaterForm::River)
        };
        let (rivers, still): (Vec<_>, Vec<_>) = ids.iter().copied().partition(runs);
        let mut changes = Changes {
            now: ground,
            since: Vec::new(),
        };
        self.follow_all(arena, &still, &[], false, &mut changes, dt);
        if !rivers.is_empty() {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            let mut still = Vec::new();
            for Entry { body, .. } in &self.entries {
                if body.form != WaterForm::River {
                    let surface = Arc::clone(&body.surface);
                    body.footing.hash(&mut hasher);
                    for value in [surface.min, surface.max] {
                        value.to_array().map(f32::to_bits).hash(&mut hasher);
                    }
                    let footing = body.footing;
                    still.push(Met { surface, footing });
                }
            }
            let met = hasher.finish();
            let moved = std::mem::replace(&mut self.met, met) != met;
            self.follow_all(arena, &rivers, &still, moved, &mut changes, dt);
        }
        self.places.follow(&self.entries);
    }

    fn follow_all(
        &mut self,
        arena: &InstanceArena,
        ids: &[InstanceId],
        still: &[Met],
        still_moved: bool,
        changes: &mut Changes,
        dt: f32,
    ) {
        let ground = changes.now;
        let mut new = Vec::new();
        for &id in ids {
            let at = self
                .entries
                .binary_search_by_key(&id, |entry| entry.body.id);
            let old = at.ok().map(|at| &self.entries[at]);
            let own = own_key(arena, id);
            let same = old.filter(|old| own == Some(old.own));
            let ordered = match (own, same) {
                (None, _) => None,
                (Some(_), Some(_)) if !still_moved => Some(None),
                (Some(own), same) => {
                    let order = same.map(|old| old.order.clone());
                    order.or_else(|| ordered(arena, id)).map(|mut order| {
                        let bounds = same.map_or_else(|| order.bounds(), |old| old.bounds);
                        let mut key = std::collections::hash_map::DefaultHasher::new();
                        (own, meet(&mut order, bounds, still)).hash(&mut key);
                        let key = key.finish();
                        Some(Ordered { order, own, key })
                    })
                }
            };
            let water = arena.object(id).and_then(|object| object.water());
            let (Some(ordered), Some(water)) = (ordered, water) else {
                if let Ok(at) = at {
                    self.entries.remove(at);
                }
                continue;
            };
            match (at, ordered) {
                (Ok(at), ordered) => self.follow(at, water, ordered, changes, dt),
                (Err(_), Some(ordered)) => new.push(Entry {
                    body: WaterBody {
                        id,
                        form: water.form,
                        look: water.look,
                        sound_volume: water.sound_volume,
                        surface: Arc::new(WaterSurface::none(1.0)),
                        version: 0,
                        spilt: false,
                        footing: 0,
                        waves: None,
                    },
                    spill: None,
                    stream: None,
                    bounds: ordered.order.bounds(),
                    order: ordered.order,
                    own: ordered.own,
                    key: ordered.key,
                    ground: ground.cloned(),
                    pending: None,
                }),
                (Err(_), None) => unreachable!("what is new is always asked"),
            }
        }
        if new.is_empty() {
            return;
        }
        new.par_iter_mut().for_each(|entry| {
            entry.body.surface = Arc::new(solve(ground, &entry.order));
        });
        for mut entry in new {
            entry.body.version = next_version();
            entry.body.footing = entry.body.version;
            self.entries.push(entry);
        }
        self.entries.sort_by_key(|entry| entry.body.id);
    }

    fn follow(
        &mut self,
        at: usize,
        water: &Water,
        ordered: Option<Ordered>,
        changes: &mut Changes,
        dt: f32,
    ) {
        let ground = changes.now;
        let flows = |form| matches!(form, WaterForm::Lake | WaterForm::River);
        let live = water.live && dt.is_finite() && flows(water.form);
        let entry = &mut self.entries[at];
        for body in [Some(&mut entry.body), entry.spill.as_mut()]
            .into_iter()
            .flatten()
        {
            body.look = water.look;
            body.form = water.form;
            body.sound_volume = water.sound_volume;
        }
        if let Some((for_key, made)) = &entry.pending {
            let made = made.lock().take();
            if let Some(surface) = made {
                if *for_key == entry.key {
                    entry.body.surface = Arc::new(surface);
                    entry.body.version = next_version();
                    entry.body.footing = entry.body.version;
                }
                entry.pending = None;
            }
        }
        let flowing = entry.stream.is_some();
        let mut change =
            ground_change(entry.bounds, entry.ground.as_ref(), changes, entry.spread());
        let same_own = ordered.as_ref().is_none_or(|new| new.own == entry.own);
        let reordered = ordered.as_ref().is_some_and(|new| new.key != entry.key);
        if live && same_own && entry.pending.is_none() {
            if !flowing && matches!(change, Change::In(_)) {
                entry.enliven();
            }
            if entry.stream.is_some() && !matches!(change, Change::Everything) {
                entry.collect();
                entry.ground = ground.cloned();
                if let Some(new) = ordered {
                    (entry.order, entry.key) = (new.order, new.key);
                }
                let met = reordered.then(|| match &entry.order {
                    WaterOrder::River { still, .. } => still.clone(),
                    _ => Vec::new(),
                });
                let stream = entry.stream.as_mut().expect("it is live");
                stream.others = met.or(stream.others.take());
                if let Change::In(boxes) = change {
                    stream.boxes.extend(boxes);
                }
                self.flow(at, dt);
                return;
            }
        }
        if entry.stream.take().is_some() {
            entry.spill = None;
            change = Change::Everything;
        }
        if !reordered && matches!(change, Change::Nothing) {
            entry.ground = ground.cloned();
            return;
        }
        if entry.pending.is_some() {
            self.met = 0;
            return;
        }
        if let Some(new) = ordered {
            entry.bounds = new.order.bounds();
            (entry.order, entry.own, entry.key) = (new.order, new.own, new.key);
        }
        if let WaterOrder::Lake {
            seed: Vec3 { y: level, .. },
            ..
        }
        | WaterOrder::Sea { level } = &entry.order
            && entry.body.surface.level != *level
        {
            let surface = Arc::make_mut(&mut entry.body.surface);
            surface.level = *level;
            surface.max.y = *level;
            entry.body.version = next_version();
        }
        entry.ground = ground.cloned();
        let made = Arc::new(Mutex::new(None));
        entry.pending = Some((entry.key, Arc::clone(&made)));
        let (order, ground) = (entry.order.clone(), entry.ground.clone());
        rayon::spawn(move || {
            let surface = solve(ground.as_ref(), &order);
            *made.lock() = Some(surface);
        });
    }

    fn flow(&mut self, at: usize, dt: f32) {
        let entry = &self.entries[at];
        let disturbed = entry
            .stream
            .as_ref()
            .is_some_and(|stream| !stream.boxes.is_empty() && stream.others.is_none());
        if disturbed && !entry.is_river() {
            let id = entry.body.id;
            let others = self.entries.iter().filter(|entry| entry.body.id != id);
            let others = others
                .map(|entry| Arc::clone(&entry.body.surface))
                .collect();
            if let Some(stream) = &mut self.entries[at].stream {
                stream.others = Some(others);
            }
        }
        self.entries[at].flow(dt);
    }

    pub fn news(&mut self, now: f64, every: f64, most: usize) -> Vec<(InstanceId, Vec<u8>)> {
        let live = self.entries.iter_mut().filter_map(|entry| {
            let told_at = entry.stream.as_ref()?.told_at;
            if told_at.is_some_and(|at| (now - at).abs() < every) {
                return None;
            }
            let id = entry.body.id;
            let stream = entry.stream_to_tell()?;
            stream.told_at = Some(now);
            Some((id, stream.water.as_mut()?.news(most)?))
        });
        live.collect()
    }

    pub fn told_whole(&mut self, most: usize) -> Option<Vec<(InstanceId, Vec<u8>)>> {
        let mut away = false;
        for entry in &mut self.entries {
            away |= entry.stream.is_some() && entry.stream_to_tell().is_none();
        }
        let mut parts = Vec::new();
        for entry in &mut self.entries {
            let Some(stream) = &mut entry.stream else {
                continue;
            };
            stream.asked = away;
            if let Some(water) = stream.water.as_ref().filter(|_| !away) {
                let id = entry.body.id;
                parts.extend(water.all(most).into_iter().map(|part| (id, part)));
            }
        }
        (!away).then_some(parts)
    }

    pub fn take_news(&mut self, id: InstanceId, bytes: Arc<[u8]>) -> bool {
        let Ok(at) = self
            .entries
            .binary_search_by_key(&id, |entry| entry.body.id)
        else {
            return false;
        };
        let entry = &mut self.entries[at];
        if entry.stream.is_none() {
            if entry.pending.is_some() {
                return false;
            }
            entry.enliven();
        }
        if let Some(stream) = &mut entry.stream {
            stream.told.push(bytes);
        }
        true
    }

    #[cfg(test)]
    fn wait(&mut self) {
        for entry in &mut self.entries {
            while entry.stream.as_ref().is_some_and(|at| at.water.is_none()) {
                entry.collect();
                asterune_platform::thread::yield_now();
            }
        }
    }

    pub fn is_settling(&self) -> bool {
        self.entries.iter().any(|entry| entry.pending.is_some())
    }

    pub fn bodies(&self) -> impl Iterator<Item = &WaterBody> + Clone {
        self.entries
            .iter()
            .flat_map(|entry| std::iter::once(&entry.body).chain(&entry.spill))
    }

    pub fn body(&self, id: InstanceId) -> Option<&WaterBody> {
        let at = self
            .entries
            .binary_search_by_key(&id, |entry| entry.body.id);
        Some(&self.entries[at.ok()?].body)
    }

    pub(crate) fn run(&mut self, arena: &InstanceArena, now: f64, dt: f32, wind: Vec3) {
        let all: Vec<(InstanceId, WaterForm, WaterLook)> = arena
            .builtin_ids(ComponentKind::Water)
            .iter()
            .filter_map(|&id| {
                let water = arena.object(id)?.water()?;
                water.enabled.then_some((id, water.form, water.look))
            })
            .collect();
        let sea = &mut self.sea;
        sea.advance(now, dt, all.iter().map(|(_, _, look)| *look), wind);
        self.pools.clear();
        self.pools.extend(
            all.iter()
                .filter(|(_, form, _)| *form == WaterForm::Pool)
                .filter_map(|(id, _, look)| Some((*id, sea.on(look)?))),
        );
        for entry in &mut self.entries {
            entry.body.waves = sea.on(&entry.body.look);
            if let Some(spill) = &mut entry.spill {
                spill.waves.clone_from(&entry.body.waves);
            }
        }
    }

    pub fn sea(&self) -> &Sea {
        &self.sea
    }

    pub fn pools(&self) -> impl Iterator<Item = &(InstanceId, Waves)> {
        self.pools.iter()
    }

    pub(crate) fn pool(&self, id: InstanceId) -> Option<&Waves> {
        let (_, waves) = self.pools.iter().find(|(pool, _)| *pool == id)?;
        Some(waves)
    }

    pub fn raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
        admits: impl Fn(InstanceId) -> bool,
    ) -> Option<(InstanceId, f32)> {
        let mut first: Option<(InstanceId, f32)> = None;
        let end = origin + direction * reach;
        self.places
            .each(&self.entries, origin.min(end), origin.max(end), |body| {
                if admits(body.id)
                    && let Some(at) = body.surface.raycast(origin, direction, reach)
                    && first.is_none_or(|(_, nearest)| at < nearest)
                {
                    first = Some((body.id, at));
                }
            });
        first
    }

    pub fn at(&self, point: Vec3, over: f32) -> Option<WaterSample> {
        const UNDER_BED: f32 = 0.5;
        let mut highest: Option<WaterSample> = None;
        self.places.each(&self.entries, point, point, |body| {
            let Some(water) = body.surface.at(point.x, point.z) else {
                return;
            };
            let WaterPoint {
                surface,
                bed,
                velocity,
                ..
            } = water;
            let lift = match &body.waves {
                Some(waves) if point.y > surface + over + waves.reach() => return,
                Some(waves) => waves.lift(point.xz(), surface - bed),
                None => 0.0,
            };
            let surface = surface + lift;
            if point.y <= surface + over
                && point.y >= bed - UNDER_BED
                && highest.is_none_or(|highest| surface >= highest.height)
            {
                highest = Some(WaterSample {
                    object: body.id,
                    height: surface,
                    depth: surface - bed,
                    velocity,
                });
            }
        });
        highest
    }
}

impl Places {
    fn follow(&mut self, entries: &[Entry]) {
        let bodies = || {
            let each = entries.iter().zip(0..);
            each.flat_map(|(entry, at)| {
                let own = std::iter::once((&entry.body, (at, false)));
                own.chain(entry.spill.iter().map(move |spill| (spill, (at, true))))
            })
        };
        if self.of.len() == bodies().count()
            && bodies()
                .zip(&self.of)
                .all(|((body, _), of)| body.version == *of)
        {
            return;
        }
        self.of = bodies().map(|(body, _)| body.version).collect();
        self.bodies = bodies().map(|(_, place)| place).collect();
        self.boxes = BoxRow::new(bodies().map(|(body, _)| {
            (
                body.surface.min.with_y(f32::NEG_INFINITY),
                body.surface.max.with_y(f32::INFINITY),
            )
        }));
    }

    fn each<'e>(
        &self,
        entries: &'e [Entry],
        min: Vec3,
        max: Vec3,
        mut f: impl FnMut(&'e WaterBody),
    ) {
        self.boxes.meeting(min, max, |at| {
            let (at, spilt) = self.bodies[at];
            let entry = &entries[at as usize];
            let body = if spilt {
                entry.spill.as_ref()
            } else {
                Some(&entry.body)
            };
            if let Some(body) = body {
                f(body);
            }
        });
    }
}

#[cfg(test)]
mod tests;
