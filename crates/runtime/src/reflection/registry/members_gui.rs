use crate::instance::ClassId;
use crate::reflection::Variant;
use crate::reflection::registry::descriptors::{MemberDescriptor, declared, property};

pub(super) fn add_members_gui(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == ScreenGui {
        members.extend(crate::world_api::screen_gui_toggle_reflection(id));
    } else if id.is_a("GuiLayerCollector") {
        members.extend([property("Enabled", Variant::Bool(true))]);
    }
    if id == BillboardGui {
        let placement = crate::world_api::billboard_gui_placement_reflection(id);
        let layer = crate::world_api::billboard_gui_layer_reflection(id);
        members.extend([
            declared(&layer, "Adornee"),
            declared(&layer, "Size"),
            declared(&placement, "ViewOffset"),
            declared(&placement, "ExtentsOffset"),
            declared(&layer, "SizeOffset"),
            declared(&placement, "AlwaysOnTop"),
            declared(&layer, "Active"),
            declared(&layer, "PlayerToHideFrom"),
        ]);
    }
    if id == SurfaceGui {
        let surface = crate::world_api::surface_gui_surface_reflection(id);
        members.extend([
            declared(&surface, "Adornee"),
            declared(&surface, "Active"),
            declared(&surface, "CanvasSize"),
        ]);
        members.extend(
            [
                "Face",
                "AlwaysOnTop",
                "LightInfluence",
                "Brightness",
                "SizingMode",
                "PixelsPerMeter",
            ]
            .map(|name| declared(&surface, name)),
        );
    }
    if id.is_a("GuiBase2d") && !id.is_a("GuiObject") {
        members.extend(crate::world_api::gui_base2d_geometry_reflection(id));
    }
    if id.is_a("GuiObject") {
        let style = crate::world_api::gui_object_style_reflection(id);
        let layout = crate::world_api::gui_object_layout_reflection(id);
        let behavior = crate::world_api::gui_object_behavior_reflection(id);
        let frame = crate::world_api::gui_object_frame_reflection(id);
        let geometry = crate::world_api::gui_base2d_geometry_reflection(id);
        let input = crate::world_api::gui_object_input_reflection(id);
        let focus = crate::world_api::gui_object_focus_reflection(id);
        let focus_signals = crate::world_api::gui_object_focus_signals_reflection(id);
        let state = crate::world_api::gui_object_state_reflection(id);
        members.extend([
            declared(&layout, "Position"),
            declared(&layout, "Size"),
            declared(&style, "AnchorPoint"),
            declared(&frame, "AutomaticSize"),
            declared(&frame, "Rotation"),
            declared(&frame, "Skew"),
            declared(&style, "BackgroundColor"),
            declared(&style, "BackgroundTransparency"),
            declared(&frame, "BorderColor"),
            declared(&frame, "BorderMode"),
            declared(&style, "BorderSizePixel"),
            declared(&style, "CornerRadius"),
            declared(&frame, "Corners"),
            declared(&layout, "Visible"),
            declared(&layout, "Active"),
            declared(&behavior, "Interactable"),
            declared(&frame, "InputSink"),
            declared(&state, "GuiState"),
            declared(&focus, "Focusable"),
            declared(&focus, "FocusOrder"),
            declared(&focus, "FocusScope"),
            declared(&focus, "ArrowKeys"),
            declared(&focus, "ShowFocusRing"),
            declared(&focus, "FocusRing"),
            declared(&focus, "NextFocusLeft"),
            declared(&focus, "NextFocusRight"),
            declared(&focus, "NextFocusUp"),
            declared(&focus, "NextFocusDown"),
            declared(&focus, "ActiveDescendant"),
            declared(&focus, "AccessibleName"),
            declared(&focus, "AccessibleDescription"),
            declared(&focus, "AccessibleRole"),
            declared(&focus, "AccessibleHidden"),
            declared(&focus, "AccessibleChecked"),
            declared(&focus, "AccessibleExpanded"),
            declared(&focus, "AccessibleSelected"),
            declared(&focus, "AccessibleValue"),
            declared(&focus, "AccessibleMin"),
            declared(&focus, "AccessibleMax"),
            declared(&focus, "AccessibleText"),
            declared(&focus, "AccessibleCaret"),
            property("OnKey", Variant::Nil),
            declared(&behavior, "ClipsDescendants"),
            declared(&behavior, "Draggable"),
            declared(&style, "LayoutOrder"),
            declared(&frame, "Grow"),
            declared(&frame, "Layout"),
            declared(&frame, "Opacity"),
            declared(&frame, "SizeConstraint"),
            declared(&style, "ZIndex"),
            declared(&geometry, "AbsolutePosition"),
            declared(&geometry, "AbsoluteSize"),
            declared(&geometry, "AbsoluteRotation"),
            declared(&input, "InputBegan"),
            declared(&input, "InputChanged"),
            declared(&input, "InputEnded"),
            declared(&input, "PointerEntered"),
            declared(&input, "PointerExited"),
            declared(&input, "PointerMoved"),
            declared(&input, "MouseWheelForward"),
            declared(&input, "MouseWheelBackward"),
            declared(&focus_signals, "Focused"),
            declared(&focus_signals, "FocusLost"),
            declared(&focus_signals, "ContextRequested"),
            declared(&input, "DragBegin"),
            declared(&input, "DragStopped"),
        ]);
    }
    if matches!(id, ImageLabel | ImageButton) {
        let image = crate::world_api::gui_object_image_reflection(id);
        members.extend([
            declared(&image, "Image"),
            declared(&image, "ImageColor"),
            declared(&image, "ImageTransparency"),
            declared(&image, "ImageRectOffset"),
            declared(&image, "ImageRectSize"),
            declared(&image, "ScaleType"),
            declared(&image, "SliceCenter"),
            declared(&image, "SliceScale"),
            declared(&image, "ResampleMode"),
            declared(&image, "TileSize"),
        ]);
    }
    if matches!(id, TextLabel | TextButton | TextBox) {
        let typography = crate::world_api::gui_object_typography_reflection(id);
        let text = crate::world_api::gui_object_text_reflection(id);
        members.extend([
            declared(&text, "Text"),
            declared(&typography, "FontWeight"),
            declared(&typography, "FontStyle"),
            declared(&typography, "FontFace"),
            declared(&text, "TextSize"),
            declared(&text, "TextColor"),
            declared(&typography, "TextTransparency"),
            declared(&typography, "TextStrokeColor"),
            declared(&typography, "TextStrokeTransparency"),
            declared(&typography, "TextXAlignment"),
            declared(&typography, "TextYAlignment"),
            declared(&text, "TextWrapped"),
        ]);
    }
    if matches!(id, TextLabel | TextButton | TextBox) {
        let links = crate::world_api::gui_object_links_reflection(id);
        members.push(declared(&links, "LinkActivated"));
    }
    if matches!(id, TextButton | ImageButton) {
        let button = crate::world_api::gui_button_behavior_reflection(id);
        let press = crate::world_api::gui_button_press_reflection(id);
        let activation = crate::world_api::gui_button_activation_reflection(id);
        members.extend([
            declared(&button, "AutoButtonColor"),
            declared(&button, "Modal"),
            declared(&press, "Pressed"),
            declared(&press, "Released"),
            declared(&activation, "Activated"),
        ]);
    }
    if id == TextBox {
        let editing = crate::world_api::text_box_editing_reflection(id);
        let press = crate::world_api::text_box_press_reflection(id);
        members.extend([
            declared(&editing, "ClearTextOnFocus"),
            declared(&editing, "MultiLine"),
            declared(&editing, "TextEditable"),
            declared(&press, "Pressed"),
            declared(&press, "Released"),
            declared(&editing, "CaptureFocus"),
            declared(&editing, "ReleaseFocus"),
        ]);
    }
    if id == SceneFrame {
        let view = crate::world_api::scene_frame_view_reflection(id);
        let drawing = crate::world_api::scene_frame_drawing_reflection(id);
        members.extend(
            [
                "CameraTransform",
                "FieldOfView",
                "CurrentCamera",
                "Framing",
                "FramingPadding",
                "OrbitSpeed",
                "Ambient",
                "LightColor",
                "LightDirection",
                "LightBrightness",
                "Environment",
                "Tint",
                "TintTransparency",
                "Resolution",
                "RenderMode",
                "ShowsWorld",
                "Redraw",
            ]
            .map(|name| declared(&view, name)),
        );
        members.push(declared(&drawing, "GetContentBounds"));
    }
    if id == VideoFrame {
        let playback = crate::world_api::video_frame_playback_reflection(id);
        let picture = crate::world_api::video_frame_picture_reflection(id);
        let state = crate::world_api::video_frame_state_reflection(id);
        let video = |name: &str| {
            playback
                .iter()
                .chain(&picture)
                .chain(&state)
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend(
            [
                "Asset",
                "Autoplay",
                "Playing",
                "Looped",
                "Volume",
                "PlaybackSpeed",
                "PlaybackPosition",
                "Duration",
                "Resolution",
                "FrameRate",
                "Status",
                "LoadError",
                "VideoColor",
                "VideoTransparency",
                "ScaleType",
                "ResampleMode",
                "SoundGroup",
                "RolloffMinDistance",
                "RolloffMaxDistance",
                "RollOffMode",
            ]
            .map(video),
        );
        members.extend(crate::world_api::video_frame_control_reflection(id));
        members.extend(crate::world_api::video_frame_signals_reflection(id));
    }
    if id == ScrollingFrame {
        members.extend(crate::world_api::scrolling_frame_canvas_reflection(id));
    }
}
