use base64::Engine;

use crate::WorldRef;
use crate::instance::{ClassId, InstanceArena, InstanceComponent};
use crate::scripting::ScriptHost;
use crate::world::World;

pub const MARK: &str = "--!bytecode v1 ";

pub fn is_compiled(source: &str) -> bool {
    source.starts_with(MARK)
}

pub fn encode(bytecode: &[u8]) -> String {
    let mut source = String::with_capacity(MARK.len() + bytecode.len() * 4 / 3 + 4);
    source.push_str(MARK);
    base64::engine::general_purpose::STANDARD_NO_PAD.encode_string(bytecode, &mut source);
    source
}

pub fn decode(source: &str) -> Option<Result<Vec<u8>, String>> {
    let encoded = source.strip_prefix(MARK)?;
    Some(
        base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(encoded.trim_end())
            .map_err(|error| format!("its compiled code is damaged: {error}")),
    )
}

pub fn compiles(class: ClassId) -> bool {
    matches!(
        class,
        ClassId::Script | ClassId::ModuleScript | ClassId::System
    )
}

pub struct ShippingCompiler {
    compiler: mlua::Compiler,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileFailure {
    pub script: String,
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompileReport {
    pub compiled: usize,
    pub source_bytes: usize,
    pub bytecode_bytes: usize,
    pub failures: Vec<CompileFailure>,
}

impl ShippingCompiler {
    pub fn new(keep_names: bool) -> anyhow::Result<Self> {
        let mut late = Vec::new();
        for client in [false, true] {
            let world = WorldRef::new(World::new());
            let host = if client {
                ScriptHost::new_client(world, "Export")?
            } else {
                ScriptHost::new(world, "Export")?
            };
            late.extend(crate::scripting::host::runtime::loading::late_globals(
                &host.lua,
            ));
        }
        late.sort();
        late.dedup();
        let compiler = crate::scripting::host::runtime::loading::script_compiler(late)
            .set_debug_level(if keep_names { 2 } else { 1 });
        Ok(Self { compiler })
    }

    pub fn compile(&self, source: &str) -> Result<Vec<u8>, String> {
        self.compiler
            .compile(source)
            .map_err(|error| error.to_string())
    }

    pub fn compile_arena(&self, arena: &mut InstanceArena) -> CompileReport {
        use rayon::prelude::*;
        let scripts: Vec<_> = arena
            .iter()
            .filter(|node| compiles(node.class))
            .filter_map(|node| match &node.component {
                InstanceComponent::Script(script)
                    if !script.source.trim().is_empty() && !is_compiled(&script.source) =>
                {
                    Some((node.id, script.source.clone()))
                }
                _ => None,
            })
            .collect();
        let compiled: Vec<_> = scripts
            .par_iter()
            .map(|(id, source)| (*id, source.len(), self.compile(source)))
            .collect();
        let mut report = CompileReport::default();
        for (id, source_len, result) in compiled {
            match result {
                Ok(bytecode) => {
                    report.compiled += 1;
                    report.source_bytes += source_len;
                    report.bytecode_bytes += bytecode.len();
                    if let Some(node) = arena.get_mut(id)
                        && let InstanceComponent::Script(script) = &mut node.component
                    {
                        script.source = encode(&bytecode);
                    }
                }
                Err(error) => report.failures.push(CompileFailure {
                    script: arena.full_name(id).unwrap_or_else(|| id.to_string()),
                    error,
                }),
            }
        }
        report.failures.sort_by(|a, b| a.script.cmp(&b.script));
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{ShippedScripts, script_hash};

    #[test]
    fn bytecode_round_trips_through_source() {
        let bytecode = vec![6u8, 1, 2, 3, 255, 0, 42];
        let source = encode(&bytecode);
        assert!(is_compiled(&source));
        assert!(source.starts_with("--"), "it reads as a comment");
        assert_eq!(decode(&source).unwrap().unwrap(), bytecode);
        assert!(decode("print('hi')").is_none());
        assert!(decode(&format!("{MARK}***")).unwrap().is_err());
    }

    #[test]
    fn compiled_module_runs_without_source() {
        let compiler = ShippingCompiler::new(false).unwrap();
        let world = WorldRef::new(World::new());
        world
            .borrow_mut()
            .set_capabilities(Default::default(), ShippedScripts::Exported);
        let host = ScriptHost::new(world, "Compiled").unwrap();
        let shipped = encode(
            &compiler
                .compile("local secret = 'treasure'\nreturn { answer = 6 * 7 }\n")
                .unwrap(),
        );
        assert!(!shipped.contains("treasure") && !shipped.contains("answer"));
        host.run(
            &format!(
                r#"
                local module = Instance.new("ModuleScript")
                module.Source = {shipped:?}
                assert(require(module).answer == 42, "the compiled module runs")
                assert(module.Source == "", "a compiled script's source reads as empty")
                "#
            ),
            "Compiled",
        )
        .unwrap();
        let errors: Vec<String> = host
            .drain_logs()
            .into_iter()
            .filter(|log| log.level == crate::scripting::ScriptLogLevel::Error)
            .map(|log| log.message)
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(compiler.compile("local = ").is_err());
    }

    fn require_compiled(source: &str, shipped: ShippedScripts) -> String {
        let world = WorldRef::new(World::new());
        world
            .borrow_mut()
            .set_capabilities(Default::default(), shipped);
        let host = ScriptHost::new(world, "Compiled").unwrap();
        host.lua
            .load(format!(
                r#"
                local module = Instance.new("ModuleScript")
                module.Source = {source:?}
                local ok, answer = pcall(require, module)
                return tostring(answer)
                "#
            ))
            .eval()
            .unwrap()
    }

    #[test]
    fn bytecode_execution_requires_export_scope() {
        let compiler = ShippingCompiler::new(false).unwrap();
        let shipped = encode(&compiler.compile("return 'ran'").unwrap());
        let other = encode(&compiler.compile("return 'other'").unwrap());
        let list = || ShippedScripts::hashes([script_hash(shipped.as_bytes())]);
        assert_eq!(require_compiled(&shipped, list()), "ran");
        assert_eq!(require_compiled(&other, ShippedScripts::Exported), "other");
        for (source, scripts) in [
            (&other, list()),
            (&shipped, ShippedScripts::All),
            (&shipped, ShippedScripts::Untrusted),
        ] {
            let answer = require_compiled(source, scripts.clone());
            assert!(answer.contains("exported game"), "{scripts:?}: {answer}");
        }
    }
}
