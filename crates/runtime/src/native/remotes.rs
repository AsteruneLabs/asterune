use std::marker::PhantomData;

use super::params::{Access, Context, SystemParam};
use crate::world_api::{
    FromRemoteArgs, Handle, IntoRemoteArgs, RemoteEvent, WorldEdit, WorldError, WorldRead,
};

pub trait Remote: Copy + Send + Sync + 'static {
    type Args: IntoRemoteArgs + FromRemoteArgs + Send + Sync + 'static;
    const NAME: &'static str;
}

#[macro_export]
macro_rules! remote {
    ($(#[$meta:meta])* $vis:vis struct $name:ident($($arg:ty),* $(,)?);) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        $vis struct $name;

        impl $crate::native::Remote for $name {
            type Args = ($($arg,)*);
            const NAME: &'static str = stringify!($name);
        }
    };
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message<A> {
    pub from: Option<i64>,
    pub args: A,
}

pub struct Received<'s, R: Remote> {
    messages: &'s [Message<R::Args>],
}

impl<'s, R: Remote> Received<'s, R> {
    pub fn iter(&self) -> std::slice::Iter<'s, Message<R::Args>> {
        self.messages.iter()
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

impl<'s, R: Remote> IntoIterator for &Received<'s, R> {
    type Item = &'s Message<R::Args>;
    type IntoIter = std::slice::Iter<'s, Message<R::Args>>;

    fn into_iter(self) -> Self::IntoIter {
        self.messages.iter()
    }
}

pub struct ReceivedState<R: Remote> {
    cursor: u64,
    read: Vec<Message<R::Args>>,
    warned: bool,
    _remote: PhantomData<R>,
}

unsafe impl<R: Remote> SystemParam for Received<'_, R> {
    type Item<'c> = Received<'c, R>;
    type State = ReceivedState<R>;

    fn init() -> ReceivedState<R> {
        ReceivedState {
            cursor: 0,
            read: Vec::new(),
            warned: false,
            _remote: PhantomData,
        }
    }

    fn access() -> Access {
        Access::Nothing
    }

    fn prepare(scene: &WorldRead<'_>, state: &mut ReceivedState<R>) {
        let (events, cursor) = scene.remote_events_since(state.cursor);
        state.cursor = cursor;
        state.read.clear();
        let Some(remote) = find::<R>(scene) else {
            return;
        };
        for event in events {
            if !event.is(remote) {
                continue;
            }
            match R::Args::from_remote_args(&event.arguments) {
                Some(args) => state.read.push(Message {
                    from: event.player,
                    args,
                }),
                None if !state.warned => {
                    state.warned = true;
                    tracing::warn!(
                        target: asterune_log::SCRIPT,
                        "{} arrived with arguments that do not fit its declaration ({}): {:?}",
                        R::NAME,
                        std::any::type_name::<R::Args>(),
                        event.arguments
                    );
                }
                None => {}
            }
        }
    }

    unsafe fn fetch<'c>(_: &'c Context<'_>, state: &'c mut ReceivedState<R>) -> Received<'c, R> {
        Received {
            messages: &state.read,
        }
    }
}

fn find<R: Remote>(scene: &WorldRead<'_>) -> Option<Handle<RemoteEvent>> {
    let shared = scene.shared().ok()?;
    scene
        .find_first_child::<RemoteEvent>(shared, R::NAME)
        .ok()
        .flatten()
}

fn undeclared<R: Remote>() -> WorldError {
    WorldError::Refused {
        operation: "fire the remote",
        reason: format!(
            "{} is not declared yet: the server declares it (scene.declare_remote({}))",
            R::NAME,
            R::NAME
        ),
    }
}

impl WorldEdit<'_> {
    pub fn declare_remote<R: Remote>(
        &mut self,
        _remote: R,
    ) -> Result<Handle<RemoteEvent>, WorldError> {
        if let Some(found) = find::<R>(&self.read()) {
            return Ok(found);
        }
        let shared = self.shared()?;
        use crate::world_api::NamedClass;
        self.spawn(crate::world_api::RemoteEvent::named(R::NAME), shared)
    }

    pub fn send_all<R: Remote>(&mut self, _remote: R, args: R::Args) -> Result<(), WorldError> {
        let remote = find::<R>(&self.read()).ok_or_else(undeclared::<R>)?;
        self.fire_all_clients(remote, args)
    }

    pub fn send_to<R: Remote>(
        &mut self,
        _remote: R,
        player: i64,
        args: R::Args,
    ) -> Result<(), WorldError> {
        let remote = find::<R>(&self.read()).ok_or_else(undeclared::<R>)?;
        self.fire_client(remote, player, args)
    }

    pub fn send_server<R: Remote>(&mut self, _remote: R, args: R::Args) -> Result<(), WorldError> {
        let remote = find::<R>(&self.read()).ok_or_else(undeclared::<R>)?;
        self.fire_server(remote, args)
    }
}
