use asterune_core_types::assets::{self, AssetPath};
use asterune_game_core::Payload;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};
use asterune_game_core::reflection::Variant;
use serde_json::{Value, json};

use crate::i18n::tr;
use crate::library;

#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceProblem {
    pub owner: InstanceId,
    pub property: String,
    pub code: &'static str,
    pub text: String,
    pub error: bool,
}

fn service_of(arena: &InstanceArena, root: InstanceId, id: InstanceId) -> Option<ClassId> {
    let mut at = id;
    while let Some(parent) = arena.get(at).and_then(|node| node.parent) {
        if parent == root {
            return arena.get(at).map(|node| node.class);
        }
        at = parent;
    }
    None
}

fn local_file(value: &str) -> bool {
    let value = value.trim();
    value.starts_with("file://")
        || value.starts_with('/')
        || value.starts_with('\\')
        || value
            .as_bytes()
            .get(1..3)
            .is_some_and(|rest| rest == b":\\" || rest == b":/")
}

pub fn content_accepts(
    class: ClassId,
    property: &str,
) -> (&'static [&'static str], &'static [&'static str]) {
    match (class, property) {
        (ClassId::Sound, _) => (&["audio"], &[]),
        (ClassId::VideoFrame, "Asset") => (&["video"], &[]),
        (ClassId::ParticleEmitter, "Texture") => (&["image"], &["particle"]),
        (
            ClassId::PointLight | ClassId::SpotLight | ClassId::SurfaceLight | ClassId::AreaLight,
            "Texture",
        ) => (&["image"], &["cookie"]),
        (_, "IesProfile") => (&["lightProfile"], &["lightProfile"]),
        (_, "FontFace") => (&["font"], &[]),
        (_, "LookupTable") => (&["colorGrade", "lutStrip"], &["colorGrade"]),
        (_, "NormalMap") => (&["image"], &["normalMap"]),
        (_, "DecalProjector.SurfaceMap") => (&["image"], &["surfaceMap"]),
        (_, "AnimationId") => (&[], &[]),
        (
            _,
            "LightProbeVolume.BakedLighting" | "ReflectionProbe.BakedLighting" | "BakedLighting",
        ) => (&["bakedLighting"], &[]),
        (_, "FogVolume.DensityTexture") => (&["volumeTexture", "image"], &[]),
        _ => (&["image"], &["image"]),
    }
}

pub(crate) fn check_scene(
    arena: &InstanceArena,
    library: &std::path::Path,
) -> Vec<ReferenceProblem> {
    arena
        .iter()
        .find(|node| node.parent.is_none() && node.class == ClassId::DataModel)
        .map(|root| check(arena, root.id, library, &mut library::SlotCache::default()))
        .unwrap_or_default()
}

pub fn check(
    arena: &InstanceArena,
    root: InstanceId,
    library: &std::path::Path,
    cache: &mut library::SlotCache,
) -> Vec<ReferenceProblem> {
    let mut found = Vec::new();
    for node in arena.iter() {
        let slots = cache.slots(arena, node.id);
        let attributes = instance_attributes(node);
        check_node(
            arena,
            root,
            library,
            node.id,
            &slots,
            &attributes,
            &mut found,
        );
    }
    found
}

fn instance_attributes(
    node: &asterune_game_core::instance::InstanceNode,
) -> Vec<(String, InstanceId)> {
    node.attributes
        .iter()
        .filter_map(|(name, value)| match value {
            Variant::Instance(Some(target)) => Some((name.clone(), *target)),
            _ => None,
        })
        .collect()
}

fn check_node(
    arena: &InstanceArena,
    root: InstanceId,
    library: &std::path::Path,
    id: InstanceId,
    slots: &[asterune_game_core::reflection::ReferenceSlot],
    attributes: &[(String, InstanceId)],
    found: &mut Vec<ReferenceProblem>,
) {
    if slots.is_empty() && attributes.is_empty() {
        return;
    }
    let Some(node) = arena.get(id) else {
        return;
    };
    let service = service_of(arena, root, id);
    if service == Some(ClassId::EngineUI) || service.is_none() {
        return;
    }
    let client_visible =
        service.is_some_and(asterune_game_core::world::instance_replica::replicates_to_clients);
    for slot in slots {
        let mut report = |code: &'static str, text: String| {
            found.push(ReferenceProblem {
                owner: id,
                property: slot.name.to_owned(),
                code,
                text,
                error: false,
            });
        };
        match &slot.value {
            Variant::Instance(Some(target)) if slot.name != "Parent" => {
                if let Some((code, text)) =
                    target_problem(arena, root, client_visible, *target, slot.label)
                {
                    report(code, text);
                }
            }
            Variant::ContentId(value) => {
                let value = value.trim();
                if value.is_empty() {
                    continue;
                }
                if local_file(value) {
                    report(
                        "local-file",
                        tr!(
                            "diagnostics.references.local_file",
                            property = slot.label,
                            value = value
                        ),
                    );
                    continue;
                }
                if !value.starts_with(assets::SCHEME) {
                    continue;
                }
                let Ok(path) = AssetPath::parse(value) else {
                    report(
                        "missing-asset",
                        tr!(
                            "diagnostics.references.missing_asset",
                            property = slot.label,
                            asset = value
                        ),
                    );
                    continue;
                };
                let present = assets::resolve(library, &path)
                    .is_ok_and(|file| asterune_platform::fs::exists(&file));
                if !present {
                    report(
                        "missing-asset",
                        tr!(
                            "diagnostics.references.missing_asset",
                            property = slot.label,
                            asset = path.name()
                        ),
                    );
                    continue;
                }
                let (kinds, _) = content_accepts(node.class, slot.name);
                let kind = path.kind().id();
                let strip = kind == "image" && kinds.contains(&"lutStrip");
                if !kinds.is_empty() && !kinds.contains(&kind) && !strip {
                    report(
                        "wrong-asset-kind",
                        tr!(
                            "diagnostics.references.wrong_kind",
                            property = slot.label,
                            asset = path.name(),
                            kind = path.kind().label().to_lowercase()
                        ),
                    );
                }
            }
            _ => {}
        }
    }
    for (name, target) in attributes {
        let label = format!("@{name}");
        if let Some((code, text)) = target_problem(arena, root, client_visible, *target, &label) {
            found.push(ReferenceProblem {
                owner: id,
                property: label,
                code,
                text,
                error: false,
            });
        }
    }
}

#[derive(Default)]
pub struct ReferenceIndex {
    seen: Option<InstanceArena>,
    checked: std::collections::BTreeMap<InstanceId, Checked>,
    assets: std::collections::HashMap<InstanceId, Vec<(String, String)>>,
    scripted: std::collections::HashMap<InstanceId, Vec<library::ScriptReference>>,
    kinds: std::collections::HashMap<InstanceId, Vec<&'static str>>,
    counts: std::collections::HashMap<&'static str, usize>,
    buried: Option<(InstanceArena, std::collections::HashMap<InstanceId, Read>)>,
}

#[derive(Default)]
struct Read {
    checked: Option<Checked>,
    assets: Option<Vec<(String, String)>>,
    scripted: Option<Vec<library::ScriptReference>>,
    kinds: Vec<&'static str>,
}

fn read_node(arena: &InstanceArena, id: InstanceId) -> Option<Read> {
    let node = arena.get(id)?;
    let slots = asterune_game_core::reflection::reference_slots(arena, id);
    let assets = library::node_references(arena, id, &slots);
    let scripted = library::source_references(arena, node);
    let slots: Vec<_> = slots
        .into_iter()
        .filter(|slot| match &slot.value {
            Variant::Instance(Some(_)) => slot.name != "Parent",
            Variant::ContentId(value) => !value.trim().is_empty(),
            _ => false,
        })
        .collect();
    let attributes = instance_attributes(node);
    Some(Read {
        checked: (!slots.is_empty() || !attributes.is_empty())
            .then_some(Checked { slots, attributes }),
        assets: (!assets.is_empty()).then_some(assets),
        scripted: (!scripted.is_empty()).then_some(scripted),
        kinds: std::iter::once(node.class.name())
            .chain(arena.builtin_kinds(id).into_iter().map(|kind| kind.name()))
            .collect(),
    })
}

const BURY_FROM: usize = 256;

struct Checked {
    slots: Vec<asterune_game_core::reflection::ReferenceSlot>,
    attributes: Vec<(String, InstanceId)>,
}

impl ReferenceIndex {
    pub fn check(
        &mut self,
        arena: &InstanceArena,
        root: InstanceId,
        library: &std::path::Path,
    ) -> Vec<ReferenceProblem> {
        self.update(arena);
        let mut found = Vec::new();
        for (id, held) in &self.checked {
            check_node(
                arena,
                root,
                library,
                *id,
                &held.slots,
                &held.attributes,
                &mut found,
            );
        }
        found
    }

    pub fn tally(&mut self, arena: &InstanceArena, paths: &[String]) -> Vec<library::Uses> {
        self.update(arena);
        library::tally_of(
            paths,
            self.assets.values().flatten().map(|(_, value)| value),
            self.scripted.values().flatten(),
        )
    }

    pub fn users(
        &mut self,
        arena: &InstanceArena,
        path: &str,
    ) -> (Vec<(InstanceId, String)>, Vec<InstanceId>) {
        self.update(arena);
        let target = format!(
            "{}{}",
            assets::SCHEME,
            path.trim_start_matches(assets::SCHEME)
        );
        let names = |value: &str| assets::names_entry(value, &target);
        let mut properties: Vec<(InstanceId, String)> = self
            .assets
            .iter()
            .flat_map(|(id, held)| {
                held.iter()
                    .filter(|(_, value)| names(value))
                    .map(|(property, _)| (*id, property.clone()))
            })
            .collect();
        properties.sort_by_key(|(id, _)| *id);
        let mut scripts: Vec<InstanceId> = self
            .scripted
            .iter()
            .filter(|(_, held)| held.iter().any(|reference| reference.could_name(path)))
            .map(|(id, _)| *id)
            .collect();
        scripts.sort_unstable();
        (properties, scripts)
    }

    pub fn module_problems(
        &mut self,
        arena: &InstanceArena,
        runtime: &asterune_build::Runtime,
    ) -> Vec<ReferenceProblem> {
        self.update(arena);
        let held = asterune_build::content::check_all(
            runtime,
            self.counts.iter().map(|(name, count)| (*name, *count)),
        );
        if held.is_empty() {
            return Vec::new();
        }
        module_problems(arena, runtime)
    }

    fn update(&mut self, arena: &InstanceArena) {
        if self
            .seen
            .as_ref()
            .is_some_and(|seen| !arena.shares_nodes_with(seen))
        {
            *self = Self::default();
        }
        match self.seen.take() {
            Some(seen) => {
                let differences = arena.differences(&seen);
                if differences.only_there.len() >= BURY_FROM {
                    let mut buried =
                        std::collections::HashMap::with_capacity(differences.only_there.len());
                    for id in differences.only_there {
                        buried.insert(id, self.take(id));
                    }
                    self.buried = Some((seen, buried));
                } else {
                    for id in differences.only_there {
                        self.forget(id);
                    }
                }
                for id in differences.written {
                    self.forget(id);
                    self.read(arena, id);
                }
                for id in differences.only_here {
                    self.forget(id);
                    let restored = self.buried.as_mut().and_then(|(from, buried)| {
                        arena
                            .same_node(from, id)
                            .then(|| buried.remove(&id))
                            .flatten()
                    });
                    match restored {
                        Some(read) => self.put(id, read),
                        None => self.read(arena, id),
                    }
                }
            }
            None => {
                use rayon::prelude::*;
                let ids: Vec<InstanceId> = arena.iter().map(|node| node.id).collect();
                let reads: Vec<(InstanceId, Read)> = ids
                    .par_iter()
                    .filter_map(|&id| read_node(arena, id).map(|read| (id, read)))
                    .collect();
                for (id, read) in reads {
                    self.put(id, read);
                }
            }
        }
        self.seen = Some(arena.share());
    }

    fn forget(&mut self, id: InstanceId) {
        self.take(id);
    }

    fn take(&mut self, id: InstanceId) -> Read {
        let kinds = self.kinds.remove(&id).unwrap_or_default();
        for kind in &kinds {
            if let Some(count) = self.counts.get_mut(kind) {
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(kind);
                }
            }
        }
        Read {
            checked: self.checked.remove(&id),
            assets: self.assets.remove(&id),
            scripted: self.scripted.remove(&id),
            kinds,
        }
    }

    fn put(&mut self, id: InstanceId, read: Read) {
        if let Some(checked) = read.checked {
            self.checked.insert(id, checked);
        }
        if let Some(assets) = read.assets {
            self.assets.insert(id, assets);
        }
        if let Some(scripted) = read.scripted {
            self.scripted.insert(id, scripted);
        }
        for kind in &read.kinds {
            *self.counts.entry(kind).or_insert(0) += 1;
        }
        self.kinds.insert(id, read.kinds);
    }

    fn read(&mut self, arena: &InstanceArena, id: InstanceId) {
        if let Some(read) = read_node(arena, id) {
            self.put(id, read);
        }
    }
}

fn target_problem(
    arena: &InstanceArena,
    root: InstanceId,
    client_visible: bool,
    target: InstanceId,
    label: &str,
) -> Option<(&'static str, String)> {
    let Some(held) = arena.get(target) else {
        return Some((
            "missing-target",
            tr!("diagnostics.references.missing_target", property = label),
        ));
    };
    let hidden = service_of(arena, root, target).filter(|service| *service == ClassId::Server)?;
    client_visible.then(|| {
        (
            "server-only-target",
            tr!(
                "diagnostics.references.server_only",
                property = label,
                target = held.name.as_str(),
                service = hidden.name()
            ),
        )
    })
}

pub fn module_problems(
    arena: &InstanceArena,
    runtime: &asterune_build::Runtime,
) -> Vec<ReferenceProblem> {
    let counts = crate::export::preflight::class_counts(arena);
    let missing = asterune_build::content::check_all(
        runtime,
        counts.iter().map(|(class, count)| (*class, *count)),
    );
    if missing.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for node in arena.iter() {
        let class = node.class.name();
        let Some(missing) = missing
            .iter()
            .find(|missing| missing.classes.contains_key(class))
        else {
            continue;
        };
        if !counts.contains_key(class) {
            continue;
        }
        if arena
            .full_name(node.id)
            .is_some_and(|path| path.starts_with("EngineUI"))
        {
            continue;
        }
        let single = asterune_build::content::Missing {
            classes: std::iter::once((class.to_owned(), 1)).collect(),
            ..missing.clone()
        };
        found.push(ReferenceProblem {
            owner: node.id,
            property: String::new(),
            code: "module-missing",
            text: format!("{single}. {}", single.fix(runtime.language)),
            error: single.is_error(),
        });
    }
    found
}

pub fn groups(arena: &InstanceArena, problems: &[ReferenceProblem]) -> Vec<Value> {
    let mut owners: Vec<InstanceId> = problems.iter().map(|problem| problem.owner).collect();
    owners.dedup();
    let mut groups: Vec<Value> = owners
        .into_iter()
        .filter_map(|owner| {
            let node = arena.get(owner)?;
            let rows: Vec<Value> = problems
                .iter()
                .filter(|problem| problem.owner == owner)
                .map(|problem| {
                    json!({
                        "line": 0,
                        "column": 0,
                        "endLine": 0,
                        "endColumn": 0,
                        "severity": if problem.error { "error" } else { "warning" },
                        "code": problem.code,
                        "text": problem.text,
                        "property": problem.property,
                        "fixes": if problem.code == "module-missing" {
                            json!([
                                { "id": "add-astra-module", "label": crate::i18n::tr!("diagnostics.actions.add_astra_module") },
                                { "id": "remove-instance", "label": crate::i18n::tr!("diagnostics.actions.remove_instance") },
                            ])
                        } else {
                            json!([])
                        },
                    })
                })
                .collect();
            Some(json!({
                "id": owner,
                "script": node.name,
                "class": node.class.name(),
                "path": arena.full_name(owner).unwrap_or_else(|| node.name.clone()),
                "kind": "instance",
                "errors": problems.iter().filter(|p| p.owner == owner && p.error).count(),
                "warnings": problems.iter().filter(|p| p.owner == owner && !p.error).count(),
                "infos": 0,
                "hints": 0,
                "problems": rows,
            }))
        })
        .collect();
    groups.sort_by(|a, b| a.text("path").cmp(&b.text("path")));
    groups
}
