use crate::instance::{InstanceArena, InstanceComponent, SaveFilter};
use crate::place::{
    Component, Document, GuiAspectRecord, GuiBackdropRecord, GuiGradientRecord, GuiImage, GuiScene,
    GuiScrolling, GuiShadowRecord, GuiStackRecord, GuiStrokeRecord, GuiText, GuiUDim,
    PLACE_FORMAT_VERSION, PlaceError, Record,
};

pub(crate) fn record_for(node: &crate::instance::InstanceNode) -> Record {
    record_for_detaching(node, false)
}

fn record_for_detaching(node: &crate::instance::InstanceNode, detach_terrain: bool) -> Record {
    Record {
        id: node.id,
        class: node.class.name().into(),
        name: node.name.clone(),
        archivable: node.archivable,
        parent: node.parent,
        attributes: crate::reflection::attributes_to_wire(&node.attributes),
        tags: node.tags.iter().cloned().collect(),
        unique_id: node.unique_id,
        scene: node.scene.as_deref().cloned(),
        components: Default::default(),
        locked: node.editor_locked,
        component: match &node.component {
            InstanceComponent::None => Component::None,
            InstanceComponent::Remote(remote) => Component::Remote(*remote),
            InstanceComponent::Object(object) => {
                Component::Object(Box::new(crate::serialize::props::ObjectRecord::of(object)))
            }
            InstanceComponent::Terrain(terrain) if detach_terrain => {
                Component::Terrain(terrain.to_record_without_ground())
            }
            InstanceComponent::Terrain(terrain) => Component::Terrain(terrain.to_record()),
            InstanceComponent::Environment(value) => Component::Environment(value.clone()),
            InstanceComponent::LightingScenario(value) => {
                Component::LightingScenario(value.clone())
            }
            InstanceComponent::MaterialVariant(value) => Component::MaterialVariant(value.clone()),
            InstanceComponent::WorldSettings(value) => Component::WorldSettings(*value),
            InstanceComponent::NetworkSettings(value) => Component::NetworkSettings(*value),
            InstanceComponent::Camera(value) => Component::Camera(value.clone()),
            InstanceComponent::Joint(value) => Component::Joint {
                kind: value.kind,
                object0: value.object0,
                object1: value.object1,
                c0_position: value.c0_position.to_array(),
                c0_rotation: value.c0_rotation.to_array(),
                c1_position: value.c1_position.to_array(),
                c1_rotation: value.c1_rotation.to_array(),
                desired_angle: value.desired_angle,
                max_velocity: value.max_velocity,
                transform_position: value.transform_position.to_array(),
                transform_rotation: value.transform_rotation.to_array(),
                enabled: value.enabled,
            },
            InstanceComponent::Prompts(value) => Component::Prompts(value.clone()),
            InstanceComponent::Chat(value) => Component::Chat(value.clone()),
            InstanceComponent::Player(_) => Component::None,
            InstanceComponent::Constraint(value) => Component::Constraint(*value),
            InstanceComponent::PartLink(value) => Component::PartLink(*value),
            InstanceComponent::Explosion(_) => Component::None,
            InstanceComponent::FaceAppearance(value) => Component::FaceAppearance {
                texture: value.texture.clone(),
                face: value.face,
                transparency: value.transparency,
                metres_per_tile_u: value.metres_per_tile_u,
                metres_per_tile_v: value.metres_per_tile_v,
                tiled: value.tiled,
            },
            InstanceComponent::Light(value) => Component::Light(value.clone()),
            InstanceComponent::Particle(value) => Component::Particle(value.clone()),
            InstanceComponent::Beam(value) => Component::Beam(value.clone()),
            InstanceComponent::Trail(value) => Component::Trail(value.clone()),
            InstanceComponent::StatsItem(value) => Component::StatsItem(value.clone()),
            InstanceComponent::TranslationTable(value) => {
                Component::TranslationTable(value.clone())
            }
            InstanceComponent::SelectionService(_)
            | InstanceComponent::UI(_)
            | InstanceComponent::Animations(_) => Component::None,
            InstanceComponent::PhysicsSettings(value) => Component::PhysicsSettings(value.clone()),
            InstanceComponent::Audio(value) => Component::Audio {
                doppler_scale: value.doppler_scale,
                distance_factor: value.distance_factor,
                rolloff_scale: value.rolloff_scale,
                ambient_reverb: value.ambient_reverb,
                respect_filtering_enabled: value.respect_filtering_enabled,
                master_volume: value.master_volume,
                listener: value.listener,
            },
            InstanceComponent::Sound(value) => Component::Sound(value.clone()),
            InstanceComponent::SoundGroup(value) => Component::SoundGroup(value.clone()),
            InstanceComponent::SoundEffect(value) => Component::SoundEffect(value.clone()),
            InstanceComponent::PlayersService(value) => Component::PlayersService(value.clone()),
            InstanceComponent::Script(value) => Component::Script(value.clone()),
            InstanceComponent::ExecutionGroup(value) => Component::ExecutionGroup(*value),
            InstanceComponent::Foliage(value) => Component::Foliage(value.clone()),
            InstanceComponent::Pathfinding(value) => Component::Pathfinding(value.clone()),
            InstanceComponent::ShaderEffect(value) => Component::ShaderEffect(value.clone()),
            InstanceComponent::ShaderSource(value) => Component::ShaderSource(value.clone()),
            InstanceComponent::Animation(value) => Component::Animation(value.clone()),
            InstanceComponent::KeyframeSequence(value) => {
                Component::KeyframeSequence(value.clone())
            }
            InstanceComponent::Keyframe(value) => Component::Keyframe(value.clone()),
            InstanceComponent::Pose(value) => Component::Pose(value.clone()),
            InstanceComponent::KeyframeMarker(value) => Component::KeyframeMarker(value.clone()),
            InstanceComponent::AnimationGraph(value) => Component::AnimationGraph(value.clone()),
            InstanceComponent::RetargetProfile(value) => Component::RetargetProfile(value.clone()),
            InstanceComponent::RigControl(value) => Component::RigControl(value.clone()),
            InstanceComponent::GuiLayer(value) => Component::GuiLayer {
                components: value.components.iter().map(gui_component_record).collect(),
                display_order: value.display_order,
                ignore_gui_inset: value.ignore_gui_inset,
                z_index_behavior: value.z_index_behavior,
                distance_lower_limit: value.distance_lower_limit,
                distance_upper_limit: value.distance_upper_limit,
                extents_offset_world_space: value.extents_offset_world_space,
                world_offset: value.world_offset,
                player_to_hide_from: value.player_to_hide_from,
                kind: match value.kind {
                    crate::gui::GuiLayerKind::Screen => 0,
                    crate::gui::GuiLayerKind::Billboard => 1,
                    crate::gui::GuiLayerKind::Surface => 2,
                },
                enabled: value.enabled,
                active: value.active,
                always_on_top: value.always_on_top,
                adornee: value.adornee,
                size: value.size.map(|v| GuiUDim {
                    scale: v.scale,
                    offset: v.offset,
                }),
                view_offset: value.view_offset,
                extents_offset: value.extents_offset,
                size_offset: value.size_offset,
                canvas_size: value.canvas_size,
                sizing_mode: value.sizing_mode,
                pixels_per_metre: value.pixels_per_metre,
                face: value.face,
                light_influence: value.light_influence,
                brightness: value.brightness,
            },
            InstanceComponent::GuiObject(value) => Component::GuiObject {
                components: value.components.iter().map(gui_component_record).collect(),
                kind: match value.kind {
                    crate::gui::GuiObjectKind::Frame => 0,
                    crate::gui::GuiObjectKind::ImageLabel => 1,
                    crate::gui::GuiObjectKind::ImageButton => 2,
                    crate::gui::GuiObjectKind::TextLabel => 3,
                    crate::gui::GuiObjectKind::TextButton => 4,
                    crate::gui::GuiObjectKind::TextBox => 5,
                    crate::gui::GuiObjectKind::ScrollingFrame => 6,
                    crate::gui::GuiObjectKind::SceneFrame => 7,
                    crate::gui::GuiObjectKind::VideoFrame => 8,
                },
                position: value.position.map(|v| GuiUDim {
                    scale: v.scale,
                    offset: v.offset,
                }),
                size: value.size.map(|v| GuiUDim {
                    scale: v.scale,
                    offset: v.offset,
                }),
                anchor_point: value.anchor_point,
                automatic_size: value.automatic_size,
                rotation_degrees: value.rotation_degrees,
                skew: value.skew,
                background_color: value.background_color,
                background_transparency: value.background_transparency,
                border_color: value.border_color,
                border_mode: value.border_mode,
                border_size_pixel: value.border_size_pixel,
                corner_radius: value.corner_radius,
                opacity: value.opacity,
                corner_radii: value.corner_radii,
                visible: value.visible,
                active: value.active,
                interactable: value.interactable,
                input_sink: value.input_sink,
                focus: crate::place::GuiFocusRecord::kept(
                    &value.focus,
                    crate::gui::focus::focusable_by_default(node.class),
                ),
                catches_pointer: value.catches_pointer,
                clips_descendants: value.clips_descendants,
                draggable: value.draggable,
                layout_order: value.layout_order,
                grow: value.grow,
                layout: value.layout.wire_value(),
                size_constraint: value.size_constraint,
                z_index: value.z_index,
                text: value.text.as_ref().map(|text| GuiText {
                    text: text.text.clone(),
                    font_weight: text.font_weight,
                    font_italic: text.font_italic,
                    font_mono: text.font_mono,
                    font_size: text.font_size,
                    text_color: text.text_color,
                    text_transparency: text.text_transparency,
                    text_stroke_color: text.text_stroke_color,
                    text_stroke_transparency: text.text_stroke_transparency,
                    text_x_alignment: text.text_x_alignment.wire_value(),
                    text_y_alignment: text.text_y_alignment.wire_value(),
                    text_wrapped: text.text_wrapped,
                    text_size: text.text_size,
                    text_scaled: text.text_scaled,
                    text_truncate: text.text_truncate,
                    rich_text: text.rich_text,
                    line_height: text.line_height,
                    letter_spacing: text.letter_spacing,
                    max_visible_graphemes: text.max_visible_graphemes,
                    font_face: text.font_face.clone(),
                    placeholder: text.placeholder.clone(),
                    placeholder_color: text.placeholder_color,
                }),
                image: value.image.as_ref().map(|image| GuiImage {
                    image: image.image.clone(),
                    image_color: image.image_color,
                    image_transparency: image.image_transparency,
                    image_rect_offset: image.image_rect_offset,
                    image_rect_size: image.image_rect_size,
                    scale_type: image.scale_type,
                    slice_center: image.slice_center,
                    slice_scale: image.slice_scale,
                    tile_size: [
                        GuiUDim {
                            scale: image.tile_size[0].scale,
                            offset: image.tile_size[0].offset,
                        },
                        GuiUDim {
                            scale: image.tile_size[1].scale,
                            offset: image.tile_size[1].offset,
                        },
                    ],
                    resample_mode: image.resample_mode,
                }),
                button: value
                    .button
                    .as_ref()
                    .map(|button| [button.auto_button_color, button.modal]),
                text_box: value.text_box.as_ref().map(|text_box| {
                    [
                        text_box.clear_text_on_focus,
                        text_box.multi_line,
                        text_box.text_editable,
                    ]
                }),
                scrolling: value.scrolling.as_ref().map(|scrolling| GuiScrolling {
                    scrolling_enabled: scrolling.scrolling_enabled,
                    canvas_position: scrolling.canvas_position,
                    canvas_size: scrolling.canvas_size.map(|v| GuiUDim {
                        scale: v.scale,
                        offset: v.offset,
                    }),
                    scroll_bar_thickness: scrolling.scroll_bar_thickness,
                    scroll_bar_color: scrolling.scroll_bar_color,
                    scroll_bar_opacity: scrolling.scroll_bar_opacity,
                }),
                scene: value.scene.as_ref().map(|scene| GuiScene {
                    camera_position: scene.camera_position.to_array(),
                    camera_rotation: scene.camera_rotation.to_array(),
                    field_of_view: scene.field_of_view,
                    current_camera: scene.current_camera,
                    framing: scene.framing,
                    framing_padding: scene.framing_padding,
                    orbit_speed: scene.orbit_speed,
                    ambient: scene.ambient,
                    light_color: scene.light_color,
                    light_direction: scene.light_direction.to_array(),
                    brightness: scene.brightness,
                    environment: scene.environment,
                    tint: scene.tint,
                    tint_transparency: scene.tint_transparency,
                    resolution: scene.resolution,
                    render_mode: scene.render_mode,
                    shows_world: scene.shows_world,
                }),
                video: value.video.as_deref().map(crate::place::GuiVideo::from),
            },
        },
    }
}

pub fn saved_alike(a: &InstanceArena, b: &InstanceArena, id: crate::instance::InstanceId) -> bool {
    let (left, right) = match (a.get(id), b.get(id)) {
        (Some(left), Some(right)) => (left, right),
        (None, None) => return true,
        _ => return false,
    };
    if left.class != right.class || left.children != right.children {
        return false;
    }
    if let (InstanceComponent::Terrain(mine), InstanceComponent::Terrain(theirs)) =
        (&left.component, &right.component)
        && mine.field != theirs.field
    {
        return false;
    }
    let record = |arena: &InstanceArena, node: &crate::instance::InstanceNode| {
        let mut record = Record {
            components: arena.component_wire(node.id),
            ..record_for_detaching(node, true)
        };
        let mesh = match &mut record.component {
            Component::Object(object) => object
                .mesh
                .as_mut()
                .map(|mesh| std::mem::take(&mut mesh.mesh))
                .unwrap_or_default(),
            _ => Default::default(),
        };
        (record, mesh)
    };
    let (left, left_mesh) = record(a, left);
    let (right, right_mesh) = record(b, right);
    if !std::sync::Arc::ptr_eq(&left_mesh, &right_mesh) && left_mesh != right_mesh {
        return false;
    }
    match (serde_json::to_vec(&left), serde_json::to_vec(&right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

pub(crate) fn build_records(arena: &InstanceArena, filter: SaveFilter) -> Vec<Record> {
    build_records_where(arena, filter, |_| true)
}

pub(crate) fn build_records_where(
    arena: &InstanceArena,
    filter: SaveFilter,
    include: impl Fn(crate::instance::InstanceId) -> bool,
) -> Vec<Record> {
    use rayon::prelude::*;
    let nodes: Vec<&crate::instance::InstanceNode> = arena
        .iter()
        .filter(|node| include(node.id) && arena.is_in_save_scope(node.id, filter))
        .collect();
    let mut records: Vec<Record> = nodes
        .par_iter()
        .with_min_len(64)
        .map(|node| {
            let mut record = record_for(node);
            record.components = arena.component_wire(node.id);
            if let Component::Object(saved) = &mut record.component {
                saved.forget_bake_requests();
            }
            record
        })
        .collect();
    settle_component_refs(&mut records, |id| arena.is_in_save_scope(id, filter));
    records
}

fn settle_component_refs(
    records: &mut [Record],
    saved: impl Fn(crate::instance::InstanceId) -> bool,
) {
    for record in records.iter_mut() {
        if let Component::GuiObject { components, .. } | Component::GuiLayer { components, .. } =
            &mut record.component
        {
            for effect in components.iter_mut().filter_map(|c| c.effect.as_mut()) {
                effect.shader = effect.shader.filter(|id| saved(*id));
            }
        }
    }
    if records
        .iter()
        .all(|record| record.components.is_empty() && record.attributes.is_empty())
    {
        return;
    }
    for record in records {
        crate::instance::ecs::refs::remap_wire(&mut record.components, &mut |id| {
            saved(id).then_some(id)
        });
        crate::reflection::remap_attribute_refs(&mut record.attributes, &mut |id| {
            saved(id).then_some(id)
        });
    }
}

pub fn save_place(arena: &InstanceArena) -> Result<String, PlaceError> {
    save_place_filtered(arena, SaveFilter::SaveAll)
}

pub fn save_place_filtered(
    arena: &InstanceArena,
    filter: SaveFilter,
) -> Result<String, PlaceError> {
    Ok(serde_json::to_string_pretty(&Document {
        version: PLACE_FORMAT_VERSION,
        instances: build_records(arena, filter),
    })?)
}

pub(crate) fn gui_component_record(
    value: &crate::gui::GuiLayoutComponent,
) -> crate::place::GuiComponentRecord {
    crate::place::GuiComponentRecord {
        kind: match value.kind {
            crate::gui::GuiLayoutKind::Padding => 3,
            crate::gui::GuiLayoutKind::Scale => 4,
            crate::gui::GuiLayoutKind::SizeConstraint => 5,
            crate::gui::GuiLayoutKind::TextSizeConstraint => 6,
            crate::gui::GuiLayoutKind::AspectRatioConstraint => 7,
            crate::gui::GuiLayoutKind::Corner => 8,
            crate::gui::GuiLayoutKind::Stroke => 9,
            crate::gui::GuiLayoutKind::Gradient => 10,
            crate::gui::GuiLayoutKind::Shadow => 11,
            crate::gui::GuiLayoutKind::Layout => 12,
            crate::gui::GuiLayoutKind::Backdrop => 13,
            crate::gui::GuiLayoutKind::InnerShadow => 14,
            crate::gui::GuiLayoutKind::Outline => 15,
            crate::gui::GuiLayoutKind::Line => 16,
            crate::gui::GuiLayoutKind::Effect => 17,
        },
        fill_direction: value.fill_direction,
        padding: value.padding.map(|v| GuiUDim {
            scale: v.scale,
            offset: v.offset,
        }),
        cell_size: value.cell_size.map(|v| GuiUDim {
            scale: v.scale,
            offset: v.offset,
        }),
        cell_padding: value.cell_padding.map(|v| GuiUDim {
            scale: v.scale,
            offset: v.offset,
        }),
        page: value.page,
        padding_left: GuiUDim {
            scale: value.padding_left.scale,
            offset: value.padding_left.offset,
        },
        padding_right: GuiUDim {
            scale: value.padding_right.scale,
            offset: value.padding_right.offset,
        },
        padding_top: GuiUDim {
            scale: value.padding_top.scale,
            offset: value.padding_top.offset,
        },
        padding_bottom: GuiUDim {
            scale: value.padding_bottom.scale,
            offset: value.padding_bottom.offset,
        },
        scale: value.scale,
        min_size: value.min_size,
        max_size: value.max_size,
        min_text_size: value.min_text_size,
        max_text_size: value.max_text_size,
        corner_radius: GuiUDim {
            scale: value.corner_radius.scale,
            offset: value.corner_radius.offset,
        },
        stroke: Some(GuiStrokeRecord {
            thickness: value.stroke_thickness,
            color: value.stroke_color,
            transparency: value.stroke_transparency,
            apply_mode: value.apply_stroke_mode,
            align: value.stroke_align.wire_value(),
            dash: value.stroke_dash,
        }),
        gradient: Some(GuiGradientRecord {
            style: value.gradient_style.wire_value(),
            angle: value.gradient_angle,
            center: value.gradient_center,
            radius: value.gradient_radius,
            circular: value.gradient_circular,
            target: value.gradient_target.wire_value(),
            stops: value
                .gradient_stops
                .iter()
                .map(|stop| {
                    [
                        stop.at,
                        stop.color[0],
                        stop.color[1],
                        stop.color[2],
                        stop.opacity,
                    ]
                })
                .collect(),
        }),
        stack: Some(GuiStackRecord {
            flow: value.flow.wire_value(),
            gap: GuiUDim {
                scale: value.gap.scale,
                offset: value.gap.offset,
            },
            line_gap: GuiUDim {
                scale: value.line_gap.scale,
                offset: value.line_gap.offset,
            },
            align: value.align.wire_value(),
            justify: value.justify.wire_value(),
            wrap: value.wrap,
        }),
        shadow: Some(GuiShadowRecord {
            color: value.shadow.color,
            opacity: value.shadow.opacity,
            blur: value.shadow.blur,
            spread: value.shadow.spread,
            offset: value.shadow.offset,
            inset: value.shadow.inset,
        }),
        aspect: Some(GuiAspectRecord {
            ratio: value.aspect_ratio,
            aspect_type: value.aspect_type,
            dominant_axis: value.dominant_axis,
        }),
        backdrop: (value.kind == crate::gui::GuiLayoutKind::Backdrop).then_some(
            GuiBackdropRecord {
                blur: value.backdrop.blur,
                saturation: value.backdrop.saturation,
            },
        ),
        line: (value.kind == crate::gui::GuiLayoutKind::Line).then(|| {
            crate::place::GuiLineRecord {
                points: value.line_points.clone(),
                curved: value.line_curved,
                closed: value.line_closed,
                glow: value.glow,
                glow_transparency: value.glow_transparency,
                fill_color: value.fill_color,
                fill_transparency: value.fill_transparency,
            }
        }),
        effect: (value.kind == crate::gui::GuiLayoutKind::Effect).then(|| {
            let effect = &value.effect;
            crate::place::GuiEffectRecord {
                shader: effect.shader,
                target: effect.target.wire_value(),
                overflow: effect.overflow,
                duration: effect.duration,
                replay: effect.replay,
                behind_blur: effect.behind_blur,
                progress: effect.progress,
                intensity: effect.intensity,
                speed: effect.speed,
                scale: effect.scale,
                seed: effect.seed,
                origin: effect.origin,
                direction: effect.direction,
                color: effect.color,
                color2: effect.color2,
                color3: effect.color3,
            }
        }),
        enabled: value.enabled,
    }
}
