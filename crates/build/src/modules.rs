use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Core,
    Simulation,
    Presentation,
    Other,
}

macro_rules! modules {
    ($($variant:ident = $id:literal, $group:ident, [$($needs:ident),*], $summary:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Module {
            $($variant,)*
        }

        impl Module {
            pub const ALL: &'static [Module] = &[$(Module::$variant,)*];

            pub const fn id(self) -> &'static str {
                match self {
                    $(Module::$variant => $id,)*
                }
            }

            pub const fn group(self) -> Group {
                match self {
                    $(Module::$variant => Group::$group,)*
                }
            }

            pub const fn needs(self) -> &'static [Module] {
                match self {
                    $(Module::$variant => &[$(Module::$needs),*],)*
                }
            }

            pub const fn summary(self) -> &'static str {
                match self {
                    $(Module::$variant => $summary,)*
                }
            }

            pub fn parse(id: &str) -> Option<Module> {
                match id {
                    $($id => Some(Module::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

modules! {
    Runtime = "runtime", Core, [], "App, schedule, clocks, resources and events";
    Scene = "scene", Core, [], "The DataModel, classes and the schema";
    Assets = "assets", Core, [], "Asset sources and loading";
    Input = "input", Core, [], "Keyboard, pointer, touch and gamepad input";
    Math = "math", Core, [], "Vectors, Transforms and the other value types";
    Handles = "handles", Core, [], "Typed instance and entity handles";

    Entities = "entities", Simulation, [], "Bulk entity storage and chunk systems";
    PhysicsRapier = "physics-rapier", Simulation, [], "The rigid-body simulation: bodies, joints, constraints, contacts and buoyancy (Rapier); scene queries work without it";
    Terrain = "terrain", Simulation, [], "Layered terrain data and meshing";
    Foliage = "foliage", Simulation, [Entities], "Saved foliage on the entity world";
    Animation = "animation", Simulation, [], "Animation tracks, graphs and sampling";
    Characters = "characters", Simulation, [PhysicsRapier], "Character control, animation and sound integration (death ragdolls are physics)";
    Navigation = "navigation", Simulation, [], "Pathfinding";

    Render = "render", Presentation, [], "GPU device, extraction, the render graph and caches";
    Render3dBasic = "render-3d-basic", Presentation, [Render], "Meshes, cameras, depth and materials";
    RenderShadows = "render-shadows", Presentation, [Render3dBasic], "Shadow maps: the sun's cascades and local lights' point and spot maps";
    RenderGi = "render-gi", Presentation, [Render3dBasic, RenderShadows], "Real-time global illumination (baked light probes are in every 3D build)";
    RenderReflections = "render-reflections", Presentation, [Render3dBasic], "Real-time reflections: the planar mirror, screen-space and ray-traced traces (baked reflection probes are in every 3D build)";
    RenderAtmosphere = "render-atmosphere", Presentation, [Render3dBasic], "The physical sky, volumetric clouds and volumetric fog (the classic sky, haze and fog are in every 3D build)";
    RenderPost = "render-post", Presentation, [Render3dBasic], "Lens effects: bloom, sun rays, lens flare, depth of field and motion blur";
    RenderTerrain = "render-terrain", Presentation, [Render3dBasic, Terrain], "Drawing terrain (its data and colliders are the terrain module's)";
    RenderWater = "render-water", Presentation, [Render3dBasic], "Water surfaces, ocean waves and caustics";
    Particles = "particles", Presentation, [Render3dBasic], "Particle emitters: CPU sprites and GPU particles (beams, trails and gizmos are in every 3D build)";
    Ui = "ui", Presentation, [Render], "GUI layout, text and input";
    Xr = "xr", Presentation, [Render3dBasic], "Virtual reality: OpenXR headsets, the VR simulator, hands and the GUI panel";

    Audio = "audio", Other, [], "Sound playback and mixing";
    Video = "video", Other, [Render], "Video playback";
    Net = "net", Other, [], "Replication between a server and its clients";
    NetUdp = "net-udp", Other, [Net], "The UDP transport";
    NetLoopback = "net-loopback", Other, [Net], "The in-process transport";
    Astra = "astra", Other, [], "The Astra VM, compiler and script runtime";
    AstraShell = "astra-shell", Other, [Astra, Ui], "The engine's Astra core interface (until the native interface replaces it)";
    DevTools = "dev-tools", Other, [], "Inspectors, debug drawing and profiler capture";
    NativeShell = "native-shell", Other, [Ui], "The native shell: logs, inspect, commands, profiler, loading and touch controls";
}

impl Module {
    pub const fn runs_in_a_page(self) -> bool {
        !matches!(self, Self::Video | Self::Xr)
    }

    pub fn closure(self) -> Vec<Module> {
        let mut found = vec![self];
        let mut index = 0;
        while index < found.len() {
            for need in found[index].needs() {
                if !found.contains(need) {
                    found.push(*need);
                }
            }
            index += 1;
        }
        found.sort();
        found
    }

    pub const fn is_language_owned(self) -> bool {
        matches!(self, Module::AstraShell)
    }
}

impl fmt::Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_round_trip() {
        for module in Module::ALL {
            assert_eq!(Module::parse(module.id()), Some(*module));
        }
        let mut ids: Vec<_> = Module::ALL.iter().map(|module| module.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), Module::ALL.len());
    }

    #[test]
    fn module_dependencies_exclude_self() {
        for module in Module::ALL {
            for need in module.needs() {
                assert!(
                    !need.closure().contains(module),
                    "{module} and {need} need each other"
                );
            }
        }
    }

    #[test]
    fn core_modules_depend_only_on_core() {
        for module in Module::ALL.iter().filter(|m| m.group() == Group::Core) {
            assert!(
                module
                    .needs()
                    .iter()
                    .all(|need| need.group() == Group::Core)
            );
        }
    }
}
