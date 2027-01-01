use crate::enums;
use crate::scripting::values::identity::LuaEnumItem;

pub(crate) fn material_enum_item(wire_id: u8) -> LuaEnumItem {
    let (name, value) = enums::MATERIALS
        .get(wire_id as usize)
        .copied()
        .unwrap_or(("Air", 1792));
    LuaEnumItem {
        enum_type: "Material",
        name,
        value,
    }
}
