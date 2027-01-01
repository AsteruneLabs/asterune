use std::any::Any;
use std::marker::PhantomData;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::element::Context;
use super::root::{FiberId, Fibers};
use crate::instance::InstanceId;
use crate::native::GuiEventKind;
use crate::world_api::{GuiMut, GuiObject, Handle, Instance, WorldEdit, WorldError, WorldRead};

type SaveFn = fn(&dyn Any) -> Option<serde_json::Value>;
pub(super) type EffectFn = Box<dyn FnOnce(&mut Event<'_, '_>) -> Cleanup + Send + Sync>;

pub(super) enum Slot {
    State {
        value: Box<dyn Any + Send + Sync>,
        save: Option<SaveFn>,
    },
    Ref(Box<dyn Any + Send + Sync>),
    Memo {
        deps: Box<dyn Any + Send + Sync>,
        value: Box<dyn Any + Send + Sync>,
    },
    Effect {
        deps: Option<Box<dyn Any + Send + Sync>>,
        next: Option<EffectFn>,
        cleanup: Cleanup,
    },
    Element(Option<InstanceId>),
}

impl Slot {
    fn kind(&self) -> &'static str {
        match self {
            Self::State { .. } => "use_state",
            Self::Ref(_) => "use_ref",
            Self::Memo { .. } => "use_memo",
            Self::Effect { .. } => "use_effect",
            Self::Element(_) => "use_element",
        }
    }

    pub(super) fn saved(&self) -> Option<serde_json::Value> {
        match self {
            Self::State {
                value,
                save: Some(save),
            } => save(value.as_ref()),
            _ => None,
        }
    }
}

pub struct State<T> {
    pub(super) fiber: FiberId,
    pub(super) slot: u32,
    _type: PhantomData<fn() -> T>,
}

impl<T> Clone for State<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for State<T> {}

impl<T> PartialEq for State<T> {
    fn eq(&self, other: &Self) -> bool {
        self.fiber == other.fiber && self.slot == other.slot
    }
}

impl<T> std::fmt::Debug for State<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "State({:?}#{})", self.fiber, self.slot)
    }
}

pub struct Ref<T> {
    pub(super) fiber: FiberId,
    pub(super) slot: u32,
    _type: PhantomData<fn() -> T>,
}

impl<T> Clone for Ref<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Ref<T> {}

impl<T> PartialEq for Ref<T> {
    fn eq(&self, other: &Self) -> bool {
        self.fiber == other.fiber && self.slot == other.slot
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElementRef {
    pub(super) fiber: FiberId,
    pub(super) slot: u32,
}

#[derive(Default)]
pub struct Cleanup(pub(super) Option<Box<dyn FnOnce(&mut WorldEdit<'_>) + Send + Sync>>);

impl Cleanup {
    pub fn new(undo: impl FnOnce(&mut WorldEdit<'_>) + Send + Sync + 'static) -> Self {
        Self(Some(Box::new(undo)))
    }

    pub fn none() -> Self {
        Self(None)
    }
}

impl From<()> for Cleanup {
    fn from((): ()) -> Self {
        Self(None)
    }
}

pub struct Cx<'a> {
    pub(super) scene: WorldRead<'a>,
    pub(super) fiber: FiberId,
    pub(super) slots: &'a mut Vec<Slot>,
    pub(super) saved: &'a mut Vec<Option<serde_json::Value>>,
    pub(super) cursor: usize,
    pub(super) contexts: &'a [Context],
    pub(super) effects: &'a mut Vec<(FiberId, u32)>,
    pub(super) resets: &'a mut Vec<String>,
    pub(super) component: &'static str,
}

impl<'a> Cx<'a> {
    pub fn scene(&self) -> &WorldRead<'a> {
        &self.scene
    }

    fn slot(&mut self, kind: &'static str, make: impl FnOnce(&mut Self) -> Slot) -> usize {
        let at = self.cursor;
        self.cursor += 1;
        if at == self.slots.len() {
            let slot = make(self);
            self.slots.push(slot);
        }
        let found = self.slots[at].kind();
        assert!(
            found == kind,
            "Astrux hook order changed between renders of {}: {kind} where {found} was",
            self.component
        );
        at
    }

    pub fn use_state<T>(&mut self, init: impl FnOnce() -> T) -> (T, State<T>)
    where
        T: Clone + PartialEq + Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        let at = self.slot("use_state", |cx| {
            let saved = cx.saved.get_mut(cx.cursor - 1).and_then(Option::take);
            let value = match saved.map(serde_json::from_value::<T>) {
                Some(Ok(value)) => value,
                Some(Err(error)) => {
                    cx.resets.push(format!(
                        "{} state {} started again: {error}",
                        cx.component,
                        cx.cursor - 1
                    ));
                    init()
                }
                None => init(),
            };
            Slot::State {
                value: Box::new(value),
                save: Some(|value| {
                    value
                        .downcast_ref::<T>()
                        .and_then(|value| serde_json::to_value(value).ok())
                }),
            }
        });
        self.state_at(at)
    }

    pub fn use_transient_state<T>(&mut self, init: impl FnOnce() -> T) -> (T, State<T>)
    where
        T: Clone + PartialEq + Send + Sync + 'static,
    {
        let at = self.slot("use_state", |_| Slot::State {
            value: Box::new(init()),
            save: None,
        });
        self.state_at(at)
    }

    fn state_at<T: Clone + 'static>(&self, at: usize) -> (T, State<T>) {
        let Slot::State { value, .. } = &self.slots[at] else {
            unreachable!("checked by slot()");
        };
        let value = value.downcast_ref::<T>().unwrap_or_else(|| {
            panic!(
                "Astrux hook order changed between renders of {}: state {at} has another type",
                self.component
            )
        });
        (
            value.clone(),
            State {
                fiber: self.fiber,
                slot: at as u32,
                _type: PhantomData,
            },
        )
    }

    pub fn use_ref<T: Send + Sync + 'static>(&mut self, init: impl FnOnce() -> T) -> Ref<T> {
        let at = self.slot("use_ref", |_| Slot::Ref(Box::new(init())));
        Ref {
            fiber: self.fiber,
            slot: at as u32,
            _type: PhantomData,
        }
    }

    pub fn with_ref<T: 'static, R>(&mut self, cell: Ref<T>, use_it: impl FnOnce(&mut T) -> R) -> R {
        assert!(cell.fiber == self.fiber, "a ref is its own component's");
        let Some(Slot::Ref(value)) = self.slots.get_mut(cell.slot as usize) else {
            panic!("a ref read before its hook ran");
        };
        use_it(value.downcast_mut::<T>().expect("a ref keeps its type"))
    }

    pub fn use_memo<D, T>(&mut self, deps: D, make: impl FnOnce(&D) -> T) -> T
    where
        D: PartialEq + Send + Sync + 'static,
        T: Clone + Send + Sync + 'static,
    {
        let at = self.cursor;
        let fresh = at == self.slots.len();
        if fresh {
            let value = make(&deps);
            self.slot("use_memo", move |_| Slot::Memo {
                deps: Box::new(deps),
                value: Box::new(value),
            });
        } else {
            self.slot("use_memo", |_| unreachable!());
            let Slot::Memo { deps: known, value } = &mut self.slots[at] else {
                unreachable!("checked by slot()");
            };
            if known.downcast_ref::<D>() != Some(&deps) {
                *value = Box::new(make(&deps));
                *known = Box::new(deps);
            }
        }
        let Slot::Memo { value, .. } = &self.slots[at] else {
            unreachable!("checked by slot()");
        };
        value
            .downcast_ref::<T>()
            .expect("a memo keeps its type")
            .clone()
    }

    pub fn use_effect<D, C>(
        &mut self,
        deps: D,
        effect: impl FnOnce(&mut Event<'_, '_>) -> C + Send + Sync + 'static,
    ) where
        D: PartialEq + Send + Sync + 'static,
        C: Into<Cleanup>,
    {
        self.effect(Some(Box::new(deps)), effect, |known, deps| {
            known.downcast_ref::<D>() != deps.downcast_ref::<D>()
        });
    }

    pub fn use_effect_each_render<C: Into<Cleanup>>(
        &mut self,
        effect: impl FnOnce(&mut Event<'_, '_>) -> C + Send + Sync + 'static,
    ) {
        self.effect(None, effect, |_, _| true);
    }

    fn effect<C: Into<Cleanup>>(
        &mut self,
        deps: Option<Box<dyn Any + Send + Sync>>,
        effect: impl FnOnce(&mut Event<'_, '_>) -> C + Send + Sync + 'static,
        changed: fn(&dyn Any, &dyn Any) -> bool,
    ) {
        let effect: EffectFn = Box::new(move |event| effect(event).into());
        let at = self.cursor;
        let fresh = at == self.slots.len();
        self.slot("use_effect", |_| Slot::Effect {
            deps: None,
            next: None,
            cleanup: Cleanup::none(),
        });
        let Slot::Effect {
            deps: known, next, ..
        } = &mut self.slots[at]
        else {
            unreachable!("checked by slot()");
        };
        let run = fresh
            || match (known.as_deref(), deps.as_deref()) {
                (Some(known), Some(deps)) => changed(known, deps),
                _ => true,
            };
        if run {
            *known = deps;
            *next = Some(effect);
            self.effects.push((self.fiber, at as u32));
        }
    }

    pub fn use_element(&mut self) -> ElementRef {
        let at = self.slot("use_element", |_| Slot::Element(None));
        ElementRef {
            fiber: self.fiber,
            slot: at as u32,
        }
    }

    pub fn element(&self, element: ElementRef) -> Option<Handle<Instance>> {
        assert!(
            element.fiber == self.fiber,
            "an element ref is its own component's"
        );
        match self.slots.get(element.slot as usize) {
            Some(Slot::Element(Some(id))) => Some(Handle::new(self.scene.id(), *id)),
            _ => None,
        }
    }

    pub fn use_context<T: Clone + 'static>(&self) -> Option<T> {
        self.contexts
            .iter()
            .rev()
            .find(|context| context.type_id == std::any::TypeId::of::<T>())
            .and_then(|context| context.value.downcast_ref::<T>().cloned())
    }
}

pub struct Event<'a, 'w> {
    pub(super) scene: &'a mut WorldEdit<'w>,
    pub(super) fibers: &'a mut Fibers,
    pub(super) actions: &'a mut Vec<String>,
    pub(super) target: Option<InstanceId>,
    pub(super) kind: Option<GuiEventKind>,
}

pub type Effect<'a, 'w> = Event<'a, 'w>;

impl<'w> Event<'_, 'w> {
    pub fn scene(&mut self) -> &mut WorldEdit<'w> {
        self.scene
    }

    pub fn set<T: PartialEq + Send + Sync + 'static>(&mut self, state: State<T>, value: T) {
        self.fibers.set_state(state, value);
    }

    pub fn update<T: PartialEq + Send + Sync + 'static>(
        &mut self,
        state: State<T>,
        next: impl FnOnce(&T) -> T,
    ) {
        if let Some(now) = self.fibers.state(state) {
            let value = next(now);
            self.fibers.set_state(state, value);
        }
    }

    pub fn get<T: Clone + 'static>(&self, state: State<T>) -> Option<T> {
        self.fibers.state(state).cloned()
    }

    pub fn with_ref<T: 'static, R>(
        &mut self,
        cell: Ref<T>,
        use_it: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        self.fibers.with_ref(cell, use_it)
    }

    pub fn element(&self, element: ElementRef) -> Option<Handle<Instance>> {
        self.fibers
            .element(element)
            .map(|id| Handle::new(self.scene.id(), id))
    }

    pub fn gui(&mut self, element: ElementRef) -> Result<GuiMut<'_>, WorldError> {
        let id = self.fibers.element(element).ok_or(WorldError::Refused {
            operation: "edit an element",
            reason: "it is not mounted".into(),
        })?;
        self.gui_at(id)
    }

    pub fn target_gui(&mut self) -> Result<GuiMut<'_>, WorldError> {
        let id = self.target.ok_or(WorldError::Refused {
            operation: "edit an element",
            reason: "an effect has no target".into(),
        })?;
        self.gui_at(id)
    }

    fn gui_at(&mut self, id: InstanceId) -> Result<GuiMut<'_>, WorldError> {
        let handle = self.scene.read().handle::<GuiObject>(id)?;
        self.scene.gui_mut(handle)
    }

    pub fn emit(&mut self, action: impl Into<String>) {
        self.actions.push(action.into());
    }

    pub fn target(&self) -> Option<Handle<Instance>> {
        self.target.map(|id| Handle::new(self.scene.id(), id))
    }

    pub fn kind(&self) -> Option<GuiEventKind> {
        self.kind
    }

    pub fn text(&mut self) -> String {
        use crate::instance::InstanceComponent;
        self.target
            .and_then(|id| self.scene.world().node(id))
            .and_then(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => {
                    gui.text.as_ref().map(|text| text.text.clone())
                }
                _ => None,
            })
            .unwrap_or_default()
    }
}
