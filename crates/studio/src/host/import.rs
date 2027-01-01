use asterune_platform::time::Instant;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use asterune_game_core::Payload;
use asterune_game_core::instance::object::Pose;
use asterune_mesh_import::{
    Capabilities, Grouping, ImportOptions, ImportPlan, ImportedScene, Polygons, SourceFormat,
    UpAxis, plan,
};
use serde_json::{Value, json};

use crate::dialog;
use crate::dialog::{Answer, Dialog};
use crate::host::{StudioHost, import, unknown_method};
use crate::i18n::tr;
use crate::tasks::Spawned;

pub(super) mod route;

pub(super) fn capabilities(found: &Capabilities) -> Value {
    let describe = |format: SourceFormat, available: bool| {
        json!({
            "label": format.label(),
            "extensions": format.extensions(),
            "available": available,
            "needsBlender": format.needs_blender(),
        })
    };
    let has_blender = found.blender.is_some();
    json!({
        "formats": found
            .native
            .iter()
            .map(|format| describe(*format, true))
            .chain(found.bridged.iter().map(|format| describe(*format, has_blender)))
            .collect::<Vec<Value>>(),
        "extensions": found.extensions(),
        "defaults": options_to(&ImportOptions::default()),
        "blender": match &found.blender {
            Some(blender) => json!({
                "found": true,
                "version": blender.version,
                "path": blender.program.display().to_string(),
            }),
            None => json!({
                "found": false,
                "hint": tr!(
                    "assets.messages.install_blender_import_blend_fbx_dae_usd",
                    variable = asterune_env::BLENDER.name()
                ),
            }),
        },
    })
}

pub(super) enum Import {
    Refused { name: String, error: String },
    Reading(ImportJob),
}

pub(super) const INSTANCE_EXTENSION: &str = "astx";

pub(super) fn import_filters(
    found: &Capabilities,
    extra: Vec<(String, Vec<String>)>,
) -> Vec<(String, Vec<String>)> {
    let mut kinds = vec![(
        tr!("common.labels.models"),
        found
            .available()
            .iter()
            .flat_map(|format| format.extensions().iter().map(|e| (*e).to_owned()))
            .chain(
                route::MODEL_PARTS
                    .iter()
                    .filter(|_| cfg!(target_family = "wasm"))
                    .map(|part| (*part).to_owned()),
            )
            .collect::<Vec<_>>(),
    )];
    kinds.push((
        tr!("assets.labels.asterune_instances"),
        vec![INSTANCE_EXTENSION.to_owned()],
    ));
    kinds.extend(super::assets::asset_filters());
    kinds.extend(extra);
    kinds.retain(|(_, extensions)| !extensions.is_empty());
    let mut everything: Vec<String> = Vec::new();
    for (_, extensions) in &kinds {
        for extension in extensions {
            if !everything.contains(extension) {
                everything.push(extension.clone());
            }
        }
    }
    let mut filters = vec![(tr!("assets.import.all_importable"), everything)];
    filters.extend(kinds);
    filters
}

pub(super) fn choose_files(
    title: String,
    filters: Vec<(String, Vec<String>)>,
    directory: Option<&Path>,
) -> Dialog<Vec<PathBuf>> {
    filters
        .into_iter()
        .fold(
            dialog::titled(title, directory),
            |dialog, (label, extensions)| dialog.add_filter(label, &extensions),
        )
        .pick_files()
}

pub(super) fn choose_file(
    title: String,
    filters: Vec<(String, Vec<String>)>,
    directory: Option<&Path>,
) -> Dialog<PathBuf> {
    filters
        .into_iter()
        .fold(
            dialog::titled(title, directory),
            |dialog, (label, extensions)| dialog.add_filter(label, &extensions),
        )
        .pick_file()
}

pub(super) type Tasks = std::cell::RefCell<crate::tasks::TaskHub<StudioHost>>;

pub(super) struct ImportJob {
    path: PathBuf,
    bytes: u64,
    started: Instant,
    reader: Option<Spawned<std::sync::Arc<ImportedScene>>>,
    scene: Option<Result<std::sync::Arc<ImportedScene>>>,
    options: ImportOptions,
    plan: Option<Result<ImportPlan>>,
    planning: Option<(u64, Spawned<ImportPlan>)>,
    revision: u64,
}

impl ImportJob {
    pub(super) fn start(
        tasks: &Tasks,
        path: &Path,
        options: ImportOptions,
        owner: crate::tasks::Owner,
    ) -> Self {
        let owned = path.to_path_buf();
        let name = owned
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "model".to_owned());
        let spec =
            crate::tasks::Spec::new("import.read", tr!("tasks.titles.reading_name", name = name))
                .icon("import")
                .detail(tr!("tasks.details.reading_model"))
                .owner(owner);
        let reader = tasks.borrow_mut().spawn(spec, {
            let owned = owned.clone();
            move |ctx: &crate::tasks::TaskContext| {
                ctx.stage(tr!("tasks.stages.reading_file"));
                Ok(asterune_mesh_import::read_path(&owned).map(std::sync::Arc::new)?)
            }
        });
        Self {
            bytes: asterune_platform::fs::metadata(&owned)
                .map(|meta| meta.len())
                .unwrap_or(0),
            path: owned,
            started: Instant::now(),
            reader: Some(reader),
            scene: None,
            options,
            plan: None,
            planning: None,
            revision: 0,
        }
    }

    fn finished(&mut self) -> bool {
        if self.scene.is_none()
            && let Some(answer) = self.reader.as_mut().and_then(Spawned::take)
        {
            self.scene = Some(answer.map_err(anyhow::Error::msg));
            self.reader = None;
        }
        self.scene.is_some()
    }

    pub(super) fn set_options(&mut self, options: ImportOptions) {
        self.options = options;
        self.plan = None;
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn options(&self) -> &ImportOptions {
        &self.options
    }

    pub(super) fn plan(&mut self, tasks: &Tasks) -> Option<&Result<ImportPlan>> {
        if !self.finished() {
            return None;
        }
        if self.plan.is_none() && self.planning.is_none() {
            match self.scene.as_ref() {
                Some(Ok(scene)) => {
                    let scene = std::sync::Arc::clone(scene);
                    let options = self.options.clone();
                    let spec =
                        crate::tasks::Spec::new("import.plan", tr!("tasks.titles.planning_import"))
                            .quiet();
                    let planner =
                        tasks
                            .borrow_mut()
                            .spawn(spec, move |_: &crate::tasks::TaskContext| {
                                Ok(plan::plan(&scene, &options)
                                    .map_err(|error| format!("{error:#}"))?)
                            });
                    self.planning = Some((self.revision, planner));
                }
                Some(Err(error)) => self.plan = Some(Err(anyhow!("{error:#}"))),
                None => return None,
            }
        }
        if let Some((revision, planner)) = &mut self.planning {
            let answer = planner.take()?;
            if *revision == self.revision {
                self.plan = Some(answer.map_err(anyhow::Error::msg));
            }
            self.planning = None;
            if self.plan.is_none() {
                return self.plan(tasks);
            }
        }
        self.plan.as_ref()
    }

    pub(super) fn take_plan(&mut self, tasks: &Tasks) -> Option<Result<ImportPlan>> {
        self.plan(tasks)?;
        self.plan.take()
    }

    pub(super) fn state(&mut self, tasks: &Tasks) -> Value {
        let path = self.path.display().to_string();
        let name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = self.bytes;
        let finished = self.plan(tasks).is_some();
        let rigged = matches!(self.scene.as_ref(), Some(Ok(scene)) if scene.is_rigged());
        let animated = match self.scene.as_ref() {
            Some(Ok(scene)) => scene.animations.len(),
            _ => 0,
        };
        let environment_in_file = match self.scene.as_ref() {
            Some(Ok(scene)) => scene.environment.as_ref().map(|environment| {
                environment
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }),
            _ => None,
        };
        let (lights_in_file, cameras_in_file, sun_in_file) = match self.scene.as_ref() {
            Some(Ok(scene)) => {
                let active: std::collections::HashSet<_> =
                    scene.flatten().into_iter().map(|(node, _)| node).collect();
                let lights: Vec<_> = scene
                    .lights
                    .iter()
                    .filter(|light| active.contains(&light.node) && light.intensity > 0.0)
                    .collect();
                (
                    lights
                        .iter()
                        .filter(|light| light.kind != asterune_mesh_import::LightKind::Directional)
                        .count(),
                    scene
                        .cameras
                        .iter()
                        .filter(|camera| active.contains(&camera.node))
                        .count(),
                    lights
                        .iter()
                        .any(|light| light.kind == asterune_mesh_import::LightKind::Directional),
                )
            }
            _ => (0, 0, false),
        };
        if !finished {
            return json!({
                "stage": "reading",
                "path": path,
                "name": name,
                "bytes": bytes,
                "format": asterune_mesh_import::detect(&self.path).map(SourceFormat::label),
                "seconds": self.started.elapsed().as_secs_f32(),
            });
        }
        match self.plan(tasks) {
            Some(Ok(plan)) => {
                let report = &plan.report;
                json!({
                    "stage": "ready",
                    "path": path,
                    "name": name,
                    "bytes": bytes,
                    "format": report.format.label(),
                    "summary": report.summary(),
                    "objects": report.parts,
                    "faces": report.faces,
                    "triangles": report.triangles,
                    "vertices": report.vertices,
                    "materials": report.materials,
                    "textures": report.textures,
                    "textureBytes": report.texture_bytes,
                    "bones": report.bones,
                    "rigged": rigged,
                    "clips": report.animations,
                    "clipsInFile": animated,
                    "size": report.size.to_array(),
                    "centre": ((report.bounds.0 + report.bounds.1) * 0.5).to_array(),
                    "rebuiltFrom": report.rebuilt.0,
                    "rebuiltTo": report.rebuilt.1,
                    "lights": report.lights,
                    "lightsInFile": lights_in_file,
                    "surfaceLights": report.surface_lights,
                    "emissiveMaterials": report.emissive_materials,
                    "cameras": report.cameras,
                    "camerasInFile": cameras_in_file,
                    "sun": plan.sun.is_some(),
                    "sunInFile": sun_in_file,
                    "environmentMap": plan
                        .environment
                        .as_ref()
                        .map(|environment| environment.texture.name.clone()),
                    "environmentInFile": environment_in_file,
                    "warnings": report.warnings,
                })
            }
            Some(Err(error)) => json!({
                "stage": "failed",
                "path": path,
                "name": name,
                "bytes": bytes,
                "error": format!("{error:#}"),
            }),
            None => json!({ "stage": "reading", "path": path, "name": name, "bytes": bytes }),
        }
    }
}

pub(super) fn options_from(payload: &Value) -> ImportOptions {
    let mut options = ImportOptions::default();
    let number = |name: &str| payload.float(name);
    if let Some(scale) = number("scale").filter(|scale| *scale > 0.0) {
        options.scale = scale;
    }
    options.fit = number("fit").filter(|fit| *fit > 0.0);
    if let Some(name) = payload.text("grouping") {
        options.grouping = Grouping::from_name(name).unwrap_or(options.grouping);
    }
    if let Some(rebuild) = payload.boolean("rebuild") {
        options.polygons = if rebuild {
            Polygons::Rebuild
        } else {
            Polygons::Keep
        };
    }
    options.up = match payload.text("up") {
        Some("y") => Some(UpAxis::Y),
        Some("z") => Some(UpAxis::Z),
        _ => None,
    };
    if let Some(materials) = payload.boolean("materials") {
        options.materials = materials;
    }
    if let Some(anchored) = payload.boolean("anchored") {
        options.anchored = anchored;
    }
    if let Some(colliders) = payload.boolean("colliders") {
        options.colliders = colliders;
    }
    if let Some(skeleton) = payload.boolean("skeleton") {
        options.skeleton = skeleton;
    }
    if let Some(animations) = payload.boolean("animations") {
        options.animations = animations;
    }
    if let Some(weld) = number("weld").filter(|weld| *weld >= 0.0) {
        options.weld = Some(weld);
    }
    if let Some(lights) = payload.boolean("lights") {
        options.lights = lights;
    }
    if let Some(cameras) = payload.boolean("cameras") {
        options.cameras = cameras;
    }
    if let Some(emissive) = payload.boolean("emissiveLights") {
        options.emissive_lights = Some(emissive);
    }
    if let Some(environment) = payload.boolean("environment") {
        options.environment = Some(environment);
    }
    if let Some(scale) =
        number("emissiveLightScale").filter(|scale| scale.is_finite() && *scale >= 0.0)
    {
        options.emissive_light_scale = scale;
    }
    options.max_surface_lights = payload
        .get("maxSurfaceLights")
        .and_then(Value::as_u64)
        .and_then(|count| usize::try_from(count).ok());
    options
}

pub(super) fn same_options(left: &ImportOptions, right: &ImportOptions) -> bool {
    let near = |left: f32, right: f32| (left - right).abs() <= f32::EPSILON * left.abs().max(1.0);
    let same = |left: Option<f32>, right: Option<f32>| match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => near(left, right),
        _ => false,
    };
    same(left.fit, right.fit)
        && near(left.scale, right.scale)
        && same(left.weld, right.weld)
        && near(left.coplanar_angle, right.coplanar_angle)
        && near(left.smooth_angle, right.smooth_angle)
        && left.up == right.up
        && left.grouping == right.grouping
        && left.polygons == right.polygons
        && left.materials == right.materials
        && left.anchored == right.anchored
        && left.colliders == right.colliders
        && left.skeleton == right.skeleton
        && left.animations == right.animations
        && left.max_triangles == right.max_triangles
        && left.lights == right.lights
        && left.cameras == right.cameras
        && left.emissive_lights == right.emissive_lights
        && left.environment == right.environment
        && left.emissive_light_scale == right.emissive_light_scale
        && left.max_surface_lights == right.max_surface_lights
}

pub(super) fn options_to(options: &ImportOptions) -> Value {
    json!({
        "scale": options.scale,
        "fit": options.fit,
        "grouping": options.grouping.name(),
        "rebuild": options.polygons == Polygons::Rebuild,
        "up": match options.up {
            Some(UpAxis::Y) => "y",
            Some(UpAxis::Z) => "z",
            None => "file",
        },
        "materials": options.materials,
        "anchored": options.anchored,
        "colliders": options.colliders,
        "skeleton": options.skeleton,
        "animations": options.animations,
        "weld": options.weld,
        "lights": options.lights,
        "cameras": options.cameras,
        "emissiveLights": options.emissive_lights,
        "emissiveLightScale": options.emissive_light_scale,
        "maxSurfaceLights": options.max_surface_lights,
        "environment": options.environment,
    })
}

#[cfg(test)]
mod regression_tests {
    use super::*;

    #[test]
    fn lighting_options_use_studio_wire_names() {
        let payload = json!({
            "emissiveLights": true,
            "emissiveLightScale": 0.25,
            "maxSurfaceLights": 12,
        });
        let options = options_from(&payload);
        assert_eq!(options.emissive_lights, Some(true));
        assert_eq!(options.emissive_light_scale, 0.25);
        assert_eq!(options.max_surface_lights, Some(12));
        let output = options_to(&options);
        for key in ["emissiveLights", "emissiveLightScale", "maxSurfaceLights"] {
            assert_eq!(output[key], payload[key], "{key}");
        }
    }

    #[test]
    fn colliders_option_crosses_wire() {
        let options = options_from(&json!({ "colliders": false }));
        assert!(!options.colliders);
        assert_eq!(options_to(&options)["colliders"], json!(false));
        assert!(!same_options(&options, &ImportOptions::default()));
        assert!(options_from(&json!({})).colliders);
    }

    #[test]
    fn source_lighting_controls_remain_available_when_disabled() {
        use asterune_mesh_import::{ImportedCamera, ImportedLight, LightKind};
        let mut scene = asterune_mesh_import::read_bytes(
            b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
            SourceFormat::Obj,
            None,
            "Triangle",
        )
        .unwrap();
        let light = ImportedLight {
            name: "Lamp".into(),
            node: 0,
            kind: LightKind::Point,
            color: [1.0; 3],
            intensity: 1.0,
            range: None,
            shadows: true,
            direction: glam::Vec3::NEG_Y,
        };
        scene.lights = vec![
            light.clone(),
            ImportedLight {
                kind: LightKind::Directional,
                ..light
            },
        ];
        scene.cameras.push(ImportedCamera {
            name: "View".into(),
            node: 0,
            fov: 60.0,
            forward: glam::Vec3::NEG_Z,
            up: glam::Vec3::Y,
        });
        let mut job = ImportJob {
            path: "triangle.obj".into(),
            bytes: 0,
            started: Instant::now(),
            reader: None,
            scene: Some(Ok(std::sync::Arc::new(scene))),
            options: ImportOptions {
                lights: false,
                cameras: false,
                environment: Some(false),
                ..Default::default()
            },
            plan: None,
            planning: None,
            revision: 0,
        };
        let tasks = Tasks::default();
        let deadline = Instant::now() + asterune_platform::time::Duration::from_secs(10);
        let state = loop {
            let state = job.state(&tasks);
            if state["stage"] != "reading" {
                break state;
            }
            assert!(Instant::now() < deadline);
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        };
        assert_eq!(state["stage"], "ready", "{state}");
        assert_eq!(state["lights"], 0);
        assert_eq!(state["cameras"], 0);
        assert_eq!(state["sun"], false);
        assert_eq!(state["lightsInFile"], 1);
        assert_eq!(state["camerasInFile"], 1);
        assert_eq!(state["sunInFile"], true);
    }
}

impl StudioHost {
    pub(super) fn import_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "import.formats" => Ok(import::capabilities(&self.import_formats())),
            "import.choose" => {
                if self.model_import.chooser.borrow().is_some() {
                    return Ok(json!({ "stage": "choosing" }));
                }
                let extra: Vec<(String, Vec<String>)> = payload
                    .array("filters")
                    .map(|filters| {
                        filters
                            .iter()
                            .filter_map(|filter| {
                                let label = filter.text("label")?.to_owned();
                                let extensions = filter
                                    .array("extensions")?
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(|extension| {
                                        extension.trim_start_matches('.').to_ascii_lowercase()
                                    })
                                    .collect();
                                Some((label, extensions))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                #[cfg(test)]
                let queued = self.model_import.next_choice.borrow_mut().take();
                #[cfg(not(test))]
                let queued: Option<Vec<PathBuf>> = None;
                let chooser = match queued {
                    Some(paths) => Dialog::Answered(Some(paths)),
                    None => import::choose_files(
                        tr!("common.actions.import"),
                        import::import_filters(&self.import_formats(), extra),
                        self.model_import.directory.borrow().as_deref(),
                    ),
                };
                *self.model_import.chooser.borrow_mut() = Some(chooser);
                Ok(json!({ "stage": "choosing" }))
            }
            "import.chosen" => {
                let mut slot = self.model_import.chooser.borrow_mut();
                let Some(chooser) = slot.as_mut() else {
                    return Ok(json!({ "stage": "idle" }));
                };
                match chooser.poll() {
                    Answer::Waiting => Ok(json!({ "stage": "choosing" })),
                    Answer::Chosen(paths) if !paths.is_empty() => {
                        *slot = None;
                        if let Some(directory) = paths[0].parent() {
                            *self.model_import.directory.borrow_mut() =
                                Some(directory.to_path_buf());
                        }
                        Ok(json!({
                            "stage": "chosen",
                            "paths": paths
                                .iter()
                                .map(|path| path.display().to_string())
                                .collect::<Vec<_>>(),
                        }))
                    }
                    Answer::Chosen(_) | Answer::Cancelled => {
                        *slot = None;
                        Ok(json!({ "stage": "cancelled" }))
                    }
                }
            }
            "import.route" => {
                let paths: Vec<PathBuf> = payload
                    .array("paths")
                    .map(|paths| {
                        paths
                            .iter()
                            .filter_map(Value::as_str)
                            .map(PathBuf::from)
                            .collect()
                    })
                    .unwrap_or_default();
                let claims: Vec<String> = payload
                    .array("claims")
                    .map(|claims| {
                        claims
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|claim| claim.trim_start_matches('.').to_ascii_lowercase())
                            .collect()
                    })
                    .unwrap_or_default();
                let groups = import::route::route(&paths, &claims);
                Ok(import::route::describe(&groups, &claims))
            }
            "import.open" => {
                let path = payload
                    .text("path")
                    .ok_or_else(|| "import.open expects a path".to_owned())?;
                let key = payload.text("key").unwrap_or("").to_owned();
                self.begin_import(std::path::Path::new(path), payload)
                    .inspect_err(|error| {
                        let name = std::path::Path::new(path)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        self.model_import.jobs.borrow_mut().insert(
                            key,
                            import::Import::Refused {
                                name,
                                error: error.clone(),
                            },
                        );
                    })
            }
            "import.insertFile" => {
                let path = payload
                    .text("path")
                    .ok_or_else(|| "import.insertFile expects a path".to_owned())?;
                self.insert_instance_file(std::path::Path::new(path))
            }
            "import.state" => Ok(self.import_state(payload)),
            "import.close" => {
                let mut jobs = self.model_import.jobs.borrow_mut();
                match payload.text("key") {
                    Some(key) => {
                        jobs.remove(key);
                    }
                    None => jobs.clear(),
                }
                Ok(Value::Null)
            }
            other => Err(unknown_method(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities_fixture() -> Capabilities {
        Capabilities {
            native: vec![SourceFormat::Glb, SourceFormat::Obj],
            bridged: vec![SourceFormat::Blend],
            blender: None,
        }
    }

    #[test]
    fn bridged_formats_unavailable_without_blender() {
        let value = capabilities(&capabilities_fixture());
        let formats = value["formats"].as_array().expect("formats");
        assert_eq!(formats.len(), 3);
        let blend = formats
            .iter()
            .find(|format| format["label"] == "Blender")
            .expect("blend is listed");
        assert_eq!(blend["available"], json!(false));
        assert_eq!(blend["needsBlender"], json!(true));
        assert_eq!(value["blender"]["found"], json!(false));
        assert!(
            value["blender"]["hint"]
                .as_str()
                .expect("a hint")
                .contains(asterune_env::BLENDER.name())
        );
    }

    #[test]
    fn import_options_round_trip() {
        let sent = json!({
            "scale": 2.0,
            "fit": 30.0,
            "grouping": "material",
            "rebuild": false,
            "up": "z",
            "materials": false,
            "anchored": false,
        });
        let options = options_from(&sent);
        assert_eq!(options.scale, 2.0);
        assert_eq!(options.fit, Some(30.0));
        assert_eq!(options.grouping, Grouping::ByMaterial);
        assert_eq!(options.polygons, Polygons::Keep);
        assert_eq!(options.up, Some(UpAxis::Z));
        assert!(!options.materials);
        assert!(!options.anchored);

        let back = options_to(&options);
        assert_eq!(back["grouping"], json!("material"));
        assert_eq!(back["up"], json!("z"));
        assert_eq!(back["rebuild"], json!(false));
    }

    #[test]
    fn zero_scale_uses_default() {
        let options = options_from(&json!({ "scale": 0.0, "fit": 0.0 }));
        assert_eq!(options.scale, 1.0, "a scale of zero is somebody mid-type");
        assert_eq!(options.fit, None);
    }

    #[test]
    fn import_job_reports_read_error() {
        let root = asterune_testkit::scratch_path("job-bad");
        let _ = asterune_platform::fs::remove_dir_all(&root);
        asterune_platform::fs::create_dir_all(&root).expect("made");
        let file = root.join("empty.obj");
        asterune_platform::fs::write(&file, "# nothing at all\n").expect("wrote");

        let tasks = Tasks::default();
        let mut job = ImportJob::start(
            &tasks,
            &file,
            ImportOptions::default(),
            crate::tasks::Owner::Studio,
        );
        let mut state = job.state(&tasks);
        for _ in 0..500 {
            if state["stage"] != json!("reading") {
                break;
            }
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(2));
            state = job.state(&tasks);
        }
        assert_eq!(state["stage"], json!("failed"), "{state}");
        assert!(
            state["error"]
                .as_str()
                .expect("a reason")
                .contains("vertices"),
            "{state}"
        );
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }
}

impl StudioHost {
    pub(super) fn place_model_in_background(
        &self,
        payload: &Value,
        parent: Option<asterune_game_core::instance::InstanceId>,
    ) -> Result<Value, String> {
        let key = payload.text("key").unwrap_or("");
        let plan = {
            let mut jobs = self.model_import.jobs.borrow_mut();
            let Some(Import::Reading(job)) = jobs.get_mut(key) else {
                return Err(tr!("document.labels.no_model_selected_import"));
            };
            let options = options_from(payload);
            if !same_options(job.options(), &options) {
                job.set_options(options);
            }
            match job.take_plan(&self.tasks) {
                Some(Ok(plan)) => plan,
                Some(Err(error)) => return Err(format!("{error:#}")),
                None => return Err(tr!("document.labels.model_loading_progress")),
            }
        };
        self.model_import.jobs.borrow_mut().remove(key);
        let offset = super::document::model_offset(&plan, super::document::Surface::read(payload));
        let assets_root = crate::library::root(&self.project.borrow());
        let name = plan.report.name.clone();
        let textured = !plan.textures.is_empty() || plan.environment.is_some();
        let mut spec = self
            .task(
                "import.place",
                tr!("tasks.titles.placing_name", name = name.as_str()),
            )
            .icon("import")
            .detail(plan.report.summary());
        if textured {
            spec = spec.claim("assets").writes();
        }
        let id = self.run_document_task(
            spec,
            move |_: &StudioHost| {
                Ok(move |ctx: &crate::tasks::TaskContext| {
                    if textured {
                        ctx.stage(tr!("tasks.stages.writing_textures"));
                        asterune_studio_document::asset_store::import_model_textures::<
                            crate::i18n::StudioPolicy,
                        >(&assets_root, &plan)?;
                    }
                    ctx.checkpoint()?;
                    ctx.stage(tr!("tasks.stages.placing_objects"));
                    Ok(plan)
                })
            },
            move |host: &StudioHost, plan: ImportPlan| {
                let placed = host
                    .project
                    .borrow_mut()
                    .document_mut()
                    .place_imported_model(&plan, parent, Pose::at(offset))
                    .map_err(|error| {
                        host.refuse(&tr!(
                            "animation.messages.command_failed_problem",
                            command = "importModel",
                            problem = format!("{error:#}")
                        ));
                        crate::tasks::TaskError::from(error)
                    })?;
                host.project.borrow_mut().lay_out_import(placed.root);
                host.announce_document();
                host.push(json!({ "kind": "imported", "ids": [placed.root] }));
                Ok(crate::tasks::Commit::said(plan.report.summary()))
            },
        );
        Ok(json!({ "pending": true, "task": id, "name": name }))
    }
}

#[derive(Default)]
pub(in crate::host) struct ImportState {
    pub(super) jobs: std::cell::RefCell<std::collections::HashMap<String, Import>>,
    pub(super) formats: std::cell::RefCell<Option<std::rc::Rc<asterune_mesh_import::Capabilities>>>,
    pub(super) directory: std::cell::RefCell<Option<std::path::PathBuf>>,
    pub(super) chooser: std::cell::RefCell<Option<Dialog<Vec<std::path::PathBuf>>>>,
    pub(super) dropped: std::cell::RefCell<Vec<std::path::PathBuf>>,
    pub(super) hovering: std::cell::Cell<bool>,
    #[cfg(test)]
    pub(super) next_choice: std::cell::RefCell<Option<Vec<std::path::PathBuf>>>,
}
