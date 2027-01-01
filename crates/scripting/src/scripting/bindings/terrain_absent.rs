use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_terrain_fields<F: UserDataFields<LuaTreeInstance>>(_: &mut F) {}

pub(crate) fn add_terrain_methods<M: UserDataMethods<LuaTreeInstance>>(_: &mut M) {}
