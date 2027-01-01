mod shaders {
    use std::fs;

    use crate::export::{PlayerProfile, TemplateDescriptor};
    use crate::project::application;
    use crate::{ExportRequest, ExportTarget, OpenScenes, StudioProject, Templates, export};
    use asterune_engine::player::{MANIFEST_FILE, PlayerManifest};

    #[test]
    fn shader_override_manifest_rejects_invalid_entries() {
        let root = asterune_testkit::scratch("export-shader-overrides");
        let templates = root.join("templates");
        let target = ExportTarget::LinuxX86_64;
        let folder = templates.join(target.key());
        fs::create_dir_all(&folder).unwrap();
        let mut bytes = b"test player".to_vec();
        bytes.extend_from_slice(&asterune_volume::keyslot::EMPTY);
        fs::write(folder.join(target.player_binary()), &bytes).unwrap();
        let mut descriptor = TemplateDescriptor::of_this_engine(target, PlayerProfile::Release);
        descriptor.sha256 = asterune_game_core::assets::sha256_hex(&bytes);
        fs::write(folder.join(TemplateDescriptor::FILE), descriptor.to_json()).unwrap();
        let templates = Templates::locate_from(Some(&templates), None, PlayerProfile::Release);
        let project = StudioProject::create(root.join("game"), "Painted").unwrap();
        let file = asterune_engine::shaders::project::create_override(
            project.root(),
            "post/tonemap",
            "26.1",
        )
        .unwrap();
        let mut manifest = application::read(project.root()).unwrap();
        manifest
            .runtime
            .shaders
            .insert("builtin://post/tonemap".into(), file.clone());
        application::write(project.root(), &manifest).unwrap();
        let out = root.join("out");
        let request = ExportRequest {
            directory: out.clone(),
            targets: vec![ExportTarget::LinuxX86_64],
            ..Default::default()
        };
        export(&project, &OpenScenes::default(), &templates, &request).unwrap();
        let shipped =
            PlayerManifest::read(&out.join("Painted-linux-x86_64").join(MANIFEST_FILE)).unwrap();
        assert_eq!(
            shipped
                .shaders
                .get("builtin://post/tonemap")
                .map(String::as_str),
            asterune_engine::shaders::builtin("post/tonemap"),
            "the override's text ships"
        );

        std::fs::write(
            project.root().join(&file),
            format!(
                "{}\nfn broken() -> f32 {{ return nope; }}\n",
                asterune_engine::shaders::builtin("post/tonemap").unwrap()
            ),
        )
        .unwrap();
        if asterune_engine::shaders::check_with_renderer(Vec::new()).is_err() {
            eprintln!("no GPU to check shader overrides with");
            return;
        }
        let error = export(&project, &OpenScenes::default(), &templates, &request)
            .unwrap_err()
            .to_string();
        assert!(error.contains("tonemap.wgsl"), "{error}");
        let _ = fs::remove_dir_all(root);
    }
}
