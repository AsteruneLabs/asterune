extern crate self as asterune_luau_native;

pub mod abi;
mod convert;
mod encoding;
mod game;
#[cfg(feature = "host")]
pub mod host;

pub use asterune_macros::astra_export;
pub use convert::{Args, FromAstra, IntoAstra, IntoResult};
pub use encoding::{decode, encode};
pub use game::{Color, Game, Handle, Instance, IntoArgs, Transform, Vector3};
#[doc(hidden)]
pub use inventory;

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    String(Vec<u8>),
    Buffer(Vec<u8>),
    Array(Vec<Value>),
    Map(BTreeMap<String, Value>),
    Vector(Vector3),
    Transform(Transform),
    Color(Color),
    Instance(Instance),
    Handle(Handle),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Buffer(pub Vec<u8>);

pub struct Export {
    pub name: &'static str,
    pub signature: fn() -> String,
    pub game: bool,
    pub call: fn(Option<&mut Game<'_>>, &[Value]) -> Result<Value, String>,
}

inventory::collect!(Export);

pub fn exports() -> impl Iterator<Item = &'static Export> {
    inventory::iter::<Export>.into_iter()
}

#[macro_export]
macro_rules! module {
    () => {
        #[unsafe(no_mangle)]
        pub extern "C" fn asterune_luau_native_v2() -> *const $crate::abi::AbiModule {
            &$crate::abi::MODULE
        }
    };
}

#[cfg(test)]
mod tests;
