use std::collections::HashMap;

use asterune_game_core::astrux::{
    El, Root, corner, frame, image_label, screen_gui, stroke, text_label, udim,
};
use asterune_game_core::input::{InputRecord, TouchEvent};
use asterune_game_core::input_actions::{Mapping, TouchControl, TouchZone};
use asterune_game_core::native::{App, CoreScript, ResMut, Result, Role, Stage, WorldEdit};
use asterune_game_core::world_api::{Color, Frame, UDim2, Vec2, Vec3};

pub const SCRIPT: CoreScript = CoreScript {
    id: "player/TouchLayout",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("touch_layout.rs"),
};

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.TouchLayout", TouchLayout::default());
    app.add_system("core.TouchLayout", Stage::Input, step)?;
    Ok(())
}

const GLASS: Color = Color::new(19.0 / 255.0, 17.0 / 255.0, 31.0 / 255.0);
const RIM: Color = Color::new(1.0, 1.0, 1.0);
const KNOB: Color = Color::new(244.0 / 255.0, 243.0 / 255.0, 252.0 / 255.0);
const ACCENT: Color = Color::new(123.0 / 255.0, 114.0 / 255.0, 232.0 / 255.0);
const SLOP: f32 = 1.2;

type Key = (String, usize);

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct TouchLayout {
    cursor: u64,
    root: Root,
    shown: bool,
    screen: Vec2,
    fingers: HashMap<u64, Key>,
    sticks: HashMap<Key, (Vec2, Vec2)>,
    given: Vec<Key>,
}

fn px(value: f32) -> i32 {
    value.round() as i32
}

fn rest(mapping: &Mapping, screen: Vec2) -> Vec2 {
    let layout = mapping
        .layout
        .as_ref()
        .expect("a touch control has a layout");
    layout.anchor * screen + layout.offset
}

fn step(mut scene: WorldEdit, mut layout: ResMut<TouchLayout>) -> Result {
    let log = scene.input().records();
    let touches: Vec<(TouchEvent, bool)> = log
        .since(layout.cursor)
        .filter_map(|record| match *record {
            InputRecord::Touch { touch, processed } => Some((touch, processed)),
            _ => None,
        })
        .collect();
    layout.cursor = log.end();
    let controls = scene.read().input_touch_controls();
    let ui = scene
        .local_player_id()
        .and_then(|player| scene.player_ui(player));
    let wanted = !controls.is_empty() && scene.input().devices().touch;
    let (true, Some(ui)) = (wanted, ui) else {
        layout.root.unmount(&mut scene);
        layout.release_all(&mut scene);
        return Ok(());
    };
    if !layout.root.is_mounted() {
        let tree = layout.view(&controls);
        layout.root.render(&mut scene, ui, tree)?;
    }
    if let Some(id) = layout.root.find(&["TouchLayout", "Canvas"])
        && let Ok(rect) = scene.gui_rect(scene.read().handle::<Frame>(id)?)
    {
        layout.screen = rect.size;
    }
    layout.shown = scene.input().prefers_touch()
        && scene.read().touch_controls_enabled()
        && !scene.read().menu_open();
    if !layout.shown {
        layout.release_all(&mut scene);
    } else {
        for (touch, processed) in touches {
            layout.hear(&controls, touch, processed);
        }
    }
    let mut given = Vec::new();
    for (context, index, mapping) in &controls {
        let key = (context.clone(), *index);
        let value = match mapping.source {
            asterune_game_core::input_actions::InputSource::Touch(TouchControl::Stick) => {
                let radius = mapping
                    .layout
                    .as_ref()
                    .map_or(70.0, |layout| layout.size / 2.0);
                layout.sticks.get(&key).map_or(Vec3::ZERO, |(_, knob)| {
                    Vec3::new(knob.x / radius, -knob.y / radius, 0.0)
                })
            }
            _ => {
                if layout.fingers.values().any(|held| *held == key) {
                    Vec3::X
                } else {
                    Vec3::ZERO
                }
            }
        };
        scene.set_touch_input(context, *index, value);
        given.push(key);
    }
    for gone in std::mem::replace(&mut layout.given, given) {
        if !layout.given.contains(&gone) {
            scene.set_touch_input(&gone.0, gone.1, Vec3::ZERO);
        }
    }
    let tree = layout.view(&controls);
    layout.root.render(&mut scene, ui, tree)
}

impl TouchLayout {
    fn release_all(&mut self, scene: &mut WorldEdit) {
        self.fingers.clear();
        self.sticks.clear();
        for (context, index) in std::mem::take(&mut self.given) {
            scene.set_touch_input(&context, index, Vec3::ZERO);
        }
    }

    fn hear(&mut self, controls: &[(String, usize, Mapping)], touch: TouchEvent, processed: bool) {
        match touch.state {
            0 => {
                if !processed {
                    return;
                }
                let mut chosen: Option<(Key, bool)> = None;
                for (context, index, mapping) in controls {
                    let key = (context.clone(), *index);
                    if self.fingers.values().any(|held| *held == key) {
                        continue;
                    }
                    let Some(place) = &mapping.layout else {
                        continue;
                    };
                    let stick = mapping.source
                        == asterune_game_core::input_actions::InputSource::Touch(
                            TouchControl::Stick,
                        );
                    if !stick {
                        let radius = place.size / 2.0 * SLOP;
                        if touch.position.distance_squared(rest(mapping, self.screen))
                            <= radius * radius
                        {
                            chosen = Some((key, false));
                            break;
                        }
                    }
                }
                if chosen.is_none() {
                    for (context, index, mapping) in controls {
                        let key = (context.clone(), *index);
                        let Some(place) = &mapping.layout else {
                            continue;
                        };
                        let stick = mapping.source
                            == asterune_game_core::input_actions::InputSource::Touch(
                                TouchControl::Stick,
                            );
                        if !stick || self.sticks.contains_key(&key) {
                            continue;
                        }
                        let left = touch.position.x < self.screen.x / 2.0;
                        if left == (place.zone == TouchZone::Left) {
                            chosen = Some((key, true));
                            break;
                        }
                    }
                }
                if let Some((key, stick)) = chosen {
                    if stick {
                        self.sticks
                            .insert(key.clone(), (touch.position, Vec2::ZERO));
                    }
                    self.fingers.insert(touch.id, key);
                }
            }
            1 => {
                let Some(key) = self.fingers.get(&touch.id).cloned() else {
                    return;
                };
                let Some((_, _, mapping)) = controls
                    .iter()
                    .find(|(context, index, _)| *context == key.0 && *index == key.1)
                else {
                    return;
                };
                let radius = mapping
                    .layout
                    .as_ref()
                    .map_or(70.0, |layout| layout.size / 2.0);
                if let Some((centre, knob)) = self.sticks.get_mut(&key) {
                    let mut offset = touch.position - *centre;
                    let length = offset.length();
                    if length > radius {
                        let unit = offset / length;
                        *centre += unit * (length - radius);
                        offset = unit * radius;
                    }
                    *knob = offset;
                }
            }
            _ => {
                if let Some(key) = self.fingers.remove(&touch.id) {
                    self.sticks.remove(&key);
                }
            }
        }
    }

    fn view(&self, controls: &[(String, usize, Mapping)]) -> El {
        let mut gui = screen_gui()
            .key("TouchLayout")
            .set("IgnoreGuiInset", true)
            .set("DisplayOrder", -1)
            .set("Enabled", self.shown)
            .child(
                frame()
                    .key("Canvas")
                    .background_transparency(1.0)
                    .size(UDim2::from_scale(1.0, 1.0))
                    .catches_pointer(false),
            );
        for (context, index, mapping) in controls {
            let key = (context.clone(), *index);
            let Some(place) = &mapping.layout else {
                continue;
            };
            let name = format!("{}_{index}", context.replace(['/', ':', '@'], "_"));
            let stick = mapping.source
                == asterune_game_core::input_actions::InputSource::Touch(TouchControl::Stick);
            if stick {
                let held = self.sticks.get(&key);
                let centre = held.map_or(rest(mapping, self.screen), |(centre, _)| *centre);
                let knob = held.map_or(Vec2::ZERO, |(_, knob)| *knob);
                gui = gui.child(
                    frame()
                        .key(format!("Zone_{name}"))
                        .name(format!("TouchZone_{name}"))
                        .background_transparency(1.0)
                        .active(true)
                        .position(UDim2::from_scale(
                            if place.zone == TouchZone::Left {
                                0.0
                            } else {
                                0.5
                            },
                            0.35,
                        ))
                        .size(UDim2::from_scale(0.5, 0.65)),
                );
                gui = gui.child(
                    circle(
                        &format!("Stick_{name}"),
                        place.size,
                        GLASS,
                        if held.is_some() { 0.42 } else { 0.72 },
                    )
                    .position(UDim2::from_offset(px(centre.x), px(centre.y)))
                    .child(
                        circle(
                            "Knob",
                            place.size * 0.4,
                            KNOB,
                            if held.is_some() { 0.08 } else { 0.55 },
                        )
                        .position(UDim2::new(
                            0.5,
                            px(knob.x),
                            0.5,
                            px(knob.y),
                        )),
                    ),
                );
            } else {
                let held = self.fingers.values().any(|finger| *finger == key);
                let at = rest(mapping, self.screen);
                let mut button = circle(
                    &format!("Button_{name}"),
                    place.size,
                    if held { ACCENT } else { GLASS },
                    if held { 0.12 } else { 0.42 },
                )
                .name(format!("TouchButton_{name}"))
                .active(true)
                .position(UDim2::from_offset(px(at.x), px(at.y)));
                button = match &place.image {
                    Some(image) => button.child(
                        image_label(image)
                            .key("Icon")
                            .anchor_point(Vec2::new(0.5, 0.5))
                            .position(UDim2::from_scale(0.5, 0.5))
                            .size(UDim2::from_scale(0.5, 0.5))
                            .background_transparency(1.0)
                            .image_color(KNOB)
                            .catches_pointer(false),
                    ),
                    None => button.child(
                        text_label(place.label.clone())
                            .key("Label")
                            .size(UDim2::from_scale(1.0, 1.0))
                            .background_transparency(1.0)
                            .text_color(KNOB)
                            .text_size(15.0)
                            .catches_pointer(false),
                    ),
                };
                gui = gui.child(button);
            }
        }
        gui
    }
}

fn circle(key: &str, size: f32, color: Color, transparency: f32) -> El {
    frame()
        .key(key)
        .anchor_point(Vec2::new(0.5, 0.5))
        .size(UDim2::from_offset(px(size), px(size)))
        .background(color)
        .background_transparency(transparency)
        .border_size(0)
        .child(corner(0.0).key("Corner").set("Radius", udim(0.5, 0)))
        .child(stroke(RIM, 2.0).key("Rim").set("Transparency", 0.6))
}
