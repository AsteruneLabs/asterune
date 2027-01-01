use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use asterune_core_types::text::rich_text::escape;

use super::build::{copy_dir, link_or_copy};
use super::content;

pub const PAGE: &str = "index.html";
pub const VOLUME: &str = "game.astv";
const PLAYER: &str = "player";
const PLAYER_PACKED: &str = "asterune-player.wasm.gz";
const SCRIPTS: [&str; 3] = ["asterune-player.js", "program.js", "start.js"];
const FOLDERS: [&str; 2] = ["snippets", "fonts"];

pub fn packed_player(site: &Path) -> PathBuf {
    site.join(PLAYER).join(PLAYER_PACKED)
}

pub struct Site<'a> {
    pub title: &'a str,
    pub icon: Option<&'a content::Icon>,
    pub program: &'a [u8],
    pub template: &'a Path,
    pub volumes: &'a [PathBuf],
}

impl Site<'_> {
    pub fn write(&self, into: &Path) -> Result<()> {
        let player = into.join(PLAYER);
        asterune_platform::fs::create_dir_all(&player)
            .with_context(|| player.display().to_string())?;
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        packed.write_all(self.program)?;
        let packed = packed.finish()?;
        let mut bytes = packed.len() as u64;
        asterune_platform::fs::write(packed_player(into), packed)?;
        for script in SCRIPTS {
            let from = self.template.join(script);
            asterune_platform::fs::copy(&from, player.join(script))
                .with_context(|| from.display().to_string())?;
        }
        for folder in FOLDERS {
            copy_dir(&self.template.join(folder), &player.join(folder))?;
        }
        for (index, volume) in self.volumes.iter().enumerate() {
            let at = asterune_volume::volume_path(&into.join(VOLUME), index as u16);
            link_or_copy(volume, &at)?;
            bytes += asterune_platform::fs::metadata(&at)?.len();
        }
        if let Some(icon) = self.icon {
            asterune_platform::fs::write(into.join(content::ICON_FILE), &icon.png)?;
        }
        asterune_platform::fs::write(
            into.join(PAGE),
            page(self.title, self.icon.is_some(), bytes),
        )?;
        Ok(())
    }
}

fn page(title: &str, icon: bool, bytes: u64) -> String {
    let icon = if icon { content::ICON_FILE } else { "" };
    let tag = |text: String| if icon.is_empty() { String::new() } else { text };
    include_str!("web/index.html")
        .replace(
            "{{icon}}",
            &tag(format!("<link rel=\"icon\" href=\"{icon}\">\n")),
        )
        .replace(
            "{{picture}}",
            &tag(format!("<img src=\"{icon}\" alt=\"\">\n")),
        )
        .replace("{{bytes}}", &bytes.to_string())
        .replace("{{title}}", &escape(title))
}
