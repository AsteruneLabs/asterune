pub mod access;
mod component_values;
pub mod focus;
mod gui_object;
mod layout;
mod player_ui;
mod scene;
mod stats;
mod text_edit;
mod types;

pub use component_values::{Corner, Effect, Layout, Padding, Stroke};
pub use gui_object::{
    BUILT_IN_UI_COUNT, ButtonProperties, DEFAULT_PIXELS_PER_METRE, GuiComponents,
    GuiLayerComponent, GuiLayoutComponent, GuiObjectComponent, ImageProperties,
    SURFACE_SIZING_FIXED, SURFACE_SIZING_PIXELS_PER_METER, SceneProperties, ScrollingProperties,
    VideoProperties,
};
pub use layout::{
    GuiAffine, GuiBoxModel, GuiClip, GuiClipMask, GuiClipRect, GuiLayoutMemo, GuiLayoutRect,
    GuiRotation, GuiSpecialIds, gui_box_model, own_padding, resolve_gui_layout,
    resolve_gui_layout_in_rect, resolve_gui_layout_rect, resolve_gui_layout_screen,
    resolve_gui_layout_shared, rotate_point as rotate_gui_point, screen_canvas, scroll_canvas,
    warm_gui_layouts,
};
pub use player_ui::{is_player_ui, modal_shown, setup_player_ui};
pub use scene::{
    SceneItem, advance_scene_orbits, scene_camera, scene_content_bounds, scene_parts,
    scene_signature,
};
pub use stats::GuiLayoutStats;
pub use stats::layout_nanos;
pub use text_edit::{
    Caret, Edit as TextEdit, MAX_CHARS as TEXT_BOX_MAX_CHARS, apply as apply_text_edit,
    clamp as clamp_text_index, line_at as text_line_at, selected as text_edit_selection,
    selected_range as text_edit_selected_range, word_at as text_word_at,
};
pub use types::{
    Align, BackdropBlur, ColorStop, EffectTarget, Flow, GradientPaint, GradientStyle, GuiDecor,
    GuiEffect, GuiLayerKind, GuiLayoutKind, GuiLinePaint, GuiObjectKind, Justify, LayoutMode,
    PaintTarget, ShadowCast, StrokeAlign,
};

pub use asterune_core_types::text::{
    MAX_TEXT_CHARS, TextBoxProperties, TextContent, TextProperties, TextXAlignment, TextYAlignment,
    limit_text, rich_text,
};
