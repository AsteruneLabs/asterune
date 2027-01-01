use std::collections::{BinaryHeap, HashMap, HashSet};

use asterune_runtime::world::navigation::NavigationBackend;
use asterune_runtime::world::{Aabb, PrimitiveCollider};
use glam::Vec3;

pub use asterune_runtime::world::navigation::{
    NavAction, NavAgent, NavArea, NavLink, NavResult, NavSnapshot, NavStatus, NavWaypoint,
};

inventory::submit! {
    NavigationBackend { find_path, first_blocked }
}

fn contains(area: &NavArea, point: Vec3) -> bool {
    let local = area.rotation.inverse() * (point - area.center);
    local.abs().cmple(area.half).all()
}

fn solid(snapshot: &NavSnapshot, collider: &PrimitiveCollider) -> bool {
    collider.object.is_none_or(|id| {
        !snapshot.ignored.contains(&id)
            && !snapshot
                .areas
                .iter()
                .any(|area| area.pass_through && area.part == id)
    })
}

const MAX_COLUMNS: i32 = 128;
const VERTICAL_REACH: f32 = 25.0;
const MAX_EXPANSIONS: usize = 400_000;
const SAME_FLOOR: f32 = 0.05;

#[derive(Clone, Copy)]
struct Node {
    col: i32,
    row: i32,
    height: f32,
    floor: Option<u64>,
}

struct Region<'a> {
    snapshot: &'a NavSnapshot,
    agent: &'a NavAgent,
    origin: Vec3,
    cell: f32,
    cols: i32,
    rows: i32,
    low: f32,
    high: f32,
    buckets: HashMap<(i32, i32), Vec<usize>>,
    columns: HashMap<(i32, i32), Vec<usize>>,
    nodes: Vec<Node>,
    min_floor_normal: f32,
}

fn fills(snapshot: &NavSnapshot, probe: &Aabb) -> bool {
    snapshot
        .ground
        .as_ref()
        .is_some_and(|ground| ground.fills(probe))
}

const BUCKET: i32 = 8;

impl<'a> Region<'a> {
    fn new(
        snapshot: &'a NavSnapshot,
        agent: &'a NavAgent,
        start: Vec3,
        finish: Vec3,
        expansion: f32,
    ) -> Self {
        let horizontal = Vec3::new(finish.x - start.x, 0.0, finish.z - start.z).length();
        let margin = (horizontal * 0.6).max(agent.radius.max(0.5) * 8.0) * expansion;
        let min = Vec3::new(
            start.x.min(finish.x) - margin,
            0.0,
            start.z.min(finish.z) - margin,
        );
        let max = Vec3::new(
            start.x.max(finish.x) + margin,
            0.0,
            start.z.max(finish.z) + margin,
        );
        let span = (max.x - min.x).max(max.z - min.z).max(agent.radius);
        let cell = (span / MAX_COLUMNS as f32).max(agent.radius.clamp(0.125, 1.0));
        let cols = (((max.x - min.x) / cell).ceil() as i32 + 1).clamp(1, MAX_COLUMNS * 2);
        let rows = (((max.z - min.z) / cell).ceil() as i32 + 1).clamp(1, MAX_COLUMNS * 2);
        let low = start.y.min(finish.y) - VERTICAL_REACH;
        let high = start.y.max(finish.y) + VERTICAL_REACH;
        let region_box = Aabb {
            min: Vec3::new(min.x - cell, low, min.z - cell),
            max: Vec3::new(
                min.x + cols as f32 * cell + cell,
                high + agent.height,
                min.z + rows as f32 * cell + cell,
            ),
        };
        let blockers: Vec<usize> = snapshot
            .colliders
            .iter()
            .enumerate()
            .filter(|(_, collider)| {
                collider.bounds.overlaps(&region_box) && solid(snapshot, collider)
            })
            .map(|(index, _)| index)
            .collect();
        let mut buckets: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        let bucket_size = cell * BUCKET as f32;
        for &index in &blockers {
            let bounds = &snapshot.colliders[index].bounds;
            let first = (
                ((bounds.min.x - agent.radius - min.x) / bucket_size).floor() as i32,
                ((bounds.min.z - agent.radius - min.z) / bucket_size).floor() as i32,
            );
            let last = (
                ((bounds.max.x + agent.radius - min.x) / bucket_size).floor() as i32,
                ((bounds.max.z + agent.radius - min.z) / bucket_size).floor() as i32,
            );
            let max_bucket = (cols / BUCKET + 1, rows / BUCKET + 1);
            for bx in first.0.max(-1)..=last.0.min(max_bucket.0) {
                for bz in first.1.max(-1)..=last.1.min(max_bucket.1) {
                    buckets.entry((bx, bz)).or_default().push(index);
                }
            }
        }
        Self {
            snapshot,
            agent,
            origin: min,
            cell,
            cols,
            rows,
            low,
            high,
            buckets,
            columns: HashMap::new(),
            nodes: Vec::new(),
            min_floor_normal: agent.max_slope.clamp(0.0, 89.9).to_radians().cos(),
        }
    }

    fn center(&self, col: i32, row: i32) -> (f32, f32) {
        (
            self.origin.x + (col as f32 + 0.5) * self.cell,
            self.origin.z + (row as f32 + 0.5) * self.cell,
        )
    }

    fn column_of(&self, point: Vec3) -> (i32, i32) {
        let col = ((point.x - self.origin.x) / self.cell).floor() as i32;
        let row = ((point.z - self.origin.z) / self.cell).floor() as i32;
        (col.clamp(0, self.cols - 1), row.clamp(0, self.rows - 1))
    }

    fn near(&self, x: f32, z: f32) -> &[usize] {
        let bucket_size = self.cell * BUCKET as f32;
        let key = (
            ((x - self.origin.x) / bucket_size).floor() as i32,
            ((z - self.origin.z) / bucket_size).floor() as i32,
        );
        self.buckets.get(&key).map_or(&[], Vec::as_slice)
    }

    fn clear(&self, x: f32, z: f32, low: f32, high: f32) -> bool {
        self.clear_between(Vec3::new(x, 0.0, z), Vec3::new(x, 0.0, z), low, high)
    }

    fn clear_between(&self, a: Vec3, b: Vec3, low: f32, high: f32) -> bool {
        if high <= low {
            return true;
        }
        let half = (self.agent.radius * 0.9).max(0.014);
        let probe = Aabb {
            min: Vec3::new(a.x.min(b.x) - half, low, a.z.min(b.z) - half),
            max: Vec3::new(a.x.max(b.x) + half, high, a.z.max(b.z) + half),
        };
        let mut seen = HashSet::new();
        [a, b].iter().all(|end| {
            self.near(end.x, end.z).iter().all(|&index| {
                !seen.insert(index) || !self.snapshot.colliders[index].overlaps_aabb(&probe)
            })
        }) && !fills(self.snapshot, &probe)
    }

    fn column(&mut self, col: i32, row: i32) -> Vec<usize> {
        if col < 0 || row < 0 || col >= self.cols || row >= self.rows {
            return Vec::new();
        }
        if let Some(nodes) = self.columns.get(&(col, row)) {
            return nodes.clone();
        }
        let (x, z) = self.center(col, row);
        let origin = Vec3::new(x, self.high + self.agent.height, z);
        let reach = origin.y - self.low;
        let mut floors: Vec<(f32, Option<u64>)> = Vec::new();
        for &index in self.near(x, z) {
            let collider = &self.snapshot.colliders[index];
            if collider.bounds.min.x > x
                || collider.bounds.max.x < x
                || collider.bounds.min.z > z
                || collider.bounds.max.z < z
            {
                continue;
            }
            for hit in collider.cast_rays_down(&[origin], reach) {
                if hit.normal.y >= self.min_floor_normal && hit.position.y >= self.low {
                    floors.push((hit.position.y, hit.object));
                }
            }
        }
        if let Some(ground) = &self.snapshot.ground {
            floors.extend(
                ground
                    .floors(x, z, self.low, origin.y)
                    .into_iter()
                    .filter(|floor| floor.normal.y >= self.min_floor_normal)
                    .map(|floor| (floor.height, Some(ground.terrain()))),
            );
        }
        floors.sort_by(|a, b| a.0.total_cmp(&b.0));
        floors.dedup_by(|a, b| (a.0 - b.0).abs() < SAME_FLOOR);
        let step = self.agent.step_height.max(0.028);
        let mut found = Vec::new();
        for (height, floor) in floors {
            if !self.clear(
                x,
                z,
                height + step.min(self.agent.height * 0.5),
                height + self.agent.height,
            ) {
                continue;
            }
            found.push(self.nodes.len());
            self.nodes.push(Node {
                col,
                row,
                height,
                floor,
            });
        }
        self.columns.insert((col, row), found.clone());
        found
    }

    fn position(&self, node: usize) -> Vec3 {
        let node = self.nodes[node];
        let (x, z) = self.center(node.col, node.row);
        Vec3::new(x, node.height, z)
    }

    fn area_cost(&self, point: Vec3, floor: Option<u64>) -> (f32, String) {
        let height = self.agent.height;
        let probes =
            [0.028, height * 0.5, (height - 0.028).max(0.028)].map(|up| point + Vec3::Y * up);
        for area in &self.snapshot.areas {
            if !area.label.is_empty() && probes.iter().any(|probe| contains(area, *probe)) {
                return (
                    self.agent.costs.get(&area.label).copied().unwrap_or(1.0),
                    area.label.clone(),
                );
            }
        }
        if let Some(material) = floor.and_then(|part| self.snapshot.materials.get(&part))
            && let Some(cost) = self.agent.costs.get(*material)
        {
            return (*cost, String::new());
        }
        (1.0, String::new())
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Open {
    f: f32,
    node: usize,
}

impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.f.total_cmp(&self.f)
    }
}

#[derive(Clone)]
struct Step {
    from: usize,
    action: NavAction,
    label: String,
}

const NEIGHBOURS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

fn nearest_node(region: &mut Region, point: Vec3, reach: f32) -> Option<usize> {
    let (col, row) = region.column_of(point);
    let mut best: Option<(f32, usize)> = None;
    for dc in -1..=1 {
        for dr in -1..=1 {
            for node in region.column(col + dc, row + dr) {
                let position = region.position(node);
                let vertical = (position.y - point.y).abs();
                if vertical > reach {
                    continue;
                }
                let distance = position.distance(point) + vertical * 2.0;
                if best.is_none_or(|(d, _)| distance < d) {
                    best = Some((distance, node));
                }
            }
        }
    }
    best.map(|(_, node)| node)
}

fn search(
    snapshot: &NavSnapshot,
    start: Vec3,
    finish: Vec3,
    agent: &NavAgent,
    expansion: f32,
) -> NavResult {
    let mut region = Region::new(snapshot, agent, start, finish, expansion);
    let reach = agent.step_height.max(1.0) + 1.0;
    let Some(start_node) = nearest_node(&mut region, start, reach) else {
        return NavResult {
            status: NavStatus::FailStartNotEmpty,
            waypoints: Vec::new(),
        };
    };
    let Some(goal_node) = nearest_node(&mut region, finish, reach) else {
        return NavResult {
            status: NavStatus::FailFinishNotEmpty,
            waypoints: Vec::new(),
        };
    };
    let goal = region.position(goal_node);
    let cheapest = agent
        .costs
        .values()
        .copied()
        .fold(1.0_f32, f32::min)
        .max(0.01);
    let heuristic =
        |point: Vec3| Vec3::new(point.x - goal.x, 0.0, point.z - goal.z).length() * cheapest;
    let mut g: HashMap<usize, f32> = HashMap::new();
    let mut came: HashMap<usize, Step> = HashMap::new();
    let mut open = BinaryHeap::new();
    g.insert(start_node, 0.0);
    open.push(Open {
        f: heuristic(region.position(start_node)),
        node: start_node,
    });
    let mut best = (region.position(start_node).distance(goal), start_node);
    let mut closed = std::collections::HashSet::new();
    let mut expansions = 0;
    let link_ends: Vec<(usize, usize, String)> = snapshot
        .links
        .iter()
        .flat_map(|link| {
            let mut ends = Vec::new();
            let from = nearest_node(&mut region, link.from, 1.0);
            let to = nearest_node(&mut region, link.to, 1.0);
            if let (Some(from), Some(to)) = (from, to) {
                ends.push((from, to, link.label.clone()));
                if link.bidirectional {
                    ends.push((to, from, link.label.clone()));
                }
            }
            ends
        })
        .collect();
    let leap = ((agent.radius * 2.0 / region.cell).ceil() as i32 + 1).clamp(1, 4);
    let offsets: Vec<(i32, i32)> = (-leap..=leap)
        .flat_map(|dc| (-leap..=leap).map(move |dr| (dc, dr)))
        .filter(|&(dc, dr)| (dc, dr) != (0, 0))
        .collect();
    let trusses: Vec<Aabb> = snapshot
        .colliders
        .iter()
        .filter(|collider| collider.climbable)
        .map(|collider| collider.bounds)
        .collect();
    while let Some(Open { node, .. }) = open.pop() {
        if !closed.insert(node) {
            continue;
        }
        expansions += 1;
        if expansions > MAX_EXPANSIONS {
            break;
        }
        let here = region.position(node);
        let distance_left = here.distance(goal);
        if distance_left < best.0 {
            best = (distance_left, node);
        }
        if node == goal_node {
            break;
        }
        let cost_here = g[&node];
        let Node {
            col, row, height, ..
        } = region.nodes[node];
        let mut edges: Vec<(usize, f32, NavAction, String)> = Vec::new();
        for (dc, dr) in offsets.iter().copied() {
            let adjacent = dc.abs() <= 1 && dr.abs() <= 1;
            for next in region.column(col + dc, row + dr) {
                let there = region.position(next);
                let rise = there.y - height;
                let horizontal = Vec3::new(there.x - here.x, 0.0, there.z - here.z).length();
                let (action, extra) = if rise.abs() <= agent.step_height {
                    if !adjacent {
                        continue;
                    }
                    (NavAction::Walk, 0.0)
                } else if rise > 0.0 && agent.can_jump && rise <= agent.jump_height {
                    (NavAction::Jump, region.cell * 2.0)
                } else if rise < 0.0 && -rise <= agent.drop_height {
                    (NavAction::Fall, region.cell)
                } else {
                    continue;
                };
                let top = here.y.max(there.y);
                if !region.clear_between(
                    here,
                    there,
                    top + agent.step_height.min(agent.height * 0.5),
                    top + agent.height,
                ) {
                    continue;
                }
                if adjacent && dc != 0 && dr != 0 {
                    let side_a = region.column(col + dc, row);
                    let side_b = region.column(col, row + dr);
                    let level = |nodes: &[usize], region: &Region| {
                        nodes.iter().any(|n| {
                            (region.nodes[*n].height - height).abs()
                                <= agent.step_height.max(rise.abs())
                        })
                    };
                    if !level(&side_a, &region) || !level(&side_b, &region) {
                        continue;
                    }
                }
                let (multiplier, label) = region.area_cost(there, region.nodes[next].floor);
                if !multiplier.is_finite() {
                    continue;
                }
                let step_cost = (horizontal + rise.abs() * 0.5) * multiplier.max(0.01) + extra;
                edges.push((next, step_cost, action, label));
            }
        }
        if agent.can_climb {
            for truss in &trusses {
                let near_truss = here.x >= truss.min.x - agent.radius - region.cell
                    && here.x <= truss.max.x + agent.radius + region.cell
                    && here.z >= truss.min.z - agent.radius - region.cell
                    && here.z <= truss.max.z + agent.radius + region.cell
                    && here.y >= truss.min.y - agent.step_height
                    && here.y < truss.max.y;
                if !near_truss {
                    continue;
                }
                for (dc, dr) in NEIGHBOURS.iter().copied().chain(std::iter::once((0, 0))) {
                    for next in region.column(col + dc, row + dr) {
                        let there = region.position(next);
                        if there.y > here.y + agent.step_height
                            && there.y <= truss.max.y + agent.step_height
                        {
                            edges.push((
                                next,
                                (there.y - here.y) * 1.5,
                                NavAction::Climb,
                                String::new(),
                            ));
                        }
                    }
                }
            }
        }
        for (from, to, label) in &link_ends {
            if *from == node {
                let (multiplier, _) = region.area_cost(region.position(*to), None);
                let multiplier = agent.costs.get(label).copied().unwrap_or(multiplier);
                if multiplier.is_finite() {
                    edges.push((
                        *to,
                        here.distance(region.position(*to)) * multiplier.max(0.01),
                        NavAction::Custom,
                        label.clone(),
                    ));
                }
            }
        }
        for (next, step_cost, action, label) in edges {
            let tentative = cost_here + step_cost;
            if g.get(&next).is_none_or(|known| tentative < *known) {
                g.insert(next, tentative);
                came.insert(
                    next,
                    Step {
                        from: node,
                        action,
                        label,
                    },
                );
                open.push(Open {
                    f: tentative + heuristic(region.position(next)),
                    node: next,
                });
            }
        }
    }
    let reached = closed.contains(&goal_node);
    let end = if reached { goal_node } else { best.1 };
    if !reached && end == start_node {
        return NavResult {
            status: NavStatus::NoPath,
            waypoints: Vec::new(),
        };
    }
    let mut chain: Vec<(usize, NavAction, String)> = vec![(end, NavAction::Walk, String::new())];
    let mut cursor = end;
    while let Some(step) = came.get(&cursor) {
        chain.push((step.from, step.action, step.label.clone()));
        cursor = step.from;
    }
    chain.reverse();
    let areas: Vec<String> = chain
        .iter()
        .map(|(node, _, _)| {
            region
                .area_cost(region.position(*node), region.nodes[*node].floor)
                .1
        })
        .collect();
    let mut waypoints: Vec<NavWaypoint> = Vec::new();
    for (index, (node, action, label)) in chain.iter().enumerate() {
        let position = region.position(*node);
        let first = index == 0;
        let last = index + 1 == chain.len();
        let keep =
            first || last || *action != NavAction::Walk || areas[index] != areas[index - 1] || {
                let previous = &chain[index - 1];
                let next = &chain[index + 1];
                let into = region.position(*node) - region.position(previous.0);
                let out = region.position(next.0) - region.position(*node);
                previous.1 != NavAction::Walk
                    || (into.normalize_or_zero() - out.normalize_or_zero()).length() > 1e-3
            };
        if keep {
            let action = if last { NavAction::Walk } else { *action };
            waypoints.push(NavWaypoint {
                position,
                action,
                label: if action == NavAction::Custom {
                    label.clone()
                } else {
                    areas[index].clone()
                },
            });
        }
    }
    if let Some(first) = waypoints.first_mut() {
        first.position = start;
    }
    if reached && let Some(last) = waypoints.last_mut() {
        last.position = finish;
    }
    if waypoints.len() == 1 && reached {
        waypoints.push(NavWaypoint {
            position: finish,
            action: NavAction::Walk,
            label: String::new(),
        });
    }
    if let Some(spacing) = agent
        .spacing
        .filter(|spacing| spacing.is_finite() && *spacing > 0.5)
    {
        let mut spaced = Vec::with_capacity(waypoints.len());
        for pair in waypoints.windows(2) {
            spaced.push(pair[0].clone());
            if pair[0].action == NavAction::Walk {
                let length = pair[0].position.distance(pair[1].position);
                let pieces = (length / spacing).ceil() as usize;
                for piece in 1..pieces {
                    spaced.push(NavWaypoint {
                        position: pair[0]
                            .position
                            .lerp(pair[1].position, piece as f32 / pieces as f32),
                        action: NavAction::Walk,
                        label: pair[0].label.clone(),
                    });
                }
            }
        }
        if let Some(last) = waypoints.last() {
            spaced.push(last.clone());
        }
        waypoints = spaced;
    }
    NavResult {
        status: if reached {
            NavStatus::Success
        } else {
            NavStatus::ClosestNoPath
        },
        waypoints,
    }
}

const EXPANSIONS: [f32; 3] = [1.0, 2.0, 4.0];
const MAX_DISTANCE: f32 = 500.0;

pub fn find_path(snapshot: &NavSnapshot, start: Vec3, finish: Vec3, agent: &NavAgent) -> NavResult {
    if !start.is_finite() || !finish.is_finite() {
        return NavResult {
            status: NavStatus::NoPath,
            waypoints: Vec::new(),
        };
    }
    if Vec3::new(finish.x - start.x, 0.0, finish.z - start.z).length() > MAX_DISTANCE {
        return NavResult {
            status: NavStatus::NoPath,
            waypoints: Vec::new(),
        };
    }
    let mut result = None;
    for (attempt, expansion) in EXPANSIONS.into_iter().enumerate() {
        let outcome = search(snapshot, start, finish, agent, expansion);
        match outcome.status {
            NavStatus::Success => return outcome,
            NavStatus::FailStartNotEmpty | NavStatus::FailFinishNotEmpty if attempt == 0 => {
                return outcome;
            }
            _ => {}
        }
        if result.is_none() || outcome.status == NavStatus::ClosestNoPath {
            result = Some(outcome);
        }
    }
    result.unwrap_or(NavResult {
        status: NavStatus::NoPath,
        waypoints: Vec::new(),
    })
}

pub fn first_blocked(
    snapshot: &NavSnapshot,
    agent: &NavAgent,
    waypoints: &[NavWaypoint],
    from: usize,
) -> Option<usize> {
    let half = (agent.radius * 0.6).max(0.014);
    for (index, pair) in waypoints.windows(2).enumerate().skip(from) {
        if pair[0].action != NavAction::Walk {
            continue;
        }
        let length = pair[0].position.distance(pair[1].position);
        let samples = ((length / half.max(0.14)).ceil() as usize).clamp(1, 256);
        for sample in 0..=samples {
            let point = pair[0]
                .position
                .lerp(pair[1].position, sample as f32 / samples as f32);
            let low = point.y + agent.step_height.min(agent.height * 0.5);
            let probe = Aabb {
                min: Vec3::new(point.x - half, low, point.z - half),
                max: Vec3::new(point.x + half, point.y + agent.height, point.z + half),
            };
            let blocked = snapshot
                .colliders
                .iter()
                .any(|collider| collider.overlaps_aabb(&probe) && solid(snapshot, collider))
                || fills(snapshot, &probe);
            if blocked {
                return Some(index + 2);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
