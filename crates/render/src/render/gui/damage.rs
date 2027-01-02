use rustc_hash::FxHashMap;

use crate::render::gui::pipeline::ScissorRect;

/// Folds the high half of the product back in: a plain multiplicative hash
/// loses the few high bits in which round floats differ.
pub(super) fn mix(key: u64, word: u64) -> u64 {
    let product = u128::from((key ^ word).wrapping_add(0x9e37_79b9_7f4a_7c15))
        * u128::from(0xd6e8_feb8_6659_fd93_u64);
    (product as u64) ^ (product >> 64) as u64
}

pub(super) fn mix_bytes<T: bytemuck::Pod>(key: u64, values: &[T]) -> u64 {
    let (words, rest) = bytemuck::cast_slice::<_, u8>(values).as_chunks::<8>();
    let key = words
        .iter()
        .fold(key, |key, word| mix(key, u64::from_le_bytes(*word)));
    let mut last = [0; 8];
    last[..rest.len()].copy_from_slice(rest);
    mix(key, u64::from_le_bytes(last))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Area {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
}

impl Area {
    pub(super) fn sized(width: u32, height: u32) -> Self {
        Self {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        }
    }

    pub(super) fn of([x, y, w, h]: [u32; 4]) -> Self {
        Self {
            left: x as i32,
            top: y as i32,
            right: (x + w) as i32,
            bottom: (y + h) as i32,
        }
    }

    /// Every pixel the corners' box touches.
    pub(super) fn around(low: [f32; 2], high: [f32; 2]) -> Self {
        Self {
            left: low[0].floor() as i32,
            top: low[1].floor() as i32,
            right: high[0].ceil() as i32,
            bottom: high[1].ceil() as i32,
        }
    }

    /// Only the pixels the box covers whole.
    pub(super) fn within(low: [f32; 2], high: [f32; 2]) -> Self {
        Self {
            left: low[0].ceil() as i32,
            top: low[1].ceil() as i32,
            right: high[0].floor() as i32,
            bottom: high[1].floor() as i32,
        }
    }

    pub(super) fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    pub(super) fn pixels(self) -> i64 {
        if self.is_empty() {
            return 0;
        }
        i64::from(self.right - self.left) * i64::from(self.bottom - self.top)
    }

    pub(super) fn meet(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    pub(super) fn touches(self, other: Self) -> bool {
        !self.meet(other).is_empty()
    }

    fn holds(self, other: Self) -> bool {
        other.is_empty() || self.meet(other) == other
    }

    fn join(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub(super) fn grown(self, across: u32, down: u32) -> Self {
        Self {
            left: self.left - across as i32,
            top: self.top - down as i32,
            right: self.right + across as i32,
            bottom: self.bottom + down as i32,
        }
    }

    pub(super) fn scissor(self, origin: (u32, u32)) -> ScissorRect {
        ScissorRect {
            x: (self.left - origin.0 as i32) as u32,
            y: (self.top - origin.1 as i32) as u32,
            w: (self.right - self.left) as u32,
            h: (self.bottom - self.top) as u32,
        }
    }
}

impl From<ScissorRect> for Area {
    fn from(rect: ScissorRect) -> Self {
        Self::of([rect.x, rect.y, rect.w, rect.h])
    }
}

/// Cuts `hole` out of disjoint areas, which stay disjoint.
pub(super) fn cut(areas: &mut Vec<Area>, hole: Area) {
    if hole.is_empty() {
        return;
    }
    let mut index = 0;
    while index < areas.len() {
        let area = areas[index];
        let shared = area.meet(hole);
        if shared.is_empty() {
            index += 1;
            continue;
        }
        areas.swap_remove(index);
        let bands = [
            Area {
                bottom: shared.top,
                ..area
            },
            Area {
                top: shared.bottom,
                ..area
            },
            Area {
                right: shared.left,
                top: shared.top,
                bottom: shared.bottom,
                ..area
            },
            Area {
                left: shared.right,
                top: shared.top,
                bottom: shared.bottom,
                ..area
            },
        ];
        // The bands lie outside the hole, so the loop passes over them.
        areas.extend(bands.into_iter().filter(|band| !band.is_empty()));
    }
}

const MAX_AREAS: usize = 12;

/// Disjoint areas of a picture that must be drawn again.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Region {
    pub(super) areas: Vec<Area>,
}

impl Region {
    pub(super) fn whole(area: Area) -> Self {
        Self { areas: vec![area] }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    pub(super) fn pixels(&self) -> i64 {
        self.areas.iter().map(|area| area.pixels()).sum()
    }

    pub(super) fn touches(&self, area: Area) -> bool {
        self.areas.iter().any(|held| held.touches(area))
    }

    pub(super) fn holds(&self, area: Area) -> bool {
        let mut left = vec![area];
        for held in &self.areas {
            cut(&mut left, *held);
        }
        left.iter().all(|area| area.is_empty())
    }

    pub(super) fn add(&mut self, area: Area) {
        if area.is_empty() || self.areas.iter().any(|held| held.holds(area)) {
            return;
        }
        self.areas.retain(|held| !area.holds(*held));
        let mut fresh = vec![area];
        for held in &self.areas {
            cut(&mut fresh, *held);
        }
        self.areas.extend(fresh);
        while self.areas.len() > MAX_AREAS {
            self.merge_closest();
        }
    }

    fn merge_closest(&mut self) {
        let mut best = (i64::MAX, 0, 1);
        for (a, first) in self.areas.iter().enumerate() {
            for (b, second) in self.areas.iter().enumerate().skip(a + 1) {
                let waste = first.join(*second).pixels() - first.pixels() - second.pixels();
                if waste < best.0 {
                    best = (waste, a, b);
                }
            }
        }
        let second = self.areas.swap_remove(best.2);
        let first = self.areas.swap_remove(best.1);
        let mut joined = first.join(second);
        while let Some(at) = self.areas.iter().position(|held| held.touches(joined)) {
            joined = joined.join(self.areas.swap_remove(at));
        }
        self.areas.push(joined);
    }
}

/// One drawn instance: what it looks like, and where.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Item {
    pub(super) key: u64,
    pub(super) bounds: Area,
    /// Looks different every frame under the same key.
    pub(super) live: bool,
    /// One flat color over this whole area.
    pub(super) flat: Area,
    pub(super) opaque: bool,
    /// Draws nothing here.
    pub(super) hollow: Area,
    /// The pixels already drawn that it looks at.
    pub(super) reads: Area,
}

const LEAST_COVER: i64 = 128 * 128;

/// What a picture is made of, back to front.
#[derive(Clone, Debug, Default)]
pub(super) struct Drawing {
    pub(super) items: Vec<Item>,
    covers: Vec<(usize, Area)>,
    readers: Vec<(usize, Area)>,
}

impl Drawing {
    pub(super) fn clear(&mut self) {
        self.items.clear();
        self.covers.clear();
        self.readers.clear();
    }

    pub(super) fn push(&mut self, item: Item) {
        let index = self.items.len();
        if item.opaque && item.flat.pixels() >= LEAST_COVER {
            self.covers.push((index, item.flat));
        }
        if !item.reads.is_empty() {
            self.readers.push((index, item.reads));
        }
        self.items.push(item);
    }

    /// The parts of an item's `area` that show, or that a later item looks at.
    pub(super) fn visible(&self, index: usize, area: Area, parts: &mut Vec<Area>) {
        parts.clear();
        if area.is_empty() {
            return;
        }
        parts.push(area);
        let item = &self.items[index];
        if area.pixels() >= 64 {
            cut(parts, item.hollow);
        }
        let from = self.covers.partition_point(|(at, _)| *at <= index);
        for &(at, cover) in &self.covers[from..] {
            if parts.is_empty() {
                return;
            }
            if !cover.touches(area) {
                continue;
            }
            let seen_first = self
                .readers
                .iter()
                .any(|(reader, reads)| (index..at).contains(reader) && reads.touches(cover));
            if !seen_first {
                cut(parts, cover);
            }
        }
    }

    /// Lets every item that looks behind itself look at all of `area`.
    pub(super) fn read_everything(&mut self, area: Area) {
        for (index, reads) in &mut self.readers {
            *reads = area;
            self.items[*index].reads = area;
        }
    }

    pub(super) fn live(&self) -> bool {
        self.items.iter().any(|item| item.live)
    }

    pub(super) fn reads_behind(&self) -> bool {
        !self.readers.is_empty()
    }

    pub(super) fn key(&self) -> u64 {
        self.items
            .iter()
            .fold(self.items.len() as u64, |key, item| mix(key, item.key))
    }

    /// Where this drawing differs from `before`, widened to what blurs over it.
    pub(super) fn changes_from(&self, before: &Self) -> Region {
        let mut region = Region::default();
        let mut parts = Vec::new();
        let mut mark = |drawing: &Self, index: usize, region: &mut Region| {
            let bounds = drawing.items[index].bounds;
            if region.areas.iter().any(|held| held.holds(bounds)) {
                return;
            }
            drawing.visible(index, bounds, &mut parts);
            for part in &parts {
                region.add(*part);
            }
        };
        for (index, item) in self.items.iter().enumerate() {
            if item.live {
                mark(self, index, &mut region);
            }
        }
        let (old, new) = unmatched(&before.items, &self.items);
        for index in old {
            mark(before, index, &mut region);
        }
        for index in new {
            mark(self, index, &mut region);
        }
        loop {
            let unread = self
                .readers
                .iter()
                .find(|(_, reads)| region.touches(*reads) && !region.holds(*reads));
            match unread {
                Some((_, reads)) => region.add(*reads),
                None => return region,
            }
        }
    }
}

/// The items of each list left out of a common run in the same order.
fn unmatched(old: &[Item], new: &[Item]) -> (Vec<usize>, Vec<usize>) {
    let head = old
        .iter()
        .zip(new)
        .take_while(|(a, b)| a.key == b.key)
        .count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a.key == b.key)
        .count();
    let (old_end, new_end) = (old.len() - tail, new.len() - tail);
    if head == old_end || head == new_end {
        return ((head..old_end).collect(), (head..new_end).collect());
    }

    let mut places: FxHashMap<u64, Vec<usize>> = FxHashMap::default();
    for index in (head..old_end).rev() {
        places.entry(old[index].key).or_default().push(index);
    }
    let pairs: Vec<(usize, usize)> = (head..new_end)
        .filter_map(|index| Some((places.get_mut(&new[index].key)?.pop()?, index)))
        .collect();

    // The longest run of pairs that rises in both lists.
    let mut ends: Vec<usize> = Vec::new();
    let mut previous = vec![usize::MAX; pairs.len()];
    for (at, &(place, _)) in pairs.iter().enumerate() {
        let length = ends.partition_point(|&end| pairs[end].0 < place);
        if length > 0 {
            previous[at] = ends[length - 1];
        }
        if length == ends.len() {
            ends.push(at);
        } else {
            ends[length] = at;
        }
    }
    let mut old_kept = vec![false; old_end - head];
    let mut new_kept = vec![false; new_end - head];
    let mut at = ends.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        let (place, index) = pairs[at];
        old_kept[place - head] = true;
        new_kept[index - head] = true;
        at = previous[at];
    }
    let left = |kept: Vec<bool>| {
        kept.into_iter()
            .enumerate()
            .filter_map(|(index, kept)| (!kept).then_some(head + index))
            .collect()
    };
    (left(old_kept), left(new_kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(left: i32, top: i32, right: i32, bottom: i32) -> Area {
        Area {
            left,
            top,
            right,
            bottom,
        }
    }

    fn plain(key: u64, bounds: Area) -> Item {
        Item {
            key,
            bounds,
            ..Item::default()
        }
    }

    fn drawing(items: &[Item]) -> Drawing {
        let mut drawing = Drawing::default();
        for item in items {
            drawing.push(*item);
        }
        drawing
    }

    fn covered(region: &Region, x: i32, y: i32) -> usize {
        region
            .areas
            .iter()
            .filter(|held| held.touches(area(x, y, x + 1, y + 1)))
            .count()
    }

    #[test]
    fn region_areas_stay_disjoint_past_the_limit() {
        let mut region = Region::default();
        let added: Vec<Area> = (0..40)
            .map(|step| {
                let (x, y) = (step * 37 % 200, step * 53 % 160);
                area(x, y, x + 30, y + 22)
            })
            .collect();
        for held in &added {
            region.add(*held);
        }
        assert!(region.areas.len() <= MAX_AREAS);
        for y in 0..200 {
            for x in 0..240 {
                let wanted = added
                    .iter()
                    .any(|held| held.touches(area(x, y, x + 1, y + 1)));
                let held = covered(&region, x, y);
                assert!(held <= 1, "pixel {x},{y} is drawn {held} times");
                assert!(!wanted || held == 1, "pixel {x},{y} is left out");
            }
        }
    }

    #[test]
    fn inserted_item_damages_only_itself() {
        let row = |key: u64| {
            let top = key as i32 * 20;
            plain(key, area(0, top, 100, top + 20))
        };
        let before = drawing(&[row(1), row(2), row(4), row(5)]);
        let after = drawing(&[row(1), row(2), row(3), row(4), row(5)]);
        assert_eq!(
            after.changes_from(&before).areas,
            vec![area(0, 60, 100, 80)]
        );
    }

    #[test]
    fn reordered_overlap_damages_the_moved_item() {
        let low = plain(1, area(0, 0, 50, 50));
        let high = plain(2, area(25, 0, 75, 50));
        let region = drawing(&[high, low]).changes_from(&drawing(&[low, high]));
        assert!(region.holds(area(25, 0, 50, 50)));
    }

    #[test]
    fn live_item_under_an_opaque_cover_damages_around_it() {
        let sky = Item {
            live: true,
            ..plain(1, area(0, 0, 400, 400))
        };
        let panel = Item {
            flat: area(100, 100, 300, 300),
            opaque: true,
            ..plain(2, area(90, 90, 310, 310))
        };
        let both = drawing(&[sky, panel]);
        let region = both.changes_from(&both);
        assert_eq!(region.pixels(), 400 * 400 - 200 * 200);
        assert!(!region.touches(panel.flat));
    }

    #[test]
    fn blur_between_an_item_and_its_cover_keeps_it_drawn() {
        let sky = Item {
            live: true,
            ..plain(1, area(0, 0, 400, 400))
        };
        let glass = Item {
            reads: area(40, 40, 160, 160),
            ..plain(2, area(60, 60, 140, 140))
        };
        let panel = Item {
            flat: area(100, 100, 300, 300),
            opaque: true,
            ..plain(3, area(100, 100, 300, 300))
        };
        let all = drawing(&[sky, glass, panel]);
        assert!(all.changes_from(&all).holds(area(0, 0, 400, 400)));
    }

    #[test]
    fn damage_near_a_blur_spreads_over_what_it_reads() {
        let glass = Item {
            reads: area(0, 0, 200, 200),
            ..plain(1, area(50, 50, 150, 150))
        };
        let before = drawing(&[plain(2, area(10, 10, 20, 20)), glass]);
        let after = drawing(&[plain(3, area(10, 10, 20, 20)), glass]);
        assert!(after.changes_from(&before).holds(glass.reads));
        let far = drawing(&[plain(4, area(300, 300, 310, 310)), glass]);
        let near = drawing(&[plain(5, area(300, 300, 310, 310)), glass]);
        assert!(!near.changes_from(&far).touches(glass.reads));
    }
}
