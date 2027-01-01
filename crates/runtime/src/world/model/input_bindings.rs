use crate::input_actions::{Cursor, InputAssets, InputBindings, LocalSeat, Seat};
use crate::world::model::World;

impl World {
    pub fn input_bindings(&self) -> &InputBindings {
        &self.input_bindings
    }

    pub fn set_input_assets(&mut self, assets: InputAssets) {
        let mut all = InputAssets::engine();
        all.merge(assets);
        for problem in all.problems() {
            tracing::warn!("input: {problem}");
        }
        for seat in &mut self.local_seats {
            seat.bindings.set_assets(all.clone());
        }
        self.input_bindings.set_assets(all);
    }

    pub fn add_input_context(&mut self, name: &str) -> bool {
        self.set_player_input_context(None, name, true)
    }

    pub fn remove_input_context(&mut self, name: &str) -> bool {
        self.input_bindings.remove_context(name)
    }

    pub fn rebind_input(
        &mut self,
        binding: &str,
        source: crate::input_actions::InputSource,
    ) -> Result<(), String> {
        self.input_bindings.rebind(binding, source)?;
        self.save_user_bindings();
        Ok(())
    }

    pub fn reset_input_bindings(&mut self, binding: Option<&str>) {
        self.input_bindings.reset_bindings(binding);
        self.save_user_bindings();
    }

    fn save_user_bindings(&mut self) {
        let text = crate::input_actions::user_bindings_to_json(self.input_bindings.user_bindings());
        self.request_core_setting(crate::session::CoreSettingRequest {
            name: crate::input_actions::USER_BINDINGS_SETTING.to_owned(),
            value: crate::session::CoreSettingValue::Text(text),
        });
    }

    pub(crate) fn read_user_bindings(&mut self, settings: &serde_json::Value) {
        let user = settings
            .get(crate::input_actions::USER_BINDINGS_SETTING)
            .and_then(serde_json::Value::as_str)
            .map(crate::input_actions::user_bindings_from_json)
            .unwrap_or_default();
        for seat in &mut self.local_seats {
            seat.bindings.set_user_bindings(user.clone());
        }
        self.input_bindings.set_user_bindings(user);
    }

    pub fn input_device(&self) -> crate::input_actions::Device {
        use crate::input_actions::Device;
        match self.input.preferred() {
            crate::enums::PREFERRED_INPUT_GAMEPAD => Device::Gamepad,
            crate::enums::PREFERRED_INPUT_VR => Device::Vr,
            crate::enums::PREFERRED_INPUT_TOUCH => Device::Touch,
            _ => Device::KeyboardMouse,
        }
    }

    pub fn set_touch_input(&mut self, context: &str, mapping: usize, value: glam::Vec3) {
        self.input_bindings.set_touch_value(context, mapping, value);
    }

    pub fn pad_family(&self) -> crate::input_actions::PadFamily {
        self.input
            .gamepads()
            .connected()
            .next()
            .map_or(crate::input_actions::PadFamily::Xbox, |(_, name)| {
                crate::input_actions::PadFamily::of_name(name)
            })
    }

    pub fn input_glyph(&self, action: &str) -> Option<crate::input_actions::Glyph> {
        self.input_bindings
            .glyph(action, self.input_device(), self.pad_family())
    }

    pub fn key_glyph(&self, key_code: u32) -> crate::input_actions::Glyph {
        use crate::input_actions::InputSource;
        let source = if key_code >= 1000 {
            InputSource::GamepadButton(key_code)
        } else {
            InputSource::Key(key_code)
        };
        crate::input_actions::glyph(source, self.pad_family())
    }

    pub fn rumble(&mut self, rumble: crate::input_actions::Rumble) {
        let finite = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let low = finite(rumble.low);
        let high = finite(rumble.high);
        let duration = if rumble.duration.is_finite() {
            rumble.duration.clamp(0.0, 10.0)
        } else {
            0.0
        };
        let pad = self
            .input
            .gamepads()
            .connected()
            .next()
            .map_or(0, |(pad, _)| pad);
        self.input
            .gamepads_mut()
            .vibrate(crate::input::GamepadVibration {
                gamepad: pad,
                strong: low,
                weak: high,
                duration,
            });
        let vr = self.vr_mut();
        if vr.enabled {
            let hands: &[usize] = match rumble.hand {
                Some(0) => &[0],
                Some(_) => &[1],
                None => &[0, 1],
            };
            for &hand in hands {
                vr.request(if duration <= 0.0 || low.max(high) <= 0.0 {
                    crate::vr::VrRequest::StopVibration { hand }
                } else {
                    crate::vr::VrRequest::Vibrate {
                        hand,
                        amplitude: low.max(high),
                        seconds: duration,
                        frequency: 0.0,
                    }
                });
            }
        }
    }

    pub fn set_networked(&mut self, networked: bool) {
        self.networked = networked;
    }

    pub fn set_serving(&mut self, serving: bool) {
        self.serving = serving;
    }

    pub fn add_local_player(&mut self, pad: u8, name: Option<&str>) -> Result<i64, String> {
        if self.data_model.context() == crate::datamodel::RuntimeContext::Server || self.networked {
            return Err("local players join a game played on this machine, not a server's".into());
        }
        if pad == 0 || pad >= crate::input::MAX_GAMEPADS {
            return Err(
                "a local player plays with Gamepad2 to Gamepad8 (Gamepad1 is the first player's)"
                    .into(),
            );
        }
        if self
            .local_seats
            .iter()
            .any(|seat| seat.bindings.seat().pad == pad)
        {
            return Err(format!("Gamepad{} already has a player", pad + 1));
        }
        let id = self
            .data_model
            .player_instances()
            .map(|(id, _)| id)
            .chain(self.local_player_id())
            .max()
            .unwrap_or(0)
            + 1;
        let name = name.map_or_else(
            || format!("Player{}", self.local_seats.len() + 2),
            str::to_owned,
        );
        self.data_model.on_player_join(id, &name);
        let mut bindings = InputBindings::default();
        bindings.set_seat(Seat::pad(pad));
        bindings.set_assets(self.input_bindings.assets_as_declared().clone());
        bindings.set_user_bindings(self.input_bindings.user_bindings().clone());
        self.local_seats.push(LocalSeat {
            player_id: id,
            bindings,
            actions: Default::default(),
        });
        self.refresh_primary_seat();
        let start = self
            .current_camera()
            .and_then(|camera| match &self.node(camera)?.component {
                crate::instance::InstanceComponent::Camera(camera) => Some(camera.clone()),
                _ => None,
            });
        let camera = self.instances_mut().allocate(
            crate::instance::ClassId::Camera,
            format!("{name}Camera"),
            crate::instance::InstanceComponent::Camera(start.unwrap_or_default()),
        );
        let root = self.world_root_id();
        let _ = self.instances_mut().set_parent(camera, Some(root));
        if let Some(node) = self.instances_mut().get_mut(camera) {
            node.archivable = false;
        }
        self.set_player_camera(id, Some(camera));
        self.note_player_joined(id);
        Ok(id)
    }

    pub fn remove_local_player(&mut self, player_id: i64) -> bool {
        let Some(at) = self
            .local_seats
            .iter()
            .position(|seat| seat.player_id == player_id)
        else {
            return false;
        };
        self.local_seats.remove(at);
        self.refresh_primary_seat();
        if let Some(camera) = self.player_camera(player_id) {
            let _ = self.instances_mut().destroy(camera);
        }
        self.set_player_camera(player_id, None);
        self.note_player_leaving(player_id);
        self.data_model.on_player_removing(player_id);
        true
    }

    pub fn local_players(&self) -> Vec<i64> {
        self.local_player_id()
            .into_iter()
            .chain(self.local_seats.iter().map(|seat| seat.player_id))
            .collect()
    }

    pub fn local_player_pad(&self, player_id: i64) -> Option<u8> {
        self.local_seats
            .iter()
            .find(|seat| seat.player_id == player_id)
            .map(|seat| seat.bindings.seat().pad)
    }

    pub fn player_action(&self, player: i64, name: &str) -> Option<&crate::input::ActionState> {
        match self
            .local_seats
            .iter()
            .find(|seat| seat.player_id == player)
        {
            Some(seat) => seat.actions.get(name),
            None => self.input.action(name),
        }
    }

    pub fn player_actions(&self, player: Option<i64>) -> &crate::input::ActionStates {
        match player.and_then(|player| {
            self.local_seats
                .iter()
                .find(|seat| seat.player_id == player)
        }) {
            Some(seat) => &seat.actions,
            None => self.input.actions(),
        }
    }

    pub fn player_input_bindings(&self, player: Option<i64>) -> &InputBindings {
        match player.and_then(|player| {
            self.local_seats
                .iter()
                .find(|seat| seat.player_id == player)
        }) {
            Some(seat) => &seat.bindings,
            None => &self.input_bindings,
        }
    }

    pub fn set_player_input_context(&mut self, player: Option<i64>, name: &str, on: bool) -> bool {
        let vr = self.vr.enabled.then_some(&self.vr.frame);
        let (bindings, vr) = match player.and_then(|player| {
            self.local_seats
                .iter_mut()
                .find(|seat| seat.player_id == player)
        }) {
            Some(seat) => (&mut seat.bindings, None),
            None => (&mut self.input_bindings, vr),
        };
        if on {
            bindings.add_context(name, &self.input, vr)
        } else {
            bindings.remove_context(name)
        }
    }

    fn refresh_primary_seat(&mut self) {
        let mut seat = self.input_bindings.seat();
        seat.any_pad = self.local_seats.is_empty();
        self.input_bindings.set_seat(seat);
    }

    pub fn note_device_join(&mut self, event: &crate::input::InputEvent) -> Option<u8> {
        if !crate::input::is_gamepad(event.input_type) || event.state != 0 {
            return None;
        }
        let pad = (event.input_type - crate::enums::USER_INPUT_TYPE_GAMEPAD1) as u8;
        if pad == 0
            || self
                .local_seats
                .iter()
                .any(|seat| seat.bindings.seat().pad == pad)
        {
            return None;
        }
        self.input
            .record(crate::input::InputRecord::DeviceJoined { gamepad: pad });
        Some(pad)
    }

    pub fn settle_input_actions(&mut self, dt: f32) {
        let frame = self.input_frame;
        if self.input_actions_settled == Some(frame) {
            return;
        }
        self.input_actions_settled = Some(frame);
        self.settle_control();
        if self.input_bindings.assets().actions.is_empty() {
            return;
        }
        let mut bindings = std::mem::take(&mut self.input_bindings);
        let settings = &self.project_settings;
        let look = crate::input_actions::LookSettings {
            sensitivity: (settings.get(crate::project_settings::CONTROLS_SENSITIVITY) * 2.0)
                .clamp(0.1, 8.0),
            invert_y: settings.get(crate::project_settings::CONTROLS_INVERT_Y),
        };
        bindings.set_look(look);
        let from = self.input.actions().events().end();
        let frame = self.vr.enabled.then_some(&self.vr.frame);
        bindings.step_with(&mut self.input, frame, dt);
        for seat in &mut self.local_seats {
            seat.actions.begin_frame();
            seat.bindings.set_look(look);
            seat.bindings
                .step_into(&self.input, &mut seat.actions, None, dt);
        }
        let commands: Vec<super::gui_service::UiCommand> = self
            .input
            .actions()
            .events()
            .since(from)
            .filter(|event| event.kind == crate::input::ActionEventKind::Triggered)
            .filter_map(|event| {
                use super::gui_service::UiCommand;
                use crate::gui::focus::Direction;
                Some(match event.action.as_str() {
                    "UI:Left" => UiCommand::Move(Direction::Left),
                    "UI:Right" => UiCommand::Move(Direction::Right),
                    "UI:Up" => UiCommand::Move(Direction::Up),
                    "UI:Down" => UiCommand::Move(Direction::Down),
                    "UI:Accept" => UiCommand::Accept,
                    _ => return None,
                })
            })
            .collect();
        self.ui_commands.extend(commands);
        if let Some(cursor) = bindings.cursor_change() {
            let mouse = self.input.mouse_mut();
            match cursor.unwrap_or(Cursor::Free) {
                Cursor::Free => {
                    mouse.behavior = crate::enums::MOUSE_BEHAVIOR_DEFAULT;
                    mouse.icon_enabled = true;
                }
                Cursor::Hidden => {
                    mouse.behavior = crate::enums::MOUSE_BEHAVIOR_DEFAULT;
                    mouse.icon_enabled = false;
                }
                Cursor::Locked => {
                    mouse.behavior = crate::enums::MOUSE_BEHAVIOR_LOCK_CENTER;
                    mouse.icon_enabled = false;
                }
            }
        }
        self.input_bindings = bindings;
    }
}

#[cfg(test)]
mod tests {
    use crate::input_actions::Rumble;
    use crate::vr::VrRequest;
    use crate::world::World;

    #[test]
    fn vr_controllers_feed_actions() {
        use crate::input_actions::{ActionKind, InputAssets};
        let mut world = World::new();
        world.set_input_assets(
            InputAssets::from_json(
                r#"{ "actions": { "Fire": { "type": "Axis1" }, "Menu": { "type": "Button" },
                                  "Hand": { "type": "Pose" }, "Look": { "type": "Pose" } },
                     "contexts": { "VR": { "default": true, "mappings": [
                         { "action": "Fire", "input": "VR.RightTrigger" },
                         { "action": "Menu", "input": "VR.LeftMenu" },
                         { "action": "Hand", "input": "VR.RightPose" },
                         { "action": "Look", "input": "VR.Head" } ] } } }"#,
                None,
                "t",
            )
            .unwrap(),
        );
        assert_eq!(
            world.input_bindings().assets().actions["Hand"].kind,
            ActionKind::Pose
        );
        let turned = glam::Quat::from_rotation_y(1.0);
        {
            let vr = world.vr_mut();
            vr.enabled = true;
            vr.frame.head = Some((glam::Vec3::new(0.0, 1.6, 0.0), glam::Quat::IDENTITY));
            let right = &mut vr.frame.hands[1];
            right.connected = true;
            right.trigger = 0.8;
            right.grip = Some((glam::Vec3::new(0.3, 1.2, -0.2), turned));
            let left = &mut vr.frame.hands[0];
            left.connected = true;
            left.pressed = crate::vr::VrButton::Menu.bit();
        }
        world.begin_frame_events();
        world.settle_input_actions(1.0 / 60.0);
        let input = world.input();
        assert!((input.action("Fire").unwrap().value.axis1() - 0.8).abs() < 1e-6);
        assert!(input.action("Menu").unwrap().held());
        let (position, rotation) = input.action("Hand").unwrap().value.pose();
        assert_eq!(
            (position, rotation),
            (glam::Vec3::new(0.3, 1.2, -0.2), turned)
        );
        assert_eq!(input.action("Look").unwrap().value.vector3().y, 1.6);
        world.vr_mut().enabled = false;
        world.begin_frame_events();
        world.settle_input_actions(1.0 / 60.0);
        assert!(
            !world.input().action("Menu").unwrap().held(),
            "no session, no controllers"
        );
    }

    #[test]
    fn local_player_creation_respects_world_role() {
        use crate::datamodel::RuntimeContext;
        let mut server = World::new_with_context(RuntimeContext::Server);
        assert!(server.add_local_player(1, None).is_err());
        let mut client = World::new_with_context(RuntimeContext::Client);
        client.set_local_player_id(Some(1));
        client.set_networked(true);
        assert!(client.add_local_player(1, None).is_err());
        client.set_networked(false);
        assert!(
            client.add_local_player(0, None).is_err(),
            "Gamepad1 is the first player's"
        );
        let two = client.add_local_player(1, Some("Two")).unwrap();
        assert!(client.add_local_player(1, None).is_err());
        assert_eq!(client.local_players(), [1, two]);
        assert!(client.data_model.player_instance(two).is_some());
        assert!(client.remove_local_player(two) && !client.remove_local_player(two));
        assert!(client.data_model.player_instance(two).is_none());
        assert_eq!(client.local_players(), [1]);
    }

    #[test]
    fn rumble_reaches_pad_and_hands() {
        let mut world = World::new();
        world.input_mut().gamepad_connected(2, "Pad");
        world.vr_mut().enabled = true;
        world.rumble(Rumble {
            low: 0.6,
            high: 0.2,
            duration: 0.25,
            hand: None,
        });
        let pads = world.input_mut().take_vibrations();
        assert_eq!(pads.len(), 1);
        assert_eq!(
            (
                pads[0].gamepad,
                pads[0].strong,
                pads[0].weak,
                pads[0].duration
            ),
            (2, 0.6, 0.2, 0.25)
        );
        let hands: Vec<usize> = world
            .take_vr_requests()
            .into_iter()
            .filter_map(|request| match request {
                VrRequest::Vibrate {
                    hand,
                    amplitude: 0.6,
                    ..
                } => Some(hand),
                _ => None,
            })
            .collect();
        assert_eq!(hands, [0, 1]);
        world.rumble(Rumble {
            low: 1.0,
            hand: Some(1),
            ..Rumble::default()
        });
        let hands: Vec<usize> = world
            .take_vr_requests()
            .into_iter()
            .filter_map(|request| match request {
                VrRequest::Vibrate { hand, .. } => Some(hand),
                _ => None,
            })
            .collect();
        assert_eq!(hands, [1]);
    }
}
