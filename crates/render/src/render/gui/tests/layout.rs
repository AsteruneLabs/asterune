use asterune_runtime::gui::{
    GuiClip, GuiClipRect, GuiLayerComponent, GuiLayoutRect, GuiObjectComponent, GuiObjectKind,
};
use asterune_runtime::instance::{ClassId, InstanceArena, InstanceComponent};
use asterune_runtime::reflection::UDimValue;

use crate::render::gui::render_data::{button_background_color, gui_color};
use crate::render::gui::types::GuiRenderData;

#[test]
fn frames_resolve_to_ordered_quads() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();

    let mut high = GuiObjectComponent::new(GuiObjectKind::Frame);
    high.position = [
        UDimValue {
            scale: 0.1,
            offset: 0,
        },
        UDimValue {
            scale: 0.1,
            offset: 0,
        },
    ];
    high.size = [
        UDimValue {
            scale: 0.3,
            offset: 0,
        },
        UDimValue {
            scale: 0.2,
            offset: 0,
        },
    ];
    high.background_color = [1.0, 0.0, 0.0];
    high.border_size_pixel = 0;
    high.z_index = 8;
    let high_id = arena.allocate(ClassId::Frame, "High", InstanceComponent::GuiObject(high));
    arena.set_parent(high_id, Some(screen)).unwrap();

    let mut low = GuiObjectComponent::new(GuiObjectKind::Frame);
    low.size = [
        UDimValue {
            scale: 1.0,
            offset: 0,
        },
        UDimValue {
            scale: 1.0,
            offset: 0,
        },
    ];
    low.background_color = [0.0, 1.0, 0.0];
    low.border_size_pixel = 0;
    low.z_index = 2;
    let low_id = arena.allocate(ClassId::Frame, "Low", InstanceComponent::GuiObject(low));
    arena.set_parent(low_id, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (1280, 720), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(data.quads.len(), 2);
    assert_eq!(data.quads[0].color, [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(data.quads[1].rect, [128.0, 72.0, 384.0, 144.0]);
    assert_eq!(data.quads[1].color, [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn gui_colors_pass_through_unlinearized() {
    assert_eq!(gui_color([0.5, 0.5, 0.5], 1.0), [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(gui_color([0.0, 1.0, 0.25], 0.5), [0.0, 1.0, 0.25, 0.5]);
    assert_eq!(gui_color([-1.0, 2.0, 0.3], 0.75), [0.0, 1.0, 0.3, 0.75]);
}

#[test]
fn auto_button_color_matches_reference() {
    let layout = GuiLayoutRect {
        instance_id: 42,
        class: ClassId::TextButton,
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 30.0,
        z_index: 1,
        rotation_degrees: 0.0,
        clips_descendants: false,
        visible: true,
        clip: GuiClip::default(),
        opacity: 1.0,
        component: GuiObjectComponent::new(GuiObjectKind::TextButton),
        padding: [0.0; 4],
        transform: None,
    };
    let base = layout.component.background_color;
    assert_eq!(button_background_color(&layout, None, None), base);
    assert_eq!(
        button_background_color(&layout, Some(42), None),
        base.map(|channel| channel * 0.7)
    );
    assert_eq!(
        button_background_color(&layout, Some(42), Some(42)),
        base.map(|channel| channel + (1.0 - channel) * 0.3)
    );
    assert_eq!(
        button_background_color(&layout, None, Some(42)),
        base.map(|channel| channel * 0.7)
    );
}

#[test]
fn transparent_label_emits_text_run() {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.size = [
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
        UDimValue {
            scale: 0.0,
            offset: 40,
        },
    ];
    label.background_transparency = 1.0;
    label.border_size_pixel = 0;
    label.text.as_mut().unwrap().text = "Hello World".to_owned();
    let label = arena.allocate(
        ClassId::TextLabel,
        "Label",
        InstanceComponent::GuiObject(label),
    );
    arena.set_parent(label, Some(screen)).unwrap();

    let data = GuiRenderData::from_arena(&arena, (640, 480), (0.0, 0.0, 0.0, 0.0));
    assert!(data.quads.is_empty());
    assert_eq!(data.text_runs.len(), 1);
    assert_eq!(data.text_runs[0].text, "Hello World");
}

#[test]
fn font_switch_drops_cached_layouts() {
    use asterune_runtime::gui::resolve_gui_layout_shared;

    let mut arena = InstanceArena::new();
    let label = arena.allocate(
        ClassId::TextLabel,
        "Label",
        InstanceComponent::GuiObject(GuiObjectComponent::new(GuiObjectKind::TextLabel)),
    );
    let canvas = GuiClipRect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
    };
    let before = resolve_gui_layout_shared(&arena, label, canvas, true);
    asterune_text::set_system_fonts(true);
    let after = resolve_gui_layout_shared(&arena, label, canvas, true);
    assert!(!std::sync::Arc::ptr_eq(&before, &after));
}
