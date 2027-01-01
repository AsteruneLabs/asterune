use glam::{Quat, Vec3};
use mlua::{IntoLua, Lua, UserDataFields, UserDataMethods, Value};

use crate::enums;
use crate::instance::ClassId;
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::input::enum_item_by_value;
use crate::scripting::instances::tree::instance_hub;
use crate::scripting::parallel::gate;
use crate::scripting::parallel::gate::Access;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::scripting::values::identity::LuaEnumItem;
use crate::vr::*;
use crate::world_api::{VrMut, VrRef};

pub(crate) struct VrHandHubs {
    pub(crate) button_down: Hub,
    pub(crate) button_up: Hub,
    pub(crate) tracking_changed: Hub,
    pub(crate) connection_changed: Hub,
}

impl Default for VrHandHubs {
    fn default() -> Self {
        Self {
            button_down: new_hub(),
            button_up: new_hub(),
            tracking_changed: new_hub(),
            connection_changed: new_hub(),
        }
    }
}

impl ScriptHost {
    pub fn set_vr_device(&self, device: Option<&str>) {
        let input = self.ctx.world.borrow_mut().set_vr_device(device);
        self.settle_vr(input);
    }

    pub fn set_vr_pose(&self, part: VrPart, pose: Option<(Vec3, Quat)>) {
        self.ctx.world.borrow_mut().set_vr_pose(part, pose);
        self.settle_vr(Vec::new());
    }

    pub fn set_vr_frame(&self, frame: VrFrameInput) {
        let input = self.ctx.world.borrow_mut().set_vr_frame(frame);
        self.settle_vr(input);
    }

    fn settle_vr(&self, input: Vec<(crate::input::InputEvent, bool)>) {
        self.ctx.dispatch_vr_events(&self.lua);
        for (event, processed) in input {
            self.ctx.dispatch_input_from(&self.lua, event, processed);
        }
    }

    pub fn take_vr_requests(&self) -> Vec<VrRequest> {
        self.ctx.world.borrow_mut().take_vr_requests()
    }

    pub fn vr_world_scale_override(&self) -> Option<f32> {
        self.ctx.world.borrow().vr_world_scale_override()
    }

    pub fn vr_gesture_targets(&self) -> Option<(Quat, [Option<Vec3>; 2])> {
        self.ctx.world.borrow().vr_gesture_targets()
    }

    pub fn vr_gui_panel_visible(&self) -> bool {
        self.ctx.world.borrow().vr().gui_panel_visible
    }

    pub fn vr_fade_out_view_on_collision(&self) -> bool {
        self.ctx.world.borrow().vr().fade_out_view_on_collision
    }

    pub fn vr_comfort(&self) -> VrComfort {
        self.ctx.world.borrow().vr().comfort
    }

    pub fn vr_enabled(&self) -> bool {
        self.ctx.world.borrow().vr().enabled
    }
}

impl Ctx {
    pub(crate) fn dispatch_vr_events(&self, from: &Lua) {
        let (events, service) = {
            let world = self.world.borrow();
            let log = &world.vr().events;
            let events: Vec<VrEvent> = log.since(self.vr_event_cursor.get()).cloned().collect();
            self.vr_event_cursor.set(log.end());
            (events, world.data_model.get_service(ClassId::VR))
        };
        for event in events {
            if let Some(service) = service {
                self.fire_vr_service_signal(from, service, &event);
            }
            let hand_hub = |hand: usize, pick: fn(&VrHandHubs) -> &Hub| {
                pick(&self.vr_hands.borrow()[hand.min(1)]).clone()
            };
            let (hub, args): (Hub, Vec<Value>) = match &event {
                VrEvent::ButtonDown { hand, button } => (
                    hand_hub(*hand, |hubs| &hubs.button_down),
                    vec![vr_button_item(*button).into_lua(from).unwrap_or(Value::Nil)],
                ),
                VrEvent::ButtonUp { hand, button } => (
                    hand_hub(*hand, |hubs| &hubs.button_up),
                    vec![vr_button_item(*button).into_lua(from).unwrap_or(Value::Nil)],
                ),
                VrEvent::ControllerConnected { hand, .. } => (
                    hand_hub(*hand, |hubs| &hubs.connection_changed),
                    vec![Value::Boolean(true)],
                ),
                VrEvent::ControllerDisconnected { hand } => (
                    hand_hub(*hand, |hubs| &hubs.connection_changed),
                    vec![Value::Boolean(false)],
                ),
                VrEvent::HandTracking { hand, tracked } => (
                    hand_hub(*hand, |hubs| &hubs.tracking_changed),
                    vec![Value::Boolean(*tracked)],
                ),
                _ => continue,
            };
            self.fire_from(from, &hub, &args);
        }
        dispatch_vr_navigation(from, self);
    }

    fn fire_vr_service_signal(
        &self,
        from: &Lua,
        service: crate::instance::InstanceId,
        event: &VrEvent,
    ) {
        let mut heard: Option<(&'static str, Vec<Value>)> = None;
        macro_rules! decode_vr_signal {
            ($event_ref:ident; event "NavigationRequested", $($rest:tt)*) => {};
            ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                if heard.is_none()
                    && let Some(decoded) = $decode($event_ref)
                {
                    heard = Some((
                        $name,
                        crate::scripting::values::AstraSignalArgs::to_values(decoded, from, self),
                    ));
                }
            };
        }
        let event_ref = event;
        crate::world_api::vr_service_signals!(decode_vr_signal, event_ref);
        if let Some((name, args)) = heard {
            let hub = self.instance_events.borrow().get(&(service, name)).cloned();
            if let Some(hub) = hub {
                self.fire_from(from, &hub, &args);
            }
        }
    }
}

macro_rules! astra_vr {
    ($target:ident; property $name:literal, $get:path, $set:path) => {
        $target.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = VrRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
        $target.add_field_method_set($name, move |lua, this, value| {
            let value = crate::scripting::values::AstraIn::from_astra_in(value, &this.ctx)?;
            {
                let mut world = this.ctx.world.borrow_mut();
                $set(&mut VrMut::unchecked(&mut world, this.id), value)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            }
            this.ctx.dispatch_vr_events(lua);
            Ok(())
        });
    };
    ($target:ident; property_read $name:literal, $get:path) => {
        $target.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                let view = VrRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::refused($name, error))?;
                $get(&view)
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($target:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $target.add_field_method_get($name, move |_, this| {
            VrRef::of(&this.ctx.world.borrow(), this.id)
                .map_err(|error| crate::scripting::view_members::refused($name, error))?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, this.id, $name),
            })
        });
    };
    ($target:ident; method $($rest:tt)*) => {};
    ($target:ident; method_read $($rest:tt)*) => {};
}

macro_rules! astra_vr_method {
    ($methods:ident; property $($rest:tt)*) => {};
    ($methods:ident; property_read $($rest:tt)*) => {};
    ($methods:ident; event $($rest:tt)*) => {};
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            if $name == "Vibrate" || $name == "StopVibration" {
                gate::check_phase("VR", $name, Access::Call)?;
            }
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut VrMut<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                VrRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
                call(&mut VrMut::unchecked(&mut world, this.id), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            this.ctx.dispatch_vr_events(lua);
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut VrRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = VrRef::of(&world, this.id)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?;
                call(&mut view, args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}

pub(super) fn add_vr_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    crate::world_api::vr_service_state!(astra_vr, fields);
    crate::world_api::vr_service_settings!(astra_vr, fields);
    crate::world_api::vr_service_signals!(astra_vr, fields);
}

pub(super) fn add_vr_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    crate::world_api::vr_service_queries!(astra_vr_method, methods);
    crate::world_api::vr_service_actions!(astra_vr_method, methods);
}

pub(crate) fn expect_enum(
    value: &LuaEnumItem,
    enum_type: &str,
    items: &[(&str, u32)],
    member: &str,
) -> mlua::Result<u32> {
    if value.enum_type != enum_type || !items.iter().any(|(_, item)| *item == value.value) {
        return Err(mlua::Error::runtime(format!(
            "{member} expects Enum.{enum_type}, got {}.{}",
            value.enum_type, value.name
        )));
    }
    Ok(value.value)
}

pub(crate) fn user_transform_item(index: usize) -> LuaEnumItem {
    let (name, value) = enums::USER_TRANSFORMS[index.min(2)];
    LuaEnumItem {
        enum_type: "UserTransform",
        name,
        value,
    }
}

pub(crate) fn vr_button_item(value: u32) -> LuaEnumItem {
    enum_item_by_value("VRButton", enums::VR_BUTTONS, value, "Trigger")
}

pub(crate) fn vr_button_of(value: &LuaEnumItem, member: &str) -> mlua::Result<VrButton> {
    let value = expect_enum(value, "VRButton", enums::VR_BUTTONS, member)?;
    VrButton::from_value(value)
        .ok_or_else(|| mlua::Error::runtime(format!("{member} expects Enum.VRButton")))
}

fn check_vibration(
    amplitude: f32,
    seconds: Option<f32>,
    frequency: Option<f32>,
) -> mlua::Result<(f32, f32, f32)> {
    if !amplitude.is_finite() {
        return Err(mlua::Error::runtime(
            "Vibrate: amplitude must be a number from 0 to 1",
        ));
    }
    let seconds = seconds.unwrap_or(0.1);
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(mlua::Error::runtime(
            "Vibrate: duration must be a number of seconds, 0 or more",
        ));
    }
    let frequency = frequency.unwrap_or(0.0);
    if !frequency.is_finite() || frequency < 0.0 {
        return Err(mlua::Error::runtime(
            "Vibrate: frequency must be a number of hertz, 0 or more (0 = the controller's own)",
        ));
    }
    Ok((amplitude.clamp(0.0, 1.0), seconds.min(10.0), frequency))
}

pub(crate) fn queue_vibration(
    ctx: &Ctx,
    hand: usize,
    amplitude: f32,
    seconds: Option<f32>,
    frequency: Option<f32>,
) -> mlua::Result<()> {
    gate::check_phase("VR", "Vibrate", Access::Call)?;
    let (amplitude, seconds, frequency) = check_vibration(amplitude, seconds, frequency)?;
    let mut vr_world = ctx.world.borrow_mut();
    let vr = vr_world.vr_mut();
    if !vr.enabled {
        return Ok(());
    }
    vr.request(if amplitude <= 0.0 {
        VrRequest::StopVibration { hand }
    } else {
        VrRequest::Vibrate {
            hand,
            amplitude,
            seconds,
            frequency,
        }
    });
    Ok(())
}

pub(crate) fn dispatch_vr_navigation(lua: &Lua, ctx: &Ctx) {
    let (requests, service) = {
        let world = ctx.world.borrow();
        let log = &world.vr().navigation;
        let requests: Vec<VrNavigation> =
            log.since(ctx.vr_navigation_cursor.get()).copied().collect();
        ctx.vr_navigation_cursor.set(log.end());
        (requests, world.data_model.get_service(ClassId::VR))
    };
    let Some(service) = service.filter(|_| !requests.is_empty()) else {
        return;
    };
    let hub = instance_hub(ctx, service, "NavigationRequested");
    for request in requests {
        if let Some(decoded) = VrRef::navigation_requested(&request) {
            let args = crate::scripting::values::AstraSignalArgs::to_values(decoded, lua, ctx);
            ctx.fire_from(lua, &hub, &args);
        }
    }
}
