use crate::instance::{ComponentData, InstanceId, InstanceNode};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::shared_state::{WorldLockRead, WorldLockWrite};

pub(crate) type NodeRef<'a> = WorldLockRead<'a, InstanceNode>;

pub(crate) type NodeMut<'a> = WorldLockWrite<'a, InstanceNode>;

pub(crate) type ComponentRef<'a, T> = WorldLockRead<'a, T>;

impl Ctx {
    pub(crate) fn node(&self, id: InstanceId) -> mlua::Result<NodeRef<'_>> {
        WorldLockRead::try_map(self.world.borrow(), |world| world.node(id)).map_err(|_| destroyed())
    }

    pub(crate) fn node_mut(&self, id: InstanceId) -> mlua::Result<NodeMut<'_>> {
        WorldLockWrite::try_map(self.world.borrow_mut(), |world| world.node_mut(id))
            .map_err(|_| destroyed())
    }

    pub(crate) fn component<T: ComponentData>(
        &self,
        id: InstanceId,
        member: &str,
    ) -> mlua::Result<ComponentRef<'_, T>> {
        WorldLockRead::try_map(self.world.borrow(), |world| {
            world.instances().component::<T>(id)
        })
        .map_err(|world| match world.node(id) {
            Some(node) => not_a_member(member, node.class.name()),
            None => destroyed(),
        })
    }
}

pub(crate) fn destroyed() -> mlua::Error {
    mlua::Error::runtime("Instance is destroyed")
}

pub(crate) fn not_a_member(member: &str, class: &str) -> mlua::Error {
    let registry = crate::reflection::ReflectionRegistry::standard();
    let mut names: Vec<&'static str> = Vec::new();
    let mut step = registry.class(class);
    while let Some(descriptor) = step {
        names.extend(descriptor.members.iter().map(|member| member.name));
        step = descriptor.superclass.and_then(|name| registry.class(name));
    }
    let hint = crate::api::did_you_mean_hint(member, names);
    mlua::Error::runtime(format!("{member} is not a valid member of {class}{hint}"))
}

impl LuaTreeInstance {
    pub(crate) fn node(&self) -> mlua::Result<NodeRef<'_>> {
        self.ctx.node(self.id)
    }

    pub(crate) fn node_mut(&self) -> mlua::Result<NodeMut<'_>> {
        self.ctx.node_mut(self.id)
    }

    pub(crate) fn component<T: ComponentData>(
        &self,
        member: &str,
    ) -> mlua::Result<ComponentRef<'_, T>> {
        self.ctx.component(self.id, member)
    }
}
