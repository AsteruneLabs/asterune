use super::stream::TrackSpec;
use crate::schedule::{
    EngineSystem, FRAME, HostSystem, Role, ScriptSystem, Stage, SystemTimings, frame_order,
};

pub fn category(system: EngineSystem) -> &'static str {
    use HostSystem as H;
    use ScriptSystem as S;
    match system {
        EngineSystem::World(_) => "physics",
        EngineSystem::Script(system) => match system {
            S::RefreshStats | S::ComponentDefinitions | S::TimedDestroys | S::RequestExpiry => {
                "engine"
            }
            S::Sounds | S::Videos => "audio",
            S::Animations | S::Tweens | S::CameraInterpolation => "animation",
            S::Jobs => "physics",
            S::LocalRemotes | S::SettleInvocations => "network",
            _ => "scripts",
        },
        EngineSystem::Host(system) => match system {
            H::NetworkPoll
            | H::RemoteInterpolation
            | H::ServerCommands
            | H::RemoteImpulses
            | H::ClientRemotes
            | H::ServerReplication
            | H::Broadcast
            | H::ClientReplication => "network",
            H::MotionBaseline
            | H::AuthoredMotion
            | H::WorldSubsteps
            | H::LateMotionBaseline
            | H::LateAuthoredMotion => "physics",
            H::GuiFocus => "ui",
            _ => "engine",
        },
    }
}

fn stage_id(stage: Stage) -> String {
    format!("stage.{}", stage.label())
}

fn system_id(system: EngineSystem) -> String {
    format!("sys.{}", system.label().replace(' ', "_"))
}

fn layout(role: Role) -> &'static [(Stage, Vec<usize>)] {
    use std::sync::OnceLock;
    static LAYOUTS: [OnceLock<Vec<(Stage, Vec<usize>)>>; 3] =
        [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let slot = match role {
        Role::Client => 0,
        Role::Server => 1,
        Role::Solo => 2,
    };
    LAYOUTS[slot].get_or_init(|| {
        let order: Vec<EngineSystem> = frame_order().collect();
        Stage::ALL
            .into_iter()
            .filter_map(|stage| {
                let rows: Vec<usize> = order
                    .iter()
                    .filter(|system| system.stage() == stage && role.runs(system.spec().hosts))
                    .map(|system| system.index())
                    .collect();
                (!rows.is_empty()).then_some((stage, rows))
            })
            .collect()
    })
}

pub fn tracks(role: Role) -> Vec<TrackSpec> {
    let mut tracks = vec![TrackSpec::new("update", "Update", "engine")];
    for (stage, rows) in layout(role) {
        tracks.push(TrackSpec::new(stage_id(*stage), stage.label(), "engine").under("update"));
        for &row in rows {
            let system = FRAME[row].system;
            tracks.push(
                TrackSpec::new(system_id(system), system.label(), category(system))
                    .under(stage_id(*stage)),
            );
        }
    }
    tracks
}

pub fn values(role: Role, timings: &SystemTimings, out: &mut Vec<f32>) {
    let mut by_row = [0.0f32; EngineSystem::COUNT];
    for (row, (_, ms)) in timings.rows().enumerate() {
        by_row[row] = ms;
    }
    let at = out.len();
    out.push(0.0);
    let mut update = 0.0;
    for (_, rows) in layout(role) {
        let slot = out.len();
        out.push(0.0);
        let mut total = 0.0;
        for &row in rows {
            total += by_row[row];
            out.push(by_row[row]);
        }
        out[slot] = total;
        update += total;
    }
    out[at] = update;
}
