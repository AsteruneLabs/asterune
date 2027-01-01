use std::collections::BTreeMap;

use asterune_game_core::astrux::{
    Cx, El, Root, TextXAlignment, UDim2, Vec2, component, host, text_button, udim,
};
use asterune_game_core::input_actions::Device;
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::reflection::Variant;
use asterune_game_core::world_api::{
    Handle, Instance, KeyCode, Object, ProximityPrompt, ProximityPromptStyle, TextLabel,
};

use super::ui;
use crate::native::game_ui::tokens::{
    clear, color, layer, motion, prompt as size, radius, text as type_size,
};
use crate::native::game_ui::{
    Align, Fit, Flow, Glide, Justify, Keep, Pace, Weight, edge, flow, frost, inset, limit, pane,
    text,
};

pub const PROMPTS: CoreScript = CoreScript {
    id: "shell/Prompts",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("prompts.rs"),
};

const MIN_VISIBLE_HOLD: f32 = 0.05;

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Prompts {
    root: Root,
    custom: BTreeMap<u64, Handle<Instance>>,
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellPrompts", Prompts::default());
    app.add_system("core.ShellPrompts", Stage::Render, prompts)?;
    Ok(())
}

struct Entry {
    prompt: Handle<Object>,
    legend: String,
    action: String,
    object: String,
    holds: bool,
    clickable: bool,
    offset: Vec2,
    progress: Option<f32>,
}

fn prompts(
    mut scene: WorldEdit,
    mut prompts: ResMut<Prompts>,
    events: Res<GuiEvents>,
    time: Res<Time>,
) -> Result {
    let prompts = &mut *prompts;
    prompts.root.dispatch(&mut scene, &events)?;
    let card_scene = scene.read().prompt_card_scene();
    let entries: Vec<Entry> = {
        let read = scene.read();
        let pad = read.input_device() == Device::Gamepad;
        read.shown_prompts()
            .into_iter()
            .filter_map(|prompt| {
                let view = read
                    .object(prompt)
                    .ok()?
                    .component::<ProximityPrompt>()
                    .ok()?;
                if !view.enabled || view.style() == ProximityPromptStyle::Custom {
                    return None;
                }
                let key = KeyCode(if pad {
                    view.gamepad_key_code
                } else {
                    view.keyboard_key_code
                });
                Some(Entry {
                    prompt,
                    legend: read.key_glyph(key).text,
                    action: view.action_text.clone(),
                    object: view.object_text.clone(),
                    holds: view.hold_duration >= MIN_VISIBLE_HOLD,
                    clickable: view.clickable_prompt,
                    offset: Vec2::from_array(view.ui_offset),
                    progress: view.hold().map(|(_, progress)| progress),
                })
            })
            .collect()
    };
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let custom = !card_scene.is_empty();
    let shown: Vec<(Handle<Object>, [String; 3], f32)> = entries
        .iter()
        .map(|entry| {
            (
                entry.prompt,
                [&entry.action, &entry.object, &entry.legend].map(String::clone),
                entry.progress.unwrap_or(0.0),
            )
        })
        .collect();
    let slots = entries.into_iter().enumerate().map(|(index, entry)| {
        pane()
            .key(format!("prompt-{}", entry.prompt.id()))
            .name("PromptSlot")
            .automatic_size(Fit::XY)
            .layout_order(index as i32 + 1)
            .size(UDim2::from_offset(0, 0))
            .child(shift(entry.offset))
            .children((!custom).then(|| card_view(entry)))
    });
    let tree = ui::layer("ShellPrompts", layer::PROMPTS).child(
        pane()
            .key("Prompts")
            .anchor_point(Vec2::splat(0.5))
            .automatic_size(Fit::XY)
            .position(UDim2::from_scale(0.5, size::CENTRE))
            .size(UDim2::from_offset(0, 0))
            .visible(!ui::covered(&scene))
            .z_index(layer::PROMPTS)
            .child(flow(Flow::Column, size::GAP, Align::Center, Justify::Start))
            .children(slots),
    );
    let pace = Pace::new(&scene.read(), time.dt());
    prompts
        .root
        .render(&mut scene, player_ui, pace.over(tree))?;
    fill_custom_cards(&mut scene, prompts, &card_scene, &shown)
}

fn shift(by: Vec2) -> El {
    let [x, y] = by.to_array().map(|side| side.round() as i32);
    host("Padding")
        .key("shift")
        .set("Left", udim(0.0, x))
        .set("Right", udim(0.0, -x))
        .set("Top", udim(0.0, y))
        .set("Bottom", udim(0.0, -y))
}

fn fill_custom_cards(
    scene: &mut WorldEdit,
    prompts: &mut Prompts,
    card_scene: &str,
    shown: &[(Handle<Object>, [String; 3], f32)],
) -> Result {
    let wanted: Vec<u64> = if card_scene.is_empty() {
        Vec::new()
    } else {
        shown.iter().map(|(prompt, ..)| prompt.id()).collect()
    };
    let gone: Vec<u64> = prompts
        .custom
        .keys()
        .copied()
        .filter(|id| !wanted.contains(id))
        .collect();
    for id in gone {
        if let Some(card) = prompts.custom.remove(&id)
            && let Ok(mut card) = scene.instance_mut(card)
        {
            card.destroy()?;
        }
    }
    let scene_id = scene.read().world_root().scene();
    for (prompt, texts, progress) in shown.iter().filter(|_| !card_scene.is_empty()) {
        let key = format!("prompt-{}", prompt.id());
        let Some(slot) = prompts.root.find(&["ShellPrompts", "Prompts", &key]) else {
            continue;
        };
        let slot = Handle::<Instance>::new(scene_id, slot);
        let card = match prompts.custom.get(&prompt.id()) {
            Some(card) if scene.read().instance(*card).is_ok() => *card,
            _ => match scene.instantiate_scene(card_scene, Some(slot), None) {
                Ok(card) => {
                    prompts.custom.insert(prompt.id(), card);
                    card
                }
                Err(why) => {
                    tracing::warn!(target: asterune_log::SCRIPT, "Prompts.Card \"{card_scene}\" could not be made: {why}");
                    continue;
                }
            },
        };
        for (name, text) in ["Action", "Object", "Key"].into_iter().zip(texts) {
            let label = scene
                .read()
                .find_first_descendant::<TextLabel>(card, name)
                .ok()
                .flatten();
            if let Some(label) = label {
                scene.gui_mut(label)?.set_text(text.clone())?;
            }
        }
        scene
            .instance_mut(card)?
            .set_attribute("Progress".to_owned(), Variant::Float(f64::from(*progress)))?;
    }
    Ok(())
}

fn hold(scene: &mut WorldEdit, prompt: Handle<Object>, holding: bool) {
    let Ok(mut object) = scene.object_mut(prompt) else {
        return;
    };
    if let Ok(mut prompt) = object.component_mut::<ProximityPrompt>() {
        if holding {
            prompt.begin_hold();
        } else {
            prompt.end_hold();
        }
    }
}

fn card_view(entry: Entry) -> El {
    let prompt = entry.prompt;
    let name = if entry.object.is_empty() {
        entry.action.clone()
    } else {
        format!("{}, {}", entry.action, entry.object)
    };
    let let_go = move |event: &mut asterune_game_core::astrux::Event<'_, '_>| {
        hold(event.scene(), prompt, false);
        Ok::<(), asterune_game_core::world_api::WorldError>(())
    };
    let clickable = entry.clickable;
    text_button("")
        .key("card")
        .name("Prompt")
        .accessible_name(name)
        .active(clickable)
        .auto_button_color(false)
        .automatic_size(Fit::X)
        .background(color::GLASS)
        .background_transparency(clear::HUD)
        .border_size(0)
        .clips_descendants(true)
        .corner_radius(radius::HUD)
        .focusable(false)
        .size(UDim2::from_offset(0, size::HEIGHT))
        .on_pressed(move |event| {
            if clickable {
                hold(event.scene(), prompt, true);
            }
            Ok::<(), asterune_game_core::world_api::WorldError>(())
        })
        .on_released(let_go)
        .on_pointer_exited(let_go)
        .child(edge(clear::EDGE))
        .child(frost())
        .child(flow(Flow::Row, 10, Align::Center, Justify::Start))
        .child(inset(size::PAD, 0))
        .child(
            text(entry.legend, type_size::LABEL, Weight::SemiBold)
                .key("key")
                .name("PromptKey")
                .automatic_size(Fit::X)
                .background(color::PLATE)
                .background_transparency(0.0)
                .corner_radius(radius::INNER)
                .layout_order(1)
                .size(UDim2::from_offset(0, size::KEY))
                .text_color(color::INK)
                .text_x_alignment(TextXAlignment::Center)
                .child(inset(10, 0))
                .child(limit(
                    Vec2::splat(size::KEY as f32),
                    Vec2::new(200.0, size::KEY as f32),
                )),
        )
        .child(words(entry.action, entry.object))
        .child(
            pane()
                .key("end")
                .name("End")
                .layout_order(3)
                .size(UDim2::from_offset(0, 1)),
        )
        .children(entry.holds.then(|| {
            component(
                hold_track,
                HoldTrack {
                    progress: entry.progress,
                },
            )
            .key("hold")
        }))
}

fn words(action: String, object: String) -> El {
    pane()
        .key("words")
        .name("PromptWords")
        .automatic_size(Fit::X)
        .layout_order(2)
        .size(UDim2::new(0.0, 0, 1.0, 0))
        .child(flow(Flow::Column, 0, Align::Start, Justify::Center))
        .child(
            text(action, type_size::LABEL, Weight::Medium)
                .key("action")
                .name("ActionText")
                .automatic_size(Fit::X)
                .layout_order(1)
                .size(UDim2::from_offset(0, 18)),
        )
        .children((!object.is_empty()).then(|| {
            text(object, type_size::MICRO, Weight::Regular)
                .key("object")
                .name("ObjectText")
                .automatic_size(Fit::X)
                .layout_order(2)
                .size(UDim2::from_offset(0, 14))
                .text_color(color::MUTED)
        }))
}

struct HoldTrack {
    progress: Option<f32>,
}

fn hold_track(cx: &mut Cx, props: &HoldTrack) -> El {
    let pace = cx.use_context::<Pace>().unwrap_or_default();
    let held = cx.use_ref(Glide::default);
    let filled = cx.with_ref(held, |held| match props.progress {
        Some(progress) => {
            *held = Glide::at(progress);
            progress
        }
        None => held.toward(0.0, motion::QUICK, pace),
    });
    pane()
        .name("HoldTrack")
        .anchor_point(Vec2::new(0.0, 1.0))
        .background(color::LIGHT)
        .background_transparency(clear::CONTROL_HOVER)
        .layout(Keep::Free)
        .position(UDim2::new(0.0, -size::PAD, 1.0, 0))
        .size(UDim2::new(1.0, 2 * size::PAD, 0.0, size::TRACK))
        .child(
            pane()
                .key("fill")
                .name("HoldFill")
                .background(color::ACCENT)
                .background_transparency(0.0)
                .size(UDim2::from_scale(filled, 1.0)),
        )
}
