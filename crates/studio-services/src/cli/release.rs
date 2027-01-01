use std::ffi::OsString;
use std::path::PathBuf;

use crate::export::profiles::PROFILES_FILE;
use crate::export::{
    AudioCompression, BuildReport, Configuration, Cooking, ExportProfile, Layout, MaterialDetail,
    Network, PackageFormat, PlayerProfile, Product, TextureCompression, profiles, signing,
};
use crate::project::ApplicationSettings;
use crate::{ExportRequest, ExportTarget, StudioProject, Templates};
use anyhow::{Result, anyhow, bail};

use super::{flag_value, required_path};

pub fn export(
    mut args: impl Iterator<Item = OsString>,
    check_shaders: crate::export::ShaderCheck,
) -> Result<()> {
    let first = args.next();
    if first.as_deref().and_then(|value| value.to_str()) == Some("--help") {
        println!(
            "asterune-studio export <directory> <out-directory>\n\
             \x20   [--profile <id>] [--list-profiles] [--write-profile]\n\
             \x20   [--target {}]\n\
             \x20   [--scene <key>] [--name <title>] [--allow-partial] [--player-profile debug]\n\
             \x20   [--cooking all|used] [--package zip,tar.zst] [--icon <file.png>]\n\
             \x20   [--app-id <com.example.game>] [--app-name <title>] [--app-version <1.0.0>]\n\
             \x20   [--vendor <company>] [--local-profile] [--local-storage]\n\
             \x20   [--configuration debug|development|shipping] [--encrypt | --no-encrypt]\n\
             \x20   [--layout volume|loose] [--embed] [--network standalone|online-client]\n\
             \x20   [--textures auto|off] [--audio auto|off] [--materials full|baked]\n\n\
             Writes <out-directory>/<Name>-<target>/ for each target containing the player\n\
             executable and <Name>.astv (inside <Name>.app on macOS) with the game bundle,\n\
             assets, and icon. Shipping builds seal the volume with the project key, compile\n\
             scripts to bytecode, and bind the player to that volume. --layout loose writes\n\
             unpacked files for development inspection. <out-directory>/BuildInfo/ stores\n\
             each target's <Name>-<target>.build.json (build metadata and file digests) and\n\
             player debug symbols.\n\n\
             An export profile in {} defines targets, player configuration, packaging, asset\n\
             cooking, and signing steps. Use --list-profiles to inspect available profiles or\n\
             --write-profile to generate a starter file with built-in profiles and signing\n\
             examples. CLI flags override profile settings.\n\n\
             The application ID defines the settings/save namespace and macOS bundle identifier\n\
             (unique per exported game). If unset in the project or CLI, it is derived from the\n\
             game name. --local-profile stores player identity locally (otherwise Player / UserId 0).\n\
             --local-storage enables local DataStoreService persistence in the application directory.\n\n\
             Player templates are resolved from player-templates/<target>/asterune-player beside\n\
             Studio or under {}. Run `asterune-studio doctor` to check template availability.\n\
             If any --target fails, the command exits non-zero (pass --allow-partial to keep\n\
             succeeded targets). With no --target and no profile, all available targets are built.\n\n\
             --player-profile debug uses an unoptimized debug player with assertions and\n\
             development overrides enabled (not intended for release).",
            ExportTarget::ALL.map(|target| target.key()).join(","),
            PROFILES_FILE,
            asterune_env::PLAYER_TEMPLATES.name()
        );
        return Ok(());
    }
    let path = required_path(first, "project path")?;
    let mut out: Option<PathBuf> = None;
    let mut targets: Option<Vec<ExportTarget>> = None;
    let mut place: Option<String> = None;
    let mut name: Option<String> = None;
    let mut allow_partial = false;
    let mut player: Option<PlayerProfile> = None;
    let mut profile_id: Option<String> = None;
    let mut cooking: Option<Cooking> = None;
    let mut package: Option<Vec<PackageFormat>> = None;
    let mut list_profiles = false;
    let mut write_profile = false;
    let mut overrides = profiles::Overrides::default();
    let mut application = ApplicationSettings::default();
    let mut rest = args.peekable();
    if rest
        .peek()
        .is_some_and(|value| !value.to_string_lossy().starts_with("--"))
    {
        out = Some(required_path(rest.next(), "output directory")?);
    }
    while let Some(flag) = rest.next().and_then(|value| value.into_string().ok()) {
        match flag.as_str() {
            "--target" | "--targets" => {
                let list = rest
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| {
                        anyhow!(
                            "--target requires a comma-separated list (e.g. {})",
                            ExportTarget::ALL.map(|target| target.key()).join(",")
                        )
                    })?;
                let mut chosen = Vec::new();
                for key in list.split(',').map(str::trim).filter(|key| !key.is_empty()) {
                    if key == "all" {
                        chosen.extend(ExportTarget::ALL);
                        continue;
                    }
                    chosen.push(
                        ExportTarget::from_key(key)
                            .ok_or_else(|| anyhow!("{}", ExportTarget::unknown_key(key)))?,
                    );
                }
                targets = Some(chosen);
            }
            "--profile" => {
                profile_id = Some(flag_value(&flag, rest.next(), "an export profile id")?)
            }
            "--list-profiles" => list_profiles = true,
            "--write-profile" => write_profile = true,
            "--cooking" => {
                let value = flag_value(&flag, rest.next(), "all or used")?;
                cooking = Some(Cooking::from_key(&value).ok_or_else(|| {
                    anyhow!("invalid cooking mode {value:?}: expected all or used")
                })?);
            }
            "--package" => {
                let list = flag_value(&flag, rest.next(), "a list like zip,tar.zst")?;
                let mut formats = Vec::new();
                for key in list
                    .split(',')
                    .map(str::trim)
                    .filter(|key| !key.is_empty() && *key != "none")
                {
                    formats.push(PackageFormat::from_key(key).ok_or_else(|| {
                        anyhow!("invalid package format {key:?}: expected zip or tar.zst")
                    })?);
                }
                package = Some(formats);
            }
            "--icon" => application.icon = Some(flag_value(&flag, rest.next(), "a path to a PNG")?),
            "--scene" => place = Some(flag_value(&flag, rest.next(), "a scene key")?),
            "--name" => name = Some(flag_value(&flag, rest.next(), "a title")?),
            "--allow-partial" => allow_partial = true,
            "--player-profile" => player = Some(player_profile(rest.next())?),
            "--app-id" => {
                application.id = Some(flag_value(
                    &flag,
                    rest.next(),
                    "a reverse-DNS id like com.example.mygame",
                )?)
            }
            "--app-name" => {
                application.display_name = Some(flag_value(&flag, rest.next(), "a display name")?)
            }
            "--app-version" => {
                application.version = Some(flag_value(&flag, rest.next(), "a version like 1.0.0")?)
            }
            "--vendor" => {
                application.vendor = Some(flag_value(&flag, rest.next(), "a company or author")?)
            }
            "--local-profile" => application.local_profile = true,
            "--local-storage" => application.local_storage = true,
            "--configuration" | "--config" => {
                let value = flag_value(&flag, rest.next(), "debug, development or shipping")?;
                overrides.configuration =
                    Some(Configuration::from_key(&value).ok_or_else(|| {
                        anyhow!(
                            "invalid configuration {value:?}: expected debug, development, or shipping"
                        )
                    })?);
            }
            "--encrypt" => overrides.encrypt = Some(true),
            "--no-encrypt" => overrides.encrypt = Some(false),
            "--embed" => overrides.embed = Some(true),
            "--layout" => {
                let value = flag_value(&flag, rest.next(), "volume or loose")?;
                overrides.layout = Some(Layout::from_key(&value).ok_or_else(|| {
                    anyhow!("invalid layout {value:?}: expected volume or loose")
                })?);
            }
            "--network" => {
                let value = flag_value(&flag, rest.next(), "standalone or online-client")?;
                overrides.network = Some(Network::from_key(&value).ok_or_else(|| {
                    anyhow!("invalid network mode {value:?}: expected standalone or online-client")
                })?);
            }
            "--textures" => {
                let value = flag_value(&flag, rest.next(), "auto or off")?;
                overrides.textures = Some(match value.as_str() {
                    "auto" | "on" | "bc7" => TextureCompression::Auto,
                    "off" | "none" => TextureCompression::Off,
                    other => bail!("invalid texture setting {other:?}: expected auto or off"),
                });
            }
            "--materials" => {
                let value = flag_value(&flag, rest.next(), "full or baked")?;
                overrides.materials = Some(MaterialDetail::from_key(&value).ok_or_else(|| {
                    anyhow!("invalid material setting {value:?}: expected full or baked")
                })?);
            }
            "--audio" => {
                let value = flag_value(&flag, rest.next(), "auto or off")?;
                overrides.audio = Some(match value.as_str() {
                    "auto" | "on" | "vorbis" => AudioCompression::Auto,
                    "off" | "none" => AudioCompression::Off,
                    other => bail!("invalid audio setting {other:?}: expected auto or off"),
                });
            }
            other => bail!("unknown flag {other:?}"),
        }
    }

    if write_profile {
        let mut file = profiles::starter();
        file.signing = signing::examples();
        let written = profiles::write(&path, &file)?;
        println!("Wrote {}", written.display());
        println!("Includes built-in profiles and signing examples for Windows, macOS, and Linux.");
        println!("Signing configurations are inactive until referenced by a profile.");
        if out.is_none() {
            return Ok(());
        }
    }

    let settings = profiles::read(&path)?;
    for warning in &settings.warnings {
        eprintln!("warning: {warning}");
    }
    if list_profiles {
        println!(
            "{} ({})",
            path.display(),
            if settings.written {
                PROFILES_FILE
            } else {
                "built-in profiles"
            }
        );
        for profile in &settings.profiles {
            println!(
                "  {:<28} {:<16} {:<11} {}",
                profile.id,
                profile.product.key(),
                profile.configuration.key(),
                if profile.targets.is_empty() {
                    "host".to_owned()
                } else {
                    profile
                        .targets
                        .iter()
                        .map(|target| target.key())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            );
        }
        return Ok(());
    }

    let mut profile = match &profile_id {
        Some(id) => settings.get(id).cloned().ok_or_else(|| {
            anyhow!(
                "unknown export profile {id:?}: available profiles are {}",
                settings
                    .profiles
                    .iter()
                    .map(|profile| profile.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?,
        None => ExportProfile::ad_hoc(),
    };
    if let Some(player) = player {
        overrides.configuration = overrides.configuration.or(match player {
            PlayerProfile::Debug => Some(Configuration::Debug),
            PlayerProfile::Release if profile.configuration == Configuration::Debug => {
                Some(Configuration::Development)
            }
            PlayerProfile::Release => None,
        });
    }
    profile = overrides.apply(profile);
    if let Some(cooking) = cooking {
        profile.cooking = cooking;
    }
    if let Some(package) = package {
        profile.package = package;
    }
    if application.icon.is_some() {
        profile.icon = application.icon.clone();
    }

    let project = match place {
        Some(key) => StudioProject::open_scene(&path, &key)?,
        None => StudioProject::open(&path)?,
    };
    let out = out
        .or_else(|| profile.output_directory(project.root()))
        .ok_or_else(|| {
            anyhow!(
                "missing output directory: pass an output path or set \"output\" in the profile"
            )
        })?;

    let templates = Templates::locate_product(profile.player, profile.product);
    let requested = targets.is_some() || !profile.targets.is_empty();
    let targets = targets
        .or_else(|| (!profile.targets.is_empty()).then(|| profile.targets.clone()))
        .unwrap_or_else(|| {
            let runtime = project
                .application()
                .ok()
                .filter(|manifest| manifest.problems().is_empty())
                .map(|manifest| manifest.runtime);
            templates.fitted(runtime.as_ref()).available()
        });
    if targets.is_empty() {
        bail!(
            "no {} {} templates found for any target; run `asterune-studio doctor` for search paths",
            profile.player.key(),
            profile.product.label().to_ascii_lowercase()
        );
    }
    let signing_name = profile.signing.clone();
    let signing = signing_name
        .as_ref()
        .and_then(|named| settings.signing.get(named).cloned());
    let request = ExportRequest {
        directory: out,
        targets,
        name,
        application,
        signing_missing: signing_name.is_some() && signing.is_none(),
        signing,
        profile,
    };
    let outcome = crate::export::export_with_shader_check(
        &project,
        &crate::OpenScenes::default(),
        &templates,
        &request,
        check_shaders,
    )?;
    for warning in &outcome.warnings {
        eprintln!("{}", warning.line());
    }
    for line in crate::export::describe(&outcome) {
        println!("{line}");
    }
    if request.profile.player == PlayerProfile::Debug {
        println!("Note: debug build (unoptimized, assertions enabled, not for release).");
    }
    if let Some(refusal) = crate::export::partial_refusal(&outcome, requested, allow_partial) {
        bail!(refusal);
    }
    Ok(())
}

pub fn templates(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let mut profile = PlayerProfile::Release;
    let mut product = Product::Client;
    while let Some(flag) = args.next().and_then(|value| value.into_string().ok()) {
        match flag.as_str() {
            "--player-profile" => profile = player_profile(args.next())?,
            "--server" => product = Product::DedicatedServer,
            "--help" => {
                println!(
                    "asterune-studio templates [--player-profile release|debug] [--server]\n\n\
                     Lists template availability and diagnostics per target. Searches {},\n\
                     {}/<target>/ beside Studio, and the local workspace target/ directory.\n\n\
                     --server lists dedicated server templates instead of client players.",
                    product.templates_var().name(),
                    product.templates_directory()
                );
                return Ok(());
            }
            other => bail!("unknown flag {other:?}"),
        }
    }
    let templates = Templates::locate_product(profile, product);
    println!(
        "Asterune Studio engine {} (ABI {}), {} templates",
        asterune_version::VERSION,
        asterune_player_meta::ENGINE_ABI,
        product.label().to_ascii_lowercase()
    );
    for target in ExportTarget::ALL {
        if !target.runs(product) {
            continue;
        }
        let Some(template) = templates.template(target) else {
            println!(
                "{:<22} missing    expected {}/{}/{}",
                target.label(),
                product.templates_directory(),
                target.key(),
                target.template_binary(product)
            );
            continue;
        };
        match &template.problem {
            None => {
                let caveats = template.caveats();
                println!(
                    "{:<22} ready      engine {} / ABI {} / {}  {}{}",
                    target.label(),
                    template.descriptor.engine_version,
                    template.descriptor.engine_abi,
                    template.descriptor.profile.key(),
                    template.player.display(),
                    if caveats.is_empty() {
                        String::new()
                    } else {
                        format!("  [{}]", caveats.join(", "))
                    }
                );
            }
            Some(problem) => println!("{:<22} unusable   {problem}", target.label()),
        }
    }
    Ok(())
}

pub fn doctor(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let mut project: Option<PathBuf> = None;
    let mut profile = PlayerProfile::Release;
    let mut json = false;
    while let Some(argument) = args.next().and_then(|value| value.into_string().ok()) {
        match argument.as_str() {
            "--player-profile" => profile = player_profile(args.next())?,
            "--json" => json = true,
            "--help" => {
                println!(
                    "asterune-studio doctor [<project>] [--player-profile release|debug] [--json]\n\n\
                     Validates release build prerequisites: player templates and ABI compatibility,\n\
                     and (when given a project) application identity, export profiles, signing tools,\n\
                     and required environment variables.\n\n\
                     Exits non-zero if any check fails. Read-only (does not modify files)."
                );
                return Ok(());
            }
            other if !other.starts_with("--") && project.is_none() => {
                project = Some(PathBuf::from(other))
            }
            other => bail!("unknown argument {other:?}"),
        }
    }
    let report = crate::doctor::run(project.as_deref(), profile);
    if json {
        println!("{}", report.to_json());
    } else {
        for line in report.lines() {
            println!("{line}");
        }
    }
    if report.failures() > 0 {
        std::process::exit(1);
    }
    Ok(())
}

pub fn verify(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let first = args.next();
    if first.as_deref().and_then(|value| value.to_str()) == Some("--help") {
        println!(
            "asterune-studio verify <Name-target.build.json> [<product-directory>]\n\n\
             Verifies every file in a build report by size and digest against the exported\n\
             product directory. Exits non-zero on missing or mismatched files.\n\n\
             Defaults to <Name>-<target>/ beside the build report if <product-directory> is omitted."
        );
        return Ok(());
    }
    let path = required_path(first, "a build report")?;
    let report = BuildReport::read(&path)?;
    let product = match args.next() {
        Some(named) => PathBuf::from(named),
        None => crate::export::report::product_of_report(&path)
            .ok_or_else(|| anyhow!("invalid build report filename: {}", path.display()))?,
    };
    println!(
        "{}: build {} for {}, engine {} ({})",
        product.display(),
        report.build_id,
        report.target,
        report.engine.version,
        report.engine.commit
    );
    let wrong = report.verify(&product);
    if wrong.is_empty() {
        println!("{} file(s) verified.", report.outputs.len());
        return Ok(());
    }
    for problem in &wrong {
        eprintln!("  {problem}");
    }
    bail!(
        "{} of {} file(s) failed verification",
        wrong.len(),
        report.outputs.len()
    );
}

fn player_profile(value: Option<std::ffi::OsString>) -> Result<PlayerProfile> {
    let value = value
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| anyhow!("--player-profile requires release or debug"))?;
    PlayerProfile::from_key(&value)
        .ok_or_else(|| anyhow!("invalid player profile {value:?}: expected release or debug"))
}
