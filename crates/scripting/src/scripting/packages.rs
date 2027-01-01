use crate::bundled::{self, BundledPackage};
use crate::instance::{InstanceId, InstanceOrigin};
use crate::world::World;

include!(concat!(env!("OUT_DIR"), "/asterune_packages.rs"));

pub const IMPLICIT: [&BundledPackage; 3] = [&RUNTIME, &ASTRUX, &HOOKS];

pub fn install_asterune_packages(world: &mut World) {
    for package in IMPLICIT {
        bundled::install(world, package, InstanceOrigin::ToolTrusted, |_| false);
    }
}

pub(crate) fn package_permission_error(
    lua: &mlua::Lua,
    ctx: &crate::scripting::context::Ctx,
    permission: &str,
) -> Option<mlua::Error> {
    let owner = calling_owner(lua)?;
    let package = owner
        .split_once(':')
        .map_or(owner.as_str(), |(package, _)| package);
    let world = ctx.world.borrow();
    match world.package_may(package, permission) {
        Ok(()) => None,
        Err(reason) => Some(mlua::Error::runtime(reason)),
    }
}

pub(crate) fn calling_owner(lua: &mlua::Lua) -> Option<String> {
    (1..32)
        .filter_map(|level| crate::scripting::console::caller(lua, level))
        .find(|(chunk, _)| chunk.contains('.'))
        .and_then(|(chunk, _)| package_of_chunk(&chunk).map(str::to_owned))
}

fn package_of_chunk(chunk: &str) -> Option<&str> {
    let at = chunk.find(".@")? + 1;
    let rest = &chunk[at..];
    let slash = rest.find('/')?;
    let end = rest[slash..]
        .find('.')
        .map_or(rest.len(), |dot| slash + dot);
    Some(&rest[..end])
}

pub(crate) fn package_of_instance(world: &mut World, id: InstanceId) -> Option<String> {
    package_by_place(world, id).or_else(|| world.scene_code_owner(id).flatten())
}

fn package_by_place(world: &World, id: InstanceId) -> Option<String> {
    let instances = world.instances();
    let mut path: Vec<InstanceId> = Vec::new();
    let mut cursor = Some(id);
    while let Some(at) = cursor {
        path.push(at);
        cursor = instances.get(at)?.parent;
    }
    path.reverse();
    let name_at = |index: usize| {
        path.get(index)
            .and_then(|id| instances.get(*id))
            .map(|node| node.name.as_str())
    };
    if !crate::layout::GAME_ROOTS.contains(&name_at(1)?) {
        return None;
    }
    let kind = name_at(2)?;
    let scope = name_at(3).filter(|scope| scope.starts_with('@'))?;
    let package = name_at(4)?;
    match kind {
        _ if kind == crate::game::PACKAGES_FOLDER => Some(format!("{scope}/{package}")),
        _ if kind == crate::world::features::FEATURES_FOLDER => {
            Some(format!("{scope}/{package}:{}", name_at(5)?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
