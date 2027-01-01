use super::component_view::component_view;
use super::{Handle, WorldError};
use crate::instance::{InstanceId, PartLinkComponent};

component_view!(
    PartLinkRef,
    PartLinkMut,
    PartLinkComponent,
    "Weld",
    part_link,
    part_link_mut
);

impl PartLinkRef<'_> {
    fn part(&self, id: Option<InstanceId>) -> Option<Handle<super::Object>> {
        id.map(|id| Handle::new(self.world.scene_id(), id))
    }
    pub fn object0(&self) -> Option<Handle<super::Object>> {
        self.part(self.component.object0)
    }
    pub fn object1(&self) -> Option<Handle<super::Object>> {
        self.part(self.component.object1)
    }
    pub fn enabled(&self) -> bool {
        self.component.enabled
    }
}

impl PartLinkMut<'_> {
    fn edit(
        &mut self,
        member: &'static str,
        change: impl FnOnce(&mut PartLinkComponent),
    ) -> Result<(), WorldError> {
        let id = self.id;
        let Some(link) = self
            .world
            .instances_mut()
            .component_mut::<PartLinkComponent>(id)
        else {
            return Err(super::component_view::wrong(self.world, id, "Weld"));
        };
        let before = (link.object0, link.object1, link.enabled);
        change(link);
        if (link.object0, link.object1, link.enabled) != before {
            link.captured = None;
            self.world.instances_mut().notify_changed(id, member);
        }
        Ok(())
    }

    fn part(&self, part: Option<Handle<super::Object>>) -> Result<Option<InstanceId>, WorldError> {
        part.map(|part| super::handle::resolve(self.world, part))
            .transpose()
    }
}

#[asterune_macros::api(class = "Weld", family = "part_link.link", read = PartLinkRef)]
impl PartLinkMut<'_> {
    /// The first part it links: a BasePart or nil.
    #[api(
        property = "Object0", get = object0, replicate, changed,
        reflect = property("Object0", Variant::Instance(None))
    )]
    pub fn set_object0(
        &mut self,
        part: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let part = self.part(part)?;
        self.edit("Object0", |link| link.object0 = part)
    }

    /// The second part it links: a BasePart or nil.
    #[api(
        property = "Object1", get = object1, replicate, changed,
        reflect = property("Object1", Variant::Instance(None))
    )]
    pub fn set_object1(
        &mut self,
        part: Option<crate::world_api::Handle<crate::world_api::Object>>,
    ) -> Result<(), WorldError> {
        let part = self.part(part)?;
        self.edit("Object1", |link| link.object1 = part)
    }

    /// Whether it links them (switching it on links them where they are).
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true)).in_category(PropertyCategory::Behavior)
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.edit("Enabled", |link| link.enabled = enabled)
    }
}

#[asterune_macros::api(class = "Weld", family = "part_link.state", read = PartLinkRef)]
impl PartLinkRef<'_> {
    /// Whether it holds now: switched on, between two different parts that
    /// are both still there.
    #[api(
        property = "Active", read_only,
        reflect = property("Active", Variant::Bool(false)).read_only()
    )]
    pub fn active(&self) -> bool {
        let link = self.component;
        let present =
            |part: Option<InstanceId>| part.is_some_and(|id| self.world.object(id).is_some());
        link.enabled
            && present(link.object0)
            && present(link.object1)
            && link.object0 != link.object1
    }
}
