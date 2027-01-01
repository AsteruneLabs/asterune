#![allow(clippy::ptr_eq, clippy::missing_safety_doc)]

#[macro_use]
mod macros;

mod buffer;
mod chunk;
mod conversion;
mod error;
mod function;
mod hook;
mod luau;
mod memory;
mod multi;
mod state;
mod stdlib;
mod string;
mod table;
mod thread;
mod traits;
mod types;
mod userdata;
mod util;
mod value;
mod vector;

pub mod prelude;

pub use asterune_luau_vm as vm;
pub use bstr::BString;
pub use ffi::{self, lua_CFunction, lua_State};

pub use crate::chunk::{AsChunk, Chunk, ChunkMode};
pub use crate::error::{Error, ErrorContext, ExternalError, ExternalResult, Result};
pub use crate::function::{Function, FunctionInfo};
pub use crate::hook::{Debug, DebugEvent, DebugNames, DebugSource, DebugStack};
pub use crate::multi::{MultiValue, ValuesRef, Variadic};
#[doc(hidden)]
pub use crate::state::RawLua;
pub use crate::state::{GCMode, Lua, LuaOptions, WeakLua};
pub use crate::stdlib::StdLib;
pub use crate::string::{BorrowedBytes, BorrowedStr, String};
pub use crate::table::{ArraySlots, Table, TablePairs, TableSequence};
pub use crate::thread::{Thread, ThreadStatus};
pub use crate::traits::{
    FromLua, FromLuaMulti, IntoLua, IntoLuaMulti, LuaNativeFn, LuaNativeFnMut, ObjectLike,
};
pub use crate::types::{
    AppDataRef, AppDataRefMut, Either, Integer, LightUserData, MaybeSend, Number, RegistryKey,
    VmState,
};
pub use crate::userdata::{
    AnyUserData, MetaMethod, StackLookup, UserData, UserDataFields, UserDataMetatable,
    UserDataMethods, UserDataRef, UserDataRefMut, UserDataRegistry,
};
pub use crate::value::{Nil, Value};

pub use crate::{buffer::Buffer, chunk::Compiler, function::CoverageInfo, vector::Vector};

pub(crate) mod private {
    use super::*;

    pub trait Sealed {}

    impl Sealed for Error {}
    impl<T> Sealed for std::result::Result<T, Error> {}
    impl Sealed for Lua {}
    impl Sealed for Table {}
    impl Sealed for AnyUserData {}
}
