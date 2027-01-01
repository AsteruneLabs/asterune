#[derive(Clone, Copy)]
pub struct NavigationRef<'w> {
    #[allow(dead_code)]
    world: &'w crate::world::World,
}

impl<'w> NavigationRef<'w> {
    pub(crate) fn of(
        world: &'w crate::world::World,
        id: crate::instance::InstanceId,
    ) -> Result<Self, super::WorldError> {
        match world.node(id) {
            Some(node) if node.class == crate::instance::ClassId::Navigation => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Navigation")),
        }
    }
}

pub struct NavigationMut<'w> {
    world: &'w mut crate::world::World,
    id: Option<crate::instance::InstanceId>,
}

impl<'w> NavigationMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut crate::world::World, id: crate::instance::InstanceId) -> Self {
        Self {
            world,
            id: Some(id),
        }
    }

    fn checked(&self) -> Result<(), super::WorldError> {
        if !crate::world::navigation::is_available() {
            return Err(super::WorldError::Refused {
                operation: "CreatePath",
                reason: "this build has no navigation module".into(),
            });
        }
        match self.id {
            Some(id) => NavigationRef::of(self.world, id).map(|_| ()),
            None => Ok(()),
        }
    }
}

#[asterune_macros::api(class = "Navigation", family = "pathfinding_service.paths", read = NavigationRef)]
impl NavigationMut<'_> {
    /// A path for an agent `agent` describes (its size, what it can do and
    /// what each area costs it; a person-sized walker when none). Search it
    /// with `WorldEdit::compute_path`; Rust lets go of it with
    /// `WorldEdit::release_path`, Astra when the path is collected.
    #[api(
        method = "CreatePath", args = "agentParameters", arg_types = "AgentParameters?",
        returns = "Path", parallel = "SerialOnly", reflect = method("CreatePath")
    )]
    pub fn create_path(
        &mut self,
        agent: Option<crate::world::navigation::NavAgent>,
    ) -> Result<crate::world::paths::PathId, crate::world_api::WorldError> {
        self.checked()?;
        let agent = agent.unwrap_or_default().checked().map_err(|reason| {
            crate::world_api::WorldError::Invalid {
                property: "CreatePath:",
                reason,
            }
        })?;
        Ok(self.world.create_path(agent))
    }
}

impl super::WorldEdit<'_> {
    pub fn pathfinding_mut(&mut self) -> NavigationMut<'_> {
        NavigationMut {
            world: self.world,
            id: None,
        }
    }
}
