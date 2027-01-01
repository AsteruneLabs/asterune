use crate::instance::{
    ArenaError, ClassId, ComponentClass, InstanceArena, InstanceComponent, InstanceId,
};

pub fn setup_player_ui(
    arena: &mut InstanceArena,
    player: InstanceId,
) -> Result<InstanceId, ArenaError> {
    require_class(arena, player, ClassId::Player)?;
    if let Some(existing) = arena.find_first_child_of_class(player, ClassId::PlayerUI, false) {
        return Ok(existing);
    }
    let player_ui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    if let Err(error) = arena.set_parent(player_ui, Some(player)) {
        let _ = arena.destroy(player_ui);
        return Err(error);
    }
    Ok(player_ui)
}

pub fn is_player_ui(arena: &InstanceArena, id: InstanceId) -> bool {
    arena.get(id).is_some_and(|node| {
        node.class == ClassId::PlayerUI
            && node
                .parent
                .and_then(|parent| arena.get(parent))
                .is_some_and(|parent| parent.class == ClassId::Player)
    })
}

fn require_class(
    arena: &InstanceArena,
    id: InstanceId,
    expected: ClassId,
) -> Result<(), ArenaError> {
    match arena.get(id) {
        Some(node) if node.class == expected => Ok(()),
        _ => Err(ArenaError::Missing),
    }
}

pub fn modal_shown(arena: &InstanceArena) -> bool {
    arena.component_ids(ComponentClass::Gui).iter().any(|&id| {
        matches!(
            arena.get(id).map(|node| &node.component),
            Some(InstanceComponent::GuiObject(gui))
                if gui.button.as_ref().is_some_and(|button| button.modal)
        ) && on_screen(arena, id)
    })
}

fn on_screen(arena: &InstanceArena, mut id: InstanceId) -> bool {
    loop {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.component {
            InstanceComponent::GuiObject(gui) if !gui.visible => return false,
            InstanceComponent::GuiLayer(layer) => {
                return node.class == ClassId::ScreenGui
                    && layer.enabled
                    && node.parent.is_some_and(|parent| {
                        is_player_ui(arena, parent)
                            || arena
                                .get(parent)
                                .is_some_and(|parent| parent.class == ClassId::EngineUI)
                    });
            }
            _ => {}
        }
        let Some(parent) = node.parent else {
            return false;
        };
        id = parent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::{GuiLayerComponent, GuiObjectComponent, GuiObjectKind};

    fn fixture() -> (InstanceArena, InstanceId) {
        let mut arena = InstanceArena::new();
        let root = arena.allocate(ClassId::DataModel, "game", InstanceComponent::None);
        let players = arena.allocate(ClassId::Players, "Players", InstanceComponent::None);
        arena.set_parent(players, Some(root)).unwrap();
        let player = arena.allocate(
            ClassId::Player,
            "Ada",
            InstanceComponent::Player(crate::instance::PlayerComponent::new("Ada")),
        );
        arena.set_parent(player, Some(players)).unwrap();
        (arena, player)
    }

    #[test]
    fn player_has_one_empty_ui() {
        let (mut arena, player) = fixture();
        let player_ui = setup_player_ui(&mut arena, player).unwrap();
        assert!(
            arena.children(player_ui).is_empty(),
            "nothing is copied into it"
        );
        assert!(is_player_ui(&arena, player_ui));
        assert_eq!(setup_player_ui(&mut arena, player).unwrap(), player_ui);
    }

    #[test]
    fn visible_modal_button_releases_mouse() {
        let (mut arena, player) = fixture();
        let player_ui = setup_player_ui(&mut arena, player).unwrap();
        let mut button = GuiObjectComponent::new(GuiObjectKind::TextButton);
        button.button.as_mut().unwrap().modal = true;
        let close = arena.allocate(
            ClassId::TextButton,
            "Close",
            InstanceComponent::GuiObject(button),
        );
        let loose = arena.allocate(
            ClassId::ScreenGui,
            "Loose",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(close, Some(loose)).unwrap();
        assert!(
            !modal_shown(&arena),
            "a screen in no player's UI is not shown"
        );

        arena.set_parent(loose, Some(player_ui)).unwrap();
        assert!(modal_shown(&arena), "in the player's UI it is");
        if let Some(InstanceComponent::GuiObject(gui)) =
            arena.get_mut(close).map(|node| &mut node.component)
        {
            gui.visible = false;
        }
        assert!(!modal_shown(&arena), "a hidden button frees nothing");
    }
}
