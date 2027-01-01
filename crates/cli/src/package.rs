use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};

use crate::args::Matches;
use crate::ui::progress::Progress;
use crate::ui::style;
use crate::ui::widgets::{self, Status};
use crate::ui::{self, text};
use crate::{outln, say};
use asterune_game_core::packages::{self, Dependency, GitRef, Lock, PackageName, Source};

fn sync_rust(dir: &Path) -> Result<()> {
    if let Some((true, count)) = asterune_build::native::packages::sync_gameplay_from_lock(dir)
        .map_err(|error| anyhow!("{error}"))?
    {
        say!(
            "{}",
            widgets::status(
                Status::Info,
                &format!(
                    "the gameplay package now depends on {}",
                    text::count(count, "package crate", "package crates")
                )
            )
        );
    }
    Ok(())
}

pub fn run(m: &Matches) -> Result<()> {
    let command = m.sub();
    let dir = m.project_dir(false);
    let positional = &m.positionals;
    let path = m.value("path").map(str::to_owned);
    let git = m.value("git").map(str::to_owned);
    let tag = m.value("tag").map(str::to_owned);
    let rev = m.value("rev").map(str::to_owned);
    let as_key = m.value("as").map(str::to_owned);
    let scenes: Vec<String> = m.all("scene").into_iter().map(str::to_owned).collect();
    let code: Vec<String> = m.all("code").into_iter().map(str::to_owned).collect();
    let verify = !m.has("no-verify");
    match command {
        "list" => list(&dir),
        "add" => {
            let name = positional
                .first()
                .ok_or_else(|| anyhow!("add needs a package name (@scope/name)"))?;
            let name = PackageName::parse(name)?;
            let range = positional
                .get(1)
                .map(|range| semver::VersionReq::parse(range))
                .transpose()
                .map_err(|error| anyhow!("not a version range: {error}"))?;
            let source = match (path, git) {
                (Some(path), None) => Source::Path(PathBuf::from(path)),
                (None, Some(url)) => Source::Git {
                    url,
                    reference: match (tag, rev) {
                        (Some(tag), None) => GitRef::Tag(tag),
                        (None, Some(rev)) => GitRef::Rev(rev),
                        (None, None) => GitRef::Newest,
                        _ => bail!("--tag or --rev, not both"),
                    },
                },
                (None, None) if name.is_engine() => Source::Bundled,
                (None, None) => bail!(
                    "{name} needs --path <dir> or --git <url>: only @asterune packages come with the engine"
                ),
                _ => bail!("--path or --git, not both"),
            };
            let range = match (&source, range) {
                (_, Some(range)) => Some(range),
                (
                    Source::Git {
                        reference: GitRef::Newest,
                        ..
                    },
                    None,
                ) => Some(semver::VersionReq::STAR),
                (Source::Bundled, None) => Some(packages::bundled_caret(&name)?),
                _ => None,
            };
            add(
                &dir,
                name,
                Dependency {
                    source,
                    range,
                    off: Vec::new(),
                },
            )
        }
        "remove" => {
            let name = PackageName::parse(
                positional
                    .first()
                    .ok_or_else(|| anyhow!("remove needs a package name"))?,
            )?;
            let resolution = packages::remove_requirement(&dir, &name)?;
            say!(
                "{}",
                widgets::status(
                    Status::Ok,
                    &format!(
                        "Removed {}  {}",
                        style::name(&name),
                        style::faint(format!(
                            "{} locked",
                            text::count(resolution.packages.len(), "package", "packages")
                        ))
                    )
                )
            );
            sync_rust(&dir)
        }
        "update" => {
            let names = positional
                .iter()
                .map(|name| PackageName::parse(name))
                .collect::<Result<BTreeSet<_>, _>>()?;
            let before = Lock::read(&dir)?.unwrap_or_default();
            let resolution = packages::update_project(&dir, (!names.is_empty()).then_some(&names))?;
            report_changes(&before, &resolution.lock());
            update_report(&dir)?;
            sync_rust(&dir)
        }
        "outdated" => outdated(&dir),
        "make" => {
            let name = PackageName::parse(
                positional
                    .first()
                    .ok_or_else(|| anyhow!("make needs the package's name (@scope/name)"))?,
            )?;
            let made = packages::authoring::make_package(&dir, &name, &scenes, &code)?;
            say!(
                "{}",
                widgets::status(
                    Status::Ok,
                    &format!(
                        "Made {} in {}",
                        style::name(&name),
                        style::path(&made.folder)
                    )
                )
            );
            let arrow = widgets::glyphs().arrow;
            for (from, to) in &made.moved {
                outln!(
                    "  {} {from} {} {}",
                    style::accent(">"),
                    style::faint(arrow),
                    style::path(to)
                );
            }
            for file in &made.rewritten {
                outln!("  {} {}", style::warn("~"), style::path(file));
            }
            for rewrite in &made.requires {
                outln!(
                    "  {} {}:{} require(\"{}\") {} require(\"{}\")",
                    style::warn("~"),
                    style::path(&rewrite.file),
                    rewrite.line,
                    style::error(&rewrite.from),
                    style::faint(arrow),
                    style::ok(&rewrite.to)
                );
            }
            for line in &made.by_hand {
                outln!(
                    "  {} {}:{} requires moved code by its place; change it to the package's path: {}",
                    style::error("!"),
                    style::path(&line.file),
                    line.line,
                    line.text
                );
            }
            sync_rust(&dir)
        }
        "off" | "on" => {
            let target = positional.first().ok_or_else(|| {
                anyhow!("{command} needs a package's script (@scope/name/Client/Script)")
            })?;
            let packages::eject::Piece::File { package, path } =
                packages::eject::Piece::parse(target)?
            else {
                bail!(
                    "{target} is a scene: a package's script is turned off (@scope/name/Client/Script)"
                );
            };
            let path = path
                .trim_end_matches(".astra")
                .trim_end_matches(".client")
                .trim_end_matches(".server");
            packages::switches::set_off(&dir, &package, path, command == "off")?;
            say!(
                "{}",
                widgets::status(Status::Ok, &format!("{} is {command}", style::name(target)))
            );
            sync_rust(&dir)
        }
        "feature" => {
            let (Some(key), Some(state)) = (positional.first(), positional.get(1)) else {
                bail!("feature needs @scope/name:feature and on or off");
            };
            let on = match state.as_str() {
                "on" => true,
                "off" => false,
                other => bail!("a feature is on or off, not {other}"),
            };
            let scene = scenes.first().map(String::as_str);
            packages::switches::set_feature(&dir, key, on, scene)?;
            say!(
                "{}",
                widgets::status(
                    Status::Ok,
                    &format!(
                        "{} is {state} for {}",
                        style::name(key),
                        scene.map_or("the project".to_owned(), |scene| format!(
                            "the scene {scene}"
                        ))
                    )
                )
            );
            Ok(())
        }
        "publish" => publish(positional.first().map_or(dir.as_path(), Path::new), verify),
        "eject" => {
            let piece =
                packages::eject::Piece::parse(positional.first().ok_or_else(|| {
                    anyhow!("eject needs @scope/name:scene or @scope/name/path")
                })?)?;
            let ejected = packages::eject::eject(&dir, &piece, as_key.as_deref())?;
            for file in &ejected.written {
                outln!("  {} {}", style::ok("+"), style::path(file));
            }
            for file in &ejected.rewritten {
                outln!("  {} {}", style::warn("~"), style::path(file));
            }
            Ok(())
        }
        "compare" => {
            let piece =
                packages::eject::Piece::parse(positional.first().ok_or_else(|| {
                    anyhow!("compare needs @scope/name:scene or @scope/name/path")
                })?)?;
            compare(&dir, &piece)
        }
        "fetch" => {
            let progress = Progress::start("Fetching packages");
            let fetched = packages::fetch_project(&dir)?;
            progress.finish();
            say!(
                "{}",
                widgets::status(
                    Status::Ok,
                    &format!("{} fetched", text::count(fetched, "package", "packages"))
                )
            );
            Ok(())
        }
        sub => unreachable!("the table gives package no {sub}"),
    }
}

fn add(dir: &Path, name: PackageName, dependency: Dependency) -> Result<()> {
    let resolution = packages::add_requirement(dir, &name, dependency)?;
    let package = resolution.get(&name).expect("what was added resolves");
    say!(
        "{}",
        widgets::status(
            Status::Ok,
            &format!(
                "Added {} {}",
                style::name(&name),
                style::value(&package.manifest.version)
            )
        )
    );
    if !package.manifest.permissions.is_empty() {
        say!(
            "    {} {}",
            style::warn("it may use"),
            package
                .manifest
                .permissions
                .iter()
                .map(|permission| permission.key())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    sync_rust(dir)
}

fn update_report(dir: &Path) -> Result<()> {
    let report = packages::eject::update_report(dir)?;
    if !report.is_empty() {
        say!(
            "{}",
            widgets::status(
                Status::Warn,
                "Overrides that no longer apply (kept until you resolve them):"
            )
        );
        for line in report {
            outln!("    {line}");
        }
    }
    Ok(())
}

fn compare(dir: &Path, piece: &packages::eject::Piece) -> Result<()> {
    match piece {
        packages::eject::Piece::File { package, path } => {
            let (theirs, ours) = packages::eject::compare_file(dir, package, path)?;
            let Some(ours) = ours else {
                say!(
                    "{}",
                    widgets::status(
                        Status::Info,
                        &format!("{package}/{path} has no local project override")
                    )
                );
                return Ok(());
            };
            if ours == theirs {
                say!(
                    "{}",
                    widgets::status(
                        Status::Ok,
                        &format!("local copy of {package}/{path} matches the package version")
                    )
                );
                return Ok(());
            }
            outln!(
                "{}",
                widgets::diff_line(&format!("--- {package}/{path} (the package's)"))
            );
            outln!(
                "{}",
                widgets::diff_line(&format!(
                    "+++ {} (the project's)",
                    packages::eject::project_path(package, path)?
                ))
            );
            for line in line_diff(&theirs, &ours) {
                outln!("{}", widgets::diff_line(&line));
            }
        }
        packages::eject::Piece::Scene { package, key } => {
            let instances = packages::eject::scene_overrides(dir, package, key)?;
            if instances.is_empty() {
                say!(
                    "{}",
                    widgets::status(
                        Status::Info,
                        &format!("the project has no instance of {package}:{key}")
                    )
                );
            }
            for (file, overrides) in instances {
                outln!("  {}  {overrides}", style::path(file));
            }
        }
    }
    Ok(())
}

fn publish(dir: &Path, verify: bool) -> Result<()> {
    let progress = Progress::start(if verify {
        "Checking and testing the package"
    } else {
        "Checking the package"
    });
    let tag = packages::authoring::publish(dir, verify, &|command| command.output())?;
    progress.finish();
    say!(
        "{}",
        widgets::status(Status::Ok, &format!("Tagged {}", style::value(&tag)))
    );
    say!(
        "{}",
        widgets::hint(&format!("run `git push origin {tag}` to publish this tag"))
    );
    Ok(())
}

fn list(dir: &Path) -> Result<()> {
    let Some(lock) = Lock::read(dir)? else {
        say!("{}", widgets::status(Status::Info, "no packages"));
        say!("{}", widgets::hint("asterune package add @asterune/hud"));
        return Ok(());
    };
    let direct = packages::project_requirements(dir)?;
    say!(
        "{}",
        widgets::header(
            &format!("Packages of {}", crate::project::name(dir)),
            &[
                format!("{} direct", direct.len()),
                format!("{} locked", lock.packages.len()),
            ]
        )
    );
    say!();
    let mut table = widgets::Table::new(&["package", "version", "from"]).flex(2);
    let mut ordered: Vec<&packages::LockedPackage> = lock
        .packages
        .iter()
        .filter(|package| direct.contains_key(&package.name))
        .collect();
    ordered.extend(
        lock.packages
            .iter()
            .filter(|package| !direct.contains_key(&package.name)),
    );
    for package in ordered {
        let is_direct = direct.contains_key(&package.name);
        table.row(vec![
            if is_direct {
                style::name(package.name.to_string()).to_string()
            } else {
                format!("  {}", style::muted(package.name.to_string()))
            },
            style::value(package.version.to_string()).to_string(),
            style::faint(package.source.to_string()).to_string(),
        ]);
    }
    ui::out_lines(table.render(ui::ui().out_width()));
    Ok(())
}

fn report_changes(before: &Lock, after: &Lock) {
    let mut changed = 0;
    for package in &after.packages {
        match before.get(&package.name) {
            None => outln!(
                "  {} {} {}",
                style::ok("+"),
                style::name(&package.name),
                style::value(&package.version)
            ),
            Some(old) if old.version != package.version || old.hash != package.hash => outln!(
                "  {} {} {} {} {}",
                style::warn("~"),
                style::name(&package.name),
                style::faint(&old.version),
                style::faint(widgets::glyphs().arrow),
                style::value(&package.version)
            ),
            Some(_) => continue,
        }
        changed += 1;
    }
    for package in &before.packages {
        if after.get(&package.name).is_none() {
            outln!(
                "  {} {} {}",
                style::error("-"),
                style::muted(&package.name),
                style::faint(&package.version)
            );
            changed += 1;
        }
    }
    if changed == 0 {
        say!(
            "{}",
            widgets::status(Status::Ok, "Everything is up to date")
        );
    }
}

fn outdated(dir: &Path) -> Result<()> {
    if Lock::read(dir)?.is_none() {
        say!("{}", widgets::status(Status::Info, "no packages"));
        return Ok(());
    }
    let progress = Progress::start("Looking for newer versions");
    let newer = packages::preview::newer_versions(dir)?;
    progress.finish();
    if newer.is_empty() {
        say!(
            "{}",
            widgets::status(Status::Ok, "All packages are up to date")
        );
        return Ok(());
    }
    let mut table = widgets::Table::new(&["package", "locked", "", "newest", ""]);
    for package in &newer {
        table.row(vec![
            style::name(package.name.to_string()).to_string(),
            style::faint(package.locked.to_string()).to_string(),
            style::faint(widgets::glyphs().arrow).to_string(),
            style::value(package.newest.to_string()).to_string(),
            if package.in_range {
                String::new()
            } else {
                widgets::badge("outside the project's range", style::EMBER)
            },
        ]);
    }
    ui::out_lines(table.render(ui::ui().out_width()));
    say!();
    say!(
        "{}",
        widgets::hint("asterune package update takes those in range")
    );
    Ok(())
}

fn line_diff(old: &str, new: &str) -> Vec<String> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let mut lcs = vec![vec![0u32; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            i += 1;
            j += 1;
        } else if j < new.len() && (i == old.len() || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push(format!("+{}", new[j]));
            j += 1;
        } else {
            out.push(format!("-{}", old[i]));
            i += 1;
        }
    }
    out
}
