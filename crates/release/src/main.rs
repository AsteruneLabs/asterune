mod assets;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use asterune_update::files;
use asterune_update::manifest::{self, Artifact, Delta, Manifest, Release, Rollout, Yank};
use asterune_version::{Channel, Version};

use assets::{Asset, Kind};

const SECRET_KEY_VAR: &str = asterune_env::UPDATE_SECRET_KEY.name();

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("asterune-release: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

struct Flags {
    positional: Vec<String>,
    named: BTreeMap<String, String>,
}

impl Flags {
    fn parse(args: &[String]) -> Result<Self> {
        let mut flags = Flags {
            positional: Vec::new(),
            named: BTreeMap::new(),
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            if let Some(name) = arg.strip_prefix("--") {
                let value = iter
                    .next()
                    .with_context(|| format!("--{name} needs a value"))?;
                flags.named.insert(name.to_owned(), value.clone());
            } else {
                flags.positional.push(arg.clone());
            }
        }
        Ok(flags)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.named.get(name).map(String::as_str)
    }

    fn need(&self, name: &str) -> Result<&str> {
        self.get(name)
            .with_context(|| format!("--{name} is required"))
    }

    fn path(&self, name: &str) -> Result<PathBuf> {
        self.need(name).map(PathBuf::from)
    }

    fn version(&self, name: &str) -> Result<Version> {
        Version::parse(self.need(name)?).map_err(Into::into)
    }
}

fn run(args: &[String]) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        bail!("{}", include_str!("usage.txt"));
    };
    match command.as_str() {
        "keygen" => keygen(rest),
        "check-tag" => check_tag(rest),
        "files" => files_command(rest),
        "licenses" => licenses(rest),
        "template" => template(rest),
        "deltas" => deltas(rest),
        "sums" => sums(rest),
        "sign" => {
            let flags = Flags::parse(rest)?;
            let file = flags.positional.first().context("sign <file>")?;
            sign_file(Path::new(file))
        }
        "manifest" => manifest_command(rest),
        "--help" | "help" => {
            println!("{}", include_str!("usage.txt"));
            Ok(())
        }
        other => bail!("unknown command {other:?}\n\n{}", include_str!("usage.txt")),
    }
}

fn template(args: &[String]) -> Result<()> {
    let [preset] = args else {
        bail!("template needs one preset");
    };
    let preset = asterune_build::Preset::parse(preset)
        .filter(|preset| asterune_build::templates::PRESETS.contains(preset))
        .with_context(|| format!("no player template is published for {preset:?}"))?;
    println!("{}", asterune_build::templates::description(preset));
    Ok(())
}

fn licenses(args: &[String]) -> Result<()> {
    let flags = Flags::parse(args)?;
    let [directory] = flags.positional.as_slice() else {
        bail!("licenses needs one crate folder");
    };
    let notices = asterune_build::licenses::collect(&asterune_build::licenses::Program {
        directory: Path::new(directory),
        triple: flags.need("target")?,
        features: flags.get("features"),
        config: None,
    })
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    if !notices.without_text.is_empty() {
        bail!(
            "no license text is known for {}; add one to crates/build/licenses",
            notices.without_text.join(", ")
        );
    }
    let out = flags.path("out")?;
    std::fs::write(&out, notices.text).with_context(|| out.display().to_string())
}

fn keygen(args: &[String]) -> Result<()> {
    let flags = Flags::parse(args)?;
    let out = PathBuf::from(flags.positional.first().context("keygen <dir>")?);
    std::fs::create_dir_all(&out)?;
    let secret_path = out.join("updates.key");
    if secret_path.exists() {
        bail!("{} exists; not overwriting a key", secret_path.display());
    }
    let pair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)?;
    let secret = pair
        .sk
        .to_box(Some("Asterune update manifests"))?
        .into_string();
    let public = pair.pk.to_box()?.into_string();
    std::fs::write(&secret_path, secret)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::write(out.join("updates.pub"), &public)?;
    println!(
        "wrote {} (secret) and {}",
        secret_path.display(),
        out.join("updates.pub").display()
    );
    Ok(())
}

fn secret_key() -> Result<minisign::SecretKey> {
    let text =
        std::env::var(SECRET_KEY_VAR).with_context(|| format!("{SECRET_KEY_VAR} is not set"))?;
    let key = minisign::SecretKeyBox::from_string(text.trim())
        .and_then(|boxed| boxed.into_unencrypted_secret_key())
        .with_context(|| format!("{SECRET_KEY_VAR} is not an unencrypted minisign secret key"))?;
    Ok(key)
}

pub fn sign(bytes: &[u8], trusted: &str) -> Result<String> {
    let key = secret_key()?;
    let signature = minisign::sign(
        None,
        &key,
        std::io::Cursor::new(bytes),
        Some(trusted),
        Some("signature from the Asterune release key"),
    )?;
    Ok(signature.into_string())
}

fn sign_file(file: &Path) -> Result<()> {
    let bytes = std::fs::read(file).with_context(|| file.display().to_string())?;
    let name = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let signature = sign(&bytes, &format!("file:{name}"))?;
    let mut out = file.as_os_str().to_owned();
    out.push(".minisig");
    std::fs::write(PathBuf::from(out), signature)?;
    Ok(())
}

fn check_tag(args: &[String]) -> Result<()> {
    let flags = Flags::parse(args)?;
    let tag = flags.positional.first().context("check-tag <tag>")?;
    let repo = PathBuf::from(flags.get("repo").unwrap_or("."));
    let version = Version::parse(
        tag.strip_prefix('v')
            .context("a release tag is v<version>, such as v26.1.0")?,
    )?;
    let cargo = std::fs::read_to_string(repo.join("Cargo.toml"))?;
    let workspace =
        workspace_version(&cargo).context("Cargo.toml has no [workspace.package] version")?;
    if workspace != version.to_string() {
        bail!("tag {tag} but Cargo.toml says {workspace}: bump the release branch first");
    }
    match version.channel() {
        Channel::Stable | Channel::Beta => {
            let notes = repo
                .join("releases")
                .join("notes")
                .join(format!("{version}.md"));
            let text = std::fs::read_to_string(&notes).with_context(|| {
                format!(
                    "{} is missing: write the release notes before tagging",
                    notes.display()
                )
            })?;
            if text.trim().is_empty() {
                bail!("{} is empty", notes.display());
            }
        }
        Channel::Nightly | Channel::Dev => bail!("{tag}: only betas and releases are tagged"),
    }
    println!("{tag}: {} on {}", version.label(), version.channel());
    Ok(())
}

fn workspace_version(cargo: &str) -> Option<String> {
    let section = cargo.split("[workspace.package]").nth(1)?;
    let section = section.split("\n[").next()?;
    section.lines().find_map(|line| {
        let value = line
            .trim()
            .strip_prefix("version")?
            .trim()
            .strip_prefix('=')?
            .trim();
        Some(value.trim_matches('"').to_owned())
    })
}

fn files_command(args: &[String]) -> Result<()> {
    let flags = Flags::parse(args)?;
    let folder = PathBuf::from(flags.positional.first().context("files <app-folder>")?);
    let list = files::scan(&folder, flags.version("version")?, flags.need("target")?)?;
    std::fs::write(flags.path("out")?, list.to_json())?;
    Ok(())
}

fn unpack_app(asset: &Asset, file: &Path, into: &Path) -> Result<PathBuf> {
    use asterune_update::client::archive;
    let _ = std::fs::remove_dir_all(into);
    std::fs::create_dir_all(into)?;
    match asset.kind {
        Kind::Zip | Kind::TarZst => {
            let name = format!("app-{}", asset.version);
            let route = archive::under(|part| part == name, into);
            let count = if asset.kind == Kind::Zip {
                archive::unpack_zip(file, &route)?
            } else {
                archive::unpack_tar_zst(file, &route)?
            };
            if count == 0 {
                bail!("{} holds no {name}/", file.display());
            }
            Ok(into.to_path_buf())
        }
        Kind::App => {
            let count =
                archive::unpack(file, &archive::under(|part| part.ends_with(".app"), into))?;
            if count == 0 {
                bail!("{} holds no .app", file.display());
            }
            Ok(into.to_path_buf())
        }
        Kind::AppImage => Ok(file.to_path_buf()),
        _ => bail!("{} is not an app archive", file.display()),
    }
}

fn deltas(args: &[String]) -> Result<()> {
    let flags = Flags::parse(args)?;
    let assets_dir = flags.path("assets")?;
    let version = flags.version("version")?;
    let count: usize = flags.get("count").unwrap_or("3").parse()?;
    let work = flags
        .get("work")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("asterune-release-deltas"));
    let manifest_path = flags.path("manifest")?;
    let manifest = match std::fs::read(&manifest_path) {
        Ok(bytes) => Some(manifest::parse(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let client = asterune_update::client::http::client()?;
    let never = std::sync::atomic::AtomicBool::new(false);
    for asset in assets::scan(&assets_dir)?
        .into_iter()
        .filter(|asset| asset.version == version && asset.kind.is_app_source())
    {
        let new_dir = unpack_app(
            &asset,
            &assets_dir.join(&asset.name),
            &work.join(format!("new-{}-{}", asset.target, asset.kind.id())),
        )?;
        if asset.kind != Kind::AppImage {
            let list = files::scan(&new_dir, version, &asset.target)?;
            std::fs::write(
                assets_dir.join(format!("files-{version}-{}.json", asset.target)),
                list.to_json(),
            )?;
        }
        let Some(manifest) = &manifest else {
            continue;
        };
        let olds = manifest
            .releases()
            .filter(|release| release.version < version)
            .take(count);
        for old in olds {
            let Some(artifact) = old
                .target(&asset.target)
                .and_then(|target| target.full.get(asset.kind.format()))
            else {
                continue;
            };
            let download = work.join(format!(
                "old-{}-{}-{}",
                old.version,
                asset.target,
                asset.kind.id()
            ));
            let fetched = work.join(format!("{}.download", download.display()));
            if let Err(error) = asterune_update::client::http::download(
                &client,
                artifact,
                &fetched,
                &mut |_| {},
                &never,
            ) {
                eprintln!("skipping the delta from {}: {error}", old.version);
                continue;
            }
            let old_asset = Asset {
                version: old.version,
                ..asset.clone()
            };
            let old_dir = unpack_app(&old_asset, &fetched, &download)?;
            if asset.kind == Kind::AppImage {
                let patch = asterune_update::pack::patch(
                    &std::fs::read(&old_dir)?,
                    &std::fs::read(&new_dir)?,
                )?;
                std::fs::write(
                    assets_dir.join(format!(
                        "delta-{}-to-{version}-{}.AppImage.patch",
                        old.version, asset.target
                    )),
                    patch,
                )?;
            } else {
                let old_list = files::scan(&old_dir, old.version, &asset.target)?;
                let new_list = files::scan(&new_dir, version, &asset.target)?;
                let out = assets_dir.join(format!(
                    "delta-{}-to-{version}-{}.pack",
                    old.version, asset.target
                ));
                let mut file = std::io::BufWriter::new(std::fs::File::create(&out)?);
                let changed = asterune_update::pack::make(
                    &old_dir, &old_list, &new_dir, &new_list, &mut file,
                )?;
                println!("{}: {changed} changed files", out.display());
                let _ = std::fs::remove_dir_all(&old_dir);
            }
            let _ = std::fs::remove_file(&fetched);
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

fn sums(args: &[String]) -> Result<()> {
    let flags = Flags::parse(args)?;
    let dir = PathBuf::from(flags.positional.first().context("sums <dir>")?);
    let mut names: Vec<String> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with("SHA256SUMS"))
        .collect();
    names.sort();
    let mut text = String::new();
    for name in &names {
        let digest = asterune_update::client::http::sha256_file(&dir.join(name))?;
        text.push_str(&format!("{digest}  {name}\n"));
    }
    let path = dir.join("SHA256SUMS");
    std::fs::write(&path, &text)?;
    sign_file(&path)
}

fn manifest_command(args: &[String]) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        bail!("manifest add|yank|rollout|refresh|verify");
    };
    let flags = Flags::parse(rest)?;
    let path = flags.path("manifest")?;
    if command == "verify" {
        let key = std::fs::read_to_string(flags.path("key")?)?;
        let key = key
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with("untrusted comment:"))
            .context("no key")?;
        let bytes = std::fs::read(&path)?;
        let signature = std::fs::read_to_string(signature_path(&path))?;
        let parsed = manifest::parse(&bytes)?;
        manifest::verify(
            &bytes,
            &signature,
            key,
            parsed.channel,
            asterune_update::time::now(),
            None,
        )?;
        println!(
            "{}: valid, {} channel, expires {}",
            path.display(),
            parsed.channel,
            parsed.expires
        );
        return Ok(());
    }
    let channel = channel_of(&path)?;
    let now = asterune_update::time::now();
    let mut manifest = match std::fs::read(&path) {
        Ok(bytes) => manifest::parse(&bytes)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Manifest::empty(channel, now),
        Err(error) => return Err(error.into()),
    };
    if manifest.channel != channel {
        bail!(
            "{} is the {} channel's manifest",
            path.display(),
            manifest.channel
        );
    }
    match command.as_str() {
        "add" => add(&mut manifest, &flags, now)?,
        "yank" => {
            let version = flags.version("version")?;
            if manifest.release(&version).is_none() && manifest.yank(&version).is_none() {
                eprintln!("note: {version} is not in the manifest; yanking it anyway");
            }
            let offer = flags.get("offer").map(Version::parse).transpose()?;
            manifest.yanked.retain(|yank| yank.version != version);
            manifest.yanked.push(Yank {
                version,
                reason: flags.need("reason")?.to_owned(),
                offer,
            });
            if manifest
                .latest
                .as_ref()
                .is_some_and(|latest| latest.version == version)
            {
                let yanked = manifest.latest.take().expect("checked");
                manifest.previous.insert(0, yanked);
                let index = manifest.previous.iter().position(|release| {
                    manifest
                        .yanked
                        .iter()
                        .all(|yank| yank.version != release.version)
                });
                manifest.latest = index.map(|index| manifest.previous.remove(index));
            }
        }
        "rollout" => {
            let version = flags.version("version")?;
            let percent: u8 = flags.need("percent")?.parse()?;
            let release = manifest
                .latest
                .iter_mut()
                .chain(manifest.previous.iter_mut())
                .find(|release| release.version == version)
                .with_context(|| format!("{version} is not in the manifest"))?;
            release.rollout = (percent < 100).then(|| Rollout {
                percent,
                since: asterune_update::time::format(now),
            });
        }
        "refresh" => {}
        other => bail!("unknown manifest command {other:?}"),
    }
    write_signed(&path, &mut manifest, now, flags.get("days"))
}

fn channel_of(path: &Path) -> Result<Channel> {
    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".json"))
        .context("a manifest is channels/<channel>.json")?;
    Channel::from_id(stem)
        .filter(|channel| *channel != Channel::Dev)
        .with_context(|| format!("{stem} is not a channel"))
}

fn signature_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".minisig");
    PathBuf::from(name)
}

fn write_signed(path: &Path, manifest: &mut Manifest, now: i64, days: Option<&str>) -> Result<()> {
    let days: i64 = days.unwrap_or("14").parse()?;
    manifest.issued = asterune_update::time::format(now);
    manifest.expires = asterune_update::time::format(now + days * 86400);
    let json = manifest.to_json();
    let signature = sign(
        json.as_bytes(),
        &format!(
            "asterune {} manifest issued {}",
            manifest.channel, manifest.issued
        ),
    )?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &json)?;
    std::fs::write(signature_path(path), signature)?;
    println!(
        "{}: issued {}, expires {}",
        path.display(),
        manifest.issued,
        manifest.expires
    );
    Ok(())
}

fn add(manifest: &mut Manifest, flags: &Flags, now: i64) -> Result<()> {
    let version = flags.version("version")?;
    if version.channel() != manifest.channel {
        bail!(
            "{version} is on the {} channel, not {}",
            version.channel(),
            manifest.channel
        );
    }
    if let Some(latest) = &manifest.latest
        && latest.version >= version
    {
        bail!(
            "the channel's latest is {}; {version} is not newer",
            latest.version
        );
    }
    let assets_dir = flags.path("assets")?;
    let base = flags.need("base-url")?.trim_end_matches('/');
    let mut targets: BTreeMap<String, manifest::Target> = BTreeMap::new();
    for asset in assets::scan(&assets_dir)?
        .into_iter()
        .filter(|asset| asset.version == version)
    {
        let path = assets_dir.join(&asset.name);
        let artifact = Artifact {
            url: format!("{base}/{}", asset.name),
            size: std::fs::metadata(&path)?.len(),
            sha256: asterune_update::client::http::sha256_file(&path)?,
        };
        let target = targets.entry(asset.target.clone()).or_default();
        match (&asset.kind, asset.from) {
            (Kind::Files, _) => target.files = Some(artifact),
            (Kind::Pack, Some(from)) => {
                target.deltas.push(Delta {
                    from: from.to_string(),
                    kind: "app".to_owned(),
                    artifact,
                });
            }
            (Kind::AppImagePatch, Some(from)) => {
                target.deltas.push(Delta {
                    from: from.to_string(),
                    kind: "appimage".to_owned(),
                    artifact,
                });
            }
            (Kind::Symbols, _) => {}
            (kind, _) => {
                target.full.insert(kind.format().to_owned(), artifact);
            }
        }
    }
    targets.retain(|_, target| !target.full.is_empty());
    if targets.is_empty() {
        bail!("{} holds no assets of {version}", assets_dir.display());
    }
    let notes = match flags.get("notes") {
        Some(file) => std::fs::read_to_string(file).with_context(|| file.to_owned())?,
        None => String::new(),
    };
    let release = Release {
        version,
        commit: flags.get("commit").map(str::to_owned),
        released: asterune_update::time::format_date(now),
        notes_url: flags.get("notes-url").map(str::to_owned),
        notes,
        rollout: flags
            .get("rollout")
            .map(str::parse::<u8>)
            .transpose()?
            .filter(|percent| *percent < 100)
            .map(|percent| Rollout {
                percent,
                since: asterune_update::time::format(now),
            }),
        minimum_direct: flags
            .get("minimum-direct")
            .map(Version::parse)
            .transpose()?,
        targets,
    };
    if let Some(latest) = manifest.latest.take() {
        manifest.previous.insert(0, latest);
    }
    manifest.latest = Some(release);
    let keep: usize = match flags.get("keep") {
        Some(keep) => keep.parse()?,
        None => match manifest.channel {
            Channel::Nightly => 13,
            Channel::Beta => 5,
            _ => 10,
        },
    };
    manifest.previous.truncate(keep);
    Ok(())
}

#[cfg(test)]
mod tests;
