use glam::{DQuat, EulerRot};

use super::ids::{decode_id, encode_id};
use super::schema::Kind;
use super::syntax::Json;
use crate::reflection::AttributeValue;
use crate::serialize::props::PropVal;

pub(crate) type ValueError = String;

pub(crate) fn f32_array(values: &[f32]) -> Json {
    Json::Array(values.iter().map(|value| Json::f32(*value)).collect())
}

fn read_f32s<const N: usize>(value: &Json) -> Result<[f32; N], ValueError> {
    let items = value
        .as_array()
        .filter(|items| items.len() == N)
        .ok_or_else(|| format!("expected an array of {N} numbers"))?;
    let mut out = [0.0f32; N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item.as_f32().ok_or("expected a number")?;
        if slot.is_nan() {
            return Err("NaN is not a value".into());
        }
    }
    Ok(out)
}

fn is_identity(rotation: [f32; 4]) -> bool {
    rotation.map(f32::to_bits) == [0.0f32, 0.0, 0.0, 1.0].map(f32::to_bits)
}

fn quaternion_from_degrees(degrees: [f64; 3]) -> [f32; 4] {
    let q = DQuat::from_euler(
        EulerRot::XYZ,
        degrees[0].to_radians(),
        degrees[1].to_radians(),
        degrees[2].to_radians(),
    );
    [q.x as f32, q.y as f32, q.z as f32, q.w as f32]
}

fn decimal(value: f64, places: usize) -> String {
    let mut text = format!("{value:.places$}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

fn degrees_for(rotation: [f32; 4]) -> Option<[String; 3]> {
    let q = DQuat::from_xyzw(
        f64::from(rotation[0]),
        f64::from(rotation[1]),
        f64::from(rotation[2]),
        f64::from(rotation[3]),
    );
    let (x, y, z) = q.to_euler(EulerRot::XYZ);
    let (x, y, z) = (x.to_degrees(), y.to_degrees(), z.to_degrees());
    let mut candidates = vec![[x, y, z]];
    if (y.abs() - 90.0).abs() < 1.0e-3 {
        let matrix = glam::DMat3::from_quat(q);
        let (m10, m11) = (matrix.col(0).y, matrix.col(1).y);
        for theta in [m10.atan2(m11), (-m10).atan2(m11)].map(f64::to_degrees) {
            candidates.extend([[theta, y, 0.0], [0.0, y, theta]]);
        }
        candidates.extend([
            [x + z, y, 0.0],
            [x - z, y, 0.0],
            [0.0, y, z + x],
            [0.0, y, z - x],
        ]);
    }
    let flipped: Vec<[f64; 3]> = candidates
        .iter()
        .flat_map(|[x, y, z]| {
            let turn = if *x > 0.0 { -360.0 } else { 360.0 };
            [[x + turn, *y, *z], [-x.signum() * 180.0 * 2.0 + x, *y, *z]]
        })
        .collect();
    candidates.extend(flipped);
    let wanted = rotation.map(f32::to_bits);
    for places in 0..=9 {
        for ideal in &candidates {
            let exact = ideal.map(|angle| decimal(angle, places));
            let tidy = exact
                .clone()
                .map(|text| if text == "-0" { "0".to_owned() } else { text });
            for texts in [tidy, exact] {
                let read = [0, 1, 2].map(|axis| texts[axis].parse::<f64>().unwrap_or(f64::NAN));
                if quaternion_from_degrees(read).map(f32::to_bits) == wanted {
                    return Some(texts);
                }
            }
        }
    }
    None
}

pub(crate) fn transform_json(position: [f32; 3], rotation: [f32; 4]) -> Json {
    let mut out = Json::object();
    if position.map(f32::to_bits) != [0u32; 3] {
        out.push("position", f32_array(&position));
    }
    if !is_identity(rotation) {
        match degrees_for(rotation) {
            Some(texts) => out.push(
                "rotation",
                Json::Array(
                    texts
                        .into_iter()
                        .map(|text| Json::Number(text.into()))
                        .collect(),
                ),
            ),
            None => out.push("quaternion", f32_array(&rotation)),
        }
    }
    out
}

pub(crate) fn read_transform(value: &Json) -> Result<([f32; 3], [f32; 4]), ValueError> {
    let Json::Object(members) = value else {
        return Err("expected an object with position and rotation".into());
    };
    let mut position = [0.0; 3];
    let mut rotation = [0.0, 0.0, 0.0, 1.0];
    let mut turned = false;
    for member in members {
        match member.key.as_str() {
            "position" => position = read_f32s(&member.value)?,
            "rotation" | "quaternion" if turned => {
                return Err("give rotation or quaternion, not both".into());
            }
            "rotation" => {
                let items = member
                    .value
                    .as_array()
                    .filter(|items| items.len() == 3)
                    .ok_or("rotation is three angles in degrees")?;
                let mut degrees = [0.0f64; 3];
                for (slot, item) in degrees.iter_mut().zip(items) {
                    *slot = item
                        .as_f64()
                        .filter(|v| v.is_finite())
                        .ok_or("expected a number")?;
                }
                rotation = quaternion_from_degrees(degrees);
                turned = true;
            }
            "quaternion" => {
                rotation = read_f32s(&member.value)?;
                turned = true;
            }
            other => return Err(format!("unknown Transform key \"{other}\"")),
        }
    }
    Ok((position, rotation))
}

pub(crate) fn color_json(color: [f32; 3]) -> Json {
    let channel = |value: f32| {
        let k = (value * 255.0).round();
        ((0.0..=255.0).contains(&k) && (k / 255.0).to_bits() == value.to_bits()).then_some(k as u8)
    };
    match (channel(color[0]), channel(color[1]), channel(color[2])) {
        (Some(r), Some(g), Some(b)) => Json::String(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => f32_array(&color),
    }
}

pub(crate) fn read_color(value: &Json) -> Result<[f32; 3], ValueError> {
    if let Some(text) = value.as_str() {
        let hex = text
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("a colour is \"#rrggbb\" or three numbers")?;
        let channel = |at: usize| {
            u8::from_str_radix(&hex[at..at + 2], 16)
                .map(|k| f32::from(k) / 255.0)
                .map_err(|_| "a colour is \"#rrggbb\" or three numbers".to_owned())
        };
        return Ok([channel(0)?, channel(2)?, channel(4)?]);
    }
    read_f32s(value)
}

pub(crate) fn linear_color_json(color: [f32; 3]) -> Json {
    let codes = color.map(crate::color::linear_channel_to_srgb_u8);
    if codes.map(srgb_code_to_linear).map(f32::to_bits) == color.map(f32::to_bits) {
        let [r, g, b] = codes;
        return Json::String(format!("#{r:02x}{g:02x}{b:02x}"));
    }
    f32_array(&color)
}

pub(crate) fn read_linear_color(value: &Json) -> Result<[f32; 3], ValueError> {
    let color = read_color(value)?;
    Ok(if value.as_str().is_some() {
        color.map(crate::color::srgb_channel_to_linear)
    } else {
        color
    })
}

fn srgb_code_to_linear(code: u8) -> f32 {
    crate::color::srgb_channel_to_linear(f32::from(code) / 255.0)
}

pub(crate) type TokenEnum = Option<(&'static str, bool)>;

pub(crate) fn prop_json(
    value: &PropVal,
    enum_name: TokenEnum,
    unique_of: &dyn Fn(u64) -> Option<u64>,
) -> Option<Json> {
    Some(match value {
        PropVal::String(text) | PropVal::Content(text) => Json::String(text.clone()),
        PropVal::Bool(value) => Json::Bool(*value),
        PropVal::Int(value) => Json::int(i64::from(*value)),
        PropVal::Float(value) => Json::f32(*value),
        PropVal::Double(value) => Json::f64(*value),
        PropVal::Token(token) => token_json(*token, enum_name),
        PropVal::Color(color) => color_json(*color),
        PropVal::Vector2(value) => f32_array(value),
        PropVal::Vector3(value) => f32_array(value),
        PropVal::UDim2 { x, y } => Json::Array(vec![
            Json::f32(x.0),
            Json::int(i64::from(x.1)),
            Json::f32(y.0),
            Json::int(i64::from(y.1)),
        ]),
        PropVal::Transform { position, rotation } => transform_json(*position, *rotation),
        PropVal::Ref(None) => Json::Null,
        PropVal::Ref(Some(id)) => Json::String(encode_id(unique_of(*id)?)),
        PropVal::PhysicalProperties(None) => Json::Null,
        PropVal::PhysicalProperties(Some(values)) => {
            let mut out = Json::object();
            for (key, value) in [
                "density",
                "friction",
                "elasticity",
                "frictionWeight",
                "elasticityWeight",
            ]
            .into_iter()
            .zip(values)
            {
                out.push(key, Json::f32(*value));
            }
            out
        }
        PropVal::BlobRef(_, hash) => Json::String(hash.to_hex()),
        PropVal::Blob(_) => return None,
    })
}

fn token_json(token: u32, enum_name: TokenEnum) -> Json {
    let named = enum_name.and_then(|(enum_name, indexed)| {
        let items = crate::enums::enum_items(enum_name)?;
        let name = if indexed {
            items.get(token as usize).map(|(name, _)| *name)?
        } else {
            items
                .iter()
                .find(|(_, value)| *value == token)
                .map(|(name, _)| *name)?
        };
        (token_of(enum_name, indexed, name) == Some(token)).then_some(name)
    });
    match named {
        Some(name) => Json::string(name),
        None => Json::uint(u64::from(token)),
    }
}

fn token_of(enum_name: &str, indexed: bool, name: &str) -> Option<u32> {
    let items = crate::enums::enum_items(enum_name)?;
    if indexed {
        items
            .iter()
            .position(|(item, _)| *item == name)
            .map(|at| at as u32)
    } else {
        crate::enums::enum_item_value(enum_name, name)
    }
}

pub(crate) fn read_prop(
    value: &Json,
    kind: Kind,
    enum_name: TokenEnum,
) -> Result<PropVal, ValueError> {
    let number = |value: &Json| {
        value
            .as_f32()
            .filter(|v| !v.is_nan())
            .ok_or("expected a number")
    };
    Ok(match kind {
        Kind::String => PropVal::String(value.as_str().ok_or("expected a string")?.to_owned()),
        Kind::Content => PropVal::Content(value.as_str().ok_or("expected a string")?.to_owned()),
        Kind::Bool => PropVal::Bool(value.as_bool().ok_or("expected true or false")?),
        Kind::Int => PropVal::Int(
            value
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or("expected a whole number")?,
        ),
        Kind::Float => PropVal::Float(number(value)?),
        Kind::Double => PropVal::Double(
            value
                .as_f64()
                .filter(|v| !v.is_nan())
                .ok_or("expected a number")?,
        ),
        Kind::Token => match value {
            Json::String(name) => PropVal::Token(
                enum_name
                    .and_then(|(enum_name, indexed)| token_of(enum_name, indexed, name))
                    .ok_or_else(|| match enum_name {
                        Some((enum_name, _)) => format!("\"{name}\" is not an item of {enum_name}"),
                        None => format!("\"{name}\" is not an item of this property's enum"),
                    })?,
            ),
            _ => PropVal::Token(
                value
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or("expected an enum item's name")?,
            ),
        },
        Kind::Color => PropVal::Color(read_color(value)?),
        Kind::Vector2 => PropVal::Vector2(read_f32s(value)?),
        Kind::Vector3 => PropVal::Vector3(read_f32s(value)?),
        Kind::UDim2 => {
            let items = value
                .as_array()
                .filter(|items| items.len() == 4)
                .ok_or("a UDim2 is [xScale, xOffset, yScale, yOffset]")?;
            let offset = |item: &Json| {
                item.as_i64()
                    .and_then(|v| i32::try_from(v).ok())
                    .ok_or("an offset is a whole number")
            };
            PropVal::UDim2 {
                x: (number(&items[0])?, offset(&items[1])?),
                y: (number(&items[2])?, offset(&items[3])?),
            }
        }
        Kind::Transform => {
            let (position, rotation) = read_transform(value)?;
            PropVal::Transform { position, rotation }
        }
        Kind::Ref => match value {
            Json::Null => PropVal::Ref(None),
            Json::String(text) => PropVal::Ref(Some(
                decode_id(text).ok_or_else(|| format!("\"{text}\" is not an instance id"))?,
            )),
            _ => return Err("expected an instance id".into()),
        },
        Kind::Physical => match value {
            Json::Null => PropVal::PhysicalProperties(None),
            Json::Object(_) => {
                let mut values = [0.0f32; 5];
                let keys = [
                    "density",
                    "friction",
                    "elasticity",
                    "frictionWeight",
                    "elasticityWeight",
                ];
                for member in value.members() {
                    let slot = keys
                        .iter()
                        .position(|key| *key == member.key)
                        .ok_or_else(|| format!("unknown physical property \"{}\"", member.key))?;
                    values[slot] = number(&member.value)?;
                }
                PropVal::PhysicalProperties(Some(values))
            }
            _ => return Err("expected physical properties or null".into()),
        },
        Kind::Blob => return Err("binary data is not written inline".into()),
    })
}

pub(crate) fn guess_kind(value: &Json) -> Option<Kind> {
    Some(match value {
        Json::Bool(_) => Kind::Bool,
        Json::Number(text) if text.contains(['.', 'e', 'E']) => Kind::Float,
        Json::Number(_) => Kind::Int,
        Json::String(text) if text.starts_with('#') && text.len() == 7 => Kind::Color,
        Json::String(_) => Kind::String,
        Json::Array(items) if items.len() == 2 => Kind::Vector2,
        Json::Array(items) if items.len() == 3 => Kind::Vector3,
        Json::Array(items) if items.len() == 4 => Kind::UDim2,
        Json::Object(_) if value.get("density").is_some() => Kind::Physical,
        Json::Object(_) => Kind::Transform,
        _ => return None,
    })
}

pub(crate) fn attribute_json(
    value: &AttributeValue,
    unique_of: &dyn Fn(u64) -> Option<u64>,
) -> Json {
    let tagged = |tag: &str, inner: Json| {
        let mut out = Json::object();
        out.push(tag, inner);
        out
    };
    match value {
        AttributeValue::Bool(value) => Json::Bool(*value),
        AttributeValue::Float(value) => Json::f64(*value),
        AttributeValue::String(text) => Json::String(text.clone()),
        AttributeValue::Int(value) => tagged("Int", Json::int(*value)),
        AttributeValue::Vector2(value) => tagged("Vector2", f32_array(value)),
        AttributeValue::Vector3(value) => tagged("Vector3", f32_array(value)),
        AttributeValue::Color(value) => tagged("Color", color_json(*value)),
        AttributeValue::Transform { position, rotation } => {
            tagged("Transform", transform_json(*position, *rotation))
        }
        AttributeValue::UDim { scale, offset } => tagged(
            "UDim",
            Json::Array(vec![Json::f32(*scale), Json::int(i64::from(*offset))]),
        ),
        AttributeValue::UDim2 { x, y } => tagged(
            "UDim2",
            prop_json(&PropVal::UDim2 { x: *x, y: *y }, None, unique_of).unwrap_or(Json::Null),
        ),
        AttributeValue::NumberRange(value) => tagged("NumberRange", f32_array(value)),
        AttributeValue::NumberSequence(keys) => tagged(
            "NumberSequence",
            Json::Array(
                keys.iter()
                    .map(|(t, v, e)| f32_array(&[*t, *v, *e]))
                    .collect(),
            ),
        ),
        AttributeValue::ColorSequence(keys) => tagged(
            "ColorSequence",
            Json::Array(
                keys.iter()
                    .map(|(t, color)| Json::Array(vec![Json::f32(*t), color_json(*color)]))
                    .collect(),
            ),
        ),
        AttributeValue::Region3 { min, max } => {
            let mut region = Json::object();
            region.push("min", f32_array(min));
            region.push("max", f32_array(max));
            tagged("Region3", region)
        }
        AttributeValue::Instance(target) => tagged(
            "Instance",
            target
                .and_then(unique_of)
                .map_or(Json::Null, |id| Json::String(encode_id(id))),
        ),
    }
}

pub(crate) fn read_attribute(value: &Json) -> Result<AttributeValue, ValueError> {
    Ok(match value {
        Json::Bool(value) => AttributeValue::Bool(*value),
        Json::Number(_) => AttributeValue::Float(
            value
                .as_f64()
                .filter(|v| !v.is_nan())
                .ok_or("expected a number")?,
        ),
        Json::String(text) => AttributeValue::String(text.clone()),
        Json::Object(members) if members.len() == 1 => {
            let inner = &members[0].value;
            match members[0].key.as_str() {
                "Int" => AttributeValue::Int(inner.as_i64().ok_or("expected a whole number")?),
                "Vector2" => AttributeValue::Vector2(read_f32s(inner)?),
                "Vector3" => AttributeValue::Vector3(read_f32s(inner)?),
                "Color" => AttributeValue::Color(read_color(inner)?),
                "Transform" => {
                    let (position, rotation) = read_transform(inner)?;
                    AttributeValue::Transform { position, rotation }
                }
                "UDim" => {
                    let items = inner
                        .as_array()
                        .filter(|items| items.len() == 2)
                        .ok_or("a UDim is [scale, offset]")?;
                    AttributeValue::UDim {
                        scale: items[0].as_f32().ok_or("expected a number")?,
                        offset: items[1]
                            .as_i64()
                            .and_then(|v| i32::try_from(v).ok())
                            .ok_or("an offset is a whole number")?,
                    }
                }
                "UDim2" => match read_prop(inner, Kind::UDim2, None)? {
                    PropVal::UDim2 { x, y } => AttributeValue::UDim2 { x, y },
                    _ => unreachable!(),
                },
                "NumberRange" => AttributeValue::NumberRange(read_f32s(inner)?),
                "NumberSequence" => AttributeValue::NumberSequence(
                    inner
                        .as_array()
                        .ok_or("a NumberSequence is a list of [time, value, envelope]")?
                        .iter()
                        .map(|key| read_f32s::<3>(key).map(|[t, v, e]| (t, v, e)))
                        .collect::<Result<_, _>>()?,
                ),
                "ColorSequence" => AttributeValue::ColorSequence(
                    inner
                        .as_array()
                        .ok_or("a ColorSequence is a list of [time, colour]")?
                        .iter()
                        .map(|key| {
                            let pair = key
                                .as_array()
                                .filter(|pair| pair.len() == 2)
                                .ok_or("a ColorSequence key is [time, colour]")?;
                            Ok((
                                pair[0].as_f32().ok_or("expected a number")?,
                                read_color(&pair[1])?,
                            ))
                        })
                        .collect::<Result<_, ValueError>>()?,
                ),
                "Region3" => AttributeValue::Region3 {
                    min: read_f32s(inner.get("min").ok_or("a Region3 has min and max")?)?,
                    max: read_f32s(inner.get("max").ok_or("a Region3 has min and max")?)?,
                },
                "Instance" => AttributeValue::Instance(match inner {
                    Json::Null => None,
                    Json::String(text) => Some(
                        decode_id(text)
                            .ok_or_else(|| format!("\"{text}\" is not an instance id"))?,
                    ),
                    _ => return Err("expected an instance id or null".into()),
                }),
                other => return Err(format!("unknown attribute type \"{other}\"")),
            }
        }
        _ => return Err("an attribute is a bool, number, string or {\"Type\": value}".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(position: [f32; 3], rotation: [f32; 4]) -> Json {
        let json = transform_json(position, rotation);
        let (p, r) = read_transform(&json).unwrap();
        assert_eq!(p.map(f32::to_bits), position.map(f32::to_bits), "{json:?}");
        assert_eq!(r.map(f32::to_bits), rotation.map(f32::to_bits), "{json:?}");
        json
    }

    #[test]
    fn transforms_round_trip_bit_exactly() {
        assert_eq!(round_trip([0.0; 3], [0.0, 0.0, 0.0, 1.0]), Json::object());
        let quarter = quaternion_from_degrees([0.0, 90.0, 0.0]);
        let json = round_trip([1.0, 2.5, -0.0], quarter);
        assert_eq!(json.get("rotation").unwrap().to_compact(), "[0,90,0]");
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let mut by_degrees = 0;
        for _ in 0..20_000 {
            let q = DQuat::from_xyzw(next(), next(), next(), next()).normalize();
            let rotation = [q.x as f32, q.y as f32, q.z as f32, q.w as f32];
            if round_trip([0.0; 3], rotation).get("rotation").is_some() {
                by_degrees += 1;
            }
            let degrees = [next() * 180.0, next() * 90.0, next() * 180.0].map(|d| d.round());
            let snapped = quaternion_from_degrees(degrees);
            assert!(
                round_trip([0.0; 3], snapped).get("rotation").is_some(),
                "{degrees:?} -> {snapped:?} -> {:?}",
                DQuat::from_xyzw(
                    snapped[0].into(),
                    snapped[1].into(),
                    snapped[2].into(),
                    snapped[3].into()
                )
                .to_euler(EulerRot::XYZ)
            );
        }
        assert!(by_degrees > 0);
    }

    #[test]
    fn colours_are_hex_when_exact() {
        assert_eq!(
            color_json([1.0, 0.0, 128.0 / 255.0]),
            Json::string("#ff0080")
        );
        assert_eq!(
            read_color(&Json::string("#ff0080")).unwrap(),
            [1.0, 0.0, 128.0 / 255.0]
        );
        let odd = [0.1, 0.2, 0.3];
        assert_eq!(read_color(&color_json(odd)).unwrap(), odd);
    }

    #[test]
    fn linear_colours_are_hex_as_picked() {
        let [r, g, b] = read_linear_color(&Json::string("#bc00ff")).unwrap();
        assert!((r - 0.5029).abs() < 1e-3, "{r}");
        assert_eq!((g, b), (0.0, 1.0));
        assert_eq!(linear_color_json([r, g, b]), Json::string("#bc00ff"));
        let odd = [0.1, 0.2, 0.3];
        assert_eq!(linear_color_json(odd), f32_array(&odd));
        assert_eq!(read_linear_color(&f32_array(&odd)).unwrap(), odd);
        for code in 0..=255u8 {
            let hex = Json::String(format!("#{code:02x}{code:02x}{code:02x}"));
            assert_eq!(linear_color_json(read_linear_color(&hex).unwrap()), hex);
        }
    }

    #[test]
    fn attributes_round_trip() {
        let id = |x: u64| Some(x);
        for value in [
            AttributeValue::Bool(true),
            AttributeValue::Float(0.1),
            AttributeValue::Int(-3),
            AttributeValue::String("x".into()),
            AttributeValue::Vector3([1.0, 2.0, 3.5]),
            AttributeValue::Color([1.0, 0.5, 0.25]),
            AttributeValue::Transform {
                position: [1.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
            AttributeValue::UDim {
                scale: 0.5,
                offset: 3,
            },
            AttributeValue::UDim2 {
                x: (0.5, 1),
                y: (0.25, -2),
            },
            AttributeValue::NumberRange([1.0, 2.0]),
            AttributeValue::NumberSequence(vec![(0.0, 1.0, 0.0), (1.0, 0.5, 0.1)]),
            AttributeValue::ColorSequence(vec![(0.0, [1.0, 0.0, 0.0])]),
            AttributeValue::Region3 {
                min: [0.0; 3],
                max: [1.0; 3],
            },
            AttributeValue::Instance(Some(77)),
            AttributeValue::Instance(None),
        ] {
            let json = attribute_json(&value, &id);
            assert_eq!(read_attribute(&json).unwrap(), value, "{json:?}");
        }
    }
}
