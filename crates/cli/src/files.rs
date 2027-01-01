use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::args::{Matches, usage_error};
use crate::project::{self, shown};
use crate::ui::style;
use crate::ui::widgets::{self, Status};
use crate::ui::{self, text};
use crate::{outln, say};

pub fn fmt(m: &Matches) -> Result<()> {
    let dir = m.project_dir(true);
    project::manifest_json(&dir)?;
    let written =
        asterune_game_core::layout::check::format_project(&dir, project::is_rust_game(&dir))
            .map_err(|error| anyhow::anyhow!("{error}"))?;
    for file in &written {
        outln!("  {} {}", style::warn("~"), style::path(file));
    }
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &if written.is_empty() {
                "Every file was already in canonical form".to_owned()
            } else {
                format!("{} rewritten", text::count(written.len(), "file", "files"))
            }
        )
    );
    Ok(())
}

pub fn init_git(m: &Matches) -> Result<()> {
    let dir = m.project_dir(true);
    use asterune_game_core::layout::git;
    git::write_git_files(&dir, project::is_rust_game(&dir))?;
    say!(
        "{}",
        widgets::status(Status::Ok, "Wrote .gitignore and .gitattributes")
    );
    if git::init_merge_driver(&dir, git::MERGE_DRIVER)? {
        say!(
            "{}",
            widgets::status(
                Status::Ok,
                &format!(
                    "Scene files in {} merge per instance {}",
                    style::path(shown(&dir)),
                    style::faint("(git config merge.asterune.driver)")
                )
            )
        );
    } else {
        say!(
            "{}",
            widgets::status(
                Status::Warn,
                &format!(
                    "{} is not in a git repository, so no merge driver was set",
                    shown(&dir)
                )
            )
        );
        say!(
            "{}",
            widgets::hint("git init, then asterune init-git again")
        );
    }
    Ok(())
}

pub fn merge_driver(m: &Matches) -> Result<()> {
    let [base, ours, theirs, path] = m.positionals.as_slice() else {
        return Err(usage_error(
            &m.path,
            "asterune merge-driver takes <base> <ours> <theirs> <path>",
        )
        .hint("git runs it: asterune init-git sets it up")
        .into());
    };
    let read = |file: &String| {
        std::fs::read_to_string(file).with_context(|| format!("failed to read {file}"))
    };
    let merged =
        asterune_game_core::layout::merge::merge(&read(base)?, &read(ours)?, &read(theirs)?)
            .map_err(|error| anyhow::anyhow!("{path}: {error}"))?;
    std::fs::write(ours, &merged.text).with_context(|| format!("failed to write {ours}"))?;
    let report = format!(
        "{path}{}",
        asterune_game_core::layout::names::CONFLICTS_SUFFIX
    );
    if merged.conflicts.is_empty() {
        let _ = std::fs::remove_file(&report);
        return Ok(());
    }
    std::fs::write(
        &report,
        asterune_game_core::layout::merge::conflicts_json(&merged.conflicts),
    )
    .with_context(|| format!("failed to write {report}"))?;
    bail!(
        "{path}: {} properties changed on both sides; ours was kept (see {report})",
        merged.conflicts.len()
    )
}

fn size_of(path: &Path) -> (u64, usize) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if !meta.is_dir() {
        return (meta.len(), 1);
    }
    let mut total = (0, 0);
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let (bytes, files) = size_of(&entry.path());
            total.0 += bytes;
            total.1 += files;
        }
    }
    total
}

pub fn clean(m: &Matches) -> Result<()> {
    let dir = m.project_dir(true);
    project::manifest_json(&dir)?;
    let dry = m.has("dry-run");
    let builds = dir
        .join(asterune_game_core::blobs::PRIVATE_DIRECTORY)
        .join("build");
    let mut targets: Vec<(PathBuf, &str)> = vec![
        (
            dir.join(asterune_game_core::blobs::CACHE_DIRECTORY),
            "caches",
        ),
        (project::run_dir(&dir), "run files and snapshots"),
    ];
    if m.has("builds") {
        targets.push((builds.clone(), "generated build roots"));
    }
    let mark = if dry {
        style::faint(widgets::glyphs().dot).to_string()
    } else {
        style::error("-").to_string()
    };
    let mut table = widgets::Table::new(&["", "", "", ""]);
    let mut freed = 0;
    for (path, what) in targets.iter().filter(|(path, _)| path.exists()) {
        let (bytes, files) = size_of(path);
        freed += bytes;
        if !dry {
            std::fs::remove_dir_all(path)
                .with_context(|| format!("cannot delete {}", path.display()))?;
        }
        table.row(vec![
            mark.clone(),
            style::path(shown(path)).to_string(),
            style::muted(what).to_string(),
            style::faint(format!(
                "{}, {}",
                text::count(files, "file", "files"),
                text::bytes(bytes)
            ))
            .to_string(),
        ]);
    }
    if table.is_empty() {
        say!("{}", widgets::status(Status::Ok, "Nothing to clean"));
        return Ok(());
    }
    ui::out_lines(table.render(ui::ui().out_width()));
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &if dry {
                format!(
                    "{} would be freed (--dry-run: nothing was deleted)",
                    text::bytes(freed)
                )
            } else {
                format!("{} freed", text::bytes(freed))
            }
        )
    );
    if !m.has("builds") && builds.exists() {
        say!(
            "{}",
            widgets::hint("--builds deletes the generated build roots too")
        );
    }
    Ok(())
}
