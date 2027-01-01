use super::Result;
use crate::instance::InstanceId;
use crate::world_api::{Class, Handle, WorldEdit};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GuiEventKind {
    Activated,
    PointerEntered,
    PointerExited,
    Pressed,
    Released,
    Focused,
    FocusLost,
    Submitted,
    Key(crate::gui::focus::KeyChord),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuiEvent {
    pub target: InstanceId,
    pub kind: GuiEventKind,
}

#[derive(Debug, Default)]
pub struct GuiEvents {
    events: Vec<GuiEvent>,
}

impl GuiEvents {
    pub fn iter(&self) -> impl Iterator<Item = &GuiEvent> {
        self.events.iter()
    }

    pub fn activated<T: Class>(&self, element: Handle<T>) -> bool {
        self.events
            .iter()
            .any(|event| event.target == element.id() && event.kind == GuiEventKind::Activated)
    }

    pub(crate) fn push(&mut self, event: GuiEvent) {
        self.events.push(event);
    }

    pub(crate) fn end_frame(&mut self) {
        self.events.clear();
    }

    pub(crate) fn take(&mut self) -> Vec<GuiEvent> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn restore(&mut self, events: Vec<GuiEvent>) {
        self.events = events;
    }
}

type Callback = Box<dyn FnMut(&mut WorldEdit<'_>, GuiEvent) -> Result + Send + Sync>;

struct Connected {
    id: u64,
    target: InstanceId,
    kind: GuiEventKind,
    run: Callback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Connection(u64);

#[derive(Default)]
pub struct Ui {
    next: u64,
    connected: Vec<Connected>,
}

impl Ui {
    pub fn on<T: Class>(
        &mut self,
        element: Handle<T>,
        kind: GuiEventKind,
        callback: impl FnMut(&mut WorldEdit<'_>, GuiEvent) -> Result + Send + Sync + 'static,
    ) -> Connection {
        self.next += 1;
        self.connected.push(Connected {
            id: self.next,
            target: element.id(),
            kind,
            run: Box::new(callback),
        });
        Connection(self.next)
    }

    pub fn on_activated<T: Class>(
        &mut self,
        element: Handle<T>,
        mut callback: impl FnMut(&mut WorldEdit<'_>) -> Result + Send + Sync + 'static,
    ) -> Connection {
        self.on(element, GuiEventKind::Activated, move |scene, _| {
            callback(scene)
        })
    }

    pub fn disconnect(&mut self, connection: Connection) {
        self.connected
            .retain(|connected| connected.id != connection.0);
    }

    pub fn len(&self) -> usize {
        self.connected.len()
    }

    pub fn is_empty(&self) -> bool {
        self.connected.is_empty()
    }

    pub(crate) fn dispatch(
        &mut self,
        events: &[GuiEvent],
        scene: &mut WorldEdit<'_>,
    ) -> Vec<super::Error> {
        let mut errors = Vec::new();
        for event in events {
            for connected in &mut self.connected {
                if connected.target == event.target
                    && connected.kind == event.kind
                    && let Err(error) = super::guarded(|| (connected.run)(scene, *event))
                {
                    errors.push(error);
                }
            }
        }
        let world = scene.world();
        self.connected
            .retain(|connected| world.node(connected.target).is_some());
        errors
    }
}
