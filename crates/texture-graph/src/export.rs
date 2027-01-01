use asterune_texture::Format;
use serde::{Deserialize, Serialize};

use crate::picture::Picture;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat {
    Png,
    Exr,
    Bc1,
    Bc3,
    Bc4,
    Bc5,
}

impl ExportFormat {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "Png" | "PNG" => Some(Self::Png),
            "Exr" | "EXR" => Some(Self::Exr),
            "Bc1" | "BC1" => Some(Self::Bc1),
            "Bc3" | "BC3" => Some(Self::Bc3),
            "Bc4" | "BC4" => Some(Self::Bc4),
            "Bc5" | "BC5" => Some(Self::Bc5),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Exr => "exr",
            _ => "dds",
        }
    }

    pub fn compressed_for(usage: &str, picture: &Picture) -> Self {
        match usage {
            "Normal" => Self::Bc5,
            "Data" => Self::Bc4,
            _ if picture.texels.iter().any(|texel| texel.w < 0.999) => Self::Bc3,
            _ => Self::Bc1,
        }
    }
}

pub fn export(picture: &Picture, format: ExportFormat) -> Result<Vec<u8>, String> {
    match format {
        ExportFormat::Png => {
            let image =
                image::RgbaImage::from_raw(picture.width, picture.height, picture.to_rgba8())
                    .ok_or("the picture is short")?;
            let mut bytes = std::io::Cursor::new(Vec::new());
            image
                .write_to(&mut bytes, image::ImageFormat::Png)
                .map_err(|error| error.to_string())?;
            Ok(bytes.into_inner())
        }
        ExportFormat::Exr => Ok(exr(picture)),
        ExportFormat::Bc1 | ExportFormat::Bc3 | ExportFormat::Bc4 | ExportFormat::Bc5 => {
            let block = match format {
                ExportFormat::Bc1 => Format::Bc1,
                ExportFormat::Bc3 => Format::Bc3,
                ExportFormat::Bc4 => Format::Bc4,
                _ => Format::Bc5,
            };
            asterune_texture::dds_with_mips(
                block,
                picture.width,
                picture.height,
                &picture.to_rgba8(),
            )
            .ok_or_else(|| "could not compress it".to_owned())
        }
    }
}

fn exr(picture: &Picture) -> Vec<u8> {
    let (width, height) = (picture.width as i32, picture.height as i32);
    let mut header = Vec::new();
    let attribute = |out: &mut Vec<u8>, name: &str, kind: &str, value: &[u8]| {
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        out.extend_from_slice(kind.as_bytes());
        out.push(0);
        out.extend_from_slice(&(value.len() as i32).to_le_bytes());
        out.extend_from_slice(value);
    };
    let mut channels = Vec::new();
    for name in ["A", "B", "G", "R"] {
        channels.extend_from_slice(name.as_bytes());
        channels.push(0);
        channels.extend_from_slice(&2i32.to_le_bytes());
        channels.extend_from_slice(&[0, 0, 0, 0]);
        channels.extend_from_slice(&1i32.to_le_bytes());
        channels.extend_from_slice(&1i32.to_le_bytes());
    }
    channels.push(0);
    let window: Vec<u8> = [0, 0, width - 1, height - 1]
        .iter()
        .flat_map(|v: &i32| v.to_le_bytes())
        .collect();
    attribute(&mut header, "channels", "chlist", &channels);
    attribute(&mut header, "compression", "compression", &[0]);
    attribute(&mut header, "dataWindow", "box2i", &window);
    attribute(&mut header, "displayWindow", "box2i", &window);
    attribute(&mut header, "lineOrder", "lineOrder", &[0]);
    attribute(
        &mut header,
        "pixelAspectRatio",
        "float",
        &1.0f32.to_le_bytes(),
    );
    attribute(&mut header, "screenWindowCenter", "v2f", &[0u8; 8]);
    attribute(
        &mut header,
        "screenWindowWidth",
        "float",
        &1.0f32.to_le_bytes(),
    );
    header.push(0);

    let mut out = vec![0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0];
    out.extend_from_slice(&header);
    let line_bytes = picture.width as usize * 4 * 4;
    let table_end = out.len() + height as usize * 8;
    for y in 0..height as usize {
        let offset = table_end + y * (8 + line_bytes);
        out.extend_from_slice(&(offset as u64).to_le_bytes());
    }
    for y in 0..picture.height {
        out.extend_from_slice(&(y as i32).to_le_bytes());
        out.extend_from_slice(&(line_bytes as i32).to_le_bytes());
        let row = &picture.texels[(y * picture.width) as usize..((y + 1) * picture.width) as usize];
        for channel in [3, 2, 1, 0] {
            for texel in row {
                out.extend_from_slice(&texel[channel].to_le_bytes());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use glam::Vec4;

    use super::*;

    fn picture() -> Picture {
        Picture::from_fn(6, 3, |uv, x, _| {
            Vec4::new(uv.x, uv.y * 2.0, 0.25, if x == 0 { 0.5 } else { 1.0 })
        })
    }

    #[test]
    fn png_round_trip() {
        let bytes = export(&picture(), ExportFormat::Png).unwrap();
        let read = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(read.into_raw(), picture().to_rgba8());
    }

    #[test]
    fn exr_preserves_hdr_values_per_scanline() {
        let picture = picture();
        let bytes = export(&picture, ExportFormat::Exr).unwrap();
        assert_eq!(&bytes[..4], &[0x76, 0x2f, 0x31, 0x01], "the OpenEXR magic");
        let line_bytes = 6 * 16;
        let first_line = bytes.len() - 3 * (8 + line_bytes);
        let table = first_line - 3 * 8;
        for y in 0..3usize {
            let offset =
                u64::from_le_bytes(bytes[table + y * 8..table + y * 8 + 8].try_into().unwrap())
                    as usize;
            assert_eq!(offset, first_line + y * (8 + line_bytes));
            assert_eq!(
                i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()),
                y as i32
            );
            let green = offset + 8 + 2 * 6 * 4;
            let value = f32::from_le_bytes(bytes[green..green + 4].try_into().unwrap());
            assert_eq!(value, picture.texels[y * 6].y);
        }
        assert!(picture.texels[12].y > 1.0, "a value past one is kept");
    }

    #[test]
    fn compressed_exports_are_dds_with_mips() {
        let picture = Picture::from_fn(16, 16, |uv, _, _| Vec4::new(uv.x, uv.y, 0.5, 1.0));
        for format in [
            ExportFormat::Bc1,
            ExportFormat::Bc3,
            ExportFormat::Bc4,
            ExportFormat::Bc5,
        ] {
            let bytes = export(&picture, format).unwrap();
            let dds = asterune_texture::Dds::parse(&bytes).unwrap();
            assert_eq!(dds.level_count(), 5);
        }
        assert_eq!(
            ExportFormat::compressed_for("Normal", &picture),
            ExportFormat::Bc5
        );
        assert_eq!(
            ExportFormat::compressed_for("Color", &picture),
            ExportFormat::Bc1
        );
        let clear = Picture::filled(4, 4, Vec4::new(1.0, 1.0, 1.0, 0.5));
        assert_eq!(
            ExportFormat::compressed_for("Color", &clear),
            ExportFormat::Bc3
        );
    }
}
