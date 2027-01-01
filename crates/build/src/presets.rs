use std::fmt;

use crate::modules::{Group, Module};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Headless,
    Basic3d,
    Standard3d,
    Full,
}

impl Preset {
    pub const ALL: &'static [Preset] = &[
        Preset::Headless,
        Preset::Basic3d,
        Preset::Standard3d,
        Preset::Full,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Preset::Headless => "headless",
            Preset::Basic3d => "basic-3d",
            Preset::Standard3d => "standard-3d",
            Preset::Full => "full",
        }
    }

    pub fn parse(id: &str) -> Option<Preset> {
        Preset::ALL.iter().copied().find(|preset| preset.id() == id)
    }

    pub fn members(self) -> Vec<Module> {
        use Module::*;
        match self {
            Preset::Headless => vec![Entities, PhysicsRapier],
            Preset::Basic3d => [
                Preset::Headless.members(),
                vec![Render, Render3dBasic, Ui, Audio],
            ]
            .concat(),
            Preset::Standard3d => [
                Preset::Basic3d.members(),
                vec![
                    RenderShadows,
                    RenderAtmosphere,
                    RenderPost,
                    Particles,
                    Terrain,
                    RenderTerrain,
                ],
            ]
            .concat(),
            Preset::Full => [
                Preset::Basic3d.members(),
                Module::ALL
                    .iter()
                    .copied()
                    .filter(|module| {
                        matches!(module.group(), Group::Simulation | Group::Presentation)
                    })
                    .collect(),
            ]
            .concat(),
        }
    }

    pub fn expansion(self) -> Vec<Module> {
        let mut modules: Vec<Module> = Module::ALL
            .iter()
            .copied()
            .filter(|module| module.group() == Group::Core)
            .collect();
        for member in self.members() {
            for module in member.closure() {
                if !modules.contains(&module) {
                    modules.push(module);
                }
            }
        }
        modules.sort();
        modules
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expansions_match_published_fixture() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/presets.json")).expect("presets.json");
        let fixture = fixture["presets"].as_object().expect("a presets object");
        assert_eq!(fixture.len(), Preset::ALL.len(), "one fixture per preset");
        for preset in Preset::ALL {
            let expected: Vec<&str> = fixture[preset.id()]
                .as_array()
                .unwrap_or_else(|| panic!("{preset} is not in the fixture"))
                .iter()
                .map(|id| id.as_str().expect("a module id"))
                .collect();
            let actual: Vec<&str> = preset
                .expansion()
                .iter()
                .map(|module| module.id())
                .collect();
            assert_eq!(actual, expected, "{preset}");
        }
    }
}
