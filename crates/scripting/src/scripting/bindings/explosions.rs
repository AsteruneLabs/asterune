use mlua::UserDataFields;

use crate::scripting::instances::tree::LuaTreeInstance;
use crate::world_api::{ExplosionMut, ExplosionRef};

macro_rules! astra_explosion_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        explosion_property(
            $fields,
            $name,
            |blast| $get(blast),
            |blast, value| $set(blast, value),
        );
    };
}

fn explosion_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaTreeInstance>,
    V: crate::scripting::values::AstraValue + 'static,
    G: for<'a> Fn(&ExplosionRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut ExplosionMut<'w>, V) -> Result<(), crate::world_api::WorldError>
        + Send
        + Sync
        + 'static,
{
    use crate::scripting::bindings::shared::view_error;
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let blast = ExplosionRef::of(&world, this.id).map_err(|error| view_error(name, error))?;
        Ok(get(&blast).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut ExplosionMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(|error| view_error(name, error))
    });
}

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    crate::scripting::instances::class_dispatch::for_class("Explosion", || {
        crate::world_api::explosion_blast!(astra_explosion_property, fields);
        crate::world_api::explosion_spin!(astra_explosion_property, fields);
    });
    crate::scripting::instances::class_dispatch::for_class("Explosion", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::ExplosionRef;
        crate::world_api::explosion_signals!(
            astra_view,
            fields,
            ExplosionRef<'_>,
            ExplosionMut<'_>
        );
    });
}
