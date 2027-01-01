use anyhow::Result;
use asterune_game_core::World;
use asterune_game_core::bundled::{self, BundledNode};
use asterune_game_core::instance::{ClassId, InstanceOrigin};
#[cfg(feature = "astra")]
use asterune_game_core::scripting;

use crate::app::core_ui::CoreUi;
#[cfg(feature = "audio")]
use crate::assets::sounds::LIBRARY;
use crate::core_scripts::CoreOverlay;
use crate::{diagnostics, settings};

#[cfg(feature = "audio")]
pub(super) fn open_audio() -> asterune_audio::AudioEngine {
    let audio = asterune_audio::AudioEngine::new();
    audio.register_library(LIBRARY);
    audio
}

pub(super) fn install_native(
    world: &mut World,
    networked: bool,
    install: Option<asterune_game_core::native::Install>,
) -> Result<()> {
    use asterune_game_core::schedule::Role;

    fn no_game(_: &mut asterune_game_core::native::App) -> asterune_game_core::native::Result {
        Ok(())
    }
    let scripts = native_core_scripts(world);
    let role = if networked { Role::Client } else { Role::Solo };
    world
        .install_game(role, &scripts, install.unwrap_or(no_game))
        .map_err(|error| anyhow::anyhow!("the game's install failed: {error}"))
}

pub(super) fn native_core_scripts(world: &World) -> Vec<asterune_game_core::native::CoreScript> {
    let overlay = world
        .data_model
        .get_service(ClassId::EngineUI)
        .and_then(|engine_ui| CoreOverlay::read(world.instances(), engine_ui));
    let deleted = overlay
        .as_ref()
        .map(CoreOverlay::deleted_set)
        .unwrap_or_default();
    let mut scripts = asterune_core_scripts::native::defaults_except(&deleted);
    scripts.extend(
        asterune_core_scripts::native::ENGINE
            .iter()
            .filter(|script| !deleted.contains(script.id))
            .copied(),
    );
    #[cfg(not(feature = "astra-shell"))]
    scripts.extend(
        asterune_core_scripts::native::shell::SCRIPTS
            .iter()
            .filter(|script| !deleted.contains(script.id))
            .copied(),
    );
    scripts
}

pub(crate) fn take_render_graph(world: &mut World) -> Result<crate::render::graph::RenderGraph> {
    world
        .native_mut()
        .and_then(|native| {
            native
                .resources_mut()
                .take::<crate::render::graph::RenderGraphBuilder>()
        })
        .unwrap_or_default()
        .compile()
        .map_err(|error| anyhow::anyhow!("the game's render graph: {error}"))
}

pub(super) fn ensure_core_scripts(world: &mut World, origin: InstanceOrigin) {
    use asterune_game_core::instance::ClassId;

    #[cfg(feature = "astra")]
    scripting::install_asterune_packages(world);

    let Some(engine_ui) = world.data_model.get_service(ClassId::EngineUI) else {
        return;
    };
    if world
        .instances()
        .find_first_child(engine_ui, "AstGui", false)
        .is_none()
    {
        return;
    }

    let deleted = CoreOverlay::read(world.instances(), engine_ui)
        .map(|overlay| overlay.deleted_set())
        .unwrap_or_default();
    let gone = |node: &BundledNode| deleted.contains(node.id);

    #[cfg(feature = "astra-shell")]
    {
        use asterune_core_scripts::{CONSOLE, CORE, GAME_UI, UI};
        bundled::install(world, &GAME_UI, origin, gone);
        bundled::install(world, &CORE, origin, gone);
        bundled::install(world, &UI, InstanceOrigin::ToolTrusted, |_| false);
        bundled::install(world, &CONSOLE, InstanceOrigin::ToolTrusted, |_| false);
        #[cfg(feature = "dev-tools")]
        bundled::install(
            world,
            &asterune_core_scripts::DEVTOOLS,
            InstanceOrigin::ToolTrusted,
            |_| false,
        );
    }
    #[cfg(not(feature = "astra-shell"))]
    let _ = (gone, origin);
}

pub(super) fn ensure_engine_descriptor(world: &mut World) {
    use asterune_game_core::instance::ClassId;
    use asterune_game_core::reflection::Variant;

    let Some(engine_ui) = world.data_model.get_service(ClassId::EngineUI) else {
        return;
    };
    let Some(modules) = world
        .instances()
        .find_first_child(engine_ui, "CoreScripts", false)
    else {
        return;
    };
    let build = settings::application()
        .and_then(|application| application.build_id)
        .unwrap_or_default();
    for (name, value) in [
        ("EngineVersion", crate::VERSION.to_owned()),
        ("GameBuild", build),
        ("Diagnostics", diagnostics::summary()),
    ] {
        let _ = world
            .instances_mut()
            .set_attribute(modules, name, Variant::String(value));
    }
}

pub(super) fn install_client_shell(world: &mut World, networked: bool) -> Result<CoreUi> {
    use asterune_game_core::reflection::Variant;

    let core_ui = CoreUi::install(&mut world.data_model, networked)?;
    world.set_client_settings(crate::settings::player::resolved());
    ensure_core_scripts(world, InstanceOrigin::EngineDefault);
    ensure_engine_descriptor(world);
    if let Some(core) = world.data_model.get_service(ClassId::EngineUI)
        && let Some(modules) = world
            .instances()
            .find_first_child(core, "CoreScripts", false)
    {
        let _ = world
            .instances_mut()
            .set_attribute(modules, "Networked", Variant::Bool(networked));
    }
    Ok(core_ui)
}
