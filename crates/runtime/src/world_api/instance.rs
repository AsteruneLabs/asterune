use super::{Handle, WorldError};
use crate::instance::{AncestorQuery, ArenaError, InstanceId};
#[allow(unused_imports)]
use crate::reflection::Variant;
use crate::world::World;

fn attribute_refused(name: &str, error: ArenaError) -> Option<WorldError> {
    let reason = match error {
        ArenaError::InvalidAttributeName => format!(
            "'{name}' is not a valid attribute name: use up to 100 characters of \
             [A-Za-z0-9_], not beginning with the reserved prefix AST"
        ),
        ArenaError::InvalidAttributeValue => format!(
            "'{name}' cannot hold that value: an attribute holds a primitive, a vector, a \
             colour, a Transform, a UDim, a range, a sequence or an Instance"
        ),
        _ => return None,
    };
    Some(WorldError::Refused {
        operation: "SetAttribute",
        reason,
    })
}

#[derive(Clone, Copy)]
pub struct InstanceRef<'w> {
    world: &'w World,
    id: InstanceId,
}

impl<'w> InstanceRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        Ok(Self { world, id })
    }

    pub fn handle(&self) -> crate::world_api::Handle<crate::world_api::Instance> {
        Handle::new(self.world.scene_id(), self.id)
    }

    fn handle_of(&self, id: InstanceId) -> crate::world_api::Handle<crate::world_api::Instance> {
        Handle::new(self.world.scene_id(), id)
    }

    fn handles(
        &self,
        ids: impl IntoIterator<Item = InstanceId>,
    ) -> Vec<crate::world_api::Handle<crate::world_api::Instance>> {
        ids.into_iter().map(|id| self.handle_of(id)).collect()
    }

    pub fn name(&self) -> String {
        self.world
            .node(self.id)
            .map(|node| node.name.clone())
            .unwrap_or_default()
    }

    pub fn parent(&self) -> Option<crate::world_api::Handle<crate::world_api::Instance>> {
        let parent = self.world.node(self.id)?.parent?;
        Some(self.handle_of(parent))
    }

    pub fn archivable(&self) -> bool {
        self.world.node(self.id).is_some_and(|node| node.archivable)
    }
}

pub struct InstanceMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> InstanceMut<'w> {
    pub(crate) fn of(world: &'w mut World, id: InstanceId) -> Result<Self, WorldError> {
        Ok(Self { world, id })
    }

    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    pub fn read(&self) -> InstanceRef<'_> {
        InstanceRef {
            world: self.world,
            id: self.id,
        }
    }

    fn gone(&self) -> WorldError {
        WorldError::Gone {
            class: "Instance",
            id: self.id,
        }
    }
}

#[asterune_macros::api(class = "Instance", family = "instance.identity", read = crate::world_api::InstanceRef)]
impl InstanceMut<'_> {
    /// Instance name.
    #[api(
        property = "Name", get = name, replicate, changed,
        reflect = property("Name", Variant::String(id.name().into()))
    )]
    pub fn set_name(&mut self, name: String) -> Result<(), WorldError> {
        let gone = self.gone();
        self.world
            .instances_mut()
            .set_name(self.id, name)
            .map_err(|_| gone)
    }

    /// Parent in the instance tree. The class schema restricts valid parents. Pass nil to detach.
    #[api(
        property = "Parent", get = parent, replicate, changed,
        reflect = property("Parent", Variant::Instance(None))
    )]
    pub fn set_parent(
        &mut self,
        parent: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<(), WorldError> {
        let parent = parent
            .map(|parent| super::handle::resolve(self.world, parent))
            .transpose()?;
        self.world
            .try_set_instance_parent(self.id, parent)
            .map_err(|refusal| WorldError::Refused {
                operation: "set Parent",
                reason: refusal.reason(),
            })
    }

    /// Includes the instance in saves and `Clone` operations.
    #[api(
        property = "Archivable", get = archivable, replicate,
        reflect = property("Archivable", Variant::Bool(true))
    )]
    pub fn set_archivable(&mut self, archivable: bool) -> Result<(), WorldError> {
        let gone = self.gone();
        self.world.node_mut(self.id).ok_or(gone)?.archivable = archivable;
        Ok(())
    }
}

#[asterune_macros::api(class = "Instance", family = "instance.queries", read = crate::world_api::InstanceRef)]
impl InstanceRef<'_> {
    /// Class name. Returns `Instance` after destruction.
    #[api(property = "ClassName", read_only)]
    pub fn class_name(&self) -> String {
        self.world
            .node(self.id)
            .map(|node| node.class.name())
            .unwrap_or("Instance")
            .to_owned()
    }

    /// Returns true if the instance belongs to `className` or a subclass.
    #[api(method = "IsA", args = "className", parallel = "ReadParallel")]
    pub fn is_a(&self, class: String) -> Result<bool, WorldError> {
        Ok(self
            .world
            .node(self.id)
            .is_some_and(|node| node.class.is_a(&class)))
    }

    /// Returns the first child named `name`. Recursive searches visit descendants breadth first.
    #[api(
        method = "FindFirstChild",
        args = "name, recursive",
        arg_types = "string, boolean?",
        parallel = "ReadParallel"
    )]
    pub fn find_first_child(
        &self,
        name: String,
        recursive: Option<bool>,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let found =
            self.world
                .instances()
                .find_first_child(self.id, &name, recursive.unwrap_or(false));
        Ok(found.map(|id| self.handle_of(id)))
    }

    /// Returns the first direct child whose class exactly matches `className`.
    #[api(
        method = "FindFirstChildOfClass",
        args = "className",
        parallel = "ReadParallel"
    )]
    pub fn find_first_child_of_class(
        &self,
        class: String,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let world = self.world;
        let found = world
            .data_model
            .reflection
            .class(&class)
            .map(|class| class.id)
            .and_then(|class| {
                world
                    .instances()
                    .find_first_child_of_class(self.id, class, false)
            });
        Ok(found.map(|id| self.handle_of(id)))
    }

    /// Returns the first child of `className` or a subclass. Set `recursive` to search all
    /// descendants.
    #[api(
        method = "FindFirstChildWhichIsA",
        args = "className, recursive",
        arg_types = "string, boolean?",
        parallel = "ReadParallel"
    )]
    pub fn find_first_child_which_is_a(
        &self,
        class: String,
        recursive: Option<bool>,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let found = self.world.instances().find_first_child_which_is_a(
            self.id,
            &class,
            recursive.unwrap_or(false),
        );
        Ok(found.map(|id| self.handle_of(id)))
    }

    /// Returns the nearest ancestor named `name`.
    #[api(method = "FindFirstAncestor", args = "name", parallel = "ReadParallel")]
    pub fn find_first_ancestor(
        &self,
        name: String,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let found = self
            .world
            .instances()
            .find_first_ancestor(self.id, AncestorQuery::Named(&name));
        Ok(found.map(|id| self.handle_of(id)))
    }

    /// Returns the nearest ancestor whose class exactly matches `className`.
    #[api(
        method = "FindFirstAncestorOfClass",
        args = "className",
        parallel = "ReadParallel"
    )]
    pub fn find_first_ancestor_of_class(
        &self,
        class: String,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let found = self
            .world
            .instances()
            .find_first_ancestor(self.id, AncestorQuery::OfClass(&class));
        Ok(found.map(|id| self.handle_of(id)))
    }

    /// Returns the nearest ancestor of `className` or a subclass.
    #[api(
        method = "FindFirstAncestorWhichIsA",
        args = "className",
        parallel = "ReadParallel"
    )]
    pub fn find_first_ancestor_which_is_a(
        &self,
        class: String,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let found = self
            .world
            .instances()
            .find_first_ancestor(self.id, AncestorQuery::WhichIsA(&class));
        Ok(found.map(|id| self.handle_of(id)))
    }

    /// Returns the first descendant named `name`.
    #[api(
        method = "FindFirstDescendant",
        args = "name",
        parallel = "ReadParallel"
    )]
    pub fn find_first_descendant(
        &self,
        name: String,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        let found = self
            .world
            .instances()
            .find_first_child(self.id, &name, true);
        Ok(found.map(|id| self.handle_of(id)))
    }

    /// Returns direct children in tree order.
    #[api(
        method = "GetChildren",
        returns = "{ Instance }",
        parallel = "ReadParallel"
    )]
    pub fn get_children(
        &self,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        Ok(self.handles(self.world.instances().children(self.id)))
    }

    /// Returns all descendants in depth-first order.
    #[api(
        method = "GetDescendants",
        returns = "{ Instance }",
        parallel = "ReadParallel"
    )]
    pub fn get_descendants(
        &self,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Instance>>, WorldError> {
        Ok(self.handles(self.world.instances().descendants(self.id)))
    }

    /// Returns the path from the root with names separated by dots.
    #[api(method = "GetFullName", parallel = "ReadParallel")]
    pub fn get_full_name(&self) -> Result<String, WorldError> {
        Ok(self
            .world
            .instances()
            .full_name(self.id)
            .unwrap_or_default())
    }

    /// Returns true if the instance lies below `ancestor` in the tree. A nil ancestor always
    /// returns false.
    #[api(
        method = "IsDescendantOf",
        args = "ancestor",
        arg_types = "Instance",
        parallel = "ReadParallel"
    )]
    pub fn is_descendant_of(
        &self,
        ancestor: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<bool, WorldError> {
        Ok(ancestor.is_some_and(|ancestor| {
            self.world
                .instances()
                .is_descendant_of(self.id, ancestor.id())
        }))
    }

    /// Returns true if `descendant` lies below this instance in the tree.
    #[api(
        method = "IsAncestorOf",
        args = "descendant",
        arg_types = "Instance",
        parallel = "ReadParallel"
    )]
    pub fn is_ancestor_of(
        &self,
        descendant: Option<crate::world_api::Handle<crate::world_api::Instance>>,
    ) -> Result<bool, WorldError> {
        Ok(descendant.is_some_and(|descendant| {
            self.world
                .instances()
                .is_descendant_of(descendant.id(), self.id)
        }))
    }

    /// Returns the named attribute if present.
    #[api(
        method = "GetAttribute",
        args = "attribute",
        returns = "AttributeValue?",
        parallel = "ReadParallel"
    )]
    pub fn get_attribute(
        &self,
        name: String,
    ) -> Result<Option<crate::reflection::Variant>, WorldError> {
        Ok(self.world.instances().attribute(self.id, &name).cloned())
    }

    /// Returns all attributes keyed by name.
    #[api(
        method = "GetAttributes",
        returns = "{ [string]: AttributeValue }",
        parallel = "ReadParallel"
    )]
    pub fn get_attributes(&self) -> Result<crate::world_api::Attributes, WorldError> {
        Ok(crate::world_api::Attributes(
            self.world
                .instances()
                .attributes(self.id)
                .into_iter()
                .collect(),
        ))
    }

    /// Returns true after destruction. Writes through stale handles fail.
    #[api(method = "IsDestroyed", parallel = "ReadParallel")]
    pub fn is_destroyed(&self) -> Result<bool, WorldError> {
        Ok(self.world.node(self.id).is_none())
    }

    /// Returns true if the instance has `tag`.
    #[api(method = "HasTag", args = "tag", parallel = "ReadParallel")]
    pub fn has_tag(&self, tag: String) -> Result<bool, WorldError> {
        Ok(self.world.instances().has_tag(self.id, &tag))
    }

    /// Returns the GUID with the last `scopeLength` hexadecimal digits of the scope (default 4).
    /// Returns an empty string after destruction.
    #[api(
        method = "GetDebugId",
        args = "scopeLength",
        returns = "string",
        parallel = "ReadParallel"
    )]
    pub fn get_debug_id(&self, scope_length: Option<i64>) -> Result<String, WorldError> {
        Ok(match self.world.instances().guid(self.id) {
            Some(guid) => guid.readable_string(scope_length.unwrap_or(4).max(0) as usize),
            None => String::new(),
        })
    }

    /// Returns the tags assigned to this instance.
    #[api(method = "GetTags", returns = "{ string }", parallel = "ReadParallel")]
    pub fn get_tags(&self) -> Result<Vec<String>, WorldError> {
        Ok(self.world.instances().tags(self.id))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DestroyOptions {
    pub after: Option<f64>,
}

#[asterune_macros::api(class = "Instance", family = "instance.edits", read = crate::world_api::InstanceRef)]
impl InstanceMut<'_> {
    /// Destroys the instance and its descendants immediately or after `After` seconds. Destruction
    /// invalidates their handles.
    #[api(
        method = "Destroy",
        args = "options",
        arg_types = "{ After: number? }?",
        parallel = "SerialOnly"
    )]
    pub fn destroy_with(
        &mut self,
        options: Option<crate::world_api::DestroyOptions>,
    ) -> Result<(), WorldError> {
        match options.and_then(|options| options.after) {
            Some(after) if after > 0.0 => self.destroy_after(after),
            _ => self.destroy(),
        }
    }

    pub fn destroy(&mut self) -> Result<(), WorldError> {
        let gone = self.gone();
        if self.world.return_to_pool(self.id) {
            return Ok(());
        }
        self.world
            .instances_mut()
            .destroy(self.id)
            .map_err(|_| gone)
    }

    pub fn destroy_after(&mut self, seconds: f64) -> Result<(), WorldError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(WorldError::Invalid {
                property: "Destroy's After",
                reason: "is a number of seconds, 0 or more".into(),
            });
        }
        if self.world.node(self.id).is_none() {
            return Err(self.gone());
        }
        self.world.destroy_after(self.id, seconds);
        Ok(())
    }

    /// Returns an unparented copy of the subtree. Internal references point to the corresponding
    /// copies.
    #[api(method = "Clone", returns = "Instance", parallel = "SerialOnly")]
    pub fn clone_instance(
        &mut self,
    ) -> Result<crate::world_api::Handle<crate::world_api::Instance>, WorldError> {
        let copy = self
            .world
            .instances_mut()
            .clone_subtree(self.id)
            .map_err(|_| WorldError::Refused {
                operation: "Clone",
                reason: "the instance cannot be cloned".into(),
            })?;
        Ok(Handle::new(self.world.scene_id(), copy))
    }

    /// Destroys all child subtrees.
    #[api(method = "ClearAllChildren", parallel = "SerialOnly")]
    pub fn clear_all_children(&mut self) -> Result<(), WorldError> {
        let gone = self.gone();
        self.world
            .instances_mut()
            .clear_all_children(self.id)
            .map_err(|_| gone)
    }

    /// Sets the named attribute. Pass `Variant::Nil` to remove it.
    #[api(
        method = "SetAttribute",
        args = "attribute, value",
        arg_types = "string, AttributeValue?",
        parallel = "SerialOnly"
    )]
    pub fn set_attribute(
        &mut self,
        name: String,
        value: crate::reflection::Variant,
    ) -> Result<(), WorldError> {
        self.world
            .instances_mut()
            .set_attribute(self.id, &name, value)
            .map_err(|error| attribute_refused(&name, error).unwrap_or_else(|| self.gone()))
    }

    /// Adds `tag` if absent.
    #[api(method = "AddTag", args = "tag", parallel = "SerialOnly")]
    pub fn add_tag(&mut self, tag: String) -> Result<(), WorldError> {
        self.world
            .instances_mut()
            .add_tag(self.id, &tag)
            .map(|_| ())
            .map_err(|error| match error {
                ArenaError::InvalidTagName => WorldError::Refused {
                    operation: "AddTag",
                    reason: "expects a non-empty tag".into(),
                },
                _ => self.gone(),
            })
    }

    /// Removes `tag` if present.
    #[api(method = "RemoveTag", args = "tag", parallel = "SerialOnly")]
    pub fn remove_tag(&mut self, tag: String) -> Result<(), WorldError> {
        let gone = self.gone();
        self.world
            .instances_mut()
            .remove_tag(self.id, &tag)
            .map(|_| ())
            .map_err(|_| gone)
    }

    /// Removes all tags from the instance.
    #[api(method = "ClearTags", parallel = "SerialOnly")]
    pub fn clear_tags(&mut self) -> Result<(), WorldError> {
        let gone = self.gone();
        self.world
            .instances_mut()
            .remove_all_tags(self.id)
            .map_err(|_| gone)
    }
}

#[asterune_macros::api(class = "Instance", family = "instance.signals", read = crate::world_api::InstanceRef)]
impl InstanceRef<'_> {
    /// Reports the name of the property that changed.
    #[api(event = "Changed", args = "property")]
    pub fn changed(event: &crate::world_api::InstanceEvent) -> Option<(String,)> {
        match event {
            crate::world_api::InstanceEvent::Changed { property, .. } => Some((property.clone(),)),
            _ => None,
        }
    }

    /// Reports the instance that moved and its new parent when this instance or an ancestor moves.
    #[api(event = "AncestryChanged", args = "child, parent")]
    pub fn ancestry_changed(
        event: &crate::world_api::InstanceEvent,
    ) -> Option<(
        crate::world_api::Handle<crate::world_api::Instance>,
        Option<crate::world_api::Handle<crate::world_api::Instance>>,
    )> {
        match event {
            crate::world_api::InstanceEvent::AncestryChanged { instance, parent } => {
                Some((*instance, *parent))
            }
            _ => None,
        }
    }

    /// Fires when a direct child joins the instance.
    #[api(event = "ChildAdded", args = "child")]
    pub fn child_added(
        event: &crate::world_api::InstanceEvent,
    ) -> Option<(crate::world_api::Handle<crate::world_api::Instance>,)> {
        match event {
            crate::world_api::InstanceEvent::ChildAdded { child, .. } => Some((*child,)),
            _ => None,
        }
    }

    /// Fires when a direct child leaves the instance.
    #[api(event = "ChildRemoved", args = "child")]
    pub fn child_removed(
        event: &crate::world_api::InstanceEvent,
    ) -> Option<(crate::world_api::Handle<crate::world_api::Instance>,)> {
        match event {
            crate::world_api::InstanceEvent::ChildRemoved { child, .. } => Some((*child,)),
            _ => None,
        }
    }

    /// Fires when an instance enters this subtree.
    #[api(event = "DescendantAdded", args = "descendant")]
    pub fn descendant_added(
        event: &crate::world_api::InstanceEvent,
    ) -> Option<(crate::world_api::Handle<crate::world_api::Instance>,)> {
        match event {
            crate::world_api::InstanceEvent::DescendantAdded { descendant, .. } => {
                Some((*descendant,))
            }
            _ => None,
        }
    }

    /// Fires just before a descendant leaves this subtree.
    #[api(event = "DescendantRemoving", args = "descendant")]
    pub fn descendant_removing(
        event: &crate::world_api::InstanceEvent,
    ) -> Option<(crate::world_api::Handle<crate::world_api::Instance>,)> {
        match event {
            crate::world_api::InstanceEvent::DescendantRemoving { descendant, .. } => {
                Some((*descendant,))
            }
            _ => None,
        }
    }

    /// Reports the name of the attribute that changed.
    #[api(event = "AttributeChanged", args = "attribute")]
    pub fn attribute_changed(event: &crate::world_api::InstanceEvent) -> Option<(String,)> {
        match event {
            crate::world_api::InstanceEvent::AttributeChanged { attribute, .. } => {
                Some((attribute.clone(),))
            }
            _ => None,
        }
    }

    /// Fires when destruction begins.
    #[api(event = "Destroying")]
    pub fn destroying(event: &crate::world_api::InstanceEvent) -> Option<()> {
        matches!(event, crate::world_api::InstanceEvent::Destroyed { .. }).then_some(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attributes(pub Vec<(String, crate::reflection::Variant)>);

impl<'w> super::WorldRead<'w> {
    pub fn instance<T: super::Class>(
        &self,
        handle: Handle<T>,
    ) -> Result<InstanceRef<'w>, WorldError> {
        let id = self.resolve(handle)?;
        InstanceRef::of(self.world, id)
    }
}

impl super::WorldEdit<'_> {
    pub fn instance_mut<T: super::Class>(
        &mut self,
        handle: Handle<T>,
    ) -> Result<InstanceMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        InstanceMut::of(self.world, id)
    }
}
