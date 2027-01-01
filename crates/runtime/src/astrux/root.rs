use std::any::TypeId;
use std::sync::Mutex;

use rustc_hash::FxHashMap;

use super::element::{Context, El, Host, Kind, Prop, write_named};
use super::hooks::{Cleanup, Cx, ElementRef, Event, Ref, Slot, State};
use crate::instance::{ClassId, InstanceId};
use crate::native::{GuiEventKind, GuiEvents};
use crate::reflection::Variant;
use crate::world_api::{Class, Handle, WorldEdit, WorldError};

const MAX_PASSES: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FiberId {
    index: u32,
    generation: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
enum ChildKey {
    Index(usize),
    Key(String),
}

impl ChildKey {
    fn of(element: &El, index: usize) -> Self {
        match &element.0.key {
            Some(key) => Self::Key(key.clone()),
            None => Self::Index(index),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Index(index) => index.to_string(),
            Self::Key(key) => key.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum FiberKind {
    Host(&'static str),
    Component(TypeId, &'static str),
    Fragment,
    Provider(TypeId, &'static str),
}

impl FiberKind {
    fn of(element: &El) -> Option<Self> {
        Some(match &element.0.kind {
            Kind::Empty => return None,
            Kind::Host(host) => Self::Host(host.class),
            Kind::Component(component) => Self::Component(component.identity(), component.name()),
            Kind::Fragment(_) => Self::Fragment,
            Kind::Provider(context, _) => Self::Provider(context.type_id, context.name),
        })
    }

    fn label(&self) -> String {
        match self {
            Self::Host(class) => format!("host:{class}"),
            Self::Component(_, name) => format!("component:{name}"),
            Self::Fragment => "fragment".into(),
            Self::Provider(_, name) => format!("provider:{name}"),
        }
    }
}

pub(super) struct Fiber {
    key: ChildKey,
    kind: FiberKind,
    element: El,
    instance: Option<InstanceId>,
    component: Option<(InstanceId, crate::instance::object::ComponentKind)>,
    adopted: bool,
    host_parent: InstanceId,
    parent: Option<FiberId>,
    children: Vec<(ChildKey, FiberId)>,
    slots: Vec<Slot>,
    contexts: Vec<Context>,
    dirty: bool,
    pending: bool,
    saved_states: Vec<Option<serde_json::Value>>,
    saved_children: Vec<SavedFiber>,
}

struct Entry {
    generation: u32,
    fiber: Option<Fiber>,
}

#[derive(Default)]
pub(super) struct Fibers {
    entries: Vec<Entry>,
    free: Vec<u32>,
    by_instance: FxHashMap<InstanceId, FiberId>,
    observing: usize,
}

impl Fibers {
    fn insert(&mut self, fiber: Fiber) -> FiberId {
        if let Some(index) = self.free.pop() {
            let entry = &mut self.entries[index as usize];
            entry.fiber = Some(fiber);
            FiberId {
                index,
                generation: entry.generation,
            }
        } else {
            self.entries.push(Entry {
                generation: 0,
                fiber: Some(fiber),
            });
            FiberId {
                index: self.entries.len() as u32 - 1,
                generation: 0,
            }
        }
    }

    fn get(&self, id: FiberId) -> Option<&Fiber> {
        self.entries
            .get(id.index as usize)
            .filter(|entry| entry.generation == id.generation)
            .and_then(|entry| entry.fiber.as_ref())
    }

    fn get_mut(&mut self, id: FiberId) -> Option<&mut Fiber> {
        self.entries
            .get_mut(id.index as usize)
            .filter(|entry| entry.generation == id.generation)
            .and_then(|entry| entry.fiber.as_mut())
    }

    fn remove(&mut self, id: FiberId) -> Option<Fiber> {
        let entry = self
            .entries
            .get_mut(id.index as usize)
            .filter(|entry| entry.generation == id.generation)?;
        let fiber = entry.fiber.take()?;
        entry.generation = entry.generation.wrapping_add(1);
        self.free.push(id.index);
        Some(fiber)
    }

    fn fiber(&self, id: FiberId) -> &Fiber {
        self.get(id).expect("a mounted fiber")
    }

    fn fiber_mut(&mut self, id: FiberId) -> &mut Fiber {
        self.get_mut(id).expect("a mounted fiber")
    }

    pub(super) fn state<T: 'static>(&self, state: State<T>) -> Option<&T> {
        match self.get(state.fiber)?.slots.get(state.slot as usize)? {
            Slot::State { value, .. } => value.downcast_ref::<T>(),
            _ => None,
        }
    }

    pub(super) fn set_state<T: PartialEq + Send + Sync + 'static>(
        &mut self,
        state: State<T>,
        value: T,
    ) {
        let Some(fiber) = self.get_mut(state.fiber) else {
            return;
        };
        let Some(Slot::State { value: held, .. }) = fiber.slots.get_mut(state.slot as usize) else {
            return;
        };
        let Some(held) = held.downcast_mut::<T>() else {
            return;
        };
        if *held != value {
            *held = value;
            self.mark_dirty(state.fiber);
        }
    }

    pub(super) fn with_ref<T: 'static, R>(
        &mut self,
        cell: Ref<T>,
        use_it: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        match self
            .get_mut(cell.fiber)?
            .slots
            .get_mut(cell.slot as usize)?
        {
            Slot::Ref(value) => value.downcast_mut::<T>().map(use_it),
            _ => None,
        }
    }

    pub(super) fn element(&self, element: ElementRef) -> Option<InstanceId> {
        match self.get(element.fiber)?.slots.get(element.slot as usize)? {
            Slot::Element(id) => *id,
            _ => None,
        }
    }

    fn set_element(&mut self, element: ElementRef, id: Option<InstanceId>) {
        if let Some(Slot::Element(held)) = self
            .get_mut(element.fiber)
            .and_then(|fiber| fiber.slots.get_mut(element.slot as usize))
        {
            *held = id;
        }
    }

    fn mark_dirty(&mut self, id: FiberId) {
        let Some(fiber) = self.get_mut(id) else {
            return;
        };
        fiber.dirty = true;
        let mut above = fiber.parent;
        while let Some(parent) = above {
            let Some(fiber) = self.get_mut(parent) else {
                break;
            };
            if fiber.pending {
                break;
            }
            fiber.pending = true;
            above = fiber.parent;
        }
    }

    fn needs_update(&self, id: Option<FiberId>) -> bool {
        id.and_then(|id| self.get(id))
            .is_some_and(|fiber| fiber.dirty || fiber.pending)
    }
}

fn originals() -> &'static Mutex<FxHashMap<(ClassId, String), Option<Variant>>> {
    static ORIGINALS: std::sync::OnceLock<Mutex<FxHashMap<(ClassId, String), Option<Variant>>>> =
        std::sync::OnceLock::new();
    ORIGINALS.get_or_init(Default::default)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SavedFiber {
    key: ChildKey,
    kind: String,
    #[serde(default)]
    instance: Option<InstanceId>,
    #[serde(default)]
    states: Vec<Option<serde_json::Value>>,
    #[serde(default)]
    children: Vec<SavedFiber>,
}

struct Render<'r, 's, 'w> {
    scene: &'r mut WorldEdit<'w>,
    fibers: &'r mut Fibers,
    effects: Vec<(FiberId, u32)>,
    resets: &'r mut Vec<String>,
    _scene: std::marker::PhantomData<&'s ()>,
}

type RenderResult<T> = Result<T, crate::native::Error>;

impl Render<'_, '_, '_> {
    fn reconcile(
        &mut self,
        previous: Option<FiberId>,
        element: &El,
        host_parent: InstanceId,
        key: ChildKey,
        parent: Option<FiberId>,
        contexts: &mut Vec<Context>,
        saved: Option<SavedFiber>,
    ) -> RenderResult<Option<FiberId>> {
        let Some(kind) = FiberKind::of(element) else {
            if let Some(previous) = previous {
                self.unmount(previous);
            }
            if let Some(saved) = saved {
                self.discard(saved);
            }
            return Ok(None);
        };
        let mut previous = previous;
        if let Some(id) = previous {
            let fiber = self.fibers.fiber(id);
            let gone = fiber
                .instance
                .is_some_and(|instance| self.scene.world().node(instance).is_none());
            if fiber.kind != kind || gone {
                self.unmount(id);
                previous = None;
            }
        }
        let fresh = previous.is_none();
        let id = match previous {
            Some(id) => id,
            None => self.create(kind, key.clone(), host_parent, saved),
        };
        {
            let fiber = self.fibers.fiber_mut(id);
            fiber.parent = parent;
            fiber.host_parent = host_parent;
            fiber.key = key;
        }

        if !fresh {
            let fiber = self.fibers.fiber(id);
            if !fiber.dirty
                && let (Kind::Component(next), Kind::Component(last)) =
                    (&element.0.kind, &fiber.element.0.kind)
                && next.same_props(last.as_ref())
            {
                let pending = fiber.pending;
                self.fibers.fiber_mut(id).element = element.clone();
                if pending {
                    self.refresh(id)?;
                }
                return Ok(Some(id));
            }
        }
        {
            let fiber = self.fibers.fiber_mut(id);
            fiber.dirty = false;
            fiber.pending = false;
        }

        match &element.0.kind {
            Kind::Empty => unreachable!("no fiber for nothing"),
            Kind::Fragment(children) => {
                self.reconcile_children(id, children, host_parent, contexts)?;
            }
            Kind::Provider(context, children) => {
                contexts.push(context.clone());
                let done = self.reconcile_children(id, children, host_parent, contexts);
                contexts.pop();
                done?;
            }
            Kind::Component(component) => {
                self.fibers.fiber_mut(id).contexts = contexts.clone();
                let rendered = self.render_component(id, component.as_ref())?;
                self.reconcile_children(
                    id,
                    std::slice::from_ref(&rendered),
                    host_parent,
                    contexts,
                )?;
            }
            Kind::Host(host) if component_kind(host.class).is_some() => {
                let kind = component_kind(host.class).expect("checked");
                self.apply_component(id, host, host_parent, kind)?;
            }
            Kind::Host(host) => {
                let instance = self.host_instance(id, host, host_parent)?;
                self.apply_host(id, host, instance)?;
                self.reconcile_children(id, &host.children, instance, contexts)?;
            }
        }
        self.fibers.fiber_mut(id).element = element.clone();
        Ok(Some(id))
    }

    fn create(
        &mut self,
        kind: FiberKind,
        key: ChildKey,
        host_parent: InstanceId,
        saved: Option<SavedFiber>,
    ) -> FiberId {
        let mut fiber = Fiber {
            key,
            kind,
            element: super::element::empty(),
            instance: None,
            component: None,
            adopted: false,
            host_parent,
            parent: None,
            children: Vec::new(),
            slots: Vec::new(),
            contexts: Vec::new(),
            dirty: false,
            pending: false,
            saved_states: Vec::new(),
            saved_children: Vec::new(),
        };
        if let Some(saved) = saved {
            if saved.kind == fiber.kind.label() {
                if let (FiberKind::Host(class), Some(instance)) = (&fiber.kind, saved.instance) {
                    let alive = self
                        .scene
                        .world()
                        .node(instance)
                        .is_some_and(|node| node.class.name() == *class);
                    if alive {
                        fiber.instance = Some(instance);
                        fiber.adopted = true;
                    }
                }
                fiber.saved_states = saved.states;
                fiber.saved_children = saved.children;
            } else {
                self.discard(saved);
            }
        }
        self.fibers.insert(fiber)
    }

    fn render_component(
        &mut self,
        id: FiberId,
        component: &dyn super::element::AnyComponent,
    ) -> RenderResult<El> {
        let fiber = self.fibers.fiber_mut(id);
        let mut slots = std::mem::take(&mut fiber.slots);
        let mut saved = std::mem::take(&mut fiber.saved_states);
        let contexts = std::mem::take(&mut fiber.contexts);
        let rendered = {
            let mut cx = Cx {
                scene: self.scene.read(),
                fiber: id,
                slots: &mut slots,
                saved: &mut saved,
                cursor: 0,
                contexts: &contexts,
                effects: &mut self.effects,
                resets: self.resets,
                component: component.name(),
            };
            component.render(&mut cx)
        };
        let fiber = self.fibers.fiber_mut(id);
        fiber.slots = slots;
        fiber.saved_states = saved;
        fiber.contexts = contexts;
        Ok(rendered)
    }

    fn host_instance(
        &mut self,
        id: FiberId,
        host: &Host,
        host_parent: InstanceId,
    ) -> RenderResult<InstanceId> {
        if let Some(instance) = self.fibers.fiber(id).instance {
            let world = self.scene.world();
            if world.node(instance).and_then(|node| node.parent) != Some(host_parent) {
                world
                    .try_set_instance_parent(instance, Some(host_parent))
                    .map_err(|refusal| WorldError::Refused {
                        operation: "parent",
                        reason: refusal.reason(),
                    })?;
            }
            return Ok(instance);
        }
        let class = ClassId::from_name(host.class).ok_or_else(|| WorldError::Refused {
            operation: "create",
            reason: format!("{} is not a class", host.class),
        })?;
        let name = host
            .name
            .clone()
            .unwrap_or_else(|| self.default_name(id, host));
        let world = self.scene.world();
        let instance = world
            .create_instance(class)
            .ok_or_else(|| WorldError::Refused {
                operation: "create",
                reason: format!("a {} cannot be created", host.class),
            })?;
        let _ = world.instances_mut().set_name(instance, name);
        if let Err(refusal) = world.try_set_instance_parent(instance, Some(host_parent)) {
            let _ = world.instances_mut().destroy(instance);
            return Err(WorldError::Refused {
                operation: "parent",
                reason: refusal.reason(),
            }
            .into());
        }
        let fiber = self.fibers.fiber_mut(id);
        fiber.instance = Some(instance);
        fiber.adopted = false;
        Ok(instance)
    }

    fn default_name(&self, id: FiberId, host: &Host) -> String {
        let mut at = id;
        loop {
            let fiber = self.fibers.fiber(at);
            if let ChildKey::Key(key) = &fiber.key {
                return key.clone();
            }
            match fiber.parent.and_then(|parent| self.fibers.get(parent)) {
                Some(parent) if parent.instance.is_none() => at = fiber.parent.expect("checked"),
                _ => return host.class.to_owned(),
            }
        }
    }

    fn apply_component(
        &mut self,
        id: FiberId,
        host: &Host,
        owner: InstanceId,
        kind: crate::instance::object::ComponentKind,
    ) -> RenderResult<()> {
        use crate::instance::object::BuiltinComponent;
        let fiber = self.fibers.fiber(id);
        let last = match &fiber.element.0.kind {
            Kind::Host(last) => Some(last.clone()),
            _ => None,
        };
        let moved = fiber.component.is_some_and(|(held, _)| held != owner);
        if let (true, Some((held, held_kind))) = (moved, fiber.component) {
            let _ = self
                .scene
                .world()
                .instances_mut()
                .remove_builtin(held, held_kind);
        }
        let empty = Vec::new();
        let last_props = if moved {
            &empty
        } else {
            last.as_ref().map_or(&empty, |last| &last.props)
        };
        let dropped = last_props
            .iter()
            .any(|prop| !host.props.iter().any(|next| next.name() == prop.name()));
        let world = self.scene.world();
        if dropped {
            let _ = world.instances_mut().remove_builtin(owner, kind);
        }
        let fresh = !world.instances().has_builtin(owner, kind);
        if fresh {
            world
                .instances_mut()
                .add_builtin(owner, BuiltinComponent::default_of(kind))
                .map_err(|error| WorldError::Refused {
                    operation: "add a component",
                    reason: error.to_string(),
                })?;
        }
        for prop in &host.props {
            if !fresh && last_props.iter().any(|last| last == prop) {
                continue;
            }
            let Prop::Named(name, value) = prop else {
                continue;
            };
            write_named(
                world,
                owner,
                &format!("{}.{name}", kind.name()),
                value.clone(),
            )
            .map_err(|error| -> crate::native::Error {
                format!("Astrux could not set {}.{name}: {error}", host.class).into()
            })?;
        }
        self.fibers.fiber_mut(id).component = Some((owner, kind));
        Ok(())
    }

    fn apply_host(&mut self, id: FiberId, host: &Host, instance: InstanceId) -> RenderResult<()> {
        let fiber = self.fibers.fiber(id);
        let adopted = fiber.adopted;
        let last = match &fiber.element.0.kind {
            Kind::Host(last) => Some(last.clone()),
            _ => None,
        };
        let class = self
            .scene
            .world()
            .node(instance)
            .map(|node| node.class)
            .ok_or(WorldError::Gone {
                class: host.class,
                id: instance,
            })?;
        let empty = Vec::new();
        let last_props = last.as_ref().map_or(&empty, |last| &last.props);

        let last_name = last.as_ref().and_then(|last| last.name.clone());
        if last.is_none() && adopted || last_name != host.name {
            let name = host
                .name
                .clone()
                .unwrap_or_else(|| self.default_name(id, host));
            let _ = self.scene.world().instances_mut().set_name(instance, name);
        }

        for gone in last_props
            .iter()
            .filter(|prop| !host.props.iter().any(|next| next.name() == prop.name()))
        {
            let original = originals()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&(class, gone.name().to_owned()))
                .cloned()
                .flatten();
            if let Some(original) = original {
                write_named(self.scene.world(), instance, gone.name(), original)?;
            }
        }
        for prop in &host.props {
            if last_props.iter().any(|last| last == prop) {
                continue;
            }
            if !adopted && !last_props.iter().any(|last| last.name() == prop.name()) {
                self.capture_original(class, instance, prop);
            }
            prop.apply(self.scene.world(), instance)
                .map_err(|error| -> crate::native::Error {
                    format!(
                        "Astrux could not set {}.{}: {error}",
                        host.class,
                        prop.name()
                    )
                    .into()
                })?;
        }

        let keys = |host: &Host| -> Box<[crate::gui::focus::KeyChord]> {
            host.handlers
                .iter()
                .filter_map(|handler| match handler.kind {
                    GuiEventKind::Key(chord) => Some(chord),
                    _ => None,
                })
                .collect()
        };
        let claimed = keys(host);
        if last
            .as_ref()
            .map_or(!claimed.is_empty(), |last| keys(last) != claimed)
        {
            self.scene
                .world()
                .instances_mut()
                .edit_gui(instance, |gui| gui.focus.keys = claimed);
        }

        self.fibers.by_instance.insert(instance, id);
        let observed_before = last.as_ref().is_some_and(|last| !last.observers.is_empty());
        let observed = !host.observers.is_empty();
        if observed && !observed_before {
            self.fibers.observing += 1;
        } else if !observed && observed_before {
            self.fibers.observing -= 1;
        }

        let last_ref = last.as_ref().and_then(|last| last.element_ref);
        if last_ref != host.element_ref || last.is_none() {
            if let Some(old) = last_ref {
                self.fibers.set_element(old, None);
            }
            if let Some(next) = host.element_ref {
                self.fibers.set_element(next, Some(instance));
            }
        }
        Ok(())
    }

    fn capture_original(&mut self, class: ClassId, instance: InstanceId, prop: &Prop) {
        let mut originals = originals()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (class, prop.name().to_owned());
        if originals.contains_key(&key) {
            return;
        }
        let value = crate::reflection::slots(self.scene.world().instances(), instance)
            .into_iter()
            .find(|slot| slot.name == prop.name() || slot.label == prop.name())
            .map(|slot| slot.value);
        originals.insert(key, value);
    }

    fn reconcile_children(
        &mut self,
        id: FiberId,
        elements: &[El],
        host_parent: InstanceId,
        contexts: &mut Vec<Context>,
    ) -> RenderResult<()> {
        let fiber = self.fibers.fiber_mut(id);
        let mut previous: FxHashMap<ChildKey, FiberId> =
            std::mem::take(&mut fiber.children).into_iter().collect();
        let mut saved = std::mem::take(&mut fiber.saved_children);
        let mut next: Vec<(ChildKey, FiberId)> = Vec::with_capacity(elements.len());
        for (index, element) in elements.iter().enumerate() {
            let key = ChildKey::of(element, index);
            if next.iter().any(|(known, _)| *known == key) {
                return Err(format!("Astrux sibling keys must be unique: {}", key.label()).into());
            }
            let last = previous.remove(&key);
            let restored = if last.is_none() {
                saved
                    .iter()
                    .position(|candidate| candidate.key == key)
                    .map(|at| saved.swap_remove(at))
            } else {
                None
            };
            if let Some(child) = self.reconcile(
                last,
                element,
                host_parent,
                key.clone(),
                Some(id),
                contexts,
                restored,
            )? {
                next.push((key, child));
            }
        }
        for (_, gone) in previous {
            self.unmount(gone);
        }
        for gone in saved {
            self.discard(gone);
        }
        self.fibers.fiber_mut(id).children = next;
        Ok(())
    }

    fn refresh(&mut self, id: FiberId) -> RenderResult<()> {
        self.fibers.fiber_mut(id).pending = false;
        let children = self.fibers.fiber(id).children.clone();
        for (_, child) in children {
            let Some(fiber) = self.fibers.get(child) else {
                continue;
            };
            if fiber.dirty {
                self.rerender(child)?;
            } else if fiber.pending {
                self.refresh(child)?;
            }
        }
        Ok(())
    }

    fn rerender(&mut self, id: FiberId) -> RenderResult<()> {
        let fiber = self.fibers.fiber(id);
        let element = fiber.element.clone();
        let host_parent = fiber.host_parent;
        let key = fiber.key.clone();
        let parent = fiber.parent;
        let mut contexts = fiber.contexts.clone();
        let rendered = self.reconcile(
            Some(id),
            &element,
            host_parent,
            key,
            parent,
            &mut contexts,
            None,
        )?;
        debug_assert_eq!(rendered, Some(id), "the same element keeps its fiber");
        Ok(())
    }

    fn update(&mut self, id: FiberId) -> RenderResult<()> {
        let Some(fiber) = self.fibers.get(id) else {
            return Ok(());
        };
        if fiber.dirty {
            self.rerender(id)
        } else if fiber.pending {
            self.refresh(id)
        } else {
            Ok(())
        }
    }

    fn unmount(&mut self, id: FiberId) {
        let Some(fiber) = self.fibers.remove(id) else {
            return;
        };
        for (_, child) in &fiber.children {
            self.unmount(*child);
        }
        for slot in fiber.slots {
            if let Slot::Effect {
                cleanup: Cleanup(Some(cleanup)),
                ..
            } = slot
            {
                cleanup(self.scene);
            }
        }
        for saved in fiber.saved_children {
            self.discard(saved);
        }
        if let Kind::Host(host) = &fiber.element.0.kind {
            if let Some(element) = host.element_ref {
                self.fibers.set_element(element, None);
            }
            if !host.observers.is_empty() {
                self.fibers.observing -= 1;
            }
        }
        if let Some((owner, kind)) = fiber.component
            && self.scene.world().node(owner).is_some()
        {
            let _ = self
                .scene
                .world()
                .instances_mut()
                .remove_builtin(owner, kind);
        }
        if let Some(instance) = fiber.instance {
            if self.fibers.by_instance.get(&instance) == Some(&id) {
                self.fibers.by_instance.remove(&instance);
            }
            if self.scene.world().node(instance).is_some() {
                let _ = self.scene.world().instances_mut().destroy(instance);
            }
        }
    }

    fn discard(&mut self, saved: SavedFiber) {
        if let Some(instance) = saved.instance
            && !self.fibers.by_instance.contains_key(&instance)
            && self.scene.world().node(instance).is_some()
        {
            let _ = self.scene.world().instances_mut().destroy(instance);
            return;
        }
        for child in saved.children {
            self.discard(child);
        }
    }

    fn flush_effects(&mut self, actions: &mut Vec<String>) {
        for (id, at) in std::mem::take(&mut self.effects) {
            let Some(Slot::Effect { next, cleanup, .. }) = self
                .fibers
                .get_mut(id)
                .and_then(|fiber| fiber.slots.get_mut(at as usize))
            else {
                continue;
            };
            let Some(effect) = next.take() else {
                continue;
            };
            let last = std::mem::take(cleanup);
            if let Some(undo) = last.0 {
                undo(self.scene);
            }
            let mut event = Event {
                scene: self.scene,
                fibers: self.fibers,
                actions,
                target: None,
                kind: None,
            };
            let left = effect(&mut event);
            match self
                .fibers
                .get_mut(id)
                .and_then(|fiber| fiber.slots.get_mut(at as usize))
            {
                Some(Slot::Effect { cleanup, .. }) => *cleanup = left,
                _ => {
                    if let Some(undo) = left.0 {
                        undo(self.scene);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Root {
    fibers: Fibers,
    top: Option<FiberId>,
    parent: Option<InstanceId>,
    actions: Vec<String>,
    events_cursor: Option<u64>,
    restored: Option<SavedFiber>,
    resets: Vec<String>,
}

impl Root {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn dispatch(
        &mut self,
        scene: &mut WorldEdit<'_>,
        events: &GuiEvents,
    ) -> crate::native::Result<Vec<String>> {
        let mut failed = None;
        let mut fire = |root: &mut Self,
                        scene: &mut WorldEdit<'_>,
                        target: InstanceId,
                        kind: Option<GuiEventKind>,
                        property: Option<&str>| {
            let Some(&id) = root.fibers.by_instance.get(&target) else {
                return;
            };
            let Some(Kind::Host(host)) = root.fibers.get(id).map(|fiber| &fiber.element.0.kind)
            else {
                return;
            };
            let runs: Vec<_> = match (kind, property) {
                (Some(kind), _) => host
                    .handlers
                    .iter()
                    .filter(|handler| handler.kind == kind)
                    .map(|handler| handler.run.clone())
                    .collect(),
                (None, Some(property)) => host
                    .observers
                    .iter()
                    .filter(|observer| observer.property == property)
                    .map(|observer| observer.run.clone())
                    .collect(),
                (None, None) => Vec::new(),
            };
            for run in runs {
                let mut event = Event {
                    scene,
                    fibers: &mut root.fibers,
                    actions: &mut root.actions,
                    target: Some(target),
                    kind,
                };
                if let Err(error) = run(&mut event)
                    && failed.is_none()
                {
                    failed = Some(error);
                }
            }
        };
        for event in events.iter() {
            fire(self, scene, event.target, Some(event.kind), None);
        }
        let end = scene.read().instance_events_end();
        let cursor = self.events_cursor.replace(end).unwrap_or(end);
        if self.fibers.observing > 0 && cursor < end {
            let (changes, _) = scene.read().instance_events_since(cursor);
            for change in changes {
                if let crate::world_api::InstanceEvent::Changed { instance, property } = change {
                    fire(self, scene, instance.id(), None, Some(&property));
                }
            }
        }
        match failed {
            Some(error) => Err(error),
            None => Ok(std::mem::take(&mut self.actions)),
        }
    }

    pub fn render<P: Class>(
        &mut self,
        scene: &mut WorldEdit<'_>,
        parent: Handle<P>,
        element: impl Into<El>,
    ) -> crate::native::Result {
        let parent = scene.read().resolve(parent)?;
        let element = element.into();
        if self.parent.is_some_and(|known| known != parent) {
            self.unmount(scene);
        }
        self.parent = Some(parent);
        let mut render = Render {
            scene,
            fibers: &mut self.fibers,
            effects: Vec::new(),
            resets: &mut self.resets,
            _scene: std::marker::PhantomData,
        };
        let mut contexts = Vec::new();
        let restored = self.restored.take();
        let key = ChildKey::of(&element, 0);
        self.top = render.reconcile(
            self.top,
            &element,
            parent,
            key,
            None,
            &mut contexts,
            restored,
        )?;
        render.flush_effects(&mut self.actions);
        let mut passes = 1;
        while render.fibers.needs_update(self.top) {
            passes += 1;
            if passes > MAX_PASSES {
                tracing::warn!(
                    "an Astrux root kept changing state after {MAX_PASSES} renders; it stopped"
                );
                break;
            }
            if let Some(top) = self.top {
                render.update(top)?;
            }
            render.flush_effects(&mut self.actions);
        }
        Ok(())
    }

    pub fn update(&mut self, scene: &mut WorldEdit<'_>) -> crate::native::Result {
        let mut render = Render {
            scene,
            fibers: &mut self.fibers,
            effects: Vec::new(),
            resets: &mut self.resets,
            _scene: std::marker::PhantomData,
        };
        let mut passes = 0;
        while render.fibers.needs_update(self.top) && passes < MAX_PASSES {
            passes += 1;
            if let Some(top) = self.top {
                render.update(top)?;
            }
            render.flush_effects(&mut self.actions);
        }
        Ok(())
    }

    pub fn is_dirty(&self) -> bool {
        self.fibers.needs_update(self.top)
    }

    pub fn unmount(&mut self, scene: &mut WorldEdit<'_>) {
        let mut render = Render {
            scene,
            fibers: &mut self.fibers,
            effects: Vec::new(),
            resets: &mut self.resets,
            _scene: std::marker::PhantomData,
        };
        if let Some(top) = self.top.take() {
            render.unmount(top);
        }
        if let Some(saved) = self.restored.take() {
            render.discard(saved);
        }
        self.parent = None;
    }

    pub fn is_mounted(&self) -> bool {
        self.top.is_some()
    }

    pub fn instance(&self) -> Option<InstanceId> {
        self.instance_at(self.top?)
    }

    pub fn find(&self, keys: &[&str]) -> Option<InstanceId> {
        let top = self.top?;
        let mut at: Option<FiberId> = None;
        for key in keys {
            at = Some(match at {
                None => self.find_from(&[(self.fibers.get(top)?.key.clone(), top)], key)?,
                Some(at) => self.find_below(at, key)?,
            });
        }
        self.instance_at(at?)
    }

    fn instance_at(&self, mut at: FiberId) -> Option<InstanceId> {
        loop {
            let fiber = self.fibers.get(at)?;
            if let Some(instance) = fiber.instance {
                return Some(instance);
            }
            at = fiber.children.first()?.1;
        }
    }

    fn find_below(&self, at: FiberId, key: &str) -> Option<FiberId> {
        self.find_from(&self.fibers.get(at)?.children, key)
    }

    fn find_from(&self, children: &[(ChildKey, FiberId)], key: &str) -> Option<FiberId> {
        for (child_key, child) in children {
            if matches!(child_key, ChildKey::Key(known) if known == key) {
                return Some(*child);
            }
            let fiber = self.fibers.get(*child)?;
            if fiber.instance.is_none()
                && let Some(found) = self.find_below(*child, key)
            {
                return Some(found);
            }
        }
        None
    }

    pub fn take_resets(&mut self) -> Vec<String> {
        std::mem::take(&mut self.resets)
    }

    fn save(&self, id: FiberId) -> Option<SavedFiber> {
        let fiber = self.fibers.get(id)?;
        Some(SavedFiber {
            key: fiber.key.clone(),
            kind: fiber.kind.label(),
            instance: fiber.instance,
            states: fiber.slots.iter().map(Slot::saved).collect(),
            children: fiber
                .children
                .iter()
                .filter_map(|(_, child)| self.save(*child))
                .collect(),
        })
    }
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct SavedRoot {
    #[serde(default)]
    top: Option<SavedFiber>,
}

impl serde::Serialize for Root {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SavedRoot {
            top: self
                .top
                .and_then(|top| self.save(top))
                .or_else(|| self.restored.clone()),
        }
        .serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for Root {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let saved = SavedRoot::deserialize(deserializer)?;
        Ok(Self {
            restored: saved.top,
            ..Self::default()
        })
    }
}

impl std::fmt::Debug for Root {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Root")
            .field("mounted", &self.top.is_some())
            .field("parent", &self.parent)
            .finish_non_exhaustive()
    }
}

fn component_kind(class: &str) -> Option<crate::instance::object::ComponentKind> {
    crate::instance::object::ComponentKind::from_name(class).filter(|kind| kind.gui().is_some())
}
