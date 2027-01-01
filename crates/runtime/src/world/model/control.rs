use glam::Vec3;

use crate::instance::InstanceId;

use crate::world::model::World;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ControlIntent {
    pub direction: Vec3,
    pub camera_relative: bool,
    pub jump: bool,
}

impl Default for ControlIntent {
    fn default() -> Self {
        Self {
            direction: Vec3::ZERO,
            camera_relative: true,
            jump: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlError {
    NotFinite,
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the direction must be finite")
    }
}

impl std::error::Error for ControlError {}

impl World {
    pub(crate) fn has_local_player(&self) -> bool {
        self.local_player.is_some()
    }

    pub fn local_player_id(&self) -> Option<i64> {
        self.local_player
    }

    pub fn set_local_player_id(&mut self, player_id: Option<i64>) {
        self.local_player = player_id;
    }

    pub fn control_intent(&self) -> ControlIntent {
        self.control_intent
    }

    pub fn default_controls_enabled(&self) -> bool {
        self.default_controls_enabled
    }

    pub fn set_default_controls_enabled(&mut self, enabled: bool) {
        if std::mem::replace(&mut self.default_controls_enabled, enabled) && !enabled {
            self.clear_control_intent();
        }
    }

    pub fn move_character(
        &mut self,
        direction: Vec3,
        camera_relative: bool,
    ) -> Result<(), ControlError> {
        if !direction.is_finite() {
            return Err(ControlError::NotFinite);
        }
        self.control_intent.direction =
            Vec3::new(direction.x, 0.0, direction.z).clamp_length_max(1.0);
        self.control_intent.camera_relative = camera_relative;
        let intent = self.control_intent;
        if let Some(component) = self
            .controlled_movement()
            .and_then(|id| self.controller_mut(id))
        {
            component.input.direction = intent.direction;
            component.input.camera_relative = intent.camera_relative;
        }
        Ok(())
    }

    pub fn move_local_player(
        &mut self,
        player: i64,
        direction: Vec3,
        camera_relative: bool,
    ) -> Result<(), ControlError> {
        if self.local_player_id() == Some(player) {
            return self.move_character(direction, camera_relative);
        }
        if !direction.is_finite() {
            return Err(ControlError::NotFinite);
        }
        let direction = Vec3::new(direction.x, 0.0, direction.z).clamp_length_max(1.0);
        let yaw = self
            .player_camera(player)
            .and_then(|camera| self.camera_yaw_of(camera));
        if let Some(component) = self
            .local_player_movement(player)
            .and_then(|id| self.controller_mut(id))
        {
            component.input.direction = direction;
            component.input.camera_relative = camera_relative;
            component.input.camera_yaw = if camera_relative { yaw } else { None };
        }
        Ok(())
    }

    pub fn set_local_player_jump(&mut self, player: i64, jump: bool) {
        if self.local_player_id() == Some(player) {
            self.set_jump(jump);
        } else if let Some(component) = self
            .local_player_movement(player)
            .and_then(|id| self.controller_mut(id))
        {
            component.input.jump = jump;
        }
    }

    fn local_player_movement(&self, player: i64) -> Option<InstanceId> {
        if !self.local_players().contains(&player) {
            return None;
        }
        self.controlled_by(player)
            .and_then(|object| self.movement_in(object))
    }

    pub fn set_jump(&mut self, jump: bool) {
        self.control_intent.jump = jump;
        if let Some(component) = self
            .controlled_movement()
            .and_then(|id| self.controller_mut(id))
        {
            component.input.jump = jump;
        }
    }

    pub fn controlled_movement(&self) -> Option<InstanceId> {
        self.movement_of(self.local_player_id()?)
    }

    pub fn clear_control_intent(&mut self) {
        self.control_intent = ControlIntent::default();
        if let Some(component) = self
            .controlled_movement()
            .and_then(|id| self.controller_mut(id))
        {
            component.input.direction = Vec3::ZERO;
            component.input.jump = false;
        }
    }
}

#[cfg(test)]
mod release_tests {
    use glam::Vec3;

    use crate::instance::object::{BuiltinComponent, ComponentKind};
    use crate::world::World;
    use crate::world_api::Object;

    fn held(world: &World, object: crate::instance::InstanceId) -> (Vec3, bool) {
        let movement = world.movement_in(object).expect("a Movement");
        let input = world.controller(movement).unwrap().input;
        (input.direction, input.jump)
    }

    fn walking() -> (World, crate::instance::InstanceId) {
        let mut world = World::new();
        let body = world
            .add_player_with_body(1, "Walker", Vec3::ZERO)
            .expect("a body");
        world.set_local_player_id(Some(1));
        world.move_character(Vec3::X, false).unwrap();
        world.set_jump(true);
        assert_eq!(held(&world, body), (Vec3::X, true));
        (world, body)
    }

    #[test]
    fn disabling_controls_releases_body() {
        let (mut world, body) = walking();
        world.set_default_controls_enabled(false);
        assert_eq!(held(&world, body), (Vec3::ZERO, false));
    }

    #[test]
    fn released_body_stops_moving() {
        let (mut world, body) = walking();
        let car = world.spawn(Object::block().at(Vec3::new(5.0, 1.0, 0.0)));
        world
            .add_builtin(car, BuiltinComponent::default_of(ComponentKind::Movement))
            .unwrap();
        world.control(1, Some(car)).unwrap();
        assert_eq!(held(&world, body), (Vec3::ZERO, false));
    }

    #[test]
    fn player_departure_releases_controlled_object() {
        let mut world = World::new();
        world.set_serving(true);
        world.add_player(1, "Driver");
        let car = world.spawn(Object::block().at(Vec3::new(5.0, 1.0, 0.0)));
        world
            .add_builtin(car, BuiltinComponent::default_of(ComponentKind::Movement))
            .unwrap();
        world.control(1, Some(car)).unwrap();
        let movement = world.movement_in(car).unwrap();
        assert!(world.is_predicted_movement(movement));
        world.remove_player(1);
        assert!(world.node(car).is_some(), "the car stays");
        assert!(
            !world.is_predicted_movement(movement),
            "and is the server's to step"
        );
    }
}
