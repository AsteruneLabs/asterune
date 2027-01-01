use crate::modules::Module;
use crate::presets::Preset;
use crate::runtime::{Runtime, Target};

pub const PRESETS: [Preset; 3] = [Preset::Basic3d, Preset::Standard3d, Preset::Full];

pub fn modules(preset: Preset) -> Vec<Module> {
    let mut modules = Runtime::astra(preset).modules_for(Some(Target::Client));
    if preset == Preset::Full {
        for module in Module::Video.closure() {
            if !modules.contains(&module) {
                modules.push(module);
            }
        }
        modules.sort();
    }
    modules
}

pub fn features(modules: &[Module]) -> Vec<&'static str> {
    FEATURES
        .iter()
        .filter(|(module, _)| modules.contains(module))
        .map(|(_, feature)| *feature)
        .collect()
}

pub fn description(preset: Preset) -> serde_json::Value {
    let modules = modules(preset);
    let ids: Vec<&str> = modules.iter().map(|module| module.id()).collect();
    serde_json::json!({ "preset": preset.id(), "modules": ids, "features": features(&modules) })
}

const FEATURES: &[(Module, &str)] = &[
    (Module::Astra, "astra"),
    (Module::AstraShell, "astra-shell"),
    (Module::PhysicsRapier, "physics"),
    (Module::Foliage, "foliage"),
    (Module::Terrain, "terrain"),
    (Module::Navigation, "navigation"),
    (Module::Ui, "ui"),
    (Module::RenderShadows, "render-shadows"),
    (Module::RenderGi, "render-gi"),
    (Module::RenderReflections, "render-reflections"),
    (Module::RenderAtmosphere, "render-atmosphere"),
    (Module::RenderPost, "render-post"),
    (Module::RenderTerrain, "render-terrain"),
    (Module::RenderWater, "render-water"),
    (Module::Particles, "particles"),
    (Module::Audio, "audio"),
    (Module::Animation, "animation"),
    (Module::Characters, "characters"),
    (Module::Video, "video"),
    (Module::Xr, "xr"),
    (Module::Net, "net"),
    (Module::NetUdp, "net-udp"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    Exact,
    Carries(Vec<Module>),
    Lacks(Vec<Module>),
}

impl Fit {
    pub fn of(template: &[Module], needed: &[Module]) -> Fit {
        let lacks: Vec<Module> = needed
            .iter()
            .copied()
            .filter(|module| !template.contains(module) && features(&[*module]).len() == 1)
            .collect();
        if !lacks.is_empty() {
            return Fit::Lacks(lacks);
        }
        let carries: Vec<Module> = template
            .iter()
            .copied()
            .filter(|module| !needed.contains(module) && features(&[*module]).len() == 1)
            .collect();
        if carries.is_empty() {
            Fit::Exact
        } else {
            Fit::Carries(carries)
        }
    }

    pub fn usable(&self) -> bool {
        !matches!(self, Fit::Lacks(_))
    }
}

pub fn choose<'a, T>(
    needed: &[Module],
    candidates: &'a [T],
    modules_of: impl Fn(&T) -> &[Module],
) -> Option<(&'a T, Fit)> {
    candidates
        .iter()
        .map(|candidate| (candidate, Fit::of(modules_of(candidate), needed)))
        .filter(|(_, fit)| fit.usable())
        .min_by_key(|(_, fit)| match fit {
            Fit::Exact => 0,
            Fit::Carries(extra) => extra.len(),
            Fit::Lacks(_) => usize::MAX,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_template_carries_preset_and_vm() {
        for preset in PRESETS {
            let modules = modules(preset);
            assert!(modules.contains(&Module::Astra), "{preset:?}");
            assert!(modules.contains(&Module::AstraShell), "{preset:?}");
            assert!(
                modules.contains(&Module::NetUdp),
                "an Astra game plays online"
            );
            for member in preset.members() {
                assert!(modules.contains(&member), "{preset:?} lacks {member}");
            }
        }
        let basic = features(&modules(Preset::Basic3d));
        assert!(!basic.iter().any(|feature| feature.starts_with("render-")));
        assert!(!basic.contains(&"xr"));
        let full = features(&modules(Preset::Full));
        assert!(
            full.contains(&"video"),
            "an Astra game cannot build its own decoders"
        );
        assert!(full.contains(&"xr"));
    }

    #[test]
    fn game_selects_best_matching_template() {
        let templates: Vec<(Preset, Vec<Module>)> = PRESETS
            .iter()
            .map(|preset| (*preset, modules(*preset)))
            .collect();
        let needs = |runtime: Runtime| runtime.modules_for(Some(Target::Client));
        let pick = |needed: &[Module]| {
            choose(needed, &templates, |(_, modules)| modules.as_slice())
                .map(|((preset, _), fit)| (*preset, fit))
        };
        let (preset, fit) = pick(&needs(Runtime::astra(Preset::Standard3d))).unwrap();
        assert_eq!((preset, fit), (Preset::Standard3d, Fit::Exact));
        let mut runtime = Runtime::astra(Preset::Standard3d);
        runtime.modules.add.push(Module::RenderWater);
        let (preset, fit) = pick(&needs(runtime)).unwrap();
        assert_eq!(preset, Preset::Full);
        let Fit::Carries(extra) = fit else {
            panic!("{fit:?}")
        };
        assert!(extra.contains(&Module::RenderGi) && !extra.contains(&Module::RenderWater));
        let mut runtime = Runtime::astra(Preset::Basic3d);
        runtime.modules.remove.push(Module::Audio);
        let (preset, fit) = pick(&needs(runtime)).unwrap();
        assert_eq!(
            (preset, fit),
            (Preset::Basic3d, Fit::Carries(vec![Module::Audio]))
        );
        let only_basic = &templates[..1];
        let mut runtime = Runtime::astra(Preset::Basic3d);
        runtime.modules.add.push(Module::RenderShadows);
        let needed = needs(runtime);
        assert!(choose(&needed, only_basic, |(_, modules)| modules.as_slice()).is_none());
        assert_eq!(
            Fit::of(&templates[0].1, &needed),
            Fit::Lacks(vec![Module::RenderShadows])
        );
    }
}
