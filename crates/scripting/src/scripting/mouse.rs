use std::collections::HashMap;

use mlua::{AnyUserData, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::enums::KEY_CODES;
use crate::input::InputEvent;
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::shared_state::Shared;

#[derive(Default)]
pub struct MouseRegistry {
    hubs: HashMap<(i64, &'static str), Hub>,
}

impl MouseRegistry {
    fn hub(&mut self, player_id: i64, name: &'static str) -> Hub {
        self.hubs
            .entry((player_id, name))
            .or_insert_with(new_hub)
            .clone()
    }

    fn existing(&self, player_id: i64, name: &'static str) -> Option<Hub> {
        self.hubs.get(&(player_id, name)).cloned()
    }
}

#[derive(Clone)]
pub struct LuaMouse {
    pub(super) ctx: Ctx,
    pub(crate) player_id: i64,
}

impl LuaMouse {
    pub(crate) fn of(ctx: &Ctx, player_id: i64) -> Self {
        Self {
            ctx: ctx.clone(),
            player_id,
        }
    }
}

macro_rules! astra_mouse {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                $get(&crate::world_api::MouseRef::of(&world, this.player_id))
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
        $fields.add_field_method_set($name, move |_, this, value| {
            let value = crate::scripting::values::AstraIn::from_astra_in(value, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            $set(
                &mut crate::world_api::MouseMut::of(&mut world, this.player_id),
                value,
            )
            .map_err(|error| crate::scripting::view_members::refused($name, error))
        });
    };
    ($fields:ident; property_read $name:literal, $get:path) => {
        $fields.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                $get(&crate::world_api::MouseRef::of(&world, this.player_id))
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            Ok(LuaSignal {
                hub: this.ctx.mouse.borrow_mut().hub(this.player_id, $name),
            })
        });
    };
    ($fields:ident; method $($rest:tt)*) => {};
    ($fields:ident; method_read $($rest:tt)*) => {};
}

impl UserData for LuaMouse {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Instance");
        fields.add_field_method_get("ClassName", |_, _| Ok("PlayerMouse"));
        fields.add_field_method_get("Name", |_, _| Ok("Mouse"));

        use crate::world_api::{MouseMut, MouseRef};
        crate::world_api::player_mouse_pointer!(astra_mouse, fields);
        crate::world_api::player_mouse_settings!(astra_mouse, fields);
        crate::world_api::player_mouse_signals!(astra_mouse, fields);
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("IsA", |_, _, wanted: String| {
            Ok(matches!(
                wanted.as_str(),
                "Instance" | "Mouse" | "PlayerMouse"
            ))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("Mouse"));
        methods.add_meta_function(MetaMethod::Eq, |_, (this, other): (AnyUserData, Value)| {
            fn player_of(value: &AnyUserData) -> Option<i64> {
                value.borrow::<LuaMouse>().ok().map(|mouse| mouse.player_id)
            }
            let Value::UserData(other) = other else {
                return Ok(false);
            };
            Ok(match (player_of(&this), player_of(&other)) {
                (Some(left), Some(right)) => left == right,
                _ => false,
            })
        });
    }
}

impl ScriptHost {
    pub fn set_mouse_position(&self, player_id: i64, x: f32, y: f32, view_x: f32, view_y: f32) {
        let moved = {
            let mut world = self.ctx.world.borrow_mut();
            let before = world.mouse(player_id);
            world.set_mouse_position(player_id, x, y, view_x, view_y);
            before.x != x || before.y != y
        };
        if moved && let Some(hub) = self.ctx.mouse.borrow().existing(player_id, "Move") {
            self.fire(&hub, &[]);
        }
    }
}

impl Ctx {
    fn fire_mouse_signal_from(
        &self,
        from: &Lua,
        player_id: i64,
        name: &'static str,
        args: &[Value],
    ) {
        let hub = self.mouse.borrow().existing(player_id, name);
        if let Some(hub) = hub {
            self.fire_from(from, &hub, args);
        }
    }

    pub(super) fn dispatch_mouse_input(&self, from: &Lua, event: InputEvent) {
        let Some(player_id) = self.resolve_local_player_id() else {
            return;
        };
        match (event.input_type, event.state) {
            (0, 0) => self.fire_mouse_signal_from(from, player_id, "Button1Down", &[]),
            (0, 2) => self.fire_mouse_signal_from(from, player_id, "Button1Up", &[]),
            (1, 0) => self.fire_mouse_signal_from(from, player_id, "Button2Down", &[]),
            (1, 2) => self.fire_mouse_signal_from(from, player_id, "Button2Up", &[]),
            (3, _) => {
                let name = if event.position.z > 0.0 {
                    "WheelForward"
                } else {
                    "WheelBackward"
                };
                self.fire_mouse_signal_from(from, player_id, name, &[]);
            }
            (4, _) => {
                let moved = self.world.borrow_mut().note_mouse_input(event);
                if moved {
                    self.fire_mouse_signal_from(from, player_id, "Move", &[]);
                }
            }
            (8, state @ (0 | 2)) => {
                let name = if state == 0 { "KeyDown" } else { "KeyUp" };
                let character = KEY_CODES
                    .iter()
                    .find(|(_, value)| *value == event.key_code)
                    .map(|(name, _)| name.to_lowercase())
                    .unwrap_or_default();
                let Ok(character) = from.create_string(&character) else {
                    return;
                };
                self.fire_mouse_signal_from(from, player_id, name, &[Value::String(character)]);
            }
            _ => {}
        }
    }
}

pub type MouseRegistryRef = Shared<MouseRegistry>;
