use asterune_game_core::input_actions::{InputSource, glyph};
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::{BuiltInUI, CoreActionRequest, WorldRead};

use super::super::preferences;
use super::menu_view::{
    Ask, Binding, Confirm, Model, PLAYERS, Person, Picking, Point, menu_view, settings_tabs,
};
use super::player_list::roster;
use super::ui::{self, BUTTON_START, ENTER, ESCAPE, KEYPAD_ENTER, L};
use super::version_tag::version_label;
use crate::native::game_ui::tokens::{layer, menu as size};
use crate::native::game_ui::{Pace, Reveal};

pub const MENU: CoreScript = CoreScript {
    id: "shell/Menu",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("menu.rs"),
};

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Menu {
    root: asterune_game_core::astrux::Root,
    cursor: u64,
    toggles: u64,
    open: bool,
    reveal: Reveal,
    tab: String,
    turned: bool,
    pointed: Option<Point>,
    picking: Option<Picking>,
    confirm: Option<Confirm>,
    capturing: Option<String>,
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellMenu", Menu::default());
    app.add_system("core.ShellMenu", Stage::Input, menu)?;
    Ok(())
}

fn first_tab(read: &WorldRead) -> String {
    if read.players().len() > 1 {
        PLAYERS.to_owned()
    } else {
        settings_tabs(read.vr().enabled)[0].id.to_owned()
    }
}

impl Menu {
    fn point_at_row(&mut self) {
        if let Some(point) = &mut self.pointed {
            point.option = None;
        }
    }

    fn hear(&mut self, scene: &mut WorldEdit, ask: Ask) -> bool {
        match ask {
            Ask::Close => return false,
            Ask::Open(tab) => {
                self.capturing = None;
                self.turned |= tab != self.tab;
                self.tab = tab;
                self.pointed = None;
            }
            Ask::Entry(id) => {
                scene.press_menu_entry(&id);
                return false;
            }
            Ask::Point(point) => self.pointed = Some(point),
            Ask::Pick(picking) => {
                self.picking = picking;
                self.point_at_row();
            }
            Ask::Choose { row, at } => {
                self.picking = None;
                self.point_at_row();
                if let Some(request) = preferences::find(&row).and_then(|row| row.choose(at)) {
                    scene.request_core_setting(request);
                }
            }
            Ask::Confirm(confirm) => self.confirm = Some(confirm),
            Ask::Answer(yes) => return self.answer(scene, yes),
            Ask::Capture(binding) => self.capturing = Some(binding),
            Ask::ResetBindings => scene.reset_input_bindings(None),
            Ask::Recenter => {
                scene.vr_recenter();
                scene.vr_recenter_gui_panel();
            }
        }
        true
    }

    fn answer(&mut self, scene: &mut WorldEdit, yes: bool) -> bool {
        match self.confirm.take().filter(|_| yes) {
            Some(Confirm::LeaveGame) => {
                scene.request_core_action(CoreActionRequest::LeaveGame);
                false
            }
            Some(Confirm::RestoreDefaults) => {
                let devices = scene.input().devices();
                for request in preferences::restore(devices.touch && !devices.keyboard) {
                    scene.request_core_setting(request);
                }
                true
            }
            None => true,
        }
    }

    fn rebind(&mut self, scene: &mut WorldEdit, code: u32) {
        let Some(binding) = self.capturing.take().filter(|_| code != ESCAPE) else {
            return;
        };
        let source = if code >= 1000 {
            InputSource::GamepadButton(code)
        } else {
            InputSource::Key(code)
        };
        if let Err(problem) = scene.rebind_input(&binding, source) {
            tracing::info!("bindings: {problem}");
        }
    }
}

fn menu(
    mut scene: WorldEdit,
    mut menu: ResMut<Menu>,
    events: Res<GuiEvents>,
    time: Res<Time>,
) -> Result {
    let menu = &mut *menu;
    let was_open = scene.read().ui()?.menu_is_open();
    let waited = menu.capturing.is_some();
    let mut open = was_open;
    for message in menu.root.dispatch(&mut scene, &events)? {
        if let Ok(ask) = serde_json::from_str(&message) {
            open &= menu.hear(&mut scene, ask);
        }
    }
    let captured = waited
        .then(|| ui::pressed_any(&scene, menu.cursor))
        .flatten();
    let (keys, cursor) = ui::pressed(&scene, menu.cursor);
    menu.cursor = cursor;
    let (asked, toggles) = scene.ui_toggles_since(menu.toggles);
    menu.toggles = toggles;
    let allowed = scene.built_in_enabled(BuiltInUI::GameMenu);
    if let Some(code) = captured {
        menu.rebind(&mut scene, code);
    } else if allowed {
        for key in keys {
            match key {
                ESCAPE | BUTTON_START if open && menu.picking.is_some() => {
                    menu.picking = None;
                    menu.point_at_row();
                }
                ESCAPE | BUTTON_START if open && menu.confirm.is_some() => menu.confirm = None,
                ESCAPE | BUTTON_START => open = !open,
                ENTER | KEYPAD_ENTER if open => open = menu.answer(&mut scene, true),
                L if open && menu.confirm.is_none() => menu.confirm = Some(Confirm::LeaveGame),
                _ => {}
            }
        }
        let menu_name = BuiltInUI::GameMenu.name();
        open ^= asked.iter().filter(|name| *name == menu_name).count() % 2 == 1;
    }
    if open != was_open {
        scene.ui_mut()?.set_menu_is_open(open)?;
    }
    let shown = open && allowed;
    if shown && !menu.open {
        scene.vr_recenter_gui_panel();
        menu.tab = first_tab(&scene.read());
        menu.turned = false;
        menu.pointed = None;
        menu.picking = None;
        menu.confirm = None;
    }
    menu.open = shown;
    if !shown {
        menu.capturing = None;
    }
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let pace = Pace::new(&scene.read(), time.dt());
    let seen = menu.reveal.step(shown, pace);
    let tree = ui::layer("ShellMenu", layer::MENU)
        .set("Enabled", seen.is_some())
        .children(seen.map(|seen| menu_view(&model(&scene, menu), seen)));
    menu.root.render(&mut scene, player_ui, pace.over(tree))
}

fn model(scene: &WorldEdit, menu: &Menu) -> Model {
    let read = scene.read();
    let headset = read.vr().enabled;
    let device = read.input_device();
    let family = read.pad_family();
    let me = read.local_player_id();
    let screen = ui::screen(scene, &menu.root).unwrap_or_default();
    let width = screen.size.x;
    Model {
        version: version_label(),
        tab: menu.tab.clone(),
        turned: menu.turned,
        people: roster(&read)
            .into_iter()
            .map(|row| Person {
                id: row.player_id,
                name: row.name,
                detail: row.detail,
                mine: Some(row.player_id) == me,
            })
            .collect(),
        entries: read
            .menu_entries()
            .into_iter()
            .map(|entry| (entry.id, entry.text))
            .collect(),
        settings: read.client_settings().clone(),
        bindings: read
            .input_bindings()
            .into_iter()
            .filter(|slot| slot.device == device)
            .map(|slot| Binding {
                changed: slot.source != slot.default,
                shows: glyph(slot.source, family).text,
                default: glyph(slot.default, family).text,
                waiting: menu.capturing.as_ref() == Some(&slot.binding),
                name: slot.binding,
            })
            .collect(),
        headset,
        narrow: width > 0.0 && width < size::NARROW as f32,
        large: headset || scene.input().prefers_touch(),
        tall: screen.size.y,
        pointed: menu.pointed.clone(),
        picking: menu.picking.clone().map(|picking| Picking {
            at: picking.at - screen.position,
            ..picking
        }),
        confirm: menu.confirm,
    }
}
