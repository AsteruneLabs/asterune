use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use anyhow::{Result, anyhow};
use asterune_game_core::datamodel::DataModel;
use asterune_game_core::gui::{GuiLayerComponent, GuiObjectKind, TextXAlignment};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use asterune_game_core::reflection::Variant;

use crate::app::core_ui::arena::{add, gui};
use crate::app::core_ui::{
    CoreUi, DEBUG_SAMPLE_COUNT, JoinStage, NOTICES_ATTRIBUTE, PANEL_BG, PANEL_BORDER, RADIUS_PANEL,
    SESSION_ATTRIBUTE, SessionStatus,
};
use crate::settings;

impl CoreUi {
    pub(crate) fn install(data_model: &mut DataModel, loading: bool) -> Result<Self> {
        let engine_ui = if let Some(engine_ui) = data_model.get_service(ClassId::EngineUI) {
            engine_ui
        } else {
            let engine_ui = data_model.instances.allocate(
                ClassId::EngineUI,
                "EngineUI",
                InstanceComponent::None,
            );
            data_model
                .instances
                .set_parent(engine_ui, Some(data_model.root))
                .map_err(|error| anyhow!("failed to install desktop EngineUI: {error:?}"))?;
            engine_ui
        };
        let arena = &mut data_model.instances;
        let session = if loading {
            SessionStatus::Loading {
                stage: JoinStage::Connect,
                progress: None,
            }
            .to_json()
        } else {
            SessionStatus::Playing.to_json()
        };
        for (name, value) in [
            (NOTICES_ATTRIBUTE, "[]".to_owned()),
            ("ClientSettings", settings::stored_json()),
            (SESSION_ATTRIBUTE, session),
        ] {
            arena
                .set_attribute(engine_ui, name, Variant::String(value))
                .map_err(|error| anyhow!("failed to set EngineUI.{name}: {error:?}"))?;
        }
        let screen = match arena.find_first_child(engine_ui, "AstGui", false) {
            Some(existing)
                if arena
                    .get(existing)
                    .is_some_and(|node| node.class == ClassId::ScreenGui) =>
            {
                existing
            }
            _ => {
                let screen = arena.allocate(
                    ClassId::ScreenGui,
                    "AstGui",
                    InstanceComponent::GuiLayer(GuiLayerComponent::default()),
                );
                arena
                    .set_parent(screen, Some(engine_ui))
                    .map_err(|error| anyhow!("failed to parent EngineUI screen: {error:?}"))?;
                screen
            }
        };

        Self::install_finish(data_model, screen, engine_ui)
    }
}

impl CoreUi {
    fn install_finish(
        data_model: &mut DataModel,
        screen: InstanceId,
        engine_ui: InstanceId,
    ) -> Result<Self> {
        let arena = &mut data_model.instances;
        let debug_enabled = asterune_env::FRAME_OVERLAY.flag();
        let mut debug = gui(
            GuiObjectKind::Frame,
            [(0.0, 12), (0.0, 72)],
            [(0.0, 500), (0.0, 264)],
        );
        debug.background_color = PANEL_BG;
        debug.background_transparency = 0.12;
        debug.border_color = PANEL_BORDER;
        debug.border_size_pixel = 1;
        debug.corner_radius = RADIUS_PANEL;
        debug.z_index = 9;
        debug.visible = debug_enabled;
        let debug_root = add(arena, ClassId::Frame, "PerformanceStats", debug, screen)?;
        let debug_fps = add_debug_label(arena, debug_root, "FrameRate", 8, 22)?;
        let debug_timing = add_debug_label(arena, debug_root, "Timings", 30, 22)?;
        let debug_counts = add_debug_label(arena, debug_root, "Counts", 52, 22)?;
        let debug_gpu = add_debug_label(arena, debug_root, "GpuTime", 74, 22)?;
        let debug_passes = add_debug_label(arena, debug_root, "GpuPasses", 96, 22)?;
        let debug_budgets = [
            add_debug_label(arena, debug_root, "GpuBudget", 118, 22)?,
            add_debug_label(arena, debug_root, "GpuBudgetNext", 140, 22)?,
        ];
        let mut debug_graph_bars = Vec::with_capacity(DEBUG_SAMPLE_COUNT);
        for index in 0..DEBUG_SAMPLE_COUNT {
            let mut bar = gui(
                GuiObjectKind::Frame,
                [(0.0, 10 + index as i32 * 4), (0.0, 246)],
                [(0.0, 3), (0.0, 1)],
            );
            bar.anchor_point = [0.0, 1.0];
            bar.background_color = [0.2, 0.95, 0.5];
            bar.border_size_pixel = 0;
            bar.z_index = 10;
            debug_graph_bars.push(add(
                arena,
                ClassId::Frame,
                "FrameTimeSample",
                bar,
                debug_root,
            )?);
        }

        Ok(Self {
            engine_ui,
            notice_sequence: Cell::new(0),
            notice_cursor: Cell::new(0),
            notices: RefCell::new(VecDeque::new()),
            session_json: RefCell::new(String::new()),
            debug_root,
            debug_fps,
            debug_timing,
            debug_counts,
            debug_gpu,
            debug_passes,
            debug_budgets,
            debug_budget_watch: RefCell::new(Default::default()),
            debug_graph_bars,
            debug_samples: RefCell::new(VecDeque::with_capacity(DEBUG_SAMPLE_COUNT)),
            stats: RefCell::new(super::StatOverlays::new(screen)),
        })
    }
}

fn add_debug_label(
    arena: &mut InstanceArena,
    parent: InstanceId,
    name: &str,
    y: i32,
    height: i32,
) -> Result<InstanceId> {
    let mut label = gui(
        GuiObjectKind::TextLabel,
        [(0.0, 10), (0.0, y)],
        [(1.0, -20), (0.0, height)],
    );
    label.background_transparency = 1.0;
    label.border_size_pixel = 0;
    label.z_index = 10;
    label.text.as_mut().unwrap().font_size = 14;
    label.text.as_mut().unwrap().text_size = 14.0;
    label.text.as_mut().unwrap().text_color = [1.0; 3];
    label.text.as_mut().unwrap().text_x_alignment = TextXAlignment::Left;
    add(arena, ClassId::TextLabel, name, label, parent)
}
