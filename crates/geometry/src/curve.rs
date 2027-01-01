use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CurveKind {
    #[default]
    CatmullRom,
    Bezier,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CurvePoint {
    pub position: Vec3,
    pub handle_in: Vec3,
    pub handle_out: Vec3,
    pub roll: f32,
    pub scale: f32,
    pub data: f32,
}

impl Default for CurvePoint {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            handle_in: Vec3::ZERO,
            handle_out: Vec3::ZERO,
            roll: 0.0,
            scale: 1.0,
            data: 0.0,
        }
    }
}

impl CurvePoint {
    pub fn at(position: Vec3) -> Self {
        Self {
            position,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Curve {
    pub kind: CurveKind,
    pub closed: bool,
    pub points: Vec<CurvePoint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveSample {
    pub distance: f32,
    pub position: Vec3,
    pub tangent: Vec3,
    pub normal: Vec3,
    pub roll: f32,
    pub scale: f32,
    pub data: f32,
}

impl CurveSample {
    pub fn rotation(&self) -> Quat {
        let back = -self.tangent;
        let right = self.normal.cross(back).normalize_or(Vec3::X);
        Quat::from_mat3(&Mat3::from_cols(right, back.cross(right), back)).normalize()
    }

    pub fn right(&self) -> Vec3 {
        self.tangent.cross(self.normal).normalize_or(Vec3::X)
    }
}

const STEPS: usize = 48;

impl Curve {
    pub fn new(kind: CurveKind, closed: bool, points: Vec<CurvePoint>) -> Self {
        Self {
            kind,
            closed,
            points,
        }
    }

    pub fn spans(&self) -> usize {
        match self.points.len() {
            0 | 1 => 0,
            2 if self.closed => 1,
            n if self.closed => n,
            n => n - 1,
        }
    }

    fn point(&self, index: isize) -> &CurvePoint {
        let n = self.points.len() as isize;
        let index = if self.closed {
            index.rem_euclid(n)
        } else {
            index.clamp(0, n - 1)
        };
        &self.points[index as usize]
    }

    fn controls(&self, span: usize) -> [Vec3; 4] {
        let i = span as isize;
        let (a, b) = (self.point(i), self.point(i + 1));
        match self.kind {
            CurveKind::Bezier => [
                a.position,
                a.position + a.handle_out,
                b.position + b.handle_in,
                b.position,
            ],
            CurveKind::CatmullRom => {
                let n = self.points.len() as isize;
                let before = if self.closed || i > 0 {
                    self.point(i - 1).position
                } else {
                    2.0 * a.position - b.position
                };
                let after = if self.closed || i + 2 < n {
                    self.point(i + 2).position
                } else {
                    2.0 * b.position - a.position
                };
                centripetal([before, a.position, b.position, after])
            }
        }
    }

    fn span_at(&self, span: usize, u: f32) -> (Vec3, Vec3) {
        let [p0, p1, p2, p3] = self.controls(span);
        let v = 1.0 - u;
        let position =
            p0 * (v * v * v) + p1 * (3.0 * v * v * u) + p2 * (3.0 * v * u * u) + p3 * (u * u * u);
        let derivative =
            (p1 - p0) * (3.0 * v * v) + (p2 - p1) * (6.0 * v * u) + (p3 - p2) * (3.0 * u * u);
        (position, derivative)
    }

    fn blend(&self, span: usize, u: f32, field: impl Fn(&CurvePoint) -> f32) -> f32 {
        let i = span as isize;
        let (a, b) = (field(self.point(i)), field(self.point(i + 1)));
        a + (b - a) * u
    }

    pub fn table(&self) -> CurveTable {
        CurveTable::new(self)
    }

    pub fn transformed(&self, rotation: Quat, translation: Vec3, scale: Vec3) -> Curve {
        let mut out = self.clone();
        for point in &mut out.points {
            point.position = rotation * (point.position * scale) + translation;
            point.handle_in = rotation * (point.handle_in * scale);
            point.handle_out = rotation * (point.handle_out * scale);
        }
        out
    }

    pub fn split(&mut self, span: usize) -> Option<usize> {
        if span >= self.spans() {
            return None;
        }
        let at = span + 1;
        let (middle, _) = self.span_at(span, 0.5);
        let roll = self.blend(span, 0.5, |point| point.roll);
        let scale = self.blend(span, 0.5, |point| point.scale);
        let data = self.blend(span, 0.5, |point| point.data);
        let mut point = CurvePoint {
            roll,
            scale,
            data,
            ..CurvePoint::at(middle)
        };
        if self.kind == CurveKind::Bezier {
            let [p0, p1, p2, p3] = self.controls(span);
            let (a, b, c) = ((p0 + p1) * 0.5, (p1 + p2) * 0.5, (p2 + p3) * 0.5);
            let (d, e) = ((a + b) * 0.5, (b + c) * 0.5);
            let next = (span + 1) % self.points.len();
            self.points[span].handle_out = a - p0;
            self.points[next].handle_in = c - p3;
            point.handle_in = d - middle;
            point.handle_out = e - middle;
        }
        self.points.insert(at, point);
        Some(at)
    }

    pub fn extend(&mut self) -> usize {
        let next = match self.points.as_slice() {
            [] => CurvePoint::at(Vec3::ZERO),
            [only] => CurvePoint::at(only.position + Vec3::X * 4.0),
            [.., before, last] => CurvePoint {
                roll: last.roll,
                scale: last.scale,
                data: last.data,
                handle_in: last.handle_in,
                handle_out: last.handle_out,
                ..CurvePoint::at(2.0 * last.position - before.position)
            },
        };
        self.points.push(next);
        self.points.len() - 1
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.points.len() || self.points.len() <= 2 {
            return false;
        }
        self.points.remove(index);
        true
    }

    pub fn smooth_handles(&mut self) {
        let n = self.points.len() as isize;
        for i in 0..n {
            let here = self.points[i as usize].position;
            let has_before = self.closed || i > 0;
            let has_after = self.closed || i + 1 < n;
            let before = if has_before {
                self.point(i - 1).position
            } else {
                here
            };
            let after = if has_after {
                self.point(i + 1).position
            } else {
                here
            };
            let along = (after - before).normalize_or_zero();
            let point = &mut self.points[i as usize];
            point.handle_in = if has_before {
                -along * here.distance(before) / 3.0
            } else {
                Vec3::ZERO
            };
            point.handle_out = if has_after {
                along * here.distance(after) / 3.0
            } else {
                Vec3::ZERO
            };
        }
    }
}

fn centripetal([p0, p1, p2, p3]: [Vec3; 4]) -> [Vec3; 4] {
    let knot = |a: Vec3, b: Vec3| a.distance(b).sqrt().max(1.0e-4);
    let (d0, d1, d2) = (knot(p0, p1), knot(p1, p2), knot(p2, p3));
    let m1 = ((p1 - p0) / d0 - (p2 - p0) / (d0 + d1) + (p2 - p1) / d1) * d1;
    let m2 = ((p2 - p1) / d1 - (p3 - p1) / (d1 + d2) + (p3 - p2) / d2) * d1;
    [p1, p1 + m1 / 3.0, p2 - m2 / 3.0, p2]
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    span: usize,
    u: f32,
    distance: f32,
    position: Vec3,
    normal: Vec3,
}

#[derive(Clone, Debug)]
pub struct CurveTable {
    curve: Curve,
    entries: Vec<Entry>,
}

impl CurveTable {
    fn new(curve: &Curve) -> Self {
        let mut entries = Vec::with_capacity(curve.spans() * STEPS + 1);
        let mut distance = 0.0;
        let mut previous: Option<(Vec3, Vec3, Vec3)> = None;
        for span in 0..curve.spans() {
            for step in 0..=STEPS {
                if step == 0 && span > 0 {
                    continue;
                }
                let u = step as f32 / STEPS as f32;
                let (position, derivative) = curve.span_at(span, u);
                let tangent = derivative.normalize_or(previous.map_or(Vec3::NEG_Z, |(_, t, _)| t));
                let normal = match previous {
                    None => first_normal(tangent),
                    Some((last, last_tangent, last_normal)) => {
                        distance += last.distance(position);
                        reflect_frame(last, last_tangent, last_normal, position, tangent)
                    }
                };
                entries.push(Entry {
                    span,
                    u,
                    distance,
                    position,
                    normal,
                });
                previous = Some((position, tangent, normal));
            }
        }
        let mut table = Self {
            curve: curve.clone(),
            entries,
        };
        if curve.closed {
            table.close_frame();
        }
        table
    }

    fn close_frame(&mut self) {
        let (Some(first), Some(last)) =
            (self.entries.first().copied(), self.entries.last().copied())
        else {
            return;
        };
        let tangent = self
            .curve
            .span_at(last.span, 1.0)
            .1
            .normalize_or(Vec3::NEG_Z);
        let twist = signed_angle(last.normal, first.normal, tangent);
        let length = self.length().max(1.0e-6);
        for index in 0..self.entries.len() {
            let entry = self.entries[index];
            let tangent = self
                .curve
                .span_at(entry.span, entry.u)
                .1
                .normalize_or(Vec3::NEG_Z);
            self.entries[index].normal =
                Quat::from_axis_angle(tangent, twist * entry.distance / length) * entry.normal;
        }
    }

    pub fn curve(&self) -> &Curve {
        &self.curve
    }

    pub fn length(&self) -> f32 {
        self.entries.last().map_or(0.0, |entry| entry.distance)
    }

    pub fn sample(&self, distance: f32) -> Option<CurveSample> {
        if self.entries.len() < 2 {
            return None;
        }
        let length = self.length();
        let distance = if self.curve.closed && length > 0.0 {
            distance.rem_euclid(length)
        } else {
            distance.clamp(0.0, length)
        };
        let after = self
            .entries
            .partition_point(|entry| entry.distance < distance)
            .clamp(1, self.entries.len() - 1);
        let (a, b) = (self.entries[after - 1], self.entries[after]);
        let gap = b.distance - a.distance;
        let fraction = if gap > 0.0 {
            (distance - a.distance) / gap
        } else {
            0.0
        };
        let (span, u) = if a.span == b.span {
            (a.span, a.u + (b.u - a.u) * fraction)
        } else {
            (b.span, b.u * fraction)
        };
        let (position, derivative) = self.curve.span_at(span, u);
        let tangent = derivative.normalize_or((b.position - a.position).normalize_or(Vec3::NEG_Z));
        let normal = a.normal.lerp(b.normal, fraction);
        let normal = (normal - tangent * normal.dot(tangent)).normalize_or(first_normal(tangent));
        let roll = self.curve.blend(span, u, |point| point.roll);
        let normal = Quat::from_axis_angle(tangent, -roll.to_radians()) * normal;
        Some(CurveSample {
            distance,
            position,
            tangent,
            normal,
            roll,
            scale: self.curve.blend(span, u, |point| point.scale),
            data: self.curve.blend(span, u, |point| point.data),
        })
    }

    pub fn nearest(&self, to: Vec3) -> Option<(f32, Vec3)> {
        if self.entries.len() < 2 {
            return self.entries.first().map(|entry| (0.0, entry.position));
        }
        let mut best = (f32::MAX, 0.0, Vec3::ZERO);
        for pair in self.entries.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let along = b.position - a.position;
            let t = if along.length_squared() > 0.0 {
                ((to - a.position).dot(along) / along.length_squared()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let point = a.position + along * t;
            let gap = point.distance_squared(to);
            if gap < best.0 {
                best = (gap, a.distance + (b.distance - a.distance) * t, point);
            }
        }
        let sample = self.sample(best.1)?;
        Some((best.1, sample.position))
    }

    pub fn polyline(&self, spacing: f32) -> Vec<Vec3> {
        let length = self.length();
        let count = ((length / spacing.max(1.0e-3)).ceil() as usize).clamp(1, 100_000);
        (0..=count)
            .filter_map(|step| self.sample(length * step as f32 / count as f32))
            .map(|sample| sample.position)
            .collect()
    }

    pub fn samples(&self, spacing: f32) -> Vec<CurveSample> {
        let length = self.length();
        let count = ((length / spacing.max(1.0e-3)).round() as usize).clamp(1, 100_000);
        let last = if self.curve.closed { count - 1 } else { count };
        (0..=last)
            .filter_map(|step| self.sample(length * step as f32 / count as f32))
            .collect()
    }
}

fn first_normal(tangent: Vec3) -> Vec3 {
    let up = if tangent.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    (up - tangent * up.dot(tangent)).normalize_or(Vec3::Y)
}

fn reflect_frame(x0: Vec3, t0: Vec3, r0: Vec3, x1: Vec3, t1: Vec3) -> Vec3 {
    let v1 = x1 - x0;
    let c1 = v1.dot(v1);
    if c1 < 1.0e-12 {
        return r0;
    }
    let r_left = r0 - v1 * (2.0 / c1 * v1.dot(r0));
    let t_left = t0 - v1 * (2.0 / c1 * v1.dot(t0));
    let v2 = t1 - t_left;
    let c2 = v2.dot(v2);
    let normal = if c2 < 1.0e-12 {
        r_left
    } else {
        r_left - v2 * (2.0 / c2 * v2.dot(r_left))
    };
    (normal - t1 * normal.dot(t1)).normalize_or(first_normal(t1))
}

fn signed_angle(from: Vec3, to: Vec3, axis: Vec3) -> f32 {
    let cross = from.cross(to);
    cross.dot(axis).atan2(from.dot(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: CurveKind) -> Curve {
        let mut curve = Curve::new(
            kind,
            false,
            vec![
                CurvePoint::at(Vec3::ZERO),
                CurvePoint::at(Vec3::new(10.0, 0.0, 0.0)),
            ],
        );
        curve.smooth_handles();
        curve
    }

    fn circle(points: usize, radius: f32, kind: CurveKind) -> Curve {
        let mut curve = Curve::new(
            kind,
            true,
            (0..points)
                .map(|i| {
                    let angle = i as f32 / points as f32 * std::f32::consts::TAU;
                    CurvePoint::at(Vec3::new(angle.cos() * radius, 0.0, angle.sin() * radius))
                })
                .collect(),
        );
        curve.smooth_handles();
        curve
    }

    #[test]
    fn straight_curve_is_sampled_by_distance() {
        for kind in [CurveKind::CatmullRom, CurveKind::Bezier] {
            let table = line(kind).table();
            assert!(
                (table.length() - 10.0).abs() < 1.0e-3,
                "{kind:?}: {}",
                table.length()
            );
            let sample = table.sample(2.5).unwrap();
            assert!(
                sample.position.distance(Vec3::new(2.5, 0.0, 0.0)) < 1.0e-2,
                "{kind:?}: {}",
                sample.position
            );
            assert!(sample.tangent.distance(Vec3::X) < 1.0e-4);
            assert!(
                sample.normal.distance(Vec3::Y) < 1.0e-4,
                "level, so up is up"
            );
            assert_eq!(
                table.sample(99.0).unwrap().position,
                Vec3::new(10.0, 0.0, 0.0),
                "clamped at the end"
            );
        }
    }

    #[test]
    fn circle_length_matches_circumference() {
        let table = circle(8, 5.0, CurveKind::CatmullRom).table();
        let circumference = std::f32::consts::TAU * 5.0;
        assert!(
            (table.length() - circumference).abs() / circumference < 0.01,
            "{}",
            table.length()
        );
        let start = table.sample(0.0).unwrap().position;
        assert!(
            table
                .sample(table.length())
                .unwrap()
                .position
                .distance(start)
                < 1.0e-3,
            "it closes"
        );
        let past = table.sample(table.length() + 1.0).unwrap().position;
        assert!(
            past.distance(table.sample(1.0).unwrap().position) < 1.0e-3,
            "and wraps"
        );
        for step in 0..32 {
            let at = table.sample(table.length() * step as f32 / 32.0).unwrap();
            assert!(
                (at.position.length() - 5.0).abs() < 0.1,
                "on the circle: {}",
                at.position
            );
        }
    }

    #[test]
    fn catmull_rom_passes_through_points() {
        let points = [
            Vec3::ZERO,
            Vec3::new(4.0, 2.0, 0.0),
            Vec3::new(8.0, 0.0, 3.0),
            Vec3::new(12.0, 5.0, 3.0),
        ];
        let curve = Curve::new(
            CurveKind::CatmullRom,
            false,
            points.iter().copied().map(CurvePoint::at).collect(),
        );
        let table = curve.table();
        for point in points {
            let (_, nearest) = table.nearest(point).unwrap();
            assert!(nearest.distance(point) < 1.0e-3, "{point} vs {nearest}");
        }
    }

    #[test]
    fn bezier_handles_shape_span() {
        let mut curve = line(CurveKind::Bezier);
        curve.points[0].handle_out = Vec3::new(0.0, 8.0, 0.0);
        curve.points[1].handle_in = Vec3::new(0.0, 8.0, 0.0);
        let middle = curve.table();
        let top = middle.sample(middle.length() / 2.0).unwrap().position;
        assert!(
            (top.y - 6.0).abs() < 0.05 && (top.x - 5.0).abs() < 0.05,
            "{top}"
        );
    }

    #[test]
    fn frame_does_not_twist_on_flat_curve() {
        let table = circle(6, 10.0, CurveKind::CatmullRom).table();
        for step in 0..40 {
            let at = table.sample(table.length() * step as f32 / 40.0).unwrap();
            assert!(
                at.normal.distance(Vec3::Y) < 1.0e-3,
                "a flat ring stays upright: {}",
                at.normal
            );
            assert!(at.tangent.dot(at.normal).abs() < 1.0e-4);
        }
    }

    #[test]
    fn roll_rotates_frame_and_interpolates_scale_and_data() {
        let mut curve = line(CurveKind::CatmullRom);
        curve.points[1].roll = 90.0;
        curve.points[1].scale = 3.0;
        curve.points[1].data = 10.0;
        let table = curve.table();
        let end = table.sample(10.0).unwrap();
        assert!(
            end.normal.distance(Vec3::Z) < 1.0e-3 || end.normal.distance(-Vec3::Z) < 1.0e-3,
            "{}",
            end.normal
        );
        let half = table.sample(5.0).unwrap();
        assert!(
            (half.scale - 2.0).abs() < 0.05 && (half.data - 5.0).abs() < 0.3,
            "{} {}",
            half.scale,
            half.data
        );
        assert!((half.roll - 45.0).abs() < 2.0);
    }

    #[test]
    fn rotation_faces_along_curve() {
        let table = line(CurveKind::CatmullRom).table();
        let at = table.sample(3.0).unwrap();
        let forward = at.rotation() * Vec3::NEG_Z;
        let up = at.rotation() * Vec3::Y;
        assert!(
            forward.distance(Vec3::X) < 1.0e-4 && up.distance(Vec3::Y) < 1.0e-4,
            "{forward} {up}"
        );
        assert!(at.right().distance(Vec3::Z) < 1.0e-4);
    }

    #[test]
    fn nearest_returns_distance_along_curve() {
        let table = line(CurveKind::CatmullRom).table();
        let (distance, point) = table.nearest(Vec3::new(7.0, 3.0, -2.0)).unwrap();
        assert!(
            (distance - 7.0).abs() < 1.0e-2 && point.distance(Vec3::new(7.0, 0.0, 0.0)) < 1.0e-2
        );
        assert!(
            Curve::default().table().sample(0.0).is_none(),
            "no points, no samples"
        );
    }

    #[test]
    fn samples_are_evenly_spaced() {
        let table = line(CurveKind::CatmullRom).table();
        let samples = table.samples(2.0);
        assert_eq!(samples.len(), 6, "0, 2, …, 10");
        assert!((samples[3].distance - 6.0).abs() < 1.0e-4);
        let ring = circle(4, 3.0, CurveKind::CatmullRom).table();
        let around = ring.samples(ring.length() / 8.0);
        assert_eq!(around.len(), 8, "a closed curve does not repeat its start");
    }

    #[test]
    fn split_keeps_bezier_shape() {
        let mut curve = Curve::new(
            CurveKind::Bezier,
            false,
            vec![
                CurvePoint {
                    handle_out: Vec3::new(0.0, 0.0, -6.0),
                    ..CurvePoint::at(Vec3::ZERO)
                },
                CurvePoint {
                    handle_in: Vec3::new(0.0, 0.0, -6.0),
                    ..CurvePoint::at(Vec3::new(10.0, 0.0, 0.0))
                },
            ],
        );
        let before = curve.table();
        assert_eq!(curve.split(0), Some(1));
        assert_eq!(curve.points.len(), 3);
        assert!(curve.points[1].position.distance(Vec3::new(5.0, 0.0, -4.5)) < 1e-4);
        let after = curve.table();
        assert!((after.length() - before.length()).abs() < 0.01);
        for step in 0..=10 {
            let t = step as f32 / 10.0;
            let probe = before.sample(before.length() * t).unwrap().position;
            let (_, near) = after.nearest(probe).unwrap();
            assert!(near.distance(probe) < 0.02, "{probe} left the curve");
        }
    }

    #[test]
    fn split_blends_point_values() {
        let mut curve = line(CurveKind::CatmullRom);
        curve.points[1].scale = 3.0;
        curve.points[1].data = 8.0;
        curve.split(0).unwrap();
        assert!(curve.points[1].position.distance(Vec3::new(5.0, 0.0, 0.0)) < 1e-4);
        assert_eq!((curve.points[1].scale, curve.points[1].data), (2.0, 4.0));
        assert_eq!(curve.split(2), None);
    }

    #[test]
    fn split_closing_span_of_loop() {
        let mut curve = circle(4, 5.0, CurveKind::Bezier);
        let length = curve.table().length();
        assert_eq!(curve.split(3), Some(4));
        assert_eq!(curve.points.len(), 5);
        assert!((curve.table().length() - length).abs() < 0.02);
    }

    #[test]
    fn extend_and_remove() {
        let mut curve = line(CurveKind::CatmullRom);
        assert_eq!(curve.extend(), 2);
        assert_eq!(curve.points[2].position, Vec3::new(20.0, 0.0, 0.0));
        assert!(curve.remove(0));
        assert_eq!(curve.points[0].position, Vec3::new(10.0, 0.0, 0.0));
        assert!(!curve.remove(0), "two points are the least");
        assert!(!curve.remove(9));
    }
}
