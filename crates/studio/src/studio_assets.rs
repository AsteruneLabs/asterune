include!(concat!(env!("OUT_DIR"), "/studio_program.rs"));

pub(crate) const PACKAGES: &[&asterune_game_core::bundled::BundledPackage] =
    &[&asterune_core_scripts::UI, &STUDIO];

pub(crate) const STUDIO_MAIN: &str = "StudioMain";
pub(crate) const HOME_MAIN: &str = "HomeMain";

#[cfg(test)]
pub(crate) fn install_modules(world: &mut asterune_game_core::World) {
    use asterune_game_core::{bundled, instance::InstanceOrigin, scripting};
    scripting::install_asterune_packages(world);
    let origin = InstanceOrigin::ToolTrusted;
    for package in PACKAGES {
        bundled::install(world, package, origin, |node| node.class == "Script");
    }
}

#[cfg(test)]
pub(crate) fn with_entry(
    mut config: asterune_engine::shell::ShellConfig,
    name: &'static str,
    source: &'static str,
) -> asterune_engine::shell::ShellConfig {
    use asterune_game_core::bundled::{
        BundledNode, BundledPackage, BundledRoot, BundledText, PackageTree,
    };
    let top = BundledNode {
        path: "",
        class: "ScreenGui",
        runs_on: 0,
        file: "",
        source: BundledText::Embedded(""),
        id: "",
    };
    let nodes: &'static [BundledNode] = Box::leak(Box::new([
        top,
        BundledNode {
            path: name,
            class: "Script",
            runs_on: asterune_game_core::side::RUNS_ON_CLIENT,
            file: name,
            source: BundledText::Embedded(source),
            id: "",
        },
    ]));
    let roots: &'static [BundledRoot] = Box::leak(Box::new([BundledRoot {
        folder: "AstGui",
        at: &[("EngineUI", "EngineUI"), ("AstGui", "ScreenGui")],
        nodes,
    }]));
    let probe: &'static BundledPackage =
        Box::leak(Box::new(BundledPackage::Embedded(PackageTree {
            name: "probe",
            alias: None,
            dir: "",
            manifest: "{}",
            roots,
        })));
    let mut packages = config.packages.to_vec();
    packages.push(probe);
    config.packages = Box::leak(packages.into_boxed_slice());
    config.entry = name;
    config
}

#[cfg(test)]
mod tests {
    use super::STUDIO;

    #[test]
    fn every_file_belongs_to_one_program() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/assets/studio");
        let found = asterune_astra_project::discover::discover(&root);
        assert!(found.errors.is_empty(), "{:?}", found.errors);
        assert!(
            found.loose.is_empty(),
            "files no program holds: {:?}",
            found.loose
        );
        let names: Vec<&str> = found
            .packages
            .iter()
            .map(|package| package.name())
            .collect();
        assert_eq!(names[0], "@asterune/studio");
        let studio = &found.packages[0];
        assert_eq!(
            studio.files().count(),
            STUDIO.scripts().count(),
            "every file is embedded"
        );
        for entry in [super::STUDIO_MAIN, super::HOME_MAIN] {
            assert!(STUDIO.script("AstGui", entry).is_some(), "{entry}");
        }
    }

    fn class_icons() -> Vec<(&'static str, &'static str)> {
        let source = STUDIO
            .scripts()
            .find(|asset| asset.name() == "ClassIconTable")
            .expect("the class icon table is bundled")
            .source
            .get();
        source
            .lines()
            .filter_map(|line| {
                let (class, rest) = line.trim().split_once(" = { icon = \"")?;
                Some((class, rest.split_once('"')?.0))
            })
            .collect()
    }

    #[test]
    fn class_icons_exist() {
        let icons = class_icons();
        let named: std::collections::HashSet<&str> =
            icons.iter().map(|(class, _)| *class).collect();
        let missing: Vec<&str> = asterune_game_core::api::classes()
            .filter(|spec| spec.id().is_some())
            .map(|spec| spec.name())
            .filter(|name| !named.contains(name))
            .collect();
        assert!(
            missing.is_empty(),
            "classes with no icon — add them to dev/tools/class-icons/mapping.py and run build.py: {missing:?}"
        );
        let carried: std::collections::HashSet<&str> =
            asterune_engine::assets::icons::VECTOR_SOURCES
                .iter()
                .map(|(name, _)| *name)
                .collect();
        let absent: Vec<&str> = icons
            .iter()
            .map(|(_, icon)| *icon)
            .filter(|icon| !carried.contains(icon))
            .collect();
        assert!(
            absent.is_empty(),
            "icons the engine does not carry: {absent:?}"
        );
    }

    #[test]
    fn class_icons_are_unique() {
        use asterune_game_core::instance::composition::looks;
        use asterune_game_core::instance::object::KINDS;

        let icons = class_icons();
        let user = icons
            .iter()
            .find(|(name, _)| *name == "UserComponent")
            .map(|(_, icon)| *icon);
        assert_eq!(
            user,
            Some(crate::host::USER_COMPONENT_ICON),
            "a place's own component wears the table's UserComponent row"
        );
        let mut wearers: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
        for (name, icon) in &icons {
            wearers.entry(icon).or_default().push((*name).to_owned());
        }
        for info in &KINDS {
            wearers
                .entry(info.icon)
                .or_default()
                .push(format!("component {}", info.label));
        }
        for look in looks::ALL {
            wearers
                .entry(look)
                .or_default()
                .push(format!("look {look}"));
        }
        let shared: Vec<String> = wearers
            .iter()
            .filter(|(_, names)| names.len() > 1)
            .map(|(icon, names)| format!("{icon}: {}", names.join(", ")))
            .collect();
        assert!(
            shared.is_empty(),
            "icons worn by more than one kind (dev/tools/class-icons/mapping.py, \
             object/registry.rs, composition::looks):\n{}",
            shared.join("\n")
        );
        let carried: std::collections::HashSet<&str> =
            asterune_engine::assets::icons::VECTOR_SOURCES
                .iter()
                .map(|(name, _)| *name)
                .collect();
        let absent: Vec<&str> = KINDS
            .iter()
            .map(|info| info.icon)
            .chain(looks::ALL.iter().copied())
            .filter(|icon| !carried.contains(icon))
            .collect();
        assert!(
            absent.is_empty(),
            "component and look icons the engine does not carry: {absent:?}"
        );
    }
}
