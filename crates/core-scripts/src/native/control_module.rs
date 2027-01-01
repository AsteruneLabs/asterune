use std::collections::{BTreeMap, BTreeSet};

use asterune_game_core::input::{InputEvent, InputRecord, THUMBSTICK1, is_gamepad};
use asterune_game_core::native::{App, CoreScript, Res, ResMut, Result, Role, Stage, WorldEdit};
use asterune_game_core::world_api::Vec3;

pub const SCRIPT: CoreScript = CoreScript {
    id: "player/ControlModule",
    package: Some("@asterune/character"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("control_module.rs"),
};

const SPACE: u32 = 32;
const BUTTON_A: u32 = 1002;

pub const MOVE: &str = "@asterune/character:Move";
pub const JUMP: &str = "@asterune/character:Jump";

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ControlInputs {
    pub vr_move: Vec3,
    pub vr_jump: bool,
}

pub fn install(app: &mut App) -> Result {
    if app.resource::<ControlInputs>().is_none() {
        app.insert_snapshot_resource("core.ControlInputs", ControlInputs::default());
    }
    app.insert_snapshot_resource("core.ControlModule", Controls::default());
    app.add_system("core.ControlModule", Stage::Events, step)?;
    Ok(())
}

fn move_by_key(key_code: u32) -> Option<Vec3> {
    Some(match key_code {
        119 | 273 => Vec3::Z,
        115 | 274 => -Vec3::Z,
        97 | 276 => -Vec3::X,
        100 | 275 => Vec3::X,
        _ => return None,
    })
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Controls {
    cursor: u64,
    pressed: BTreeSet<u32>,
    key_jump: bool,
    pad_move: Vec3,
    pad_jump: bool,
    published: Option<(Vec3, bool)>,
    active: bool,
    seats: BTreeMap<i64, Controls>,
}

#[derive(Clone, Copy)]
enum Hears {
    Primary { every_pad: bool },
    Pad(u8),
}

impl Hears {
    fn pad(self, pad: u8) -> bool {
        match self {
            Hears::Primary { every_pad } => every_pad || pad == 0,
            Hears::Pad(mine) => pad == mine,
        }
    }

    fn event(self, event: &InputEvent) -> bool {
        if is_gamepad(event.input_type) {
            self.pad(asterune_game_core::input::gamepad_index(event.input_type))
        } else {
            matches!(self, Hears::Primary { .. })
        }
    }
}

impl Controls {
    fn release(&mut self) {
        self.pressed.clear();
        self.key_jump = false;
        self.pad_move = Vec3::ZERO;
        self.pad_jump = false;
    }

    fn hear(&mut self, record: InputRecord, vr: bool, hears: Hears) {
        match record {
            InputRecord::Input { event, .. } if !hears.event(&event) => {}
            InputRecord::Input { event, processed } => match event.state {
                0 if !processed => {
                    if move_by_key(event.key_code).is_some() {
                        self.pressed.insert(event.key_code);
                    } else if event.key_code == SPACE {
                        self.key_jump = true;
                    } else if event.key_code == BUTTON_A && !vr {
                        self.pad_jump = true;
                    }
                }
                1 if event.key_code == THUMBSTICK1 && !vr => {
                    self.pad_move = if processed {
                        Vec3::ZERO
                    } else {
                        Vec3::new(event.position.x, 0.0, event.position.y)
                    };
                }
                2 => {
                    if move_by_key(event.key_code).is_some() {
                        self.pressed.remove(&event.key_code);
                    } else if event.key_code == SPACE {
                        self.key_jump = false;
                    } else if event.key_code == BUTTON_A {
                        self.pad_jump = false;
                    }
                }
                _ => {}
            },
            InputRecord::GamepadDisconnected { gamepad } if hears.pad(gamepad) => {
                self.pad_move = Vec3::ZERO;
                self.pad_jump = false;
            }
            _ => {}
        }
    }
}

fn step(
    mut scene: WorldEdit,
    mut controls: ResMut<Controls>,
    inputs: Res<ControlInputs>,
) -> Result {
    let log = scene.input().records();
    let records: Vec<InputRecord> = log.since(controls.cursor).copied().collect();
    controls.cursor = log.end();
    if !scene.default_controls_enabled() || scene.local_player_id().is_none() {
        if std::mem::take(&mut controls.active) {
            controls.release();
            controls.published = None;
        }
        controls.seats.clear();
        return Ok(());
    }
    steer_seats(&mut scene, &mut controls, &records)?;
    let every_pad = controls.seats.is_empty();
    if !controls.active {
        controls.active = true;
        controls.release();
        controls.published = None;
    }
    let vr = scene.input().vr_enabled();
    for record in records {
        controls.hear(record, vr, Hears::Primary { every_pad });
    }
    let mut direction = controls
        .pressed
        .iter()
        .filter_map(|&key| move_by_key(key))
        .sum::<Vec3>();
    if direction.length() > 1.0 {
        direction = direction.normalize();
    }
    let (action_move, action_jump) = {
        let read = scene.read();
        let walk = read.action(None, MOVE).map_or(Vec3::ZERO, |action| {
            let value = action.value.vector;
            Vec3::new(value.x, 0.0, value.y)
        });
        (
            walk,
            read.action(None, JUMP).is_some_and(|action| action.held()),
        )
    };
    direction += action_move + inputs.vr_move + controls.pad_move;
    if direction.length() > 1.0 {
        direction = direction.normalize();
    }
    let jump = controls.key_jump || action_jump || inputs.vr_jump || controls.pad_jump;
    if controls.published == Some((direction, jump)) {
        return Ok(());
    }
    controls.published = Some((direction, jump));
    scene.move_character(direction, true)?;
    scene.set_jump(jump);
    Ok(())
}

fn steer_seats(scene: &mut WorldEdit, controls: &mut Controls, records: &[InputRecord]) -> Result {
    let seats: Vec<(i64, u8)> = {
        let read = scene.read();
        read.local_players()
            .into_iter()
            .skip(1)
            .filter_map(|player| Some((player, scene.local_player_pad(player)?)))
            .collect()
    };
    controls
        .seats
        .retain(|player, _| seats.iter().any(|(seat, _)| seat == player));
    for (player, pad) in seats {
        let seat = controls.seats.entry(player).or_default();
        for record in records {
            seat.hear(*record, false, Hears::Pad(pad));
        }
        let (walk, held) = {
            let read = scene.read();
            let walk = read
                .action(Some(player), MOVE)
                .map_or(Vec3::ZERO, |action| {
                    let value = action.value.vector;
                    Vec3::new(value.x, 0.0, value.y)
                });
            (
                walk,
                read.action(Some(player), JUMP)
                    .is_some_and(|action| action.held()),
            )
        };
        let mut direction = walk + seat.pad_move;
        if direction.length() > 1.0 {
            direction = direction.normalize();
        }
        let jump = held || seat.pad_jump;
        if seat.published == Some((direction, jump)) {
            continue;
        }
        seat.published = Some((direction, jump));
        scene.move_local_player(player, direction, true)?;
        scene.set_local_player_jump(player, jump);
    }
    Ok(())
}
