use anyhow::{Result, anyhow, bail};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::reflection::Variant;

use super::Document;
use super::assets::{create, write};
use crate::text::{Policy, tr};

pub fn reference_home(
    arena: &InstanceArena,
    owner: InstanceId,
    property: &str,
    class: ClassId,
) -> Option<(InstanceId, Option<&'static str>, String)> {
    let node = arena.get(owner)?;
    let service = |wanted: ClassId| {
        arena
            .iter()
            .find(|node| node.class == wanted)
            .map(|node| node.id)
    };
    match class {
        ClassId::SurfaceShader => Some((
            service(ClassId::Materials)?,
            Some("Shaders"),
            shader_name(arena, owner),
        )),
        ClassId::ParticleOperator | ClassId::GuiShader => Some((
            service(ClassId::Shared)?,
            Some("Shaders"),
            shader_name(arena, owner),
        )),
        ClassId::Object => {
            let mut at = Some(owner);
            while let Some(id) = at {
                if arena.is_object(id) {
                    return Some((id, None, property.to_owned()));
                }
                at = arena.get(id)?.parent;
            }
            None
        }
        ClassId::SoundGroup => Some((
            service(ClassId::Audio)?,
            None,
            ClassId::SoundGroup.name().to_owned(),
        )),
        ClassId::Camera if node.class == ClassId::SceneFrame => {
            Some((owner, None, ClassId::Camera.name().to_owned()))
        }
        _ => None,
    }
}

fn shader_name(arena: &InstanceArena, owner: InstanceId) -> String {
    let Some(node) = arena.get(owner) else {
        return String::new();
    };
    if node.name != node.class.name() {
        return node.name.clone();
    }
    node.parent
        .and_then(|parent| arena.get(parent))
        .filter(|parent| parent.parent.is_some())
        .map_or_else(|| node.name.clone(), |parent| parent.name.clone())
}

fn folder<P: Policy>(
    arena: &mut InstanceArena,
    parent: InstanceId,
    name: &str,
) -> Result<InstanceId> {
    let found = arena.children(parent).into_iter().find(|child| {
        arena
            .get(*child)
            .is_some_and(|node| node.class == ClassId::Folder && node.name == name)
    });
    match found {
        Some(found) => Ok(found),
        None => create::<P>(arena, ClassId::Folder, parent, name),
    }
}

fn place<P: Policy>(
    arena: &mut InstanceArena,
    owner: InstanceId,
    property: &str,
    class: ClassId,
) -> Result<InstanceId> {
    let (parent, kept_in, name) =
        reference_home(arena, owner, property, class).ok_or_else(|| {
            anyhow!(
                "{}",
                tr!(
                    P,
                    "properties.errors.reference_cannot_create",
                    class = class.name(),
                    property = property
                )
            )
        })?;
    let parent = match kept_in {
        Some(kept_in) => folder::<P>(arena, parent, kept_in)?,
        None => parent,
    };
    create::<P>(arena, class, parent, &name)
}

impl<P: Policy> Document<P> {
    pub fn create_reference(
        &mut self,
        owner: InstanceId,
        property: &str,
        class: ClassId,
    ) -> Result<InstanceId> {
        let property = property.to_owned();
        self.edit(format!("New {}", class.name()), move |arena| {
            let made = place::<P>(arena, owner, &property, class)?;
            write(arena, owner, &property, Variant::Instance(Some(made)))?;
            Ok(made)
        })
    }

    pub fn extract_shader(&mut self, owner: InstanceId) -> Result<InstanceId> {
        let (class, inline, source) = match self.arena().get(owner).map(|node| &node.component) {
            Some(InstanceComponent::MaterialVariant(variant)) => (
                ClassId::SurfaceShader,
                "SurfaceShader",
                variant.surface_shader.clone(),
            ),
            Some(InstanceComponent::Particle(particle)) => (
                ClassId::ParticleOperator,
                "Operator",
                particle.operator.clone(),
            ),
            _ => bail!("{}", tr!(P, "properties.errors.shader_nothing_to_move")),
        };
        if source.trim().is_empty() {
            bail!("{}", tr!(P, "properties.errors.shader_nothing_to_move"));
        }
        self.edit(
            format!("Move {inline} into a {}", class.name()),
            move |arena| {
                let made = place::<P>(arena, owner, "Shader", class)?;
                write(arena, made, "Source", Variant::String(source))?;
                write(arena, owner, "Shader", Variant::Instance(Some(made)))?;
                write(arena, owner, inline, Variant::String(String::new()))?;
                Ok(made)
            },
        )
    }
}
