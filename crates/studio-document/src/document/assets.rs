use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::assets::{AssetKind, AssetPath, MaterialAsset};
use asterune_game_core::baked_lighting::{self, BakeKind};
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::object::ComponentKind;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::reflection::{self, EnumValue, Variant};
use asterune_game_core::world::World;
use asterune_game_core::{assets, enums};

use super::Document;
use crate::insert;
use crate::text::{Policy, tr};

const IMAGE_PROPERTIES: [&str; 2] = ["Image", "Texture"];
const SKY_FACES: [&str; 6] = [
    "Sky.SkyboxBk",
    "Sky.SkyboxDn",
    "Sky.SkyboxFt",
    "Sky.SkyboxLf",
    "Sky.SkyboxRt",
    "Sky.SkyboxUp",
];
const SOUND_PROPERTIES: [&str; 1] = ["Asset"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppliedAsset {
    pub changed: Vec<InstanceId>,
    pub created: Vec<InstanceId>,
}

fn content_properties(arena: &InstanceArena, id: InstanceId) -> Vec<String> {
    reflection::slots(arena, id)
        .into_iter()
        .filter(|slot| slot.writable() && matches!(slot.value, Variant::ContentId(_)))
        .map(|slot| slot.name.to_owned())
        .collect()
}

fn is_mesh(arena: &InstanceArena, id: InstanceId) -> bool {
    arena.object(id).is_some_and(|object| {
        object.renderable.is_some()
            && object.geometry.as_ref().is_some_and(|geometry| {
                !matches!(
                    geometry.source,
                    asterune_game_core::instance::object::GeometrySource::Primitive(_)
                )
            })
    })
}

fn is_part(arena: &InstanceArena, id: InstanceId) -> bool {
    arena
        .object(id)
        .is_some_and(|object| object.geometry.is_some() && object.renderable.is_some())
}

fn is_gui_container(arena: &InstanceArena, id: InstanceId) -> bool {
    arena.get(id).is_some_and(|node| {
        matches!(
            node.component,
            InstanceComponent::GuiLayer(_) | InstanceComponent::GuiObject(_)
        )
    })
}

pub(super) fn write(
    arena: &mut InstanceArena,
    id: InstanceId,
    property: &str,
    value: Variant,
) -> Result<()> {
    reflection::write(arena, id, property, value).map_err(|error| anyhow!("{error}"))
}

impl<P: Policy> Document<P> {
    pub fn use_baked_material(
        &mut self,
        label: &str,
        id: InstanceId,
        maps: &[(&str, String)],
    ) -> Result<bool> {
        if !self
            .arena()
            .object(id)
            .is_some_and(|object| object.renderable.is_some())
        {
            return Ok(false);
        }
        let maps: Vec<(String, String)> = maps
            .iter()
            .map(|(map, image)| ((*map).to_owned(), image.clone()))
            .collect();
        self.edit(label, move |arena| {
            arena.edit_builtin(
                id,
                asterune_game_core::instance::object::ComponentKind::Renderable,
                |object| {
                    if let Some(look) = object.renderable.as_mut() {
                        look.wear_baked(&maps);
                    }
                },
            );
            Ok(true)
        })
    }

    pub fn use_far_look(
        &mut self,
        label: &str,
        id: InstanceId,
        maps: &[(&str, String)],
        level: u8,
    ) -> Result<bool> {
        use asterune_game_core::instance::object::{BuiltinComponent, ComponentKind, FarLook};
        if !self
            .arena()
            .object(id)
            .is_some_and(|object| object.renderable.is_some())
        {
            return Ok(false);
        }
        let look = FarLook::from_maps(level.max(1), maps);
        self.edit(label, move |arena| {
            if arena
                .object(id)
                .is_some_and(|object| object.far_look().is_some())
            {
                arena
                    .remove_builtin(id, ComponentKind::FarLook)
                    .map_err(|error| anyhow!("{error:?}"))?;
            }
            arena
                .add_builtin(id, BuiltinComponent::FarLook(look))
                .map_err(|error| anyhow!("{error:?}"))?;
            Ok(true)
        })
    }

    pub fn use_surface_maps(
        &mut self,
        label: &str,
        id: InstanceId,
        maps: &[(&str, String)],
    ) -> Result<bool> {
        if !self
            .arena()
            .object(id)
            .is_some_and(|object| object.renderable.is_some())
        {
            return Ok(false);
        }
        let maps: Vec<(String, String)> = maps
            .iter()
            .map(|(map, image)| ((*map).to_owned(), image.clone()))
            .collect();
        self.edit(label, move |arena| {
            arena.edit_builtin(
                id,
                asterune_game_core::instance::object::ComponentKind::Renderable,
                |object| {
                    let Some(look) = object.renderable.as_mut() else {
                        return;
                    };
                    let surface = look.surface.get_or_insert_with(Default::default);
                    for (map, image) in &maps {
                        if let Some(held) = surface.map_mut(map) {
                            held.clone_from(image);
                        }
                    }
                },
            );
            Ok(true)
        })
    }

    pub fn use_asset(
        &mut self,
        root: &std::path::Path,
        path: &AssetPath,
        targets: &[InstanceId],
    ) -> Result<AppliedAsset> {
        let content = path.content_id();
        let stem = path.stem().to_owned();
        let kind = path.kind();
        let base = if kind == AssetKind::Material {
            Some(material_base::<P>(root, path)?)
        } else {
            None
        };
        let bake_of = (kind == AssetKind::BakedLighting)
            .then(|| asterune_platform::fs::read(path.join(root)).ok())
            .flatten()
            .and_then(|bytes| match baked_lighting::peek(&bytes).ok()?.0 {
                BakeKind::ProbeGrid => Some(ComponentKind::LightProbeVolume),
                BakeKind::ReflectionCube => Some(ComponentKind::ReflectionProbe),
                BakeKind::Lightmaps => None,
            });
        let graph_maps = if kind == AssetKind::TextureGraph {
            let bytes = asterune_platform::fs::read(path.join(root))
                .with_context(|| format!("failed to read {}", path.name()))?;
            asterune_texture_graph::Graph::parse(&bytes)
                .map_err(|error| anyhow!("{}: {error}", path.name()))?
                .surface_outputs()
        } else {
            Vec::new()
        };
        if targets.is_empty() && !matches!(kind, AssetKind::Audio | AssetKind::ColorGrade) {
            bail!(
                "{}",
                tr!(
                    P,
                    "assets.actions.select_value_apply_path",
                    value = match kind {
                        AssetKind::Image | AssetKind::TextureGraph =>
                            "a part, a decal or an interface",
                        AssetKind::LightProfile => "a light",
                        AssetKind::Font => "a text label, button or box",
                        AssetKind::Video => "a part, an interface or a video frame",
                        AssetKind::BakedLighting => "a light probe volume or reflection probe",
                        AssetKind::VolumeTexture => "a fog volume",
                        _ => "the parts",
                    },
                    path = path.name()
                )
            );
        }
        let targets = targets.to_vec();
        let label = self.use_label(path.name(), &targets);
        self.edit(label, move |arena| {
            let mut applied = AppliedAsset::default();
            match kind {
                AssetKind::Bake => {
                    bail!("cannot apply bake asset directly to instances; run Bake Again to update its maps")
                }
                AssetKind::Image => use_image::<P>(arena, &targets, &content, &stem, &mut applied)?,
                AssetKind::TextureGraph => use_texture_graph::<P>(
                    arena,
                    &targets,
                    &content,
                    &stem,
                    &graph_maps,
                    &mut applied,
                )?,
                AssetKind::Audio => use_audio::<P>(arena, &targets, &content, &stem, &mut applied)?,
                AssetKind::Material => use_material::<P>(
                    arena,
                    &targets,
                    &content,
                    base.expect("read above"),
                    &mut applied,
                )?,
                AssetKind::LightProfile => {
                    use_light_profile::<P>(arena, &targets, &content, &mut applied)?
                }
                AssetKind::ColorGrade => {
                    use_color_grade::<P>(arena, &targets, &content, &mut applied)?
                }
                AssetKind::Font => use_font::<P>(arena, &targets, &content, &mut applied)?,
                AssetKind::Video => use_video::<P>(arena, &targets, &content, &stem, &mut applied)?,
                AssetKind::BakedLighting => {
                    for id in &targets {
                        let kinds: Vec<_> = arena
                            .object(*id)
                            .into_iter()
                            .flat_map(baked_lighting::object_bakes)
                            .map(|(kind, _)| kind)
                            .collect();
                        let kind = match kinds[..] {
                            [] => continue,
                            [kind] => kind,
                            _ => bake_of.unwrap_or(kinds[0]),
                        };
                        arena.edit_builtin(*id, kind, |object| {
                            baked_lighting::set_object_bake(object, kind, content.clone());
                        });
                        applied.changed.push(*id);
                    }
                }
                AssetKind::VolumeTexture => {
                    for id in &targets {
                        let set = arena.edit_builtin(*id, ComponentKind::FogVolume, |object| {
                            if let Some(fog) = object.fog_volume_mut() {
                                fog.density_texture.clone_from(&content);
                            }
                        });
                        if set.is_some() {
                            applied.changed.push(*id);
                        }
                    }
                }
            }
            Ok(applied)
        })
    }
}

fn material_base<P: Policy>(root: &std::path::Path, path: &AssetPath) -> Result<u32> {
    let directory = assets::resolve(root, path).map_err(|error| anyhow!("{error}"))?;
    let asset = MaterialAsset::read(&directory).map_err(|error| anyhow!("{error}"))?;
    enums::MATERIALS
        .iter()
        .find(|(name, _)| *name == asset.base)
        .map(|(_, value)| *value)
        .ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(P, "assets.errors.invalid_material_base", base = asset.base)
            )
        })
}

pub(super) fn create<P: Policy>(
    arena: &mut InstanceArena,
    class: ClassId,
    parent: InstanceId,
    name: &str,
) -> Result<InstanceId> {
    let instances = std::mem::take(arena);
    let mut world = World::from_instance_arena(RuntimeContext::Studio, instances)
        .with_context(|| tr!(P, "common.labels.failed_open_edit_world"))?;
    let made = (|| -> Result<InstanceId> {
        let id = world.create_instance(class).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(
                    P,
                    "document.messages.class_no_engine_constructor",
                    class = class.name()
                )
            )
        })?;
        world
            .try_set_instance_parent(id, Some(parent))
            .map_err(|refusal| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "assets.errors.cannot_place_class_location_reason",
                        class = class.name(),
                        reason = insert::parent_refusal::<P>(refusal)
                    )
                )
            })?;
        Ok(id)
    })();
    *arena = world.data_model.instances;
    let id = made?;
    write(arena, id, "Name", Variant::String(name.to_owned()))?;
    Ok(id)
}

fn use_image<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    stem: &str,
    applied: &mut AppliedAsset,
) -> Result<()> {
    for &id in targets {
        let properties = content_properties(arena, id);
        let faces: Vec<&str> = SKY_FACES
            .iter()
            .copied()
            .filter(|face| properties.iter().any(|property| property == face))
            .collect();
        if !faces.is_empty() {
            for face in faces {
                write(arena, id, face, Variant::ContentId(content.to_owned()))?;
            }
            applied.changed.push(id);
        } else if let Some(property) = IMAGE_PROPERTIES
            .iter()
            .find(|name| properties.iter().any(|property| property == *name))
        {
            write(arena, id, property, Variant::ContentId(content.to_owned()))?;
            applied.changed.push(id);
        } else if is_mesh(arena, id) {
            write(
                arena,
                id,
                "Renderable.TextureId",
                Variant::ContentId(content.to_owned()),
            )?;
            applied.changed.push(id);
        } else if is_part(arena, id) {
            let decal = create::<P>(arena, ClassId::Decal, id, stem)?;
            write(
                arena,
                decal,
                "Texture",
                Variant::ContentId(content.to_owned()),
            )?;
            applied.created.push(decal);
        } else if is_gui_container(arena, id) {
            let label = create::<P>(arena, ClassId::ImageLabel, id, stem)?;
            write(
                arena,
                label,
                "Image",
                Variant::ContentId(content.to_owned()),
            )?;
            applied.created.push(label);
        }
    }
    if applied.changed.is_empty() && applied.created.is_empty() {
        bail!(
            "{}",
            tr!(
                P,
                "assets.messages.selection_not_support_images_select_object_decal"
            )
        );
    }
    Ok(())
}

fn use_texture_graph<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    stem: &str,
    maps: &[(&'static str, String)],
    applied: &mut AppliedAsset,
) -> Result<()> {
    let mut others = Vec::new();
    for &id in targets {
        let drawn = arena
            .object(id)
            .is_some_and(|object| object.renderable.is_some());
        if !drawn || maps.is_empty() {
            others.push(id);
            continue;
        }
        arena.edit_builtin(
            id,
            asterune_game_core::instance::object::ComponentKind::Renderable,
            |object| {
                let Some(look) = object.renderable.as_mut() else {
                    return;
                };
                let surface = look.surface.get_or_insert_with(Default::default);
                for (map, output) in maps {
                    if let Some(held) = surface.map_mut(map) {
                        *held = format!("{content}#{output}");
                    }
                }
            },
        );
        applied.changed.push(id);
    }
    if !others.is_empty() {
        let mut rest = AppliedAsset::default();
        let result = use_image::<P>(arena, &others, content, stem, &mut rest);
        applied.changed.extend(rest.changed);
        applied.created.extend(rest.created);
        if applied.changed.is_empty() && applied.created.is_empty() {
            return result;
        }
    }
    Ok(())
}

fn use_video<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    stem: &str,
    applied: &mut AppliedAsset,
) -> Result<()> {
    let whole = reflection::UDimValue {
        scale: 1.0,
        offset: 0,
    };
    let filling = Variant::UDim2([whole, whole]);
    let add_frame = |arena: &mut InstanceArena, parent: InstanceId| -> Result<InstanceId> {
        let frame = create::<P>(arena, ClassId::VideoFrame, parent, stem)?;
        write(
            arena,
            frame,
            "Asset",
            Variant::ContentId(content.to_owned()),
        )?;
        write(arena, frame, "Size", filling.clone())?;
        write(arena, frame, "Autoplay", Variant::Bool(true))?;
        Ok(frame)
    };
    for &id in targets {
        if arena
            .get(id)
            .is_some_and(|node| node.class == ClassId::VideoFrame)
        {
            write(arena, id, "Asset", Variant::ContentId(content.to_owned()))?;
            applied.changed.push(id);
        } else if is_part(arena, id) {
            let screen = create::<P>(arena, ClassId::SurfaceGui, id, stem)?;
            add_frame(arena, screen)?;
            applied.created.push(screen);
        } else if is_gui_container(arena, id) {
            let frame = add_frame(arena, id)?;
            applied.created.push(frame);
        }
    }
    if applied.changed.is_empty() && applied.created.is_empty() {
        bail!(
            "{}",
            tr!(P, "assets.messages.selection_not_support_videos_object")
        );
    }
    Ok(())
}

fn use_audio<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    stem: &str,
    applied: &mut AppliedAsset,
) -> Result<()> {
    let sound_service = || {
        arena
            .iter()
            .find(|node| node.class == ClassId::Audio)
            .map(|node| node.id)
    };
    let targets: Vec<InstanceId> = if targets.is_empty() {
        vec![
            sound_service()
                .ok_or_else(|| anyhow!("{}", tr!(P, "assets.labels.place_no_sound_service")))?,
        ]
    } else {
        targets.to_vec()
    };
    for id in targets {
        let properties = content_properties(arena, id);
        if let Some(property) = SOUND_PROPERTIES
            .iter()
            .find(|name| properties.iter().any(|property| property == *name))
            && arena
                .get(id)
                .is_some_and(|node| node.class == ClassId::Sound)
        {
            write(arena, id, property, Variant::ContentId(content.to_owned()))?;
            applied.changed.push(id);
        } else {
            let sound = create::<P>(arena, ClassId::Sound, id, stem)?;
            write(
                arena,
                sound,
                "Asset",
                Variant::ContentId(content.to_owned()),
            )?;
            applied.created.push(sound);
        }
    }
    Ok(())
}

fn use_light_profile<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    applied: &mut AppliedAsset,
) -> Result<()> {
    let mut lights = Vec::new();
    for &id in targets {
        if content_properties(arena, id)
            .iter()
            .any(|name| name == "IesProfile")
        {
            lights.push(id);
            continue;
        }
        lights.extend(arena.descendants(id).into_iter().filter(|descendant| {
            content_properties(arena, *descendant)
                .iter()
                .any(|name| name == "IesProfile")
        }));
    }
    if lights.is_empty() {
        bail!(
            "{}",
            tr!(P, "assets.errors.light_profile_needs_light_object")
        );
    }
    for id in lights {
        write(
            arena,
            id,
            "IesProfile",
            Variant::ContentId(content.to_owned()),
        )?;
        applied.changed.push(id);
    }
    Ok(())
}

fn use_font<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    applied: &mut AppliedAsset,
) -> Result<()> {
    let is_text = |arena: &InstanceArena, id: InstanceId| {
        arena.get(id).is_some_and(|node| {
            matches!(
                node.class,
                ClassId::TextLabel | ClassId::TextButton | ClassId::TextBox
            )
        })
    };
    let mut texts = Vec::new();
    for &id in targets {
        if is_text(arena, id) {
            texts.push(id);
            continue;
        }
        texts.extend(
            arena
                .descendants(id)
                .into_iter()
                .filter(|descendant| is_text(arena, *descendant)),
        );
    }
    if texts.is_empty() {
        bail!("{}", tr!(P, "assets.errors.font_needs_text"));
    }
    for id in texts {
        write(
            arena,
            id,
            "FontFace",
            Variant::ContentId(content.to_owned()),
        )?;
        applied.changed.push(id);
    }
    Ok(())
}

fn use_color_grade<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    applied: &mut AppliedAsset,
) -> Result<()> {
    use asterune_game_core::instance::object::{BuiltinComponent, ComponentKind};
    let mut hosts: Vec<InstanceId> = targets
        .iter()
        .copied()
        .filter(|id| arena.has_builtin(*id, ComponentKind::ColorGrading))
        .collect();
    if hosts.is_empty() {
        let lighting = arena
            .iter()
            .find(|node| node.class == ClassId::Environment)
            .map(|node| node.id)
            .ok_or_else(|| anyhow!("{}", tr!(P, "assets.errors.place_no_lighting")))?;
        if !arena.has_builtin(lighting, ComponentKind::ColorGrading) {
            arena
                .add_builtin(
                    lighting,
                    BuiltinComponent::default_of(ComponentKind::ColorGrading),
                )
                .map_err(|error| anyhow!("{error}"))?;
        }
        hosts.push(lighting);
    }
    for id in hosts {
        write(
            arena,
            id,
            "ColorGrading.LookupTable",
            Variant::ContentId(content.to_owned()),
        )?;
        applied.changed.push(id);
    }
    Ok(())
}

fn use_material<P: Policy>(
    arena: &mut InstanceArena,
    targets: &[InstanceId],
    content: &str,
    base: u32,
    applied: &mut AppliedAsset,
) -> Result<()> {
    let mut parts: Vec<InstanceId> = Vec::new();
    for &id in targets {
        for candidate in std::iter::once(id).chain(arena.descendants(id)) {
            if is_part(arena, candidate) && !parts.contains(&candidate) {
                parts.push(candidate);
            }
        }
    }
    if parts.is_empty() {
        bail!(
            "{}",
            tr!(
                P,
                "assets.messages.no_renderables_selected_material_assignment"
            )
        );
    }
    for id in parts {
        write(
            arena,
            id,
            "Renderable.Material",
            Variant::Enum(EnumValue {
                enum_name: "Material",
                value: base,
            }),
        )?;
        write(
            arena,
            id,
            "Renderable.MaterialAsset",
            Variant::String(content.to_owned()),
        )?;
        applied.changed.push(id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::StudioDocument;

    use super::*;

    fn world_root(document: &StudioDocument) -> InstanceId {
        document
            .arena()
            .iter()
            .find(|node| node.class == ClassId::World)
            .map(|node| node.id)
            .unwrap()
    }

    fn value(document: &StudioDocument, id: InstanceId, name: &str) -> Variant {
        reflection::slots(document.arena(), id)
            .into_iter()
            .find(|slot| slot.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .value
    }

    #[test]
    fn image_asset_becomes_decal_or_texture() {
        let mut document = StudioDocument::blank();
        let part = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(world_root(&document)),
            )
            .unwrap();
        let path = AssetPath::parse("asset://images/signs/Exit.png").unwrap();

        let applied = document
            .use_asset(std::path::Path::new("/nonexistent"), &path, &[part])
            .unwrap();
        assert_eq!(applied.created.len(), 1);
        let decal = applied.created[0];
        assert_eq!(document.arena().get(decal).unwrap().class, ClassId::Decal);
        assert_eq!(document.arena().get(decal).unwrap().name, "Exit");
        assert_eq!(
            value(&document, decal, "Texture"),
            Variant::ContentId("asset://images/signs/Exit.png".into())
        );

        let other = AssetPath::parse("asset://images/signs/Enter.png").unwrap();
        let applied = document
            .use_asset(std::path::Path::new("/nonexistent"), &other, &[decal])
            .unwrap();
        assert_eq!(applied.changed, vec![decal]);
        assert!(applied.created.is_empty());
        assert_eq!(
            value(&document, decal, "Texture"),
            Variant::ContentId("asset://images/signs/Enter.png".into())
        );

        document.undo().unwrap();
        assert_eq!(
            value(&document, decal, "Texture"),
            Variant::ContentId("asset://images/signs/Exit.png".into())
        );
        document.undo().unwrap();
        assert!(document.arena().get(decal).is_none());
    }

    #[test]
    fn image_on_mesh_object_is_texture() {
        let mut document = StudioDocument::blank();
        let mesh = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Mesh,
                Some(world_root(&document)),
            )
            .unwrap();
        let path = AssetPath::parse("asset://images/rock.png").unwrap();
        let applied = document
            .use_asset(std::path::Path::new("/nonexistent"), &path, &[mesh])
            .unwrap();
        assert!(applied.created.is_empty(), "no Decal");
        assert_eq!(applied.changed, vec![mesh]);
        assert_eq!(
            value(&document, mesh, "Renderable.TextureId"),
            Variant::ContentId("asset://images/rock.png".into())
        );
    }

    #[test]
    fn light_profiles_and_color_grades_target_compatible_components() {
        let mut document = StudioDocument::blank();
        document
            .insert_instance(ClassId::Environment, Some(world_root(&document)))
            .unwrap();
        let part = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(world_root(&document)),
            )
            .unwrap();
        let lamp = document
            .insert_instance(ClassId::SpotLight, Some(part))
            .unwrap();
        let profile = AssetPath::parse("asset://lighting/Down.ies").unwrap();
        let nowhere = std::path::Path::new("/nonexistent");
        assert!(document.use_asset(nowhere, &profile, &[]).is_err());
        let applied = document.use_asset(nowhere, &profile, &[part]).unwrap();
        assert_eq!(applied.changed, vec![lamp]);
        assert_eq!(
            value(&document, lamp, "IesProfile"),
            Variant::ContentId("asset://lighting/Down.ies".into())
        );

        let grade = AssetPath::parse("asset://lighting/Dusk.cube").unwrap();
        let applied = document.use_asset(nowhere, &grade, &[]).unwrap();
        let lighting = applied.changed[0];
        assert_eq!(
            document.arena().get(lighting).unwrap().class,
            ClassId::Environment
        );
        assert!(
            applied.created.is_empty(),
            "the grade is a component, not an instance"
        );
        assert_eq!(
            value(&document, lighting, "ColorGrading.LookupTable"),
            Variant::ContentId("asset://lighting/Dusk.cube".into())
        );
        let other = AssetPath::parse("asset://lighting/Noon.cube").unwrap();
        let applied = document.use_asset(nowhere, &other, &[]).unwrap();
        assert_eq!(
            applied.changed,
            vec![lighting],
            "the place's own grade is reused"
        );
    }

    #[test]
    fn sound_asset_defaults_to_sound_service() {
        let mut document = StudioDocument::blank();
        let path = AssetPath::parse("asset://audio/music/Theme.ogg").unwrap();
        let applied = document
            .use_asset(std::path::Path::new("/nonexistent"), &path, &[])
            .unwrap();
        let sound = applied.created[0];
        let node = document.arena().get(sound).unwrap();
        assert_eq!(node.class, ClassId::Sound);
        let parent = document.arena().get(node.parent.unwrap()).unwrap();
        assert_eq!(parent.class, ClassId::Audio);
        assert_eq!(
            value(&document, sound, "Asset"),
            Variant::ContentId("asset://audio/music/Theme.ogg".into())
        );
    }

    #[test]
    fn video_drop_creates_screen_or_updates_video_frame() {
        let mut document = StudioDocument::blank();
        let path = AssetPath::parse("asset://videos/Intro.mp4").unwrap();
        let root = std::path::Path::new("/nonexistent");
        assert!(
            document.use_asset(root, &path, &[]).is_err(),
            "nowhere to show it"
        );
        let part = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(world_root(&document)),
            )
            .unwrap();
        let applied = document.use_asset(root, &path, &[part]).unwrap();
        let screen = applied.created[0];
        assert_eq!(
            document.arena().get(screen).unwrap().class,
            ClassId::SurfaceGui
        );
        let frame = document.arena().children(screen)[0];
        assert_eq!(
            document.arena().get(frame).unwrap().class,
            ClassId::VideoFrame
        );
        assert_eq!(
            value(&document, frame, "Asset"),
            Variant::ContentId("asset://videos/Intro.mp4".into())
        );
        assert_eq!(value(&document, frame, "Autoplay"), Variant::Bool(true));

        let other = AssetPath::parse("asset://videos/Outro.webm").unwrap();
        let applied = document.use_asset(root, &other, &[frame]).unwrap();
        assert_eq!(applied.changed, vec![frame]);
        assert_eq!(
            value(&document, frame, "Asset"),
            Variant::ContentId("asset://videos/Outro.webm".into())
        );
    }

    #[test]
    fn image_asset_without_target_rejected() {
        let mut document = StudioDocument::blank();
        let path = AssetPath::parse("asset://images/Exit.png").unwrap();
        assert!(
            document
                .use_asset(std::path::Path::new("/nonexistent"), &path, &[])
                .is_err()
        );
        let folder = document
            .insert_instance(ClassId::Folder, Some(world_root(&document)))
            .unwrap();
        let before = document.undo_label().map(str::to_owned);
        assert!(
            document
                .use_asset(std::path::Path::new("/nonexistent"), &path, &[folder])
                .is_err()
        );
        assert_eq!(
            document.undo_label().map(str::to_owned),
            before,
            "no history entry"
        );
    }
}
