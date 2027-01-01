use mlua::{MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::{ClassId, InstanceId};
use crate::scripting;
use crate::scripting::input;
use crate::scripting::instances::tree::instance_hub;
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::services::devices::{
    add_localization_service_fields, add_localization_service_methods,
};
use crate::scripting::services::gui::add_gui_service_fields;
use crate::scripting::services::history::add_history_service_fields;
use crate::scripting::services::log::add_log_service_fields;
use crate::scripting::services::material::add_material_service_fields;
use crate::scripting::services::object::{LuaServiceObject, add_service_methods};
use crate::scripting::services::place::add_place_service_fields;
use crate::scripting::services::testing::add_test_service_fields;
use crate::scripting::services::vr::{add_vr_service_fields, add_vr_service_methods};
use crate::scripting::signals::LuaSignal;

macro_rules! astra_prompt_service_signal {
    ($fields:ident; event $name:literal, $decode:path, $event:ty, ($($arg:ty,)*)) => {
        $fields.add_field_method_get($name, move |_, this| {
            let id = prompt_service_guard(this, $name)?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, id, $name),
            })
        });
    };
}

fn prompt_service_guard(this: &LuaServiceObject, member: &str) -> mlua::Result<InstanceId> {
    this.only(ClassId::Prompts, member)?;
    Ok(this.id)
}

impl UserData for LuaServiceObject {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        add_vr_service_fields(fields);
        crate::scripting::system::add_system_service_fields(fields);
        add_localization_service_fields(fields);
        add_place_service_fields(fields);
        add_history_service_fields(fields);
        add_log_service_fields(fields);
        add_test_service_fields(fields);
        add_material_service_fields(fields);
        fields.add_field_method_get("Name", |_, this| Ok(this.class_name()));
        fields.add_field_method_get("Error", |_, this| {
            this.only(ClassId::Scripts, "Error")?;
            let id = this.id;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, id, "Error"),
            })
        });
        fields.add_field_method_get("ClassName", |_, this| Ok(this.class_name()));
        {
            use crate::scripting::view_members::astra_view;
            use crate::world_api::{PromptsMut, PromptsRef};
            crate::world_api::proximity_prompt_service_options!(
                astra_view,
                fields,
                PromptsRef<'_>,
                PromptsMut<'_>
            );
            crate::world_api::proximity_prompt_service_signals!(
                astra_prompt_service_signal,
                fields
            );
        }
        fields.add_field_method_get("Changed", |_, this| {
            this.only(ClassId::Input, "Changed")?;
            Ok(LuaSignal {
                hub: this.ctx.user_input_changed.clone(),
            })
        });
        {
            use crate::scripting::view_members::astra_view;
            use crate::world_api::{GraphicsMut, GraphicsRef, HttpMut, HttpRef};
            crate::world_api::http_service_helpers!(astra_view, fields, HttpRef<'_>, HttpMut<'_>);
            crate::world_api::graphics_service_quality!(
                astra_view,
                fields,
                GraphicsRef<'_>,
                GraphicsMut<'_>
            );
        }
        {
            use crate::scripting::view_members::astra_view;
            use crate::world_api::{ChatMut, ChatRef};
            crate::world_api::chat_bubbles!(astra_view, fields, ChatRef<'_>, ChatMut<'_>);
        }

        crate::scripting::services::object::network::add_network_service_fields(fields);
        fields.add_field_method_get("SelectionChanged", |_, this| {
            this.only(ClassId::Selection, "SelectionChanged")?;
            Ok(LuaSignal {
                hub: instance_hub(&this.ctx, this.id, "SelectionChanged"),
            })
        });
        add_gui_service_fields(fields);
        input::add_touch_fields(fields);

        for category in crate::scripting::services::settings::categories() {
            fields.add_field_method_get(category, move |_, this| {
                this.only(ClassId::Settings, category)?;
                Ok(crate::scripting::services::settings::LuaSettingsCategory {
                    ctx: this.ctx.clone(),
                    category,
                })
            });
        }
    }

    fn register(registry: &mut mlua::UserDataRegistry<Self>) {
        let mut fields = ChildFirst {
            inner: registry,
            getters: std::collections::BTreeSet::new(),
        };
        Self::add_fields(&mut fields);
        let getters = fields.getters;
        crate::scripting::instances::class_dispatch::install_methods(
            registry,
            ServiceMethods,
            &getters,
        );
        Self::add_methods(registry);
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
            if key == "WaitForChild" {
                return lua.named_registry_value::<Value>("asterune_wait_for_child");
            }
            if this.class == ClassId::Http {
                match key.as_str() {
                    "Request" => return lua.named_registry_value::<Value>("asterune_http_request"),
                    "Stream" => return lua.named_registry_value::<Value>("asterune_http_Stream"),
                    "WebSocket" => {
                        return lua.named_registry_value::<Value>("asterune_http_WebSocket");
                    }
                    _ => {}
                }
            }
            if this.class == ClassId::Files {
                match key.as_str() {
                    "PickOpenAsync" | "PickSaveAsync" | "PickFolderAsync" => {
                        return crate::scripting::system::service_function(lua, &key);
                    }
                    _ => {}
                }
            }
            if this.class == ClassId::Sockets && key == "ConnectTcpAsync" {
                return crate::scripting::system::service_function(lua, &key);
            }
            if this.class == ClassId::Window && key == "CaptureAsync" {
                return crate::scripting::system::service_function(lua, &key);
            }
            if this.class == ClassId::OS {
                match key.as_str() {
                    "GetClipboardAsync" | "RunAsync" => {
                        return crate::scripting::system::service_function(lua, &key);
                    }
                    _ => {}
                }
            }
            if this.class == ClassId::Assets && key == "Preload" {
                return lua.named_registry_value::<Value>("asterune_asset_preload");
            }
            use crate::scripting::instances::class_dispatch::Classed;
            this.child_or_missing(lua, &key)
        });
    }
}

struct ServiceMethods;

struct ChildFirst<'a, F> {
    inner: &'a mut F,
    getters: std::collections::BTreeSet<String>,
}

fn foreign(this: &LuaServiceObject, name: &str) -> bool {
    let owners = crate::scripting::instances::ownership::owners(name);
    !crate::scripting::instances::ownership::owns(&owners, Some(this.class))
}

impl<F: UserDataFields<LuaServiceObject>> UserDataFields<LuaServiceObject> for ChildFirst<'_, F> {
    fn add_field<V: mlua::IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.inner.add_field(name, value);
    }

    fn add_field_method_get<M, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&mlua::Lua, &LuaServiceObject) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: mlua::IntoLua + 'static,
    {
        let key = name.to_string();
        self.getters.insert(key.clone());
        self.inner.add_field_method_get(name, move |lua, this| {
            use crate::scripting::instances::class_dispatch::Classed;
            if foreign(this, &key) {
                return this.child_or_missing(lua, &key).map(mlua::Either::Right);
            }
            method(lua, this).map(mlua::Either::Left)
        });
    }

    fn add_field_method_set<M, A>(&mut self, name: impl ToString, method: M)
    where
        M: FnMut(&mlua::Lua, &mut LuaServiceObject, A) -> mlua::Result<()>
            + mlua::MaybeSend
            + 'static,
        A: mlua::FromLua + 'static,
    {
        let key = name.to_string();
        let mut method = method;
        self.inner
            .add_field_method_set(name, move |lua, this, value| {
                if foreign(this, &key) {
                    return Err(crate::scripting::access::not_a_member(
                        &key,
                        this.class_name(),
                    ));
                }
                method(lua, this, value)
            });
    }

    fn add_field_function_get<M, R>(&mut self, name: impl ToString, function: M)
    where
        M: Fn(&mlua::Lua, mlua::AnyUserData) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: mlua::IntoLua + 'static,
    {
        self.inner.add_field_function_get(name, function);
    }

    fn add_field_function_set<M, A>(&mut self, name: impl ToString, function: M)
    where
        M: FnMut(&mlua::Lua, mlua::AnyUserData, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: mlua::FromLua + 'static,
    {
        self.inner.add_field_function_set(name, function);
    }

    fn add_meta_field<V: mlua::IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.inner.add_meta_field(name, value);
    }

    fn add_meta_field_with<M, R>(&mut self, name: impl ToString, f: M)
    where
        M: FnOnce(&mlua::Lua) -> mlua::Result<R> + 'static,
        R: mlua::IntoLua,
    {
        self.inner.add_meta_field_with(name, f);
    }
}

pub(crate) fn probe_service_methods(
    probe: &mut crate::scripting::api_dump::probe::MemberProbe<LuaServiceObject>,
) {
    crate::scripting::instances::class_dispatch::probe_methods(probe, ServiceMethods);
    <LuaServiceObject as UserData>::add_methods(probe);
}

impl crate::scripting::instances::class_dispatch::MethodRegistrar<LuaServiceObject>
    for ServiceMethods
{
    fn register(
        &self,
        methods: &mut crate::scripting::instances::class_dispatch::MethodRecorder<LuaServiceObject>,
    ) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        add_vr_service_methods(methods);
        crate::scripting::system::add_system_service_methods(methods);
        add_localization_service_methods(methods);
        add_service_methods(methods);
        crate::scripting::instances::class_dispatch::for_class("Settings", || {
            use crate::reflection::Variant;
            use crate::world_api::{SettingsMut, SettingsRef};
            crate::world_api::settings_queries!(astra_settings_reading, methods);
            crate::world_api::settings_registry!(astra_settings_method, methods);
        });
    }
}

impl crate::scripting::instances::class_dispatch::Classed for LuaServiceObject {
    fn dispatch_class(&self) -> Option<ClassId> {
        Some(self.class)
    }

    fn child_or_missing(&self, lua: &mlua::Lua, name: &str) -> mlua::Result<Value> {
        let child = self
            .ctx
            .world
            .borrow()
            .instances()
            .find_first_child(self.id, name, false);
        match child {
            Some(child) => scripting::instance_value(lua, &self.ctx, child),
            None => Err(crate::scripting::access::not_a_member(
                name,
                self.class_name(),
            )),
        }
    }
}

macro_rules! astra_settings_reading {
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            use crate::scripting::values::{AstraArgs, AstraReturn};
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                let mut view = crate::world_api::SettingsRef::of(&world);
                let call: fn(&mut crate::world_api::SettingsRef<'_>, ($($arg,)*))
                    -> Result<$ret, crate::world_api::WorldError> = $call;
                call(&mut view, args).map_err(|error| {
                    crate::scripting::view_members::method_error($name, error)
                })?
            };
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}
use astra_settings_reading;

macro_rules! astra_settings_method {
    ($methods:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        astra_settings_method!($methods; method $name, $call, ($($arg,)*), $ret);
    };
    ($methods:ident; method $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $methods.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            use crate::scripting::values::{AstraArgs, AstraReturn};
            let args = <($($arg,)*) as AstraArgs>::from_astra(astra, &this.ctx)?;
            let returned: $ret = {
                let mut world = this.ctx.world.borrow_mut();
                let mut view = crate::world_api::SettingsMut::of(&mut world);
                let call: fn(&mut crate::world_api::SettingsMut<'_>, ($($arg,)*))
                    -> Result<$ret, crate::world_api::WorldError> = $call;
                call(&mut view, args).map_err(|error| {
                    crate::scripting::view_members::method_error($name, error)
                })?
            };
            AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}
use astra_settings_method;
