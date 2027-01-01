use std::path::Path;

use anyhow::{Context, Result};

use crate::project::ApplicationSettings;

pub fn windows_resources(
    program: &[u8],
    icon: Option<&super::content::Icon>,
    application: &ApplicationSettings,
    display_name: &str,
    file_name: &str,
) -> Result<Vec<u8>> {
    let mut image = editpe::Image::parse(program)
        .context("player binary is not a valid Windows PE executable")?;
    let mut resources = image.resource_directory().cloned().unwrap_or_default();
    if let Some(icon) = icon {
        let picture = icon.square_picture();
        resources
            .remove_main_icon()
            .context("failed to remove existing player icon")?;
        resources
            .set_main_icon(&picture)
            .context("failed to embed project icon in player")?;
    }
    let mut info = resources
        .get_version_info()
        .ok()
        .flatten()
        .unwrap_or_default();
    let version = application.version.as_deref().unwrap_or("1.0.0");
    let numbers = version_numbers(version);
    let packed = editpe::types::VersionU32 {
        major: (u32::from(numbers[0]) << 16) | u32::from(numbers[1]),
        minor: (u32::from(numbers[2]) << 16) | u32::from(numbers[3]),
    };
    info.info.file_version = packed;
    info.info.product_version = packed;
    let vendor = application.vendor.clone().unwrap_or_default();
    let strings = [
        ("ProductName", display_name.to_owned()),
        ("FileDescription", display_name.to_owned()),
        ("CompanyName", vendor.clone()),
        (
            "LegalCopyright",
            if vendor.is_empty() {
                String::new()
            } else {
                format!("© {vendor}")
            },
        ),
        ("ProductVersion", version.to_owned()),
        ("FileVersion", version.to_owned()),
        ("InternalName", file_name.to_owned()),
        ("OriginalFilename", format!("{file_name}.exe")),
    ];
    if info.strings.is_empty() {
        info.strings.push(editpe::VersionStringTable {
            key: "040904B0".to_owned(),
            strings: Default::default(),
        });
    }
    for table in &mut info.strings {
        for (key, value) in &strings {
            if value.is_empty() {
                table.strings.shift_remove(*key);
            } else {
                table.strings.insert((*key).to_owned(), value.clone());
            }
        }
    }
    if info.vars.is_empty() {
        info.vars.push(editpe::types::VersionU16 {
            major: 0x0409,
            minor: 0x04B0,
        });
    }
    resources
        .set_version_info(&info)
        .context("failed to write version info into player")?;
    image
        .set_resource_directory(resources)
        .context("failed to rebuild player resource directory")?;
    let mut out = Vec::with_capacity(program.len() + 256 * 1024);
    image
        .write_writer(&mut out)
        .context("failed to serialize updated player binary")?;
    Ok(out)
}

fn version_numbers(version: &str) -> [u16; 4] {
    let mut out = [0u16; 4];
    for (slot, part) in out.iter_mut().zip(version.split(['.', '-', '+'])) {
        *slot = part
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(0);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdHoc {
    Signed(&'static str),
    Unsigned,
}

pub fn macos_ad_hoc(app: &Path) -> Result<AdHoc> {
    let tools: [(&'static str, Vec<&str>); 2] = [
        ("codesign", vec!["--force", "--deep", "--sign", "-"]),
        ("rcodesign", vec!["sign"]),
    ];
    for (tool, arguments) in tools {
        if which(tool).is_none() {
            continue;
        }
        let output =
            asterune_spawn::output(std::process::Command::new(tool).args(arguments).arg(app))
                .with_context(|| format!("failed to run {tool}"))?;
        anyhow::ensure!(
            output.status.success(),
            "{tool} could not sign {}: {}",
            app.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        return Ok(AdHoc::Signed(tool));
    }
    Ok(AdHoc::Unsigned)
}

fn which(tool: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX)))
        .find(|candidate| asterune_platform::fs::is_file(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_program() -> Vec<u8> {
        let mut out = vec![0u8; 0x400];
        out[0..2].copy_from_slice(b"MZ");
        out[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        let mut at = 0x40;
        let put = |bytes: &[u8], at: &mut usize, out: &mut Vec<u8>| {
            out[*at..*at + bytes.len()].copy_from_slice(bytes);
            *at += bytes.len();
        };
        put(b"PE\0\0", &mut at, &mut out);
        for value in [0x8664u16, 1] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        put(&[0u8; 12], &mut at, &mut out);
        put(&240u16.to_le_bytes(), &mut at, &mut out);
        put(&0x22u16.to_le_bytes(), &mut at, &mut out);
        put(&0x20bu16.to_le_bytes(), &mut at, &mut out);
        put(&[14, 0], &mut at, &mut out);
        for value in [0x200u32, 0, 0, 0x1000, 0x1000] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        put(&0x1_4000_0000u64.to_le_bytes(), &mut at, &mut out);
        for value in [0x1000u32, 0x200] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        for value in [6u16, 0, 0, 0, 6, 0] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        for value in [0u32, 0x2000, 0x200, 0] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        for value in [2u16, 0x8160] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        for value in [0x10_0000u64, 0x1000, 0x10_0000, 0x1000] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        for value in [0u32, 16] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        put(&[0u8; 128], &mut at, &mut out);
        put(b".text\0\0\0", &mut at, &mut out);
        for value in [0x200u32, 0x1000, 0x200, 0x200, 0, 0] {
            put(&value.to_le_bytes(), &mut at, &mut out);
        }
        put(&[0u8; 4], &mut at, &mut out);
        put(&0x6000_0020u32.to_le_bytes(), &mut at, &mut out);
        out[0x200] = 0xc3;
        out[0x210..0x210 + asterune_volume::keyslot::SLOT_LEN]
            .copy_from_slice(&asterune_volume::keyslot::EMPTY);
        out
    }

    #[test]
    fn windows_player_embeds_game_icon_and_version() {
        let root = asterune_testkit::scratch("export-windows-resources");
        let picture = image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 40, 90, 255]));
        let path = root.join("icon.png");
        picture.save(&path).unwrap();
        let icon = super::super::content::Icon::read(&path).unwrap();
        let application = ApplicationSettings {
            version: Some("2.3.1".to_owned()),
            vendor: Some("Example Studio".to_owned()),
            ..Default::default()
        };
        let program = tiny_program();
        assert!(
            editpe::Image::parse(program.as_slice()).is_ok(),
            "the stand-in is a program"
        );
        let mut written = windows_resources(
            &program,
            Some(&icon),
            &application,
            "Tower Defence",
            "Tower",
        )
        .unwrap();

        let image = editpe::Image::parse(written.as_slice()).unwrap();
        let resources = image.resource_directory().expect("resources were written");
        assert!(
            resources.get_main_icon().unwrap().is_some(),
            "the game's icon"
        );
        let info = resources
            .get_version_info()
            .unwrap()
            .expect("version information");
        let strings = &info.strings[0].strings;
        assert_eq!(
            strings.get("ProductName").map(String::as_str),
            Some("Tower Defence")
        );
        assert_eq!(
            strings.get("CompanyName").map(String::as_str),
            Some("Example Studio")
        );
        assert_eq!(
            strings.get("OriginalFilename").map(String::as_str),
            Some("Tower.exe")
        );
        assert_eq!(
            strings.get("ProductVersion").map(String::as_str),
            Some("2.3.1")
        );
        let packed = info.info.product_version;
        assert_eq!((packed.major, packed.minor), ((2 << 16) | 3, 1 << 16));

        let key = asterune_volume::Key::generate().unwrap();
        asterune_volume::keyslot::patch(&mut written, &key, asterune_volume::keyslot::FLAG_LOCKED)
            .expect("the slot is found after the resources changed");
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn versions_become_four_numbers() {
        assert_eq!(version_numbers("1.2.3"), [1, 2, 3, 0]);
        assert_eq!(version_numbers("2.0.0-beta.4"), [2, 0, 0, 0]);
        assert_eq!(version_numbers("10"), [10, 0, 0, 0]);
        assert_eq!(version_numbers("x"), [0, 0, 0, 0]);
    }
}
