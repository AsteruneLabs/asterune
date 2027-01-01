use std::collections::{BTreeMap, HashMap};

use super::runtime::{SystemEntry, Target};
use crate::instance::{ClassId, InstanceArena, InstanceId};
use crate::system_phase::SystemPhase;

#[derive(Debug, Default)]
pub(crate) struct Schedule {
    pub(crate) phases: [Vec<InstanceId>; 7],
    pub(crate) position: HashMap<InstanceId, (SystemPhase, u32)>,
    reach: [Vec<Vec<bool>>; 7],
    pub(crate) stopped: BTreeMap<InstanceId, String>,
}

impl Schedule {
    pub(crate) fn is_empty(&self) -> bool {
        self.position.is_empty() && self.stopped.is_empty()
    }

    pub(crate) fn ordered(&self, phase: SystemPhase, a: InstanceId, b: InstanceId) -> bool {
        let (Some(&(pa, ia)), Some(&(pb, ib))) = (self.position.get(&a), self.position.get(&b))
        else {
            return false;
        };
        if pa != phase || pb != phase {
            return false;
        }
        let reach = &self.reach[phase.index()];
        reach[ia as usize][ib as usize] || reach[ib as usize][ia as usize]
    }
}

pub(crate) fn tree_key(arena: &InstanceArena, id: InstanceId) -> Vec<u32> {
    let mut key = Vec::new();
    let mut cursor = id;
    while let Some(parent) = arena.get(cursor).and_then(|node| node.parent) {
        let index = arena
            .child_ids(parent)
            .iter()
            .position(|child| *child == cursor)
            .unwrap_or(usize::MAX);
        key.push(index as u32);
        cursor = parent;
    }
    key.reverse();
    key
}

fn path(arena: &InstanceArena, id: InstanceId) -> String {
    arena
        .full_name(id)
        .unwrap_or_else(|| format!("a destroyed instance (#{id})"))
}

pub(crate) struct Said {
    pub(crate) error: bool,
    pub(crate) text: String,
}

pub(crate) fn build(
    entries: &BTreeMap<InstanceId, SystemEntry>,
    arena: &InstanceArena,
    runs: impl Fn(&SystemEntry) -> Result<(), String>,
) -> (Schedule, Vec<Said>) {
    let mut schedule = Schedule::default();
    let mut said = Vec::new();

    let mut candidates: Vec<(Vec<u32>, &SystemEntry)> = Vec::new();
    for entry in entries.values() {
        match runs(entry) {
            Ok(()) => candidates.push((tree_key(arena, entry.id), entry)),
            Err(reason) => {
                schedule.stopped.insert(entry.id, reason);
            }
        }
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    let systems: Vec<&SystemEntry> = candidates.into_iter().map(|(_, entry)| entry).collect();
    let index: HashMap<InstanceId, usize> = systems
        .iter()
        .enumerate()
        .map(|(position, entry)| (entry.id, position))
        .collect();
    let mut sets: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (position, entry) in systems.iter().enumerate() {
        for set in &entry.sets {
            sets.entry(set.as_str()).or_default().push(position);
        }
    }

    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); systems.len()];
    for (position, entry) in systems.iter().enumerate() {
        let me = path(arena, entry.id);
        for (option, targets, first) in [
            ("after", &entry.after, true),
            ("before", &entry.before, false),
        ] {
            for target in targets {
                let others: Vec<usize> = match target {
                    Target::System(id) => match index.get(id) {
                        Some(&other) => vec![other],
                        None => {
                            let why = match arena.get(*id) {
                                None => "which no longer exists".to_owned(),
                                Some(node) if node.class != ClassId::System => {
                                    format!("which is a {}, not a System", node.class.name())
                                }
                                Some(_) => "which is not running here (it is disabled, sits \
                                            where no System runs, or failed to start)"
                                    .to_owned(),
                            };
                            said.push(Said {
                                error: false,
                                text: format!(
                                    "{me} lists {} in `{option}`, {why}. That ordering is \
                                     ignored: list a running System, or a set name",
                                    path(arena, *id)
                                ),
                            });
                            continue;
                        }
                    },
                    Target::Set(name) => match sets.get(name.as_str()) {
                        Some(members) => members.clone(),
                        None => {
                            said.push(Said {
                                error: false,
                                text: format!(
                                    "{me} lists the set \"{name}\" in `{option}`, and no running \
                                     System is in it. That ordering is ignored: give a System \
                                     sets = {{ \"{name}\" }}, or check the spelling"
                                ),
                            });
                            continue;
                        }
                    },
                };
                for other in others {
                    if other == position {
                        continue;
                    }
                    let theirs = systems[other];
                    if theirs.phase != entry.phase {
                        said.push(Said {
                            error: false,
                            text: format!(
                                "{me} ({}) lists {} ({}) in `{option}`: Systems in different \
                                 phases are already ordered by their phases, so that edge is \
                                 ignored. Put both in one phase to order them",
                                entry.phase.name(),
                                path(arena, theirs.id),
                                theirs.phase.name()
                            ),
                        });
                        continue;
                    }
                    let (from, to) = if first {
                        (other, position)
                    } else {
                        (position, other)
                    };
                    if !edges[from].contains(&to) {
                        edges[from].push(to);
                    }
                }
            }
        }
    }

    let mut stopped = vec![false; systems.len()];
    for component in strongly_connected(&edges) {
        if component.len() < 2 {
            continue;
        }
        let cycle = cycle_through(&edges, &component);
        let names: Vec<String> = cycle
            .iter()
            .chain(cycle.first())
            .map(|&position| path(arena, systems[position].id))
            .collect();
        let text = format!(
            "these Systems each wait for another, so none of them can run first: {}. They are \
             stopped until the cycle is broken: remove one of their after/before entries",
            names.join(" → ")
        );
        said.push(Said {
            error: true,
            text: text.clone(),
        });
        for &position in &component {
            stopped[position] = true;
            schedule.stopped.insert(
                systems[position].id,
                format!("in a cycle: {}", names.join(" → ")),
            );
        }
    }

    let mut waiting = vec![0usize; systems.len()];
    for (from, successors) in edges.iter().enumerate() {
        if stopped[from] {
            continue;
        }
        for &to in successors {
            waiting[to] += 1;
        }
    }
    let mut placed = stopped.clone();
    while let Some(next) = (0..systems.len()).find(|&at| !placed[at] && waiting[at] == 0) {
        placed[next] = true;
        let phase = systems[next].phase;
        let list = &mut schedule.phases[phase.index()];
        schedule
            .position
            .insert(systems[next].id, (phase, list.len() as u32));
        list.push(systems[next].id);
        for &to in &edges[next] {
            waiting[to] -= 1;
        }
    }

    for phase in SystemPhase::ALL {
        let order = &schedule.phases[phase.index()];
        let count = order.len();
        let mut reach = vec![vec![false; count]; count];
        for (from_position, from_id) in order.iter().enumerate() {
            let mut stack = vec![index[from_id]];
            while let Some(at) = stack.pop() {
                for &to in &edges[at] {
                    if let Some(&(_, to_position)) = schedule.position.get(&systems[to].id)
                        && !reach[from_position][to_position as usize]
                    {
                        reach[from_position][to_position as usize] = true;
                        stack.push(to);
                    }
                }
            }
        }
        schedule.reach[phase.index()] = reach;
    }
    (schedule, said)
}

fn strongly_connected(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let count = edges.len();
    let mut index = vec![usize::MAX; count];
    let mut low = vec![0; count];
    let mut on_stack = vec![false; count];
    let mut stack = Vec::new();
    let mut next = 0;
    let mut components = Vec::new();
    for root in 0..count {
        if index[root] != usize::MAX {
            continue;
        }
        let mut work = vec![(root, 0usize)];
        while let Some(&(node, child)) = work.last() {
            if child == 0 && index[node] == usize::MAX {
                index[node] = next;
                low[node] = next;
                next += 1;
                stack.push(node);
                on_stack[node] = true;
            }
            if let Some(&to) = edges[node].get(child) {
                work.last_mut().expect("just read").1 += 1;
                if index[to] == usize::MAX {
                    work.push((to, 0));
                } else if on_stack[to] {
                    low[node] = low[node].min(index[to]);
                }
                continue;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] == index[node] {
                let mut component = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                component.sort_unstable();
                components.push(component);
            }
        }
    }
    components
}

fn cycle_through(edges: &[Vec<usize>], component: &[usize]) -> Vec<usize> {
    let start = component[0];
    let mut came_from: HashMap<usize, usize> = HashMap::new();
    let mut queue = std::collections::VecDeque::from([start]);
    while let Some(at) = queue.pop_front() {
        for &to in &edges[at] {
            if !component.contains(&to) {
                continue;
            }
            if to == start {
                let mut cycle = vec![at];
                let mut cursor = at;
                while cursor != start {
                    cursor = came_from[&cursor];
                    cycle.push(cursor);
                }
                cycle.reverse();
                return cycle;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = came_from.entry(to) {
                slot.insert(at);
                queue.push_back(to);
            }
        }
    }
    component.to_vec()
}
