use asterune_platform::time::{Duration, Instant};

use asterune_game_core::baked_lighting::{
    BAKE_STATE_BAKED, BAKE_STATE_BAKING, BAKE_STATE_NOT_BAKED, BAKE_STATE_STALE,
};
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::{
    HostBridge, LightingBakeEvent, LightingBakePace, LightingBakeTicket, LightingStatus,
};

use super::document_view::DocumentView;
use crate::render::{self, BakeOutcome, Gfx};

const FOREGROUND_FRAME: Duration = Duration::from_millis(34);
const BACKGROUND_FRAME: Duration = Duration::from_millis(20);
const UNWATCHED_FRAME: Duration = Duration::from_millis(400);

const STATUS_INTERVAL: Duration = Duration::from_millis(400);

const INTERACTIVE_STRETCH: f64 = 1.25;

#[derive(Default)]
pub(super) struct LightingBaker {
    ticket: Option<LightingBakeTicket>,
    pace_budget: Option<Duration>,
    applied: Option<Duration>,
    display_frame: Option<Duration>,
    interacting: bool,
    reported: Vec<LightingStatus>,
    measured: Option<(u64, Instant)>,
    last_progress: f32,
}

impl LightingBaker {
    pub(super) fn set_interaction(&mut self, interacting: bool, display_frame: Option<Duration>) {
        self.interacting = interacting;
        self.display_frame = display_frame;
    }

    fn apply_budget(&mut self, gfx: &mut Gfx) {
        let Some(pace) = self.pace_budget else {
            return;
        };
        let budget = match self.display_frame {
            Some(frame) if self.interacting => pace.min(frame.mul_f64(INTERACTIVE_STRETCH)),
            _ => pace,
        };
        if self.applied != Some(budget) {
            self.applied = Some(budget);
            gfx.set_bake_frame_budget(budget);
        }
    }

    pub(super) fn step(&mut self, gfx: &mut Gfx, document: &DocumentView, host: &dyn HostBridge) {
        if self.ticket.is_none()
            && gfx.bake_progress().is_none()
            && let Some(ticket) = host.take_lighting_bake()
        {
            self.start(gfx, document, ticket);
        }
        if self.ticket.is_some() {
            self.apply_budget(gfx);
        }
        if let Some(ticket) = &self.ticket {
            if ticket.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                gfx.cancel_bake();
            }
            if let Some(progress) = gfx.bake_progress()
                && (progress.fraction - self.last_progress).abs() > 0.002
            {
                self.last_progress = progress.fraction;
                let _ = ticket.events.send(LightingBakeEvent::Progress {
                    fraction: progress.fraction,
                    stage: match &progress.scenario {
                        Some(scenario) => format!("{scenario}: {}", progress.stage.describe()),
                        None => progress.stage.describe(),
                    },
                    target: progress.target,
                    targets: progress.targets,
                });
            }
            if let Some(outcome) = gfx.take_bake_outcome() {
                let event = match outcome {
                    BakeOutcome::Finished(outputs) => LightingBakeEvent::Finished(
                        outputs
                            .into_iter()
                            .map(|output| (output.id, output.bytes, output.bake))
                            .collect(),
                    ),
                    BakeOutcome::Cancelled => LightingBakeEvent::Cancelled,
                    BakeOutcome::Failed(error) => LightingBakeEvent::Failed(error),
                };
                let _ = ticket.events.send(event);
                self.ticket = None;
                self.pace_budget = None;
                self.applied = None;
                self.measured = None;
            }
        }
        self.report(gfx, document, host);
    }

    fn start(&mut self, gfx: &mut Gfx, document: &DocumentView, ticket: LightingBakeTicket) {
        let Some(world) = document.scene().world() else {
            let _ = ticket.events.send(LightingBakeEvent::Failed(
                "The place is still loading.".into(),
            ));
            return;
        };
        let request = render::bake_request(world, ticket.only.as_deref(), ticket.quality);
        if request.targets.is_empty() {
            let _ = ticket.events.send(LightingBakeEvent::Failed(
                "There is nothing to bake: add a LightProbeVolume to an Object, or set a ReflectionProbe's UpdateMode to Baked."
                    .into(),
            ));
            return;
        }
        let _ = ticket.events.send(LightingBakeEvent::Progress {
            fraction: 0.0,
            stage: "Preparing".into(),
            target: 0,
            targets: request.targets.len(),
        });
        gfx.start_bake(request);
        self.pace_budget = Some(match ticket.pace {
            LightingBakePace::Foreground => FOREGROUND_FRAME,
            LightingBakePace::Background => BACKGROUND_FRAME,
            LightingBakePace::Unwatched => UNWATCHED_FRAME,
        });
        self.applied = None;
        self.apply_budget(gfx);
        self.last_progress = 0.0;
        self.ticket = Some(ticket);
    }

    fn report(&mut self, gfx: &Gfx, document: &DocumentView, host: &dyn HostBridge) {
        let scene = document.scene();
        let revision = scene.revision();
        let baking = gfx.baking();
        let due = match self.measured {
            None => true,
            Some((measured, at)) => {
                (measured != revision && at.elapsed() >= STATUS_INTERVAL)
                    || (baking.is_some() && at.elapsed() >= STATUS_INTERVAL)
            }
        };
        if !due {
            return;
        }
        self.measured = Some((revision, Instant::now()));
        let statuses = match scene.world() {
            Some(world) => statuses(world, scene, gfx),
            None => Vec::new(),
        };
        if statuses != self.reported {
            self.reported = statuses.clone();
            host.report_lighting(statuses);
        }
    }
}

pub(crate) fn statuses(
    world: &asterune_game_core::World,
    scene: &crate::editor_view::EditorScene,
    gfx: &Gfx,
) -> Vec<LightingStatus> {
    let baking = gfx.baking();
    let progress = gfx
        .bake_progress()
        .map_or(0.0, |progress| progress.fraction);
    let mut out = Vec::new();
    for volume in scene.light_probe_volumes() {
        let mut status = LightingStatus {
            id: volume.id,
            component: ComponentKind::LightProbeVolume,
            state: BAKE_STATE_NOT_BAKED,
            probes: volume.probe_count(),
            bytes: 0,
            reason: String::new(),
            quality: String::new(),
            progress: 0.0,
            scenarios: Vec::new(),
        };
        if baking == Some((volume.id, ComponentKind::LightProbeVolume)) {
            status.state = BAKE_STATE_BAKING;
            status.progress = progress;
        } else if let Some(bake) = volume.bake.as_deref() {
            status.bytes = bake.bytes() as u64;
            status.scenarios = bake
                .scenario_names()
                .into_iter()
                .map(str::to_owned)
                .collect();
            match volume.grid() {
                None => {
                    status.state = BAKE_STATE_STALE;
                    status.reason = "resized".into();
                }
                Some(grid) => {
                    status.quality = grid.quality.name().into();
                    status.state = if volume.inputs(world, grid.quality.to_wire()) == grid.inputs {
                        BAKE_STATE_BAKED
                    } else {
                        status.reason = "inputs".into();
                        BAKE_STATE_STALE
                    };
                }
            }
        } else if !volume.baked_lighting.is_empty() {
            status.reason = "missing".into();
        }
        out.push(status);
    }
    for probe in scene.reflection_probes() {
        if probe.update_mode != crate::render::REFLECTION_UPDATE_BAKED {
            continue;
        }
        let mut status = LightingStatus {
            id: probe.id,
            component: ComponentKind::ReflectionProbe,
            state: BAKE_STATE_NOT_BAKED,
            probes: 6,
            bytes: 0,
            reason: String::new(),
            quality: String::new(),
            progress: 0.0,
            scenarios: Vec::new(),
        };
        if baking == Some((probe.id, ComponentKind::ReflectionProbe)) {
            status.state = BAKE_STATE_BAKING;
            status.progress = progress;
        } else if let Some(bake) = probe.bake.as_deref() {
            status.bytes = bake.bytes() as u64;
            status.scenarios = bake
                .scenario_names()
                .into_iter()
                .map(str::to_owned)
                .collect();
            match bake.as_cube() {
                None => {
                    status.state = BAKE_STATE_STALE;
                    status.reason = "wrong_kind".into();
                }
                Some(cube) => {
                    status.quality = cube.quality.name().into();
                    status.state = if probe.inputs(world, cube.quality.to_wire()) == cube.inputs {
                        BAKE_STATE_BAKED
                    } else {
                        status.reason = "inputs".into();
                        BAKE_STATE_STALE
                    };
                }
            }
        } else if !probe.baked_lighting.is_empty() {
            status.reason = "missing".into();
        }
        out.push(status);
    }
    out
}
