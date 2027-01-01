use crate::instance::InstanceComponent;
use crate::scripting::host::setup::ScriptHost;

pub struct Precompiling(asterune_platform::thread::JoinHandle<Vec<(String, Vec<u8>)>>);

impl ScriptHost {
    pub fn precompile_scripts(&self) {
        self.keep_precompiled(self.precompilation()());
    }

    pub fn start_precompiling(&self) -> std::io::Result<Precompiling> {
        asterune_platform::thread::Builder::new()
            .name("precompile".to_owned())
            .spawn(self.precompilation())
            .map(Precompiling)
    }

    pub fn finish_precompiling(&self, scripts: Precompiling) {
        self.keep_precompiled(scripts.0.join().unwrap_or_default());
    }

    fn keep_precompiled(&self, compiled: Vec<(String, Vec<u8>)>) {
        *self.ctx.precompiled_scripts.borrow_mut() = compiled
            .into_iter()
            .map(|(source, bytes)| (source, std::sync::Arc::new(bytes)))
            .collect();
    }

    fn precompilation(&self) -> impl FnOnce() -> Vec<(String, Vec<u8>)> + Send + use<> {
        use rayon::prelude::*;
        const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
        let late = crate::scripting::host::runtime::loading::late_globals(&self.lua);
        let world = self.ctx.world.borrow();
        let mut seen = rustc_hash::FxHashSet::default();
        let sources: Vec<String> = world
            .instances()
            .iter()
            .filter_map(|node| match &node.component {
                InstanceComponent::Script(script)
                    if !script.source.is_empty()
                        && !crate::scripting::compiled::is_compiled(&script.source) =>
                {
                    Some(&script.source)
                }
                _ => None,
            })
            .filter(|source| seen.insert(source.as_str()))
            .cloned()
            .collect();
        move || {
            let disk = crate::scripting::bytecode_cache::folder(
                &crate::scripting::host::runtime::loading::compiler_options(false, &late),
            );
            let compiler = crate::scripting::host::runtime::loading::script_compiler(late);
            let compiled: Vec<Option<Vec<u8>>> = if let Some(dir) = disk.as_deref() {
                let mut results: Vec<Option<Vec<u8>>> = Vec::with_capacity(sources.len());
                let mut misses: Vec<(usize, std::path::PathBuf)> = Vec::new();
                for (index, source) in sources.iter().enumerate() {
                    let (file, hit) = crate::scripting::bytecode_cache::read_cached(dir, source);
                    if hit.is_none() {
                        misses.push((index, file));
                    }
                    results.push(hit);
                }
                if !misses.is_empty() {
                    let shift = (asterune_platform::process_id() as usize) % misses.len();
                    misses.rotate_left(shift);
                    let built: Vec<(usize, Option<Vec<u8>>)> = misses
                        .par_iter()
                        .map(|(index, file)| {
                            let bytecode = asterune_platform::fs::read(file)
                                .ok()
                                .filter(|bytes| !bytes.is_empty())
                                .or_else(|| {
                                    crate::scripting::bytecode_cache::compile_and_store(
                                        file,
                                        &sources[*index],
                                        |source| compiler.compile(source),
                                    )
                                    .ok()
                                });
                            (*index, bytecode)
                        })
                        .collect();
                    for (index, bytecode) in built {
                        results[index] = bytecode;
                    }
                }
                results
            } else {
                sources
                    .par_iter()
                    .map(|source| compiler.compile(source).ok())
                    .collect()
            };
            let mut bytes = 0;
            sources
                .into_iter()
                .zip(compiled)
                .filter_map(|(source, bytecode)| Some((source, bytecode?)))
                .filter(|(source, bytecode)| {
                    let cost = source.len().saturating_add(bytecode.len());
                    let fits = cost <= MAX_CACHE_BYTES.saturating_sub(bytes);
                    if fits {
                        bytes += cost;
                    }
                    fits
                })
                .collect()
        }
    }

    pub fn defer_native_code(&self) {
        let mut deferred = self.ctx.deferred_native.borrow_mut();
        if deferred.is_none() {
            *deferred = Some(Default::default());
        }
    }

    pub fn compile_deferred_native(&self, budget: asterune_platform::time::Duration) -> bool {
        use mlua::ffi;
        let start = asterune_platform::time::Instant::now();
        loop {
            let next = match self.ctx.deferred_native.borrow_mut().as_mut() {
                Some(waiting) => waiting.pop_front(),
                None => return false,
            };
            let Some(function) = next else {
                return false;
            };
            let Some(lua) = function.vm() else { continue };
            // SAFETY: the function is the one argument on the stack; codegen
            // reads it and the stack is emptied before returning.
            unsafe {
                let _ = lua.exec_raw::<()>(function.function, |state| {
                    if ffi::luau_codegen_supported() != 0 {
                        ffi::luau_codegen_compile(state, -1);
                    }
                    ffi::lua_settop(state, 0);
                });
            }
            if start.elapsed() >= budget {
                return self
                    .ctx
                    .deferred_native
                    .borrow()
                    .as_ref()
                    .is_some_and(|waiting| !waiting.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::WorldRef;
    use crate::scripting::host::setup::ScriptLogLevel;
    use crate::world::World;

    #[test]
    fn deferred_native_compilation_preserves_behavior() {
        let world = WorldRef::new(World::new());
        let host = ScriptHost::new(world.clone(), "deferred-native").unwrap();
        host.defer_native_code();
        host.run(
            r#"
            local m = Instance.new("ModuleScript")
            m.Name = "Sum"
            m.Source = "return function(n) local total = 0 for i = 1, n do total += i end return total end"
            m.Parent = world
            _G.sum = require(m)
            assert(_G.sum(100) == 5050, "runs before its native code is made")
        "#,
            "deferred-setup",
        )
        .unwrap();
        let waiting = host
            .ctx
            .deferred_native
            .borrow()
            .as_ref()
            .map_or(0, |list| list.len());
        assert!(waiting >= 2, "the chunk and the module wait: {waiting}");
        assert!(
            !host.compile_deferred_native(asterune_platform::time::Duration::from_secs(5)),
            "a generous budget makes all of it"
        );
        assert!(
            host.ctx
                .deferred_native
                .borrow()
                .as_ref()
                .is_some_and(|list| list.is_empty())
        );
        host.run("assert(_G.sum(100) == 5050, 'and after')", "deferred-after")
            .unwrap();
        assert!(
            host.drain_logs()
                .iter()
                .all(|log| log.level != ScriptLogLevel::Error)
        );
    }

    #[test]
    fn precompile_preserves_deferred_execution() {
        let world = WorldRef::new(World::new());
        let host = ScriptHost::new(world.clone(), "precompile").unwrap();
        host.run(
            r#"
            for _, name in {"First", "Second"} do
                local m = Instance.new("ModuleScript")
                m.Name = name
                m.Source = "_G.calls = (_G.calls or 0) + 1; return {name = script.Name}"
                m.Parent = world
            end
            local bad = Instance.new("ModuleScript")
            bad.Name = "Invalid"
            bad.Source = "not valid Astra !!!"
            bad.Parent = world
        "#,
            "setup",
        )
        .unwrap();
        host.precompile_scripts();
        assert_eq!(
            host.ctx.precompiled_scripts.borrow().len(),
            1,
            "identical sources share bytecode; invalid unused code is not cached"
        );
        host.run(
            r#"
            assert(_G.calls == nil, "preparation must not run modules")
            local first, second = require(world.First), require(world.Second)
            assert(first.name == "First" and second.name == "Second")
            assert(first ~= second and _G.calls == 2)
            assert(require(world.First) == first and _G.calls == 2)
            local fresh = world.Second:Clone()
            fresh.Name = "Edited"
            fresh.Source = "return script.Name .. ' source changed'"
            fresh.Parent = world
            assert(require(fresh) == "Edited source changed")
            local ok, error = pcall(require, world.Invalid)
            assert(not ok and string.find(tostring(error), "Invalid"))
        "#,
            "verify",
        )
        .unwrap();
        assert!(
            host.drain_logs()
                .iter()
                .all(|log| log.level != ScriptLogLevel::Error),
            "precompiled module behavior must pass in the script host"
        );
    }

    #[test]
    fn scripts_added_while_precompiling_still_load() {
        let world = WorldRef::new(World::new());
        let host = ScriptHost::new(world.clone(), "precompile-background").unwrap();
        host.run(
            r#"
            local m = Instance.new("ModuleScript")
            m.Name = "Before"
            m.Source = "return 'before'"
            m.Parent = world
        "#,
            "setup",
        )
        .unwrap();
        let compiling = host.start_precompiling().unwrap();
        host.run(
            r#"
            local m = Instance.new("ModuleScript")
            m.Name = "After"
            m.Source = "return 'after'"
            m.Parent = world
        "#,
            "added",
        )
        .unwrap();
        host.finish_precompiling(compiling);
        assert_eq!(
            host.ctx
                .precompiled_scripts
                .borrow()
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            ["return 'before'"],
        );
        host.run(
            "assert(require(world.Before) == 'before' and require(world.After) == 'after')",
            "verify",
        )
        .unwrap();
    }

    #[test]
    fn precompiled_local_script_waits_for_join() {
        let world = WorldRef::new(World::new());
        world
            .borrow_mut()
            .add_player_standing(1, "Tester", Vec3::ZERO);
        let host = ScriptHost::new(world.clone(), "join").unwrap();
        host.set_local_player_id(1);
        host.run(
            r#"
            local s = Instance.new("Script")
            s.RunsOn = Enum.RunsOn.Client
            s.Name = "Prepared"
            s.Source = "assert(game.Players.LocalPlayer.UserId == 1); _G.started = script.Name"
            s.Parent = game:GetService("Players"):GetPlayerByUserId(1).Controlled
        "#,
            "setup",
        )
        .unwrap();
        host.precompile_scripts();
        host.step(1.0 / 60.0);
        host.run("assert(_G.started == nil)", "before join")
            .unwrap();
        host.allow_local_scripts();
        host.step(1.0 / 60.0);
        host.run("assert(_G.started == 'Prepared')", "after join")
            .unwrap();
        assert!(
            host.drain_logs()
                .iter()
                .all(|log| log.level != ScriptLogLevel::Error)
        );
    }
}
