use std::collections::HashMap;

use anyhow::{Result, bail, ensure};
use glam::{Vec2, Vec3};

use crate::scene::{
    ImportedMaterial, ImportedMesh, ImportedNode, ImportedScene, Primitive, SourceFormat, UpAxis,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }

    fn width(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }
}

#[derive(Clone, Debug)]
enum Property {
    Scalar {
        name: String,
        kind: Scalar,
    },
    List {
        name: String,
        count: Scalar,
        item: Scalar,
    },
}

#[derive(Clone, Debug)]
struct Element {
    name: String,
    count: usize,
    properties: Vec<Property>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Encoding {
    Ascii,
    BinaryLittle,
    BinaryBig,
}

pub fn read(bytes: &[u8], name: &str) -> Result<ImportedScene> {
    let (encoding, elements, body) = read_header(bytes)?;
    let (positions, colours, faces) = match encoding {
        Encoding::Ascii => read_ascii_body(&elements, body)?,
        _ => read_binary_body(&elements, body, encoding == Encoding::BinaryBig)?,
    };
    ensure!(!positions.is_empty(), "this PLY declares no vertices");
    ensure!(
        !faces.is_empty(),
        "this PLY declares vertices but no faces, so there is no surface to import"
    );

    let mut scene = ImportedScene::new(name, SourceFormat::Ply);
    scene.up = UpAxis::Z;
    build(&mut scene, name, positions, colours, faces);
    Ok(scene)
}

fn read_header(bytes: &[u8]) -> Result<(Encoding, Vec<Element>, &[u8])> {
    const END: &[u8] = b"end_header";
    let end = bytes
        .windows(END.len())
        .position(|window| window == END)
        .ok_or_else(|| anyhow::anyhow!("this is not a PLY: it has no end_header line"))?;
    let after = bytes[end + END.len()..]
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or_else(|| anyhow::anyhow!("this PLY's header is not terminated"))?;
    let header = std::str::from_utf8(&bytes[..end])
        .map_err(|_| anyhow::anyhow!("this PLY's header is not text"))?;
    let body = &bytes[end + END.len() + after + 1..];

    let mut lines = header
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    ensure!(
        lines.next() == Some("ply"),
        "this is not a PLY: the first line is not 'ply'"
    );

    let mut encoding = None;
    let mut elements: Vec<Element> = Vec::new();
    for line in lines {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("format") => {
                encoding = match words.next() {
                    Some("ascii") => Some(Encoding::Ascii),
                    Some("binary_little_endian") => Some(Encoding::BinaryLittle),
                    Some("binary_big_endian") => Some(Encoding::BinaryBig),
                    other => bail!("unknown PLY format '{}'", other.unwrap_or("")),
                };
            }
            Some("element") => {
                let name = words.next().unwrap_or_default().to_owned();
                let count = words
                    .next()
                    .and_then(|value| value.parse::<usize>().ok())
                    .ok_or_else(|| anyhow::anyhow!("element '{name}' has no count"))?;
                elements.push(Element {
                    name,
                    count,
                    properties: Vec::new(),
                });
            }
            Some("property") => {
                let Some(element) = elements.last_mut() else {
                    bail!("this PLY declares a property before any element");
                };
                let kind = words.next().unwrap_or_default();
                if kind == "list" {
                    let count = Scalar::parse(words.next().unwrap_or_default())
                        .ok_or_else(|| anyhow::anyhow!("unknown PLY list count type"))?;
                    let item = Scalar::parse(words.next().unwrap_or_default())
                        .ok_or_else(|| anyhow::anyhow!("unknown PLY list item type"))?;
                    element.properties.push(Property::List {
                        name: words.next().unwrap_or_default().to_owned(),
                        count,
                        item,
                    });
                } else {
                    let kind = Scalar::parse(kind)
                        .ok_or_else(|| anyhow::anyhow!("unknown PLY property type '{kind}'"))?;
                    element.properties.push(Property::Scalar {
                        name: words.next().unwrap_or_default().to_owned(),
                        kind,
                    });
                }
            }
            _ => {}
        }
    }
    let encoding = encoding.ok_or_else(|| anyhow::anyhow!("this PLY declares no format line"))?;
    Ok((encoding, elements, body))
}

type Body = (Vec<Vec3>, Vec<Option<[u8; 3]>>, Vec<Vec<u32>>);

fn read_ascii_body(elements: &[Element], body: &[u8]) -> Result<Body> {
    let text = std::str::from_utf8(body)
        .map_err(|_| anyhow::anyhow!("this PLY says it is ASCII but its body is not text"))?;
    let mut numbers = text.split_whitespace();
    let mut positions = Vec::new();
    let mut colours = Vec::new();
    let mut faces = Vec::new();

    for element in elements {
        for _ in 0..element.count {
            let mut point = Vec3::ZERO;
            let mut colour = [0u8; 3];
            let mut has_colour = false;
            let mut corners: Vec<u32> = Vec::new();
            for property in &element.properties {
                match property {
                    Property::Scalar { name, .. } => {
                        let word = numbers
                            .next()
                            .ok_or_else(|| anyhow::anyhow!("this PLY's body ends early"))?;
                        let value: f64 = word.parse().map_err(|_| {
                            anyhow::anyhow!("{word:?} in this PLY's body is not a number")
                        })?;
                        assign(name, value, &mut point, &mut colour, &mut has_colour);
                    }
                    Property::List { name, .. } => {
                        let word = numbers
                            .next()
                            .ok_or_else(|| anyhow::anyhow!("this PLY's body ends early"))?;
                        let count: usize = word.parse().map_err(|_| {
                            anyhow::anyhow!("{word:?} in this PLY's body is not a list count")
                        })?;
                        let mut list = Vec::with_capacity(count.min(1024));
                        for _ in 0..count {
                            let word = numbers
                                .next()
                                .ok_or_else(|| anyhow::anyhow!("this PLY's body ends early"))?;
                            let value: i64 = word.parse().map_err(|_| {
                                anyhow::anyhow!("{word:?} in this PLY's body is not an index")
                            })?;
                            list.push(value.max(0) as u32);
                        }
                        if is_index_list(name) {
                            corners = list;
                        }
                    }
                }
            }
            collect(
                element,
                point,
                has_colour.then_some(colour),
                corners,
                &mut positions,
                &mut colours,
                &mut faces,
            );
        }
    }
    Ok((positions, colours, faces))
}

fn read_binary_body(elements: &[Element], body: &[u8], big: bool) -> Result<Body> {
    let mut cursor = 0usize;
    let mut positions = Vec::new();
    let mut colours = Vec::new();
    let mut faces = Vec::new();

    for element in elements {
        for _ in 0..element.count {
            let mut point = Vec3::ZERO;
            let mut colour = [0u8; 3];
            let mut has_colour = false;
            let mut corners: Vec<u32> = Vec::new();
            for property in &element.properties {
                match property {
                    Property::Scalar { name, kind } => {
                        let value = read_scalar(body, &mut cursor, *kind, big)?;
                        assign(name, value, &mut point, &mut colour, &mut has_colour);
                    }
                    Property::List { name, count, item } => {
                        let length = read_scalar(body, &mut cursor, *count, big)? as i64;
                        let length = length.max(0) as usize;
                        let mut list = Vec::with_capacity(length.min(1024));
                        for _ in 0..length {
                            let value = read_scalar(body, &mut cursor, *item, big)?;
                            list.push(value.max(0.0) as u32);
                        }
                        if is_index_list(name) {
                            corners = list;
                        }
                    }
                }
            }
            collect(
                element,
                point,
                has_colour.then_some(colour),
                corners,
                &mut positions,
                &mut colours,
                &mut faces,
            );
        }
    }
    Ok((positions, colours, faces))
}

fn is_index_list(name: &str) -> bool {
    name == "vertex_indices" || name == "vertex_index"
}

fn assign(name: &str, value: f64, point: &mut Vec3, colour: &mut [u8; 3], has_colour: &mut bool) {
    let byte = |value: f64| value.clamp(0.0, 255.0) as u8;
    match name {
        "x" => point.x = value as f32,
        "y" => point.y = value as f32,
        "z" => point.z = value as f32,
        "red" | "r" | "diffuse_red" => {
            colour[0] = byte(value);
            *has_colour = true;
        }
        "green" | "g" | "diffuse_green" => {
            colour[1] = byte(value);
            *has_colour = true;
        }
        "blue" | "b" | "diffuse_blue" => {
            colour[2] = byte(value);
            *has_colour = true;
        }
        _ => {}
    }
}

fn collect(
    element: &Element,
    point: Vec3,
    colour: Option<[u8; 3]>,
    corners: Vec<u32>,
    positions: &mut Vec<Vec3>,
    colours: &mut Vec<Option<[u8; 3]>>,
    faces: &mut Vec<Vec<u32>>,
) {
    match element.name.as_str() {
        "vertex" => {
            positions.push(point);
            colours.push(colour);
        }
        "face" if corners.len() >= 3 => {
            faces.push(corners);
        }
        _ => {}
    }
}

fn read_scalar(bytes: &[u8], cursor: &mut usize, kind: Scalar, big: bool) -> Result<f64> {
    let width = kind.width();
    ensure!(
        *cursor + width <= bytes.len(),
        "this PLY's body ends part-way through a value"
    );
    let slice = &bytes[*cursor..*cursor + width];
    *cursor += width;
    let mut buffer = [0u8; 8];
    buffer[..width].copy_from_slice(slice);
    if big {
        buffer[..width].reverse();
    }
    Ok(match kind {
        Scalar::I8 => buffer[0] as i8 as f64,
        Scalar::U8 => buffer[0] as f64,
        Scalar::I16 => i16::from_le_bytes([buffer[0], buffer[1]]) as f64,
        Scalar::U16 => u16::from_le_bytes([buffer[0], buffer[1]]) as f64,
        Scalar::I32 => i32::from_le_bytes(buffer[..4].try_into().expect("four")) as f64,
        Scalar::U32 => u32::from_le_bytes(buffer[..4].try_into().expect("four")) as f64,
        Scalar::F32 => f32::from_le_bytes(buffer[..4].try_into().expect("four")) as f64,
        Scalar::F64 => f64::from_le_bytes(buffer),
    })
}

fn build(
    scene: &mut ImportedScene,
    name: &str,
    positions: Vec<Vec3>,
    colours: Vec<Option<[u8; 3]>>,
    faces: Vec<Vec<u32>>,
) {
    let coloured = colours.iter().any(Option::is_some);
    let face_colour = |corners: &[u32]| -> Option<[u8; 3]> {
        if !coloured {
            return None;
        }
        let mut total = [0u32; 3];
        let mut count = 0u32;
        for corner in corners {
            if let Some(Some(colour)) = colours.get(*corner as usize) {
                for channel in 0..3 {
                    total[channel] += colour[channel] as u32;
                }
                count += 1;
            }
        }
        (count > 0).then(|| {
            [
                (total[0] / count) as u8,
                (total[1] / count) as u8,
                (total[2] / count) as u8,
            ]
        })
    };

    let mut order: Vec<Option<[u8; 3]>> = Vec::new();
    let mut slots: HashMap<Option<[u8; 3]>, usize> = HashMap::new();
    let mut buckets: HashMap<Option<[u8; 3]>, Primitive> = HashMap::new();
    let mut remapped: HashMap<(usize, u32), u32> = HashMap::new();
    let mut dropped = false;

    for corners in &faces {
        let colour = face_colour(corners);
        let slot = *slots.entry(colour).or_insert_with(|| {
            let slot = order.len();
            order.push(colour);
            buckets.insert(
                colour,
                Primitive {
                    material: Some(slot),
                    ..Default::default()
                },
            );
            slot
        });
        let primitive = buckets.get_mut(&colour).expect("just inserted");

        let mut local: Vec<u32> = Vec::with_capacity(corners.len());
        for corner in corners {
            let Some(point) = positions.get(*corner as usize) else {
                dropped = true;
                continue;
            };
            let index = *remapped.entry((slot, *corner)).or_insert_with(|| {
                primitive.positions.push(*point);
                (primitive.positions.len() - 1) as u32
            });
            local.push(index);
        }
        if local.len() < 3 {
            dropped = true;
            continue;
        }
        for pair in local[1..].windows(2) {
            primitive
                .indices
                .extend_from_slice(&[local[0], pair[0], pair[1]]);
        }
    }

    if dropped {
        scene.warn("some faces named vertices this PLY does not declare; they were dropped");
    }
    if !coloured {
        scene.warn(
            "PLY carries no materials, so the model came in as one surface in the part's own \
             colour",
        );
    }

    scene.materials = order
        .iter()
        .enumerate()
        .map(|(index, colour)| ImportedMaterial {
            name: match colour {
                Some([r, g, b]) => format!("Colour {r} {g} {b}"),
                None => format!("Surface {}", index + 1),
            },
            base_color: match colour {
                Some([r, g, b]) => [
                    srgb_to_linear(*r),
                    srgb_to_linear(*g),
                    srgb_to_linear(*b),
                    1.0,
                ],
                None => [1.0, 1.0, 1.0, 1.0],
            },
            ..Default::default()
        })
        .collect();

    let primitives: Vec<Primitive> = order
        .into_iter()
        .filter_map(|colour| buckets.remove(&colour))
        .filter(Primitive::is_drawable)
        .map(|mut primitive| {
            primitive.uvs = Vec::new();
            primitive.normals = Vec::new();
            primitive
        })
        .collect();
    if primitives.is_empty() {
        return;
    }
    let _ = Vec2::ZERO;
    scene.meshes.push(ImportedMesh {
        name: name.to_owned(),
        primitives,
    });
    scene.nodes.push(ImportedNode {
        name: name.to_owned(),
        transform: glam::Mat4::IDENTITY,
        mesh: Some(0),
        skin: None,
        morph_weights: Vec::new(),
        children: Vec::new(),
    });
    scene.roots.push(0);
}

fn srgb_to_linear(byte: u8) -> f32 {
    let value = byte as f32 / 255.0;
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASCII: &str = "\
ply
format ascii 1.0
element vertex 4
property float x
property float y
property float z
property uchar red
property uchar green
property uchar blue
element face 2
property list uchar int vertex_indices
end_header
0 0 0 255 0 0
1 0 0 255 0 0
1 1 0 0 0 255
0 1 0 0 0 255
3 0 1 2
3 0 2 3
";

    #[test]
    fn ascii_ply_vertex_colours_become_materials() {
        let scene = read(ASCII.as_bytes(), "scan").expect("reads");
        assert_eq!(scene.triangle_count(), 2);
        assert_eq!(scene.materials.len(), 2);
        assert!(scene.materials[0].base_color[0] > scene.materials[0].base_color[2]);
    }

    #[test]
    fn unknown_ply_property_skipped() {
        let text = ASCII.replace(
            "property uchar blue\n",
            "property uchar blue\nproperty float confidence\n",
        );
        let text = text
            .replace("0 0 0 255 0 0\n", "0 0 0 255 0 0 0.5\n")
            .replace("1 0 0 255 0 0\n", "1 0 0 255 0 0 0.5\n")
            .replace("1 1 0 0 0 255\n", "1 1 0 0 0 255 0.5\n")
            .replace("0 1 0 0 0 255\n", "0 1 0 0 0 255 0.5\n");
        let scene = read(text.as_bytes(), "scan").expect("reads");
        assert_eq!(scene.triangle_count(), 2);
    }

    #[test]
    fn non_ply_rejected() {
        let error = read(b"not a ply at all", "x").expect_err("refused");
        assert!(error.to_string().contains("PLY"), "{error}");
    }

    #[test]
    fn invalid_ascii_number_rejected() {
        let text = ASCII.replacen("0 0 0 255 0 0", "not-a-number 0 0 255 0 0", 1);
        let error = read(text.as_bytes(), "bad").expect_err("refused");
        assert!(error.to_string().contains("number"), "{error}");
    }
}
