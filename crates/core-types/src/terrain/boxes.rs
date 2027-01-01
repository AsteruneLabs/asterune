use glam::Vec3;

type Bounds = (Vec3, Vec3);

const NOTHING: Bounds = (Vec3::INFINITY, Vec3::NEG_INFINITY);

const WIDE: usize = 8;

#[derive(Clone, Debug, Default)]
pub struct BoxRow {
    rows: Vec<Box<[Bounds]>>,
}

fn round(boxes: &[Bounds]) -> Bounds {
    boxes.iter().fold(NOTHING, |(min, max), (low, high)| {
        (min.min(*low), max.max(*high))
    })
}

fn meet(a: &Bounds, min: Vec3, max: Vec3) -> bool {
    a.0.cmple(max).all() && a.1.cmpge(min).all()
}

impl BoxRow {
    pub fn new(boxes: impl IntoIterator<Item = Bounds>) -> Self {
        let mut rows = vec![boxes.into_iter().collect::<Box<[_]>>()];
        while let Some(last) = rows.last().filter(|last| last.len() > WIDE) {
            rows.push(last.chunks(WIDE).map(round).collect());
        }
        Self { rows }
    }

    pub fn meeting(&self, min: Vec3, max: Vec3, mut f: impl FnMut(usize)) {
        if let Some(top) = self.rows.len().checked_sub(1) {
            self.visit(top, 0..self.rows[top].len(), min, max, &mut f);
        }
    }

    fn visit(
        &self,
        row: usize,
        places: std::ops::Range<usize>,
        min: Vec3,
        max: Vec3,
        f: &mut impl FnMut(usize),
    ) {
        for at in places {
            if !meet(&self.rows[row][at], min, max) {
                continue;
            }
            if row == 0 {
                f(at);
            } else {
                let below = self.rows[row - 1].len();
                let first = at * WIDE;
                self.visit(row - 1, first..(first + WIDE).min(below), min, max, f);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_query_matches_linear_scan() {
        for count in [0, 1, 8, 9, 64, 65, 700] {
            let place = |at: usize| {
                let at = at as f32;
                Vec3::new((at * 0.7).sin() * 90.0, at % 13.0, at * 0.5 - 100.0)
            };
            let boxes: Vec<Bounds> = (0..count)
                .map(|at| (place(at), place(at) + Vec3::splat((at % 7) as f32)))
                .collect();
            let row = BoxRow::new(boxes.iter().copied());
            for query in 0..60 {
                let min = place(query * 11) - 4.0;
                let max = min + Vec3::new(9.0, 6.0, query as f32);
                let mut found = Vec::new();
                row.meeting(min, max, |at| found.push(at));
                let plain: Vec<usize> = (0..count)
                    .filter(|at| meet(&boxes[*at], min, max))
                    .collect();
                assert_eq!(found, plain, "{count} boxes, query {query}");
            }
        }
    }

    #[test]
    fn unbounded_boxes_match_all_heights() {
        let tall = (
            Vec3::new(0.0, f32::NEG_INFINITY, 0.0),
            Vec3::new(1.0, f32::INFINITY, 1.0),
        );
        let row = BoxRow::new([tall]);
        let mut met = 0;
        for y in [-1e6, 0.0, 1e6] {
            let point = Vec3::new(0.5, y, 1.0);
            row.meeting(point, point, |_| met += 1);
        }
        assert_eq!(met, 3);
    }
}
