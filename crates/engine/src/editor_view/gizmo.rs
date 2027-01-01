use glam::{EulerRot, Quat, Vec3};

use super::scene::EditorAxis;

pub(crate) mod layout;
pub(crate) mod paint;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    pub first: f32,
    pub second: f32,
}

impl Reach {
    pub fn unlimited() -> Self {
        Self {
            first: f32::INFINITY,
            second: f32::INFINITY,
        }
    }
}

fn hold(amount: f32, limit: f32) -> f32 {
    if limit.is_finite() && amount.abs() > limit {
        limit.max(0.0) * if amount < 0.0 { -1.0 } else { 1.0 }
    } else {
        amount
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GizmoTool {
    Move,
    Rotate,
    Scale,
}

impl GizmoTool {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "Move" => Some(Self::Move),
            "Rotate" => Some(Self::Rotate),
            "Scale" => Some(Self::Scale),
            _ => None,
        }
    }

    pub fn local_axes(self, local_axes: bool) -> bool {
        local_axes || self == Self::Scale
    }

    pub fn angular(self) -> bool {
        self == Self::Rotate
    }

    pub fn default_snap(self) -> f32 {
        match self {
            Self::Move => 1.0,
            Self::Rotate => 15.0,
            Self::Scale => 0.25,
        }
    }

    pub fn handles(self) -> &'static [GizmoHandle] {
        use EditorAxis::{X, Y, Z};
        match self {
            Self::Move => &[
                GizmoHandle::Axis {
                    axis: X,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: X,
                    negative: true,
                },
                GizmoHandle::Axis {
                    axis: Y,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: Y,
                    negative: true,
                },
                GizmoHandle::Axis {
                    axis: Z,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: Z,
                    negative: true,
                },
                GizmoHandle::Plane(X),
                GizmoHandle::Plane(Y),
                GizmoHandle::Plane(Z),
                GizmoHandle::Screen,
            ],
            Self::Rotate => &[
                GizmoHandle::Axis {
                    axis: X,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: Y,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: Z,
                    negative: false,
                },
                GizmoHandle::Screen,
            ],
            Self::Scale => &[
                GizmoHandle::Axis {
                    axis: X,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: X,
                    negative: true,
                },
                GizmoHandle::Axis {
                    axis: Y,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: Y,
                    negative: true,
                },
                GizmoHandle::Axis {
                    axis: Z,
                    negative: false,
                },
                GizmoHandle::Axis {
                    axis: Z,
                    negative: true,
                },
                GizmoHandle::Plane(X),
                GizmoHandle::Plane(Y),
                GizmoHandle::Plane(Z),
                GizmoHandle::Screen,
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GizmoHandle {
    Axis { axis: EditorAxis, negative: bool },
    Plane(EditorAxis),
    Screen,
}

impl GizmoHandle {
    pub fn name(self) -> &'static str {
        match self {
            Self::Axis {
                axis: EditorAxis::X,
                negative: false,
            } => "X",
            Self::Axis {
                axis: EditorAxis::X,
                negative: true,
            } => "-X",
            Self::Axis {
                axis: EditorAxis::Y,
                negative: false,
            } => "Y",
            Self::Axis {
                axis: EditorAxis::Y,
                negative: true,
            } => "-Y",
            Self::Axis {
                axis: EditorAxis::Z,
                negative: false,
            } => "Z",
            Self::Axis {
                axis: EditorAxis::Z,
                negative: true,
            } => "-Z",
            Self::Plane(EditorAxis::X) => "YZ",
            Self::Plane(EditorAxis::Y) => "ZX",
            Self::Plane(EditorAxis::Z) => "XY",
            Self::Screen => "Screen",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "X" => Self::Axis {
                axis: EditorAxis::X,
                negative: false,
            },
            "-X" => Self::Axis {
                axis: EditorAxis::X,
                negative: true,
            },
            "Y" => Self::Axis {
                axis: EditorAxis::Y,
                negative: false,
            },
            "-Y" => Self::Axis {
                axis: EditorAxis::Y,
                negative: true,
            },
            "Z" => Self::Axis {
                axis: EditorAxis::Z,
                negative: false,
            },
            "-Z" => Self::Axis {
                axis: EditorAxis::Z,
                negative: true,
            },
            "YZ" => Self::Plane(EditorAxis::X),
            "ZX" => Self::Plane(EditorAxis::Y),
            "XY" => Self::Plane(EditorAxis::Z),
            "Screen" => Self::Screen,
            _ => return None,
        })
    }

    pub fn degrees_of_freedom(self) -> usize {
        match self {
            Self::Axis { .. } => 1,
            Self::Plane(_) | Self::Screen => 2,
        }
    }

    fn axis(self) -> Option<EditorAxis> {
        match self {
            Self::Axis { axis, .. } | Self::Plane(axis) => Some(axis),
            Self::Screen => None,
        }
    }

    fn plane_axes(axis: EditorAxis) -> (EditorAxis, EditorAxis) {
        match axis {
            EditorAxis::X => (EditorAxis::Y, EditorAxis::Z),
            EditorAxis::Y => (EditorAxis::Z, EditorAxis::X),
            EditorAxis::Z => (EditorAxis::X, EditorAxis::Y),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditorTransform {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub size: [f32; 3],
}

impl EditorTransform {
    pub(crate) fn new(position: Vec3, rotation: Quat, size: Vec3) -> Self {
        let (pitch, yaw, roll) = rotation.to_euler(EulerRot::XYZ);
        Self {
            position: position.to_array(),
            rotation: [pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()],
            size: size.to_array(),
        }
    }

    fn matches(self, other: Self) -> bool {
        let close = |left: [f32; 3], right: [f32; 3]| {
            left.iter()
                .zip(right)
                .all(|(left, right)| (left - right).abs() < 1e-4)
        };
        close(self.position, other.position)
            && close(self.rotation, other.rotation)
            && close(self.size, other.size)
    }

    fn quat(self) -> Quat {
        Quat::from_euler(
            EulerRot::XYZ,
            self.rotation[0].to_radians(),
            self.rotation[1].to_radians(),
            self.rotation[2].to_radians(),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GizmoEdit {
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 3]>,
    pub size: Option<[f32; 3]>,
    pub amount: f32,
    pub secondary: Option<f32>,
}

pub fn directions(
    handle: GizmoHandle,
    origin: EditorTransform,
    local_axes: bool,
    screen: (Vec3, Vec3),
) -> (Vec3, Option<Vec3>) {
    let rotation = origin.quat();
    match handle {
        GizmoHandle::Axis { axis, negative } => {
            let direction = oriented_axis(axis, rotation, local_axes);
            (if negative { -direction } else { direction }, None)
        }
        GizmoHandle::Plane(normal) => {
            let (u, v) = GizmoHandle::plane_axes(normal);
            (
                oriented_axis(u, rotation, local_axes),
                Some(oriented_axis(v, rotation, local_axes)),
            )
        }
        GizmoHandle::Screen => (screen.0, Some(screen.1)),
    }
}

pub fn rotation_axis(
    handle: GizmoHandle,
    origin: EditorTransform,
    local_axes: bool,
    view: Vec3,
) -> Vec3 {
    match handle.axis() {
        Some(axis) => oriented_axis(axis, origin.quat(), local_axes),
        None => view.normalize_or(Vec3::Y),
    }
}

pub fn apply(
    tool: GizmoTool,
    handle: GizmoHandle,
    local_axes: bool,
    snap: f32,
    origin: EditorTransform,
    amount: f32,
    secondary: f32,
    screen: (Vec3, Vec3),
    reach: Reach,
) -> GizmoEdit {
    let local_axes = tool.local_axes(local_axes);
    let rotation = origin.quat();
    match tool {
        GizmoTool::Move => {
            let (first, second) = directions(handle, origin, local_axes, screen);
            let start = Vec3::from_array(origin.position);
            let extent = |direction: Vec3| support(direction, rotation, origin.size);
            let amount = hold(
                snap_along(start, first, extent(first), amount, snap),
                reach.first,
            );
            let secondary = second.map_or(0.0, |second| {
                hold(
                    snap_along(start, second, extent(second), secondary, snap),
                    reach.second,
                )
            });
            let mut moved = start + first * amount;
            if let Some(second) = second {
                moved += second * secondary;
            }
            GizmoEdit {
                position: Some(moved.to_array()),
                amount,
                secondary: second.map(|_| secondary),
                ..Default::default()
            }
        }
        GizmoTool::Rotate => {
            let amount = snap_to(amount, snap);
            let world_axis = rotation_axis(handle, origin, local_axes, screen_normal(screen));
            let turn = Quat::from_axis_angle(
                if local_axes && handle.axis().is_some() {
                    axis_vector(handle.axis().expect("checked"))
                } else {
                    world_axis
                },
                amount.to_radians(),
            );
            let turned = if local_axes && handle.axis().is_some() {
                rotation * turn
            } else {
                turn * rotation
            };
            let (pitch, yaw, roll) = turned.to_euler(EulerRot::XYZ);
            GizmoEdit {
                rotation: Some([pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()]),
                amount,
                ..Default::default()
            }
        }
        GizmoTool::Scale => {
            let mut size = Vec3::from_array(origin.size);
            let mut position = Vec3::from_array(origin.position);
            let applied;
            let mut applied_secondary = 0.0;
            let mut grow = |axis: EditorAxis, direction: Vec3, by: f32, limit: f32| -> f32 {
                let index = axis.index();
                let before = size[index];
                let after = snap_to_at_least(before + by, snap, MINIMUM_EXTENT);
                let after = if after > before {
                    before + hold(after - before, limit)
                } else {
                    after
                };
                size[index] = after;
                position += direction * (after - before) * 0.5;
                after - before
            };
            match handle {
                GizmoHandle::Axis { axis, negative } => {
                    let direction = oriented_axis(axis, rotation, local_axes);
                    let direction = if negative { -direction } else { direction };
                    applied = grow(axis, direction, amount, reach.first);
                }
                GizmoHandle::Plane(normal) => {
                    let (u, v) = GizmoHandle::plane_axes(normal);
                    applied = grow(
                        u,
                        oriented_axis(u, rotation, local_axes),
                        amount,
                        reach.first,
                    );
                    applied_secondary = grow(
                        v,
                        oriented_axis(v, rotation, local_axes),
                        secondary,
                        reach.second,
                    );
                }
                GizmoHandle::Screen => {
                    let longest = size.max_element().max(1e-4);
                    let grown = snap_to_at_least(longest + amount, snap, MINIMUM_EXTENT);
                    let grown = if grown > longest {
                        longest + hold(grown - longest, reach.first)
                    } else {
                        grown
                    };
                    applied = grown - longest;
                    size = (size * (grown / longest)).max(Vec3::splat(MINIMUM_EXTENT));
                }
            }
            let amount = applied;
            let secondary = applied_secondary;
            GizmoEdit {
                position: (position != Vec3::from_array(origin.position))
                    .then(|| position.to_array()),
                size: Some(size.to_array()),
                amount,
                secondary: (handle.degrees_of_freedom() == 2).then_some(secondary),
                ..Default::default()
            }
        }
    }
}

const MINIMUM_EXTENT: f32 = asterune_game_core::world::MIN_SIZE;

#[derive(Clone, Copy, Debug)]
pub struct PartTransform {
    pub id: u64,
    pub transform: EditorTransform,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PartEdit {
    pub id: u64,
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 3]>,
    pub size: Option<[f32; 3]>,
}

pub fn distribute(
    origin: EditorTransform,
    edit: &GizmoEdit,
    parts: &[PartTransform],
) -> Vec<PartEdit> {
    let pivot = Vec3::from_array(origin.position);
    if parts.len() == 1 && parts[0].transform.matches(origin) {
        return vec![PartEdit {
            id: parts[0].id,
            position: edit.position,
            rotation: edit.rotation,
            size: edit.size,
        }];
    }
    let turn = edit
        .rotation
        .map(|rotation| EditorTransform { rotation, ..origin }.quat() * origin.quat().inverse());
    let shift = edit
        .position
        .map(|position| Vec3::from_array(position) - pivot);
    let ratio = edit.size.map(|size| {
        let before = Vec3::from_array(origin.size);
        let after = Vec3::from_array(size);
        Vec3::new(
            axis_ratio(after.x, before.x),
            axis_ratio(after.y, before.y),
            axis_ratio(after.z, before.z),
        )
    });
    parts
        .iter()
        .map(|part| {
            let mut result = PartEdit {
                id: part.id,
                ..Default::default()
            };
            let mut position = Vec3::from_array(part.transform.position);
            if let Some(turn) = turn {
                position = pivot + turn * (position - pivot);
                let turned = turn * part.transform.quat();
                let (pitch, yaw, roll) = turned.to_euler(EulerRot::XYZ);
                result.rotation = Some([pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()]);
            }
            if let Some(ratio) = ratio {
                position = pivot + (position - pivot) * ratio;
                let rotation = part.transform.quat();
                let size = Vec3::from_array(part.transform.size);
                let scaled = Vec3::new(
                    size.x * along_ratio(rotation * Vec3::X, ratio),
                    size.y * along_ratio(rotation * Vec3::Y, ratio),
                    size.z * along_ratio(rotation * Vec3::Z, ratio),
                );
                result.size = Some(scaled.max(Vec3::splat(MINIMUM_EXTENT)).to_array());
            }
            if let Some(shift) = shift {
                position += shift;
            }
            if turn.is_some() || ratio.is_some() || shift.is_some() {
                result.position = Some(position.to_array());
            }
            result
        })
        .collect()
}

fn axis_ratio(after: f32, before: f32) -> f32 {
    if before.abs() < 1e-4 {
        1.0
    } else {
        after / before
    }
}

fn along_ratio(direction: Vec3, ratio: Vec3) -> f32 {
    let weights = direction.abs();
    let total = weights.x + weights.y + weights.z;
    if total < 1e-4 {
        return 1.0;
    }
    (weights.x * ratio.x + weights.y * ratio.y + weights.z * ratio.z) / total
}

pub fn snap_to(value: f32, step: f32) -> f32 {
    if step <= 0.0 {
        value
    } else {
        (value / step).round() * step
    }
}

fn snap_to_at_least(value: f32, step: f32, minimum: f32) -> f32 {
    let snapped = snap_to(value, step);
    if snapped >= minimum {
        return snapped;
    }
    if step > 0.0 && step >= minimum {
        return step;
    }
    value.max(minimum)
}

fn snap_along(start: Vec3, direction: Vec3, extent: f32, travel: f32, step: f32) -> f32 {
    if step <= 0.0 {
        return travel;
    }
    let along = start.dot(direction) - extent;
    snap_to(along + travel, step) - along
}

pub fn rest_on_surface(surface: Vec3, normal: Vec3, size: Vec3, snap: f32, offset: Vec3) -> Vec3 {
    let normal = if normal.length_squared() > 1e-8 {
        normal.normalize()
    } else {
        Vec3::Y
    };
    let lift = support(normal, Quat::IDENTITY, size.to_array());
    let along_surface = offset - normal * offset.dot(normal);
    let mut centre = surface + along_surface + normal * lift;
    if snap > 0.0 {
        let half = size.abs() * 0.5;
        for axis in 0..3 {
            centre[axis] = snap_to(centre[axis] - half[axis], snap) + half[axis];
        }
        centre += normal * ((surface - centre).dot(normal) + lift);
    }
    centre
}

pub fn transform_aabb(transform: EditorTransform) -> (Vec3, Vec3) {
    let centre = Vec3::from_array(transform.position);
    let rotation = transform.quat();
    let half = Vec3::new(
        support(Vec3::X, rotation, transform.size),
        support(Vec3::Y, rotation, transform.size),
        support(Vec3::Z, rotation, transform.size),
    );
    (centre - half, centre + half)
}

pub fn support(direction: Vec3, rotation: Quat, size: [f32; 3]) -> f32 {
    let size = Vec3::from_array(size).abs() * 0.5;
    (rotation * Vec3::X).dot(direction).abs() * size.x
        + (rotation * Vec3::Y).dot(direction).abs() * size.y
        + (rotation * Vec3::Z).dot(direction).abs() * size.z
}

fn screen_normal((right, up): (Vec3, Vec3)) -> Vec3 {
    right.cross(up).normalize_or(Vec3::NEG_Z)
}

fn axis_vector(axis: EditorAxis) -> Vec3 {
    match axis {
        EditorAxis::X => Vec3::X,
        EditorAxis::Y => Vec3::Y,
        EditorAxis::Z => Vec3::Z,
    }
}

fn oriented_axis(axis: EditorAxis, rotation: Quat, local_axes: bool) -> Vec3 {
    let axis = axis_vector(axis);
    if local_axes {
        (rotation * axis).normalize_or(axis)
    } else {
        axis
    }
}

#[cfg(test)]
mod tests;
