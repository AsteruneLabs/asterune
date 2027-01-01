use super::{Class, Handle, Instance, WorldEdit, WorldError, WorldRead};
use crate::instance::{ClassId, InstanceId};
use crate::world::World;

pub struct Instances<T: Class = Instance> {
    handles: Vec<Handle<T>>,
    classes: Vec<ClassId>,
}

impl<T: Class> Instances<T> {
    fn found(world: &World, ids: impl IntoIterator<Item = InstanceId>) -> Self {
        let scene = world.scene_id();
        let instances = world.instances();
        let (mut handles, mut classes) = (Vec::new(), Vec::new());
        for id in ids {
            if let Some(node) = instances.get(id)
                && T::matches(node.class)
            {
                handles.push(Handle::new(scene, id));
                classes.push(node.class);
            }
        }
        Self { handles, classes }
    }

    pub fn of<U: Class>(self) -> Instances<U> {
        let (mut handles, mut classes) = (Vec::new(), Vec::new());
        for (handle, class) in self.handles.into_iter().zip(self.classes) {
            if U::matches(class) {
                handles.push(handle.upcast());
                classes.push(class);
            }
        }
        Instances { handles, classes }
    }

    pub fn into_vec(self) -> Vec<Handle<T>> {
        self.handles
    }
}

impl<T: Class> std::ops::Deref for Instances<T> {
    type Target = [Handle<T>];

    fn deref(&self) -> &[Handle<T>] {
        &self.handles
    }
}

impl<T: Class> IntoIterator for Instances<T> {
    type Item = Handle<T>;
    type IntoIter = std::vec::IntoIter<Handle<T>>;

    fn into_iter(self) -> Self::IntoIter {
        self.handles.into_iter()
    }
}

impl<'a, T: Class> IntoIterator for &'a Instances<T> {
    type Item = &'a Handle<T>;
    type IntoIter = std::slice::Iter<'a, Handle<T>>;

    fn into_iter(self) -> Self::IntoIter {
        self.handles.iter()
    }
}

impl<T: Class> std::fmt::Debug for Instances<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(&self.handles).finish()
    }
}

impl<T: Class> PartialEq<&[Handle<T>]> for Instances<T> {
    fn eq(&self, other: &&[Handle<T>]) -> bool {
        self.handles == *other
    }
}

impl<T: Class> PartialEq<Vec<Handle<T>>> for Instances<T> {
    fn eq(&self, other: &Vec<Handle<T>>) -> bool {
        &self.handles == other
    }
}

impl<T: Class, const N: usize> PartialEq<[Handle<T>; N]> for Instances<T> {
    fn eq(&self, other: &[Handle<T>; N]) -> bool {
        self.handles == other
    }
}

fn first_child<T: Class>(
    world: &World,
    parent: InstanceId,
    name: Option<&str>,
) -> Option<InstanceId> {
    let instances = world.instances();
    instances.child_ids(parent).iter().copied().find(|&child| {
        instances
            .get(child)
            .is_some_and(|node| name.is_none_or(|name| node.name == name) && T::matches(node.class))
    })
}

fn first_descendant<T: Class>(
    world: &World,
    root: InstanceId,
    name: Option<&str>,
) -> Option<InstanceId> {
    let instances = world.instances();
    let mut level = vec![root];
    while !level.is_empty() {
        let mut next = Vec::new();
        for parent in level {
            for &child in instances.child_ids(parent) {
                if instances.get(child).is_some_and(|node| {
                    name.is_none_or(|name| node.name == name) && T::matches(node.class)
                }) {
                    return Some(child);
                }
                next.push(child);
            }
        }
        level = next;
    }
    None
}

fn first_ancestor<T: Class>(
    world: &World,
    of: InstanceId,
    name: Option<&str>,
) -> Option<InstanceId> {
    let instances = world.instances();
    let mut at = instances.get(of)?.parent;
    while let Some(id) = at {
        let node = instances.get(id)?;
        if name.is_none_or(|name| node.name == name) && T::matches(node.class) {
            return Some(id);
        }
        at = node.parent;
    }
    None
}

macro_rules! navigation {
    () => {
        pub fn get_children<P: Class>(&self, parent: Handle<P>) -> Instances {
            let world: &World = &*self.world;
            match super::handle::resolve(world, parent) {
                Ok(id) => Instances::found(world, world.instances().child_ids(id).iter().copied()),
                Err(_) => Instances::found(world, []),
            }
        }

        pub fn get_descendants<P: Class>(&self, ancestor: Handle<P>) -> Instances {
            let world: &World = &*self.world;
            match super::handle::resolve(world, ancestor) {
                Ok(id) => Instances::found(world, world.instances().descendants(id)),
                Err(_) => Instances::found(world, []),
            }
        }

        pub fn get_tagged(&self, tag: &str) -> Instances {
            let world: &World = &*self.world;
            Instances::found(world, world.instances().tagged(tag))
        }

        pub fn find_first_child<T: Class>(
            &self,
            parent: Handle<impl Class>,
            name: &str,
        ) -> Result<Option<Handle<T>>, WorldError> {
            let world: &World = &*self.world;
            let parent = super::handle::resolve(world, parent)?;
            Ok(first_child::<T>(world, parent, Some(name))
                .map(|id| Handle::new(world.scene_id(), id)))
        }

        pub fn find_first_child_which_is_a<T: Class>(
            &self,
            parent: Handle<impl Class>,
        ) -> Result<Option<Handle<T>>, WorldError> {
            let world: &World = &*self.world;
            let parent = super::handle::resolve(world, parent)?;
            Ok(first_child::<T>(world, parent, None).map(|id| Handle::new(world.scene_id(), id)))
        }

        pub fn find_first_descendant<T: Class>(
            &self,
            ancestor: Handle<impl Class>,
            name: &str,
        ) -> Result<Option<Handle<T>>, WorldError> {
            let world: &World = &*self.world;
            let ancestor = super::handle::resolve(world, ancestor)?;
            Ok(first_descendant::<T>(world, ancestor, Some(name))
                .map(|id| Handle::new(world.scene_id(), id)))
        }

        pub fn find_first_descendant_which_is_a<T: Class>(
            &self,
            ancestor: Handle<impl Class>,
        ) -> Result<Option<Handle<T>>, WorldError> {
            let world: &World = &*self.world;
            let ancestor = super::handle::resolve(world, ancestor)?;
            Ok(first_descendant::<T>(world, ancestor, None)
                .map(|id| Handle::new(world.scene_id(), id)))
        }

        pub fn find_first_ancestor<T: Class>(
            &self,
            of: Handle<impl Class>,
            name: &str,
        ) -> Result<Option<Handle<T>>, WorldError> {
            let world: &World = &*self.world;
            let of = super::handle::resolve(world, of)?;
            Ok(first_ancestor::<T>(world, of, Some(name))
                .map(|id| Handle::new(world.scene_id(), id)))
        }

        pub fn find_first_ancestor_which_is_a<T: Class>(
            &self,
            of: Handle<impl Class>,
        ) -> Result<Option<Handle<T>>, WorldError> {
            let world: &World = &*self.world;
            let of = super::handle::resolve(world, of)?;
            Ok(first_ancestor::<T>(world, of, None).map(|id| Handle::new(world.scene_id(), id)))
        }

        pub fn is_a<T: Class>(&self, instance: Handle<impl Class>) -> bool {
            self.cast::<T>(instance).is_some()
        }

        pub fn cast<T: Class>(&self, instance: Handle<impl Class>) -> Option<Handle<T>> {
            let world: &World = &*self.world;
            super::handle::resolve(world, instance.upcast::<Instance>()).ok()?;
            let node = world.node(instance.id())?;
            T::matches(node.class).then(|| Handle::new(world.scene_id(), instance.id()))
        }
    };
}

impl WorldRead<'_> {
    navigation!();
}

impl WorldEdit<'_> {
    navigation!();
}

#[cfg(test)]
mod tests {
    use crate::world::World;
    use crate::world_api::{Folder, NamedClass, Object, Vec3, WorldEdit};

    #[test]
    fn instance_navigation_matches_script_api() {
        let mut world = World::new();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root();
        let arena = scene.spawn(Object::empty().named("Arena"), root).unwrap();
        let props = scene
            .spawn(Folder::named("Props").tagged("Loot"), arena)
            .unwrap();
        let mut spinners = Vec::new();
        for index in 0..3 {
            let at = Vec3::new(index as f32 * 4.0, 1.0, 0.0);
            spinners.push(
                scene
                    .spawn(
                        Object::block().named("Spinner").tagged("Spinner").at(at),
                        props,
                    )
                    .unwrap(),
            );
        }
        scene.spawn(Folder::named("Spinner"), arena).unwrap();

        assert_eq!(
            scene.get_tagged("Spinner").of::<Object>(),
            spinners.as_slice()
        );
        assert_eq!(scene.get_tagged("Loot").len(), 1);
        assert!(scene.get_tagged("Loot").of::<Object>().is_empty());
        assert_eq!(scene.get_children(arena).len(), 2);
        assert_eq!(scene.get_children(props).of::<Object>().len(), 3);
        assert_eq!(scene.get_descendants(arena).of::<Object>().len(), 3);
        assert_eq!(scene.get_descendants(root).of::<Object>().len(), 4);

        assert_eq!(
            scene.find_first_child::<Object>(arena, "Spinner").unwrap(),
            None
        );
        assert!(
            scene
                .find_first_child::<Folder>(arena, "Spinner")
                .unwrap()
                .is_some()
        );
        assert_eq!(
            scene
                .find_first_descendant::<Object>(root, "Spinner")
                .unwrap(),
            Some(spinners[0])
        );
        assert_eq!(
            scene.find_first_child_which_is_a::<Object>(props).unwrap(),
            Some(spinners[0])
        );
        assert_eq!(
            scene
                .find_first_ancestor_which_is_a::<Object>(spinners[2])
                .unwrap(),
            Some(arena)
        );
        assert_eq!(
            scene
                .find_first_ancestor::<crate::world_api::Instance>(spinners[1], "Props")
                .unwrap(),
            Some(props.upcast())
        );
        let any = spinners[0].upcast::<crate::world_api::Instance>();
        assert!(scene.is_a::<Object>(any));
        assert!(!scene.is_a::<Folder>(any));
        assert_eq!(scene.cast::<Object>(any), Some(spinners[0]));

        for spinner in scene.get_tagged("Spinner").of::<Object>() {
            scene
                .component_mut::<crate::world_api::Renderable>(spinner)
                .unwrap()
                .set_transparency(0.5)
                .unwrap();
        }
        for spinner in &spinners {
            assert_eq!(
                scene
                    .read()
                    .object(*spinner)
                    .unwrap()
                    .renderable()
                    .unwrap()
                    .transparency,
                0.5
            );
        }
        scene.destroy(spinners[0]).unwrap();
        assert_eq!(scene.get_tagged("Spinner").len(), 2);
        assert_eq!(scene.cast::<Object>(any), None);
    }
}
