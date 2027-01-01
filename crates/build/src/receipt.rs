use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::modules::Module;
use crate::runtime::{Language, Problem, Runtime, Target};

pub const RECEIPT_FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub format: u32,
    pub sdk: String,
    pub language: Language,
    #[serde(serialize_with = "target_id")]
    pub target: Option<Target>,
    pub preset: String,
    #[serde(serialize_with = "module_ids")]
    pub modules: Vec<Module>,
    pub shaders: BTreeMap<String, String>,
    pub digest: String,
}

fn target_id<S: serde::Serializer>(target: &Option<Target>, out: S) -> Result<S::Ok, S::Error> {
    out.serialize_str(target.map_or("project", Target::id))
}

fn module_ids<S: serde::Serializer>(modules: &[Module], out: S) -> Result<S::Ok, S::Error> {
    out.collect_seq(modules.iter().map(|module| module.id()))
}

impl Runtime {
    pub fn receipt(&self, target: Option<Target>) -> Result<Receipt, Vec<Problem>> {
        let problems = self.problems();
        if !problems.is_empty() {
            return Err(problems);
        }
        let modules = self.modules_for(target);
        let preset = self.preset_for(target);
        let mut canonical = format!(
            "asterune-receipt {RECEIPT_FORMAT}\nsdk {}\nlanguage {}\n",
            self.sdk,
            self.language.id()
        );
        for module in &modules {
            let _ = writeln!(canonical, "module {}", module.id());
        }
        for (id, file) in &self.shaders {
            let _ = writeln!(canonical, "shader {id} {file}");
        }
        let hash = Sha256::digest(canonical.as_bytes());
        let mut digest = String::from("sha256:");
        for byte in hash {
            let _ = write!(digest, "{byte:02x}");
        }
        Ok(Receipt {
            format: RECEIPT_FORMAT,
            sdk: self.sdk.clone(),
            language: self.language,
            target,
            preset: preset.id().to_owned(),
            modules,
            shaders: self.shaders.clone(),
            digest,
        })
    }

    pub fn explain(&self, module: Module, target: Option<Target>) -> Option<Explanation> {
        let modules = self.modules_for(target);
        if !modules.contains(&module) {
            return None;
        }
        let needed_by = modules
            .iter()
            .copied()
            .filter(|other| *other != module && other.closure().contains(&module))
            .collect();
        let reason = if module.group() == crate::modules::Group::Core {
            Reason::Core
        } else if self.modules.add.contains(&module) {
            Reason::Added
        } else if self.language == Language::Astra
            && matches!(module, Module::Astra | Module::AstraShell)
        {
            Reason::Language
        } else if self.preset_for(target).members().contains(&module) {
            Reason::Preset
        } else if module == Module::NetUdp && self.connects(target) {
            Reason::Role
        } else {
            Reason::Needed
        };
        Some(Explanation { reason, needed_by })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explanation {
    pub reason: Reason,
    pub needed_by: Vec<Module>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Core,
    Preset,
    Added,
    Language,
    Role,
    Needed,
}

impl Reason {
    pub const fn describe(self) -> &'static str {
        match self {
            Reason::Core => "in every build",
            Reason::Preset => "the preset has it",
            Reason::Added => "the project adds it",
            Reason::Language => "the game's language needs it",
            Reason::Role => "the role connects through it",
            Reason::Needed => "other modules need it",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Preset;

    #[test]
    fn digest_ignores_equivalent_build_syntax() {
        let plain = Runtime::astra(Preset::Standard3d);
        let mut spelled = plain.clone();
        spelled.modules.add.push(Module::RenderShadows);
        assert_eq!(
            plain.receipt(None).unwrap().digest,
            spelled.receipt(None).unwrap().digest,
            "adding a module the preset has builds the same thing"
        );
        let mut fewer = plain.clone();
        fewer.modules.remove.push(Module::RenderShadows);
        assert_ne!(
            plain.receipt(None).unwrap().digest,
            fewer.receipt(None).unwrap().digest
        );
        let rust = Runtime::rust(Preset::Standard3d, "game");
        assert_ne!(
            plain.receipt(None).unwrap().digest,
            rust.receipt(None).unwrap().digest
        );
        let receipt = plain.receipt(None).unwrap();
        assert!(receipt.digest.starts_with("sha256:") && receipt.digest.len() == 7 + 64);
        assert!(receipt.modules.contains(&Module::Astra));
    }

    #[test]
    fn invalid_composition_blocks_receipt() {
        let mut runtime = Runtime::astra(Preset::Full);
        runtime.modules.remove.push(Module::Astra);
        assert!(runtime.receipt(None).is_err());
    }

    #[test]
    fn explain_reports_module_inclusion_reason() {
        let mut runtime = Runtime::rust(Preset::Basic3d, "game");
        runtime.modules.add.push(Module::RenderGi);
        let gi = runtime.explain(Module::RenderGi, None).unwrap();
        assert_eq!(gi.reason, Reason::Added);
        let shadows = runtime.explain(Module::RenderShadows, None).unwrap();
        assert_eq!(shadows.reason, Reason::Needed);
        assert_eq!(shadows.needed_by, [Module::RenderGi]);
        assert!(runtime.explain(Module::RenderWater, None).is_none());
        assert_eq!(
            runtime.explain(Module::Render, None).unwrap().reason,
            Reason::Preset
        );
    }
}
