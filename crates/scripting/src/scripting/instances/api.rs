use bindings::environment::{add_environment_fields, add_environment_methods};
use bindings::material::add_material_fields;
use bindings::terrain::{add_terrain_fields, add_terrain_methods};
use bindings::translation::add_translation_table_methods;
use bindings::vfx::add_vfx_methods;
use mlua::{MetaMethod, UserData, UserDataMethods, Value};

use crate::instance::{ClassId, InstanceId};
use crate::scripting::api_dump::probe::MemberProbe;
use crate::scripting::bindings;
use crate::scripting::constraints::base::{add_constraint_base_fields, add_part_link_fields};
use crate::scripting::constraints::instances::add_constraint_class_fields;
use crate::scripting::gui_instances::add_gui_fields;
use crate::scripting::instances::changed_fields::ChangedFields;
use crate::scripting::instances::scoped_fields::ClassScopedFields;
use crate::scripting::instances::tree::{LuaTreeInstance, property_or_child};
use crate::scripting::instances::universal::{
    add_universal_instance_fields, add_universal_instance_methods,
};
use crate::scripting::parallel::gate::PhaseGate;
use crate::scripting::parallel::library::{
    add_execution_group_fields, add_execution_group_methods,
};

impl UserData for LuaTreeInstance {
    fn register(registry: &mut mlua::UserDataRegistry<Self>) {
        let fields = super::class_dispatch::install(registry, TreeFields);
        super::class_dispatch::install_methods(registry, TreeMethods, &fields);
        Self::add_methods(registry);
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let methods = &mut PhaseGate::new(methods);

        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(this
                .ctx
                .world
                .borrow()
                .node(this.id)
                .map(|n| n.name.clone())
                .unwrap_or_default())
        });
        methods.add_meta_function(
            MetaMethod::Eq,
            |_, (this, other): (mlua::AnyUserData, Value)| {
                fn id_of(value: &mlua::AnyUserData) -> Option<InstanceId> {
                    value.borrow::<LuaTreeInstance>().ok().map(|node| node.id)
                }
                let Value::UserData(other) = other else {
                    return Ok(false);
                };
                Ok(match (id_of(&this), id_of(&other)) {
                    (Some(left), Some(right)) => left == right,
                    _ => false,
                })
            },
        );
        methods.add_meta_method(
            MetaMethod::NewIndex,
            |_, this, (key, _): (String, Value)| -> mlua::Result<()> {
                let class = this
                    .ctx
                    .world
                    .borrow()
                    .node(this.id)
                    .map_or("Instance", |node| node.class.name());
                Err(crate::scripting::access::not_a_member(&key, class))
            },
        );
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: String| {
            let remote_function = || {
                this.ctx.world.borrow().node(this.id).map(|node| node.class)
                    == Some(ClassId::RemoteFunction)
            };
            match key.as_str() {
                "InvokeServer" if remote_function() => {
                    return lua.named_registry_value::<Value>("asterune_invoke_server");
                }
                "InvokeClient" if remote_function() => {
                    return lua.named_registry_value::<Value>("asterune_invoke_client");
                }
                "WaitForChild" => {
                    return lua.named_registry_value::<Value>("asterune_wait_for_child");
                }
                "Invoke"
                    if this.ctx.world.borrow().node(this.id).map(|node| node.class)
                        == Some(ClassId::BindableFunction) =>
                {
                    return lua.named_registry_value::<Value>("asterune_bindable_invoke");
                }
                _ => {}
            }
            property_or_child(lua, &this.ctx, this.id, &key)
        });
    }
}

struct TreeMethods;

impl super::class_dispatch::MethodRegistrar<LuaTreeInstance> for TreeMethods {
    fn register(&self, methods: &mut super::class_dispatch::MethodRecorder<LuaTreeInstance>) {
        let methods = &mut PhaseGate::new(methods);
        add_universal_instance_methods(methods);
        add_terrain_methods(methods);
        bindings::camera_view::add_camera_projection_methods(methods);
        add_execution_group_methods(methods);
        add_vfx_methods(methods);
        add_environment_methods(methods);
        bindings::material::add_material_methods(methods);
        add_translation_table_methods(methods);

        bindings::camera::add_methods(methods);
        bindings::sound::add_methods(methods);
        bindings::animation::add_methods(methods);
        bindings::joints::add_methods(methods);
        bindings::remotes::add_methods(methods);
        bindings::gui::add_methods(methods);
        bindings::shared::add_methods(methods);
        bindings::stats_items::add_methods(methods);
        bindings::foliage::add_methods(methods);
    }
}

struct TreeFields;

pub(crate) fn tree_field_read_only_scopes() -> Vec<(String, &'static str)> {
    super::class_dispatch::read_only_scopes(TreeFields)
}

pub fn tree_field_scopes() -> Vec<(String, &'static str)> {
    super::class_dispatch::scopes(TreeFields)
}

pub(crate) fn tree_method_scopes() -> Vec<(String, &'static str)> {
    super::class_dispatch::method_scopes::<LuaTreeInstance>(TreeMethods)
}

pub(crate) fn probe_tree_fields(probe: &mut MemberProbe<LuaTreeInstance>) {
    super::class_dispatch::probe(probe, TreeFields);
}

pub(crate) fn probe_tree_methods(probe: &mut MemberProbe<LuaTreeInstance>) {
    super::class_dispatch::probe_methods(probe, TreeMethods);
    <LuaTreeInstance as UserData>::add_methods(probe);
}

impl super::class_dispatch::Registrar for TreeFields {
    fn register(&self, fields: &mut super::class_dispatch::Recorder) {
        let fields = &mut PhaseGate::new(fields);
        let fields = &mut ChangedFields(fields);
        add_universal_instance_fields(fields);
        let fields = &mut ClassScopedFields(fields);
        bindings::camera_view::add_camera_projection_fields(fields);
        bindings::foliage::add_fields(fields);
        bindings::rigging::add_fields(fields);
        add_environment_fields(fields);
        bindings::vfx::add_particle_emitter_fields(fields);
        bindings::vfx::add_ribbon_fields(fields);
        add_material_fields(fields);
        add_terrain_fields(fields);
        add_constraint_base_fields(fields);
        add_part_link_fields(fields);
        add_constraint_class_fields(fields);
        crate::scripting::constraints::families::add_constraint_tuning_fields(fields);

        bindings::camera::add_fields(fields);
        bindings::sound::add_fields(fields);
        bindings::scripts::add_fields(fields);
        bindings::animation::add_fields(fields);
        bindings::joints::add_fields(fields);
        bindings::explosions::add_fields(fields);
        bindings::remotes::add_fields(fields);
        bindings::shared::add_fields(fields);
        bindings::stats_items::add_fields(fields);

        add_gui_fields(fields);
        add_execution_group_fields(fields);
    }
}
