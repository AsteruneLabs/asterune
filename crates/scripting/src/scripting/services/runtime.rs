use mlua::{Function, MetaMethod, UserData, UserDataFields, UserDataMethods};

use crate::scripting::context::{Ctx, RenderBinding, RunPhase};
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::signals::{LuaSignal, VmFunction};
use crate::scripting::systems::report;
use crate::shared_state::Shared;

pub(crate) struct LuaTime {
    pub(crate) ctx: Ctx,
}

macro_rules! astra_run_member {
    ($target:ident; property $name:literal, $get:path, $set:path) => {
        astra_run_member!($target; property_read $name, $get);
        $target.add_field_method_set($name, move |_, this, value| {
            let value = crate::scripting::values::AstraIn::from_astra_in(value, &this.ctx)?;
            let mut world = this.ctx.world.borrow_mut();
            $set(&mut crate::world_api::TimeMut::of(&mut world), value)
                .map_err(|error| crate::scripting::view_members::refused($name, error))
        });
    };
    ($target:ident; property_read $name:literal, $get:path) => {
        $target.add_field_method_get($name, move |lua, this| {
            let value = {
                let world = this.ctx.world.borrow();
                $get(&crate::world_api::TimeRef::of(&world))
            };
            crate::scripting::values::AstraOut::to_astra_out(value, lua, &this.ctx)
        });
    };
    ($target:ident; method_read $($rest:tt)*) => {};
}

macro_rules! astra_run_method {
    ($target:ident; property $($rest:tt)*) => {};
    ($target:ident; property_read $($rest:tt)*) => {};
    ($target:ident; method_read $name:literal, $call:expr, ($($arg:ty,)*), $ret:ty) => {
        $target.add_method($name, |lua, this, astra: <($($arg,)*) as crate::scripting::values::AstraArgs>::Astra| {
            let args = <($($arg,)*) as crate::scripting::values::AstraArgs>::from_astra(astra, &this.ctx)?;
            let call: fn(&mut crate::world_api::TimeRef<'_>, ($($arg,)*)) -> Result<$ret, crate::world_api::WorldError> = $call;
            let returned: $ret = {
                let world = this.ctx.world.borrow();
                call(&mut crate::world_api::TimeRef::of(&world), args)
                    .map_err(|error| crate::scripting::view_members::method_refused($name, error))?
            };
            crate::scripting::values::AstraReturn::to_astra_return(returned, lua, &this.ctx)
        });
    };
}

impl UserData for LuaTime {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        let fields = &mut PhaseGate::new(fields);
        add_universal_instance_fields(fields);
        fields.add_field_method_get("Name", |_, _| Ok("Time"));
        fields.add_field_method_get("ClassName", |_, _| Ok("Time"));
        {
            use crate::world_api::{TimeMut, TimeRef};
            crate::world_api::time_step!(astra_run_member, fields);
            crate::world_api::time_state!(astra_run_member, fields);
        }
        for (name, phase) in [
            ("Render", RunPhase::Render),
            ("BeforeAnimation", RunPhase::BeforeAnimation),
            ("BeforeSimulation", RunPhase::BeforeSimulation),
            ("Update", RunPhase::Update),
            ("PhysicsStep", RunPhase::PhysicsStep),
            ("AfterPhysicsStep", RunPhase::AfterPhysicsStep),
        ] {
            fields.add_field_method_get(name, move |_, this| {
                if phase == RunPhase::Render && !this.ctx.is_client() {
                    return Err(mlua::Error::runtime(
                        "Render can only be used from local scripts",
                    ));
                }
                Ok(LuaSignal {
                    hub: this.ctx.run_phase_hub(phase).clone(),
                })
            });
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        {
            use crate::world_api::TimeRef;
            crate::world_api::time_state!(astra_run_method, methods);
        }
        methods.add_method("GetSchedule", |lua, this, ()| {
            let report = this.ctx.schedule_report(this.ctx.frame_role());
            report::to_lua(lua, &this.ctx, &report)
        });
        methods.add_method(
            "BindRender",
            |lua, this, (priority, callback): (i32, Function)| {
                if !this.ctx.is_client() {
                    return Err(mlua::Error::runtime(
                        "BindRender can only be used from local scripts",
                    ));
                }
                let id = this.ctx.next_render_binding.update(|id| id + 1);
                this.ctx
                    .bound_render_steps
                    .borrow_mut()
                    .push(RenderBinding {
                        id,
                        priority,
                        callback: VmFunction::from_caller(lua, callback),
                    });
                Ok(LuaRenderBinding {
                    bindings: this.ctx.bound_render_steps.clone(),
                    id,
                })
            },
        );
    }
}

#[derive(Clone)]
pub(crate) struct LuaRenderBinding {
    bindings: Shared<Vec<RenderBinding>>,
    id: u64,
}

impl UserData for LuaRenderBinding {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "RenderBinding");
        fields.add_field_method_get("Connected", |_, this| {
            Ok(this
                .bindings
                .borrow()
                .iter()
                .any(|bound| bound.id == this.id))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Disconnect", |_, this, ()| {
            this.bindings
                .borrow_mut()
                .retain(|bound| bound.id != this.id);
            Ok(())
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("RenderBinding"));
    }
}
