use std::collections::BTreeSet;

use anyhow::{Context, Result};
use asterune_build::native::{self, NativeProject};
use asterune_core_types::enums::{MATERIALS, material_name};
use asterune_core_types::materials::library;
use asterune_core_types::materials::pack::MaterialPack;
use asterune_game_core::instance::{InstanceArena, InstanceComponent};
use asterune_game_core::reflection::{self, EnumValue, Variant};

use crate::library::references::source_of;

pub fn used(places: &[(String, InstanceArena)]) -> BTreeSet<&'static str> {
    let mut found = BTreeSet::new();
    for (_, arena) in places {
        for node in arena.iter() {
            for slot in reflection::slots(arena, node.id) {
                if slot.name == "Collider.Material" {
                    continue;
                }
                if let Variant::Enum(EnumValue {
                    enum_name: "Material",
                    value,
                }) = slot.value
                {
                    found.extend(u8::try_from(value).ok().map(material_name));
                }
            }
            if let InstanceComponent::Terrain(terrain) = &node.component {
                let ground = terrain.field.built_in_materials();
                found.extend(
                    ground
                        .into_iter()
                        .filter_map(|one| one.wire())
                        .map(material_name),
                );
            }
            if let Some(source) = source_of(arena, node) {
                found.extend(named_in(&source));
            }
        }
    }
    found
}

fn named_in(source: &str) -> BTreeSet<&'static str> {
    let mut found = BTreeSet::new();
    let word = |character: char| character.is_alphanumeric() || character == '_';
    let mut rest = source;
    while let Some(at) = rest.find("Enum.Material") {
        rest = &rest[at + "Enum.Material".len()..];
        match rest.chars().next() {
            Some('.') => {}
            Some(next) if word(next) => continue,
            _ => return MATERIALS.iter().map(|(name, _)| *name).collect(),
        }
        let name = rest[1..]
            .split(|next| !word(next))
            .next()
            .unwrap_or_default();
        found.extend(known(name));
    }
    for quote in ['"', '\''] {
        found.extend(source.split(quote).filter_map(known));
    }
    found
}

pub fn used_by_rust(project: &NativeProject) -> Result<BTreeSet<&'static str>> {
    let mut found = BTreeSet::new();
    for path in native::source_files(project) {
        if path.extension().is_some_and(|extension| extension == "rs") {
            let source = asterune_platform::fs::read_to_string(&path)
                .with_context(|| path.display().to_string())?;
            found.extend(named_in_rust(&source));
        }
    }
    Ok(found)
}

fn named_in_rust(source: &str) -> BTreeSet<&'static str> {
    let looked_up = source
        .split("Material::")
        .skip(1)
        .any(|rest| match rest.split_once('(') {
            Some(("named" | "from_name", name)) => !name.trim_start().starts_with('"'),
            Some(("from_index" | "built_in", _)) => true,
            _ => false,
        });
    if looked_up {
        return MATERIALS.iter().map(|(name, _)| *name).collect();
    }
    let constants = source.split("Material::").skip(1).filter_map(|rest| {
        let constant = rest
            .split(|next: char| !next.is_ascii_alphanumeric() && next != '_')
            .next()?;
        let mut names = MATERIALS.iter().map(|(known, _)| *known);
        names.find(|known| is_constant_of(constant, known))
    });
    constants
        .chain(source.split('"').filter_map(known))
        .collect()
}

fn is_constant_of(constant: &str, name: &str) -> bool {
    constant.bytes().all(|byte| !byte.is_ascii_lowercase())
        && constant.replace('_', "").eq_ignore_ascii_case(name)
}

fn known(name: &str) -> Option<&'static str> {
    let mut names = MATERIALS.iter().map(|(known, _)| *known);
    names.find(|known| *known == name)
}

pub fn pack(used: &BTreeSet<&'static str>) -> Result<Option<Vec<u8>>> {
    let packs = library::files()
        .iter()
        .map(|path| Ok(MaterialPack::parse(&asterune_platform::fs::read(path)?)?))
        .collect::<Result<Vec<_>>>()?;
    if packs.is_empty() {
        return Ok(None);
    }
    let used = used.iter().copied().collect();
    Ok(Some(library::with_pictures_of(&packs, &used)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_name_materials_by_enum_and_string() {
        let source = r#"
            part.Material = Enum.Material.Brick
            local look = "WoodPlanks"
            local kind: Enum.MaterialKind = nil
            print("Metal pipes", Grass)
        "#;
        assert_eq!(named_in(source), BTreeSet::from(["Brick", "WoodPlanks"]));
    }

    #[test]
    fn rust_names_materials_by_constant_and_string() {
        let source = r#"
            wall.material(Material::WOOD_PLANKS);
            ground.fill(TerrainMaterial::GRASS);
            let named = Material::named("Brick");
            let kind = MaterialKind::METAL;
        "#;
        assert_eq!(
            named_in_rust(source),
            BTreeSet::from(["WoodPlanks", "Grass", "Brick"])
        );
    }

    #[test]
    fn dynamic_rust_material_lookup_includes_all_materials() {
        for source in ["Material::named(&name)", "TerrainMaterial::built_in()"] {
            assert_eq!(named_in_rust(source).len(), MATERIALS.len(), "{source}");
        }
    }

    #[test]
    fn script_enum_access_includes_all_materials() {
        for source in [
            "Enum.Material[name]",
            "Enum.Material:GetEnumItems()",
            "local all = Enum.Material",
        ] {
            assert_eq!(named_in(source).len(), MATERIALS.len(), "{source}");
        }
    }
}
