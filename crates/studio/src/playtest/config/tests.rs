use super::*;

#[test]
fn launch_names_the_material_library() {
    let mut command = Command::new("game");
    LaunchSettings::default().materials_from_launch(&mut command);
    let folder = command
        .get_envs()
        .find(|(name, _)| *name == asterune_env::MATERIAL_LIBRARY.name())
        .and_then(|(_, folder)| folder)
        .expect("the library's folder");
    assert!(std::path::Path::new(folder).join("wood.astmat").is_file());
}

#[test]
fn play_topology_presets() {
    assert_eq!(
        PlayTopology::PLAY,
        PlayTopology {
            clients: 1,
            server: false,
            connect: None,
        }
    );
    assert_eq!(PlayTopology::PLAY.label(), "Playtest");
    assert_eq!(PlayTopology::new(0, true).label(), "Dedicated server");
    assert_eq!(PlayTopology::new(1, true).label(), "Client and server");
    assert_eq!(PlayTopology::new(4, true).label(), "4 clients + server");
    assert_eq!(
        PlayTopology::new(64, true).clients,
        PlayTopology::MAX_CLIENTS
    );
}

#[test]
fn emulation_presets_round_trip_and_fit_screen() {
    for emulation in Emulation::ALL {
        assert_eq!(Emulation::parse(emulation.id()), Some(emulation));
        let (width, height) = emulation.window();
        let (screen_width, screen_height) = emulation.screen();
        let scale = (width as f32 / screen_width as f32).min(height as f32 / screen_height as f32);
        assert!(
            (0.9..=1.6).contains(&scale),
            "{emulation:?} scales by {scale}"
        );
        assert_eq!(
            width > height,
            screen_width > screen_height,
            "{emulation:?} keeps its orientation"
        );
    }
    assert_eq!(Emulation::parse("toaster"), None);
    let mut command = Command::new("true");
    Emulation::apply(Some(Emulation::Phone), &mut command);
    let envs: Vec<_> = command.get_envs().collect();
    assert!(
        envs.iter()
            .any(|(k, v)| *k == asterune_env::GUI_SCALE.name()
                && *v == Some(std::ffi::OsStr::new("fit:915x412")))
    );
    let mut command = Command::new("true");
    Emulation::apply(Some(Emulation::VrSimulator), &mut command);
    let envs: Vec<_> = command.get_envs().collect();
    assert!(envs.iter().any(
        |(k, v)| *k == asterune_env::VR.name() && *v == Some(std::ffi::OsStr::new("simulate"))
    ));
    let mut command = Command::new("true");
    Emulation::apply(Some(Emulation::VrHeadset), &mut command);
    let envs: Vec<_> = command.get_envs().collect();
    assert!(
        envs.iter()
            .any(|(k, v)| *k == asterune_env::VR.name() && *v == Some(std::ffi::OsStr::new("1")))
    );
}
