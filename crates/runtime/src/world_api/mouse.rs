use super::{EngineEnum, WorldError};
use crate::input::InputRecord;
use crate::world::World;
use crate::world::mouse::{MouseState, look_rotation};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlayerMouse(pub super::PlayerId);

pub struct MouseRef<'w> {
    world: &'w World,
    player: i64,
    mouse: MouseState,
}

impl<'w> MouseRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, player: i64) -> Self {
        Self {
            world,
            player,
            mouse: world.mouse(player),
        }
    }

    fn hit(&self) -> (glam::Vec3, Option<crate::instance::InstanceId>, glam::Vec3) {
        self.world.mouse_hit(self.player, &self.mouse)
    }

    pub fn hit_transform(&self) -> super::Transform {
        let (position, _, _) = self.hit();
        let (_, direction) = self.world.mouse_ray(&self.mouse);
        super::Transform {
            position,
            rotation: look_rotation(direction),
        }
    }
    pub fn origin(&self) -> super::Transform {
        let (origin, direction) = self.world.mouse_ray(&self.mouse);
        super::Transform {
            position: origin,
            rotation: look_rotation(direction),
        }
    }
    pub fn target(&self) -> Option<super::Handle<super::Instance>> {
        let (_, target, _) = self.hit();
        target.map(|id| super::Handle::new(self.world.scene_id(), id))
    }
    pub fn target_surface(&self) -> super::NormalId {
        let (_, _, normal) = self.hit();
        let axes = [
            (super::NormalId::Right, glam::Vec3::X),
            (super::NormalId::Top, glam::Vec3::Y),
            (super::NormalId::Back, glam::Vec3::Z),
            (super::NormalId::Left, glam::Vec3::NEG_X),
            (super::NormalId::Bottom, glam::Vec3::NEG_Y),
            (super::NormalId::Front, glam::Vec3::NEG_Z),
        ];
        axes.into_iter()
            .max_by(|left, right| normal.dot(left.1).total_cmp(&normal.dot(right.1)))
            .map_or(super::NormalId::Front, |(face, _)| face)
    }
    pub fn unit_ray(&self) -> super::Ray {
        let (origin, direction) = self.world.mouse_ray(&self.mouse);
        super::Ray {
            origin,
            direction: direction.normalize_or_zero(),
        }
    }
    pub fn x(&self) -> f32 {
        self.mouse.x
    }
    pub fn y(&self) -> f32 {
        self.mouse.y
    }
    pub fn view_size_x(&self) -> f32 {
        self.mouse.view_x
    }
    pub fn view_size_y(&self) -> f32 {
        self.mouse.view_y
    }
    pub fn icon(&self) -> String {
        self.mouse.icon.clone()
    }
    pub fn target_filter(&self) -> Option<super::Handle<super::Instance>> {
        self.mouse
            .target_filter
            .map(|id| super::Handle::new(self.world.scene_id(), id))
    }
}

pub struct MouseMut<'w> {
    world: &'w mut World,
    player: i64,
}

impl<'w> MouseMut<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w mut World, player: i64) -> Self {
        Self { world, player }
    }
}

#[asterune_macros::api(class = "PlayerMouse", family = "player_mouse.pointer", read = MouseRef)]
impl MouseRef<'_> {
    /// Where the pointer points in the world.
    #[api(property = "Hit", read_only)]
    pub fn hit_property(&self) -> crate::world_api::Transform {
        self.hit_transform()
    }

    /// Where its ray starts.
    #[api(property = "Origin", read_only)]
    pub fn origin_property(&self) -> crate::world_api::Transform {
        self.origin()
    }

    /// What the pointer is over.
    #[api(property = "Target", read_only, ty = "Object?")]
    pub fn target_property(&self) -> Option<crate::world_api::Handle<crate::world_api::Instance>> {
        self.target()
    }

    /// Which face it points at.
    #[api(property = "TargetSurface", read_only, ty = "EnumItem")]
    pub fn target_surface_property(&self) -> crate::world_api::NormalId {
        self.target_surface()
    }

    /// Its ray, one metre long.
    #[api(property = "UnitRay", read_only)]
    pub fn unit_ray_property(&self) -> crate::world_api::Ray {
        self.unit_ray()
    }

    /// The pointer across the window, in GUI pixels.
    #[api(property = "X", read_only)]
    pub fn x_property(&self) -> f32 {
        self.x()
    }

    /// The pointer down the window, in GUI pixels.
    #[api(property = "Y", read_only)]
    pub fn y_property(&self) -> f32 {
        self.y()
    }

    /// The window's width, in GUI pixels.
    #[api(property = "ViewSizeX", read_only)]
    pub fn view_size_x_property(&self) -> f32 {
        self.view_size_x()
    }

    /// The window's height, in GUI pixels.
    #[api(property = "ViewSizeY", read_only)]
    pub fn view_size_y_property(&self) -> f32 {
        self.view_size_y()
    }
}

#[asterune_macros::api(class = "PlayerMouse", family = "player_mouse.settings", read = MouseRef)]
impl MouseMut<'_> {
    /// The pointer's picture (an asset ID; "" the default).
    #[api(property = "Icon", get = icon)]
    pub fn set_icon(&mut self, icon: String) -> Result<(), WorldError> {
        self.world.mouse_mut(self.player).icon = icon;
        Ok(())
    }

    /// An instance (with what is under it) the pointer looks past.
    #[api(property = "TargetFilter", get = target_filter, ty = "Instance?")]
    pub fn set_target_filter(
        &mut self,
        filter: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<(), WorldError> {
        self.world.mouse_mut(self.player).target_filter = filter.map(|handle| handle.id());
        Ok(())
    }
}

fn input_of(record: &InputRecord) -> Option<crate::input::InputEvent> {
    match *record {
        InputRecord::Input { event, .. } => Some(event),
        _ => None,
    }
}

#[asterune_macros::api(class = "PlayerMouse", family = "player_mouse.signals", read = MouseRef)]
impl MouseRef<'_> {
    /// The left button went down.
    #[api(event = "Button1Down")]
    pub fn button1_down(event: &crate::input::InputRecord) -> Option<()> {
        input_of(event)
            .filter(|e| e.input_type == 0 && e.state == 0)
            .map(drop)
    }

    /// The left button came up.
    #[api(event = "Button1Up")]
    pub fn button1_up(event: &crate::input::InputRecord) -> Option<()> {
        input_of(event)
            .filter(|e| e.input_type == 0 && e.state == 2)
            .map(drop)
    }

    /// The right button went down.
    #[api(event = "Button2Down")]
    pub fn button2_down(event: &crate::input::InputRecord) -> Option<()> {
        input_of(event)
            .filter(|e| e.input_type == 1 && e.state == 0)
            .map(drop)
    }

    /// The right button came up.
    #[api(event = "Button2Up")]
    pub fn button2_up(event: &crate::input::InputRecord) -> Option<()> {
        input_of(event)
            .filter(|e| e.input_type == 1 && e.state == 2)
            .map(drop)
    }

    /// The wheel turned away from the player.
    #[api(event = "WheelForward")]
    pub fn wheel_forward(event: &crate::input::InputRecord) -> Option<()> {
        input_of(event)
            .filter(|e| e.input_type == 3 && e.position.z > 0.0)
            .map(drop)
    }

    /// The wheel turned toward the player.
    #[api(event = "WheelBackward")]
    pub fn wheel_backward(event: &crate::input::InputRecord) -> Option<()> {
        input_of(event)
            .filter(|e| e.input_type == 3 && e.position.z <= 0.0)
            .map(drop)
    }

    /// A key went down: its name, in lower case.
    #[api(event = "KeyDown", args = "key", arg_types = "string")]
    pub fn key_down(event: &crate::input::InputRecord) -> Option<(String,)> {
        input_of(event)
            .filter(|e| e.input_type == 8 && e.state == 0)
            .map(|e| (key_name(e.key_code),))
    }

    /// A key came up: its name, in lower case.
    #[api(event = "KeyUp", args = "key", arg_types = "string")]
    pub fn key_up(event: &crate::input::InputRecord) -> Option<(String,)> {
        input_of(event)
            .filter(|e| e.input_type == 8 && e.state == 2)
            .map(|e| (key_name(e.key_code),))
    }

    /// The pointer moved.
    #[api(event = "Move")]
    pub fn moved(event: &crate::input::InputRecord) -> Option<()> {
        match *event {
            InputRecord::MouseMoved { .. } => Some(()),
            InputRecord::Input { event, .. } if event.input_type == 4 => Some(()),
            _ => None,
        }
    }

    /// The pointer rested (nothing records resting yet: it never fires).
    #[api(event = "Idle")]
    pub fn idle(event: &crate::input::InputRecord) -> Option<()> {
        let _ = event;
        None
    }
}

fn key_name(key_code: u32) -> String {
    crate::world_api::KeyCode::from_value(key_code)
        .map(|key| {
            crate::enums::KEY_CODES
                .iter()
                .find(|(_, value)| *value == key.0)
                .map(|(name, _)| name.to_lowercase())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

impl<'w> super::WorldRead<'w> {
    pub fn mouse(&self, player: super::PlayerId) -> MouseRef<'w> {
        MouseRef::of(self.world, player.0)
    }
}

impl super::WorldEdit<'_> {
    pub fn mouse_mut(&mut self, player: super::PlayerId) -> MouseMut<'_> {
        MouseMut::of(self.world, player.0)
    }
}
