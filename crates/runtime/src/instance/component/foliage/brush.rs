use glam::{Quat, Vec3};

use super::{FoliageCell, FoliageComponent, Placement};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FoliageBrushOp {
    Paint { kind: u8 },
    Erase { kind: Option<u8> },
    Thin { kind: Option<u8> },
    Replace { from: Option<u8>, to: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageBrush {
    pub centre: Vec3,
    pub radius: f32,
    pub strength: f32,
    pub seed: u64,
}

pub trait FoliageGround {
    fn ground(&mut self, x: f32, z: f32) -> Option<(f32, Vec3)>;
}

impl<F: FnMut(f32, f32) -> Option<(f32, Vec3)>> FoliageGround for F {
    fn ground(&mut self, x: f32, z: f32) -> Option<(f32, Vec3)> {
        self(x, z)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StampResult {
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
}

impl StampResult {
    pub fn any(&self) -> bool {
        self.added + self.removed + self.changed > 0
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15 | 1)
    }

    fn next(&mut self) -> f32 {
        let mut s = self.0;
        s ^= s >> 12;
        s ^= s << 25;
        s ^= s >> 27;
        self.0 = s;
        ((s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / (1u64 << 24) as f32
    }
}

fn coin(p: &Placement, seed: u64) -> f32 {
    let bits = (u64::from(p.position.x.to_bits()) << 32 | u64::from(p.position.z.to_bits()))
        ^ u64::from(p.position.y.to_bits()).rotate_left(17)
        ^ seed.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    Rng::new(bits).next()
}

pub fn spacing(density: f32) -> f32 {
    if density <= 0.0 {
        return f32::INFINITY;
    }
    (100.0 / density).sqrt() * 0.7
}

fn cells_under(brush: &FoliageBrush) -> Vec<FoliageCell> {
    let low = FoliageCell::of(brush.centre - Vec3::new(brush.radius, 0.0, brush.radius));
    let high = FoliageCell::of(brush.centre + Vec3::new(brush.radius, 0.0, brush.radius));
    let mut out = Vec::new();
    for x in low.x..=high.x {
        for z in low.z..=high.z {
            out.push(FoliageCell { x, z });
        }
    }
    out
}

fn inside(brush: &FoliageBrush, p: Vec3) -> bool {
    let (dx, dz) = (p.x - brush.centre.x, p.z - brush.centre.z);
    dx * dx + dz * dz <= brush.radius * brush.radius
}

pub fn stamp(
    foliage: &mut FoliageComponent,
    op: FoliageBrushOp,
    brush: &FoliageBrush,
    ground: &mut impl FoliageGround,
) -> StampResult {
    let brush = FoliageBrush {
        radius: brush.radius.clamp(0.1, 4096.0),
        strength: if brush.strength.is_finite() {
            brush.strength.clamp(0.0, 1.0)
        } else {
            0.0
        },
        ..*brush
    };
    if brush.strength <= 0.0 || !brush.centre.is_finite() {
        return StampResult::default();
    }
    match op {
        FoliageBrushOp::Paint { kind } => paint(foliage, kind, &brush, ground),
        FoliageBrushOp::Erase { kind } => {
            let under = cells_under(&brush);
            let removed = foliage.retain(
                |cell| under.contains(&cell),
                |p| {
                    inside(&brush, p.position)
                        && kind.is_none_or(|k| p.kind == k)
                        && (brush.strength >= 1.0 || coin(p, brush.seed) < brush.strength)
                },
            );
            StampResult {
                removed,
                ..Default::default()
            }
        }
        FoliageBrushOp::Thin { kind } => thin(foliage, kind, &brush),
        FoliageBrushOp::Replace { from, to } => {
            if usize::from(to) >= foliage.types.len() {
                return StampResult::default();
            }
            let mut changed = 0;
            for cell in cells_under(&brush) {
                let Some(mut rows) = foliage.cells.get(&cell).and_then(|b| b.rows(cell).ok())
                else {
                    continue;
                };
                let mut touched = false;
                for p in &mut rows {
                    if p.kind != to
                        && inside(&brush, p.position)
                        && from.is_none_or(|f| p.kind == f)
                        && (brush.strength >= 1.0 || coin(p, brush.seed) < brush.strength)
                    {
                        let size = foliage.types[usize::from(p.kind)].scale_of(p.scale);
                        p.kind = to;
                        p.scale = foliage.types[usize::from(to)].scale_byte(size);
                        changed += 1;
                        touched = true;
                    }
                }
                if touched {
                    foliage.set_cell(cell, &rows);
                }
            }
            StampResult {
                changed,
                ..Default::default()
            }
        }
    }
}

fn paint(
    foliage: &mut FoliageComponent,
    kind: u8,
    brush: &FoliageBrush,
    ground: &mut impl FoliageGround,
) -> StampResult {
    let Some(kind_type) = foliage.types.get(usize::from(kind)).cloned() else {
        return StampResult::default();
    };
    let gap = spacing(kind_type.density);
    if !gap.is_finite() {
        return StampResult::default();
    }
    let area = std::f32::consts::PI * brush.radius * brush.radius;
    let target = (kind_type.density / 100.0 * area * brush.strength).round() as usize;
    let reach = brush.radius + gap;
    let mut near: rustc_hash::FxHashMap<(i32, i32), Vec<Vec3>> = Default::default();
    let bucket = |p: Vec3| ((p.x / gap).floor() as i32, (p.z / gap).floor() as i32);
    let mut existing_of_kind = 0usize;
    let reach_brush = FoliageBrush {
        radius: reach,
        ..*brush
    };
    let mut cell_rows: std::collections::BTreeMap<FoliageCell, Vec<Placement>> = Default::default();
    for cell in cells_under(&reach_brush) {
        let Some(rows) = foliage.cells.get(&cell).and_then(|b| b.rows(cell).ok()) else {
            continue;
        };
        for p in &rows {
            if inside(&reach_brush, p.position) {
                near.entry(bucket(p.position)).or_default().push(p.position);
                if p.kind == kind && inside(brush, p.position) {
                    existing_of_kind += 1;
                }
            }
        }
        cell_rows.insert(cell, rows);
    }
    if existing_of_kind >= target {
        return StampResult::default();
    }
    let want = target - existing_of_kind;
    let mut rng = Rng::new(brush.seed);
    let mut added: Vec<Placement> = Vec::with_capacity(want);
    for _ in 0..want * 6 {
        if added.len() >= want {
            break;
        }
        let angle = rng.next() * std::f32::consts::TAU;
        let distance = rng.next().sqrt() * brush.radius;
        let (yaw, size) = (rng.next() * std::f32::consts::TAU, rng.next());
        let x = brush.centre.x + angle.cos() * distance;
        let z = brush.centre.z + angle.sin() * distance;
        let probe = Vec3::new(x, 0.0, z);
        let (bx, bz) = bucket(probe);
        let crowded = (-1..=1).any(|dx| {
            (-1..=1).any(|dz| {
                near.get(&(bx + dx, bz + dz)).is_some_and(|ps| {
                    ps.iter().any(|q| {
                        let (ex, ez) = (q.x - x, q.z - z);
                        ex * ex + ez * ez < gap * gap
                    })
                })
            })
        });
        if crowded {
            continue;
        }
        let Some((y, normal)) = ground.ground(x, z) else {
            continue;
        };
        if !y.is_finite() {
            continue;
        }
        let position = Vec3::new(x, y, z);
        let upright = Quat::from_rotation_y(yaw);
        let tilt = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
        let rotation = Quat::IDENTITY.slerp(tilt, kind_type.align) * upright;
        near.entry(bucket(position)).or_default().push(position);
        added.push(Placement {
            kind,
            position,
            rotation,
            scale: (size * 255.0).round() as u8,
        });
    }
    let count = added.len();
    if count == 0 {
        return StampResult::default();
    }
    for p in added {
        cell_rows
            .entry(FoliageCell::of(p.position))
            .or_default()
            .push(p);
    }
    let touched: Vec<FoliageCell> = cell_rows
        .iter()
        .filter(|(cell, rows)| foliage.cells.get(cell).map_or(0, |b| b.len()) != rows.len())
        .map(|(cell, _)| *cell)
        .collect();
    for cell in touched {
        foliage.set_cell(cell, &cell_rows[&cell]);
    }
    StampResult {
        added: count,
        ..Default::default()
    }
}

fn thin(foliage: &mut FoliageComponent, kind: Option<u8>, brush: &FoliageBrush) -> StampResult {
    let share = brush.strength * 0.2;
    let mut removed = 0;
    for cell in cells_under(brush) {
        let Some(rows) = foliage.cells.get(&cell).and_then(|b| b.rows(cell).ok()) else {
            continue;
        };
        let candidates: Vec<usize> = (0..rows.len())
            .filter(|&i| inside(brush, rows[i].position) && kind.is_none_or(|k| rows[i].kind == k))
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let quota = share * candidates.len() as f32;
        let mut take = quota.floor() as usize;
        if Rng::new(brush.seed ^ u64::from(cell.x as u32) << 32 ^ u64::from(cell.z as u32)).next()
            < quota.fract()
        {
            take += 1;
        }
        if take == 0 {
            continue;
        }
        let crowding = |i: usize| -> f32 {
            let p = rows[i].position;
            candidates
                .iter()
                .filter(|&&j| j != i)
                .map(|&j| {
                    let q = rows[j].position;
                    (q.x - p.x) * (q.x - p.x) + (q.z - p.z) * (q.z - p.z)
                })
                .fold(f32::INFINITY, f32::min)
        };
        let mut ranked: Vec<(f32, f32, usize)> = candidates
            .iter()
            .map(|&i| (crowding(i), coin(&rows[i], brush.seed), i))
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut gone = vec![false; rows.len()];
        for &(_, _, i) in ranked.iter().take(take) {
            gone[i] = true;
        }
        let kept: Vec<Placement> = rows
            .iter()
            .enumerate()
            .filter(|(i, _)| !gone[*i])
            .map(|(_, p)| *p)
            .collect();
        removed += rows.len() - kept.len();
        foliage.set_cell(cell, &kept);
    }
    StampResult {
        removed,
        ..Default::default()
    }
}

pub fn cells_near(centre: Vec3, radius: f32) -> Vec<FoliageCell> {
    cells_under(&FoliageBrush {
        centre,
        radius,
        strength: 1.0,
        seed: 0,
    })
}

pub fn count_in(foliage: &FoliageComponent, centre: Vec3, radius: f32, kind: Option<u8>) -> usize {
    let brush = FoliageBrush {
        centre,
        radius,
        strength: 1.0,
        seed: 0,
    };
    let mut n = 0;
    for cell in cells_under(&brush) {
        if let Some(blob) = foliage.cells.get(&cell) {
            let _ = blob.decode(cell, |p| {
                if inside(&brush, p.position) && kind.is_none_or(|k| p.kind == k) {
                    n += 1;
                }
            });
        }
    }
    n
}

pub struct ArenaGround {
    field: Option<crate::instance::terrain::TerrainField>,
    boxes: Vec<(Vec3, Quat, Vec3)>,
    pub centre_y: f32,
    pub reach: f32,
    pub floor: Option<f32>,
}

impl ArenaGround {
    pub fn new(arena: &crate::instance::InstanceArena) -> ArenaGround {
        use crate::instance::{ClassId, InstanceComponent};
        let under_world = |id| {
            let mut cursor = Some(id);
            while let Some(at) = cursor {
                let Some(node) = arena.get(at) else {
                    return false;
                };
                if node.destroyed {
                    return false;
                }
                if node.class == ClassId::World {
                    return true;
                }
                cursor = node.parent;
            }
            false
        };
        let mut field = None;
        let mut boxes = Vec::new();
        for node in arena.iter() {
            if let InstanceComponent::Terrain(terrain) = &node.component
                && field.is_none()
                && under_world(node.id)
            {
                field = Some(terrain.field.clone());
            }
        }
        for &id in arena
            .builtin_ids(crate::instance::object::ComponentKind::Collider)
            .iter()
        {
            if under_world(id)
                && arena
                    .object(id)
                    .and_then(|object| object.collider.as_ref())
                    .is_some_and(|collider| collider.is_solid())
                && let Some((frame, half)) = arena.collider_box(id)
            {
                boxes.push((frame.position, frame.rotation, half));
            }
        }
        ArenaGround {
            field,
            boxes,
            centre_y: 0.0,
            reach: 256.0,
            floor: None,
        }
    }

    fn terrain(&self, x: f32, z: f32) -> Option<(f32, Vec3)> {
        let algorithms = asterune_core_types::terrain::algorithms()?;
        let field = self.field.as_ref()?;
        let (top, bottom) = (self.centre_y + self.reach, self.centre_y - self.reach);
        let height = |x: f32, z: f32| (algorithms.surface_height)(field, x, z, top, bottom);
        let y = height(x, z)?;
        let e = 0.5;
        let dx = height(x + e, z)
            .zip(height(x - e, z))
            .map_or(0.0, |(a, b)| (a - b) / (2.0 * e));
        let dz = height(x, z + e)
            .zip(height(x, z - e))
            .map_or(0.0, |(a, b)| (a - b) / (2.0 * e));
        Some((y, Vec3::new(-dx, 1.0, -dz).normalize()))
    }

    fn parts(&self, x: f32, z: f32) -> Option<(f32, Vec3)> {
        let top = self.centre_y + self.reach;
        let bottom = self.centre_y - self.reach;
        let origin = Vec3::new(x, top, z);
        let mut best: Option<(f32, Vec3)> = None;
        for &(centre, turn, half) in &self.boxes {
            let r = half.length();
            if (centre.x - x).abs() > r
                || (centre.z - z).abs() > r
                || centre.y - r > top
                || centre.y + r < bottom
            {
                continue;
            }
            let inverse = turn.inverse();
            let o = inverse * (origin - centre);
            let d = inverse * Vec3::NEG_Y;
            let (mut near, mut far, mut axis) = (f32::NEG_INFINITY, f32::INFINITY, 0usize);
            let mut missed = false;
            for i in 0..3 {
                if d[i].abs() < 1e-8 {
                    if o[i].abs() > half[i] {
                        missed = true;
                        break;
                    }
                    continue;
                }
                let (mut t0, mut t1) = ((-half[i] - o[i]) / d[i], (half[i] - o[i]) / d[i]);
                if t0 > t1 {
                    std::mem::swap(&mut t0, &mut t1);
                }
                if t0 > near {
                    near = t0;
                    axis = i;
                }
                far = far.min(t1);
            }
            if missed || near > far || near < 0.0 {
                continue;
            }
            let y = top - near;
            if y < bottom || best.is_some_and(|(b, _)| b >= y) {
                continue;
            }
            let mut normal = Vec3::ZERO;
            normal[axis] = -d[axis].signum();
            best = Some((y, (turn * normal).normalize()));
        }
        best
    }
}

impl FoliageGround for ArenaGround {
    fn ground(&mut self, x: f32, z: f32) -> Option<(f32, Vec3)> {
        match (self.terrain(x, z), self.parts(x, z)) {
            (Some(t), Some(p)) => Some(if p.0 > t.0 { p } else { t }),
            (None, None) => self
                .floor
                .filter(|y| (y - self.centre_y).abs() <= self.reach)
                .map(|y| (y, Vec3::Y)),
            (t, p) => t.or(p),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::FoliageType;

    fn flat(_: f32, _: f32) -> Option<(f32, Vec3)> {
        Some((2.0, Vec3::Y))
    }

    fn foliage() -> FoliageComponent {
        let bush = FoliageType {
            density: 20.0,
            name: "Bush".into(),
            ..Default::default()
        };
        FoliageComponent {
            types: vec![FoliageType::tree("Oak", 9.0), bush],
            ..Default::default()
        }
    }

    fn brush(x: f32, z: f32, radius: f32, strength: f32, seed: u64) -> FoliageBrush {
        FoliageBrush {
            centre: Vec3::new(x, 0.0, z),
            radius,
            strength,
            seed,
        }
    }

    #[test]
    fn paint_fills_to_density_and_stops() {
        let mut f = foliage();
        let b = brush(10.0, 10.0, 20.0, 1.0, 1);
        let first = stamp(&mut f, FoliageBrushOp::Paint { kind: 1 }, &b, &mut flat);
        let area = std::f32::consts::PI * 400.0;
        let target = (20.0 / 100.0 * area) as usize;
        assert!(first.added > target * 8 / 10, "{} of {target}", first.added);
        assert!(f.count() <= target + 1);
        let again = stamp(
            &mut f,
            FoliageBrushOp::Paint { kind: 1 },
            &brush(10.0, 10.0, 20.0, 1.0, 2),
            &mut flat,
        );
        assert!(again.added <= target / 10 + 1, "{}", again.added);
        let rows: Vec<Placement> = f
            .cells
            .iter()
            .flat_map(|(c, b)| b.rows(*c).unwrap())
            .collect();
        assert!(rows.iter().all(|p| (p.position.y - 2.0).abs() < 0.01));
        let gap = spacing(20.0) * 0.99;
        for (i, a) in rows.iter().enumerate() {
            for b in &rows[i + 1..] {
                let d = Vec3::new(
                    a.position.x - b.position.x,
                    0.0,
                    a.position.z - b.position.z,
                )
                .length();
                assert!(d >= gap - 0.01, "{d} < {gap}");
            }
        }
    }

    #[test]
    fn deterministic_paint_updates_only_covered_cells() {
        let mut a = foliage();
        let mut far = foliage();
        far.add([Placement {
            kind: 0,
            position: Vec3::new(1000.0, 0.0, 1000.0),
            rotation: Quat::IDENTITY,
            scale: 0,
        }]);
        a.add([Placement {
            kind: 0,
            position: Vec3::new(1000.0, 0.0, 1000.0),
            rotation: Quat::IDENTITY,
            scale: 0,
        }]);
        let untouched = a.cells.values().next().unwrap().0.clone();
        let b = brush(5.0, 5.0, 12.0, 0.7, 9);
        stamp(&mut a, FoliageBrushOp::Paint { kind: 1 }, &b, &mut flat);
        stamp(&mut far, FoliageBrushOp::Paint { kind: 1 }, &b, &mut flat);
        assert_eq!(a.cells, far.cells);
        let far_cell = FoliageCell::of(Vec3::new(1000.0, 0.0, 1000.0));
        assert!(std::sync::Arc::ptr_eq(&untouched, &a.cells[&far_cell].0));
    }

    #[test]
    fn paint_requires_ground() {
        let mut f = foliage();
        let mut nowhere = |_: f32, _: f32| None;
        let r = stamp(
            &mut f,
            FoliageBrushOp::Paint { kind: 1 },
            &brush(0.0, 0.0, 10.0, 1.0, 3),
            &mut nowhere,
        );
        assert_eq!(r.added, 0);
        assert_eq!(f.count(), 0);
    }

    #[test]
    fn ground_detection_includes_terrain_and_parts() {
        use crate::instance::{ClassId, InstanceArena, InstanceComponent};
        let mut arena = InstanceArena::new();
        let root = arena.allocate(ClassId::DataModel, "Game", InstanceComponent::None);
        let world = arena.allocate(ClassId::World, "Workspace", InstanceComponent::None);
        arena.set_parent(world, Some(root)).unwrap();
        let mut part = crate::instance::object::Recipe::Block.object();
        part.body = None;
        part.frame = crate::instance::object::Pose::at(Vec3::new(10.0, 3.0, 0.0));
        part.geometry.as_mut().unwrap().size = Vec3::new(4.0, 2.0, 4.0);
        let id = arena.allocate(ClassId::Object, "Rock", InstanceComponent::Object(part));
        arena.set_parent(id, Some(world)).unwrap();
        let mut ground = ArenaGround::new(&arena);
        let (y, normal) = ground.ground(10.5, 0.5).expect("the part's top");
        assert!(
            (y - 4.0).abs() < 1e-4 && normal.abs_diff_eq(Vec3::Y, 1e-4),
            "{y} {normal}"
        );
        assert_eq!(
            ground.ground(0.0, 0.0),
            None,
            "no terrain, no part: nothing to stand on"
        );
    }

    #[test]
    fn erase_thin_and_replace() {
        let mut f = foliage();
        stamp(
            &mut f,
            FoliageBrushOp::Paint { kind: 1 },
            &brush(0.0, 0.0, 30.0, 1.0, 4),
            &mut flat,
        );
        let before = f.count();
        assert!(before > 100);
        let thinned = stamp(
            &mut f,
            FoliageBrushOp::Thin { kind: None },
            &brush(0.0, 0.0, 30.0, 1.0, 5),
            &mut flat,
        );
        assert!(
            thinned.removed > before / 10 && thinned.removed <= before / 5 + 4,
            "{}",
            thinned.removed
        );
        let left = f.count();
        let replaced = stamp(
            &mut f,
            FoliageBrushOp::Replace {
                from: Some(1),
                to: 0,
            },
            &brush(0.0, 0.0, 10.0, 1.0, 6),
            &mut flat,
        );
        assert_eq!(replaced.changed, count_in(&f, Vec3::ZERO, 10.0, Some(0)));
        assert_eq!(f.count(), left);
        let erased = stamp(
            &mut f,
            FoliageBrushOp::Erase { kind: Some(1) },
            &brush(0.0, 0.0, 30.0, 1.0, 7),
            &mut flat,
        );
        assert_eq!(count_in(&f, Vec3::ZERO, 30.0, Some(1)), 0);
        assert_eq!(f.count(), left - erased.removed);
        assert_eq!(count_in(&f, Vec3::ZERO, 10.0, Some(0)), replaced.changed);
    }
}
