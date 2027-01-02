use crate::instance::{InstanceArena, InstanceComponent, InstanceId};
use crate::place::{
    Component, Document, PLACE_FORMAT_VERSION, PlaceError, Record, normalized_quat,
};
use crate::reflection::ReflectionRegistry;

pub(crate) fn component_from_record(record: &Record) -> InstanceComponent {
    match &record.component {
        Component::None => InstanceComponent::None,
        Component::Remote(remote) => InstanceComponent::Remote(*remote),
        Component::Object(record) => InstanceComponent::Object(record.to_object()),
        Component::Terrain(record) => InstanceComponent::Terrain(Box::new(
            crate::instance::TerrainComponent::from_record(record).unwrap_or_else(|error| {
                tracing::error!("The terrain cannot be read and is left out: {error}");
                Default::default()
            }),
        )),
        Component::Environment(value) => InstanceComponent::Environment(value.clone()),
        Component::LightingScenario(value) => InstanceComponent::LightingScenario(value.clone()),
        Component::MaterialVariant(value) => InstanceComponent::MaterialVariant(value.clone()),
        Component::WorldSettings(value) => InstanceComponent::WorldSettings(*value),
        Component::NetworkSettings(value) => InstanceComponent::NetworkSettings(*value),
        Component::PhysicsSettings(value) => InstanceComponent::PhysicsSettings(value.clone()),
        Component::Camera(value) => InstanceComponent::Camera(value.clone()),
        Component::Prompts(value) => InstanceComponent::Prompts(value.clone()),
        Component::Chat(value) => InstanceComponent::Chat(value.clone()),
        Component::Constraint(value) => InstanceComponent::Constraint(*value),
        Component::PartLink(value) => InstanceComponent::PartLink(*value),
        Component::Joint {
            kind,
            object0,
            object1,
            c0_position,
            c0_rotation,
            c1_position,
            c1_rotation,
            desired_angle,
            max_velocity,
            transform_position,
            transform_rotation,
            enabled,
        } => InstanceComponent::Joint(crate::instance::JointComponent {
            kind: *kind,
            object0: *object0,
            object1: *object1,
            c0_position: (*c0_position).into(),
            c0_rotation: glam::Quat::from_array(*c0_rotation),
            c1_position: (*c1_position).into(),
            c1_rotation: glam::Quat::from_array(*c1_rotation),
            desired_angle: *desired_angle,
            max_velocity: *max_velocity,
            transform_position: (*transform_position).into(),
            transform_rotation: glam::Quat::from_array(*transform_rotation),
            enabled: *enabled,
        }),
        Component::FaceAppearance {
            texture,
            face,
            transparency,
            metres_per_tile_u,
            metres_per_tile_v,
            tiled,
        } => InstanceComponent::FaceAppearance(crate::instance::FaceAppearanceComponent {
            texture: texture.clone(),
            face: *face,
            transparency: *transparency,
            metres_per_tile_u: *metres_per_tile_u,
            metres_per_tile_v: *metres_per_tile_v,
            tiled: *tiled,
        }),
        Component::Light(value) => InstanceComponent::Light(value.clone()),
        Component::Particle(value) => InstanceComponent::Particle(value.clone()),
        Component::Beam(value) => InstanceComponent::Beam(value.clone()),
        Component::Trail(value) => InstanceComponent::Trail(value.clone()),
        Component::StatsItem(value) => InstanceComponent::StatsItem(value.clone()),
        Component::TranslationTable(value) => InstanceComponent::TranslationTable(value.clone()),
        Component::Audio {
            doppler_scale,
            distance_factor,
            rolloff_scale,
            ambient_reverb,
            respect_filtering_enabled,
            master_volume,
            listener,
        } => InstanceComponent::Audio(crate::instance::AudioComponent {
            doppler_scale: doppler_scale.max(0.0),
            distance_factor: distance_factor.max(f32::EPSILON),
            rolloff_scale: rolloff_scale.max(0.0),
            ambient_reverb: (*ambient_reverb).min(23),
            respect_filtering_enabled: *respect_filtering_enabled,
            master_volume: master_volume.clamp(0.0, 1.0),
            listener: *listener,
            audio_time: 0.0,
        }),
        Component::Sound(value) => InstanceComponent::Sound({
            let mut sound = value.clone();
            sound.volume = sound.volume.clamp(0.0, 10.0);
            sound.pitch = sound.pitch.max(0.0);
            sound.time_position = sound.time_position.max(0.0);
            sound.min_distance = sound.min_distance.max(0.0);
            sound.max_distance = sound.max_distance.max(sound.min_distance);
            sound.rolloff_mode = sound.rolloff_mode.min(2);
            sound
        }),
        Component::SoundGroup(value) => {
            InstanceComponent::SoundGroup(crate::instance::SoundGroupComponent {
                volume: value.volume.clamp(0.0, 10.0),
                send_level: value.send_level.clamp(0.0, 1.0),
                duck_amount: value.duck_amount.clamp(0.0, 1.0),
                duck_attack: value.duck_attack.clamp(0.001, 10.0),
                duck_release: value.duck_release.clamp(0.001, 10.0),
                ..value.clone()
            })
        }
        Component::SoundEffect(value) => InstanceComponent::SoundEffect(value.clone()),
        Component::PlayersService(value) => {
            InstanceComponent::PlayersService(crate::instance::PlayersServiceComponent {
                max_players: value.max_players.max(1),
            })
        }
        Component::Script(value) => InstanceComponent::Script(value.clone()),
        Component::ExecutionGroup(value) => InstanceComponent::ExecutionGroup(*value),
        Component::Foliage(value) => {
            InstanceComponent::Foliage(Box::new((**value).clone().sanitized()))
        }
        Component::Pathfinding(value) => InstanceComponent::Pathfinding(value.clone()),
        Component::ShaderEffect(value) => {
            InstanceComponent::ShaderEffect(value.clone().sanitized())
        }
        Component::ShaderSource(value) => {
            InstanceComponent::ShaderSource(value.clone().sanitized())
        }
        Component::Animation(value) => InstanceComponent::Animation(value.clone()),
        Component::KeyframeSequence(value) => {
            InstanceComponent::KeyframeSequence(crate::instance::KeyframeSequenceComponent {
                looped: value.looped,
                priority: crate::enums::animation_priority_or_action(value.priority),
            })
        }
        Component::Keyframe(value) => {
            InstanceComponent::Keyframe(crate::instance::KeyframeComponent {
                time: value.time.max(0.0),
            })
        }
        Component::KeyframeMarker(value) => InstanceComponent::KeyframeMarker(value.clone()),
        Component::AnimationGraph(value) => InstanceComponent::AnimationGraph(value.clone()),
        Component::RetargetProfile(value) => InstanceComponent::RetargetProfile(value.clone()),
        Component::RigControl(value) => InstanceComponent::RigControl(value.clone().sanitized()),
        Component::Pose(value) => InstanceComponent::Pose(crate::instance::PoseComponent {
            position: value.position,
            rotation: value.rotation,
            scale: value.scale,
            weight: value.weight,
            mask_weight: value.mask_weight,
            easing_style: value.easing_style,
            easing_direction: value.easing_direction,
        }),
        Component::GuiLayer {
            components,
            kind,
            enabled,
            active,
            always_on_top,
            adornee,
            size,
            view_offset,
            extents_offset,
            size_offset,
            canvas_size,
            sizing_mode,
            pixels_per_metre,
            face,
            light_influence,
            brightness,
            display_order,
            ignore_gui_inset,
            z_index_behavior,
            distance_lower_limit,
            distance_upper_limit,
            extents_offset_world_space,
            world_offset,
            player_to_hide_from,
        } => InstanceComponent::GuiLayer(crate::gui::GuiLayerComponent {
            components: gui_components(components),
            display_order: *display_order,
            ignore_gui_inset: *ignore_gui_inset,
            z_index_behavior: (*z_index_behavior).min(1),
            distance_lower_limit: distance_lower_limit.max(0.0),
            distance_upper_limit: distance_upper_limit.max(0.0),
            extents_offset_world_space: *extents_offset_world_space,
            world_offset: *world_offset,
            player_to_hide_from: *player_to_hide_from,
            kind: match kind {
                1 => crate::gui::GuiLayerKind::Billboard,
                2 => crate::gui::GuiLayerKind::Surface,
                _ => crate::gui::GuiLayerKind::Screen,
            },
            enabled: *enabled,
            active: *active,
            always_on_top: *always_on_top,
            adornee: *adornee,
            size: size.map(|v| crate::reflection::UDimValue {
                scale: v.scale,
                offset: v.offset,
            }),
            view_offset: *view_offset,
            extents_offset: *extents_offset,
            size_offset: *size_offset,
            canvas_size: *canvas_size,
            sizing_mode: (*sizing_mode).min(1),
            pixels_per_metre: if pixels_per_metre.is_finite() && *pixels_per_metre > 0.0 {
                *pixels_per_metre
            } else {
                crate::gui::DEFAULT_PIXELS_PER_METRE
            },
            face: *face,
            light_influence: light_influence.clamp(0.0, 1.0),
            brightness: brightness.max(0.0),
        }),
        Component::GuiObject {
            components,
            kind,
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
            input_sink,
            focus,
            catches_pointer,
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
        } => {
            let kind = match kind {
                1 => crate::gui::GuiObjectKind::ImageLabel,
                2 => crate::gui::GuiObjectKind::ImageButton,
                3 => crate::gui::GuiObjectKind::TextLabel,
                4 => crate::gui::GuiObjectKind::TextButton,
                5 => crate::gui::GuiObjectKind::TextBox,
                6 => crate::gui::GuiObjectKind::ScrollingFrame,
                7 => crate::gui::GuiObjectKind::SceneFrame,
                8 => crate::gui::GuiObjectKind::VideoFrame,
                _ => crate::gui::GuiObjectKind::Frame,
            };
            let mut gui = crate::gui::GuiObjectComponent::new(kind);
            gui.position = position.map(|v| crate::reflection::UDimValue {
                scale: v.scale,
                offset: v.offset,
            });
            gui.size = size.map(|v| crate::reflection::UDimValue {
                scale: v.scale,
                offset: v.offset,
            });
            gui.anchor_point = *anchor_point;
            gui.automatic_size = *automatic_size;
            gui.rotation_degrees = *rotation_degrees;
            gui.skew = *skew;
            gui.background_color = *background_color;
            gui.background_transparency = *background_transparency;
            gui.border_color = *border_color;
            gui.border_mode = *border_mode;
            gui.border_size_pixel = *border_size_pixel;
            gui.corner_radius = *corner_radius;
            gui.opacity = opacity.clamp(0.0, 1.0);
            gui.corner_radii = *corner_radii;
            gui.visible = *visible;
            gui.active = *active;
            gui.interactable = *interactable;
            gui.input_sink = *input_sink;
            gui.gui_state = if *interactable { 0 } else { 3 };
            gui.focus = focus.settings(gui.focus.focusable);
            gui.catches_pointer = *catches_pointer;
            gui.clips_descendants = *clips_descendants;
            gui.draggable = *draggable;
            gui.layout_order = *layout_order;
            gui.grow = grow.max(0.0);
            gui.layout = crate::gui::LayoutMode::from_wire(*layout).unwrap_or_default();
            gui.size_constraint = *size_constraint;
            gui.z_index = *z_index;
            gui.text = text
                .as_ref()
                .map(|text| crate::gui::TextProperties {
                    text: crate::gui::limit_text(text.text.clone()),
                    font_weight: text.font_weight.clamp(100, 900),
                    font_italic: text.font_italic,
                    font_mono: text.font_mono,
                    system_font: false,
                    font_size: text.font_size.clamp(1, 512),
                    text_color: text.text_color,
                    text_transparency: text.text_transparency,
                    text_stroke_color: text.text_stroke_color,
                    text_stroke_transparency: text.text_stroke_transparency.clamp(0.0, 1.0),
                    text_x_alignment: crate::gui::TextXAlignment::from_wire(text.text_x_alignment)
                        .unwrap_or(crate::gui::TextXAlignment::Center),
                    text_y_alignment: crate::gui::TextYAlignment::from_wire(text.text_y_alignment)
                        .unwrap_or(crate::gui::TextYAlignment::Center),
                    text_wrapped: text.text_wrapped,
                    text_size: text.text_size.clamp(1.0, 512.0),
                    text_scaled: text.text_scaled,
                    text_truncate: text.text_truncate.min(2),
                    rich_text: text.rich_text,
                    line_height: text.line_height.clamp(0.5, 4.0),
                    letter_spacing: text.letter_spacing.clamp(-64.0, 64.0),
                    max_visible_graphemes: text.max_visible_graphemes,
                    font_face: text.font_face.clone(),
                    placeholder: text.placeholder.chars().take(1024).collect(),
                    placeholder_color: text.placeholder_color,
                    stroke_thickness: 1.0,
                    scaled_size_range: [1, 100],
                })
                .map(Box::new);
            gui.image = image
                .as_ref()
                .map(|image| crate::gui::ImageProperties {
                    image: image.image.clone(),
                    image_color: image.image_color,
                    image_transparency: image.image_transparency.clamp(0.0, 1.0),
                    image_rect_offset: image.image_rect_offset,
                    image_rect_size: image.image_rect_size,
                    scale_type: image.scale_type.min(4),
                    slice_center: image.slice_center,
                    slice_scale: image.slice_scale.clamp(0.0, 16.0),
                    tile_size: [
                        crate::reflection::UDimValue {
                            scale: image.tile_size[0].scale,
                            offset: image.tile_size[0].offset,
                        },
                        crate::reflection::UDimValue {
                            scale: image.tile_size[1].scale,
                            offset: image.tile_size[1].offset,
                        },
                    ],
                    resample_mode: image.resample_mode.min(1),
                })
                .map(Box::new);
            gui.button = button.map(|button| crate::gui::ButtonProperties {
                auto_button_color: button[0],
                modal: button[1],
            });
            gui.text_box = text_box.map(|text_box| crate::gui::TextBoxProperties {
                clear_text_on_focus: text_box[0],
                multi_line: text_box[1],
                text_editable: text_box[2],
                ..Default::default()
            });
            gui.scrolling = scrolling
                .as_ref()
                .map(|scrolling| crate::gui::ScrollingProperties {
                    scrolling_enabled: scrolling.scrolling_enabled,
                    canvas_position: scrolling.canvas_position,
                    canvas_size: scrolling.canvas_size.map(|v| crate::reflection::UDimValue {
                        scale: v.scale,
                        offset: v.offset,
                    }),
                    scroll_bar_thickness: scrolling.scroll_bar_thickness.max(0),
                    scroll_bar_color: scrolling.scroll_bar_color,
                    scroll_bar_opacity: scrolling.scroll_bar_opacity.clamp(0.0, 1.0),
                });
            gui.scene = scene
                .as_ref()
                .map(|scene| crate::gui::SceneProperties {
                    camera_position: glam::Vec3::from_array(scene.camera_position),
                    camera_rotation: {
                        let rotation = glam::Quat::from_array(scene.camera_rotation);
                        if rotation.is_normalized() {
                            rotation
                        } else {
                            normalized_quat(scene.camera_rotation)
                        }
                    },
                    field_of_view: scene.field_of_view.clamp(1.0, 120.0),
                    current_camera: scene.current_camera,
                    framing: scene.framing.min(crate::enums::SCENE_FRAMING_ORBIT),
                    framing_padding: scene.framing_padding.max(1.0),
                    orbit_speed: scene.orbit_speed,
                    ambient: scene.ambient,
                    light_color: scene.light_color,
                    light_direction: glam::Vec3::from_array(scene.light_direction),
                    brightness: scene.brightness.max(0.0),
                    environment: scene.environment,
                    tint: scene.tint,
                    tint_transparency: scene.tint_transparency.clamp(0.0, 1.0),
                    resolution: scene.resolution,
                    render_mode: scene.render_mode.min(crate::enums::SCENE_RENDER_MANUAL),
                    orbit_angle: 0.0,
                    redraw_request: 0,
                    shows_world: scene.shows_world,
                })
                .map(Box::new);
            if kind == crate::gui::GuiObjectKind::VideoFrame {
                gui.video = Some(Box::new(
                    video
                        .as_ref()
                        .map(crate::place::GuiVideo::to_properties)
                        .unwrap_or_default(),
                ));
            }
            gui.components = gui_components(components);
            InstanceComponent::GuiObject(gui)
        }
    }
}

pub(crate) fn arena_from_records(records: Vec<Record>) -> Result<InstanceArena, PlaceError> {
    let top = records.iter().map(|record| record.id).max().unwrap_or(0);
    let dense = top
        < (records.len() as InstanceId)
            .saturating_mul(4)
            .saturating_add(1024);
    let mut flags = if dense {
        vec![false; top as usize + 1]
    } else {
        Vec::new()
    };
    let mut seen: std::collections::HashSet<InstanceId, crate::instance::BuildIdHasher> =
        std::collections::HashSet::default();
    for record in &records {
        if record.id == 0 || record.id == InstanceId::MAX {
            return Err(PlaceError::InvalidId(record.id));
        }
        let fresh = if dense {
            !std::mem::replace(&mut flags[record.id as usize], true)
        } else {
            seen.insert(record.id)
        };
        if !fresh {
            return Err(PlaceError::DuplicateId(record.id));
        }
    }
    let registry = ReflectionRegistry::standard();
    use rayon::prelude::*;
    let mut records = records;
    let _baked: Vec<crate::instance::GeometryComponent> = {
        let mut seen = std::collections::HashSet::new();
        let meshes: Vec<_> = records
            .iter()
            .filter_map(|record| match &record.component {
                Component::Object(object) => object.mesh.as_ref(),
                _ => None,
            })
            .filter(|mesh| !mesh.mesh.is_empty() && seen.insert(mesh.mesh.as_ptr() as usize))
            .collect();
        meshes
            .into_par_iter()
            .map(crate::instance::GeometryComponent::from_record)
            .collect()
    };
    let made: Vec<Result<crate::instance::LoadedNode, PlaceError>> = records
        .par_iter_mut()
        .with_min_len(32)
        .map(|record| {
            let class = match registry.class(&record.class) {
                Some(descriptor) => descriptor.id,
                None => return Err(class_error(&record.class)),
            };
            let mut component = component_from_record(record);
            if matches!(component, InstanceComponent::None)
                && let Some(default) = crate::world::default_component(class)
            {
                component = default;
            }
            let frame_in_world = match &record.component {
                Component::Object(object) => Some(object.world_frame),
                _ => None,
            };
            Ok(crate::instance::LoadedNode {
                id: record.id,
                frame_in_world,
                class,
                name: std::mem::take(&mut record.name),
                component,
                archivable: record.archivable,
                locked: record.locked,
                unique_id: record.unique_id,
                scene: record.scene.take().map(Box::new),
                attributes: crate::reflection::attributes_from_wire(std::mem::take(
                    &mut record.attributes,
                )),
            })
        })
        .collect();
    let made = made.into_iter().collect::<Result<Vec<_>, _>>()?;
    let mut arena = InstanceArena::new();
    arena.insert_loaded(made).map_err(PlaceError::DuplicateId)?;
    for record in &records {
        for tag in &record.tags {
            let _ = arena.add_tag(record.id, tag);
        }
        if !record.components.is_empty() {
            arena.load_component_wire(record.id, &record.components);
        }
    }
    {
        use rayon::prelude::*;
        let arena = &arena;
        let problem = records
            .par_iter()
            .with_min_len(256)
            .find_map_first(|record| {
                let parent = record.parent?;
                let Some(parent_node) = arena.get(parent) else {
                    return Some(PlaceError::InvalidParent {
                        child: record.id,
                        parent,
                    });
                };
                let verdict = crate::api::must_parent(&record.class, parent_node.class.name());
                (!verdict.is_allowed()).then(|| PlaceError::Containment {
                    child: record.id,
                    child_class: record.class.clone(),
                    parent,
                    parent_class: parent_node.class.name().to_owned(),
                    reason: verdict.reason(),
                })
            });
        if let Some(problem) = problem {
            return Err(problem);
        }
    }
    let links: Vec<(InstanceId, InstanceId)> = records
        .iter()
        .filter_map(|record| Some((record.id, record.parent?)))
        .collect();
    arena
        .attach_loaded(&links)
        .map_err(|(child, parent)| PlaceError::InvalidParent { child, parent })?;
    arena.drain_events();
    if records.len() > 4096 {
        crate::blobs::background(move || drop(records));
    }
    Ok(arena)
}

pub fn load_place(source: &str) -> Result<InstanceArena, PlaceError> {
    let document: Document = serde_json::from_str(source)?;
    match document.version {
        PLACE_FORMAT_VERSION => arena_from_records(document.instances),
        version => Err(PlaceError::UnsupportedVersion(version)),
    }
}

pub(crate) fn gui_component(
    record: &crate::place::GuiComponentRecord,
) -> crate::gui::GuiLayoutComponent {
    let crate::place::GuiComponentRecord {
        kind,
        fill_direction,
        padding,
        cell_size,
        cell_padding,
        page,
        padding_left,
        padding_right,
        padding_top,
        padding_bottom,
        scale,
        min_size,
        max_size,
        min_text_size,
        max_text_size,
        corner_radius,
        stroke,
        gradient,
        shadow,
        stack,
        aspect,
        backdrop,
        line,
        effect,
        enabled,
    } = record;
    let kind = match kind {
        3 => crate::gui::GuiLayoutKind::Padding,
        4 => crate::gui::GuiLayoutKind::Scale,
        5 => crate::gui::GuiLayoutKind::SizeConstraint,
        6 => crate::gui::GuiLayoutKind::TextSizeConstraint,
        7 => crate::gui::GuiLayoutKind::AspectRatioConstraint,
        8 => crate::gui::GuiLayoutKind::Corner,
        9 => crate::gui::GuiLayoutKind::Stroke,
        10 => crate::gui::GuiLayoutKind::Gradient,
        11 => crate::gui::GuiLayoutKind::Shadow,
        13 => crate::gui::GuiLayoutKind::Backdrop,
        14 => crate::gui::GuiLayoutKind::InnerShadow,
        15 => crate::gui::GuiLayoutKind::Outline,
        16 => crate::gui::GuiLayoutKind::Line,
        17 => crate::gui::GuiLayoutKind::Effect,
        _ => crate::gui::GuiLayoutKind::Layout,
    };
    let defaults = crate::gui::GuiLayoutComponent::new(kind);
    crate::gui::GuiLayoutComponent {
        stamp: 0,
        kind,
        fill_direction: (*fill_direction).min(1),
        padding: padding.map(|v| crate::reflection::UDimValue {
            scale: v.scale,
            offset: v.offset,
        }),
        cell_size: cell_size.map(|v| crate::reflection::UDimValue {
            scale: v.scale,
            offset: v.offset,
        }),
        cell_padding: cell_padding.map(|v| crate::reflection::UDimValue {
            scale: v.scale,
            offset: v.offset,
        }),
        page: *page,
        padding_left: crate::reflection::UDimValue {
            scale: padding_left.scale,
            offset: padding_left.offset,
        },
        padding_right: crate::reflection::UDimValue {
            scale: padding_right.scale,
            offset: padding_right.offset,
        },
        padding_top: crate::reflection::UDimValue {
            scale: padding_top.scale,
            offset: padding_top.offset,
        },
        padding_bottom: crate::reflection::UDimValue {
            scale: padding_bottom.scale,
            offset: padding_bottom.offset,
        },
        scale: scale.max(0.0),
        min_size: *min_size,
        max_size: *max_size,
        min_text_size: (*min_text_size).max(1),
        max_text_size: (*max_text_size).max(*min_text_size),
        corner_radius: crate::reflection::UDimValue {
            scale: corner_radius.scale,
            offset: corner_radius.offset,
        },
        stroke_thickness: stroke
            .as_ref()
            .map_or(defaults.stroke_thickness, |stroke| stroke.thickness),
        stroke_color: stroke
            .as_ref()
            .map_or(defaults.stroke_color, |stroke| stroke.color),
        stroke_transparency: stroke
            .as_ref()
            .map_or(defaults.stroke_transparency, |stroke| stroke.transparency),
        apply_stroke_mode: stroke
            .as_ref()
            .map_or(defaults.apply_stroke_mode, |stroke| stroke.apply_mode),
        stroke_align: stroke
            .as_ref()
            .and_then(|stroke| crate::gui::StrokeAlign::from_wire(stroke.align))
            .unwrap_or(defaults.stroke_align),
        gradient_style: gradient
            .as_ref()
            .and_then(|gradient| crate::gui::GradientStyle::from_wire(gradient.style))
            .unwrap_or(defaults.gradient_style),
        gradient_angle: gradient
            .as_ref()
            .map_or(defaults.gradient_angle, |gradient| gradient.angle),
        gradient_center: gradient
            .as_ref()
            .map_or(defaults.gradient_center, |gradient| gradient.center),
        gradient_radius: gradient
            .as_ref()
            .map_or(defaults.gradient_radius, |gradient| gradient.radius),
        gradient_circular: gradient.as_ref().is_some_and(|gradient| gradient.circular),
        gradient_target: gradient
            .as_ref()
            .and_then(|gradient| crate::gui::PaintTarget::from_wire(gradient.target))
            .unwrap_or(defaults.gradient_target),
        gradient_stops: gradient
            .as_ref()
            .map(|gradient| {
                gradient
                    .stops
                    .iter()
                    .map(|stop| crate::gui::ColorStop {
                        at: stop[0],
                        color: [stop[1], stop[2], stop[3]],
                        opacity: stop[4],
                    })
                    .collect()
            })
            .unwrap_or_default(),
        shadow: shadow
            .as_ref()
            .map_or(defaults.shadow, |shadow| crate::gui::ShadowCast {
                color: shadow.color,
                opacity: shadow.opacity,
                blur: shadow.blur,
                spread: shadow.spread,
                offset: shadow.offset,
                inset: shadow.inset,
            }),
        stroke_dash: stroke
            .as_ref()
            .map_or(defaults.stroke_dash, |stroke| stroke.dash),
        effect: effect
            .as_ref()
            .map_or(defaults.effect, |effect| crate::gui::GuiEffect {
                shader: effect.shader,
                target: crate::gui::EffectTarget::from_wire(effect.target).unwrap_or_default(),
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
            }),
        backdrop: backdrop.as_ref().map_or(defaults.backdrop, |backdrop| {
            crate::gui::BackdropBlur {
                blur: backdrop.blur,
                saturation: backdrop.saturation,
            }
        }),
        flow: stack
            .as_ref()
            .and_then(|stack| crate::gui::Flow::from_wire(stack.flow))
            .unwrap_or(defaults.flow),
        gap: stack
            .as_ref()
            .map_or(defaults.gap, |stack| crate::reflection::UDimValue {
                scale: stack.gap.scale,
                offset: stack.gap.offset,
            }),
        line_gap: stack
            .as_ref()
            .map_or(defaults.line_gap, |stack| crate::reflection::UDimValue {
                scale: stack.line_gap.scale,
                offset: stack.line_gap.offset,
            }),
        align: stack
            .as_ref()
            .and_then(|stack| crate::gui::Align::from_wire(stack.align))
            .unwrap_or(defaults.align),
        justify: stack
            .as_ref()
            .and_then(|stack| crate::gui::Justify::from_wire(stack.justify))
            .unwrap_or(defaults.justify),
        wrap: stack.as_ref().is_some_and(|stack| stack.wrap),
        aspect_ratio: aspect
            .as_ref()
            .map_or(defaults.aspect_ratio, |aspect| aspect.ratio.max(0.0)),
        aspect_type: aspect
            .as_ref()
            .map_or(defaults.aspect_type, |aspect| aspect.aspect_type),
        dominant_axis: aspect
            .as_ref()
            .map_or(defaults.dominant_axis, |aspect| aspect.dominant_axis),
        line_points: line
            .as_ref()
            .map_or_else(Vec::new, |line| line.points.clone()),
        line_curved: line.as_ref().is_some_and(|line| line.curved),
        line_closed: line.as_ref().is_some_and(|line| line.closed),
        glow: line.as_ref().map_or(defaults.glow, |line| line.glow),
        glow_transparency: line
            .as_ref()
            .map_or(defaults.glow_transparency, |line| line.glow_transparency),
        fill_color: line
            .as_ref()
            .map_or(defaults.fill_color, |line| line.fill_color),
        fill_transparency: line
            .as_ref()
            .map_or(defaults.fill_transparency, |line| line.fill_transparency),
        enabled: *enabled,
    }
}

fn gui_components(records: &[crate::place::GuiComponentRecord]) -> crate::gui::GuiComponents {
    let mut components = crate::gui::GuiComponents::default();
    for record in records {
        components.insert(gui_component(record));
    }
    components
}

pub(crate) fn class_error(name: &str) -> PlaceError {
    PlaceError::UnknownClass(name.to_owned())
}
