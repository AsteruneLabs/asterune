use mlua::{UserDataFields, UserDataMethods};

use crate::instance::ClassId;
use crate::scripting::constraints::base::{constraint_class_matches, shared_constraint_edit};
use crate::scripting::constraints::instances::set_constraint_number;
use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for class in ["Weld", "NoCollisionConstraint"] {
        crate::scripting::instances::class_dispatch::for_class(class, || {
            use crate::scripting::view_members::astra_view;
            use crate::world_api::{PartLinkMut, PartLinkRef};
            crate::world_api::part_link_link!(astra_view, fields, PartLinkRef<'_>, PartLinkMut<'_>);
            crate::world_api::part_link_state!(
                astra_view,
                fields,
                PartLinkRef<'_>,
                PartLinkMut<'_>
            );
        });
    }
    crate::scripting::instances::class_dispatch::for_class("Motor6D", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{MotorMut, MotorRef};
        crate::world_api::motor6d_joint!(astra_view, fields, MotorRef<'_>, MotorMut<'_>);
    });
    fields.add_field_method_set("MaxVelocity", |_, this, value: f32| {
        if constraint_class_matches(&this.ctx, this.id, &[ClassId::AlignPosition]) {
            return shared_constraint_edit(&this.ctx, this.id, "MaxVelocity", |component| {
                set_constraint_number(component, "MaxVelocity", value)
            });
        }
        let class = this.node()?.class;
        Err(crate::scripting::access::not_a_member(
            "MaxVelocity",
            class.name(),
        ))
    });
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    crate::scripting::instances::class_dispatch::for_class("Motor6D", || {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::MotorMut;
        crate::world_api::motor6d_joint!(
            astra_view_method,
            methods,
            crate::world_api::MotorRef<'_>,
            MotorMut<'_>
        );
    });
}
