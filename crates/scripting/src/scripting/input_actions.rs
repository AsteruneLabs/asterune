use mlua::{FromLua, Lua, UserData, UserDataFields, UserDataMethods, Value};

use crate::input::{ActionEventKind, ActionValue};
use crate::input_actions::ActionKind;
use crate::instance::ClassId;
use crate::scripting::context::Ctx;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};

pub(crate) struct LuaInputAction {
    pub(crate) ctx: Ctx,
    pub(crate) name: String,
    pub(crate) kind: ActionKind,
    pub(crate) player: Option<i64>,
}

fn player_arg(player: Option<mlua::AnyUserData>) -> mlua::Result<Option<i64>> {
    player
        .map(|data| {
            data.borrow::<crate::scripting::characters::player::LuaPlayer>()
                .map(|player| player.id())
                .map_err(|_| mlua::Error::runtime("expects a Player"))
        })
        .transpose()
}

fn event_kind(name: &str) -> Option<ActionEventKind> {
    Some(match name {
        "Started" => ActionEventKind::Started,
        "Ongoing" => ActionEventKind::Ongoing,
        "Triggered" => ActionEventKind::Triggered,
        "Completed" => ActionEventKind::Completed,
        "Canceled" => ActionEventKind::Canceled,
        _ => return None,
    })
}

pub(crate) fn value_to_lua(lua: &Lua, kind: ActionKind, value: ActionValue) -> mlua::Result<Value> {
    Ok(match kind {
        ActionKind::Button => Value::Boolean(value.button()),
        ActionKind::Axis1 => Value::Number(f64::from(value.axis1())),
        ActionKind::Vector2 => {
            let v = value.vector2();
            Value::UserData(lua.create_userdata(crate::scripting::values::dimensions::LuaVec2(v))?)
        }
        ActionKind::Vector3 => {
            let v = value.vector3();
            Value::Vector(mlua::Vector::new(v.x, v.y, v.z))
        }
        ActionKind::Pose => {
            let (position, rotation) = value.pose();
            Value::UserData(lua.create_userdata(
                crate::scripting::values::transform::LuaTransform {
                    position,
                    rotation,
                    ..crate::scripting::values::transform::LuaTransform::IDENTITY
                },
            )?)
        }
    })
}

fn hub_of(ctx: &Ctx, player: Option<i64>, action: &str, kind: ActionEventKind) -> Hub {
    ctx.action_hubs
        .borrow_mut()
        .entry((player, action.to_owned(), kind))
        .or_insert_with(new_hub)
        .clone()
}

impl LuaInputAction {
    fn state(&self) -> crate::input::ActionState {
        self.ctx
            .world
            .borrow()
            .player_actions(self.player)
            .get(&self.name)
            .copied()
            .unwrap_or_default()
    }
}

impl UserData for LuaInputAction {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "InputAction");
        fields.add_field_method_get("Name", |_, this| Ok(this.name.clone()));
        fields.add_field_method_get("Kind", |_, this| Ok(this.kind.key()));
        fields.add_field_method_get("Value", |lua, this| {
            value_to_lua(lua, this.kind, this.state().value)
        });
        fields.add_field_method_get("Held", |_, this| Ok(this.state().held()));
        fields.add_field_method_get("ElapsedTime", |_, this| Ok(this.state().elapsed));
        for name in ["Started", "Ongoing", "Triggered", "Completed", "Canceled"] {
            fields.add_field_method_get(name, move |_, this| {
                let kind = event_kind(name).expect("an event name");
                Ok(LuaSignal {
                    hub: hub_of(&this.ctx, this.player, &this.name, kind),
                })
            });
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(mlua::MetaMethod::ToString, |_, this, ()| {
            Ok(format!("InputAction {}", this.name))
        });
    }
}

pub(crate) fn add_input_action_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    methods.add_method(
        "GetAction",
        |_, this, (name, player): (String, Option<mlua::AnyUserData>)| {
            this.only(ClassId::Input, "GetAction")?;
            let player = player_arg(player)?;
            let kind = this
                .ctx
                .world
                .borrow()
                .input_bindings()
                .assets()
                .actions
                .get(&name)
                .map(|action| action.kind)
                .ok_or_else(|| {
                    mlua::Error::runtime(format!("the game has no input action '{name}'"))
                })?;
            Ok(LuaInputAction {
                ctx: this.ctx.clone(),
                name,
                kind,
                player,
            })
        },
    );
    methods.add_method(
        "AddContext",
        |_, this, (name, player): (String, Option<mlua::AnyUserData>)| {
            this.only(ClassId::Input, "AddContext")?;
            let player = player_arg(player)?;
            Ok(this
                .ctx
                .world
                .borrow_mut()
                .set_player_input_context(player, &name, true))
        },
    );
    methods.add_method(
        "RemoveContext",
        |_, this, (name, player): (String, Option<mlua::AnyUserData>)| {
            this.only(ClassId::Input, "RemoveContext")?;
            let player = player_arg(player)?;
            Ok(this
                .ctx
                .world
                .borrow_mut()
                .set_player_input_context(player, &name, false))
        },
    );
    methods.add_method("Rebind", |_, this, (binding, input): (String, String)| {
        this.only(ClassId::Input, "Rebind")?;
        let source = crate::input_actions::InputSource::parse(&input).ok_or_else(|| {
            mlua::Error::runtime(format!(
                "Rebind: '{input}' is not an input (Key.F, Mouse.Left, Gamepad.ButtonY…)"
            ))
        })?;
        this.ctx
            .world
            .borrow_mut()
            .rebind_input(&binding, source)
            .map_err(|problem| mlua::Error::runtime(format!("Rebind: {problem}")))
    });
    methods.add_method("ResetBindings", |_, this, binding: Option<String>| {
        this.only(ClassId::Input, "ResetBindings")?;
        this.ctx
            .world
            .borrow_mut()
            .reset_input_bindings(binding.as_deref());
        Ok(())
    });
    methods.add_method("GetBindings", |lua, this, ()| {
        this.only(ClassId::Input, "GetBindings")?;
        let (slots, family) = {
            let world = this.ctx.world.borrow();
            let read = crate::world_api::WorldRead::new(&world);
            (read.input_bindings(), read.pad_family())
        };
        let list = lua.create_table()?;
        for slot in slots {
            let row = lua.create_table()?;
            row.set("Binding", slot.binding)?;
            row.set("Action", slot.action)?;
            row.set(
                "Device",
                match slot.device {
                    crate::input_actions::Device::KeyboardMouse => "KeyboardMouse",
                    crate::input_actions::Device::Gamepad => "Gamepad",
                    crate::input_actions::Device::Vr => "VR",
                    crate::input_actions::Device::Touch => "Touch",
                },
            )?;
            row.set("Input", slot.source.name())?;
            row.set(
                "Text",
                crate::input_actions::glyph(slot.source, family).text,
            )?;
            row.set("Default", slot.default.name())?;
            row.set(
                "DefaultText",
                crate::input_actions::glyph(slot.default, family).text,
            )?;
            list.push(row)?;
        }
        Ok(list)
    });
    methods.add_method("GetGlyph", |lua, this, input: Value| {
        this.only(ClassId::Input, "GetGlyph")?;
        let world = this.ctx.world.borrow();
        let glyph = if let Value::UserData(key) = &input {
            let key = key
                .borrow::<crate::scripting::values::identity::LuaEnumItem>()
                .ok()
                .filter(|item| item.enum_type == "KeyCode")
                .ok_or_else(|| {
                    mlua::Error::runtime("GetGlyph expects an action's name or an Enum.KeyCode")
                })?;
            Some(world.key_glyph(key.value))
        } else {
            world.input_glyph(&String::from_lua(input, lua)?)
        };
        let Some(glyph) = glyph else {
            return Ok(Value::Nil);
        };
        let row = lua.create_table()?;
        row.set("Text", glyph.text)?;
        row.set("Image", glyph.image)?;
        Ok(Value::Table(row))
    });
    methods.add_method("Rumble", |_, this, options: Option<mlua::Table>| {
        this.only(ClassId::Input, "Rumble")?;
        let mut rumble = crate::input_actions::Rumble::default();
        if let Some(options) = options {
            rumble.low = options.get::<Option<f32>>("Low")?.unwrap_or(0.0);
            rumble.high = options.get::<Option<f32>>("High")?.unwrap_or(rumble.low);
            rumble.duration = options
                .get::<Option<f32>>("Duration")?
                .unwrap_or(rumble.duration);
            rumble.hand = match options.get::<Option<String>>("Hand")?.as_deref() {
                None => None,
                Some("Left") => Some(0),
                Some("Right") => Some(1),
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "Rumble: Hand is \"Left\" or \"Right\", not '{other}'"
                    )));
                }
            };
        }
        this.ctx.world.borrow_mut().rumble(rumble);
        Ok(())
    });
    methods.add_method(
        "GetActiveContexts",
        |_, this, player: Option<mlua::AnyUserData>| {
            this.only(ClassId::Input, "GetActiveContexts")?;
            let player = player_arg(player)?;
            Ok(this
                .ctx
                .world
                .borrow()
                .player_input_bindings(player)
                .active_contexts()
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>())
        },
    );
}

pub(crate) fn add_local_player_methods<
    M: UserDataMethods<crate::scripting::services::players::LuaPlayers>,
>(
    methods: &mut M,
) {
    methods.add_method("AddLocal", |lua, this, options: Option<mlua::Table>| {
        let refuse = || {
            mlua::Error::runtime("AddLocal: Device is an Enum.UserInputType.Gamepad2 to Gamepad8")
        };
        let (device, name) = match &options {
            Some(options) => (
                options.get::<Value>("Device")?,
                options.get::<Option<String>>("Name")?,
            ),
            None => (Value::Nil, None),
        };
        let device: u32 = match device {
            Value::UserData(data) => data
                .borrow::<crate::scripting::values::identity::LuaEnumItem>()
                .map(|item| item.value)
                .map_err(|_| refuse())?,
            _ => return Err(refuse()),
        };
        let first = crate::enums::USER_INPUT_TYPE_GAMEPAD1;
        if !(first..first + u32::from(crate::input::MAX_GAMEPADS)).contains(&device) {
            return Err(refuse());
        }
        let id = this
            .ctx
            .world
            .borrow_mut()
            .add_local_player((device - first) as u8, name.as_deref())
            .map_err(|problem| mlua::Error::runtime(format!("AddLocal: {problem}")))?;
        let instance = this.ctx.world.borrow().data_model.player_instance(id);
        match instance {
            Some(instance) => {
                crate::scripting::instances::tree::instance_value(lua, &this.ctx, instance)
            }
            None => Ok(Value::Nil),
        }
    });
    methods.add_method("RemoveLocal", |_, this, player: mlua::AnyUserData| {
        let player = player_arg(Some(player))?.expect("a player");
        Ok(this.ctx.world.borrow_mut().remove_local_player(player))
    });
    methods.add_method("GetLocalPlayers", |lua, this, ()| {
        let instances: Vec<_> = {
            let world = this.ctx.world.borrow();
            world
                .local_players()
                .into_iter()
                .filter_map(|id| world.data_model.player_instance(id))
                .collect()
        };
        let list = lua.create_table()?;
        for instance in instances {
            list.push(crate::scripting::instances::tree::instance_value(
                lua, &this.ctx, instance,
            )?)?;
        }
        Ok(list)
    });
}

impl Ctx {
    pub(crate) fn dispatch_action_events(&self, from: &Lua) {
        let heard: Vec<(Hub, ActionKind, ActionValue)> = {
            let world = self.world.borrow();
            let hubs = self.action_hubs.borrow();
            let assets = world.input_bindings().assets();
            let mut cursors = self.action_event_cursor.borrow_mut();
            let mut heard = Vec::new();
            let players: Vec<Option<i64>> = std::iter::once(None)
                .chain(world.local_players().into_iter().skip(1).map(Some))
                .collect();
            for player in players {
                let events = world.player_actions(player).events();
                let cursor = cursors.entry(player).or_insert(0);
                heard.extend(events.since(*cursor).filter_map(|event| {
                    let hub = hubs.get(&(player, event.action.clone(), event.kind))?;
                    let kind = assets.actions.get(&event.action)?.kind;
                    Some((hub.clone(), kind, event.value))
                }));
                *cursor = events.end();
            }
            heard
        };
        for (hub, kind, value) in heard {
            if let Ok(value) = value_to_lua(from, kind, value) {
                self.fire_from(from, &hub, &[value]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use crate::WorldRef;
    use crate::datamodel::RuntimeContext;
    use crate::input::{InputEvent, KEYBOARD};
    use crate::input_actions::InputAssets;
    use crate::scripting::ScriptHost;
    use crate::scripting::tests::run_checked;
    use crate::world::World;

    const ASSETS: &str = r#"{
        "actions": { "Jump": { "type": "Button" }, "Move": { "type": "Vector2" }, "Honk": { "type": "Button" } },
        "contexts": {
            "Gameplay": { "default": true, "mappings": [
                { "action": "Jump", "input": "Key.Space", "triggers": ["Pressed"] },
                { "action": "Move", "input": "Key.D" } ] },
            "Car": { "priority": 5, "mappings": [ { "action": "Honk", "input": "Key.H" } ] }
        }
    }"#;

    fn key(world: &WorldRef, name: &str, down: bool) {
        let code = crate::enums::enum_item_value("KeyCode", name).unwrap();
        world.borrow_mut().dispatch_input(
            InputEvent {
                input_type: KEYBOARD,
                state: if down { 0 } else { 2 },
                key_code: code,
                position: Vec3::ZERO,
                delta: Vec3::ZERO,
            },
            false,
        );
    }

    fn frame(world: &WorldRef, host: &ScriptHost) {
        world.borrow_mut().begin_frame_events();
        world.borrow_mut().settle_input_actions(1.0 / 60.0);
        host.step(1.0 / 60.0);
    }

    #[test]
    fn actions_and_contexts_from_astra() {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        world
            .borrow_mut()
            .set_input_assets(InputAssets::from_json(ASSETS, None, "t").unwrap());
        let host = ScriptHost::new_client(world.clone(), "actions").unwrap();
        run_checked(
            &host,
            r#"
                local Input = game:GetService("Input")
                _G.jumps = 0
                _G.started = 0
                local jump = Input:GetAction("Jump")
                assert(jump.Kind == "Button" and jump.Name == "Jump")
                jump.Triggered:Connect(function(value) assert(value == true) _G.jumps += 1 end)
                jump.Started:Connect(function() _G.started += 1 end)
                assert(not pcall(function() Input:GetAction("Fly") end))
                assert(Input:AddContext("Car") and not Input:AddContext("Boat"))
                local active = Input:GetActiveContexts()
                assert(active[1] == "UI" and active[2] == "Car" and active[3] == "Gameplay")
            "#,
            "game",
        );
        key(&world, "Space", true);
        key(&world, "D", true);
        frame(&world, &host);
        frame(&world, &host);
        run_checked(
            &host,
            r#"
                local Input = game:GetService("Input")
                assert(_G.jumps == 1 and _G.started == 1, `{_G.jumps} {_G.started}`)
                local move = Input:GetAction("Move")
                assert(move.Value == Vector2.new(1, 0), tostring(move.Value))
                assert(move.Held and move.ElapsedTime > 0)
                assert(Input:RemoveContext("Car"))
            "#,
            "game",
        );
    }

    #[test]
    fn bindings_and_glyphs_from_astra() {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        world
            .borrow_mut()
            .set_input_assets(InputAssets::from_json(ASSETS, None, "t").unwrap());
        let host = ScriptHost::new_client(world.clone(), "bindings").unwrap();
        run_checked(
            &host,
            r#"
                local Input = game:GetService("Input")
                assert(Input:GetGlyph("Jump").Text == "Space")
                Input:Rebind("Jump", "Key.F")
                assert(not pcall(function() Input:Rebind("Jump", "Key.Nope") end))
                assert(not pcall(function() Input:Rebind("Jump", "Gamepad.ButtonY") end))
                local glyph = Input:GetGlyph("Jump")
                assert(glyph.Text == "F" and glyph.Image == "asterune://icon/glyph/key", glyph.Text)
                local found = false
                for _, slot in Input:GetBindings() do
                    if slot.Binding == "Jump" then
                        found = slot.Input == "Key.F" and slot.Text == "F" and slot.Default == "Key.Space" and slot.DefaultText == "Space" and slot.Device == "KeyboardMouse"
                    end
                end
                assert(found)
                assert(Input:GetGlyph("Nothing") == nil)
                assert(Input:GetGlyph(Enum.KeyCode.LeftShift).Text == "Shift")
                assert(Input:GetGlyph(Enum.KeyCode.ButtonX).Text == "X")
                assert(not pcall(function() Input:GetGlyph(Enum.Material.Wood) end))
            "#,
            "game",
        );
        let requests = world.borrow_mut().take_core_settings();
        let saved = requests
            .iter()
            .find(|request| request.name == crate::input_actions::USER_BINDINGS_SETTING)
            .expect("the bindings are saved");
        assert_eq!(
            saved.value,
            crate::session::CoreSettingValue::Text(r#"{"Jump":{"keyboard":"Key.F"}}"#.into())
        );
        let fresh = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        fresh.borrow_mut().set_client_settings(serde_json::json!({
            crate::input_actions::USER_BINDINGS_SETTING: r#"{"Jump":{"keyboard":"Key.G"}}"#
        }));
        fresh
            .borrow_mut()
            .set_input_assets(InputAssets::from_json(ASSETS, None, "t").unwrap());
        assert_eq!(fresh.borrow().input_glyph("Jump").unwrap().text, "G");
    }

    #[test]
    fn local_players_join_with_own_pad() {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        world.borrow_mut().add_player_standing(1, "One", Vec3::ZERO);
        world.borrow_mut().set_local_player_id(Some(1));
        world.borrow_mut().set_input_assets(
            InputAssets::from_json(
                r#"{ "actions": { "Jump": { "type": "Button" } },
                     "contexts": { "Game": { "default": true, "mappings": [
                         { "action": "Jump", "input": "Gamepad.ButtonA", "triggers": ["Pressed"] } ] },
                                   "Menu": { "mappings": [] } } }"#,
                None,
                "t",
            )
            .unwrap(),
        );
        let host = ScriptHost::new_client(world.clone(), "local").unwrap();
        run_checked(
            &host,
            r#"
                local Input = game:GetService("Input")
                local Players = game:GetService("Players")
                _G.joined = {}
                _G.oneJumps = 0
                Input:GetAction("Jump").Triggered:Connect(function() _G.oneJumps += 1 end)
                Input.DeviceJoined:Connect(function(device)
                    table.insert(_G.joined, device.Name)
                    if #Players:GetLocalPlayers() == 1 then
                        _G.two = Players:AddLocal({ Device = device, Name = "Two" })
                        _G.twoJumps = 0
                        Input:GetAction("Jump", _G.two).Triggered:Connect(function() _G.twoJumps += 1 end)
                    end
                end)
                assert(not pcall(function() Players:AddLocal({ Device = Enum.UserInputType.Gamepad1 }) end))
            "#,
            "game",
        );
        let button_a = crate::enums::enum_item_value("KeyCode", "ButtonA").unwrap();
        host.gamepad_connected(1, "Second");
        host.gamepad_button(1, button_a, true, 1.0);
        host.gamepad_button(1, button_a, false, 0.0);
        frame(&world, &host);
        run_checked(
            &host,
            r#"
                local Players = game:GetService("Players")
                assert(table.concat(_G.joined, ",") == "Gamepad2", table.concat(_G.joined, ","))
                assert(_G.two and _G.two.Name == "Two")
                local locals = Players:GetLocalPlayers()
                assert(#locals == 2 and locals[2] == _G.two)
                assert(not pcall(function() Players:AddLocal({ Device = Enum.UserInputType.Gamepad2 }) end), "taken")
                local Input = game:GetService("Input")
                assert(Input:AddContext("Menu", _G.two))
                local active = Input:GetActiveContexts(_G.two)
                assert(table.find(active, "Menu") and not table.find(Input:GetActiveContexts(), "Menu"))
            "#,
            "seated",
        );
        host.gamepad_button(1, button_a, true, 1.0);
        frame(&world, &host);
        let two = world.borrow().local_players()[1];
        assert_eq!(world.borrow().local_player_pad(two), Some(1));
        assert!(world.borrow().player_action(two, "Jump").is_some());
        assert!(
            !world.borrow().player_action(1, "Jump").unwrap().held(),
            "the first player has Gamepad1 alone now"
        );
        run_checked(
            &host,
            r#"
                assert(_G.twoJumps == 1, tostring(_G.twoJumps))
                assert(_G.oneJumps == 0, "the first player has Gamepad1 alone: " .. _G.oneJumps)
                assert(game:GetService("Players"):RemoveLocal(_G.two))
                assert(#game:GetService("Players"):GetLocalPlayers() == 1)
            "#,
            "left",
        );
    }

    #[test]
    fn generated_actions_modules_name_every_action() {
        let mut assets = InputAssets::from_json(ASSETS, None, "t").unwrap();
        assets.merge(
            InputAssets::from_json(
                r#"{ "actions": { "Sprint": { "type": "Axis1" } } }"#,
                Some("@asterune/character"),
                "t",
            )
            .unwrap(),
        );
        let module = crate::input_actions::astra_actions_module(&assets);
        assert!(
            module.contains("\tJump = action(\"Jump\") :: InputAction<boolean>,"),
            "{module}"
        );
        assert!(module.contains("\tAsteruneCharacter = {\n\t\tSprint = action(\"@asterune/character:Sprint\") :: InputAction<number>,"), "{module}");
        let rust = crate::input_actions::rust_actions_module(&assets);
        assert!(rust.contains("pub const JUMP: &str = \"Jump\";"), "{rust}");
        assert!(rust.contains("pub mod asterune_character {\n    /// A Axis1 action.\n    pub const SPRINT: &str = \"@asterune/character:Sprint\";"), "{rust}");
    }
}
