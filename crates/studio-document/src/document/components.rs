use anyhow::{Result, anyhow};
use asterune_game_core::instance::ecs::FieldValue;
use asterune_game_core::instance::{
    ClassId, InstanceArena, InstanceComponent, InstanceId, ScriptComponent, ecs,
};

use crate::document::Document;
use crate::text::{Policy, tr};

pub const COMPONENTS_FOLDER: &str = "Components";

pub fn template(name: &str) -> String {
    format!(
        "-- The component is named after this instance: {name}.\n\
         return Component.define({{\n\
         \tValue = Component.number(0, {{ doc = \"What {name} holds\" }}),\n\
         }}, {{\n\
         \tdoc = \"\",\n\
         }})\n"
    )
}

impl<P: Policy> Document<P> {
    pub fn set_component_field(
        &mut self,
        id: InstanceId,
        component: &str,
        field: &str,
        value: FieldValue,
    ) -> Result<()> {
        let label = self.set_label(field, &[id]);
        let key = format!("{component}.{field}");
        let component = component.to_owned();
        let field = field.to_owned();
        self.edit_coalesced_on(id, &key, label, move |arena| {
            let key = arena.component_key(&component).ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.messages.component_component_not_assigned_instance",
                        component = component
                    )
                )
            })?;
            arena
                .set_component_field_named(id, key, &field, value)
                .map(|_| ())
                .map_err(|error| anyhow!("{error}"))
        })
    }

    pub fn new_component(&mut self, name: &str, ids: &[InstanceId]) -> Result<InstanceId> {
        if !ecs::is_valid_name(name) {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "document.errors.invalid_component_name_name_use_letters_digits",
                    name = format!("{:?}", name)
                )
            ));
        }
        if self.arena().definition_of(name).is_some()
            || self
                .arena()
                .iter()
                .any(|node| node.class == ClassId::ComponentDefinition && node.name == name)
        {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "document.messages.component_name_already_exists_select_list_choose",
                    name = name
                )
            ));
        }
        let name = name.to_owned();
        let ids = ids.to_vec();
        let root = self.root();
        self.edit(format!("New component {name}"), move |arena| {
            let storage = arena
                .children(root)
                .into_iter()
                .find(|child| {
                    arena
                        .get(*child)
                        .is_some_and(|node| node.class == ClassId::Shared)
                })
                .ok_or_else(|| anyhow!("{}", tr!(P, "document.labels.place_no_shared")))?;
            let folder = match arena.find_first_child(storage, COMPONENTS_FOLDER, false) {
                Some(folder) => folder,
                None => {
                    let folder =
                        arena.allocate(ClassId::Folder, COMPONENTS_FOLDER, InstanceComponent::None);
                    arena
                        .set_parent(folder, Some(storage))
                        .map_err(|error| anyhow!("{error:?}"))?;
                    folder
                }
            };
            let definition = arena.allocate(
                ClassId::ComponentDefinition,
                &name,
                InstanceComponent::Script(ScriptComponent {
                    source: template(&name),
                    disabled: false,
                    runs_on: 0,
                    starts_early: false,
                    cooked: None,
                }),
            );
            arena
                .set_parent(definition, Some(folder))
                .map_err(|error| anyhow!("{error:?}"))?;
            let messages = arena.sync_component_definitions();
            if let Some(error) = messages.iter().find(|message| message.error) {
                return Err(anyhow!("{}", error.text));
            }
            let key = arena.component_key(&name).ok_or_else(|| {
                anyhow!("{}", tr!(P, "document.labels.component_definition_empty"))
            })?;
            for id in ids {
                let _ = arena.add_component(id, key, &[]);
            }
            Ok(definition)
        })
    }

    pub fn prepare_new_definition(&mut self, id: InstanceId) -> Result<()> {
        let taken = |arena: &InstanceArena, name: &str| {
            arena
                .iter()
                .any(|node| node.class == ClassId::ComponentDefinition && node.name == name)
        };
        let mut name = "NewComponent".to_owned();
        let mut suffix = 2;
        while taken(self.arena(), &name) {
            name = format!("NewComponent{suffix}");
            suffix += 1;
        }
        self.edit(format!("Name {name}"), move |arena| {
            let parent = arena.get(id).and_then(|node| node.parent);
            let home = parent
                .and_then(|parent| arena.get(parent))
                .is_some_and(|node| node.class == ClassId::Shared);
            if let (true, Some(storage)) = (home, parent) {
                let folder = match arena.find_first_child(storage, COMPONENTS_FOLDER, false) {
                    Some(folder) => folder,
                    None => {
                        let folder = arena.allocate(
                            ClassId::Folder,
                            COMPONENTS_FOLDER,
                            InstanceComponent::None,
                        );
                        arena
                            .set_parent(folder, Some(storage))
                            .map_err(|error| anyhow!("{error:?}"))?;
                        folder
                    }
                };
                arena
                    .set_parent(id, Some(folder))
                    .map_err(|error| anyhow!("{error:?}"))?;
            }
            arena
                .set_name(id, name.clone())
                .map_err(|error| anyhow!("{error:?}"))?;
            if let Some(node) = arena.get_mut(id)
                && let InstanceComponent::Script(script) = &mut node.component
            {
                script.source = template(&name);
            }
            Ok(())
        })
    }
}
