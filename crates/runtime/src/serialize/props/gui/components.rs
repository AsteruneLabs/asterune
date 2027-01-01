use super::super::value::{
    get_bool, get_color, get_f32, get_i32, get_ref, get_string, get_u32, get_vector2, udim2_prop,
};
use super::super::{PropMap, PropVal};
use crate::gui::{
    Align, BackdropBlur, ColorStop, EffectTarget, Flow, GradientStyle, GuiComponents, GuiEffect,
    GuiLayoutComponent, GuiLayoutKind, Justify, PaintTarget, ShadowCast, StrokeAlign,
};
use crate::instance::object::ComponentKind;
use crate::reflection::UDimValue;

fn udim(value: UDimValue) -> PropVal {
    PropVal::UDim2 {
        x: (value.scale, value.offset),
        y: (0.0, 0),
    }
}

fn get_udim(p: &PropMap, name: &str, fallback: UDimValue) -> UDimValue {
    match p.get(name) {
        Some(PropVal::UDim2 { x, .. }) => UDimValue {
            scale: x.0,
            offset: x.1,
        },
        _ => fallback,
    }
}

fn get_udim2(p: &PropMap, name: &str, fallback: [UDimValue; 2]) -> [UDimValue; 2] {
    match p.get(name) {
        Some(PropVal::UDim2 { x, y }) => [
            UDimValue {
                scale: x.0,
                offset: x.1,
            },
            UDimValue {
                scale: y.0,
                offset: y.1,
            },
        ],
        _ => fallback,
    }
}

fn stops_text(stops: &[ColorStop]) -> String {
    stops
        .iter()
        .flat_map(|stop| {
            [
                stop.at,
                stop.color[0],
                stop.color[1],
                stop.color[2],
                stop.opacity,
            ]
            .map(|n| n.to_string())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn stops_from(text: &str) -> Vec<ColorStop> {
    let numbers: Vec<f32> = text
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    numbers
        .as_chunks::<5>()
        .0
        .iter()
        .map(|stop| ColorStop {
            at: stop[0],
            color: [stop[1], stop[2], stop[3]],
            opacity: stop[4],
        })
        .collect()
}

pub(crate) fn points_text(points: &[[f32; 2]]) -> String {
    points
        .iter()
        .flat_map(|point| point.map(|n| n.to_string()))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn points_from(text: &str) -> Vec<[f32; 2]> {
    let numbers: Vec<f32> = text
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    numbers.as_chunks::<2>().0.to_vec()
}

fn direction(angle: f32) -> PropVal {
    let radians = angle.to_radians();
    PropVal::Vector2([radians.cos(), radians.sin()])
}

fn angle(direction: [f32; 2]) -> f32 {
    direction[1].atan2(direction[0]).to_degrees()
}

fn fields(component: &GuiLayoutComponent, p: &mut PropMap) {
    let c = component;
    let enabled = |p: &mut PropMap| {
        p.insert("Enabled", PropVal::Bool(c.enabled));
    };
    match c.kind {
        GuiLayoutKind::Layout => {
            enabled(p);
            p.insert("Flow", PropVal::Token(u32::from(c.flow.wire_value())));
            p.insert("Gap", udim(c.gap));
            p.insert("LineGap", udim(c.line_gap));
            p.insert("Align", PropVal::Token(u32::from(c.align.wire_value())));
            p.insert("Justify", PropVal::Token(u32::from(c.justify.wire_value())));
            p.insert("Wrap", PropVal::Bool(c.wrap));
            p.insert("CellSize", udim2_prop_of(&c.cell_size));
            p.insert("CellPadding", udim2_prop_of(&c.cell_padding));
            p.insert("Page", PropVal::Int(c.page));
        }
        GuiLayoutKind::Padding => {
            p.insert("Left", udim(c.padding_left));
            p.insert("Right", udim(c.padding_right));
            p.insert("Top", udim(c.padding_top));
            p.insert("Bottom", udim(c.padding_bottom));
        }
        GuiLayoutKind::Scale => {
            p.insert("Value", PropVal::Float(c.scale));
        }
        GuiLayoutKind::SizeConstraint => {
            p.insert("MinSize", PropVal::Vector2(c.min_size));
            p.insert("MaxSize", PropVal::Vector2(c.max_size));
        }
        GuiLayoutKind::TextSizeConstraint => {
            p.insert("Min", PropVal::Int(c.min_text_size));
            p.insert("Max", PropVal::Int(c.max_text_size));
        }
        GuiLayoutKind::AspectRatioConstraint => {
            p.insert("Ratio", PropVal::Float(c.aspect_ratio));
            p.insert("Type", PropVal::Token(u32::from(c.aspect_type)));
            p.insert("DominantAxis", PropVal::Token(u32::from(c.dominant_axis)));
        }
        GuiLayoutKind::Corner => {
            p.insert("Radius", udim(c.corner_radius));
        }
        GuiLayoutKind::Stroke => {
            enabled(p);
            p.insert("Thickness", PropVal::Float(c.stroke_thickness));
            p.insert("Color", PropVal::Color(c.stroke_color));
            p.insert("Transparency", PropVal::Float(c.stroke_transparency));
            p.insert("Mode", PropVal::Token(u32::from(c.apply_stroke_mode)));
            p.insert(
                "Alignment",
                PropVal::Token(u32::from(c.stroke_align.wire_value())),
            );
            p.insert("DashLength", PropVal::Float(c.stroke_dash[0]));
            p.insert("DashGap", PropVal::Float(c.stroke_dash[1]));
            p.insert("Stops", PropVal::String(stops_text(&c.gradient_stops)));
            p.insert("Direction", direction(c.gradient_angle));
        }
        GuiLayoutKind::Outline => {
            enabled(p);
            p.insert("Thickness", PropVal::Float(c.stroke_thickness));
            p.insert("Color", PropVal::Color(c.stroke_color));
            p.insert("Transparency", PropVal::Float(c.stroke_transparency));
        }
        GuiLayoutKind::Gradient => {
            enabled(p);
            p.insert(
                "Sweep",
                PropVal::Token(u32::from(c.gradient_style.wire_value())),
            );
            p.insert(
                "Paints",
                PropVal::Token(u32::from(c.gradient_target.wire_value())),
            );
            p.insert("Direction", direction(c.gradient_angle));
            p.insert("Origin", PropVal::Vector2(c.gradient_center));
            p.insert("Reach", PropVal::Float(c.gradient_radius));
            p.insert("Round", PropVal::Bool(c.gradient_circular));
            p.insert("Stops", PropVal::String(stops_text(&c.gradient_stops)));
        }
        GuiLayoutKind::Shadow | GuiLayoutKind::InnerShadow => {
            enabled(p);
            p.insert("Color", PropVal::Color(c.shadow.color));
            p.insert("Opacity", PropVal::Float(c.shadow.opacity));
            p.insert("Blur", PropVal::Float(c.shadow.blur));
            p.insert("Spread", PropVal::Float(c.shadow.spread));
            p.insert("Cast", PropVal::Vector2(c.shadow.offset));
        }
        GuiLayoutKind::Backdrop => {
            enabled(p);
            p.insert("Blur", PropVal::Float(c.backdrop.blur));
            p.insert("Saturation", PropVal::Float(c.backdrop.saturation));
        }
        GuiLayoutKind::Line => {
            enabled(p);
            p.insert("Points", PropVal::String(points_text(&c.line_points)));
            p.insert("Curved", PropVal::Bool(c.line_curved));
            p.insert("Closed", PropVal::Bool(c.line_closed));
            p.insert("Thickness", PropVal::Float(c.stroke_thickness));
            p.insert("Color", PropVal::Color(c.stroke_color));
            p.insert("Transparency", PropVal::Float(c.stroke_transparency));
            p.insert("Stops", PropVal::String(stops_text(&c.gradient_stops)));
            p.insert("DashLength", PropVal::Float(c.stroke_dash[0]));
            p.insert("DashGap", PropVal::Float(c.stroke_dash[1]));
            p.insert("Glow", PropVal::Float(c.glow));
            p.insert("GlowTransparency", PropVal::Float(c.glow_transparency));
            p.insert("FillColor", PropVal::Color(c.fill_color));
            p.insert("FillTransparency", PropVal::Float(c.fill_transparency));
        }
        GuiLayoutKind::Effect => {
            enabled(p);
            let e = &c.effect;
            p.insert("Shader", PropVal::Ref(e.shader));
            p.insert("Target", PropVal::Token(u32::from(e.target.wire_value())));
            p.insert("Progress", PropVal::Float(e.progress));
            p.insert("Intensity", PropVal::Float(e.intensity));
            p.insert("Speed", PropVal::Float(e.speed));
            p.insert("Scale", PropVal::Float(e.scale));
            p.insert("Seed", PropVal::Float(e.seed));
            p.insert("Origin", PropVal::Vector2(e.origin));
            p.insert("Direction", PropVal::Vector2(e.direction));
            p.insert("Color", PropVal::Color(e.color));
            p.insert("Color2", PropVal::Color(e.color2));
            p.insert("Color3", PropVal::Color(e.color3));
            p.insert("Overflow", PropVal::Float(e.overflow));
            p.insert("Duration", PropVal::Float(e.duration));
            p.insert("Replay", PropVal::Int(e.replay));
            p.insert("BehindBlur", PropVal::Float(e.behind_blur));
        }
    }
}

fn udim2_prop_of(value: &[UDimValue; 2]) -> PropVal {
    udim2_prop(&value.map(|v| crate::place::GuiUDim {
        scale: v.scale,
        offset: v.offset,
    }))
}

fn from_fields(kind: GuiLayoutKind, p: &PropMap) -> GuiLayoutComponent {
    let mut c = GuiLayoutComponent::new(kind);
    c.enabled = get_bool(p, "Enabled").unwrap_or(true);
    match kind {
        GuiLayoutKind::Layout => {
            c.flow = get_u32(p, "Flow")
                .and_then(|v| Flow::from_wire(v as u8))
                .unwrap_or(c.flow);
            c.gap = get_udim(p, "Gap", c.gap);
            c.line_gap = get_udim(p, "LineGap", c.line_gap);
            c.align = get_u32(p, "Align")
                .and_then(|v| Align::from_wire(v as u8))
                .unwrap_or(c.align);
            c.justify = get_u32(p, "Justify")
                .and_then(|v| Justify::from_wire(v as u8))
                .unwrap_or(c.justify);
            c.wrap = get_bool(p, "Wrap").unwrap_or(c.wrap);
            c.cell_size = get_udim2(p, "CellSize", c.cell_size);
            c.cell_padding = get_udim2(p, "CellPadding", c.cell_padding);
            c.page = get_i32(p, "Page").unwrap_or(c.page);
        }
        GuiLayoutKind::Padding => {
            c.padding_left = get_udim(p, "Left", c.padding_left);
            c.padding_right = get_udim(p, "Right", c.padding_right);
            c.padding_top = get_udim(p, "Top", c.padding_top);
            c.padding_bottom = get_udim(p, "Bottom", c.padding_bottom);
        }
        GuiLayoutKind::Scale => c.scale = get_f32(p, "Value").unwrap_or(c.scale),
        GuiLayoutKind::SizeConstraint => {
            c.min_size = get_vector2(p, "MinSize").unwrap_or(c.min_size);
            c.max_size = get_vector2(p, "MaxSize").unwrap_or(c.max_size);
        }
        GuiLayoutKind::TextSizeConstraint => {
            c.min_text_size = get_i32(p, "Min").unwrap_or(c.min_text_size);
            c.max_text_size = get_i32(p, "Max").unwrap_or(c.max_text_size);
        }
        GuiLayoutKind::AspectRatioConstraint => {
            c.aspect_ratio = get_f32(p, "Ratio").unwrap_or(c.aspect_ratio);
            c.aspect_type = get_u32(p, "Type").map_or(c.aspect_type, |v| v.min(1) as u8);
            c.dominant_axis =
                get_u32(p, "DominantAxis").map_or(c.dominant_axis, |v| v.min(1) as u8);
        }
        GuiLayoutKind::Corner => c.corner_radius = get_udim(p, "Radius", c.corner_radius),
        GuiLayoutKind::Stroke => {
            c.stroke_thickness = get_f32(p, "Thickness").unwrap_or(c.stroke_thickness);
            c.stroke_color = get_color(p, "Color").unwrap_or(c.stroke_color);
            c.stroke_transparency = get_f32(p, "Transparency").unwrap_or(c.stroke_transparency);
            c.apply_stroke_mode =
                get_u32(p, "Mode").map_or(c.apply_stroke_mode, |v| v.min(1) as u8);
            c.stroke_align = get_u32(p, "Alignment")
                .and_then(|v| StrokeAlign::from_wire(v as u8))
                .unwrap_or(c.stroke_align);
            c.stroke_dash = [
                get_f32(p, "DashLength").unwrap_or(0.0),
                get_f32(p, "DashGap").unwrap_or(0.0),
            ];
            c.gradient_stops = get_string(p, "Stops")
                .map(|text| stops_from(&text))
                .unwrap_or_default();
            c.gradient_angle = get_vector2(p, "Direction").map_or(c.gradient_angle, angle);
        }
        GuiLayoutKind::Outline => {
            c.stroke_thickness = get_f32(p, "Thickness").unwrap_or(c.stroke_thickness);
            c.stroke_color = get_color(p, "Color").unwrap_or(c.stroke_color);
            c.stroke_transparency = get_f32(p, "Transparency").unwrap_or(c.stroke_transparency);
        }
        GuiLayoutKind::Gradient => {
            c.gradient_style = get_u32(p, "Sweep")
                .and_then(|v| GradientStyle::from_wire(v as u8))
                .unwrap_or(c.gradient_style);
            c.gradient_target = get_u32(p, "Paints")
                .and_then(|v| PaintTarget::from_wire(v as u8))
                .unwrap_or(c.gradient_target);
            c.gradient_angle = get_vector2(p, "Direction").map_or(c.gradient_angle, angle);
            c.gradient_center = get_vector2(p, "Origin").unwrap_or(c.gradient_center);
            c.gradient_radius = get_f32(p, "Reach").unwrap_or(c.gradient_radius);
            c.gradient_circular = get_bool(p, "Round").unwrap_or(c.gradient_circular);
            c.gradient_stops = get_string(p, "Stops")
                .map(|text| stops_from(&text))
                .unwrap_or_default();
        }
        GuiLayoutKind::Shadow | GuiLayoutKind::InnerShadow => {
            let d = c.shadow;
            c.shadow = ShadowCast {
                color: get_color(p, "Color").unwrap_or(d.color),
                opacity: get_f32(p, "Opacity").unwrap_or(d.opacity),
                blur: get_f32(p, "Blur").unwrap_or(d.blur),
                spread: get_f32(p, "Spread").unwrap_or(d.spread),
                offset: get_vector2(p, "Cast").unwrap_or(d.offset),
                inset: kind == GuiLayoutKind::InnerShadow,
            };
        }
        GuiLayoutKind::Backdrop => {
            let d = BackdropBlur::default();
            c.backdrop = BackdropBlur {
                blur: get_f32(p, "Blur").unwrap_or(d.blur),
                saturation: get_f32(p, "Saturation").unwrap_or(d.saturation),
            };
        }
        GuiLayoutKind::Line => {
            c.line_points = get_string(p, "Points")
                .map(|text| points_from(&text))
                .unwrap_or_default();
            c.line_curved = get_bool(p, "Curved").unwrap_or(c.line_curved);
            c.line_closed = get_bool(p, "Closed").unwrap_or(c.line_closed);
            c.stroke_thickness = get_f32(p, "Thickness").unwrap_or(c.stroke_thickness);
            c.stroke_color = get_color(p, "Color").unwrap_or(c.stroke_color);
            c.stroke_transparency = get_f32(p, "Transparency").unwrap_or(c.stroke_transparency);
            c.gradient_stops = get_string(p, "Stops")
                .map(|text| stops_from(&text))
                .unwrap_or_default();
            c.stroke_dash = [
                get_f32(p, "DashLength").unwrap_or(0.0),
                get_f32(p, "DashGap").unwrap_or(0.0),
            ];
            c.glow = get_f32(p, "Glow").unwrap_or(c.glow);
            c.glow_transparency = get_f32(p, "GlowTransparency").unwrap_or(c.glow_transparency);
            c.fill_color = get_color(p, "FillColor").unwrap_or(c.fill_color);
            c.fill_transparency = get_f32(p, "FillTransparency").unwrap_or(c.fill_transparency);
        }
        GuiLayoutKind::Effect => {
            let d = GuiEffect::default();
            c.effect = GuiEffect {
                shader: get_ref(p, "Shader"),
                target: get_u32(p, "Target")
                    .and_then(|v| EffectTarget::from_wire(v as u8))
                    .unwrap_or(d.target),
                progress: get_f32(p, "Progress").unwrap_or(d.progress),
                intensity: get_f32(p, "Intensity").unwrap_or(d.intensity),
                speed: get_f32(p, "Speed").unwrap_or(d.speed),
                scale: get_f32(p, "Scale").unwrap_or(d.scale),
                seed: get_f32(p, "Seed").unwrap_or(d.seed),
                origin: get_vector2(p, "Origin").unwrap_or(d.origin),
                direction: get_vector2(p, "Direction").unwrap_or(d.direction),
                color: get_color(p, "Color").unwrap_or(d.color),
                color2: get_color(p, "Color2").unwrap_or(d.color2),
                color3: get_color(p, "Color3").unwrap_or(d.color3),
                overflow: get_f32(p, "Overflow")
                    .unwrap_or(d.overflow)
                    .clamp(0.0, 512.0),
                duration: get_f32(p, "Duration").unwrap_or(d.duration).max(0.0),
                replay: get_i32(p, "Replay").unwrap_or(d.replay),
                behind_blur: get_f32(p, "BehindBlur")
                    .unwrap_or(d.behind_blur)
                    .clamp(0.0, 512.0),
            };
        }
    }
    c
}

pub(crate) fn component_fields(component: &GuiLayoutComponent) -> PropMap {
    let mut p = PropMap::new();
    fields(component, &mut p);
    p
}

pub(crate) fn component_from_fields(kind: GuiLayoutKind, p: &PropMap) -> GuiLayoutComponent {
    from_fields(kind, p)
}

pub(crate) fn components_props(components: &GuiComponents, p: &mut PropMap) {
    for component in components.iter() {
        let kind = ComponentKind::of_gui(component.kind);
        p.insert(kind.saved_key(), PropVal::Bool(true));
        let mut own = PropMap::new();
        fields(component, &mut own);
        for (field, value) in own {
            p.insert(field_prop(kind, field), value);
        }
    }
}

pub(crate) fn components_from_props(p: &PropMap) -> GuiComponents {
    let mut components = GuiComponents::default();
    for kind in ComponentKind::ALL {
        let Some(gui) = kind.gui() else {
            continue;
        };
        if !matches!(p.get(kind.saved_key()), Some(PropVal::Bool(true))) {
            continue;
        }
        let prefix = format!("{}.", kind.name());
        let own: PropMap = p
            .iter()
            .filter_map(|(name, value)| {
                let field = name.strip_prefix(prefix.as_str())?;
                Some((intern(field), value.clone()))
            })
            .collect();
        components.insert(from_fields(gui, &own));
    }
    components
}

fn field_prop(kind: ComponentKind, field: &str) -> &'static str {
    super::super::objects::field_prop(kind, field)
        .unwrap_or_else(|| panic!("{}.{field} is not in FIELDS", kind.name()))
}

fn intern(field: &str) -> &'static str {
    super::super::objects::FIELDS
        .iter()
        .find(|spec| spec.kind.gui().is_some() && spec.field() == field)
        .map_or("", |spec| spec.field())
}

pub(crate) fn records_props(records: &[crate::place::GuiComponentRecord], p: &mut PropMap) {
    let mut components = GuiComponents::default();
    for record in records {
        components.insert(crate::place::read::gui_component(record));
    }
    components_props(&components, p);
}

pub(crate) fn records_from_props(p: &PropMap) -> Vec<crate::place::GuiComponentRecord> {
    components_from_props(p)
        .iter()
        .map(crate::place::write::gui_component_record)
        .collect()
}

pub(crate) fn defaults(kind: GuiLayoutKind) -> PropMap {
    let mut components = GuiComponents::default();
    components.insert(GuiLayoutComponent::new(kind));
    let mut p = PropMap::new();
    components_props(&components, &mut p);
    p.remove(ComponentKind::of_gui(kind).saved_key());
    p
}
