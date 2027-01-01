use asterune_game_core::astrux::{El, Root, TextXAlignment, UDim2, Vec2};
use asterune_game_core::instance::ClassId;
use asterune_game_core::native::{
    App, CoreScript, GuiEvents, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world_api::{CoreActionRequest, Instance, JoinStage, SessionStatus};

use super::ui;
use crate::native::game_ui::tokens::{
    clear, color, control, layer, radius, session as size, text as type_size,
};
use crate::native::game_ui::{
    Align, Fit, Flow, Justify, Look, Pace, Reveal, Weight, button, flow, line, looks, mark, pane,
    sheet,
};

pub const LOADING: CoreScript = CoreScript {
    id: "shell/Loading",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("loading.rs"),
};

#[derive(Debug, Default)]
struct Loading {
    root: Root,
    reveal: Option<Reveal>,
    drawn: Option<Cover>,
    waited: f32,
    swept: f32,
}

pub fn install(app: &mut App) -> Result {
    app.insert_transient_resource(
        Loading::default(),
        "the loading cover is made again while it is needed",
    );
    app.add_system("core.ShellLoading", Stage::Input, loading)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cover {
    Joining {
        status: String,
        progress: Option<f32>,
    },
    Failed {
        title: &'static str,
        body: String,
        retry: bool,
        entered: bool,
    },
}

pub fn session_cover(status: &SessionStatus, arrived: bool) -> Option<Cover> {
    let joining = |status: &str, progress| {
        Some(Cover::Joining {
            status: status.to_owned(),
            progress,
        })
    };
    match status {
        SessionStatus::Loading { stage, progress } => {
            let progress = progress.map(|progress| progress.clamp(0.0, 1.0));
            match (stage, progress) {
                (JoinStage::Connect, _) => joining("Connecting…", progress),
                (JoinStage::Join, _) => joining("Joining…", progress),
                (JoinStage::Stream, Some(done)) => {
                    let percent = (done * 100.0).round();
                    joining(&format!("Loading the world… {percent}%"), progress)
                }
                (JoinStage::Stream, None) => joining("Loading the world…", None),
            }
        }
        SessionStatus::Failed {
            reason,
            entered,
            retry,
        } => {
            let (title, body) = if *entered {
                ("Disconnected", "The connection to the server was lost.")
            } else {
                ("Couldn't join", "The server did not answer in time.")
            };
            Some(Cover::Failed {
                title,
                body: if reason.is_empty() { body } else { reason }.to_owned(),
                retry: *retry,
                entered: *entered,
            })
        }
        SessionStatus::Playing if !arrived => joining("Loading the world…", None),
        SessionStatus::Playing => None,
    }
}

fn loading(
    mut scene: WorldEdit,
    mut loading: ResMut<Loading>,
    events: Res<GuiEvents>,
    time: Res<Time>,
) -> Result {
    let loading = &mut *loading;
    loading.root.dispatch(&mut scene, &events)?;
    let status = scene.read().session_status();
    let arrived = scene
        .local_player_id()
        .is_some_and(|player| scene.read().player_instance(player).is_some());
    let cover = session_cover(&status, arrived);
    let pace = Pace::new(&scene.read(), time.dt());
    let shown = cover.is_some();
    let seen = loading
        .reveal
        .get_or_insert_with(|| Reveal::snapped(shown))
        .step(shown, pace);
    if matches!(cover, Some(Cover::Joining { .. })) {
        loading.waited += pace.dt;
        loading.swept = (loading.swept + pace.dt / size::SWEEP).fract();
    } else {
        loading.waited = 0.0;
    }
    if shown {
        loading.drawn = cover;
    }
    let Some((seen, cover)) = seen.zip(loading.drawn.as_ref()) else {
        loading.root.unmount(&mut scene);
        return Ok(());
    };
    let Some(engine_ui) = scene.read().service(ClassId::EngineUI) else {
        return Ok(());
    };
    let view = match cover {
        Cover::Failed { entered, .. } => {
            ground(if *entered { clear::SCRIM } else { 0.0 }).children(failed(cover))
        }
        Cover::Joining { status, progress } => ground(0.0)
            .child(joining(
                status,
                *progress,
                if pace.still { 0.5 } else { loading.swept },
            ))
            .children((shown && loading.waited >= size::LEAVE_AFTER).then(|| {
                answer("leave", "SessionLeave", "Leave", looks::GHOST, |plate| {
                    plate
                        .anchor_point(Vec2::new(0.5, 1.0))
                        .position(UDim2::new(0.5, 0, 1.0, -48))
                        .on_activated(ask(CoreActionRequest::LeaveGame))
                })
            })),
    };
    let tree = ui::layer("ShellLoading", layer::SESSION).child(view.opacity(seen));
    loading
        .root
        .render(&mut scene, engine_ui.upcast::<Instance>(), tree)
}

fn ask(
    action: CoreActionRequest,
) -> impl Fn(&mut asterune_game_core::astrux::Event<'_, '_>) + Send + Sync + 'static {
    move |event| event.scene().request_core_action(action)
}

fn ground(seen: f32) -> El {
    pane()
        .key("Session")
        .active(true)
        .catches_pointer(true)
        .background(color::GLASS)
        .background_transparency(seen)
        .size(ui::fill())
        .z_index(layer::SESSION)
}

fn joining(status: &str, progress: Option<f32>, swept: f32) -> El {
    let lit = |key: &'static str, name: &'static str| {
        pane()
            .key(key)
            .name(name)
            .background(color::ACCENT)
            .background_transparency(0.0)
            .corner_radius(radius::PILL)
    };
    let light = match progress {
        Some(progress) => lit("fill", "SessionFill").size(UDim2::from_scale(progress, 1.0)),
        None => lit("light", "SessionLight")
            .position(UDim2::from_scale(
                swept * (1.0 + size::LIGHT) - size::LIGHT,
                0.0,
            ))
            .size(UDim2::from_scale(size::LIGHT, 1.0)),
    };
    pane()
        .key("cover")
        .name("SessionCover")
        .anchor_point(Vec2::splat(0.5))
        .automatic_size(Fit::Y)
        .position(UDim2::from_scale(0.5, 0.5))
        .size(UDim2::from_offset(size::WIDTH, 0))
        .children([
            flow(Flow::Column, 14, Align::Center, Justify::Start),
            mark(size::MARK).key("mark").layout_order(1),
            line(status, type_size::CAPTION, Weight::Regular)
                .key("status")
                .name("SessionStatus")
                .layout_order(2)
                .size(UDim2::new(1.0, 0, 0.0, 20))
                .text_color(color::MUTED)
                .text_x_alignment(TextXAlignment::Center),
            pane()
                .key("bar")
                .name("SessionBar")
                .background(color::LIGHT)
                .background_transparency(clear::CONTROL)
                .clips_descendants(true)
                .corner_radius(radius::PILL)
                .layout_order(3)
                .size(UDim2::from_offset(size::BAR, size::BAR_HEIGHT))
                .child(light),
        ])
}

fn answer(
    key: &'static str,
    name: &'static str,
    label: &str,
    look: Look,
    dress: impl FnOnce(El) -> El,
) -> El {
    button(key, look, label, None, |plate| {
        dress(
            plate
                .name(name)
                .size(UDim2::from_offset(size::ANSWER, control::HEIGHT)),
        )
    })
}

fn failed(cover: &Cover) -> Option<El> {
    let Cover::Failed {
        title, body, retry, ..
    } = cover
    else {
        return None;
    };
    let look = if *retry { looks::QUIET } else { looks::PRIMARY };
    let leave = answer("SessionLeave", "SessionLeave", "Leave", look, |plate| {
        plate
            .layout_order(1)
            .on_activated(ask(CoreActionRequest::LeaveGame))
    });
    let again = retry.then(|| {
        answer(
            "SessionRetry",
            "SessionRetry",
            "Try again",
            looks::PRIMARY,
            |plate| {
                plate
                    .layout_order(2)
                    .on_activated(ask(CoreActionRequest::Rejoin))
            },
        )
    });
    Some(sheet(
        "SessionFailed",
        title,
        body,
        size::SHEET,
        [Some(leave), again].into_iter().flatten().collect(),
    ))
}
