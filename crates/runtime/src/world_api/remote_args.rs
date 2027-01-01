use super::{BindableEvent, Handle, RemoteEvent, RemoteValue};
use crate::world::{BindableFired, InvocationReceived, InvocationResult, RemoteEventReceived};

pub trait IntoRemoteArgs {
    fn into_remote_args(self) -> Vec<RemoteValue>;
}

impl IntoRemoteArgs for Vec<RemoteValue> {
    fn into_remote_args(self) -> Vec<RemoteValue> {
        self
    }
}

impl IntoRemoteArgs for () {
    fn into_remote_args(self) -> Vec<RemoteValue> {
        Vec::new()
    }
}

pub trait FromRemoteValue: Sized {
    fn from_remote(value: &RemoteValue) -> Option<Self>;
}

impl FromRemoteValue for RemoteValue {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        Some(value.clone())
    }
}

impl FromRemoteValue for asterune_game_protocol::Bytes {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        match value {
            RemoteValue::Buffer(bytes) => Some(Self(bytes.clone())),
            _ => None,
        }
    }
}

impl FromRemoteValue for bool {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        match value {
            RemoteValue::Bool(value) => Some(*value),
            _ => None,
        }
    }
}

impl FromRemoteValue for String {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        value.as_str().map(str::to_owned)
    }
}

impl FromRemoteValue for f64 {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        value.as_number()
    }
}

impl FromRemoteValue for f32 {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        value.as_number().map(|number| number as f32)
    }
}

macro_rules! from_whole_number {
    ($($number:ty),*) => {
        $(
            impl FromRemoteValue for $number {
                fn from_remote(value: &RemoteValue) -> Option<Self> {
                    let number = value.as_number()?;
                    if number.fract() != 0.0
                        || number.abs()
                            > asterune_game_protocol::replication::MAX_EXACT_INTEGER as f64
                    {
                        return None;
                    }
                    let cast = number as $number;
                    (cast as f64 == number).then_some(cast)
                }
            }
        )*
    };
}

from_whole_number!(i8, u8, i16, u16, i32, u32, i64, u64, isize, usize);

impl<T: FromRemoteValue> FromRemoteValue for Option<T> {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        match value {
            RemoteValue::Nil => Some(None),
            other => T::from_remote(other).map(Some),
        }
    }
}

impl<T: FromRemoteValue> FromRemoteValue for Vec<T> {
    fn from_remote(value: &RemoteValue) -> Option<Self> {
        value.as_array()?.iter().map(T::from_remote).collect()
    }
}

pub trait FromRemoteArgs: Sized {
    fn from_remote_args(arguments: &[RemoteValue]) -> Option<Self>;
}

impl FromRemoteArgs for () {
    fn from_remote_args(_: &[RemoteValue]) -> Option<Self> {
        Some(())
    }
}

macro_rules! tuples {
    ($(($($name:ident $index:tt),+))*) => {
        $(
            impl<$($name: Into<RemoteValue>),+> IntoRemoteArgs for ($($name,)+) {
                fn into_remote_args(self) -> Vec<RemoteValue> {
                    vec![$(self.$index.into()),+]
                }
            }

            impl<$($name: FromRemoteValue),+> FromRemoteArgs for ($($name,)+) {
                fn from_remote_args(arguments: &[RemoteValue]) -> Option<Self> {
                    Some(($(
                        $name::from_remote(arguments.get($index).unwrap_or(&RemoteValue::Nil))?,
                    )+))
                }
            }
        )*
    };
}

tuples! {
    (A 0)
    (A 0, B 1)
    (A 0, B 1, C 2)
    (A 0, B 1, C 2, D 3)
    (A 0, B 1, C 2, D 3, E 4)
    (A 0, B 1, C 2, D 3, E 4, F 5)
    (A 0, B 1, C 2, D 3, E 4, F 5, G 6)
    (A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7)
}

impl RemoteEventReceived {
    pub fn is(&self, remote: Handle<RemoteEvent>) -> bool {
        self.remote == remote.id()
    }

    pub fn args<T: FromRemoteArgs>(&self) -> Option<T> {
        T::from_remote_args(&self.arguments)
    }
}

impl BindableFired {
    pub fn is(&self, event: Handle<BindableEvent>) -> bool {
        self.event == event.id()
    }

    pub fn args<T: FromRemoteArgs>(&self) -> Option<T> {
        T::from_remote_args(&self.arguments)
    }
}

impl InvocationResult {
    pub fn values<T: FromRemoteArgs>(&self) -> Option<T> {
        T::from_remote_args(self.result.as_ref().ok()?)
    }
}

impl InvocationReceived {
    pub fn args<T: FromRemoteArgs>(&self) -> Option<T> {
        T::from_remote_args(&self.arguments)
    }
}
