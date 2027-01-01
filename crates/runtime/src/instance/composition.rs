use glam::Vec3;

use super::object::{
    BodyMode, Collider, ColliderShape, ColliderSource, ComponentKind, Fidelity, GeometrySource,
    ObjectComponent, Shape, WaterForm,
};
use super::{InstanceArena, InstanceId};
use crate::enums::{MATERIAL_WATER, material_name};
use crate::reflection::{EnumValue, Variant};

#[derive(Clone, Debug, PartialEq)]
pub struct Readout {
    pub kind: Option<ComponentKind>,
    pub key: &'static str,
    pub label: &'static str,
    pub text: String,
    pub target: Option<InstanceId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    Add(ComponentKind),
    Remove(ComponentKind),
    Set { prop: &'static str, value: Variant },
}

impl Fix {
    pub fn label(&self) -> String {
        match self {
            Self::Add(kind) => format!("Add {}", kind.name()),
            Self::Remove(kind) => format!("Remove {}", kind.name()),
            Self::Set { prop, value } => match value {
                Variant::Enum(item) => format!(
                    "Use {}",
                    crate::enums::enum_item_name(item.enum_name, item.value).unwrap_or("it")
                ),
                _ => format!("Set {prop}"),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub kind: Option<ComponentKind>,
    pub key: &'static str,
    pub message: String,
    pub fix: Option<Fix>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyMass {
    pub mass: f32,
    pub center: Vec3,
    pub colliders: usize,
    pub solid: usize,
    pub overridden: bool,
}

pub fn owned_colliders(arena: &InstanceArena, body: InstanceId) -> Vec<InstanceId> {
    let mut out = Vec::new();
    let mut stack = vec![body];
    while let Some(id) = stack.pop() {
        let Some(node) = arena.get(id) else { continue };
        let object = arena.object(id);
        if id != body && object.is_some_and(ObjectComponent::world_authoritative) {
            continue;
        }
        if object.is_some_and(|object| object.collider.is_some()) {
            out.push(id);
        }
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

fn collider_volume(object: &ObjectComponent, collider: &Collider) -> f32 {
    match collider.source {
        ColliderSource::Primitive { shape, size } => shape.volume(size),
        ColliderSource::FromGeometry { .. } => object
            .geometry
            .as_ref()
            .map_or(0.0, |geometry| geometry.volume()),
    }
}

pub fn body_mass(arena: &InstanceArena, body: InstanceId) -> Option<BodyMass> {
    let rigid = arena.object(body)?.body.as_deref()?;
    let base = arena.world_pose(body)?;
    let colliders = owned_colliders(arena, body);
    let (mut mass, mut moment, mut solid) = (0.0_f32, Vec3::ZERO, 0);
    for &id in &colliders {
        let Some(object) = arena.object(id) else {
            continue;
        };
        let Some(collider) = object.collider.as_ref() else {
            continue;
        };
        if !collider.is_solid() {
            continue;
        }
        solid += 1;
        if collider.massless {
            continue;
        }
        let piece = collider.physical_properties().density * collider_volume(object, collider);
        let at = arena.world_pose(id).map_or(Vec3::ZERO, |pose| {
            base.inverse().transform_point(pose.position)
        });
        mass += piece;
        moment += at * piece;
    }
    let center = if mass > 0.0 {
        moment / mass
    } else {
        Vec3::ZERO
    };
    let overridden = rigid.mass.is_some_and(|mass| mass > 0.0);
    Some(BodyMass {
        mass: match rigid.mass {
            Some(set) if set > 0.0 => set,
            _ if mass > 0.0 => mass,
            _ => 1.0,
        },
        center,
        colliders: colliders.len(),
        solid,
        overridden,
    })
}

fn short(value: f32) -> String {
    if value >= 100.0 || (value.fract().abs() < 0.05 && value >= 1.0) {
        format!("{value:.0}")
    } else if value >= 10.0 {
        format!("{value:.1}")
    } else {
        let text = format!("{value:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn shape_label(shape: Shape) -> &'static str {
    match shape {
        Shape::CornerWedge => "Corner wedge",
        Shape::InvertedRamp => "Inverted ramp",
        other => other.name(),
    }
}

pub fn row_value(arena: &InstanceArena, id: InstanceId, kind: ComponentKind) -> String {
    if let Some(gui) = kind.gui() {
        return arena
            .gui_components(id)
            .and_then(|components| components.get(gui))
            .map(gui_row_value)
            .unwrap_or_default();
    }
    let Some(object) = arena.object(id) else {
        return String::new();
    };
    match kind {
        ComponentKind::Geometry => match object.geometry.as_ref().map(|g| &g.source) {
            Some(GeometrySource::Primitive(shape)) => shape_label(*shape).to_owned(),
            Some(GeometrySource::Mesh(mesh)) if !mesh.operands.is_empty() => "Solid".to_owned(),
            Some(GeometrySource::Mesh(_)) | Some(GeometrySource::Asset(_)) => "Mesh".to_owned(),
            None => String::new(),
        },
        ComponentKind::Renderable => object.renderable.as_ref().map_or(String::new(), |r| {
            if r.invisible() {
                "Hidden".to_owned()
            } else {
                material_name(r.material).to_owned()
            }
        }),
        ComponentKind::Collider => object.collider.as_ref().map_or(String::new(), |c| {
            let what = match c.source {
                ColliderSource::FromGeometry { .. } => "From geometry",
                ColliderSource::Primitive { shape, .. } => match shape {
                    ColliderShape::Box => "Box",
                    other => other.name(),
                },
            };
            if c.is_water() {
                "Water".to_owned()
            } else if c.sensor {
                format!("{what} · sensor")
            } else {
                what.to_owned()
            }
        }),
        ComponentKind::RigidBody => match object.body.as_deref() {
            Some(body) if body.mode == BodyMode::Kinematic => "Kinematic".to_owned(),
            Some(_) => body_mass(arena, id)
                .map_or(String::new(), |mass| format!("{} kg", short(mass.mass))),
            None => String::new(),
        },
        ComponentKind::LodGroup => object.lod_group().map_or(String::new(), |lod| {
            if lod.visibility_range > 0.0 {
                format!("{} m", short(lod.visibility_range))
            } else {
                String::new()
            }
        }),
        ComponentKind::Climbable | ComponentKind::Animator => String::new(),
        ComponentKind::Controllable => object
            .controllable()
            .map_or(String::new(), |c| c.contexts.join(", ")),
        ComponentKind::WalkMode
        | ComponentKind::FallMode
        | ComponentKind::SwimMode
        | ComponentKind::ClimbMode
        | ComponentKind::FlyMode
        | ComponentKind::Trigger => String::new(),
        _ => String::new(),
    }
}

fn gui_row_value(component: &crate::gui::GuiLayoutComponent) -> String {
    use crate::gui::{Flow, GuiLayoutKind as G};
    let udim = |value: crate::reflection::UDimValue| {
        if value.scale != 0.0 {
            format!("{}%", short(value.scale * 100.0))
        } else {
            format!("{} px", value.offset)
        }
    };
    match component.kind {
        G::Layout => match component.flow {
            Flow::Row | Flow::RowReverse => "Row".to_owned(),
            Flow::Column | Flow::ColumnReverse => "Column".to_owned(),
            Flow::Grid => "Grid".to_owned(),
            Flow::Pages => "Pages".to_owned(),
        },
        G::Corner => udim(component.corner_radius),
        G::Stroke | G::Outline => format!("{} px", short(component.stroke_thickness)),
        G::Padding => udim(component.padding_left),
        G::Scale => format!("×{}", short(component.scale)),
        G::Shadow | G::InnerShadow => format!("{} blur", short(component.shadow.blur)),
        G::Backdrop => format!("{} blur", short(component.backdrop.blur)),
        G::Effect => match component.effect.target {
            crate::gui::EffectTarget::Fill => "Fill".to_owned(),
            crate::gui::EffectTarget::Text => "Text".to_owned(),
            crate::gui::EffectTarget::Image => "Image".to_owned(),
            crate::gui::EffectTarget::Layer => "Layer".to_owned(),
        },
        G::AspectRatioConstraint => short(component.aspect_ratio),
        _ => String::new(),
    }
}

pub fn enabled(arena: &InstanceArena, id: InstanceId, kind: ComponentKind) -> Option<bool> {
    let info = kind.info().enabled?;
    if let Some(gui) = kind.gui() {
        return arena
            .gui_components(id)?
            .get(gui)
            .map(|component| component.enabled);
    }
    let (_, prop, _) =
        crate::reflection::builtin_fields(kind).find(|(name, _, _)| *name == info.name)?;
    match crate::reflection::read(arena, id, prop).ok()? {
        crate::reflection::Variant::Bool(raw) => Some(raw != info.inverted),
        _ => None,
    }
}

fn region_of(object: &ObjectComponent) -> Option<(ComponentKind, &'static str)> {
    use ComponentKind as K;
    if object.renderable.is_some() || object.geometry.is_none() {
        return None;
    }
    [
        (K::Volume, "Volume"),
        (K::FogVolume, "Fog volume"),
        (K::LightProbeVolume, "Light probe volume"),
        (K::ReflectionProbe, "Reflection probe"),
        (K::DecalProjector, "Decal projector"),
        (K::EntitySpawner, "Entity spawner"),
    ]
    .into_iter()
    .find(|(kind, _)| object.has(*kind))
}

pub fn identity(arena: &InstanceArena, id: InstanceId) -> &'static str {
    let Some(node) = arena.get(id) else { return "" };
    let Some(object) = arena.object(id) else {
        return node.class.name();
    };
    if let Some((_, name)) = region_of(object) {
        return name;
    }
    if let Some(geometry) = &object.geometry {
        if object.climbable().is_some() && geometry.shape() != Some(Shape::Truss) {
            return "Ladder";
        }
        return match &geometry.source {
            GeometrySource::Primitive(shape) => shape_label(*shape),
            GeometrySource::Mesh(mesh) if !mesh.operands.is_empty() => "Solid",
            _ => "Mesh",
        };
    }
    if let Some(water) = object.water() {
        return match water.form {
            WaterForm::Lake => "Lake",
            WaterForm::River => "River",
            WaterForm::Sea => "Sea",
            WaterForm::Pool => "Water volume",
        };
    }
    if object.terrain_stamp().is_some() {
        return "Terrain stamp";
    }
    if object.curve().is_some() {
        return "Curve";
    }
    if let Some(collider) = &object.collider {
        return if collider.is_water() {
            "Water volume"
        } else if collider.sensor {
            "Trigger zone"
        } else {
            "Invisible wall"
        };
    }
    if !node.children.is_empty() {
        return if object.body.is_some() {
            "Body"
        } else {
            "Group"
        };
    }
    if object.body.is_some() {
        "Body"
    } else {
        "Point"
    }
}

pub fn summary(arena: &InstanceArena, id: InstanceId) -> String {
    let Some(node) = arena.get(id) else {
        return String::new();
    };
    let Some(object) = arena.object(id) else {
        return node.class.name().to_owned();
    };
    let mut parts: Vec<String> = vec![identity(arena, id).to_owned()];
    match object.body.as_deref() {
        Some(body) if body.mode == BodyMode::Kinematic => parts.push("Kinematic body".to_owned()),
        Some(_) => {
            parts.push("Dynamic body".to_owned());
            if let Some(mass) = body_mass(arena, id) {
                if mass.colliders > 1 {
                    parts.push(format!("{} colliders", mass.colliders));
                }
                parts.push(format!("{} kg", short(mass.mass)));
            }
        }
        None if object.collider.is_some()
            && arena.owning_body(id).is_none()
            && object.geometry.is_some() =>
        {
            parts.push("Static".to_owned());
        }
        None => {}
    }
    if object.geometry.is_some() && object.renderable.is_none() && region_of(object).is_none() {
        parts.push("Not drawn".to_owned());
    }
    let children = node.children.len();
    if matches!(parts[0].as_str(), "Group") && children > 0 {
        parts.push(format!(
            "{children} {}",
            if children == 1 { "child" } else { "children" }
        ));
    }
    parts.join(" · ")
}

pub fn readouts(arena: &InstanceArena, id: InstanceId) -> Vec<Readout> {
    let mut out = Vec::new();
    let Some(object) = arena.object(id) else {
        if arena.has_builtin(id, ComponentKind::Layout) {
            let laid = laid_out(arena, id);
            out.push(Readout {
                kind: Some(ComponentKind::Layout),
                key: "children",
                label: "Arranges",
                text: match laid {
                    0 => "Nothing yet".to_owned(),
                    1 => "1 child".to_owned(),
                    n => format!("{n} children"),
                },
                target: None,
            });
        }
        return out;
    };
    if let Some(collider) = &object.collider {
        let owner = arena.owning_body(id);
        out.push(Readout {
            kind: Some(ComponentKind::Collider),
            key: "owner",
            label: "Body",
            text: match owner {
                Some(body) if body == id => "Its own".to_owned(),
                Some(body) => arena
                    .get(body)
                    .map_or("", |node| node.name.as_str())
                    .to_owned(),
                None => "None (static, part of the world)".to_owned(),
            },
            target: owner.filter(|body| *body != id),
        });
        out.push(Readout {
            kind: Some(ComponentKind::Collider),
            key: "solid",
            label: "Acts as",
            text: if !collider.enabled {
                "Off (nothing sees it)".to_owned()
            } else if collider.is_water() {
                "Water (bodies float in it)".to_owned()
            } else if collider.sensor {
                "Sensor (touches, no push)".to_owned()
            } else {
                "Solid".to_owned()
            },
            target: None,
        });
    }
    if object.body.is_some()
        && let Some(mass) = body_mass(arena, id)
    {
        out.push(Readout {
            kind: Some(ComponentKind::RigidBody),
            key: "mass",
            label: "Total mass",
            text: if mass.overridden {
                format!("{} kg (set)", short(mass.mass))
            } else {
                format!(
                    "{} kg, from {} collider{}",
                    short(mass.mass),
                    mass.solid,
                    if mass.solid == 1 { "" } else { "s" }
                )
            },
            target: None,
        });
        out.push(Readout {
            kind: Some(ComponentKind::RigidBody),
            key: "center",
            label: "Center of mass",
            text: format!(
                "{}, {}, {}",
                short(mass.center.x),
                short(mass.center.y),
                short(mass.center.z)
            ),
            target: None,
        });
    }
    out
}

fn laid_out(arena: &InstanceArena, id: InstanceId) -> usize {
    arena
        .children(id)
        .into_iter()
        .filter(|child| {
            arena
                .get(*child)
                .is_some_and(|node| node.class.is_a("GuiObject"))
        })
        .count()
}

pub fn warnings(arena: &InstanceArena, id: InstanceId) -> Vec<Warning> {
    let mut out = Vec::new();
    let Some(object) = arena.object(id) else {
        if arena.has_builtin(id, ComponentKind::Layout) && laid_out(arena, id) == 0 {
            out.push(Warning {
                kind: Some(ComponentKind::Layout),
                key: "layout_without_children",
                message: "A Layout arranges its children, and this has none".to_owned(),
                fix: None,
            });
        }
        return out;
    };
    let kinds: Vec<ComponentKind> = object.kinds().collect();
    for kind in &kinds {
        if let Some(missing) = kind.info().needs.iter().find(|need| !kinds.contains(need)) {
            out.push(Warning {
                kind: Some(*kind),
                key: "missing_need",
                message: format!(
                    "{} needs {} to work",
                    kind.info().label,
                    missing.info().label
                ),
                fix: Some(Fix::Add(*missing)),
            });
        }
    }
    if object.geometry.is_some()
        && object.renderable.is_none()
        && object.collider.is_none()
        && region_of(object).is_none()
    {
        out.push(Warning {
            kind: Some(ComponentKind::Geometry),
            key: "invisible",
            message: "Invisible: a shape with no Renderable is not drawn".to_owned(),
            fix: Some(Fix::Add(ComponentKind::Renderable)),
        });
    }
    if let Some(body) = object.body.as_deref()
        && body.mode == BodyMode::Dynamic
        && body.mass.is_none_or(|mass| mass <= 0.0)
        && body_mass(arena, id).is_some_and(|mass| mass.solid == 0)
    {
        out.push(Warning {
            kind: Some(ComponentKind::RigidBody),
            key: "no_solid_collider",
            message: "A dynamic body with no solid collider falls through everything".to_owned(),
            fix: (object.collider.is_none()).then_some(Fix::Add(ComponentKind::Collider)),
        });
    }
    if let Some(collider) = &object.collider
        && let ColliderSource::FromGeometry {
            fidelity: Fidelity::Exact,
        } = collider.source
        && arena
            .owning_body(id)
            .and_then(|body| arena.object(body))
            .and_then(|body| body.body.as_deref())
            .is_some_and(|body| body.mode == BodyMode::Dynamic)
        && object
            .geometry
            .as_ref()
            .is_some_and(|geometry| geometry.shape().is_none())
    {
        out.push(Warning {
            kind: Some(ComponentKind::Collider),
            key: "exact_on_dynamic",
            message:
                "Exact mesh collision on a moving body is split into convex pieces; Hull is faster"
                    .to_owned(),
            fix: Some(Fix::Set {
                prop: "Collider.Fidelity",
                value: Variant::Enum(EnumValue {
                    enum_name: "CollisionFidelity",
                    value: Fidelity::Hull as u32,
                }),
            }),
        });
    }
    if let Some(collider) = &object.collider
        && collider.material == MATERIAL_WATER
        && object.body.is_some()
    {
        out.push(Warning {
            kind: Some(ComponentKind::Collider),
            key: "water_body",
            message: "A water volume that is a body is carried by physics; water volumes are usually static"
                .to_owned(),
            fix: Some(Fix::Remove(ComponentKind::RigidBody)),
        });
    }
    out
}

pub mod looks {
    pub const CHARACTER: &str = "class/person-simple";
    pub const UNSEEN: &str = "class/ghost";
    pub const BALL: &str = "class/sphere";
    pub const CYLINDER: &str = "class/cylinder";
    pub const WEDGE: &str = "class/wedge";
    pub const CORNER_WEDGE: &str = "class/corner-wedge";
    pub const RAMP: &str = "class/ramp";
    pub const PRISM: &str = "class/prism";
    pub const PYRAMID: &str = "class/pyramid";
    pub const TRUSS: &str = "class/ladder";
    pub const BLOCK: &str = "class/cube";
    pub const SOLID: &str = "class/unite";
    pub const MESH: &str = "class/icosahedron";
    pub const WATER: &str = "class/drop";
    pub const LAKE: &str = "class/lake";
    pub const TERRAIN_STAMP: &str = "class/landform";
    pub const RIVER: &str = "class/river";
    pub const OCEAN: &str = "class/ocean";
    pub const SENSOR: &str = "class/broadcast";
    pub const COLLIDER: &str = "class/scan";
    pub const BODY: &str = "class/barbell";
    pub const GROUP: &str = "class/model";
    pub const EMPTY: &str = "class/crosshair-simple";
    pub const CURVE: &str = "class/scribble";

    pub const ALL: &[&str] = &[
        CHARACTER,
        UNSEEN,
        BALL,
        CYLINDER,
        WEDGE,
        CORNER_WEDGE,
        RAMP,
        PRISM,
        PYRAMID,
        TRUSS,
        BLOCK,
        SOLID,
        MESH,
        WATER,
        LAKE,
        TERRAIN_STAMP,
        RIVER,
        OCEAN,
        SENSOR,
        COLLIDER,
        BODY,
        GROUP,
        EMPTY,
    ];
}

pub fn icon(arena: &InstanceArena, id: InstanceId) -> Option<(&'static str, &'static str)> {
    let object = arena.object(id)?;
    let node = arena.get(id)?;
    Some(if object.movement().is_some() {
        (looks::CHARACTER, "people")
    } else if let Some((kind, _)) = region_of(object) {
        (kind.info().icon, kind.info().tint)
    } else if let Some(geometry) = &object.geometry {
        let tint = if object.body.is_some() {
            "physics"
        } else {
            "world"
        };
        let glyph = if object.renderable.is_none() {
            looks::UNSEEN
        } else {
            match &geometry.source {
                GeometrySource::Primitive(Shape::Ball) => looks::BALL,
                GeometrySource::Primitive(Shape::Cylinder) => looks::CYLINDER,
                GeometrySource::Primitive(Shape::Wedge) => looks::WEDGE,
                GeometrySource::Primitive(Shape::CornerWedge) => looks::CORNER_WEDGE,
                GeometrySource::Primitive(Shape::Prism) => looks::PRISM,
                GeometrySource::Primitive(Shape::Pyramid) => looks::PYRAMID,
                GeometrySource::Primitive(Shape::Ramp | Shape::InvertedRamp) => looks::RAMP,
                GeometrySource::Primitive(Shape::Truss) => looks::TRUSS,
                GeometrySource::Primitive(Shape::Block) => looks::BLOCK,
                GeometrySource::Mesh(mesh) if !mesh.operands.is_empty() => looks::SOLID,
                _ => looks::MESH,
            }
        };
        (glyph, tint)
    } else if let Some(water) = object.water() {
        let glyph = match water.form {
            WaterForm::Lake => looks::LAKE,
            WaterForm::River => looks::RIVER,
            WaterForm::Sea => looks::OCEAN,
            WaterForm::Pool => looks::WATER,
        };
        (glyph, "world")
    } else if object.terrain_stamp().is_some() {
        (looks::TERRAIN_STAMP, "world")
    } else if object.curve().is_some() {
        (looks::CURVE, "world")
    } else if let Some(collider) = &object.collider {
        if collider.is_water() {
            (looks::WATER, "physics")
        } else if collider.sensor {
            (looks::SENSOR, "physics")
        } else {
            (looks::COLLIDER, "physics")
        }
    } else if object.body.is_some() {
        (looks::BODY, "physics")
    } else if !node.children.is_empty() {
        (looks::GROUP, "world")
    } else {
        (looks::EMPTY, "world")
    })
}

#[cfg(test)]
mod tests;
