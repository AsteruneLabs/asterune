use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use asterune_core_types::assets;
use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_server_core::profiles;
use asterune_server_core::profiles::PROFILES_FILE;

use super::profiles::{ExportProfile, Product, SigningEntry};
use super::{ExportTarget, Templates};
use crate::i18n::tr;
use crate::project::{APPLICATION_FILE, ApplicationSettings};
use crate::{core_scripts, library};

#[derive(
    Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub severity: Severity,
    pub code: String,
    pub subject: String,
    pub message: String,
    pub repair: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

impl Finding {
    pub(crate) fn error(
        code: &'static str,
        subject: impl Into<String>,
        message: impl Into<String>,
        repair: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Error,
            code: code.to_owned(),
            subject: subject.into(),
            message: message.into(),
            repair: repair.into(),
            target: None,
        }
    }

    pub(crate) fn warning(
        code: &'static str,
        subject: impl Into<String>,
        message: impl Into<String>,
        repair: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(code, subject, message, repair)
        }
    }

    fn about(mut self, target: ExportTarget) -> Self {
        self.target = Some(target.key().to_owned());
        self
    }

    pub fn line(&self) -> String {
        let where_at = match &self.target {
            Some(target) => format!(" [{target}]"),
            None => String::new(),
        };
        let repair = if self.repair.is_empty() {
            String::new()
        } else {
            format!(" {}", self.repair)
        };
        format!(
            "{}{where_at}: {}: {}{repair}",
            self.severity.key(),
            self.subject,
            self.message
        )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Preflight {
    pub findings: Vec<Finding>,
}

impl Preflight {
    pub fn is_clear(&self) -> bool {
        !self
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.severity == Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.severity == Severity::Warning)
    }

    pub fn refusal(&self) -> Option<String> {
        let errors: Vec<String> = self.errors().map(Finding::line).collect();
        if errors.is_empty() {
            return None;
        }
        let heading = tr!(
            "export.errors.blocked_by_issues_count",
            count = errors.len()
        );
        Some(format!("{heading}\n  {}", errors.join("\n  ")))
    }
}

pub struct Request<'a> {
    pub project: &'a super::ExportSource,
    pub places: &'a [(String, InstanceArena)],
    pub templates: &'a Templates,
    pub profile: &'a ExportProfile,
    pub signing: Option<&'a SigningEntry>,
    pub signing_missing: bool,
    pub directory: &'a Path,
    pub targets: &'a [ExportTarget],
    pub name: &'a str,
    pub application: &'a ApplicationSettings,
    pub icon: Option<&'a Path>,
}

pub fn run(request: &Request<'_>) -> Preflight {
    let mut findings = Vec::new();
    product(request, &mut findings);
    protection(request, &mut findings);
    project(request, &mut findings);
    output(request, &mut findings);
    identity(request, &mut findings);
    composition(request, &mut findings);
    content_modules(request, &mut findings);
    content(request, &mut findings);
    signing(request, &mut findings);
    targets(request, &mut findings);
    Preflight { findings }
}

fn product(request: &Request<'_>, findings: &mut Vec<Finding>) {
    if request.profile.product == Product::DedicatedServer {
        if request.project.game().is_none() {
            findings.push(Finding::error(
                "server-needs-a-game",
                request.project.root().display().to_string(),
                tr!("export.messages.dedicated_servers_require_game_project_current_project"),
                tr!("export.messages.convert_project_game_project_places_then_export"),
            ));
        }
        match profiles::read(request.project.root()) {
            Ok(settings) => {
                if let Some(game) = request.project.game() {
                    for profile in &settings.profiles {
                        for place in &profile.places {
                            if game.scene(place).is_none() {
                                findings.push(Finding::error("server-profile-place-missing", format!(
                                        "{}: profiles.{}.places",
                                        PROFILES_FILE,
                                        profile.id
                                    ), tr!("export.messages.profile_id_references_missing_game_place_place", id = format!("{:?}", profile.id), place = format!("{:?}", place)), tr!("export.messages.specify_existing_game_place_remove_place_profile")));
                            }
                        }
                    }
                }
            }
            Err(error) => findings.push(Finding::error(
                "server-profiles-unreadable",
                PROFILES_FILE.to_owned(),
                format!("{error:#}"),
                tr!("export.messages.correct_profile_file_delete_restore_built_profile"),
            )),
        }
    }
    if request.profile.targets.is_empty()
        && !request.profile.builtin
        && !request.profile.is_ad_hoc()
        && request.profile.player == super::PlayerProfile::Release
    {
        findings.push(Finding::warning(
            "profile-targets-empty",
            format!(
                "{}: profiles.{}.targets",
                super::profiles::PROFILES_FILE,
                request.profile.id
            ),
            tr!("export.messages.release_profile_no_targets_build_targets_depend"),
            tr!("export.messages.specify_release_target_platforms_reproducible_builds"),
        ));
    }
    if request.profile.player == super::PlayerProfile::Debug {
        findings.push(Finding::warning(
            "player-profile-debug",
            format!("profile {:?}", request.profile.id),
            tr!(
                "export.messages.debug_request_build_unoptimized_assertions_enabled_development",
                request = request.profile.product.label().to_ascii_lowercase()
            ),
            tr!("export.messages.use_release_profile_distribution"),
        ));
    }
}

fn project(request: &Request<'_>, findings: &mut Vec<Finding>) {
    let project = request.project;
    if project.is_pending() {
        findings.push(Finding::error(
            "project-pending",
            project.root().display().to_string(),
            tr!("common.labels.place_loading_progress"),
            tr!("export.messages.wait_loading_complete_then_export"),
        ));
    }
    if !writable(project.root()) {
        findings.push(Finding::error(
            "project-not-writable",
            project.root().display().to_string(),
            tr!("export.errors.project_folder_not_writable_cannot_record_exported"),
            tr!("export.messages.correct_folder_permissions_copy_project_writable_location"),
        ));
    }
    if let Some(game) = project.game() {
        let key = project.scene_key().unwrap_or(&game.start);
        if game.scene(key).is_none() {
            findings.push(Finding::error(
                "start-place-missing",
                format!("startPlace {key:?}"),
                tr!("export.errors.export_start_place_not_found_game"),
                tr!(
                    "export.messages.open_place_game_before_exporting_set_valid",
                    game = game
                        .scenes
                        .iter()
                        .map(|place| place.key.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        if game.scenes.is_empty() {
            findings.push(Finding::error(
                "game-has-no-places",
                project.root().display().to_string(),
                tr!("export.labels.game_no_places"),
                tr!("export.messages.add_place_game_before_exporting"),
            ));
        }
    }
    if core_scripts::overlay_refusal(project.scene().arena(), project.scene().root()).is_some() {
        findings.push(Finding::error(
            "core-overlay-unsupported",
            "EngineUI/CoreOverlay",
            tr!("export.messages.core_script_edit_record_requires_newer_asterune"),
            tr!("export.messages.open_project_asterune_version_created_delete_core"),
        ));
    }
}

fn output(request: &Request<'_>, findings: &mut Vec<Finding>) {
    let assets = request.project.library();
    let missing = asterune_platform::fs::symlink_metadata(&assets)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    let assets = (!missing).then_some(assets);
    if let Err(error) = super::validate_paths(request.directory, assets.as_deref()) {
        findings.push(Finding::error(
            "output-inside-project",
            request.directory.display().to_string(),
            format!("{error:#}"),
            "",
        ));
    }
    if let Some(assets) = assets.as_deref() {
        match super::find_symlinks(assets) {
            Ok(links) if !links.is_empty() => {
                for link in links.iter().take(5) {
                    findings.push(Finding::error(
                        "asset-symlink",
                        link.display().to_string(),
                        tr!(
                            "export.errors.asset_symlinks_cannot_exported_following_links_includes"
                        ),
                        tr!("export.messages.replace_symlink_target_file_move_link_outside"),
                    ));
                }
                if links.len() > 5 {
                    findings.push(Finding::error(
                        "asset-symlink",
                        assets.display().to_string(),
                        tr!(
                            "export.messages.count_more_symlinks_under_folder",
                            count = links.len() - 5
                        ),
                        tr!("export.messages.replace_symlinks_their_target_files_move_links"),
                    ));
                }
            }
            Ok(_) => {}
            Err(error) => findings.push(Finding::error(
                "assets-unreadable",
                assets.display().to_string(),
                tr!(
                    "export.errors.failed_read_project_assets_error",
                    error = format!("{:#}", error)
                ),
                tr!("export.messages.correct_folder_permissions_remove_unreadable_files"),
            )),
        }
    }
    if asterune_platform::fs::is_dir(request.directory) {
        let name = super::file_name(request.name);
        let mut ours: BTreeSet<String> = BTreeSet::new();
        ours.insert(super::report::BUILD_INFO.to_owned());
        for target in request.targets {
            let product = format!("{name}-{}", target.key());
            ours.insert(format!("{product}.build.json"));
            for format in super::profiles::PackageFormat::ALL {
                ours.insert(format!("{product}.{}", format.extension()));
            }
            ours.insert(product);
        }
        if let Ok(entries) = asterune_platform::fs::read_dir(request.directory) {
            let strangers: Vec<String> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with('.') && !ours.contains(name))
                .take(4)
                .collect();
            if !strangers.is_empty() {
                findings.push(Finding::warning(
                    "output-not-empty",
                    request.directory.display().to_string(),
                    tr!(
                        "export.messages.folder_already_contains_strangers",
                        strangers = strangers.join(", ")
                    ),
                    tr!("export.messages.verify_export_folder_each_target_subdirectory_replaced"),
                ));
            }
        }
    }
}

fn composition(request: &Request<'_>, findings: &mut Vec<Finding>) {
    if let Err(problems) = request.project.runtime() {
        for problem in problems {
            findings.push(Finding::error(
                "runtime-invalid",
                APPLICATION_FILE,
                tr!("export.messages.runtime_problem", problem = problem.clone()),
                tr!(
                    "export.messages.fix_runtime_section",
                    file = APPLICATION_FILE
                ),
            ));
        }
    }
}

pub fn class_counts(arena: &InstanceArena) -> std::collections::BTreeMap<&'static str, usize> {
    use asterune_game_core::instance::ClassId;
    fn in_core<'a>(
        arena: &'a InstanceArena,
        mut node: &'a asterune_game_core::instance::InstanceNode,
    ) -> bool {
        loop {
            if node.class == ClassId::EngineUI {
                return true;
            }
            match node.parent.and_then(|parent| arena.get(parent)) {
                Some(parent) => node = parent,
                None => return false,
            }
        }
    }
    let mut counts = std::collections::BTreeMap::new();
    for node in arena.iter().filter(|node| !in_core(arena, node)) {
        *counts.entry(node.class.name()).or_insert(0) += 1;
        for kind in arena.builtin_kinds(node.id) {
            *counts.entry(kind.name()).or_insert(0) += 1;
        }
    }
    counts
}

fn content_modules(request: &Request<'_>, findings: &mut Vec<Finding>) {
    let Ok(runtime) = request.project.runtime() else {
        return;
    };
    let target = Some(built_target(
        request.profile.product,
        request.profile.network,
        runtime.language,
    ));
    for (key, arena) in request.places {
        let counts = class_counts(arena);
        for missing in asterune_build::content::check(
            runtime,
            target,
            counts.iter().map(|(class, count)| (*class, *count)),
        ) {
            let subject = format!("places/{key}");
            let message = missing.to_string();
            let fix = missing.fix(runtime.language);
            findings.push(if missing.is_error() {
                Finding::error("content-module-missing", subject, message, fix)
            } else {
                Finding::warning("content-module-missing", subject, message, fix)
            });
        }
    }
}

fn built_target(
    product: Product,
    network: super::profiles::Network,
    language: asterune_build::Language,
) -> asterune_build::Target {
    match (product, network) {
        (Product::DedicatedServer, _) => asterune_build::Target::Server,
        (Product::Client, super::profiles::Network::Standalone)
            if language == asterune_build::Language::Rust =>
        {
            asterune_build::Target::Offline
        }
        (Product::Client, _) => asterune_build::Target::Client,
    }
}

fn identity(request: &Request<'_>, findings: &mut Vec<Finding>) {
    let id = request.application.id.clone().unwrap_or_default();
    let trimmed = id.trim();
    if trimmed.is_empty() {
        findings.push(Finding::error(
            "application-id-empty",
            APPLICATION_FILE,
            tr!("export.messages.application_id_required_export_defines_player_save"),
            tr!("export.messages.set_id_asterune_app_json_pass_app"),
        ));
    } else {
        let bad: String = trimmed
            .chars()
            .filter(|character| {
                !(character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_'))
            })
            .collect();
        if !bad.is_empty() {
            findings.push(Finding::error(
                "application-id-unsafe",
                format!("{}: id = {trimmed:?}", APPLICATION_FILE),
                tr!(
                    "export.errors.invalid_application_id_contains_bad_must_valid",
                    bad = format!("{:?}", bad)
                ),
                tr!("export.messages.use_reverse_dns_letters_digits_dots_hyphens"),
            ));
        }
        if trimmed.eq_ignore_ascii_case("asterune") {
            findings.push(Finding::error(
                "application-id-reserved",
                format!("{}: id = {trimmed:?}", APPLICATION_FILE),
                tr!("export.messages.asterune_reserved_engine_settings_using_namespace_stores"),
                tr!("export.messages.choose_unique_application_id_such_com_example"),
            ));
        }
    }
    let file_name = super::file_name(request.name);
    if file_name != request.name.trim() {
        findings.push(Finding::warning(
            "name-folded",
            format!("name {:?}", request.name),
            tr!(
                "export.messages.folder_executable_name_file_name_application_title",
                file_name = format!("{:?}", file_name)
            ),
            tr!("export.messages.window_title_preserves_entered_name_rename_game"),
        ));
    }
    if let Some(icon) = request.icon {
        if !asterune_platform::fs::is_file(icon) {
            findings.push(Finding::error(
                "icon-missing",
                icon.display().to_string(),
                tr!("export.messages.project_icon_file_missing_export_no_icon"),
                tr!("export.messages.set_icon_existing_png_remove_value_use"),
            ));
        } else if !icon
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        {
            findings.push(Finding::warning(
                "icon-not-png",
                icon.display().to_string(),
                tr!("export.errors.icon_must_use_png_extension"),
                tr!("export.messages.use_square_png_256256_larger"),
            ));
        }
    }
}

fn content(request: &Request<'_>, findings: &mut Vec<Finding>) {
    let root = request.project.library();
    if !asterune_platform::fs::is_dir(&root) {
        return;
    }
    let listing = library::list(&root);
    for asset in &listing.assets {
        if let Some(problem) = &asset.problem {
            findings.push(Finding::warning(
                "asset-broken",
                asset.content_id.clone(),
                tr!("export.errors.unable_read_asset_problem", problem = problem),
                tr!("export.messages.re_import_asset_remove_library_missing_assets"),
            ));
        }
    }
    for (path, reason) in &listing.skipped {
        findings.push(Finding::warning(
            "asset-skipped",
            path.clone(),
            tr!(
                "export.messages.non_asset_file_assets_folder_reason",
                reason = reason
            ),
            tr!("export.package.included_file"),
        ));
    }
    if let Some(problem) = &listing.index_problem {
        findings.push(Finding::warning(
            "asset-index-unreadable",
            "assets/",
            tr!(
                "export.errors.failed_read_asset_index_reason",
                reason = problem.reason
            ),
            tr!("export.messages.export_includes_all_assets_repair_index_preserve"),
        ));
    }
    let known: Vec<String> = listing
        .assets
        .iter()
        .map(|asset| asset.content_id.clone())
        .collect();
    let resolves = |reference: &str| {
        known
            .iter()
            .any(|content_id| assets::names_entry(reference, content_id))
    };
    for (place, arena) in request.places {
        for (id, property, value) in library::references(arena) {
            if !resolves(&value) {
                findings.push(Finding::warning(
                    "asset-reference-unresolved",
                    format!("{place}{}.{property}", named(arena, id)),
                    tr!(
                        "export.errors.asset_reference_value_not_found_project",
                        value = format!("{:?}", value)
                    ),
                    tr!("export.messages.import_asset_reference_existing_file_missing_references"),
                ));
            }
        }
        for (id, reference) in library::script_references(arena) {
            if known
                .iter()
                .any(|content_id| reference.could_name(content_id))
            {
                continue;
            }
            if let library::ScriptReference::Id(value) | library::ScriptReference::Start(value) =
                reference
            {
                findings.push(Finding::warning("asset-reference-unresolved-script", format!("{place}{}", named(arena, id)), tr!("export.errors.script_asset_reference_value_not_found_project", value = format!("{:?}", value)), tr!("export.errors.import_asset_correct_reference_dynamically_constructed_script")));
            }
        }
    }
}

fn signing(request: &Request<'_>, findings: &mut Vec<Finding>) {
    if request.signing_missing {
        findings.push(Finding::error(
            "signing-undefined",
            format!(
                "profiles.{}.signing = {:?}",
                request.profile.id,
                request.profile.signing.clone().unwrap_or_default()
            ),
            tr!("export.messages.profile_references_undefined_signing_configuration"),
            tr!(
                "export.messages.add_signing_configuration_under_signing_value_remove",
                value = super::profiles::PROFILES_FILE
            ),
        ));
        return;
    }
    let Some(entry) = request.signing else {
        return;
    };
    if entry.steps.is_empty() {
        findings.push(Finding::warning(
            "signing-empty",
            format!(
                "signing.{}",
                request.profile.signing.clone().unwrap_or_default()
            ),
            tr!("export.messages.signing_configuration_no_steps_artifacts_remain_unsigned"),
            tr!("export.messages.add_artifact_signing_steps_remove_signing_reference"),
        ));
    }
    for step in &entry.steps {
        let name = step.label.clone().unwrap_or_else(|| step.command.clone());
        let severity = if step.required {
            Severity::Error
        } else {
            Severity::Warning
        };
        if program_on_path(&step.command).is_none() {
            findings.push(Finding {
                severity,
                code: "signing-tool-missing".to_owned(),
                subject: format!("signing step {name:?}"),
                message: tr!(
                    "export.errors.command_command_not_found_path",
                    command = format!("{:?}", step.command)
                ),
                repair: tr!("export.messages.install_signing_tool_specify_absolute_path"),
                target: None,
            });
        }
        for variable in &step.requires {
            if std::env::var_os(variable).is_none_or(|value| value.is_empty()) {
                findings.push(Finding {
                    severity,
                    code: "signing-secret-missing".to_owned(),
                    subject: format!("signing step {name:?}"),
                    message: tr!(
                        "export.errors.required_environment_variable_variable_not_set",
                        variable = variable
                    ),
                    repair: tr!(
                        "export.messages.set_variable_export_environment_keep_secret_outside",
                        variable = variable,
                        file = super::profiles::PROFILES_FILE
                    ),
                    target: None,
                });
            }
        }
    }
}

fn targets(request: &Request<'_>, findings: &mut Vec<Finding>) {
    if request.targets.is_empty() {
        findings.push(Finding::error(
            "no-targets",
            "targets",
            tr!("export.messages.no_export_targets_selected_no_compatible_player"),
            tr!("export.messages.run_asterune_studio_doctor_inspect_player_template"),
        ));
        return;
    }
    for target in request.targets {
        match request.templates.template(*target) {
            None => findings.push(
                Finding::warning(
                    "template-missing",
                    target.label(),
                    request.templates.refusal(*target),
                    {
                        let product = request.templates.product();
                        format!(
                            "Place a {} at {}/{}/{}, or set {} to a templates directory. \
                             Run `node {}` to stage the host template.",
                            product.label().to_ascii_lowercase(),
                            product.templates_directory(),
                            target.key(),
                            target.template_binary(product),
                            product.templates_var().name(),
                            product.build_script()
                        )
                    },
                )
                .about(*target),
            ),
            Some(template) => {
                if let Some(problem) = &template.problem {
                    findings.push(
                        Finding::warning(
                            "template-incompatible",
                            template.player.display().to_string(),
                            problem.clone(),
                            "Rebuild the templates against this engine: \
                             `node engine/scripts/build-player.mjs`, or take the artifact from \
                             the Build Player Templates workflow."
                                .to_owned(),
                        )
                        .about(*target),
                    );
                    continue;
                }
                if let Some(note) = template.absent_note() {
                    findings.push(
                        Finding::warning(
                            "template-absent-modules",
                            template.player.display().to_string(),
                            note,
                            "Remove the module from the composition, or handle its absence on web."
                                .to_owned(),
                        )
                        .about(*target),
                    );
                }
                if let Some(note) = template.unused_note() {
                    findings.push(
                        Finding::warning(
                            "template-unused-modules",
                            template.player.display().to_string(),
                            note,
                            "Use a template matching the project's modules or a native build to \
                             exclude them. Run `node engine/scripts/build-player.mjs --preset \
                             <preset>` to stage a smaller preset."
                                .to_owned(),
                        )
                        .about(*target),
                    );
                }
                for caveat in template.caveats() {
                    findings.push(
                        Finding::warning(
                            "template-caveat",
                            template.player.display().to_string(),
                            caveat,
                            tr!("export.messages.stage_production_player_template_before_creating_release"),
                        )
                        .about(*target),
                    );
                }
                for feature in super::templates::features_needed(request.profile) {
                    if !template
                        .descriptor
                        .features
                        .iter()
                        .any(|have| have == feature)
                    {
                        findings.push(
                            Finding::error(
                                "template-predates-feature",
                                template.player.display().to_string(),
                                tr!(
                                    "export.messages.template_lacks_feature",
                                    feature = feature,
                                    configuration = request.profile.configuration.label()
                                ),
                                tr!("export.messages.rebuild_templates_for_feature"),
                            )
                            .about(*target),
                        );
                    }
                }
                for feature in &request.profile.features {
                    if !template
                        .descriptor
                        .features
                        .iter()
                        .any(|have| have == feature)
                    {
                        findings.push(
                            Finding::error("template-feature-missing", template.player.display().to_string(), tr!("export.messages.profile_id_requires_feature_feature_player_features", id = format!("{:?}", request.profile.id), feature = format!("{:?}", feature), features = format!("{:?}", template.descriptor.features)), tr!("export.messages.build_template_required_feature_remove_feature_requirement"))
                            .about(*target),
                        );
                    }
                }
            }
        }
    }
}

fn protection(request: &Request<'_>, findings: &mut Vec<Finding>) {
    use super::profiles::{Configuration, Layout};
    let profile = request.profile;
    let subject = format!("profile {:?}", profile.id);
    if profile.product == Product::Client && profile.layout == Layout::Loose {
        if profile.configuration == Configuration::Shipping {
            findings.push(Finding::error(
                "shipping-loose",
                subject.clone(),
                tr!("export.messages.shipping_build_cannot_be_loose"),
                tr!("export.messages.use_volume_layout_or_development"),
            ));
        } else if profile.encrypt {
            findings.push(Finding::warning(
                "loose-not-sealed",
                subject.clone(),
                tr!("export.messages.loose_build_is_not_sealed"),
                tr!("export.messages.use_volume_layout_to_seal"),
            ));
        }
    }
    if profile.product == Product::Client
        && profile.configuration == Configuration::Shipping
        && !profile.encrypt
    {
        findings.push(Finding::warning(
            "shipping-unsealed",
            subject.clone(),
            tr!("export.messages.shipping_build_not_sealed"),
            tr!("export.messages.turn_on_encryption"),
        ));
    }
    if profile.embed
        && profile.layout == Layout::Volume
        && request
            .targets
            .iter()
            .any(|target| target.os() == super::TargetOs::MacOs)
    {
        findings.push(Finding::warning(
            "embed-macos",
            subject.clone(),
            tr!("export.messages.macos_keeps_volume_in_bundle"),
            String::new(),
        ));
    }
    if profile.product == Product::Client
        && profile.configuration == Configuration::Shipping
        && request.application.verbose_log
    {
        findings.push(Finding::warning(
            "shipping-verbose-log",
            subject,
            tr!("export.messages.shipping_build_logs_verbosely"),
            tr!("export.messages.turn_off_verbose_log"),
        ));
    }
}

pub fn scripts_do_not_compile(
    failures: &[asterune_game_core::scripting::compiled::CompileFailure],
) -> Finding {
    let listed: Vec<String> = failures
        .iter()
        .take(8)
        .map(|failure| format!("{} ({})", failure.script, failure.error))
        .collect();
    Finding::error(
        "scripts-do-not-compile",
        listed.join("; "),
        tr!(
            "export.messages.scripts_do_not_compile",
            count = failures.len()
        ),
        tr!("export.messages.fix_script_errors_then_export"),
    )
}

pub fn console_capped() -> Finding {
    Finding::warning(
        "console-capped",
        APPLICATION_FILE.to_owned(),
        tr!("export.messages.shipping_console_capped"),
        tr!("export.messages.use_development_for_console"),
    )
}

pub fn icon_unreadable(path: &Path, problem: &str) -> Finding {
    Finding::error(
        "icon-unreadable",
        path.display().to_string(),
        tr!(
            "export.errors.failed_read_project_icon_problem",
            problem = problem
        ),
        tr!("export.messages.use_supported_png_remove_icon_use_engine"),
    )
}

pub fn icon_not_square(path: &Path) -> Finding {
    Finding::warning(
        "icon-not-square",
        path.display().to_string(),
        tr!("export.messages.non_square_icon_generated_icons_stretched_square"),
        tr!("export.messages.use_square_png_256256_larger"),
    )
}

pub fn assets_excluded(excluded: usize, included: usize) -> Finding {
    Finding::warning(
        "assets-excluded",
        format!("cooking = {}", super::profiles::Cooking::Used.key()),
        tr!(
            "export.messages.excluded_unreferenced_project_assets_excluded_included_included",
            excluded = excluded,
            included = included
        ),
        tr!("export.errors.excluded_assets_listed_build_report_dynamically_constructed"),
    )
}

pub fn broken_references(where_at: &[String]) -> Finding {
    let shown: Vec<&str> = where_at.iter().take(3).map(String::as_str).collect();
    Finding::warning(
        "broken-references",
        shown.join(", "),
        tr!("export.messages.broken_references", count = where_at.len()),
        tr!("export.messages.broken_references_repair"),
    )
}

pub fn server_assets_partitioned(excluded: usize, included: usize) -> Finding {
    Finding::warning(
        "server-assets-partitioned",
        format!("{} build", Product::DedicatedServer.label()),
        tr!(
            "export.messages.excluded_images_audio_fonts_server_build_excluded",
            excluded = excluded,
            included = included
        ),
        tr!("export.messages.server_builds_exclude_rendering_audio_assets_reduce"),
    )
}

fn named(arena: &InstanceArena, id: InstanceId) -> String {
    arena
        .full_name(id)
        .map(|name| format!("/{name}"))
        .unwrap_or_default()
}

fn writable(directory: &Path) -> bool {
    if !asterune_platform::fs::is_dir(directory) {
        return directory.parent().is_some_and(writable);
    }
    let probe = directory.join(format!(
        ".asterune-export-probe-{}",
        asterune_platform::process_id()
    ));
    let ok = asterune_platform::fs::write(&probe, b"").is_ok();
    let _ = asterune_platform::fs::remove_file(&probe);
    ok
}

pub(super) fn program_on_path(command: &str) -> Option<PathBuf> {
    let named = Path::new(command);
    if named.components().count() > 1 || named.is_absolute() {
        return asterune_platform::fs::is_file(named).then(|| named.to_path_buf());
    }
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(command);
        if asterune_platform::fs::is_file(&candidate) {
            return Some(candidate);
        }
        for extension in ["exe", "bat", "cmd", "com"] {
            let candidate = directory.join(format!("{command}.{extension}"));
            if asterune_platform::fs::is_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::profiles::Network;
    use asterune_build::{Language, Target};

    #[test]
    fn standalone_rust_client_is_checked_as_offline_build() {
        assert_eq!(
            built_target(Product::Client, Network::Standalone, Language::Rust),
            Target::Offline
        );
        assert_eq!(
            built_target(Product::Client, Network::OnlineClient, Language::Rust),
            Target::Client
        );
        assert_eq!(
            built_target(Product::Client, Network::Standalone, Language::Astra),
            Target::Client
        );
        assert_eq!(
            built_target(
                Product::DedicatedServer,
                Network::Standalone,
                Language::Rust
            ),
            Target::Server
        );
    }
}
