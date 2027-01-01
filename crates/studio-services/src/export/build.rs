use asterune_build::licenses;
use asterune_core_types::materials::library::SHIPPED_FILE;

use super::*;

pub fn build(
    project: &StudioProject,
    request: &ExportRequest,
    prepared: Prepared,
) -> Result<ExportOutcome> {
    build_with_progress(project.project_id(), request, prepared, |_| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Cook,
    Pack,
    Target,
}

impl Step {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cook => "cook",
            Self::Pack => "pack",
            Self::Target => "target",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    pub target: Option<ExportTarget>,
    pub index: usize,
    pub total: usize,
}

pub(super) struct Shared {
    cooked: Option<cook::Cooked>,
    built_in_materials: Option<Vec<u8>>,
    key: Option<asterune_volume::Key>,
    packed: Option<Packed>,
}

pub(super) struct Packed {
    directory: PathBuf,
    files: Vec<PathBuf>,
    written: asterune_volume::Written,
}

impl Drop for Packed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub fn build_with_progress(
    project_id: &str,
    request: &ExportRequest,
    prepared: Prepared,
    mut progress: impl FnMut(Progress),
) -> Result<ExportOutcome> {
    let mut prepared = prepared;
    let mut templates = prepared.templates.clone();
    let native: Vec<ExportTarget> = request
        .targets
        .iter()
        .copied()
        .filter(|target| {
            templates.template(*target).is_some_and(|template| {
                template.source == TemplateSource::NativeBuild && template.is_usable_native()
            })
        })
        .collect();
    let mut codes = Vec::new();
    for target in &native {
        let (executable, code) = build_native(&prepared.project_root, request, *target)?;
        templates.set_native(*target, executable);
        codes.push(code);
    }
    if let Some(last) = codes.last().cloned() {
        for (target, code) in native.iter().zip(&codes) {
            if *code == last {
                continue;
            }
            let (executable, again) = build_native(&prepared.project_root, request, *target)?;
            if again != last {
                bail!(
                    "the {} executable was built from different code than the other targets",
                    target.key()
                );
            }
            templates.set_native(*target, executable);
        }
        prepared.manifest.code_id = Some(last);
    }
    let templates = &templates;
    let natives_refused = build_astra_natives(&mut prepared, request)?;
    let cancelled = || crate::tasks::current_cancelled();
    fs::create_dir_all(&request.directory).with_context(|| {
        tr!(
            "export.errors.failed_create_request",
            request = request.directory.display().to_string()
        )
    })?;
    let warnings: Vec<Finding> = prepared.preflight.warnings().cloned().collect();
    let mut outcome = ExportOutcome {
        name: prepared.name.clone(),
        warnings: warnings.clone(),
        ..ExportOutcome::default()
    };
    let mut targets = request.targets.clone();
    targets.sort();
    targets.dedup();
    let total = targets.len();
    let shared_step = |step| Progress {
        step,
        target: None,
        index: 0,
        total,
    };

    progress(shared_step(Step::Cook));
    let cooked = cook_library(request, &prepared)?;
    if cancelled() {
        bail!("{}", tr!("tasks.states.cancelled"));
    }
    let built_in_materials = built_in_materials::pack(&prepared.built_in_materials)?;
    let key = request
        .profile
        .needs_key()
        .then(|| keys::project_key(&prepared.project_root))
        .transpose()?;
    let packed = if makes_volume(request) {
        progress(shared_step(Step::Pack));
        Some(pack(
            request,
            &prepared,
            cooked.as_ref(),
            built_in_materials.as_deref(),
            key.as_ref(),
        )?)
    } else {
        None
    };
    let shared = Shared {
        cooked,
        built_in_materials,
        key,
        packed,
    };

    for (index, target) in targets.into_iter().enumerate() {
        if cancelled() {
            bail!("{}", tr!("tasks.states.cancelled"));
        }
        if let Some((_, reason)) = natives_refused
            .iter()
            .find(|(refused, _)| *refused == target)
        {
            outcome.skipped.push((target, reason.clone()));
            continue;
        }
        progress(Progress {
            step: Step::Target,
            target: Some(target),
            index,
            total,
        });
        let Some(template) = templates
            .template(target)
            .filter(|template| template.is_usable())
        else {
            outcome.skipped.push((target, templates.refusal(target)));
            continue;
        };
        let result = build_one(
            target, template, project_id, request, &prepared, &shared, &warnings,
        );
        match result {
            Ok((product, report)) => {
                outcome.written.push((target, product));
                outcome.reports.push((target, report));
            }
            Err(error) => outcome.skipped.push((target, format!("{error:#}"))),
        }
    }
    if outcome.written.is_empty() {
        let reasons: Vec<String> = outcome
            .skipped
            .iter()
            .map(|(target, reason)| format!("{}: {reason}", target.label()))
            .collect();
        bail!(
            "{}",
            tr!(
                "export.actions.export_produced_no_output_reasons",
                reasons = reasons.join("; ")
            )
        );
    }
    Ok(outcome)
}

fn in_volume(request: &ExportRequest, target: ExportTarget) -> bool {
    request.profile.product == Product::Client
        && (request.profile.layout == Layout::Volume || target == ExportTarget::Web)
}

fn makes_volume(request: &ExportRequest) -> bool {
    let mut targets = request.targets.iter();
    targets.any(|target| in_volume(request, *target))
}

fn cook_library(request: &ExportRequest, prepared: &Prepared) -> Result<Option<cook::Cooked>> {
    let Some(root) = prepared.assets.as_deref() else {
        return Ok(None);
    };
    let settings = request.profile.cook_settings();
    if settings == cook::CookSettings::none() && !makes_volume(request) {
        return Ok(None);
    }
    let files = cook::planned_files(root, &prepared.plan)?;
    let cache = prepared.project_root.join(".asterune").join("cook");
    Ok(Some(cook::cook(
        root,
        &files,
        &prepared.gpu_textures,
        settings,
        Some(&cache),
    )?))
}

fn pack(
    request: &ExportRequest,
    prepared: &Prepared,
    cooked: Option<&cook::Cooked>,
    built_in_materials: Option<&[u8]>,
    key: Option<&asterune_volume::Key>,
) -> Result<Packed> {
    use asterune_volume::{Packing, Target, WriteOptions, Writer};
    let directory = request
        .directory
        .join(format!(".{}.pack-{}", prepared.name, build_nonce()));
    fs::create_dir_all(&directory).with_context(|| {
        tr!(
            "export.errors.failed_create_request",
            request = directory.display().to_string()
        )
    })?;
    let mut packed = Packed {
        directory: directory.clone(),
        files: Vec::new(),
        written: asterune_volume::Written {
            volumes: Vec::new(),
            entries: Vec::new(),
            raw_bytes: 0,
            stored_bytes: 0,
            sealed: false,
            deduplicated: 0,
        },
    };
    let mut writer = Writer::new(WriteOptions {
        key: key.filter(|_| request.profile.sealed()).cloned(),
        level: match request.profile.configuration {
            Configuration::Shipping => 19,
            Configuration::Development => 9,
            Configuration::Debug => 3,
        },
        volume_limit: None,
    });
    let mut manifest = prepared.manifest.clone();
    manifest.build_id = Some(content_build_id(request, prepared));
    let ships_assets = cooked.is_some_and(|cooked| !cooked.files.is_empty());
    manifest.assets = ships_assets.then(|| ASSETS_DIRECTORY.to_owned());
    writer.add_bytes(
        MANIFEST_FILE,
        manifest.to_json().into_bytes(),
        Packing::Compress,
    )?;
    writer.add_bytes(
        prepared.game_file,
        prepared.game_bytes.clone(),
        Packing::Store,
    )?;
    if let Some(materials) = built_in_materials {
        writer.add_bytes(SHIPPED_FILE, materials.to_vec(), Packing::Compress)?;
    }
    if let Some(icon) = prepared.icon.as_ref() {
        writer.add_bytes(content::ICON_FILE, icon.png.clone(), Packing::Store)?;
    }
    for file in cooked
        .map(|cooked| cooked.files.as_slice())
        .unwrap_or_default()
    {
        let path = format!("{ASSETS_DIRECTORY}/{}", file.path);
        match &file.source {
            cook::CookedSource::File(at) => writer.add_file(&path, at.clone(), file.packing)?,
            cook::CookedSource::Bytes(bytes) => {
                writer.add_bytes(&path, bytes.to_vec(), file.packing)?
            }
        }
    }
    let first = directory.join(format!("{}.{}", prepared.name, asterune_volume::EXTENSION));
    let written = writer
        .write(&Target::File(first))
        .map_err(|error| anyhow::anyhow!("failed to write game volume: {error}"))?;
    packed.files = written.volumes.clone();
    packed.written = written;
    Ok(packed)
}

fn content_build_id(request: &ExportRequest, prepared: &Prepared) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update("asterune-content-1")
        .chain_update(&request.profile.id)
        .chain_update(request.profile.configuration.key())
        .chain_update(sha256_hex(&prepared.game_bytes))
        .chain_update(&prepared.plan.sha256)
        .chain_update(prepared.application.version.as_deref().unwrap_or(""))
        .finalize();
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn breakdown(written: &asterune_volume::Written) -> std::collections::BTreeMap<String, u64> {
    let mut out = std::collections::BTreeMap::new();
    for entry in &written.entries {
        let kind = match entry.path.split_once('/') {
            Some((ASSETS_DIRECTORY, rest)) => {
                let extension = rest
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase());
                match extension
                    .as_deref()
                    .and_then(asterune_core_types::assets::AssetKind::for_extension)
                {
                    Some(asterune_core_types::assets::AssetKind::Image) => "textures",
                    Some(asterune_core_types::assets::AssetKind::Audio) => "audio",
                    Some(asterune_core_types::assets::AssetKind::Video) => "video",
                    _ if rest.ends_with(asterune_core_types::assets::COOKED_MATERIAL_FILE) => {
                        "materials"
                    }
                    _ => "other",
                }
            }
            _ if entry.path == SHIPPED_FILE => "materials",
            _ if entry.path == GAME_FILE
                || entry.path == PLACE_FILE
                || entry.path == SERVER_GAME_FILE =>
            {
                "game"
            }
            _ => "other",
        };
        *out.entry(kind.to_owned()).or_insert(0) += entry.stored;
    }
    out
}

pub(super) fn build_one(
    target: ExportTarget,
    template: &Template,
    project_id: &str,
    request: &ExportRequest,
    prepared: &Prepared,
    shared: &Shared,
    warnings: &[Finding],
) -> Result<(PathBuf, report::BuildReport)> {
    let engine = report::EngineStamp::here();
    let application = report::ApplicationStamp::of(&prepared.application, &prepared.manifest.name);
    let build_id = report::build_id(&report::BuildInputs {
        project_id,
        target,
        profile: &request.profile,
        engine: &engine,
        template_sha256: &template.descriptor.sha256,
        game_sha256: &sha256_hex(&prepared.game_bytes),
        assets_sha256: &prepared.plan.sha256,
        icon_sha256: &prepared
            .icon
            .as_ref()
            .map(content::Icon::sha256)
            .unwrap_or_default(),
        application: &application,
        start_place: prepared.manifest.start_place.as_deref(),
    });
    let mut manifest = prepared.manifest.clone();
    manifest.build_id = Some(build_id.clone());

    let signing = request
        .signing
        .as_ref()
        .filter(|entry| !entry.steps.is_empty());
    let (product, signed) = build_target(
        target,
        template,
        &request.directory,
        &prepared.name,
        &manifest,
        prepared.game_file,
        &prepared.game_bytes,
        prepared.assets.as_deref(),
        &prepared.application,
        prepared,
        request,
        shared,
        signing,
        &build_id,
    )?;

    let mut packages = Vec::new();
    for format in &request.profile.package {
        packages.push(archive::package(&product, *format).with_context(|| {
            tr!(
                "export.errors.failed_package_completed_target_build",
                target = target.label()
            )
        })?);
    }

    let mut protection = prepared.protection.clone();
    if let Some(key) = shared.key.as_ref().filter(|_| request.profile.sealed()) {
        protection.sealed_with = Some(key.fingerprint());
    }
    let volume = shared.packed.as_ref().map(|packed| {
        let embedded = request.profile.embeds(target);
        let root = product_root(target, request.profile.product, &product);
        let (_, resources, _) = product_layout(target, Product::Client, root, &prepared.name);
        let first = if embedded {
            binary_path(target, Product::Client, &product, &prepared.name)
        } else {
            resources.join(volume_file_name(&prepared.name))
        };
        report::VolumeStamp {
            file: report::relative_slashed(root, &first),
            embedded,
            volumes: packed.files.len(),
            entries: packed.written.entries.len(),
            raw_bytes: packed.written.raw_bytes,
            stored_bytes: packed.written.stored_bytes,
            sealed: packed.written.sealed,
            deduplicated: packed.written.deduplicated,
            breakdown: breakdown(&packed.written),
        }
    });

    let report = report::BuildReport {
        format_version: report::FORMAT_VERSION,
        build_id,
        built_at: report::timestamp(),
        target: target.key().to_owned(),
        engine,
        project: report::ProjectStamp {
            id: project_id.to_owned(),
            name: prepared.manifest.name.clone(),
            start_place: prepared.manifest.start_place.clone(),
            places: prepared
                .places
                .iter()
                .filter(|key| !key.is_empty())
                .cloned()
                .collect(),
        },
        profile: report::ProfileStamp::of(&request.profile),
        application,
        formats: report::FormatStamp::here(),
        template: report::TemplateStamp::of(template),
        content: report::ContentStamp {
            game_file: prepared.game_file.to_owned(),
            game_bytes: prepared.game_bytes.len() as u64,
            game_sha256: sha256_hex(&prepared.game_bytes),
            assets: prepared.has_library.then(|| report::AssetStamp {
                cooking: prepared.plan.cooking,
                partition: prepared.plan.partition,
                included: prepared.plan.count,
                sha256: prepared.plan.sha256.clone(),
                excluded: prepared.plan.excluded.clone(),
            }),
            icon: prepared
                .icon_path
                .as_ref()
                .map(|path| path.display().to_string()),
            volume,
            protection,
            cooking: shared.cooked.as_ref().map(|cooked| cooked.stamp.clone()),
        },
        signing: signed,
        packages,
        outputs: report::output_files(product_root(target, request.profile.product, &product))?,
        warnings: warnings.to_vec(),
    };
    let path = report::report_path(
        &request.directory,
        &prepared.name,
        target,
        request.profile.product,
    );
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).with_context(|| {
            tr!(
                "export.errors.failed_create_request",
                request = folder.display().to_string()
            )
        })?;
    }
    fs::write(&path, format!("{}\n", report.to_json())).with_context(|| {
        tr!(
            "export.errors.failed_write_path",
            path = path.display().to_string()
        )
    })?;
    copy_symbols(template, &request.directory, &prepared.name, target);
    Ok((product, report))
}

fn copy_symbols(template: &Template, directory: &Path, name: &str, target: ExportTarget) {
    let Some(folder) = template
        .player
        .parent()
        .map(|folder| folder.join("symbols"))
    else {
        return;
    };
    if !asterune_platform::fs::is_dir(&folder) {
        return;
    }
    let into = directory
        .join(report::BUILD_INFO)
        .join("symbols")
        .join(format!("{name}-{}", target.key()));
    let _ = fs::remove_dir_all(&into);
    if let Err(error) = copy_dir(&folder, &into) {
        tracing::warn!("Failed to copy player debug symbols: {error:#}");
    }
}

pub(super) fn volume_file_name(name: &str) -> String {
    format!("{name}.{}", asterune_volume::EXTENSION)
}

pub(super) fn binary_path(
    target: ExportTarget,
    kind: Product,
    product: &Path,
    name: &str,
) -> PathBuf {
    match (kind, target.os()) {
        (Product::Client, TargetOs::MacOs) => product.join("Contents").join("MacOS").join(name),
        (_, TargetOs::Windows) => product.join(format!("{name}.exe")),
        (_, TargetOs::Web) => web::packed_player(product),
        (_, _) => product.join(name),
    }
}

pub(super) fn product_root(target: ExportTarget, kind: Product, product: &Path) -> &Path {
    match (kind, target.os()) {
        (Product::Client, TargetOs::MacOs) => product.parent().unwrap_or(product),
        _ => product,
    }
}

pub(super) fn build_target(
    target: ExportTarget,
    template: &Template,
    into: &Path,
    name: &str,
    manifest: &PlayerManifest,
    game_file: &str,
    game_bytes: &[u8],
    assets: Option<&Path>,
    application: &ApplicationSettings,
    prepared: &Prepared,
    request: &ExportRequest,
    shared: &Shared,
    signing: Option<&profiles::SigningEntry>,
    build_id: &str,
) -> Result<(PathBuf, Vec<report::SigningStamp>)> {
    let final_name = match prepared.product {
        Product::Client => format!("{name}-{}", target.key()),
        Product::DedicatedServer => format!("{name}-{}-server", target.key()),
    };
    let product = into.join(&final_name);
    let nonce = build_nonce();
    let staging = into.join(format!(".{final_name}.staging-{nonce}"));
    let backup = into.join(format!(".{final_name}.backup-{nonce}"));
    let _ = fs::remove_dir_all(&staging);
    recover_interrupted_promotion(into, &final_name, &product);

    let built = (|| -> Result<(PathBuf, Vec<report::SigningStamp>)> {
        let (inner, patched) = write_target(
            target,
            &template.player,
            &staging,
            name,
            manifest,
            game_file,
            game_bytes,
            assets,
            application,
            prepared,
            request,
            shared,
        )?;
        match in_volume(request, target) {
            true => validate_volume_product(
                target,
                &inner,
                name,
                game_file,
                request.profile.embeds(target),
                shared.key.as_ref(),
            )?,
            false => validate_product(
                target,
                prepared.product,
                &inner,
                name,
                game_file,
                assets.is_some()
                    && !shared
                        .cooked
                        .as_ref()
                        .is_some_and(|cooked| cooked.files.is_empty()),
            )?,
        }
        let mut ad_hoc = Vec::new();
        if patched && target.os() == TargetOs::MacOs && signing.is_none() {
            let started = asterune_platform::time::Instant::now();
            let (status, command, output) = match platform::macos_ad_hoc(&inner)? {
                platform::AdHoc::Signed(tool) => {
                    (report::SigningStatus::Signed, tool, String::new())
                }
                platform::AdHoc::Unsigned => (
                    report::SigningStatus::Skipped,
                    "codesign",
                    tr!("export.messages.macos_left_unsigned"),
                ),
            };
            ad_hoc.push(report::SigningStamp {
                step: "ad-hoc signature".to_owned(),
                command: command.to_owned(),
                arguments: vec!["--sign".to_owned(), "-".to_owned()],
                status,
                exit_code: None,
                seconds: started.elapsed().as_secs_f64(),
                output,
            });
        }
        let stamps = match signing {
            None => ad_hoc,
            Some(entry) => {
                let artifact = signing_artifact(target, prepared.product, &inner, name);
                let stamps = signing::run(
                    entry,
                    &signing::Subject {
                        artifact: &artifact,
                        product: &staging,
                        name,
                        target,
                        version: application.version.as_deref().unwrap_or("1.0.0"),
                        application_id: application.id.as_deref().unwrap_or_default(),
                        build_id,
                    },
                );
                if let Some(failure) = signing::failed(&stamps) {
                    bail!("{failure}");
                }
                stamps
            }
        };
        Ok((inner, stamps))
    })();
    let (built, signed) = match built {
        Ok(built) => built,
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    let relative = built
        .strip_prefix(&staging)
        .expect("the product is assembled inside the staging directory")
        .to_path_buf();

    let had_product = asterune_platform::fs::exists(&product);
    if had_product {
        fs::rename(&product, &backup).with_context(|| {
            format!(
                "{} export succeeded, but failed to move previous output at {} aside; \
                 previous output is unchanged and new build remains at {}",
                target.label(),
                product.display(),
                staging.display()
            )
        })?;
    }
    if let Err(error) = fs::rename(&staging, &product) {
        if had_product && fs::rename(&backup, &product).is_err() {
            return Err(anyhow::Error::new(error).context(format!(
                "failed to promote {} export and failed to restore previous output; \
                 backup is at {} and new build is at {}",
                target.label(),
                backup.display(),
                staging.display()
            )));
        }
        return Err(anyhow::Error::new(error).context(tr!(
            "export.errors.failed_promote_target_export_product_previous_export",
            target = target.label(),
            product = product.display().to_string()
        )));
    }
    if had_product {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok((product.join(relative), signed))
}

pub(super) fn signing_artifact(
    target: ExportTarget,
    kind: Product,
    product: &Path,
    name: &str,
) -> PathBuf {
    match (kind, target.os()) {
        (Product::Client, TargetOs::MacOs) => product.to_path_buf(),
        (_, TargetOs::Windows) => product.join(format!("{name}.exe")),
        (_, TargetOs::Web) => web::packed_player(product),
        (_, _) => product.join(name),
    }
}

pub(super) fn recover_interrupted_promotion(into: &Path, final_name: &str, product: &Path) {
    if asterune_platform::fs::exists(product) {
        return;
    }
    let prefix = format!(".{final_name}.backup-");
    let Ok(entries) = fs::read_dir(into) else {
        return;
    };
    let mut abandoned: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            asterune_platform::fs::is_dir(path)
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(&prefix))
        })
        .collect();
    abandoned.sort();
    let Some(newest) = abandoned.pop() else {
        return;
    };
    if fs::rename(&newest, product).is_ok() {
        tracing::warn!(
            "Previous export of {} stopped while replacing the build. Restored the previous build at {}",
            final_name,
            product.display()
        );
        for stale in abandoned {
            let _ = fs::remove_dir_all(stale);
        }
    }
}

pub(super) fn build_nonce() -> String {
    let now = asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("{}-{now:x}", asterune_platform::process_id())
}

pub const SERVER_GAME_FILE: &str = "game.server.astg";

pub(super) fn product_layout(
    target: ExportTarget,
    product: Product,
    directory: &Path,
    name: &str,
) -> (PathBuf, PathBuf, PathBuf) {
    match (product, target.os()) {
        (Product::Client, TargetOs::MacOs) => {
            let app = directory.join(format!("{name}.app"));
            let contents = app.join("Contents");
            (contents.join("MacOS"), contents.join("Resources"), app)
        }
        _ => (
            directory.to_path_buf(),
            directory.to_path_buf(),
            directory.to_path_buf(),
        ),
    }
}

pub(super) fn validate_product(
    target: ExportTarget,
    kind: Product,
    product: &Path,
    name: &str,
    game_file: &str,
    expect_assets: bool,
) -> Result<()> {
    let (binary, resources) = match (kind, target.os()) {
        (Product::Client, TargetOs::MacOs) => {
            let contents = product.join("Contents");
            (
                contents.join("MacOS").join(name),
                contents.join("Resources"),
            )
        }
        (_, TargetOs::Windows) => (product.join(format!("{name}.exe")), product.to_path_buf()),
        (_, _) => (product.join(name), product.to_path_buf()),
    };
    let inside = |path: &Path| {
        path.strip_prefix(product)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    let sized = |path: &Path| -> Result<u64> {
        let meta = fs::metadata(path).with_context(|| {
            tr!(
                "export.actions.build_output_missing_path",
                path = inside(path)
            )
        })?;
        if meta.len() == 0 {
            bail!(
                "{}",
                tr!(
                    "export.messages.empty_file_written_path",
                    path = inside(path)
                )
            );
        }
        Ok(meta.len())
    };
    sized(&binary)?;
    sized(&resources.join(game_file))?;
    if kind == Product::Client {
        let manifest_path = resources.join(MANIFEST_FILE);
        let written = PlayerManifest::read(&manifest_path).with_context(|| {
            tr!(
                "export.errors.invalid_player_manifest_target_build",
                target = target.label()
            )
        })?;
        if written.game != game_file {
            bail!(
                "{}",
                tr!(
                    "export.messages.game_manifest_mismatch_manifest_path_references_game",
                    manifest_path = inside(&manifest_path),
                    game = format!("{:?}", written.game),
                    game_file = game_file
                )
            );
        }
        if target.os() == TargetOs::MacOs
            && !asterune_platform::fs::is_file(product.join("Contents").join("Info.plist"))
        {
            bail!("macOS build is missing Info.plist");
        }
    } else {
        let profiles = resources.join(PROFILES_FILE);
        asterune_server_core::profiles::read(&resources).with_context(|| {
            tr!(
                "export.errors.invalid_server_profiles_target_server_build",
                target = target.label()
            )
        })?;
        sized(&profiles)?;
    }
    if expect_assets && !asterune_platform::fs::is_dir(resources.join(ASSETS_DIRECTORY)) {
        bail!(
            "{}",
            tr!(
                "export.messages.project_assets_not_copied_target_build",
                target = target.label()
            )
        );
    }
    Ok(())
}

pub const REDIST_DIRECTORY: &str = "redist";

fn copy_redistributables(project: &Path, target: ExportTarget, binary_dir: &Path) -> Result<()> {
    let from = project.join(REDIST_DIRECTORY).join(target.key());
    if !asterune_platform::fs::is_dir(&from) {
        return Ok(());
    }
    let mut pending = vec![(from, binary_dir.to_path_buf())];
    while let Some((from, to)) = pending.pop() {
        fs::create_dir_all(&to).with_context(|| to.display().to_string())?;
        for entry in fs::read_dir(&from).with_context(|| from.display().to_string())? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                pending.push((path, to.join(entry.file_name())));
            } else {
                fs::copy(&path, to.join(entry.file_name()))
                    .with_context(|| path.display().to_string())?;
            }
        }
    }
    Ok(())
}

/// Direct3D's built-in compiler rejects some engine shaders, and is what runs without this file.
pub(super) const SHADER_COMPILER: &str = "dxcompiler.dll";

fn copy_shader_compiler(template: &Path, into: &Path) -> Result<()> {
    let studio = std::env::current_exe().unwrap_or_default();
    let found = [template, &studio]
        .map(|program| program.with_file_name(SHADER_COMPILER))
        .into_iter()
        .find(|file| asterune_platform::fs::is_file(file));
    match found {
        Some(from) => fs::copy(&from, into.join(SHADER_COMPILER))
            .map(|_| ())
            .with_context(|| from.display().to_string()),
        None => {
            tracing::warn!(
                "{SHADER_COMPILER} is missing; the exported game cannot start on PCs without Vulkan"
            );
            Ok(())
        }
    }
}

pub(super) fn licenses_of(program: &Path) -> PathBuf {
    program.with_file_name(licenses::FILE)
}

fn module_licenses(library: &Path) -> PathBuf {
    library.with_extension("licenses.txt")
}

fn write_licenses(template: &Path, into: &Path) -> Result<()> {
    let to = into.join(licenses::FILE);
    let from = licenses_of(template);
    if asterune_platform::fs::is_file(&from) {
        fs::copy(&from, &to).map(|_| ())
    } else {
        fs::write(&to, licenses::engine_only())
    }
    .with_context(|| to.display().to_string())
}

pub(super) fn write_target(
    target: ExportTarget,
    template: &Path,
    directory: &Path,
    name: &str,
    manifest: &PlayerManifest,
    game_file: &str,
    game_bytes: &[u8],
    assets: Option<&Path>,
    application: &ApplicationSettings,
    prepared: &Prepared,
    request: &ExportRequest,
    shared: &Shared,
) -> Result<(PathBuf, bool)> {
    let (binary_dir, resources_dir, product) =
        product_layout(target, prepared.product, directory, name);
    fs::create_dir_all(&binary_dir).with_context(|| {
        tr!(
            "export.errors.failed_create_binary_dir",
            binary_dir = binary_dir.display().to_string()
        )
    })?;
    fs::create_dir_all(&resources_dir).with_context(|| {
        tr!(
            "export.errors.failed_create_resources_dir",
            resources_dir = resources_dir.display().to_string()
        )
    })?;

    write_licenses(template, &resources_dir)?;
    if prepared.product == Product::Client && target.os() == TargetOs::Windows {
        copy_shader_compiler(template, &binary_dir)?;
    }

    let binary = binary_dir.join(match target.os() {
        TargetOs::Windows => format!("{name}.exe"),
        TargetOs::MacOs | TargetOs::Linux | TargetOs::Web => name.to_owned(),
    });
    let copy_failed = || {
        tr!(
            "export.errors.failed_copy_target_prepared_template",
            target = target.label(),
            prepared = prepared.product.label().to_ascii_lowercase(),
            template = template.display().to_string()
        )
    };
    let mut program = fs::read(template).with_context(copy_failed)?;
    let mut patched = false;
    if prepared.product == Product::Client
        && target.os() == TargetOs::Windows
        && editpe::Image::parse(program.as_slice()).is_ok()
    {
        program = platform::windows_resources(
            &program,
            prepared.icon.as_ref(),
            application,
            &manifest.name,
            name,
        )?;
        patched = true;
    }
    if request.profile.needs_key() {
        let key = shared
            .key
            .as_ref()
            .expect("a build that needs the key has made it");
        let flags = if request.profile.locks_player() {
            asterune_volume::keyslot::FLAG_LOCKED
        } else {
            0
        };
        asterune_volume::keyslot::patch(&mut program, key, flags).map_err(|error| {
            anyhow::anyhow!("{} ({}): {error}", target.label(), template.display())
        })?;
        patched = true;
    }
    if target == ExportTarget::Web {
        let packed = shared.packed.as_ref().expect("a page's game is packed");
        web::Site {
            title: &manifest.name,
            icon: prepared.icon.as_ref(),
            program: &program,
            template: template.parent().expect("a file in a folder"),
            volumes: &packed.files,
        }
        .write(directory)?;
        return Ok((product, false));
    }
    fs::write(&binary, &program).with_context(copy_failed)?;
    drop(program);
    if prepared.product == Product::DedicatedServer && target.os() == TargetOs::Linux {
        write_docker_files(directory, name)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if matches!(target.os(), TargetOs::MacOs | TargetOs::Linux) {
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).with_context(|| {
                tr!(
                    "export.errors.failed_make_binary_executable",
                    binary = binary.display().to_string()
                )
            })?;
        }
    }

    let packed = shared.packed.as_ref();
    match packed.filter(|_| in_volume(request, target)) {
        Some(packed) => {
            let embedded = request.profile.embeds(target);
            let beside = if embedded {
                &binary_dir
            } else {
                &resources_dir
            };
            for (index, file) in packed.files.iter().enumerate() {
                if index == 0 && embedded {
                    append(file, &binary)?;
                    continue;
                }
                let first = if embedded {
                    binary.clone()
                } else {
                    beside.join(volume_file_name(name))
                };
                let at = asterune_volume::volume_path(&first, index as u16);
                link_or_copy(file, &at)?;
            }
        }
        None => write_loose(
            target,
            &resources_dir,
            manifest,
            game_file,
            game_bytes,
            assets,
            prepared,
            shared,
        )?,
    }
    if let Some(natives) = prepared.natives.get(&target) {
        let folder = resources_dir.join(asterune_core_types::natives::DIRECTORY);
        fs::create_dir_all(&folder).with_context(|| folder.display().to_string())?;
        for module in natives {
            let file = module.library.file_name().expect("a library is a file");
            fs::copy(&module.library, folder.join(file)).with_context(|| {
                format!(
                    "native module '{}': {}",
                    module.name,
                    module.library.display()
                )
            })?;
            let notices = module_licenses(&module.library);
            fs::copy(&notices, module_licenses(&folder.join(file)))
                .with_context(|| notices.display().to_string())?;
        }
        if prepared.product == Product::DedicatedServer {
            let mine: Vec<_> = manifest
                .natives
                .iter()
                .filter(|native| native.platform == target.key())
                .cloned()
                .collect();
            let list = resources_dir.join(asterune_core_types::natives::LIST_FILE);
            asterune_core_types::natives::write_list(&list, &mine)
                .with_context(|| list.display().to_string())?;
        }
    }
    if prepared.product == Product::Client {
        copy_redistributables(&prepared.project_root, target, &binary_dir)?;
    }
    if target.os() == TargetOs::MacOs && prepared.product == Product::Client {
        let contents = product.join("Contents");
        let icns = match prepared.icon.as_ref() {
            Some(icon) => {
                fs::write(resources_dir.join(content::ICNS_FILE), icon.to_icns()?)?;
                Some(content::ICNS_FILE)
            }
            None => None,
        };
        fs::write(
            contents.join("Info.plist"),
            info_plist(name, &manifest.name, application, icns),
        )?;
        fs::write(contents.join("PkgInfo"), b"APPL????")?;
    }
    Ok((product, patched))
}

fn write_loose(
    target: ExportTarget,
    resources_dir: &Path,
    manifest: &PlayerManifest,
    game_file: &str,
    game_bytes: &[u8],
    assets: Option<&Path>,
    prepared: &Prepared,
    shared: &Shared,
) -> Result<()> {
    let _ = target;
    fs::write(resources_dir.join(game_file), game_bytes).with_context(|| {
        tr!(
            "export.errors.failed_write_game_resources_dir",
            resources_dir = resources_dir.display().to_string()
        )
    })?;
    match prepared.product {
        Product::Client => {
            fs::write(resources_dir.join(MANIFEST_FILE), manifest.to_json()).with_context(
                || {
                    tr!(
                        "export.errors.failed_write_manifest_file_resources_dir",
                        MANIFEST_FILE = MANIFEST_FILE,
                        resources_dir = resources_dir.display().to_string()
                    )
                },
            )?;
        }
        Product::DedicatedServer => {
            let profiles = prepared
                .server_profiles
                .as_ref()
                .expect("a server build reads the project's profiles in `prepare`");
            let json = serde_json::to_string_pretty(profiles).expect("the profiles are plain JSON");
            let path = resources_dir.join(PROFILES_FILE);
            fs::write(&path, format!("{json}\n")).with_context(|| {
                tr!(
                    "export.errors.failed_write_path",
                    path = path.display().to_string()
                )
            })?;
        }
    }
    if let Some(assets) = assets {
        let destination = resources_dir.join(ASSETS_DIRECTORY);
        let copied = match &shared.cooked {
            Some(cooked) => write_cooked(cooked, &destination),
            None => content::copy(assets, &destination, &prepared.plan),
        };
        copied.with_context(|| {
            tr!(
                "export.errors.failed_copy_project_s_assets_assets",
                assets = assets.display().to_string()
            )
        })?;
    }
    if let Some(materials) = &shared.built_in_materials {
        let path = resources_dir.join(SHIPPED_FILE);
        fs::create_dir_all(path.parent().expect("a file in a folder"))
            .and_then(|()| fs::write(&path, materials))
            .with_context(|| {
                tr!(
                    "export.errors.failed_write_path",
                    path = path.display().to_string()
                )
            })?;
    }
    if let Some(icon) = prepared.icon.as_ref() {
        fs::write(resources_dir.join(content::ICON_FILE), &icon.png).with_context(|| {
            tr!(
                "export.errors.failed_write_icon_resources_dir",
                resources_dir = resources_dir.display().to_string()
            )
        })?;
    }
    Ok(())
}

fn write_docker_files(directory: &Path, name: &str) -> Result<()> {
    let port = DEFAULT_SERVER_PORT;
    let status = DEFAULT_STATUS_PORT;
    let dockerfile = DOCKERFILE
        .replace("{name}", name)
        .replace("{image}", &docker_name(name))
        .replace("{port}", &port.to_string())
        .replace("{status}", &status.to_string());
    let ignore = "Dockerfile\n.dockerignore\n*.log\nlogs/\n";
    for (file, text) in [
        ("Dockerfile", dockerfile.as_str()),
        (".dockerignore", ignore),
    ] {
        let path = directory.join(file);
        fs::write(&path, text).with_context(|| {
            tr!(
                "export.errors.failed_write_path",
                path = path.display().to_string()
            )
        })?;
    }
    Ok(())
}

const DOCKERFILE: &str = r#"# The dedicated server of {name}, as Asterune exported it.
#
#   docker build -t {image} .
#   docker run -p {port}:{port}/udp -p {status}:{status} {image}
#
# Build and pin your own image from this folder, and export again for a new
# server: it has to match the game's clients.
FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --create-home --home-dir /srv/game --shell /usr/sbin/nologin game
WORKDIR /srv/game
COPY --chown=game:game . .
USER game
ENV ASTERUNE_SERVER_LISTEN=0.0.0.0:{port} \
    ASTERUNE_SERVER_STATUS=0.0.0.0:{status}
EXPOSE {port}/udp {status}/tcp
HEALTHCHECK --interval=10s --timeout=3s --start-period=30s \
  CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/{status} && printf 'GET /ready HTTP/1.0\\r\\n\\r\\n' >&3 && head -n1 <&3 | grep -q ' 200 '"]
ENTRYPOINT ["./{name}"]
"#;

pub const DEFAULT_SERVER_PORT: u16 = 27015;
pub const DEFAULT_STATUS_PORT: u16 = 8080;

fn docker_name(name: &str) -> String {
    let mut slug = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    format!("{}-server", slug.trim_end_matches('-'))
}

fn write_cooked(cooked: &cook::Cooked, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for file in &cooked.files {
        let to = file
            .path
            .split('/')
            .fold(destination.to_path_buf(), |at, part| at.join(part));
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        match &file.source {
            cook::CookedSource::File(from) => {
                fs::copy(from, &to).with_context(|| {
                    tr!(
                        "export.errors.failed_copy",
                        from = from.display().to_string()
                    )
                })?;
            }
            cook::CookedSource::Bytes(bytes) => fs::write(&to, bytes)?,
        }
    }
    Ok(())
}

fn append(volume: &Path, binary: &Path) -> Result<()> {
    let mut from = fs::File::open(volume)?;
    let mut to = fs::OpenOptions::new().append(true).open(binary)?;
    std::io::copy(&mut from, &mut to)
        .with_context(|| format!("failed to embed game volume in {}", binary.display()))?;
    to.sync_all()?;
    Ok(())
}

pub(super) fn link_or_copy(from: &Path, to: &Path) -> Result<()> {
    if fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to).map(|_| ()).with_context(|| {
        tr!(
            "export.errors.failed_copy",
            from = from.display().to_string()
        )
    })
}

pub(super) fn validate_volume_product(
    target: ExportTarget,
    product: &Path,
    name: &str,
    game_file: &str,
    embedded: bool,
    key: Option<&asterune_volume::Key>,
) -> Result<()> {
    let binary = binary_path(target, Product::Client, product, name);
    let meta = fs::metadata(&binary).with_context(|| {
        tr!(
            "export.actions.build_output_missing_path",
            path = binary.display().to_string()
        )
    })?;
    anyhow::ensure!(
        meta.len() > 0,
        "{}",
        tr!(
            "export.messages.empty_file_written_path",
            path = binary.display().to_string()
        )
    );
    let first = if embedded {
        binary
    } else if target == ExportTarget::Web {
        product.join(web::VOLUME)
    } else {
        let resources = match target.os() {
            TargetOs::MacOs => product.join("Contents").join("Resources"),
            _ => product.to_path_buf(),
        };
        resources.join(volume_file_name(name))
    };
    let volume = asterune_volume::Volume::open(&first, key).map_err(|error| {
        anyhow::anyhow!("failed to open {} build volume: {error}", target.label())
    })?;
    for needed in [MANIFEST_FILE, game_file] {
        anyhow::ensure!(
            volume.contains(needed),
            "{} build volume is missing {needed}",
            target.label()
        );
    }
    if target.os() == TargetOs::MacOs
        && !asterune_platform::fs::is_file(product.join("Contents").join("Info.plist"))
    {
        bail!("macOS build is missing Info.plist");
    }
    Ok(())
}

pub(super) fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    use asterune_fs::tree::{Kind, Walk};
    for entry in Walk::new(from) {
        let entry = entry?;
        let target = to.join(entry.relative());
        match entry.kind() {
            Kind::Symlink => {
                let message = if entry.relative().as_os_str().is_empty() {
                    tr!(
                        "export.errors.cannot_export_symlink",
                        from = from.display().to_string()
                    )
                } else {
                    tr!(
                        "export.errors.cannot_export_symlink_entry",
                        entry = entry.path().display().to_string()
                    )
                };
                bail!("{message}");
            }
            Kind::Directory => fs::create_dir_all(target)?,
            Kind::File => {
                fs::copy(entry.path(), target)?;
            }
            Kind::Other => {}
        }
    }
    Ok(())
}

pub(super) fn info_plist(
    executable: &str,
    display_name: &str,
    application: &ApplicationSettings,
    icon_file: Option<&str>,
) -> String {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let identifier = application
        .id
        .clone()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| player::derived_application_id(display_name));
    let mut identifier: String = identifier
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    while identifier.contains("--") {
        identifier = identifier.replace("--", "-");
    }
    let identifier = identifier.trim_matches(['-', '.']);
    let identifier = if identifier.is_empty() {
        "game.unnamed"
    } else {
        identifier
    };
    let version = application
        .version
        .clone()
        .filter(|version| !version.trim().is_empty())
        .unwrap_or_else(|| "1.0.0".to_owned());
    let copyright = application
        .vendor
        .as_deref()
        .filter(|vendor| !vendor.trim().is_empty())
        .map(|vendor| {
            format!(
                "\t<key>NSHumanReadableCopyright</key>\n\t<string>{}</string>\n",
                escape(vendor)
            )
        })
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>{display}</string>
	<key>CFBundleExecutable</key>
	<string>{executable}</string>
{icon}	<key>CFBundleIdentifier</key>
	<string>{identifier}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{display}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>{version}</string>
	<key>CFBundleVersion</key>
	<string>{version}</string>
{copyright}
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSSupportsAutomaticGraphicsSwitching</key>
	<true/>
</dict>
</plist>
"#,
        display = escape(display_name),
        executable = escape(executable),
        version = escape(&version),
        icon = icon_file
            .map(|file| format!("\t<key>CFBundleIconFile</key>\n\t<string>{file}</string>\n"))
            .unwrap_or_default(),
    )
}

pub fn native_diagnostics() -> &'static std::sync::Mutex<Vec<asterune_build::native::Diagnostic>> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<Vec<asterune_build::native::Diagnostic>>> =
        std::sync::OnceLock::new();
    LAST.get_or_init(Default::default)
}

fn build_native(
    root: &Path,
    request: &ExportRequest,
    target: ExportTarget,
) -> Result<(PathBuf, String)> {
    use asterune_build::native::{
        BuildEvent, BuildOptions, NativeProject, Profile, Role, Sdk, build,
    };
    if !crate::code::trust::trusted(root) {
        bail!("{}", tr!("playtest.errors.rust_code_not_trusted"));
    }
    let manifest = crate::project::application::checked(root)?;
    let project = NativeProject::new(root, manifest.runtime)?;
    let role = match (request.profile.product, request.profile.network) {
        (Product::DedicatedServer, _) => Role::Server,
        (Product::Client, profiles::Network::OnlineClient) => Role::Client,
        (Product::Client, profiles::Network::Standalone) => Role::Offline,
    };
    let sdk = Sdk::locate()?;
    let profile = match request.profile.player {
        PlayerProfile::Debug => Profile::Dev,
        PlayerProfile::Release => Profile::Shipping,
    };
    tracing::info!(
        "Building the game's {} executable ({})",
        role.id(),
        profile.cargo()
    );
    let ctx = crate::tasks::current_context().unwrap_or_else(crate::tasks::TaskContext::detached);
    let part = ctx.part(0.0, 0.5);
    part.stage(tr!("export.stages.building_rust", role = role.id()));
    let diagnostics = native_diagnostics();
    diagnostics.lock().map(|mut list| list.clear()).ok();
    let built = build(
        &project,
        &sdk,
        role,
        &BuildOptions {
            profile,
            status: asterune_build::native::CargoStatus::Events,
            cancel: Some(ctx.cancel().flag()),
            background: true,
            target: asterune_build::native::desktop::Desktop::parse(target.key()),
            ..BuildOptions::default()
        },
        |event| match event {
            BuildEvent::Diagnostic(diagnostic) => {
                if diagnostic.level == asterune_build::native::Level::Error {
                    tracing::error!("{}", diagnostic.headline());
                    part.log(diagnostic.headline());
                }
                if let Ok(mut list) = diagnostics.lock() {
                    list.push(diagnostic.clone());
                }
            }
            BuildEvent::Status(line) => part.log(line.to_owned()),
            BuildEvent::Progress {
                done,
                total,
                current,
                ..
            } => {
                part.steps(done, total);
                part.stage(tr!(
                    "export.stages.compiling_rust",
                    crates = current.to_owned()
                ));
            }
        },
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    let code = asterune_build::native::embedded_code_id(&project, role)
        .ok_or_else(|| anyhow::anyhow!("missing embedded code ID for {} root", role.id()))?;
    let desktop = asterune_build::native::desktop::Desktop::parse(target.key())
        .ok_or_else(|| anyhow::anyhow!("{} is not a desktop target", target.key()))?;
    let notices = licenses::collect(&licenses::Program {
        directory: &project.root_dir(role),
        triple: desktop.triple(),
        features: None,
        config: None,
    })
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    let file = licenses_of(&built.executable);
    fs::write(&file, notices.text).with_context(|| file.display().to_string())?;
    Ok((built.executable, code))
}

fn build_astra_natives(
    prepared: &mut Prepared,
    request: &ExportRequest,
) -> Result<Vec<(ExportTarget, String)>> {
    use asterune_build::native::desktop::Desktop;
    use asterune_build::native::{
        BuildEvent, BuildOptions, CargoStatus, Level, Sdk, astra_modules,
    };
    let root = prepared.project_root.clone();
    if astra_modules::discover(&root)?.is_empty() {
        return Ok(Vec::new());
    }
    if crate::project::application::checked(&root)?
        .runtime
        .language
        != asterune_build::Language::Astra
    {
        return Ok(Vec::new());
    }
    if !crate::code::trust::trusted(&root) {
        bail!("{}", tr!("playtest.errors.rust_code_not_trusted"));
    }
    let sdk = Sdk::locate()?;
    let ctx = crate::tasks::current_context().unwrap_or_else(crate::tasks::TaskContext::detached);
    let mut targets = request.targets.clone();
    targets.sort();
    targets.dedup();
    let mut refused = Vec::new();
    for target in targets {
        let Some(desktop) = Desktop::parse(target.key()) else {
            refused.push((
                target,
                format!(
                    "native module builds are not supported for {}",
                    target.label()
                ),
            ));
            continue;
        };
        ctx.stage(format!("Building native modules for {}", target.label()));
        let options = BuildOptions {
            status: CargoStatus::Events,
            cancel: Some(ctx.cancel().flag()),
            background: true,
            target: (Desktop::host() != Some(desktop)).then_some(desktop),
            ..BuildOptions::default()
        };
        let built = astra_modules::build_all(&root, &sdk, &options, |module, event| {
            if let BuildEvent::Diagnostic(diagnostic) = event
                && diagnostic.level == Level::Error
            {
                tracing::error!("native/{module}: {}", diagnostic.headline());
            }
        });
        match built {
            Ok(built) => {
                let sources = astra_modules::discover(&root)?;
                for module in &built {
                    if let Some(source) = sources.iter().find(|source| source.name == module.name) {
                        let notices = astra_modules::notices(source, &sdk, desktop)?;
                        let to = module_licenses(&module.library);
                        fs::write(&to, notices).with_context(|| to.display().to_string())?;
                    }
                    let file = module
                        .library
                        .file_name()
                        .expect("a library is a file")
                        .to_string_lossy();
                    prepared
                        .manifest
                        .natives
                        .push(asterune_core_types::natives::NativeLibrary {
                            name: module.name.clone(),
                            platform: target.key().to_owned(),
                            file: format!("{}/{file}", asterune_core_types::natives::DIRECTORY),
                            sha256: module.sha256.clone(),
                        });
                }
                prepared.natives.insert(target, built);
            }
            Err(error) => refused.push((target, error.to_string())),
        }
    }
    Ok(refused)
}
