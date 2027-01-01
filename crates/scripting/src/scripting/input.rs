use crate::world_api::{InputMut, InputRef};
use std::collections::HashMap;

use glam::{Vec2, Vec3};
use mlua::{IntoLua, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::enums;
use crate::input::InputRecord;
use crate::input::{InputDevices, InputEvent, TouchEvent};
use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::spatial::LuaVec3;

#[derive(Clone, Copy)]
pub(crate) struct LuaInputObject {
    pub(super) input_type: u32,
    pub(super) state: u32,
    pub(super) key_code: u32,
    pub(super) position: Vec3,
    pub(super) delta: Vec3,
}

impl crate::scripting::values::AstraOut for crate::world_api::InputObject {
    type Out = LuaInputObject;

    fn to_astra_out(self, _: &Lua, _: &Ctx) -> mlua::Result<LuaInputObject> {
        Ok(LuaInputObject {
            input_type: self.input_type.0,
            state: self.state,
            key_code: self.key_code.0,
            position: self.position,
            delta: self.delta,
        })
    }
}

impl crate::scripting::values::AstraOut for Option<crate::world_api::InputObject> {
    type Out = Option<LuaInputObject>;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<Option<LuaInputObject>> {
        self.map(|object| crate::scripting::values::AstraOut::to_astra_out(object, lua, ctx))
            .transpose()
    }
}

impl crate::scripting::values::AstraOut for Vec<crate::world_api::InputObject> {
    type Out = mlua::Table;

    fn to_astra_out(self, lua: &Lua, ctx: &Ctx) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(self.len(), 0)?;
        for object in self {
            table.push(crate::scripting::values::AstraOut::to_astra_out(
                object, lua, ctx,
            )?)?;
        }
        Ok(table)
    }
}

pub(crate) struct LuaHeldInput(crate::world_api::HeldInput);

impl mlua::FromLua for LuaHeldInput {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        if let Value::UserData(data) = &value
            && let Ok(item) = data.borrow::<LuaEnumItem>()
            && item.enum_type == "UserInputType"
        {
            return Ok(Self(crate::world_api::HeldInput::MouseButton(
                crate::world_api::InputType(item.value),
            )));
        }
        Ok(Self(crate::world_api::HeldInput::Key(
            crate::world_api::KeyCode(keycode_arg(&value, "IsDown")?),
        )))
    }
}

impl crate::scripting::values::AstraIn for crate::world_api::HeldInput {
    type AstraIn = LuaHeldInput;

    fn from_astra_in(value: LuaHeldInput, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

pub(crate) struct TouchState {
    objects: HashMap<u64, mlua::AnyUserData>,
    started: Hub,
    moved: Hub,
    ended: Hub,
    tap: Hub,
    preferred_changed: Hub,
    pub(crate) gamepad_connected: Hub,
    pub(crate) gamepad_disconnected: Hub,
    pub(crate) device_joined: Hub,
}

impl Default for TouchState {
    fn default() -> Self {
        Self {
            objects: HashMap::new(),
            started: new_hub(),
            moved: new_hub(),
            ended: new_hub(),
            tap: new_hub(),
            preferred_changed: new_hub(),
            gamepad_connected: new_hub(),
            gamepad_disconnected: new_hub(),
            device_joined: new_hub(),
        }
    }
}

pub(crate) fn enum_item_by_value(
    enum_type: &'static str,
    items: &'static [(&'static str, u32)],
    value: u32,
    fallback: &'static str,
) -> LuaEnumItem {
    let (name, value) = items
        .iter()
        .copied()
        .find(|(_, candidate)| *candidate == value)
        .unwrap_or((fallback, value));
    LuaEnumItem {
        enum_type,
        name,
        value,
    }
}

impl UserData for LuaInputObject {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "InputObject");
        fields.add_field_method_get("ClassName", |_, _| Ok("InputObject"));
        fields.add_field_method_get("Name", |_, _| Ok("InputObject"));
        fields.add_field_method_get("KeyCode", |_, this| {
            Ok(enum_item_by_value(
                "KeyCode",
                enums::KEY_CODES,
                this.key_code,
                "Unknown",
            ))
        });
        fields.add_field_method_get("UserInputType", |_, this| {
            Ok(enum_item_by_value(
                "UserInputType",
                enums::USER_INPUT_TYPES,
                this.input_type,
                "None",
            ))
        });
        fields.add_field_method_get("UserInputState", |_, this| {
            Ok(enum_item_by_value(
                "UserInputState",
                enums::USER_INPUT_STATES,
                this.state,
                "None",
            ))
        });
        fields.add_field_method_get("Position", |_, this| Ok(LuaVec3(this.position)));
        fields.add_field_method_get("Delta", |_, this| Ok(LuaVec3(this.delta)));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("IsA", |_, _, class: String| {
            Ok(class == "InputObject" || class == "Instance")
        });
        methods.add_meta_method(
            MetaMethod::ToString,
            |_, _, ()| Ok("InputObject".to_owned()),
        );
    }
}

impl ScriptHost {
    pub fn dispatch_input(&self, event: InputEvent) -> bool {
        self.dispatch_input_processed(event, false)
    }

    pub fn dispatch_input_processed(&self, event: InputEvent, already_processed: bool) -> bool {
        self.ctx
            .dispatch_input_from(&self.lua, event, already_processed)
    }

    pub fn set_input_devices(&self, devices: InputDevices) {
        self.ctx.world.borrow_mut().input_mut().set_devices(devices);
    }

    pub fn prefers_touch(&self) -> bool {
        self.ctx.world.borrow().input().prefers_touch()
    }

    pub fn input_devices(&self) -> InputDevices {
        self.ctx.world.borrow().input().devices()
    }

    pub fn set_on_screen_keyboard(&self, area: Option<(Vec2, Vec2)>) {
        let mut world = self.ctx.world.borrow_mut();
        let before = world.input_mut().set_keyboard_area(area);
        if before == area {
            return;
        }
        let Some(service) = world.data_model.find_service("Input") else {
            return;
        };
        let instances = world.instances_mut();
        if before.is_some() != area.is_some() {
            instances.notify_changed(service, "OnScreenKeyboardVisible");
        }
        if before.map(|(at, _)| at) != area.map(|(at, _)| at) {
            instances.notify_changed(service, "OnScreenKeyboardPosition");
        }
        if before.map(|(_, size)| size) != area.map(|(_, size)| size) {
            instances.notify_changed(service, "OnScreenKeyboardSize");
        }
    }

    pub fn dispatch_touch(&self, touch: TouchEvent, already_processed: bool) -> bool {
        self.ctx
            .dispatch_touch_from(&self.lua, touch, already_processed)
    }

    pub fn dispatch_touch_tap(&self, positions: &[Vec2], already_processed: bool) {
        {
            let mut world = self.ctx.world.borrow_mut();
            for position in positions {
                world.input_mut().record(InputRecord::TouchTap {
                    position: *position,
                    processed: already_processed,
                });
            }
        }
        let hub = self.ctx.touch.borrow().tap.clone();
        let Ok(table) = self.lua.create_table() else {
            return;
        };
        for position in positions {
            let _ = table.push(LuaVec2(*position));
        }
        self.ctx.fire_from(
            &self.lua,
            &hub,
            &[Value::Table(table), Value::Boolean(already_processed)],
        );
    }

    pub fn release_all_inputs(&self) {
        let releases = self.ctx.world.borrow().input().releases();
        for event in releases {
            self.dispatch_input(event);
        }
        self.clear_control_intent();
    }
}

impl Ctx {
    fn fire_preferred_changed(&self, from: &Lua, preferred: Option<u32>) {
        let Some(preferred) = preferred else {
            return;
        };
        self.world
            .borrow_mut()
            .input_mut()
            .record(InputRecord::PreferredInputChanged { preferred });
        let hub = self.touch.borrow().preferred_changed.clone();
        if let Ok(item) = enum_item_by_value(
            "PreferredInput",
            enums::PREFERRED_INPUTS,
            preferred,
            "KeyboardAndMouse",
        )
        .into_lua(from)
        {
            self.fire_from(from, &hub, &[item]);
        }
    }

    pub(super) fn dispatch_touch_from(
        &self,
        from: &Lua,
        touch: TouchEvent,
        already_processed: bool,
    ) -> bool {
        let preferred = self.world.borrow_mut().input_mut().note_touch();
        self.fire_preferred_changed(from, preferred);
        let fields = LuaInputObject {
            input_type: enums::USER_INPUT_TYPE_TOUCH,
            state: touch.state,
            key_code: 0,
            position: touch.position.extend(0.0),
            delta: touch.delta.extend(0.0),
        };
        let held = self.touch.borrow().objects.get(&touch.id).cloned();
        let object = match held {
            Some(object) => {
                if let Ok(mut current) = object.borrow_mut::<LuaInputObject>() {
                    *current = fields;
                }
                object
            }
            None => match from.create_userdata(fields) {
                Ok(object) => {
                    self.touch
                        .borrow_mut()
                        .objects
                        .insert(touch.id, object.clone());
                    object
                }
                Err(error) => {
                    tracing::warn!("Failed to build touch InputObject: {error}");
                    return false;
                }
            },
        };
        let ending = matches!(touch.state, 2 | 3);
        if ending {
            self.touch.borrow_mut().objects.remove(&touch.id);
        }
        let processed = Value::Boolean(already_processed);
        let input = Value::UserData(object);
        let (general, specific) = {
            let state = self.touch.borrow();
            match touch.state {
                0 => (self.user_input_began.clone(), state.started.clone()),
                1 => (self.user_input_changed.clone(), state.moved.clone()),
                _ => (self.user_input_ended.clone(), state.ended.clone()),
            }
        };
        self.world
            .borrow_mut()
            .input_mut()
            .record(InputRecord::Touch {
                touch,
                processed: already_processed,
            });
        self.fire_from(from, &general, &[input.clone(), processed.clone()]);
        self.fire_from(from, &specific, &[input, processed]);
        false
    }

    pub(super) fn dispatch_input_from(
        &self,
        from: &Lua,
        event: InputEvent,
        already_processed: bool,
    ) -> bool {
        let preferred = self.world.borrow_mut().input_mut().note(event);
        self.fire_preferred_changed(from, preferred);
        self.dispatch_selected_gui_input(from, event);
        let input_object = LuaInputObject {
            input_type: event.input_type,
            state: event.state,
            key_code: event.key_code,
            position: event.position,
            delta: event.delta,
        };
        self.dispatch_prompt_input(from, event);
        self.dispatch_mouse_input(from, event);
        let sunk = self.world.borrow().input_bindings().consumes(&event);
        self.world
            .borrow_mut()
            .input_mut()
            .record(InputRecord::Input {
                event,
                processed: sunk || already_processed,
            });
        self.fire_user_input_signal(from, event, &input_object, sunk || already_processed);
        let joined = self.world.borrow_mut().note_device_join(&event);
        if let Some(pad) = joined {
            let item = enum_item_by_value(
                "UserInputType",
                enums::USER_INPUT_TYPES,
                crate::input::gamepad_input_type(pad),
                "None",
            );
            let hub = self.touch.borrow().device_joined.clone();
            if let Ok(item) = mlua::IntoLua::into_lua(item, from) {
                self.fire_from(from, &hub, &[item]);
            }
        }
        sunk
    }

    fn dispatch_prompt_input(&self, from: &Lua, event: InputEvent) {
        let player = self.resolve_local_player_id().unwrap_or_default();
        {
            let mut world = self.world.borrow_mut();
            let now = world.clock();
            world.prompt_key(event, player, now);
        }
        self.dispatch_prompt_events(from);
    }

    fn dispatch_selected_gui_input(&self, from: &Lua, event: InputEvent) {
        if !(event.input_type == 8 || (12..=19).contains(&event.input_type)) {
            return;
        }
        let world = self.world.borrow();
        let selected = world
            .data_model
            .get_service(ClassId::UI)
            .and_then(|service| world.node(service))
            .and_then(|node| match &node.component {
                InstanceComponent::UI(gui) => gui.focused_object,
                _ => None,
            });
        drop(world);
        let Some(selected) = selected else { return };
        let name = match event.state {
            0 => "InputBegan",
            1 => "InputChanged",
            2 => "InputEnded",
            _ => return,
        };
        self.fire_gui_input_signal_from(from, selected, name, event);
    }

    fn fire_user_input_signal(
        &self,
        from: &Lua,
        event: InputEvent,
        input_object: &LuaInputObject,
        game_processed: bool,
    ) {
        let hub = match event.state {
            0 => self.user_input_began.clone(),
            2 => self.user_input_ended.clone(),
            1 => self.user_input_changed.clone(),
            _ => return,
        };
        match (*input_object).into_lua(from) {
            Ok(object) => self.fire_from(from, &hub, &[object, Value::Boolean(game_processed)]),
            Err(error) => tracing::warn!("Failed to build InputObject: {error}"),
        }
    }
}

fn keycode_arg(value: &Value, method: &str) -> mlua::Result<u32> {
    match value {
        Value::UserData(ud) => {
            if let Ok(item) = ud.borrow::<LuaEnumItem>()
                && item.enum_type == "KeyCode"
            {
                return Ok(item.value);
            }
            Err(mlua::Error::runtime(format!(
                "{method} expects an Enum.KeyCode"
            )))
        }
        Value::Integer(code) => Ok(*code as u32),
        Value::Number(code) => Ok(*code as u32),
        _ => Err(mlua::Error::runtime(format!(
            "{method} expects an Enum.KeyCode"
        ))),
    }
}

macro_rules! astra_input {
    ($target:ident; property_read $name:literal, $get:path) => {
        $target.add_field_method_get($name, move |lua, this| {
            this.only(ClassId::Input, $name)?;
            let value = {
                let world = this.ctx.world.borrow();
                $get(&crate::world_api::InputRef::of(&world))
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($target:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $target.add_field_method_get($name, move |_, this| {
            this.only(ClassId::Input, $name)?;
            let hub = {
                let touch = this.ctx.touch.borrow();
                match $name {
                    "Began" => this.ctx.user_input_began.clone(),
                    "Ended" => this.ctx.user_input_ended.clone(),
                    "TouchStarted" => touch.started.clone(),
                    "TouchMoved" => touch.moved.clone(),
                    "TouchEnded" => touch.ended.clone(),
                    "TouchTap" => touch.tap.clone(),
                    "GamepadConnected" => touch.gamepad_connected.clone(),
                    "DeviceJoined" => touch.device_joined.clone(),
                    "GamepadDisconnected" => touch.gamepad_disconnected.clone(),
                    _ => touch.preferred_changed.clone(),
                }
            };
            Ok(LuaSignal { hub })
        });
    };
    ($target:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $target.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            this.only(ClassId::Input, $name)?;
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut crate::world_api::InputMut<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                call(&mut crate::world_api::InputMut::of(&mut world), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($target:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $target.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            this.only(ClassId::Input, $name)?;
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut crate::world_api::InputRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                call(&mut crate::world_api::InputRef::of(&world), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($target:ident; property $($rest:tt)*) => {};
}

macro_rules! astra_input_fields {
    ($target:ident; method $($rest:tt)*) => {};
    ($target:ident; method_read $($rest:tt)*) => {};
    ($target:ident; $($rest:tt)*) => {
        astra_input!($target; $($rest)*);
    };
}

macro_rules! astra_input_methods {
    ($target:ident; property $($rest:tt)*) => {};
    ($target:ident; property_read $($rest:tt)*) => {};
    ($target:ident; event $($rest:tt)*) => {};
    ($target:ident; $($rest:tt)*) => {
        astra_input!($target; $($rest)*);
    };
}

pub(super) fn add_user_input_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    crate::world_api::input_service_queries!(astra_input_methods, methods);
    crate::world_api::input_service_gamepads!(astra_input_methods, methods);
}

macro_rules! astra_input_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        input_property(
            $fields,
            $name,
            |input| $get(input),
            |input, value| $set(input, value),
        );
    };
}

fn input_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: mlua::UserDataFields<LuaServiceObject>,
    V: crate::scripting::values::AstraValue + 'static,
    G: for<'a> Fn(&crate::world_api::InputRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(
            &'a mut crate::world_api::InputMut<'w>,
            V,
        ) -> Result<(), crate::world_api::WorldError>
        + Send
        + Sync
        + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        this.only(ClassId::Input, name)?;
        let world = this.ctx.world.borrow();
        Ok(get(&crate::world_api::WorldRead::new(&world).input_settings()).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        this.only(ClassId::Input, name)?;
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut crate::world_api::WorldEdit::new(&mut world).input_settings_mut(),
            V::from_astra(value),
        )
        .map_err(|error| mlua::Error::runtime(error.to_string()))
    });
}

pub(super) fn add_touch_fields<F: mlua::UserDataFields<LuaServiceObject>>(fields: &mut F) {
    crate::world_api::input_service_devices!(astra_input_fields, fields);
    crate::world_api::input_service_signals!(astra_input_fields, fields);
    crate::world_api::input_service_view!(astra_input_property, fields);
}
