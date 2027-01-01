use super::super::value::{
    get_bool, get_color, get_content, get_f32, get_f64, get_i32, get_ref, get_string,
    get_transform, get_u32, get_udim2, get_vector2, get_vector3, udim2_prop,
};
use super::super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, GuiImage, GuiScene, GuiScrolling, GuiText, GuiVideo, Record};

pub(in super::super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Frame | ImageLabel | ImageButton | TextLabel | TextButton | TextBox | ScrollingFrame
        | SceneFrame | VideoFrame => gui_object_from_props(class, p),
        _ => unreachable!("class routed to the gui::objects property codec"),
    }
}

pub(in super::super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::GuiObject {
            components,
            position,
            size,
            anchor_point,
            automatic_size,
            rotation_degrees,
            skew,
            background_color,
            background_transparency,
            border_color,
            border_mode,
            border_size_pixel,
            corner_radius,
            corner_radii,
            opacity,
            visible,
            active,
            interactable,
            catches_pointer,
            input_sink,
            focus,
            clips_descendants,
            draggable,
            layout_order,
            grow,
            layout,
            size_constraint,
            z_index,
            text,
            image,
            button,
            text_box,
            scrolling,
            scene,
            video,
            ..
        } => {
            super::components::records_props(components, p);
            if let Some(scene) = scene {
                scene_props(scene, p);
            }
            if let Some(video) = video {
                video_props(video, p);
            }
            p.insert("Position", udim2_prop(position));
            p.insert("Size", udim2_prop(size));
            p.insert("AnchorPoint", PropVal::Vector2(*anchor_point));
            p.insert("AutomaticSize", PropVal::Token(u32::from(*automatic_size)));
            p.insert("Rotation", PropVal::Float(*rotation_degrees));
            p.insert("Skew", PropVal::Vector2(*skew));
            p.insert("BackgroundColor", PropVal::Color(*background_color));
            p.insert(
                "BackgroundTransparency",
                PropVal::Float(*background_transparency),
            );
            p.insert("BorderColor", PropVal::Color(*border_color));
            p.insert("BorderMode", PropVal::Token(u32::from(*border_mode)));
            p.insert("BorderSizePixel", PropVal::Int(*border_size_pixel));
            p.insert("CornerRadius", PropVal::Float(*corner_radius));
            if let Some(radii) = corner_radii {
                let radii = radii.map(|radius| radius.to_string()).join(" ");
                p.insert("Corners", PropVal::String(radii));
            }
            if *opacity != 1.0 {
                p.insert("Opacity", PropVal::Float(*opacity));
            }
            p.insert("Visible", PropVal::Bool(*visible));
            p.insert("Active", PropVal::Bool(*active));
            p.insert("Interactable", PropVal::Bool(*interactable));
            p.insert("CatchesPointer", PropVal::Bool(*catches_pointer));
            p.insert("InputSink", PropVal::Token(u32::from(*input_sink)));
            focus_props(
                ClassId::from_name(&record.class).unwrap_or(ClassId::Frame),
                focus,
                p,
            );
            p.insert("ClipsDescendants", PropVal::Bool(*clips_descendants));
            p.insert("Draggable", PropVal::Bool(*draggable));
            p.insert("LayoutOrder", PropVal::Int(*layout_order));
            if *grow != 0.0 {
                p.insert("Grow", PropVal::Float(*grow));
            }
            if *layout != 0 {
                p.insert("Layout", PropVal::Token(u32::from(*layout)));
            }
            p.insert(
                "SizeConstraint",
                PropVal::Token(u32::from(*size_constraint)),
            );
            p.insert("ZIndex", PropVal::Int(*z_index));
            if let Some(text) = text {
                p.insert("Text", PropVal::String(text.text.clone()));
                p.insert("PlaceholderText", PropVal::String(text.placeholder.clone()));
                p.insert("PlaceholderColor", PropVal::Color(text.placeholder_color));
                p.insert("FontWeight", PropVal::Token(text.font_weight));
                p.insert("FontStyle", PropVal::Token(u32::from(text.font_italic)));
                p.insert("FontMono", PropVal::Bool(text.font_mono));
                p.insert("TextColor", PropVal::Color(text.text_color));
                p.insert("TextTransparency", PropVal::Float(text.text_transparency));
                p.insert("TextStrokeColor", PropVal::Color(text.text_stroke_color));
                p.insert(
                    "TextStrokeTransparency",
                    PropVal::Float(text.text_stroke_transparency),
                );
                p.insert("TextXAlignment", PropVal::Token(text.text_x_alignment));
                p.insert("TextYAlignment", PropVal::Token(text.text_y_alignment));
                p.insert("TextWrapped", PropVal::Bool(text.text_wrapped));
                p.insert("TextSize", PropVal::Float(text.text_size));
                p.insert("TextScaled", PropVal::Bool(text.text_scaled));
                p.insert(
                    "TextTruncate",
                    PropVal::Token(u32::from(text.text_truncate)),
                );
                p.insert("RichText", PropVal::Bool(text.rich_text));
                p.insert("LineHeight", PropVal::Float(text.line_height));
                p.insert("LetterSpacing", PropVal::Float(text.letter_spacing));
                p.insert(
                    "MaxVisibleGraphemes",
                    PropVal::Int(text.max_visible_graphemes),
                );
                p.insert("FontFace", PropVal::Content(text.font_face.clone()));
            }
            if let Some(image) = image {
                p.insert("Image", PropVal::Content(image.image.clone()));
                p.insert("ImageColor", PropVal::Color(image.image_color));
                p.insert(
                    "ImageTransparency",
                    PropVal::Float(image.image_transparency),
                );
                p.insert("ImageRectOffset", PropVal::Vector2(image.image_rect_offset));
                p.insert("ImageRectSize", PropVal::Vector2(image.image_rect_size));
                p.insert("ScaleType", PropVal::Token(image.scale_type));
                p.insert(
                    "SliceCenter",
                    PropVal::String(rect_string(image.slice_center)),
                );
                p.insert("SliceScale", PropVal::Float(image.slice_scale));
                p.insert(
                    "TileSize",
                    PropVal::UDim2 {
                        x: (image.tile_size[0].scale, image.tile_size[0].offset),
                        y: (image.tile_size[1].scale, image.tile_size[1].offset),
                    },
                );
                p.insert(
                    "ResampleMode",
                    PropVal::Token(u32::from(image.resample_mode)),
                );
            }
            if let Some(button) = button {
                p.insert("AutoButtonColor", PropVal::Bool(button[0]));
                p.insert("Modal", PropVal::Bool(button[1]));
            }
            if let Some(text_box) = text_box {
                p.insert("ClearTextOnFocus", PropVal::Bool(text_box[0]));
                p.insert("MultiLine", PropVal::Bool(text_box[1]));
                p.insert("TextEditable", PropVal::Bool(text_box[2]));
            }
            if let Some(scrolling) = scrolling {
                p.insert(
                    "ScrollingEnabled",
                    PropVal::Bool(scrolling.scrolling_enabled),
                );
                p.insert(
                    "CanvasPosition",
                    PropVal::Vector2(scrolling.canvas_position),
                );
                p.insert("CanvasSize", udim2_prop(&scrolling.canvas_size));
                p.insert(
                    "ScrollBarThickness",
                    PropVal::Int(scrolling.scroll_bar_thickness),
                );
                p.insert(
                    "ScrollBarImageColor",
                    PropVal::Color(scrolling.scroll_bar_color),
                );
                p.insert(
                    "ScrollBarImageTransparency",
                    PropVal::Float(1.0 - scrolling.scroll_bar_opacity),
                );
            }
        }
        _ => unreachable!("component routed to the gui::objects property codec"),
    }
}

fn gui_object_from_props(class: ClassId, p: &PropMap) -> Component {
    let kind: u8 = match class {
        ClassId::ImageLabel => 1,
        ClassId::ImageButton => 2,
        ClassId::TextLabel => 3,
        ClassId::TextButton => 4,
        ClassId::TextBox => 5,
        ClassId::ScrollingFrame => 6,
        ClassId::SceneFrame => 7,
        ClassId::VideoFrame => 8,
        _ => 0,
    };
    let text = matches!(
        class,
        ClassId::TextLabel | ClassId::TextButton | ClassId::TextBox
    )
    .then(|| GuiText {
        text: get_string(p, "Text").unwrap_or_default(),
        font_weight: get_u32(p, "FontWeight").unwrap_or_else(|| {
            crate::text_metrics::GuiFontFace::from_font_wire(get_u32(p, "Font").unwrap_or(0)).0
        }),
        font_italic: get_u32(p, "FontStyle").map_or_else(
            || crate::text_metrics::GuiFontFace::from_font_wire(get_u32(p, "Font").unwrap_or(0)).1,
            |style| style == 1,
        ),
        font_mono: get_bool(p, "FontMono").unwrap_or_else(|| {
            crate::text_metrics::GuiFontFace::from_font_wire(get_u32(p, "Font").unwrap_or(0)).2
        }),
        font_size: text_size_points(p).round().clamp(1.0, 512.0) as u16,
        text_color: get_color(p, "TextColor").unwrap_or([0.0; 3]),
        text_transparency: get_f32(p, "TextTransparency").unwrap_or(0.0),
        text_stroke_color: get_color(p, "TextStrokeColor").unwrap_or([0.0; 3]),
        text_stroke_transparency: get_f32(p, "TextStrokeTransparency").unwrap_or(1.0),
        text_x_alignment: get_u32(p, "TextXAlignment").unwrap_or(2),
        text_y_alignment: get_u32(p, "TextYAlignment").unwrap_or(1),
        text_wrapped: get_bool(p, "TextWrapped").unwrap_or(false),
        text_size: text_size_points(p),
        text_scaled: get_bool(p, "TextScaled").unwrap_or(false),
        text_truncate: get_u32(p, "TextTruncate").unwrap_or(0).min(2) as u8,
        rich_text: get_bool(p, "RichText").unwrap_or(false),
        line_height: get_f32(p, "LineHeight").unwrap_or(1.0),
        letter_spacing: get_f32(p, "LetterSpacing").unwrap_or(0.0),
        max_visible_graphemes: get_i32(p, "MaxVisibleGraphemes").unwrap_or(-1),
        font_face: get_string(p, "FontFace").unwrap_or_default(),
        placeholder: get_string(p, "PlaceholderText").unwrap_or_default(),
        placeholder_color: get_color(p, "PlaceholderColor").unwrap_or([178.0 / 255.0; 3]),
    });
    let image = matches!(class, ClassId::ImageLabel | ClassId::ImageButton).then(|| GuiImage {
        image: get_content(p, "Image").unwrap_or_default(),
        image_color: get_color(p, "ImageColor").unwrap_or([1.0; 3]),
        image_transparency: get_f32(p, "ImageTransparency").unwrap_or(0.0),
        image_rect_offset: get_vector2(p, "ImageRectOffset").unwrap_or([0.0; 2]),
        image_rect_size: get_vector2(p, "ImageRectSize").unwrap_or([0.0; 2]),
        scale_type: get_u32(p, "ScaleType").unwrap_or(0).min(4),
        slice_center: get_string(p, "SliceCenter")
            .and_then(|value| parse_rect_string(&value))
            .unwrap_or([0.0; 4]),
        slice_scale: get_f32(p, "SliceScale").unwrap_or(1.0),
        tile_size: get_udim2(p, "TileSize"),
        resample_mode: get_u32(p, "ResampleMode").unwrap_or(0).min(1) as u8,
    });
    let button = matches!(class, ClassId::TextButton | ClassId::ImageButton).then(|| {
        [
            get_bool(p, "AutoButtonColor").unwrap_or(true),
            get_bool(p, "Modal").unwrap_or(false),
        ]
    });
    let text_box = (class == ClassId::TextBox).then(|| {
        [
            get_bool(p, "ClearTextOnFocus").unwrap_or(true),
            get_bool(p, "MultiLine").unwrap_or(false),
            get_bool(p, "TextEditable").unwrap_or(true),
        ]
    });
    let scrolling = (class == ClassId::ScrollingFrame).then(|| GuiScrolling {
        scrolling_enabled: get_bool(p, "ScrollingEnabled").unwrap_or(true),
        canvas_position: get_vector2(p, "CanvasPosition").unwrap_or([0.0; 2]),
        canvas_size: get_udim2(p, "CanvasSize"),
        scroll_bar_thickness: get_i32(p, "ScrollBarThickness").unwrap_or(12),
        scroll_bar_color: get_color(p, "ScrollBarImageColor").unwrap_or([0.55, 0.55, 0.58]),
        scroll_bar_opacity: 1.0
            - get_f32(p, "ScrollBarImageTransparency")
                .unwrap_or(0.1)
                .clamp(0.0, 1.0),
    });
    let scene = (class == ClassId::SceneFrame).then(|| {
        let default = crate::gui::SceneProperties::default();
        let (camera_position, camera_rotation) = get_transform(p, "CameraTransform").unwrap_or((
            default.camera_position.to_array(),
            default.camera_rotation.to_array(),
        ));
        GuiScene {
            camera_position,
            camera_rotation,
            field_of_view: get_f32(p, "FieldOfView").unwrap_or(default.field_of_view),
            current_camera: get_ref(p, "CurrentCamera"),
            framing: get_u32(p, "Framing").map_or(default.framing, |value| value as u8),
            framing_padding: get_f32(p, "FramingPadding").unwrap_or(default.framing_padding),
            orbit_speed: get_f32(p, "OrbitSpeed").unwrap_or(default.orbit_speed),
            ambient: get_color(p, "Ambient").unwrap_or(default.ambient),
            light_color: get_color(p, "LightColor").unwrap_or(default.light_color),
            light_direction: get_vector3(p, "LightDirection")
                .unwrap_or(default.light_direction.to_array()),
            brightness: get_f32(p, "LightBrightness").unwrap_or(default.brightness),
            environment: get_bool(p, "Environment").unwrap_or(true),
            tint: get_color(p, "Tint")
                .or_else(|| get_color(p, "ImageColor"))
                .unwrap_or([1.0; 3]),
            tint_transparency: get_f32(p, "TintTransparency")
                .or_else(|| get_f32(p, "ImageTransparency"))
                .unwrap_or(0.0),
            resolution: get_f32(p, "Resolution").unwrap_or(1.0),
            render_mode: get_u32(p, "RenderMode")
                .map_or(crate::enums::SCENE_RENDER_ON_CHANGE, |value| value as u8),
            shows_world: get_bool(p, "ShowsWorld").unwrap_or(false),
        }
    });
    let video = (class == ClassId::VideoFrame).then(|| GuiVideo {
        asset: get_content(p, "Asset").unwrap_or_default(),
        autoplay: get_bool(p, "Autoplay").unwrap_or(false),
        playing: get_bool(p, "Playing").unwrap_or(false),
        looped: get_bool(p, "Looped").unwrap_or(false),
        volume: get_f32(p, "Volume").unwrap_or(1.0),
        speed: get_f32(p, "PlaybackSpeed").unwrap_or(1.0),
        position: get_f64(p, "PlaybackPosition").unwrap_or(0.0),
        cue_serial: get_i32(p, "PlaybackCue").unwrap_or(0) as u32,
        color: get_color(p, "VideoColor").unwrap_or([1.0; 3]),
        transparency: get_f32(p, "VideoTransparency").unwrap_or(0.0),
        scale_type: get_u32(p, "ScaleType").unwrap_or(0).min(4),
        resample_mode: get_u32(p, "ResampleMode").unwrap_or(0).min(1) as u8,
        sound_group: get_ref(p, "SoundGroup"),
        rolloff_min_distance: get_f32(p, "RolloffMinDistance").unwrap_or(2.8),
        rolloff_max_distance: get_f32(p, "RolloffMaxDistance").unwrap_or(28.0),
        rolloff_mode: get_u32(p, "RollOffMode").unwrap_or(0).min(2) as u8,
    });
    Component::GuiObject {
        components: super::components::records_from_props(p),
        kind,
        position: get_udim2(p, "Position"),
        size: get_udim2(p, "Size"),
        anchor_point: get_vector2(p, "AnchorPoint").unwrap_or([0.0; 2]),
        automatic_size: get_u32(p, "AutomaticSize").unwrap_or(0).min(3) as u8,
        rotation_degrees: get_f32(p, "Rotation").unwrap_or(0.0),
        skew: get_vector2(p, "Skew")
            .filter(|skew| skew.iter().all(|value| value.is_finite()))
            .unwrap_or([0.0; 2]),
        background_color: get_color(p, "BackgroundColor").unwrap_or([0.64, 0.635, 0.647]),
        background_transparency: get_f32(p, "BackgroundTransparency").unwrap_or(0.0),
        border_color: get_color(p, "BorderColor").unwrap_or([0.105, 0.164, 0.207]),
        border_mode: get_u32(p, "BorderMode").unwrap_or(0).min(2) as u8,
        border_size_pixel: get_i32(p, "BorderSizePixel").unwrap_or(1),
        corner_radius: get_f32(p, "CornerRadius").unwrap_or(0.0),
        opacity: get_f32(p, "Opacity").map_or(1.0, |opacity| opacity.clamp(0.0, 1.0)),
        corner_radii: get_string(p, "Corners").and_then(|text| {
            let radii: Vec<f32> = text
                .split_whitespace()
                .filter_map(|radius| radius.parse().ok())
                .collect();
            <[f32; 4]>::try_from(radii).ok()
        }),
        visible: get_bool(p, "Visible").unwrap_or(true),
        active: get_bool(p, "Active").unwrap_or(matches!(
            class,
            ClassId::ImageButton | ClassId::TextButton | ClassId::TextBox | ClassId::ScrollingFrame
        )),
        interactable: get_bool(p, "Interactable").unwrap_or(true),
        input_sink: match get_u32(p, "InputSink").unwrap_or(0) {
            1 => 1,
            100 => 100,
            _ => 0,
        },
        catches_pointer: get_bool(p, "CatchesPointer").unwrap_or(true),
        focus: focus_from_props(class, p),
        clips_descendants: get_bool(p, "ClipsDescendants").unwrap_or(false),
        draggable: get_bool(p, "Draggable").unwrap_or(false),
        layout_order: get_i32(p, "LayoutOrder").unwrap_or(0),
        grow: get_f32(p, "Grow").unwrap_or(0.0).max(0.0),
        layout: get_u32(p, "Layout").unwrap_or(0).min(1) as u8,
        size_constraint: get_u32(p, "SizeConstraint").unwrap_or(0).min(2) as u8,
        z_index: get_i32(p, "ZIndex").unwrap_or(1),
        text,
        image,
        button,
        text_box,
        scrolling,
        scene,
        video,
    }
}

fn text_size_points(p: &PropMap) -> f32 {
    get_f32(p, "TextSize").unwrap_or_else(|| font_size_points(get_u32(p, "FontSize").unwrap_or(0)))
}

fn font_size_points(value: u32) -> f32 {
    const SIZES: [f32; 15] = [
        8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 18.0, 24.0, 36.0, 48.0, 28.0, 32.0, 42.0, 60.0, 96.0,
    ];
    SIZES.get(value as usize).copied().unwrap_or(8.0)
}

fn parse_rect_string(value: &str) -> Option<[f32; 4]> {
    let mut parts = value.split(',').map(str::trim).map(str::parse::<f32>);
    Some([
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    ])
}

fn rect_string(rect: [f32; 4]) -> String {
    format!("{},{},{},{}", rect[0], rect[1], rect[2], rect[3])
}

fn scene_props(scene: &GuiScene, p: &mut PropMap) {
    p.insert("CurrentCamera", PropVal::Ref(scene.current_camera));
    p.insert(
        "CameraTransform",
        PropVal::Transform {
            position: scene.camera_position,
            rotation: scene.camera_rotation,
        },
    );
    p.insert("FieldOfView", PropVal::Float(scene.field_of_view));
    p.insert("Framing", PropVal::Token(u32::from(scene.framing)));
    p.insert("FramingPadding", PropVal::Float(scene.framing_padding));
    p.insert("OrbitSpeed", PropVal::Float(scene.orbit_speed));
    p.insert("Ambient", PropVal::Color(scene.ambient));
    p.insert("LightColor", PropVal::Color(scene.light_color));
    p.insert("LightDirection", PropVal::Vector3(scene.light_direction));
    p.insert("LightBrightness", PropVal::Float(scene.brightness));
    p.insert("Environment", PropVal::Bool(scene.environment));
    p.insert("Tint", PropVal::Color(scene.tint));
    p.insert("TintTransparency", PropVal::Float(scene.tint_transparency));
    p.insert("Resolution", PropVal::Float(scene.resolution));
    p.insert("RenderMode", PropVal::Token(u32::from(scene.render_mode)));
    p.insert("ShowsWorld", PropVal::Bool(scene.shows_world));
}

fn video_props(video: &GuiVideo, p: &mut PropMap) {
    p.insert("Asset", PropVal::Content(video.asset.clone()));
    p.insert("Autoplay", PropVal::Bool(video.autoplay));
    p.insert("Playing", PropVal::Bool(video.playing));
    p.insert("Looped", PropVal::Bool(video.looped));
    p.insert("Volume", PropVal::Float(video.volume));
    p.insert("PlaybackSpeed", PropVal::Float(video.speed));
    p.insert("PlaybackPosition", PropVal::Double(video.position));
    p.insert("PlaybackCue", PropVal::Int(video.cue_serial as i32));
    p.insert("VideoColor", PropVal::Color(video.color));
    p.insert("VideoTransparency", PropVal::Float(video.transparency));
    p.insert("ScaleType", PropVal::Token(video.scale_type));
    p.insert(
        "ResampleMode",
        PropVal::Token(u32::from(video.resample_mode)),
    );
    p.insert("SoundGroup", PropVal::Ref(video.sound_group));
    p.insert(
        "RolloffMinDistance",
        PropVal::Float(video.rolloff_min_distance),
    );
    p.insert(
        "RolloffMaxDistance",
        PropVal::Float(video.rolloff_max_distance),
    );
    p.insert("RollOffMode", PropVal::Token(u32::from(video.rolloff_mode)));
}

fn focus_props(class: ClassId, focus: &crate::place::GuiFocusRecord, p: &mut PropMap) {
    let focusable = focus
        .focusable
        .unwrap_or_else(|| crate::gui::focus::focusable_by_default(class));
    p.insert("Focusable", PropVal::Bool(focusable));
    p.insert("FocusOrder", PropVal::Int(focus.order));
    p.insert("FocusScope", PropVal::Token(u32::from(focus.scope)));
    p.insert("ArrowKeys", PropVal::Token(u32::from(focus.arrow_keys)));
    p.insert("ShowFocusRing", PropVal::Bool(focus.show_ring));
    p.insert("FocusRing", PropVal::Ref(focus.ring));
    p.insert("ActiveDescendant", PropVal::Ref(focus.active_descendant));
    p.insert("NextFocusLeft", PropVal::Ref(focus.next[0]));
    p.insert("NextFocusRight", PropVal::Ref(focus.next[1]));
    p.insert("NextFocusUp", PropVal::Ref(focus.next[2]));
    p.insert("NextFocusDown", PropVal::Ref(focus.next[3]));
    let access = focus.access.clone().unwrap_or_default();
    p.insert("AccessibleName", PropVal::String(access.name));
    p.insert("AccessibleDescription", PropVal::String(access.description));
    p.insert(
        "AccessibleRole",
        PropVal::Token(u32::from(access.role.wire_value())),
    );
    p.insert("AccessibleHidden", PropVal::Bool(access.hidden));
    p.insert(
        "AccessibleChecked",
        PropVal::Token(u32::from(access.checked.wire_value())),
    );
    p.insert(
        "AccessibleExpanded",
        PropVal::Token(u32::from(access.expanded.wire_value())),
    );
    p.insert("AccessibleSelected", PropVal::Bool(access.selected));
    p.insert("AccessibleValue", PropVal::Double(access.value));
    p.insert("AccessibleMin", PropVal::Double(access.min));
    p.insert("AccessibleMax", PropVal::Double(access.max));
    p.insert("AccessibleText", PropVal::String(access.text));
    p.insert("AccessibleCaret", PropVal::Int(access.caret));
}

fn focus_from_props(class: ClassId, p: &PropMap) -> crate::place::GuiFocusRecord {
    let takes_focus = crate::gui::focus::focusable_by_default(class);
    crate::place::GuiFocusRecord {
        focusable: get_bool(p, "Focusable").filter(|focusable| *focusable != takes_focus),
        order: get_i32(p, "FocusOrder").unwrap_or(0),
        ring: get_ref(p, "FocusRing"),
        show_ring: get_bool(p, "ShowFocusRing").unwrap_or(true),
        next: [
            get_ref(p, "NextFocusLeft"),
            get_ref(p, "NextFocusRight"),
            get_ref(p, "NextFocusUp"),
            get_ref(p, "NextFocusDown"),
        ],
        scope: get_u32(p, "FocusScope").unwrap_or(0).min(3) as u8,
        arrow_keys: get_u32(p, "ArrowKeys").unwrap_or(0).min(3) as u8,
        active_descendant: get_ref(p, "ActiveDescendant"),
        access: Some(crate::gui::access::GuiAccess {
            name: get_string(p, "AccessibleName").unwrap_or_default(),
            description: get_string(p, "AccessibleDescription").unwrap_or_default(),
            role: crate::gui::access::AccessibleRole::from_wire(
                get_u32(p, "AccessibleRole").unwrap_or(0).min(255) as u8,
            ),
            hidden: get_bool(p, "AccessibleHidden").unwrap_or(false),
            checked: crate::gui::access::Checked::from_wire(
                get_u32(p, "AccessibleChecked").unwrap_or(0).min(255) as u8,
            ),
            expanded: crate::gui::access::Expanded::from_wire(
                get_u32(p, "AccessibleExpanded").unwrap_or(0).min(255) as u8,
            ),
            selected: get_bool(p, "AccessibleSelected").unwrap_or(false),
            value: get_f64(p, "AccessibleValue").unwrap_or(0.0),
            min: get_f64(p, "AccessibleMin").unwrap_or(0.0),
            max: get_f64(p, "AccessibleMax").unwrap_or(0.0),
            text: get_string(p, "AccessibleText").unwrap_or_default(),
            caret: get_i32(p, "AccessibleCaret").unwrap_or(0).max(0),
        })
        .filter(|access| !access.is_default()),
    }
}
