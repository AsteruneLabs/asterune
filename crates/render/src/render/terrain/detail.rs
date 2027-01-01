use std::rc::Rc;

use asterune_core_types::terrain::TerrainField;
use asterune_terrain::surface::{ChunkId, LEVELS, surface_spans};
use glam::{IVec3, Vec2, Vec3};
use rustc_hash::FxHashMap;

const ROOT: u8 = LEVELS - 1;

pub(crate) const REACH: f32 = 48.0;
const MORPH: (f32, f32) = (0.8, 0.98);
pub(crate) const SLACK: f32 = 1.0;
const ROUGH: u8 = 4;
const EARLY: f32 = 1.25;

pub(crate) fn reach(level: u8) -> f32 {
    REACH * (1u32 << level) as f32
}

pub(crate) fn morph_range(level: u8) -> (f32, f32) {
    if level >= ROOT {
        return (f32::MAX, f32::MAX);
    }
    (reach(level) * MORPH.0, reach(level) * MORPH.1)
}

pub(crate) fn away(id: ChunkId, eye: Vec3) -> f32 {
    away_squared(id, eye).sqrt()
}

fn away_squared(id: ChunkId, eye: Vec3) -> f32 {
    let (min, max) = id.bounds();
    eye.distance_squared(eye.clamp(min, max))
}

fn square(length: f32) -> f32 {
    length * length
}

#[derive(Clone, Default)]
struct Column {
    first: Option<(f32, f32)>,
    more: Option<Rc<[(f32, f32)]>>,
}

impl Column {
    fn new(spans: &[(f32, f32)]) -> Self {
        Self {
            first: spans.first().copied(),
            more: spans.get(1..).filter(|more| !more.is_empty()).map(Rc::from),
        }
    }

    fn spans(&self) -> impl Iterator<Item = (f32, f32)> {
        let more = self.more.iter().flat_map(|more| more.iter());
        self.first.into_iter().chain(more.copied())
    }

    fn may_hold(&self, id: ChunkId) -> bool {
        let (min, max) = id.bounds();
        let low = min.y - ChunkId::cell(id.level);
        let holds = |span: (f32, f32)| span.0 <= max.y && span.1 >= low;
        self.first.is_some_and(holds)
            || self
                .more
                .as_ref()
                .is_some_and(|more| more.iter().any(|span| holds(*span)))
    }
}

#[derive(Default)]
pub(crate) struct Spans {
    columns: FxHashMap<(u8, i32, i32), Column>,
}

impl Spans {
    fn of(&mut self, field: &TerrainField, level: u8, x: i32, z: i32) -> &Column {
        self.columns.entry((level, x, z)).or_insert_with(|| {
            let size = ChunkId::size(level);
            let min = Vec2::new(x as f32, z as f32) * size;
            Column::new(&surface_spans(field, min, min + size))
        })
    }

    fn under(&mut self, field: &TerrainField, id: ChunkId) -> [Column; 4] {
        std::array::from_fn(|at| {
            let (x, z) = (at as i32 & 1, at as i32 >> 1);
            self.of(field, id.level - 1, id.at.x * 2 + x, id.at.z * 2 + z)
                .clone()
        })
    }

    fn rows(&mut self, field: &TerrainField, level: u8, x: i32, z: i32) -> Vec<i32> {
        let size = ChunkId::size(level);
        let lean = ChunkId::cell(level);
        self.of(field, level, x, z)
            .spans()
            .flat_map(move |(low, high)| {
                (low / size).floor() as i32..=((high + lean) / size).floor() as i32
            })
            .collect()
    }

    #[cfg(test)]
    fn may_hold(&mut self, field: &TerrainField, id: ChunkId) -> bool {
        self.of(field, id.level, id.at.x, id.at.z).may_hold(id)
    }

    pub(crate) fn edited(&mut self, field: &TerrainField, boxes: &[(Vec3, Vec3)]) -> Vec<ChunkId> {
        let mut risen = Vec::new();
        let touched: Vec<(u8, i32, i32)> = self
            .columns
            .keys()
            .filter(|(level, x, z)| {
                let id = ChunkId::new(*level, IVec3::new(*x, 0, *z));
                boxes.iter().any(|edit| {
                    reaches(id, *edit, |id, edit| {
                        let (min, max) = id;
                        min.x <= edit.1.x
                            && max.x >= edit.0.x
                            && min.z <= edit.1.z
                            && max.z >= edit.0.z
                    })
                })
            })
            .copied()
            .collect();
        for (level, x, z) in touched {
            let before = self.rows(field, level, x, z);
            self.columns.remove(&(level, x, z));
            risen.extend(
                self.rows(field, level, x, z)
                    .into_iter()
                    .filter(|y| !before.contains(y))
                    .map(|y| ChunkId::new(level, IVec3::new(x, y, z))),
            );
        }
        risen
    }

    fn trim(&mut self, eye: Vec3) {
        const KEPT: usize = 16_384;
        if self.columns.len() > KEPT {
            self.columns.retain(|(level, x, z), _| {
                let id = ChunkId::new(*level, IVec3::new(*x, 0, *z));
                let (min, max) = id.bounds();
                let near = eye.clamp(min, max).with_y(0.0);
                near.distance(eye.with_y(0.0)) < reach(*level) * 1.5
            });
        }
    }
}

type Bounds = (Vec3, Vec3);

fn reaches(id: ChunkId, edit: Bounds, meets: impl Fn(Bounds, Bounds) -> bool) -> bool {
    let lean = Vec3::splat(ChunkId::cell(id.level) * 3.0);
    let (min, max) = id.bounds();
    meets((min - lean, max + lean), edit)
}

pub(crate) fn shows(id: ChunkId, edit: Bounds) -> bool {
    reaches(id, edit, |a, b| {
        a.0.cmple(b.1).all() && a.1.cmpge(b.0).all()
    })
}

pub(crate) fn of_use(id: ChunkId, eye: Vec3, draw_distance: f32) -> bool {
    let away = away_squared(id, eye);
    if id.level > 0 && away <= square(reach(id.level - 1) * 0.6) {
        return false;
    }
    if id.level >= ROOT {
        away < square(draw_distance * 1.1)
    } else {
        away_squared(id.parent(), eye) < square(reach(id.level) * EARLY * 1.1)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Choice {
    pub(crate) drawn: Vec<ChunkId>,
    pub(crate) missing: Vec<ChunkId>,
    pub(crate) early: Vec<ChunkId>,
    pub(crate) covered: bool,
    pub(crate) makeshift: bool,
}

struct Chooser<'c, F> {
    field: &'c TerrainField,
    spans: &'c mut Spans,
    eye: Vec3,
    draw_distance: f32,
    finest: u8,
    has: F,
    choice: Choice,
}

fn children(id: ChunkId) -> impl Iterator<Item = (ChunkId, usize)> {
    let column = |at: usize| at & 1 | at >> 2 << 1;
    let children = id.children().into_iter().enumerate();
    children.map(move |(at, child)| (child, column(at)))
}

impl<F: Fn(ChunkId) -> bool> Chooser<'_, F> {
    fn seen(&self, id: ChunkId, column: &Column) -> Option<f32> {
        if !column.may_hold(id) {
            return None;
        }
        let away = away_squared(id, self.eye);
        (away <= square(self.draw_distance)).then_some(away)
    }

    fn visit(&mut self, id: ChunkId, column: &Column) -> bool {
        let Some(away) = self.seen(id, column) else {
            return true;
        };
        let coarser = id.level > self.finest;
        if coarser && away < square(reach(id.level - 1) + SLACK) {
            let mark = self.choice.drawn.len();
            let mut covered = true;
            let columns = self.spans.under(self.field, id);
            for (child, column) in children(id) {
                covered &= self.visit(child, &columns[column]);
            }
            if covered {
                return true;
            }
            if !(self.has)(id) {
                if id.level == ROUGH {
                    self.choice.missing.push(id);
                }
                return false;
            }
            self.choice.drawn.truncate(mark);
            self.choice.drawn.push(id);
            self.choice.makeshift |= away < square(morph_range(id.level - 1).1 + SLACK);
            return true;
        }
        if (self.has)(id) {
            self.choice.drawn.push(id);
            if coarser && away < square(reach(id.level - 1) * EARLY + SLACK) {
                let columns = self.spans.under(self.field, id);
                for (child, column) in children(id) {
                    if self.seen(child, &columns[column]).is_some() && !(self.has)(child) {
                        self.choice.early.push(child);
                    }
                }
            }
            return true;
        }
        self.choice.missing.push(id);
        let mark = self.choice.drawn.len();
        if self.stand_in(id) {
            return true;
        }
        self.choice.drawn.truncate(mark);
        false
    }

    fn stand_in(&mut self, id: ChunkId) -> bool {
        if id.level <= self.finest {
            return false;
        }
        let columns = self.spans.under(self.field, id);
        children(id).all(|(child, column)| {
            if self.seen(child, &columns[column]).is_none() {
                return true;
            }
            if (self.has)(child) {
                self.choice.drawn.push(child);
                return true;
            }
            self.stand_in(child)
        })
    }
}

pub(crate) fn choose(
    field: &TerrainField,
    spans: &mut Spans,
    eye: Vec3,
    draw_distance: f32,
    finest: u8,
    has: impl Fn(ChunkId) -> bool,
) -> Choice {
    spans.trim(eye);
    let mut chooser = Chooser {
        field,
        spans,
        eye,
        draw_distance,
        finest: finest.min(ROOT),
        has,
        choice: Choice::default(),
    };
    let size = ChunkId::size(ROOT);
    let far = draw_distance.min(reach(ROOT));
    let (low, high) = (
        ((eye - far) / size).floor().as_ivec3(),
        ((eye + far) / size).floor().as_ivec3(),
    );
    let mut covered = true;
    for z in low.z..=high.z {
        for x in low.x..=high.x {
            let mut last = None;
            let column = chooser.spans.of(field, ROOT, x, z).clone();
            for y in chooser.spans.rows(field, ROOT, x, z) {
                if last != Some(y) {
                    covered &= chooser.visit(ChunkId::new(ROOT, IVec3::new(x, y, z)), &column);
                }
                last = Some(y);
            }
        }
    }
    let mut choice = chooser.choice;
    choice.covered = covered;
    choice.makeshift |= !covered;
    choice
        .missing
        .sort_by_cached_key(|id| (id.level < ROUGH, away(*id, eye).to_bits()));
    choice
        .early
        .sort_by_cached_key(|id| away(*id, eye).to_bits());
    choice
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use asterune_core_types::terrain::TerrainMaterial;
    use glam::IVec2;

    use super::*;

    fn plain() -> TerrainField {
        let mut field = TerrainField::new();
        asterune_terrain::landscape::flat(
            &mut field,
            IVec2::splat(-1500),
            IVec2::splat(1500),
            0.3,
            TerrainMaterial::GRASS,
        );
        field
    }

    fn settle(field: &TerrainField, spans: &mut Spans, eye: Vec3) -> (Choice, HashSet<ChunkId>) {
        let mut has = HashSet::new();
        for _ in 0..20 {
            let choice = choose(field, spans, eye, 1200.0, 0, |id| has.contains(&id));
            if choice.missing.is_empty() {
                assert!(choice.covered);
                return (choice, has);
            }
            has.extend(choice.missing);
        }
        panic!("never settled");
    }

    fn over(drawn: &[ChunkId], x: f32, z: f32) -> Vec<u8> {
        let point = Vec3::new(x, 0.3, z);
        drawn
            .iter()
            .filter(|id| {
                let (min, max) = id.bounds();
                point.cmpge(min).all() && point.cmplt(max).all()
            })
            .map(|id| id.level)
            .collect()
    }

    #[test]
    fn terrain_lods_cover_once_with_finer_near_detail() {
        let field = plain();
        let (choice, _) = settle(&field, &mut Spans::default(), Vec3::new(3.0, 9.0, -20.0));
        let mut last = 0;
        for step in 0..230 {
            let found = over(&choice.drawn, 3.1 + step as f32 * 5.0, -20.1);
            assert_eq!(found.len(), 1, "{step}: {found:?}");
            assert!(found[0] >= last);
            last = found[0];
        }
        assert_eq!(over(&choice.drawn, 3.1, -20.1), [0]);
        assert!(last >= 4);
    }

    #[test]
    fn lod_seams_wait_for_finer_level() {
        let field = plain();
        let mut spans = Spans::default();
        for eye in [Vec3::new(1.7, 30.0, 4.4), Vec3::new(-63.0, 2.0, 129.0)] {
            let (choice, _) = settle(&field, &mut spans, eye);
            let mut met = 0;
            for a in &choice.drawn {
                for b in choice.drawn.iter().filter(|b| b.level > a.level) {
                    let ((a_min, a_max), (b_min, b_max)) = (a.bounds(), b.bounds());
                    let (min, max) = (a_min.max(b_min), a_max.min(b_max));
                    if min.cmpgt(max).any() {
                        continue;
                    }
                    met += 1;
                    assert_eq!(b.level, a.level + 1);
                    let near = eye.distance(eye.clamp(min, max)) - SLACK;
                    let far = min.distance(eye).max(max.distance(eye)) + SLACK;
                    assert!(near - ChunkId::cell(a.level) * 2.0 >= morph_range(a.level).1);
                    assert!(far + ChunkId::cell(b.level) * 2.0 <= morph_range(b.level).0);
                }
            }
            assert!(met > 50, "{met}");
        }
    }

    #[test]
    fn terrain_replacement_waits_for_complete_coverage() {
        let field = plain();
        let mut spans = Spans::default();
        let eye = Vec3::new(4.0, 5.0, 4.0);
        let (_, mut has) = settle(&field, &mut spans, eye);
        let on = eye + Vec3::X * 150.0;
        let mut rounds = 0;
        loop {
            let choice = choose(&field, &mut spans, on, 1200.0, 0, |id| has.contains(&id));
            assert_eq!(over(&choice.drawn, on.x, on.z).len(), 1, "round {rounds}");
            let Some(next) = choice.missing.first() else {
                break;
            };
            has.insert(*next);
            rounds += 1;
        }
        assert!(rounds > 20);
    }

    #[test]
    fn missing_visible_lods_use_fallbacks() {
        let field = plain();
        let mut spans = Spans::default();
        let eye = Vec3::new(64.0 - REACH - SLACK - 0.5, 5.0, 4.0);
        let (choice, has) = settle(&field, &mut spans, eye);
        assert!(!choice.makeshift);
        let mut after = |distance: f32| {
            let on = eye + Vec3::X * distance;
            choose(&field, &mut spans, on, 1200.0, 0, |id| has.contains(&id))
        };
        let near: Vec<Choice> = (1..=10).map(|step| after(step as f32 * 0.1)).collect();
        assert!(near.iter().any(|choice| !choice.missing.is_empty()));
        assert!(near.iter().all(|choice| !choice.makeshift));
        assert!(after(12.0).makeshift);
        let bare = choose(&field, &mut spans, eye, 1200.0, 0, |_| false);
        assert!(bare.makeshift);
    }

    #[test]
    fn terrain_coverage_precedes_refinement() {
        let field = plain();
        let mut spans = Spans::default();
        let eye = Vec3::new(4.0, 5.0, 4.0);
        let mut has = HashSet::new();
        let choice = loop {
            let choice = choose(&field, &mut spans, eye, 1200.0, 0, |id| has.contains(&id));
            if choice.covered {
                break choice;
            }
            let next = choice.missing[0];
            assert!(next.level >= 4, "{next:?} before the land was whole");
            has.insert(next);
        };
        for step in -230..230 {
            let found = over(&choice.drawn, 3.1 + step as f32 * 5.0, 4.1);
            assert_eq!(found.len(), 1, "{step}: {found:?}");
        }
        let (_, all) = settle(&field, &mut spans, eye);
        assert!(has.len() * 3 < all.len(), "{} of {}", has.len(), all.len());
    }

    #[test]
    fn camera_step_uses_prefetched_chunks() {
        let field = plain();
        let mut spans = Spans::default();
        let mut eye = Vec3::new(4.0, 5.0, 4.0);
        let (choice, mut has) = settle(&field, &mut spans, eye);
        has.extend(choice.early);
        for _ in 0..60 {
            eye.x += 2.0;
            let choice = choose(&field, &mut spans, eye, 1200.0, 0, |id| has.contains(&id));
            assert!(
                choice.missing.iter().all(|id| id.level >= 1),
                "{:?}",
                choice.missing
            );
            has.extend(choice.missing);
            has.extend(choice.early);
        }
    }

    #[test]
    fn terrain_edit_invalidates_empty_chunks() {
        let mut field = plain();
        let mut spans = Spans::default();
        let eye = Vec3::new(4.0, 5.0, 4.0);
        settle(&field, &mut spans, eye);
        let high = ChunkId::new(0, IVec3::new(1, 3, 1));
        assert!(!spans.may_hold(&field, high));
        let ball = asterune_core_types::terrain::shapes::Shape::Ball {
            center: Vec3::splat(12.0).with_y(28.0),
            radius: 2.0,
        };
        let edit = asterune_terrain::edit::fill(&mut field, &ball, Some(TerrainMaterial::ROCK));
        let risen = spans.edited(&field, &[edit.area.unwrap()]);
        assert!(risen.contains(&high));
        assert!(spans.may_hold(&field, high));
        assert!(!risen.contains(&ChunkId::new(0, IVec3::new(1, 0, 1))));
    }
}
