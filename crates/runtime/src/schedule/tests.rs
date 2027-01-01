use super::*;

#[test]
fn systems_declared_once() {
    for (row, spec) in FRAME.iter().enumerate() {
        assert_eq!(
            spec.system.index(),
            row,
            "{:?} is declared twice",
            spec.system
        );
    }
    let mut labels: Vec<&str> = FRAME.iter().map(|spec| spec.label).collect();
    labels.sort_unstable();
    labels.dedup();
    assert_eq!(labels.len(), FRAME.len(), "two systems share a label");
}

#[test]
fn frame_order_respects_dependencies() {
    let order: Vec<EngineSystem> = frame_order().collect();
    assert_eq!(order.len(), FRAME.len());
    let position = |system: EngineSystem| order.iter().position(|&s| s == system).unwrap();
    for spec in FRAME {
        for &before in spec.after {
            assert!(
                position(before) < position(spec.system),
                "{:?} must run before {:?}",
                before,
                spec.system
            );
        }
    }
}

#[test]
fn stages_run_in_order() {
    let stages: Vec<Stage> = frame_order().map(EngineSystem::stage).collect();
    assert!(
        stages.windows(2).all(|pair| pair[0] <= pair[1]),
        "{stages:?}"
    );
    for stage in Stage::ALL {
        assert!(stages.contains(&stage), "{stage:?} is empty");
    }
}

#[test]
fn cycle_rejected() {
    const CYCLE: &[SystemSpec] = &[
        SystemSpec {
            system: EngineSystem::Script(ScriptSystem::Tweens),
            stage: Stage::Animation,
            after: &[EngineSystem::Script(ScriptSystem::Animations)],
            hosts: Hosts::BOTH,
            label: "",
            touches: &[],
        },
        SystemSpec {
            system: EngineSystem::Script(ScriptSystem::Animations),
            stage: Stage::Animation,
            after: &[EngineSystem::Script(ScriptSystem::Tweens)],
            hosts: Hosts::BOTH,
            label: "",
            touches: &[],
        },
    ];
    assert!(sort(CYCLE).is_err());
}

#[test]
fn schedule_has_no_ambiguities() {
    let rows = FRAME.len();
    let mut reach = vec![vec![false; rows]; rows];
    for (row, spec) in FRAME.iter().enumerate() {
        for &before in spec.after {
            reach[row][before.index()] = true;
        }
    }
    for via in 0..rows {
        for from in 0..rows {
            if reach[from][via] {
                for to in 0..rows {
                    if reach[via][to] {
                        reach[from][to] = true;
                    }
                }
            }
        }
    }
    let writes = |spec: &SystemSpec| -> Vec<Data> {
        spec.touches
            .iter()
            .filter_map(|access| match access {
                Write(data) => Some(*data),
                Read(_) => None,
            })
            .collect()
    };
    let share_a_host = |a: Hosts, b: Hosts| (a.client && b.client) || (a.server && b.server);
    let mut ambiguous = Vec::new();
    for a in 0..rows {
        for b in (a + 1)..rows {
            let (left, right) = (&FRAME[a], &FRAME[b]);
            if left.stage != right.stage || !share_a_host(left.hosts, right.hosts) {
                continue;
            }
            let both: Vec<Data> = writes(left)
                .into_iter()
                .filter(|data| writes(right).contains(data))
                .collect();
            if !both.is_empty() && !reach[a][b] && !reach[b][a] {
                ambiguous.push(format!(
                    "{} and {} both write {both:?} in {:?}",
                    left.label, right.label, left.stage
                ));
            }
        }
    }
    assert!(ambiguous.is_empty(), "{ambiguous:#?}");
}

#[test]
fn role_runs_matching_hosts() {
    assert!(Role::Client.runs(Hosts::CLIENT) && !Role::Client.runs(Hosts::SERVER));
    assert!(Role::Server.runs(Hosts::SERVER) && !Role::Server.runs(Hosts::CLIENT));
    assert!(Role::Solo.runs(Hosts::CLIENT) && Role::Solo.runs(Hosts::SERVER));
    for role in [Role::Client, Role::Server, Role::Solo] {
        assert!(role.runs(Hosts::BOTH));
    }
}
