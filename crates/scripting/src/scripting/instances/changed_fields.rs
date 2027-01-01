use std::cell::Cell;

use mlua::{FromLua, IntoLua, Lua, UserDataFields};

use crate::scripting::instances::universal::InstanceHandle;

thread_local! {
    static JOURNALED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn journaled_by_operation<T>(register: impl FnOnce() -> T) -> T {
    let outer = JOURNALED.replace(true);
    let result = register();
    JOURNALED.set(outer);
    result
}

pub(crate) struct ChangedFields<'a, F>(pub(crate) &'a mut F);

impl<T: InstanceHandle, F: UserDataFields<T>> UserDataFields<T> for ChangedFields<'_, F> {
    fn add_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.0.add_field(name, value);
    }

    fn add_field_method_get<M, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&Lua, &T) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        self.0.add_field_method_get(name, method);
    }

    fn add_field_method_set<M, A>(&mut self, name: impl ToString, mut method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        if JOURNALED.get() {
            self.0.add_field_method_set(name, method);
            return;
        }
        let name = name.to_string();
        let key = property_name(&name);
        self.0.add_field_method_set(name, move |lua, this, value| {
            let before = this.handle_ctx().world.borrow().instances().event_count();
            method(lua, this, value)?;
            let id = this.handle_id()?;
            let mut world = this.handle_ctx().world.borrow_mut();
            let instances = world.instances_mut();
            if !instances.changed_since(before, id, key) {
                instances.notify_changed(id, key);
            }
            Ok(())
        });
    }

    fn add_field_function_get<M, R>(&mut self, name: impl ToString, function: M)
    where
        M: Fn(&Lua, mlua::AnyUserData) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        self.0.add_field_function_get(name, function);
    }

    fn add_field_function_set<M, A>(&mut self, name: impl ToString, function: M)
    where
        M: FnMut(&Lua, mlua::AnyUserData, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        self.0.add_field_function_set(name, function);
    }

    fn add_meta_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.0.add_meta_field(name, value);
    }

    fn add_meta_field_with<M, R>(&mut self, name: impl ToString, f: M)
    where
        M: FnOnce(&Lua) -> mlua::Result<R> + 'static,
        R: IntoLua,
    {
        self.0.add_meta_field_with(name, f);
    }
}

fn property_name(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<Option<std::collections::HashSet<&'static str>>> =
        std::sync::Mutex::new(None);
    let mut names = NAMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let names = names.get_or_insert_with(Default::default);
    if let Some(found) = names.get(name) {
        return found;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(leaked);
    leaked
}
