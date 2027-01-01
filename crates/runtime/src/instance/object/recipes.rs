use glam::Vec3;

use super::{
    BodyMode, Climbable, Collider, ColliderShape, ComponentKind, Extras, Geometry, GeometrySource,
    ObjectComponent, Renderable, RigidBody, Shape, Water, WaterForm,
};
use crate::enums::MATERIAL_WATER;
use crate::gui::{Flow, GuiLayoutComponent, GuiLayoutKind};
use crate::instance::{ClassId, InstanceComponent, ParticleComponent};
use crate::reflection::UDimValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecipeGroup {
    Shape,
    Object,
    Lighting,
    Gui,
    Effect,
}

impl RecipeGroup {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shape => "Shapes",
            Self::Object => "Objects",
            Self::Lighting => "Lighting",
            Self::Gui => "Interface",
            Self::Effect => "Effects",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Recipe {
    Block,
    Ball,
    Cylinder,
    Wedge,
    CornerWedge,
    Ramp,
    Prism,
    Pyramid,
    Truss,
    Mesh,
    Empty,
    Group,
    InvisibleWall,
    TriggerZone,
    PhysicsProp,
    MovingPlatform,
    Curve,
    TerrainStamp,
    Lake,
    River,
    Sea,
    WaterVolume,
    Ladder,
    DecalProjector,
    Volume,
    FogVolume,
    ReflectionProbe,
    LightProbeVolume,
    Card,
    Row,
    Column,
    Grid,
    Button,
    Fire,
    Smoke,
    Sparkles,
    Dust,
    EntitySpawner,
}

#[derive(Clone, Copy, Debug)]
pub struct RecipeInfo {
    pub recipe: Recipe,
    pub key: &'static str,
    pub astra: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub icon: &'static str,
    pub group: RecipeGroup,
}

const fn info(
    recipe: Recipe,
    key: &'static str,
    astra: &'static str,
    label: &'static str,
    summary: &'static str,
    icon: &'static str,
    group: RecipeGroup,
) -> RecipeInfo {
    RecipeInfo {
        recipe,
        key,
        astra,
        label,
        summary,
        icon,
        group,
    }
}

use crate::instance::composition::looks;
use Recipe as R;
use RecipeGroup::{Effect as E, Gui as G, Lighting as L, Object as O, Shape as S};

pub const RECIPES: [RecipeInfo; 38] = [
    info(
        R::Block,
        "Block",
        "block",
        "Block",
        "A solid, drawn box physics moves",
        looks::BLOCK,
        S,
    ),
    info(
        R::Ball,
        "Ball",
        "ball",
        "Ball",
        "A solid, drawn ball physics moves",
        looks::BALL,
        S,
    ),
    info(
        R::Cylinder,
        "Cylinder",
        "cylinder",
        "Cylinder",
        "A solid, drawn cylinder along X",
        looks::CYLINDER,
        S,
    ),
    info(
        R::Wedge,
        "Wedge",
        "wedge",
        "Wedge",
        "A ramp-shaped half block",
        looks::WEDGE,
        S,
    ),
    info(
        R::CornerWedge,
        "CornerWedge",
        "cornerWedge",
        "Corner wedge",
        "A wedge sloping two ways",
        looks::CORNER_WEDGE,
        S,
    ),
    info(
        R::Ramp,
        "Ramp",
        "ramp",
        "Ramp",
        "A slope you can walk up",
        looks::RAMP,
        S,
    ),
    info(
        R::Prism,
        "Prism",
        "prism",
        "Prism",
        "A triangular prism",
        looks::PRISM,
        S,
    ),
    info(
        R::Pyramid,
        "Pyramid",
        "pyramid",
        "Pyramid",
        "A square pyramid",
        looks::PYRAMID,
        S,
    ),
    info(
        R::Truss,
        "Truss",
        "truss",
        "Truss",
        "A lattice beam characters climb",
        looks::TRUSS,
        S,
    ),
    info(
        R::Mesh,
        "Mesh",
        "mesh",
        "Mesh",
        "A shape from a mesh file",
        looks::MESH,
        O,
    ),
    info(
        R::Empty,
        "Empty",
        "empty",
        "Empty",
        "A point: a pivot, a socket, a constraint's end",
        looks::EMPTY,
        O,
    ),
    info(
        R::Group,
        "Group",
        "group",
        "Group",
        "Holds other things; its frame is their pivot",
        looks::GROUP,
        O,
    ),
    info(
        R::InvisibleWall,
        "InvisibleWall",
        "invisibleWall",
        "Invisible wall",
        "Blocks, but is not drawn",
        looks::COLLIDER,
        O,
    ),
    info(
        R::TriggerZone,
        "TriggerZone",
        "triggerZone",
        "Trigger zone",
        "Notices what comes in and what leaves, and blocks nothing",
        looks::SENSOR,
        O,
    ),
    info(
        R::PhysicsProp,
        "PhysicsProp",
        "physicsProp",
        "Physics prop",
        "A wooden crate physics pushes around",
        looks::BLOCK,
        O,
    ),
    info(
        R::MovingPlatform,
        "MovingPlatform",
        "movingPlatform",
        "Moving platform",
        "Scripts and tweens move it; it carries riders",
        "class/arrows-out-cardinal",
        O,
    ),
    info(
        R::Curve,
        "Curve",
        "curve",
        "Curve",
        "A line through space: roads, rails, rivers, paths",
        "class/scribble",
        O,
    ),
    info(
        R::TerrainStamp,
        "TerrainStamp",
        "terrainStamp",
        "Terrain stamp",
        "A hill, mountain, crater or picture of heights laid on the terrain",
        looks::TERRAIN_STAMP,
        O,
    ),
    info(
        R::Lake,
        "Lake",
        "lake",
        "Lake",
        "Still water, up to the land round it",
        looks::LAKE,
        O,
    ),
    info(
        R::River,
        "River",
        "river",
        "River",
        "Water running down a curve, in a bed it cuts",
        looks::RIVER,
        O,
    ),
    info(
        R::Sea,
        "Sea",
        "sea",
        "Sea",
        "Water at one level, without an end",
        looks::OCEAN,
        O,
    ),
    info(
        R::WaterVolume,
        "WaterVolume",
        "waterVolume",
        "Water volume",
        "Bodies inside float by their density",
        looks::WATER,
        O,
    ),
    info(
        R::Ladder,
        "Ladder",
        "ladder",
        "Ladder",
        "A board characters climb",
        "class/ladder-simple",
        O,
    ),
    info(
        R::DecalProjector,
        "DecalProjector",
        "decalProjector",
        "Decal projector",
        "Projects a picture onto what is in its box",
        "class/projector-screen",
        O,
    ),
    info(
        R::Volume,
        "Volume",
        "volume",
        "Volume",
        "Changes the air, the post effects and the echo while the camera is in its box",
        "class/cube-transparent",
        L,
    ),
    info(
        R::FogVolume,
        "FogVolume",
        "fogVolume",
        "Fog volume",
        "A box of fog",
        "class/cloud-fog",
        L,
    ),
    info(
        R::ReflectionProbe,
        "ReflectionProbe",
        "reflectionProbe",
        "Reflection probe",
        "Reflections for the surfaces in its box",
        "class/disc",
        L,
    ),
    info(
        R::LightProbeVolume,
        "LightProbeVolume",
        "lightProbeVolume",
        "Light probe volume",
        "Baked bounce light for what is in its box",
        "class/cube-focus",
        L,
    ),
    info(
        R::Card,
        "Card",
        "card",
        "Card",
        "A panel with rounded corners, an edge and padding",
        "class/square",
        G,
    ),
    info(
        R::Row,
        "Row",
        "row",
        "Row",
        "Lays its children out left to right",
        "class/arrows-horizontal",
        G,
    ),
    info(
        R::Column,
        "Column",
        "column",
        "Column",
        "Lays its children out top to bottom",
        "class/list",
        G,
    ),
    info(
        R::Grid,
        "Grid",
        "grid",
        "Grid",
        "Lays its children out in cells",
        "class/grid-four",
        G,
    ),
    info(
        R::Button,
        "Button",
        "button",
        "Button",
        "A rounded text button",
        "class/cursor-click",
        G,
    ),
    info(
        R::Fire,
        "Fire",
        "fire",
        "Fire",
        "Flames rising from what it is on",
        "class/fire",
        E,
    ),
    info(
        R::Smoke,
        "Smoke",
        "smoke",
        "Smoke",
        "Smoke drifting up from what it is on",
        "class/cloud-fog",
        E,
    ),
    info(
        R::Sparkles,
        "Sparkles",
        "sparkles",
        "Sparkles",
        "Twinkling sparks around what it is on",
        "class/sparkle",
        E,
    ),
    info(
        R::Dust,
        "Dust",
        "dust",
        "Dust",
        "A slow haze of dust motes",
        "class/wind",
        E,
    ),
    info(
        R::EntitySpawner,
        "EntitySpawner",
        "entitySpawner",
        "Entity spawner",
        "Fills its box with entities",
        "class/copy",
        E,
    ),
];

fn material(name: &str) -> u8 {
    crate::enums::MATERIALS
        .iter()
        .position(|(item, _)| *item == name)
        .map_or(0, |index| index as u8)
}

impl Recipe {
    pub const ALL: [Recipe; RECIPES.len()] = {
        let mut all = [Recipe::Block; RECIPES.len()];
        let mut index = 0;
        while index < RECIPES.len() {
            all[index] = RECIPES[index].recipe;
            index += 1;
        }
        all
    };

    #[inline]
    pub fn info(self) -> &'static RecipeInfo {
        RECIPES
            .iter()
            .find(|info| info.recipe == self)
            .expect("every recipe has an entry")
    }

    pub fn key(self) -> &'static str {
        self.info().key
    }

    pub fn from_key(key: &str) -> Option<Self> {
        RECIPES
            .iter()
            .find(|info| info.key == key)
            .map(|info| info.recipe)
    }

    pub fn from_builder(name: &str) -> Option<Self> {
        RECIPES
            .iter()
            .find(|info| info.astra == name)
            .map(|info| info.recipe)
    }

    pub fn shape(self) -> Option<Shape> {
        Some(match self {
            Self::Block => Shape::Block,
            Self::Ball => Shape::Ball,
            Self::Cylinder => Shape::Cylinder,
            Self::Wedge => Shape::Wedge,
            Self::CornerWedge => Shape::CornerWedge,
            Self::Ramp => Shape::Ramp,
            Self::Prism => Shape::Prism,
            Self::Pyramid => Shape::Pyramid,
            Self::Truss => Shape::Truss,
            _ => return None,
        })
    }

    pub fn of_shape(shape: Shape) -> Self {
        match shape {
            Shape::Ball => Self::Ball,
            Shape::Cylinder => Self::Cylinder,
            Shape::Wedge => Self::Wedge,
            Shape::CornerWedge => Self::CornerWedge,
            Shape::Ramp | Shape::InvertedRamp => Self::Ramp,
            Shape::Prism => Self::Prism,
            Shape::Pyramid => Self::Pyramid,
            Shape::Truss => Self::Truss,
            Shape::Block => Self::Block,
        }
    }

    pub fn class(self) -> ClassId {
        match self {
            Self::Card | Self::Row | Self::Column | Self::Grid => ClassId::Frame,
            Self::Button => ClassId::TextButton,
            Self::Fire | Self::Smoke | Self::Sparkles | Self::Dust => ClassId::ParticleEmitter,
            _ => ClassId::Object,
        }
    }

    pub fn kinds(self) -> Vec<ComponentKind> {
        match self.component() {
            InstanceComponent::Object(object) => object.kinds().collect(),
            InstanceComponent::GuiObject(gui) => {
                gui.components.kinds().map(ComponentKind::of_gui).collect()
            }
            InstanceComponent::Particle(_) => Vec::new(),
            _ => Vec::new(),
        }
    }

    pub fn component(self) -> InstanceComponent {
        if self.class() == ClassId::Object {
            return InstanceComponent::Object(self.object());
        }
        if self.class() == ClassId::ParticleEmitter {
            return InstanceComponent::Particle(self.effect());
        }
        let Some(InstanceComponent::GuiObject(mut gui)) =
            crate::world::default_component(self.class())
        else {
            unreachable!("the GUI recipes make GUI elements");
        };
        let px = |offset: i32| UDimValue { scale: 0.0, offset };
        let size = |width: i32, height: i32| [px(width), px(height)];
        let layout = |flow: Flow, gap: i32| {
            let mut layout = GuiLayoutComponent::new(GuiLayoutKind::Layout);
            layout.flow = flow;
            layout.gap = px(gap);
            layout
        };
        let corner = |radius: i32| {
            let mut corner = GuiLayoutComponent::new(GuiLayoutKind::Corner);
            corner.corner_radius = px(radius);
            corner
        };
        let padding = |x: i32, y: i32| {
            let mut padding = GuiLayoutComponent::new(GuiLayoutKind::Padding);
            padding.padding_left = px(x);
            padding.padding_right = px(x);
            padding.padding_top = px(y);
            padding.padding_bottom = px(y);
            padding
        };
        let components = &mut gui.components;
        match self {
            Self::Card => {
                gui.size = size(240, 160);
                gui.background_color = [0.12, 0.13, 0.16];
                gui.background_transparency = 0.0;
                gui.border_size_pixel = 0;
                components.insert(corner(8));
                let mut stroke = GuiLayoutComponent::new(GuiLayoutKind::Stroke);
                stroke.stroke_color = [0.26, 0.28, 0.33];
                components.insert(stroke);
                components.insert(padding(12, 12));
            }
            Self::Row => {
                gui.size = size(320, 48);
                gui.background_transparency = 1.0;
                components.insert(layout(Flow::Row, 8));
            }
            Self::Column => {
                gui.size = size(160, 240);
                gui.background_transparency = 1.0;
                components.insert(layout(Flow::Column, 8));
            }
            Self::Grid => {
                gui.size = size(240, 240);
                gui.background_transparency = 1.0;
                let mut grid = layout(Flow::Grid, 0);
                grid.cell_size = size(64, 64);
                grid.cell_padding = size(8, 8);
                components.insert(grid);
            }
            Self::Button => {
                gui.size = size(120, 36);
                gui.background_color = [0.23, 0.46, 0.96];
                gui.background_transparency = 0.0;
                gui.border_size_pixel = 0;
                if let Some(text) = gui.text.as_mut() {
                    text.text = "Button".to_owned();
                    text.text_color = [1.0, 1.0, 1.0];
                }
                components.insert(corner(6));
                components.insert(padding(12, 6));
            }
            _ => unreachable!("only GUI recipes reach here"),
        }
        InstanceComponent::GuiObject(gui)
    }

    fn effect(self) -> ParticleComponent {
        let mut emitter = ParticleComponent::for_class(ClassId::ParticleEmitter)
            .expect("a ParticleEmitter has defaults");
        match self {
            Self::Fire => {
                emitter.preset = 1;
                emitter.rate = 30.0;
                emitter.set_size(1.4);
                emitter.set_color(ParticleComponent::FIRE_COLOR);
                emitter.secondary_color = ParticleComponent::FIRE_SECONDARY;
                emitter.heat = 9.0;
            }
            Self::Smoke => {
                emitter.preset = 2;
                emitter.rate = 12.0;
                emitter.set_size(0.28);
                emitter.set_speed(0.28);
                emitter.set_color([1.0; 3]);
                emitter.opacity = 0.5;
                emitter.rise_velocity = 0.28;
            }
            Self::Sparkles => {
                emitter.preset = 3;
                emitter.rate = 16.0;
                emitter.set_size(0.098);
                emitter.set_color(ParticleComponent::SPARKLES_COLOR);
            }
            Self::Dust => {
                emitter.rate = 6.0;
                emitter.set_size(0.08);
                emitter.set_speed(0.15);
                emitter.set_lifetime(6.0);
                emitter.set_color([0.78, 0.71, 0.6]);
                emitter.velocity_spread = 180.0;
                emitter.drag = 1.0;
                emitter.light_influence = 1.0;
            }
            _ => unreachable!("only effect recipes reach here"),
        }
        emitter
    }

    pub fn object(self) -> ObjectComponent {
        let drawn = |source: GeometrySource, size: Vec3| ObjectComponent {
            geometry: Some(Geometry {
                stamp: 0,
                size,
                source,
            }),
            renderable: Some(Renderable::default()),
            collider: Some(Collider::default()),
            body: Some(Box::default()),
            ..ObjectComponent::default()
        };
        let water = |form: WaterForm| Extras {
            water: Some(Water {
                form,
                ..Water::default()
            }),
            ..Extras::default()
        };
        let with = |mut object: ObjectComponent, extras: Extras| {
            object.extras = Some(Box::new(extras));
            object
        };
        let region = |size: Vec3, extras: Extras| {
            with(
                ObjectComponent {
                    geometry: Some(Geometry::block(size)),
                    ..ObjectComponent::default()
                },
                extras,
            )
        };
        let box_collider = |size: Vec3| Collider::primitive(ColliderShape::Box, size);
        match self {
            Self::Mesh => drawn(GeometrySource::Asset(Box::default()), Vec3::ONE),
            Self::Volume => region(
                Vec3::new(16.0, 8.0, 16.0),
                Extras {
                    volume: Some(super::Volume::default()),
                    ..Extras::default()
                },
            ),
            Self::FogVolume => region(
                Vec3::new(6.0, 3.0, 6.0),
                Extras {
                    fog_volume: Some(super::FogVolume::default()),
                    ..Extras::default()
                },
            ),
            Self::ReflectionProbe => region(
                Vec3::new(8.0, 4.0, 8.0),
                Extras {
                    reflection_probe: Some(super::ReflectionProbe::default()),
                    ..Extras::default()
                },
            ),
            Self::LightProbeVolume => region(
                Vec3::new(8.0, 4.0, 8.0),
                Extras {
                    light_probe_volume: Some(super::LightProbeVolume::default()),
                    ..Extras::default()
                },
            ),
            Self::DecalProjector => region(
                Vec3::new(2.0, 1.0, 2.0),
                Extras {
                    decal_projector: Some(super::DecalProjector::default()),
                    ..Extras::default()
                },
            ),
            Self::EntitySpawner => region(
                Vec3::new(20.0, 10.0, 20.0),
                Extras {
                    entity_spawner: Some(super::EntitySpawner::default()),
                    ..Extras::default()
                },
            ),
            Self::Empty
            | Self::Group
            | Self::Card
            | Self::Row
            | Self::Column
            | Self::Grid
            | Self::Button
            | Self::Fire
            | Self::Smoke
            | Self::Sparkles
            | Self::Dust => ObjectComponent::default(),
            Self::InvisibleWall => ObjectComponent {
                collider: Some(box_collider(Vec3::new(4.0, 4.0, 0.5))),
                ..ObjectComponent::default()
            },
            Self::TriggerZone => with(
                ObjectComponent {
                    collider: Some(Collider {
                        sensor: true,
                        ..box_collider(Vec3::splat(4.0))
                    }),
                    ..ObjectComponent::default()
                },
                Extras {
                    trigger: Some(super::Trigger::default()),
                    ..Extras::default()
                },
            ),
            Self::TerrainStamp => with(
                ObjectComponent::default(),
                Extras {
                    terrain_stamp: Some(super::TerrainStamp::default()),
                    ..Extras::default()
                },
            ),
            Self::Lake => with(ObjectComponent::default(), water(WaterForm::Lake)),
            Self::Sea => with(ObjectComponent::default(), water(WaterForm::Sea)),
            Self::River => with(
                ObjectComponent::default(),
                Extras {
                    curve: Some(super::Curve::of(asterune_geometry::Curve::new(
                        asterune_geometry::CurveKind::CatmullRom,
                        false,
                        [
                            Vec3::new(-30.0, 0.0, 0.0),
                            Vec3::new(0.0, -0.3, -8.0),
                            Vec3::new(30.0, -0.6, 0.0),
                        ]
                        .map(asterune_geometry::CurvePoint::at)
                        .to_vec(),
                    ))),
                    ..water(WaterForm::River)
                },
            ),
            Self::WaterVolume => with(
                ObjectComponent {
                    collider: Some(Collider {
                        material: MATERIAL_WATER,
                        ..box_collider(Vec3::new(8.0, 4.0, 8.0))
                    }),
                    ..ObjectComponent::default()
                },
                water(WaterForm::Pool),
            ),
            Self::PhysicsProp => {
                let mut object = drawn(GeometrySource::Primitive(Shape::Block), Vec3::ONE);
                let wood = material("Wood");
                if let Some(look) = object.renderable.as_mut() {
                    look.material = wood;
                    look.color = [0.42, 0.26, 0.13, 1.0];
                }
                if let Some(collider) = object.collider.as_mut() {
                    collider.material = wood;
                }
                object
            }
            Self::MovingPlatform => {
                let mut object = drawn(
                    GeometrySource::Primitive(Shape::Block),
                    Vec3::new(4.0, 0.5, 4.0),
                );
                object.body = Some(Box::new(RigidBody {
                    mode: BodyMode::Kinematic,
                    ..RigidBody::default()
                }));
                object
            }
            Self::Curve => with(
                ObjectComponent::default(),
                Extras {
                    curve: Some(super::Curve::default()),
                    ..Extras::default()
                },
            ),
            Self::Ladder => {
                let mut object = drawn(
                    GeometrySource::Primitive(Shape::Block),
                    Vec3::new(1.0, 4.0, 0.2),
                );
                object.body = None;
                with(
                    object,
                    Extras {
                        climbable: Some(Climbable::default()),
                        ..Extras::default()
                    },
                )
            }
            shaped => {
                let shape = shaped.shape().expect("the other recipes are shapes");
                let mut object = drawn(GeometrySource::Primitive(shape), Vec3::ONE);
                if shape == Shape::Truss {
                    if let Some(geometry) = object.geometry.as_mut() {
                        geometry.size = Vec3::new(0.5, 4.0, 0.5);
                    }
                    object = with(
                        object,
                        Extras {
                            climbable: Some(Climbable::default()),
                            ..Extras::default()
                        },
                    );
                }
                object
            }
        }
    }
}
