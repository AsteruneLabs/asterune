use asterune_game_core::astrux::{El, Root, UDim2, screen_gui};
use asterune_game_core::input::InputRecord;
use asterune_game_core::instance::InstanceComponent;
use asterune_game_core::world_api::{GuiRect, Handle, Instance, WorldEdit};

pub const TAB: u32 = 9;
pub const ENTER: u32 = 13;
pub const L: u32 = 108;
pub const KEYPAD_ENTER: u32 = 271;
pub const ESCAPE: u32 = 27;
pub const SLASH: u32 = 47;
pub const F9: u32 = 290;
pub const BUTTON_START: u32 = 1010;
pub const BEGIN: u32 = 0;

pub fn pressed(scene: &WorldEdit, cursor: u64) -> (Vec<u32>, u64) {
    let log = scene.input().records();
    let keys = log
        .since(cursor)
        .filter_map(|record| match *record {
            InputRecord::Input { event, processed } if !processed && event.state == BEGIN => {
                Some(event.key_code)
            }
            _ => None,
        })
        .collect();
    (keys, log.end())
}

pub fn pressed_any(scene: &WorldEdit, cursor: u64) -> Option<u32> {
    scene
        .input()
        .records()
        .since(cursor)
        .find_map(|record| match *record {
            InputRecord::Input { event, .. } if event.state == BEGIN && event.key_code != 0 => {
                Some(event.key_code)
            }
            _ => None,
        })
}

pub fn player_ui(scene: &WorldEdit) -> Option<Handle<Instance>> {
    let player = scene.local_player_id()?;
    scene.player_ui(player).map(Handle::upcast)
}

pub fn screen(scene: &WorldEdit, root: &Root) -> Option<GuiRect> {
    let id = root.instance()?;
    scene.gui_rect(Handle::<Instance>::new(scene.id(), id)).ok()
}

pub fn covered(scene: &WorldEdit) -> bool {
    scene.read().ui().is_ok_and(|ui| ui.menu_is_open())
}

pub fn shows(scene: &WorldEdit, path: &[&str]) -> bool {
    let world = scene.read();
    let world = world.world();
    let found = player_ui(scene).and_then(|ui| {
        path.iter().try_fold(ui.id(), |under, name| {
            world.instances().find_first_child(under, name, false)
        })
    });
    let node = found.and_then(|id| world.node(id));
    node.is_some_and(|node| match &node.component {
        InstanceComponent::GuiObject(gui) => gui.visible && gui.opacity > 0.0,
        _ => false,
    })
}

pub fn layer(name: &str, order: i32) -> El {
    screen_gui()
        .key(name)
        .set("DisplayOrder", order)
        .set("Enabled", true)
}

pub fn fill() -> UDim2 {
    UDim2::from_scale(1.0, 1.0)
}
