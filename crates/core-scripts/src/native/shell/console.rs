use asterune_game_core::astrux::{Cx, El, Root, TextXAlignment, UDim2, Vec2, component, text_box};
use asterune_game_core::console_access::{ConsoleAccess, console_access};
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, WorldEdit, recent_log,
};

use super::super::console_commands;
use super::super::game_ui::tokens::{clear, color, layer, radius, text as type_size};
use super::super::game_ui::{Weight, pane, paragraph};
use super::ui::{self, F9};

pub const CONSOLE: CoreScript = CoreScript {
    id: "shell/Console",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("console.rs"),
};

const CONSOLE_LINES: usize = 24;
const TRANSCRIPT_LINES: usize = 10;

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Console {
    root: Root,
    cursor: u64,
    open: bool,
    opened: u32,
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellConsole", Console::default());
    app.add_system("core.ShellConsole", Stage::Input, console)?;
    Ok(())
}

fn console(mut scene: WorldEdit, mut console: ResMut<Console>, events: Res<GuiEvents>) -> Result {
    let access = console_access();
    let (keys, cursor) = ui::pressed(&scene, console.cursor);
    console.cursor = cursor;
    if access == ConsoleAccess::Off {
        return Ok(());
    }
    console.root.dispatch(&mut scene, &events)?;
    let toggled = keys.iter().filter(|key| **key == F9).count() % 2 == 1;
    if !toggled && !console.open && !console.root.is_dirty() {
        return Ok(());
    }
    if toggled {
        console.open = !console.open;
        if console.open {
            console.opened += 1;
        }
    }
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let body = component(
        log_view,
        Body {
            commands: access == ConsoleAccess::Full,
            opened: console.opened,
            log: if console.open {
                recent_log()
            } else {
                Vec::new()
            },
        },
    );
    let tree = ui::layer("ShellConsole", layer::SESSION + 1)
        .set("Enabled", console.open)
        .child(body);
    console.root.render(&mut scene, player_ui, tree)
}

struct Body {
    commands: bool,
    opened: u32,
    log: Vec<String>,
}

fn log_view(cx: &mut Cx, props: &Body) -> El {
    let (transcript, set_transcript) = cx.use_state(Vec::<String>::new);
    let input = cx.use_element();
    cx.use_effect(props.opened, move |event| {
        if let Ok(mut field) = event.gui(input) {
            let _ = field.set_focused(true);
        }
    });
    let room = CONSOLE_LINES.saturating_sub(transcript.len());
    let mut lines: Vec<&str> = props.log[props.log.len().saturating_sub(room)..]
        .iter()
        .map(String::as_str)
        .collect();
    lines.extend(transcript.iter().map(String::as_str));
    let mut panel = pane()
        .key("Panel")
        .anchor_point(Vec2::new(0.0, 1.0))
        .position(UDim2::from_scale(0.0, 1.0))
        .size(UDim2::from_scale(1.0, 0.45))
        .background(color::GLASS)
        .background_transparency(clear::PANEL)
        .child(
            paragraph(lines.join("\n"), type_size::CAPTION)
                .key("Log")
                .position(UDim2::from_offset(12, 8))
                .size(UDim2::new(
                    1.0,
                    -24,
                    1.0,
                    if props.commands { -52 } else { -16 },
                )),
        );
    if props.commands {
        panel = panel.child(
            text_box()
                .key("ConsoleInput")
                .anchor_point(Vec2::new(0.0, 1.0))
                .background(color::LIGHT)
                .background_transparency(clear::CONTROL)
                .corner_radius(radius::CONTROL)
                .font_weight(Weight::Regular)
                .placeholder("A command (help lists them)")
                .text("")
                .text_color(color::TEXT)
                .text_size(type_size::LABEL)
                .text_x_alignment(TextXAlignment::Left)
                .element_ref(input)
                .position(UDim2::new(0.0, 8, 1.0, -8))
                .size(UDim2::new(1.0, -16, 0.0, 30))
                .on_submitted(move |event| {
                    let line = event.text();
                    if !line.trim().is_empty() {
                        let printed = console_commands::run(event.scene(), line.trim());
                        event.update(set_transcript, |transcript| {
                            let mut transcript = transcript.clone();
                            transcript.extend(printed);
                            let extra = transcript.len().saturating_sub(TRANSCRIPT_LINES);
                            transcript.drain(..extra);
                            transcript
                        });
                    }
                    let mut field = event.target_gui()?;
                    field.set_text(String::new())?;
                    field.set_focused(true)
                }),
        );
    }
    panel
}
