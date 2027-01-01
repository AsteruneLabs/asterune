use asterune_platform::time::{Duration, Instant};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use asterune_game_core::HostFailure;
use asterune_game_core::assets::{self, AssetKind, AssetPath};
use asterune_game_core::baked_lighting::{
    self, BAKE_STATE_BAKED, BAKE_STATE_NOT_BAKED, BAKE_STATE_STALE, BakeOwner, BakeQuality,
    ProbeGridOrCube,
};
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::instance::{InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::{LightingBakeEvent, LightingBakePace, LightingBakeTicket, LightingStatus};
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::StudioHost;
use super::selection::InstanceRef;
use crate::i18n::tr;
use crate::tasks::{Commit, TaskContext, TaskError, TaskId, TaskRef};

/// How long the place must stay unchanged before Auto bake bakes what went
/// stale.
const AUTO_BAKE_SETTLE: Duration = Duration::from_secs(2);

const LIGHTMAP_CHECK_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct LightingState {
    pending: RefCell<Option<LightingBakeTicket>>,
    pub(super) statuses: RefCell<Vec<LightingStatus>>,
    running: Cell<Option<TaskId>>,
    auto_due: Cell<Option<Instant>>,
    written: RefCell<HashSet<String>>,
    pub(super) unwatched: Cell<bool>,
    pub(super) lightmaps: RefCell<Option<super::lightmaps::LightmapStatus>>,
    lightmaps_checked: Cell<Option<(u64, Instant)>>,
    lightmaps_due: Cell<Option<Instant>>,
    lightmaps_running: Cell<Option<TaskId>>,
}

struct Written {
    owner: BakeOwner,
    content_id: String,
    bake: Arc<ProbeGridOrCube>,
}

pub(super) fn chosen_quality() -> BakeQuality {
    crate::settings::resolved()
        .get("lighting.quality")
        .and_then(Value::as_str)
        .and_then(BakeQuality::parse)
        .unwrap_or_default()
}

fn auto_bake() -> bool {
    crate::settings::resolved()
        .get("lighting.autoBake")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

impl StudioHost {
    fn set_lighting_options(&self, options: Options) -> Result<Summary, String> {
        if let Some(auto) = options.auto_bake {
            crate::settings::set("lighting.autoBake", &json!(auto))?;
            self.lighting
                .auto_due
                .set(auto.then(|| Instant::now() + AUTO_BAKE_SETTLE));
            self.lighting.lightmaps_checked.set(None);
        }
        if let Some(quality) = options.quality.as_deref().and_then(BakeQuality::parse) {
            crate::settings::set(
                "lighting.quality",
                &json!(quality.name().to_ascii_lowercase()),
            )?;
        }
        self.push_lighting_summary();
        Ok(self.lighting_summary())
    }

    fn push_lighting_summary(&self) {
        let mut event = asterune_luau_contract::encode_reply(&self.lighting_summary());
        event["kind"] = json!("lightingStatus");
        self.push(event);
    }

    fn bakeable(&self) -> Vec<BakeOwner> {
        bakeable_in(self.project.borrow().document().arena(), |_| true)
    }

    fn bake_scope(
        &self,
        scope: Scope,
        named: Option<Vec<InstanceRef>>,
        component: Option<BakeComponent>,
    ) -> Result<Option<Vec<BakeOwner>>, String> {
        let owners: Vec<BakeOwner> = match scope {
            Scope::All => {
                let any = self
                    .project
                    .borrow()
                    .document()
                    .arena()
                    .iter()
                    .filter_map(|node| match &node.component {
                        InstanceComponent::Object(object) => Some(object),
                        _ => None,
                    })
                    .any(|object| {
                        object.light_probe_volume().is_some()
                            || object
                                .reflection_probe()
                                .is_some_and(|probe| probe.update_mode == 0)
                    });
                if !any {
                    return Err(tr!("lighting.errors.nothing_in_place"));
                }
                return Ok(None);
            }
            Scope::Ids => {
                let named: HashSet<InstanceId> = named
                    .unwrap_or_default()
                    .into_iter()
                    .map(|id| id.0)
                    .collect();
                let wanted = component.map(BakeComponent::kind);
                let mut owners = bakeable_in(self.project.borrow().document().arena(), |id| {
                    named.contains(&id)
                });
                owners.retain(|(_, kind)| wanted.is_none_or(|wanted| wanted == *kind));
                owners
            }
            Scope::Stale => {
                let stale: Vec<BakeOwner> = self
                    .lighting
                    .statuses
                    .borrow()
                    .iter()
                    .filter(|status| {
                        matches!(status.state, BAKE_STATE_STALE | BAKE_STATE_NOT_BAKED)
                    })
                    .map(|status| (status.id, status.component))
                    .collect();
                if stale.is_empty() {
                    return Err(tr!("lighting.errors.nothing_stale"));
                }
                stale
            }
            Scope::Selected => {
                let project = self.project.borrow();
                let document = project.document();
                let arena = document.arena();
                let selected: Vec<InstanceId> = document.selection().collect();
                bakeable_in(arena, |each| {
                    selected
                        .iter()
                        .any(|id| *id == each || arena.is_descendant_of(each, *id))
                })
            }
        };
        if owners.is_empty() {
            return Err(tr!("lighting.errors.nothing_to_bake"));
        }
        Ok(Some(owners))
    }

    pub(super) fn bake_lighting(
        &self,
        only: Option<Vec<BakeOwner>>,
        quality: BakeQuality,
        quiet: bool,
    ) -> Result<TaskId, String> {
        if self.project.borrow().is_pending() {
            return Err(self.refuse(&tr!("common.labels.place_loading_progress")));
        }
        let place = self.bake_scene_folder();
        let root = self.assets_root();
        let count = only.as_ref().map(Vec::len);
        let title = match count {
            Some(1) => tr!("tasks.titles.baking_lighting_one"),
            _ => tr!("tasks.titles.baking_lighting"),
        };
        let mut spec = self
            .task("lighting.bake", title)
            .icon("bake")
            .claim("lighting")
            .supersede("lighting.bake")
            .writes()
            .blocking();
        if quiet {
            spec = spec.detail(tr!("lighting.labels.auto_bake"));
        }
        let task = self.run_document_task(
            spec,
            move |host: &StudioHost| {
                let (events, received) = std::sync::mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                *host.lighting.pending.borrow_mut() = Some(LightingBakeTicket {
                    only,
                    quality,
                    events,
                    cancel: Arc::clone(&cancel),
                    pace: if host.lighting.unwatched.get() {
                        LightingBakePace::Unwatched
                    } else if quiet {
                        LightingBakePace::Background
                    } else {
                        LightingBakePace::Foreground
                    },
                });
                Ok(move |ctx: &TaskContext| wait_and_write(ctx, &received, &cancel, &root, &place))
            },
            move |host: &StudioHost, written: Vec<Written>| {
                host.lighting.running.set(None);
                let mut bakes = Vec::with_capacity(written.len());
                for file in written {
                    baked_lighting::remember(&file.content_id, file.bake);
                    host.lighting
                        .written
                        .borrow_mut()
                        .insert(file.content_id.clone());
                    bakes.push((file.owner, file.content_id));
                }
                let count = host
                    .project
                    .borrow_mut()
                    .document_mut()
                    .set_baked_lighting(bakes)
                    .map_err(|error| TaskError::failed(format!("{error:#}")))?;
                host.announce_document();
                host.assets_changed(None);
                let said = tr!("lighting.messages.baked_count", count = count);
                host.push(json!({ "kind": "output", "text": said }));
                Ok(Commit::said(said))
            },
        );
        self.lighting.running.set(Some(task));
        self.lighting.auto_due.set(None);
        Ok(task)
    }

    pub(super) fn bake_scene_folder(&self) -> String {
        let project = self.project.borrow();
        let name = project
            .scene()
            .map(|place| place.title.clone())
            .or_else(|| project.scene_key().map(str::to_owned))
            .unwrap_or_else(|| project.manifest().name.clone());
        baked_lighting::place_folder(&name)
    }

    pub(super) fn note_written_bake(&self, content_id: &str) {
        self.lighting
            .written
            .borrow_mut()
            .insert(content_id.to_owned());
    }

    pub(super) fn take_lighting_ticket(&self) -> Option<LightingBakeTicket> {
        self.lighting.pending.borrow_mut().take()
    }

    pub(super) fn lighting_measured(&self) -> bool {
        !self.lighting.statuses.borrow().is_empty()
    }

    pub(super) fn note_lighting(&self, statuses: Vec<LightingStatus>) {
        let changed = *self.lighting.statuses.borrow() != statuses;
        if !changed {
            return;
        }
        let waiting = statuses
            .iter()
            .any(|status| matches!(status.state, BAKE_STATE_STALE | BAKE_STATE_NOT_BAKED));
        *self.lighting.statuses.borrow_mut() = statuses;
        if auto_bake() && waiting {
            self.lighting
                .auto_due
                .set(Some(Instant::now() + AUTO_BAKE_SETTLE));
        }
        self.push_lighting_summary();
        self.announce_document_state();
    }

    pub(super) fn bake_stale_lighting(&self) -> Result<TaskId, String> {
        let only = self.bake_scope(Scope::Stale, None, None)?;
        self.bake_lighting(only, chosen_quality(), false)
    }

    pub(super) fn running_bake(&self) -> Option<TaskId> {
        self.lighting
            .running
            .get()
            .filter(|task| self.tasks.borrow().is_live(*task))
    }

    pub(super) fn pump_lighting(&self) {
        self.check_lightmaps();
        self.pump_auto_lightmaps();
        if self.lighting.running.get().is_some() && self.running_bake().is_none() {
            self.lighting.running.set(None);
            self.push_lighting_summary();
        }
        let Some(due) = self.lighting.auto_due.get() else {
            return;
        };
        if !auto_bake() {
            self.lighting.auto_due.set(None);
            return;
        }
        if Instant::now() < due
            || self.running_bake().is_some()
            || self.lighting.pending.borrow().is_some()
            || self.project.borrow().is_pending()
        {
            return;
        }
        self.lighting.auto_due.set(None);
        let Ok(Some(stale)) = self.bake_scope(Scope::Stale, None, None) else {
            return;
        };
        let _ = self.bake_lighting(Some(stale), BakeQuality::Preview, true);
    }

    fn check_lightmaps(&self) {
        let revision = {
            let Ok(project) = self.project.try_borrow() else {
                return;
            };
            if project.is_pending() {
                return;
            }
            project.document().revision()
        };
        if let Some((checked, at)) = self.lighting.lightmaps_checked.get()
            && (checked == revision || at.elapsed() < LIGHTMAP_CHECK_INTERVAL)
        {
            return;
        }
        self.lighting
            .lightmaps_checked
            .set(Some((revision, Instant::now())));
        let status = self.lightmap_status();
        let stale = status
            .as_ref()
            .is_some_and(|status| status.state() == BAKE_STATE_STALE);
        self.lighting
            .lightmaps_due
            .set((stale && auto_bake()).then(|| Instant::now() + AUTO_BAKE_SETTLE));
        if *self.lighting.lightmaps.borrow() != status {
            *self.lighting.lightmaps.borrow_mut() = status;
            self.push_lighting_summary();
        }
    }

    fn pump_auto_lightmaps(&self) {
        let Some(due) = self.lighting.lightmaps_due.get() else {
            return;
        };
        if !auto_bake() {
            self.lighting.lightmaps_due.set(None);
            return;
        }
        let baking = self
            .lighting
            .lightmaps_running
            .get()
            .is_some_and(|task| self.tasks.borrow().is_live(task));
        if Instant::now() < due
            || baking
            || self.running_bake().is_some()
            || self.lighting.pending.borrow().is_some()
            || self.project.borrow().is_pending()
        {
            return;
        }
        self.lighting.lightmaps_due.set(None);
        if let Ok(task) = self.bake_lightmaps(BakeQuality::Preview, true) {
            self.lighting.lightmaps_running.set(Some(task));
        }
    }

    pub(super) fn add_bake_rows(
        &self,
        document: &crate::StudioDocument,
        id: Option<InstanceId>,
        groups: &mut Value,
    ) {
        let Some((id, object)) =
            id.and_then(|id| document.arena().object(id).map(|object| (id, object)))
        else {
            return;
        };
        let Some(list) = groups.as_array_mut() else {
            return;
        };
        for (kind, file) in baked_lighting::object_bakes(object) {
            let volume = kind == ComponentKind::LightProbeVolume;
            let Some(rows) = list
                .iter_mut()
                .find(|group| group["name"] == json!(kind.name()))
                .and_then(|group| group["properties"].as_array_mut())
            else {
                continue;
            };
            if !volume
                && object
                    .reflection_probe()
                    .is_some_and(|probe| probe.update_mode != 0)
            {
                continue;
            }
            let status = self
                .lighting
                .statuses
                .borrow()
                .iter()
                .find(|status| (status.id, status.component) == (id, kind))
                .cloned();
            let summary = status.as_ref().map_or_else(
                || tr!("lighting.states.not_baked"),
                |status| describe(status, volume),
            );
            let (bake, clear) = if volume {
                ("bakeLighting", "clearBake")
            } else {
                ("bakeReflections", "clearReflections")
            };
            let field = format!("{}.BakedLighting", kind.name());
            rows.retain(|row| row["name"] != json!(field));
            rows.insert(
                0,
                super::properties::action_row(
                    &format!("{}.BakeStatus", kind.name()),
                    &tr!("lighting.labels.status"),
                    &summary,
                    &tr!("lighting.messages.status_hint"),
                    bake,
                    &tr!("lighting.actions.bake"),
                ),
            );
            if !file.is_empty() {
                rows.insert(
                    1,
                    super::properties::action_row(
                        &format!("{}.BakeFile", kind.name()),
                        &tr!("lighting.labels.file"),
                        file.rsplit('/').next().unwrap_or(file),
                        file,
                        clear,
                        &tr!("lighting.actions.clear"),
                    ),
                );
            }
        }
    }

    fn lighting_summary(&self) -> Summary {
        let statuses = self.lighting.statuses.borrow();
        let count = |state: u8| {
            statuses
                .iter()
                .filter(|status| status.state == state)
                .count()
        };
        Summary {
            statuses: statuses.iter().map(BakeStatus::from).collect(),
            baked: count(BAKE_STATE_BAKED),
            stale: count(BAKE_STATE_STALE),
            not_baked: count(BAKE_STATE_NOT_BAKED),
            baking: self.running_bake().is_some(),
            task: self.running_bake().map(TaskRef),
            auto_bake: auto_bake(),
            quality: chosen_quality().name().to_owned(),
            lightmaps: self.lighting.lightmaps.borrow().clone(),
        }
    }

    pub(super) fn collect_unused_bakes(&self) {
        let named: HashSet<String> = self
            .project
            .borrow()
            .document()
            .arena()
            .iter()
            .flat_map(|node| match &node.component {
                InstanceComponent::Object(object) => baked_lighting::object_bakes(object)
                    .map(|(_, file)| file.to_owned())
                    .collect(),
                InstanceComponent::Environment(environment) => environment
                    .components
                    .lightmaps()
                    .map(|lightmaps| lightmaps.baked_lighting.clone())
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        let folder = self
            .assets_root()
            .join(AssetKind::BakedLighting.directory())
            .join(self.bake_scene_folder());
        let Ok(entries) = asterune_platform::fs::read_dir(&folder) else {
            return;
        };
        let written = self.lighting.written.borrow();
        let place = self.bake_scene_folder();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(baked_lighting::EXTENSION) {
                continue;
            }
            let content_id = format!(
                "{}{}/{place}/{name}",
                assets::SCHEME,
                AssetKind::BakedLighting.directory()
            );
            if !named.contains(&content_id) && !written.contains(&content_id) {
                let _ = asterune_platform::fs::remove_file(entry.path());
            }
        }
    }
}

fn bakeable_in(arena: &InstanceArena, wanted: impl Fn(InstanceId) -> bool) -> Vec<BakeOwner> {
    arena
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Object(object) if wanted(node.id) => Some((node.id, object)),
            _ => None,
        })
        .flat_map(|(id, object)| {
            baked_lighting::object_bakes(object).map(move |(kind, _)| (id, kind))
        })
        .collect()
}

fn wait_and_write(
    ctx: &TaskContext,
    received: &std::sync::mpsc::Receiver<LightingBakeEvent>,
    cancel: &AtomicBool,
    root: &Path,
    place: &str,
) -> Result<Vec<Written>, TaskError> {
    let mut cancelled = false;
    loop {
        if ctx.cancelled() && !cancelled {
            cancel.store(true, Ordering::Relaxed);
            cancelled = true;
        }
        match received.recv_timeout(Duration::from_millis(100)) {
            Ok(LightingBakeEvent::Progress {
                fraction,
                stage,
                target,
                targets,
            }) => {
                ctx.progress(fraction * 0.98);
                ctx.stage(if targets > 1 {
                    format!("{stage} · {} / {targets}", target + 1)
                } else {
                    stage
                });
            }
            Ok(LightingBakeEvent::Finished(outputs)) => {
                ctx.stage(tr!("tasks.stages.writing_files"));
                let mut written = Vec::with_capacity(outputs.len());
                for (id, bytes, bake) in outputs {
                    let content_id = baked_lighting::content_id_for(place, &bytes);
                    write_bake(root, &content_id, &bytes)?;
                    written.push(Written {
                        owner: (id, bake.component()),
                        content_id,
                        bake,
                    });
                }
                ctx.progress(1.0);
                return Ok(written);
            }
            Ok(LightingBakeEvent::Cancelled) => return Err(TaskError::Cancelled),
            Ok(LightingBakeEvent::Failed(error)) => return Err(TaskError::failed(error)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(if cancelled {
                    TaskError::Cancelled
                } else {
                    TaskError::failed(tr!("lighting.errors.viewport_stopped"))
                });
            }
        }
    }
}

pub(super) fn write_bake(
    root: &Path,
    content_id: &str,
    bytes: &[u8],
) -> Result<PathBuf, TaskError> {
    let path =
        AssetPath::parse(content_id).map_err(|error| TaskError::failed(error.to_string()))?;
    let destination = path.join(root);
    if asterune_platform::fs::is_file(&destination) {
        return Ok(destination);
    }
    let folder = destination
        .parent()
        .ok_or_else(|| TaskError::failed("a bake file has no folder"))?;
    asterune_platform::fs::create_dir_all(folder)?;
    let temporary = folder.join(format!(".{}.writing", path.name()));
    asterune_platform::fs::write(&temporary, bytes)?;
    asterune_platform::fs::rename(&temporary, &destination)?;
    Ok(destination)
}

fn describe(status: &LightingStatus, volume: bool) -> String {
    let mut size = if status.bytes >= 1 << 20 {
        format!("{:.1} MB", status.bytes as f64 / f64::from(1 << 20))
    } else {
        format!("{} KB", (status.bytes / 1024).max(1))
    };
    if !status.scenarios.is_empty() {
        size = format!(
            "{} · {size}",
            tr!("lighting.counts.scenarios", count = status.scenarios.len())
        );
    }
    let probes = tr!("lighting.counts.probes", count = status.probes);
    match status.state {
        BAKE_STATE_BAKED if volume => {
            format!(
                "{} · {} · {probes} · {size}",
                tr!("lighting.states.baked"),
                status.quality
            )
        }
        BAKE_STATE_BAKED => format!(
            "{} · {} · {size}",
            tr!("lighting.states.baked"),
            status.quality
        ),
        BAKE_STATE_STALE => format!(
            "{}: {}",
            tr!("lighting.states.stale"),
            reason(&status.reason, volume)
        ),
        asterune_game_core::baked_lighting::BAKE_STATE_BAKING => tr!(
            "lighting.states.baking_percent",
            percent = (status.progress * 100.0).round() as u32
        ),
        _ if !status.reason.is_empty() => {
            format!(
                "{}: {}",
                tr!("lighting.states.not_baked"),
                reason(&status.reason, volume)
            )
        }
        _ => tr!("lighting.states.not_baked"),
    }
}

fn reason(code: &str, volume: bool) -> String {
    match code {
        "resized" => tr!("lighting.reasons.resized"),
        "inputs" if volume => tr!("lighting.reasons.lights_changed"),
        "inputs" => tr!("lighting.reasons.reflected_changed"),
        "wrong_kind" => tr!("lighting.reasons.wrong_kind"),
        "missing" => tr!("lighting.reasons.missing"),
        other => other.to_owned(),
    }
}

/// Selects which bake to use when an object has both types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
enum BakeComponent {
    LightProbeVolume,
    ReflectionProbe,
}

impl BakeComponent {
    fn kind(self) -> ComponentKind {
        match self {
            Self::LightProbeVolume => ComponentKind::LightProbeVolume,
            Self::ReflectionProbe => ComponentKind::ReflectionProbe,
        }
    }
}

/// Bake status for a single volume or reflection probe.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct BakeStatus {
    id: InstanceRef,
    component: BakeComponent,
    /// `Enum.BakeState`: 0 not baked, 1 baking, 2 baked, 3 stale.
    state: u8,
    /// Probes (a volume) or cube faces' texels (a reflection probe).
    probes: u32,
    /// The bake's decoded size in bytes, when there is one.
    bytes: f64,
    /// Why it is stale or not baked (`resized`, `inputs`, `wrong_kind`,
    /// `missing`), or empty.
    reason: String,
    /// "Preview" or "Production", when baked.
    quality: String,
    /// A bake under way: how far, 0 to 1.
    progress: f32,
}

impl From<&LightingStatus> for BakeStatus {
    fn from(status: &LightingStatus) -> Self {
        Self {
            id: InstanceRef(status.id),
            component: if status.component == ComponentKind::ReflectionProbe {
                BakeComponent::ReflectionProbe
            } else {
                BakeComponent::LightProbeVolume
            },
            state: status.state,
            probes: status.probes,
            bytes: status.bytes as f64,
            reason: status.reason.clone(),
            quality: status.quality.clone(),
            progress: status.progress,
        }
    }
}

/// Bake status and lighting options for this place.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Summary {
    statuses: Vec<BakeStatus>,
    baked: usize,
    stale: usize,
    not_baked: usize,
    baking: bool,
    /// The bake under way.
    task: Option<TaskRef>,
    auto_bake: bool,
    /// "Preview" or "Production".
    quality: String,
    /// The place's lightmaps (nil without a Lightmaps component).
    lightmaps: Option<super::lightmaps::LightmapStatus>,
}

/// Target of a bake or clear operation.
#[derive(Clone, Copy, Debug, Default, Deserialize, AstraType)]
#[serde(rename_all = "lowercase")]
enum Scope {
    #[default]
    All,
    Selected,
    Stale,
    Ids,
}

#[derive(Deserialize, AstraType)]
struct Bake {
    #[serde(default)]
    scope: Scope,
    ids: Option<Vec<InstanceRef>>,
    component: Option<BakeComponent>,
    quality: Option<String>,
}

#[derive(Deserialize, AstraType)]
struct BakeLightmaps {
    quality: Option<String>,
}

/// A bake that started.
#[derive(Serialize, AstraType)]
struct Started {
    task: TaskRef,
}

#[derive(Deserialize, AstraType)]
struct Clear {
    scope: Option<Scope>,
    ids: Option<Vec<InstanceRef>>,
    component: Option<BakeComponent>,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Options {
    auto_bake: Option<bool>,
    quality: Option<String>,
}

pub(crate) static LIGHTING: Domain<StudioHost, HostFailure> = Domain {
    name: "Lighting",
    doc: "Configures and tracks probe and lightmap bakes. Probe captures run in the viewport and lightmaps bake on the CPU.",
    source: "crates/studio/src/host/lighting.rs",
    codes: &["malformed"],
    operations: &[
        operation!("lighting.bake" => "bake", "Bakes what `scope` names (a bake under way is replaced): its task.", Bake => Started,
            |host: &StudioHost, request: Bake| {
                let only = host.bake_scope(request.scope, request.ids, request.component)?;
                let quality = request
                    .quality
                    .as_deref()
                    .and_then(BakeQuality::parse)
                    .unwrap_or_else(chosen_quality);
                Ok::<_, HostFailure>(Started { task: TaskRef(host.bake_lighting(only, quality, false)?) })
            }, HostFailure::malformed),
        operation!("lighting.cancel" => "cancel", "Stops the bake under way.", () => Nothing,
            |host: &StudioHost, (): ()| {
                if let Some(task) = host.running_bake() {
                    host.tasks.borrow_mut().cancel(task);
                }
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("lighting.clear" => "clear", "Clears the bakes in `scope` in one undo step and returns the count. Defaults to the selection.", Clear => usize,
            |host: &StudioHost, request: Clear| {
                let scope = request.scope.unwrap_or(Scope::Selected);
                let owners = match host.bake_scope(scope, request.ids, request.component)? {
                    Some(owners) => owners,
                    None => host.bakeable(),
                };
                let count = host
                    .project
                    .borrow_mut()
                    .document_mut()
                    .set_baked_lighting(owners.into_iter().map(|owner| (owner, String::new())).collect())
                    .map_err(|error| host.refuse(&format!("{error:#}")))?;
                host.announce_document();
                Ok::<_, HostFailure>(count)
            }, HostFailure::malformed),
        operation!("lighting.bakeLightmaps" => "bakeLightmaps", "Bakes the place's lightmaps (its Lighting's Lightmaps component; a lightmap bake under way is replaced): its task.", BakeLightmaps => Started,
            |host: &StudioHost, request: BakeLightmaps| {
                let quality = request
                    .quality
                    .as_deref()
                    .and_then(BakeQuality::parse)
                    .unwrap_or_else(chosen_quality);
                Ok::<_, HostFailure>(Started { task: TaskRef(host.bake_lightmaps(quality, false)?) })
            }, HostFailure::malformed),
        operation!("lighting.viewLightmaps" => "viewLightmaps", "Puts each page of the place's lightmaps among the 2D view's images: their sources (generated://lightmaps/<page>).", () => Vec<String>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.show_lightmap_pages()?), HostFailure::malformed),
        operation!("lighting.lightmapStatus" => "lightmapStatus", "Returns lightmap status or nil if the place has no Lightmaps component.", () => Option<super::lightmaps::LightmapStatus>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.lightmap_status()), HostFailure::malformed),
        operation!("lighting.status" => "status", "Returns bake status and options.", () => Summary,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.lighting_summary()), HostFailure::malformed),
        operation!("lighting.setOptions" => "setOptions", "Changes Auto bake or the quality: where bakes stand after.", Options => Summary,
            |host: &StudioHost, options: Options| Ok::<_, HostFailure>(host.set_lighting_options(options)?), HostFailure::malformed),
    ],
    events: &[Event {
        wire: "lightingStatus",
        client: "onStatus",
        doc: "Reports bake status whenever it changes.",
        payload: shape_of::<Summary>,
    }],
};
