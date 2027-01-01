use std::collections::BTreeMap;
use std::fmt;

use crate::modules::Module;
use crate::runtime::{Language, Runtime, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Effect {
    Inert,
    Unseen,
}

pub fn needs(class: &str) -> Option<(Module, Effect)> {
    use Effect::{Inert, Unseen};
    Some(match class {
        "Script" | "ModuleScript" | "System" => (Module::Astra, Inert),
        "Movement" => (Module::Characters, Inert),
        "Animator"
        | "AnimationController"
        | "AnimationGraph"
        | "IKControl"
        | "LookAtControl"
        | "FootPlacementControl"
        | "SpringControl" => (Module::Animation, Inert),
        "VideoFrame" => (Module::Video, Unseen),
        "Foliage" => (Module::Foliage, Inert),
        "Terrain" => (Module::Terrain, Inert),
        "PathfindingLink" | "NavArea" => (Module::Navigation, Inert),
        "BallSocketConstraint"
        | "HingeConstraint"
        | "RodConstraint"
        | "RopeConstraint"
        | "SpringConstraint"
        | "PrismaticConstraint"
        | "CylindricalConstraint"
        | "UniversalConstraint"
        | "TorsionSpringConstraint"
        | "PlaneConstraint"
        | "AlignPosition"
        | "AlignOrientation"
        | "LinearVelocity"
        | "AngularVelocity"
        | "VectorForce"
        | "Torque"
        | "LineForce"
        | "GravityField" => (Module::PhysicsRapier, Inert),
        "ParticleEmitter" | "ParticleAttractor" | "ParticleOperator" => (Module::Particles, Unseen),
        "Atmosphere" | "Clouds" | "FogVolume" => (Module::RenderAtmosphere, Unseen),
        "Bloom" | "SunRays" | "DepthOfField" | "MotionBlur" | "LensFlare" => {
            (Module::RenderPost, Unseen)
        }
        "GlobalIllumination" => (Module::RenderGi, Unseen),
        "Sound"
        | "SoundGroup"
        | "ChorusSoundEffect"
        | "EchoSoundEffect"
        | "EqualizerSoundEffect"
        | "FlangeSoundEffect"
        | "PitchShiftSoundEffect"
        | "TremoloSoundEffect"
        | "DistortionSoundEffect"
        | "CompressorSoundEffect" => (Module::Audio, Unseen),
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub module: Module,
    pub effect: Effect,
    pub target: Option<Target>,
    pub classes: BTreeMap<String, usize>,
}

impl Missing {
    pub fn is_error(&self) -> bool {
        self.effect == Effect::Inert
    }

    pub fn fix(&self, language: Language) -> String {
        if self.module == Module::Astra && language == Language::Rust {
            return "a Rust game has no VM: remove the scripts (write them in Rust), or add \
                    \"astra\" to runtime.modules.add on purpose"
                .to_owned();
        }
        match self.target {
            Some(target) => format!(
                "add \"{}\" to runtime.targets.{}.modules.add (or stop removing it), or remove the content",
                self.module.id(),
                target.id()
            ),
            None => format!(
                "add \"{}\" to runtime.modules.add (or stop removing it), or remove the content",
                self.module.id()
            ),
        }
    }
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let classes: Vec<String> = self
            .classes
            .iter()
            .map(|(class, count)| {
                if *count == 1 {
                    class.clone()
                } else {
                    format!("{class} ×{count}")
                }
            })
            .collect();
        let build = match self.target {
            Some(target) => format!("the {} build", target.id()),
            None => "this build".to_owned(),
        };
        write!(
            f,
            "{} needs the {} module, which {build} leaves out: {}",
            classes.join(", "),
            self.module.id(),
            match self.effect {
                Effect::Inert => "it would do nothing",
                Effect::Unseen => "it would not be drawn or heard",
            }
        )
    }
}

pub fn check<'a>(
    runtime: &Runtime,
    target: Option<Target>,
    classes: impl IntoIterator<Item = (&'a str, usize)>,
) -> Vec<Missing> {
    let built = runtime.modules_for(target);
    let mut missing: BTreeMap<Module, Missing> = BTreeMap::new();
    for (class, count) in classes {
        let Some((module, effect)) = needs(class) else {
            continue;
        };
        if built.contains(&module) || (target == Some(Target::Server) && effect == Effect::Unseen) {
            continue;
        }
        *missing
            .entry(module)
            .or_insert_with(|| Missing {
                module,
                effect,
                target,
                classes: BTreeMap::new(),
            })
            .classes
            .entry(class.to_owned())
            .or_default() += count;
    }
    let mut missing: Vec<Missing> = missing.into_values().collect();
    missing.sort_by_key(|missing| (missing.effect, missing.module));
    missing
}

pub fn check_all<'a>(
    runtime: &Runtime,
    classes: impl IntoIterator<Item = (&'a str, usize)> + Clone,
) -> Vec<Missing> {
    let mut found: Vec<Missing> = check(runtime, None, classes.clone());
    if runtime.language == Language::Rust {
        for target in [Target::Client, Target::Server, Target::Offline] {
            for missing in check(runtime, Some(target), classes.clone()) {
                if !found.iter().any(|seen| seen.module == missing.module) {
                    found.push(missing);
                }
            }
        }
    }
    found.sort_by_key(|missing| (missing.effect, missing.module));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Preset;

    #[test]
    fn rust_game_has_no_vm_for_scripts() {
        let rust = Runtime::rust(Preset::Full, "game");
        let found = check(
            &rust,
            None,
            [("Script", 2), ("ModuleScript", 1), ("Part", 40)],
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].module, Module::Astra);
        assert!(found[0].is_error());
        assert_eq!(found[0].classes["Script"], 2);
        assert!(
            found[0].to_string().contains("ModuleScript, Script ×2"),
            "{}",
            found[0]
        );
        assert!(found[0].fix(Language::Rust).contains("Rust game has no VM"));
        assert!(check(&Runtime::astra(Preset::Full), None, [("Script", 2)]).is_empty());
        let mut modding = Runtime::rust(Preset::Full, "game");
        modding.modules.add.push(Module::Astra);
        assert!(check(&modding, None, [("Script", 2)]).is_empty());
    }

    #[test]
    fn missing_presentation_warns_only_on_client() {
        let basic = Runtime::astra(Preset::Basic3d);
        let found = check(&basic, None, [("ParticleEmitter", 3), ("Movement", 1)]);
        let modules: Vec<Module> = found.iter().map(|missing| missing.module).collect();
        assert_eq!(
            modules,
            [Module::Characters, Module::Particles],
            "errors first"
        );
        assert!(found[0].is_error() && !found[1].is_error());
        let rust = Runtime::rust(Preset::Basic3d, "game");
        let server = check(
            &rust,
            Some(Target::Server),
            [("ParticleEmitter", 3), ("Movement", 1)],
        );
        assert_eq!(server.len(), 1, "{server:?}");
        assert_eq!(server[0].module, Module::Characters);
    }

    #[test]
    fn lighting_effect_components_need_modules() {
        let basic = Runtime::astra(Preset::Basic3d);
        let found = check(&basic, None, [("Bloom", 1), ("GlobalIllumination", 1)]);
        let modules: Vec<Module> = found.iter().map(|missing| missing.module).collect();
        assert!(modules.contains(&Module::RenderPost), "{found:?}");
        assert!(modules.contains(&Module::RenderGi), "{found:?}");
    }

    #[test]
    fn each_role_of_rust_game_is_checked() {
        let mut rust = Runtime::rust(Preset::Full, "game");
        rust.targets.insert(
            Target::Client,
            crate::runtime::TargetRuntime {
                modules: crate::runtime::ModuleEdits {
                    add: Vec::new(),
                    remove: vec![Module::Particles],
                },
                ..Default::default()
            },
        );
        let found = check_all(&rust, [("ParticleEmitter", 1)]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].target, Some(Target::Client));
        assert!(
            found[0]
                .fix(Language::Rust)
                .contains("runtime.targets.client.modules.add")
        );
    }
}
