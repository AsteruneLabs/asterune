use anyhow::{Result, anyhow};
use asterune_game_core::gui::{GuiObjectComponent, GuiObjectKind};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::reflection::UDimValue;

pub(super) fn set_text(arena: &mut InstanceArena, id: InstanceId, value: &str) {
    if text_of(arena, id).is_some_and(|current| current == value) {
        return;
    }
    if let Some(text) = gui_mut(arena, id).and_then(|gui| gui.text.as_mut()) {
        text.text = value.into();
    }
}

fn text_of(arena: &InstanceArena, id: InstanceId) -> Option<&str> {
    match &arena.get(id)?.component {
        InstanceComponent::GuiObject(gui) => gui.text.as_ref().map(|text| text.text.as_str()),
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn get_text(arena: &InstanceArena, id: InstanceId) -> String {
    arena
        .get(id)
        .and_then(|node| match &node.component {
            InstanceComponent::GuiObject(gui) => gui.text.as_ref().map(|text| text.text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

pub(super) fn gui(
    kind: GuiObjectKind,
    position: [(f32, i32); 2],
    size: [(f32, i32); 2],
) -> GuiObjectComponent {
    let mut component = GuiObjectComponent::new(kind);
    component.position = [
        UDimValue {
            scale: position[0].0,
            offset: position[0].1,
        },
        UDimValue {
            scale: position[1].0,
            offset: position[1].1,
        },
    ];
    component.size = [
        UDimValue {
            scale: size[0].0,
            offset: size[0].1,
        },
        UDimValue {
            scale: size[1].0,
            offset: size[1].1,
        },
    ];
    component
}

pub(super) fn add(
    arena: &mut InstanceArena,
    class: ClassId,
    name: &str,
    component: GuiObjectComponent,
    parent: InstanceId,
) -> Result<InstanceId> {
    let id = arena.allocate(class, name, InstanceComponent::GuiObject(component));
    arena
        .set_parent(id, Some(parent))
        .map_err(|error| anyhow!("failed to parent EngineUI object: {error:?}"))?;
    Ok(id)
}

pub(super) fn gui_mut(
    arena: &mut InstanceArena,
    id: InstanceId,
) -> Option<&mut GuiObjectComponent> {
    match &mut arena.get_mut(id)?.component {
        InstanceComponent::GuiObject(component) => Some(component),
        _ => None,
    }
}

pub(super) fn gui_is_visible(arena: &InstanceArena, id: InstanceId) -> bool {
    arena.get(id).is_some_and(
        |node| matches!(&node.component, InstanceComponent::GuiObject(gui) if gui.visible),
    )
}

#[cfg(test)]
mod tests;
