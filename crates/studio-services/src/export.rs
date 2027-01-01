use asterune_platform::fs;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use asterune_player_meta::player::{
    ASSETS_DIRECTORY, GAME_FILE, MANIFEST_FILE, PLACE_FILE, PlayerManifest,
};

use crate::i18n::tr;
use crate::{OpenScenes, StudioProject};

pub mod archive;
#[doc(hidden)]
pub mod build;
mod built_in_materials;
pub mod content;
pub mod cook;
pub mod keys;
pub mod local_site;
pub mod materials;
mod paths;
pub mod platform;
pub mod preflight;
pub mod profiles;
pub mod protect;
pub mod report;
pub mod signing;
mod templates;
mod web;

#[doc(hidden)]
pub use asterune_core_types::assets::sha256_hex;
use asterune_game_core::game;
use asterune_game_core::game::{BUNDLE_VERSION, BUNDLE_VERSIONS_READ};
use asterune_game_core::instance::InstanceArena;
use asterune_player_meta::player;
use asterune_player_meta::player::ApplicationBlock;
use asterune_server_core::profiles::{FORMAT_VERSION, PROFILES_FILE, ProfileEntry, ProfileFile};
pub use preflight::{Finding, Preflight, Severity};
pub use profiles::{
    AudioCompression, Configuration, Cooking, ExportProfile, ExportSettings, Layout,
    MaterialDetail, Network, PackageFormat, Product, TextureCompression,
};
pub use report::BuildReport;

use crate::library;
use crate::project::{ApplicationSettings, SceneSnapshot};
use crate::reference_check;
use crate::scenes::GameSnapshot;

pub use self::build::*;
pub use self::paths::*;
pub use self::templates::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub enum TargetOs {
    Windows,
    MacOs,
    Linux,
    Web,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub enum ExportTarget {
    WindowsX86_64,
    LinuxX86_64,
    MacOsAarch64,
    MacOsX86_64,
    Web,
}

impl ExportTarget {
    pub const ALL: [ExportTarget; 5] = [
        ExportTarget::WindowsX86_64,
        ExportTarget::LinuxX86_64,
        ExportTarget::MacOsAarch64,
        ExportTarget::MacOsX86_64,
        ExportTarget::Web,
    ];

    pub const DESKTOP: [ExportTarget; 4] = [
        ExportTarget::WindowsX86_64,
        ExportTarget::LinuxX86_64,
        ExportTarget::MacOsAarch64,
        ExportTarget::MacOsX86_64,
    ];

    pub const fn runs(self, product: Product) -> bool {
        !matches!((self, product), (Self::Web, Product::DedicatedServer))
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::WindowsX86_64 => "windows-x86_64",
            Self::LinuxX86_64 => "linux-x86_64",
            Self::MacOsAarch64 => "macos-aarch64",
            Self::MacOsX86_64 => "macos-x86_64",
            Self::Web => "web",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::WindowsX86_64 => "Windows 64-bit",
            Self::LinuxX86_64 => "Linux 64-bit",
            Self::MacOsAarch64 => "macOS Apple silicon",
            Self::MacOsX86_64 => "macOS Intel",
            Self::Web => "Web",
        }
    }

    pub const fn os(self) -> TargetOs {
        match self {
            Self::WindowsX86_64 => TargetOs::Windows,
            Self::LinuxX86_64 => TargetOs::Linux,
            Self::MacOsAarch64 | Self::MacOsX86_64 => TargetOs::MacOs,
            Self::Web => TargetOs::Web,
        }
    }

    pub const fn triple(self) -> &'static str {
        match self {
            Self::WindowsX86_64 => "x86_64-pc-windows-msvc",
            Self::LinuxX86_64 => "x86_64-unknown-linux-gnu",
            Self::MacOsAarch64 => "aarch64-apple-darwin",
            Self::MacOsX86_64 => "x86_64-apple-darwin",
            Self::Web => "wasm32-unknown-unknown",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        if let Some(target) = Self::ALL
            .into_iter()
            .find(|target| target.key().eq_ignore_ascii_case(key))
        {
            return Some(target);
        }
        match key.to_ascii_lowercase().as_str() {
            "windows" | "win" => Some(Self::WindowsX86_64),
            "linux" => Some(Self::LinuxX86_64),
            _ => None,
        }
    }

    pub fn unknown_key(key: &str) -> String {
        if key.eq_ignore_ascii_case("macos") || key.eq_ignore_ascii_case("mac") {
            return "invalid target \"macos\": specify macos-aarch64 (Apple silicon), macos-x86_64 (Intel), or both"
                .to_owned();
        }
        format!(
            "invalid target {key:?}: expected {}",
            ExportTarget::ALL.map(|target| target.key()).join(", ")
        )
    }

    pub const fn player_binary(self) -> &'static str {
        self.template_binary(Product::Client)
    }

    pub const fn template_binary(self, product: Product) -> &'static str {
        match (product, self.os()) {
            (Product::Client, TargetOs::Windows) => "asterune-player.exe",
            (Product::Client, TargetOs::Web) => "asterune-player.wasm",
            (Product::Client, _) => "asterune-player",
            (Product::DedicatedServer, TargetOs::Windows) => "asterune-server.exe",
            (Product::DedicatedServer, _) => "asterune-server",
        }
    }

    pub fn host() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => Some(Self::WindowsX86_64),
            ("linux", "x86_64") => Some(Self::LinuxX86_64),
            ("macos", "aarch64") => Some(Self::MacOsAarch64),
            ("macos", "x86_64") => Some(Self::MacOsX86_64),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerProfile {
    #[default]
    Release,
    Debug,
}

impl PlayerProfile {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Debug => "debug",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "release" => Some(Self::Release),
            "debug" => Some(Self::Debug),
            _ => None,
        }
    }
}

impl Product {
    pub const fn templates_directory(self) -> &'static str {
        match self {
            Self::Client => "player-templates",
            Self::DedicatedServer => "server-templates",
        }
    }

    pub const fn templates_var(self) -> &'static asterune_env::Var {
        match self {
            Self::Client => &asterune_env::PLAYER_TEMPLATES,
            Self::DedicatedServer => &asterune_env::SERVER_TEMPLATES,
        }
    }

    pub const fn crate_name(self) -> &'static str {
        match self {
            Self::Client => "asterune-player",
            Self::DedicatedServer => "asterune-server",
        }
    }

    pub const fn build_script(self) -> &'static str {
        match self {
            Self::Client => "engine/scripts/build-player.mjs",
            Self::DedicatedServer => "engine/scripts/build-server.mjs",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportRequest {
    pub directory: PathBuf,
    pub targets: Vec<ExportTarget>,
    pub name: Option<String>,
    pub application: ApplicationSettings,
    pub profile: ExportProfile,
    pub signing: Option<profiles::SigningEntry>,
    pub signing_missing: bool,
}

impl ExportProfile {
    pub fn ad_hoc() -> Self {
        Self {
            label: "Ad-hoc".to_owned(),
            layout: profiles::Layout::Loose,
            textures: TextureCompression::Off,
            audio: AudioCompression::Off,
            ..profiles::blank(profiles::AD_HOC).configured(profiles::Configuration::Development)
        }
    }
}

impl Default for ExportProfile {
    fn default() -> Self {
        Self::ad_hoc()
    }
}

fn resolve_application(
    project: &ApplicationSettings,
    request: &ApplicationSettings,
    display_name: &str,
) -> ApplicationSettings {
    let pick = |left: &Option<String>, right: &Option<String>| -> Option<String> {
        left.clone()
            .or_else(|| right.clone())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    ApplicationSettings {
        id: Some(
            pick(&request.id, &project.id)
                .unwrap_or_else(|| player::derived_application_id(display_name)),
        ),
        display_name: Some(
            pick(&request.display_name, &project.display_name)
                .unwrap_or_else(|| display_name.to_owned()),
        ),
        version: Some(
            pick(&request.version, &project.version).unwrap_or_else(|| "1.0.0".to_owned()),
        ),
        vendor: pick(&request.vendor, &project.vendor),
        icon: pick(&request.icon, &project.icon),
        local_profile: request.local_profile || project.local_profile,
        local_storage: request.local_storage || project.local_storage,
        verbose_log: request.verbose_log || project.verbose_log,
        vr: if request.vr.is_off() {
            project.vr
        } else {
            request.vr
        },
        console: if request.console.is_default() {
            project.console
        } else {
            request.console
        },
        capabilities: project.capabilities.clone(),
        remember_window: project.remember_window,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportOutcome {
    pub name: String,
    pub written: Vec<(ExportTarget, PathBuf)>,
    pub skipped: Vec<(ExportTarget, String)>,
    pub warnings: Vec<Finding>,
    pub reports: Vec<(ExportTarget, BuildReport)>,
}

impl ExportOutcome {
    pub fn report(&self, target: ExportTarget) -> Option<&BuildReport> {
        self.reports
            .iter()
            .find(|(built, _)| *built == target)
            .map(|(_, report)| report)
    }
}

pub fn export(
    project: &StudioProject,
    parked: &OpenScenes,
    templates: &Templates,
    request: &ExportRequest,
) -> Result<ExportOutcome> {
    export_with_shader_check(project, parked, templates, request, |_| {
        bail!("no renderer is available")
    })
}

pub fn export_with_shader_check(
    project: &StudioProject,
    parked: &OpenScenes,
    templates: &Templates,
    request: &ExportRequest,
    check_shaders: ShaderCheck,
) -> Result<ExportOutcome> {
    let source = ExportSource::take(project, parked)?;
    let prepared = prepare_with_shader_check(&source, templates, request, check_shaders)?;
    if let Some(refusal) = prepared.preflight.refusal() {
        bail!(refusal);
    }
    build(project, request, prepared)
}

pub struct Prepared {
    pub preflight: Preflight,
    pub templates: Templates,
    pub name: String,
    has_library: bool,
    pub product: Product,
    server_profiles: Option<ProfileFile>,
    pub(crate) manifest: PlayerManifest,
    application: ApplicationSettings,
    game_file: &'static str,
    game_bytes: Vec<u8>,
    assets: Option<PathBuf>,
    plan: content::AssetPlan,
    icon: Option<content::Icon>,
    icon_path: Option<PathBuf>,
    places: Vec<String>,
    pub(crate) project_root: PathBuf,
    protection: protect::ProtectionStamp,
    built_in_materials: std::collections::BTreeSet<&'static str>,
    gpu_textures: std::collections::HashSet<String>,
    natives: std::collections::BTreeMap<
        ExportTarget,
        Vec<asterune_build::native::astra_modules::BuiltModule>,
    >,
}

impl Prepared {
    pub fn game_bytes(&self) -> &[u8] {
        &self.game_bytes
    }

    pub fn protection(&self) -> &protect::ProtectionStamp {
        &self.protection
    }
}

pub struct ExportSource {
    root: PathBuf,
    project_id: String,
    name: String,
    pending: bool,
    place_key: Option<String>,
    place: SceneSnapshot,
    game: Option<GameSnapshot>,
    application: ApplicationSettings,
    runtime: std::result::Result<asterune_build::Runtime, Vec<String>>,
}

impl ExportSource {
    pub fn take(project: &StudioProject, parked: &OpenScenes) -> Result<Self> {
        let (application, runtime) = match project.application() {
            Ok(manifest) => {
                let problems = manifest.problems();
                let runtime = if problems.is_empty() {
                    Ok(manifest.runtime)
                } else {
                    Err(problems)
                };
                (manifest.settings, runtime)
            }
            Err(error) => (
                ApplicationSettings::default(),
                Err(vec![format!("{error:#}")]),
            ),
        };
        Ok(Self {
            root: project.root().to_path_buf(),
            project_id: project.project_id().to_owned(),
            name: project.manifest().name.clone(),
            pending: project.is_pending(),
            place_key: project.scene_key().map(str::to_owned),
            place: SceneSnapshot::of(project),
            game: match project.game() {
                Some(_) => Some(GameSnapshot::take(project, parked)?),
                None => None,
            },
            application,
            runtime,
        })
    }

    pub fn runtime(&self) -> std::result::Result<&asterune_build::Runtime, &[String]> {
        self.runtime.as_ref().map_err(Vec::as_slice)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub fn game(&self) -> Option<&game::GameManifest> {
        self.game.as_ref().map(GameSnapshot::manifest)
    }

    pub fn scene_key(&self) -> Option<&str> {
        self.place_key.as_deref()
    }

    pub fn scene(&self) -> &SceneSnapshot {
        &self.place
    }

    pub fn is_pending(&self) -> bool {
        self.pending
    }

    pub fn library(&self) -> PathBuf {
        library::root_of(&self.root)
    }
}

pub fn prepare(
    project: &StudioProject,
    parked: &OpenScenes,
    templates: &Templates,
    request: &ExportRequest,
) -> Result<Prepared> {
    prepare_from(&ExportSource::take(project, parked)?, templates, request)
}

pub type ShaderCheck = fn(
    Vec<asterune_shaders::ShaderOverride>,
) -> Result<(Vec<asterune_shaders::ShaderProblem>, Vec<(String, usize)>)>;

pub fn prepare_from(
    project: &ExportSource,
    templates: &Templates,
    request: &ExportRequest,
) -> Result<Prepared> {
    prepare_with_shader_check(project, templates, request, |_| {
        bail!("no renderer is available")
    })
}

pub fn prepare_with_shader_check(
    project: &ExportSource,
    templates: &Templates,
    request: &ExportRequest,
    check_shaders: ShaderCheck,
) -> Result<Prepared> {
    if request.targets.is_empty() {
        bail!("{}", tr!("export.labels.no_export_targets_selected"));
    }
    if project.is_pending() {
        bail!("{}", tr!("common.labels.place_loading_progress"));
    }
    let title = request
        .name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| {
            project
                .game()
                .map(|game| game.name.clone())
                .unwrap_or_else(|| project.name.clone())
        });
    let name = file_name(&title);

    let server = request.profile.product == Product::DedicatedServer;
    let (game_file, game_bytes) = match &project.game {
        Some(game) => (
            if server { SERVER_GAME_FILE } else { GAME_FILE },
            game.pack(true)?,
        ),
        None => (PLACE_FILE, project.place.astx(true)?),
    };
    let assets = paths::asset_root(project)?;
    let (game_bytes, materials_baked) = match (&assets, request.profile.materials) {
        (Some(root), profiles::MaterialDetail::Baked) => {
            materials::apply(game_file, &game_bytes, &materials::project_bakes(root))?
        }
        _ => (game_bytes, 0),
    };
    let places = shipped_scenes(game_file, &game_bytes)?;

    let partition = match (server, request.profile.server_assets) {
        (true, profiles::ServerAssets::Simulation) => content::Partition::Server,
        _ => content::Partition::Client,
    };
    let plan = match assets.as_deref() {
        Some(root) => content::plan_for(root, request.profile.cooking, &places, partition)?,
        None => content::AssetPlan {
            partition,
            sha256: content::plan_of_nothing(),
            ..content::AssetPlan::default()
        },
    };

    let has_library = assets.is_some();
    let assets = assets.filter(|_| !plan.ships_nothing());

    let application = resolve_application(&project.application, &request.application, &title);
    let icon_path = content::icon_path(
        project.root(),
        request
            .profile
            .icon
            .as_deref()
            .or(application.icon.as_deref()),
    );
    let icon = icon_path
        .as_deref()
        .filter(|_| !server)
        .filter(|path| fs::is_file(path))
        .map(content::Icon::read)
        .transpose();
    let (icon, icon_problem) = match icon {
        Ok(icon) => (icon, None),
        Err(error) => (None, Some(format!("{error:#}"))),
    };

    let mut manifest = PlayerManifest::new(&name, game_file);
    manifest.assets = assets.as_ref().map(|_| ASSETS_DIRECTORY.to_owned());
    manifest.start_place = project
        .scene_key()
        .filter(|_| project.game().is_some())
        .map(str::to_owned);
    manifest.name = title.clone();
    manifest.icon = icon.as_ref().map(|_| content::ICON_FILE.to_owned());
    manifest.app = Some(ApplicationBlock {
        id: application.id.clone().unwrap_or_default(),
        display_name: application.display_name.clone(),
        version: application.version.clone(),
        vendor: application.vendor.clone(),
    });
    manifest.local_profile = application.local_profile;
    manifest.local_storage = application.local_storage;
    manifest.vr = application.vr;
    manifest.console = application.console;
    manifest.capabilities = application.capabilities.clone();
    manifest.remember_window = application.remember_window;
    let console_capped = request.profile.configuration == Configuration::Shipping
        && manifest.console == asterune_core_types::console_access::ConsoleAccess::Full;
    if console_capped {
        manifest.console = asterune_core_types::console_access::ConsoleAccess::Log;
    }
    manifest.log = application
        .verbose_log
        .then(|| asterune_player_meta::player::VERBOSE_LOG.to_owned());
    let shader_overrides = match project.runtime() {
        Ok(runtime) if !runtime.shaders.is_empty() => {
            asterune_shaders::project::read_overrides(project.root(), &runtime.shaders)
        }
        _ => Ok(Vec::new()),
    };
    let shader_overrides = match shader_overrides {
        Ok(overrides) => overrides,
        Err(error) => bail!("{error:#}"),
    };
    manifest.shaders = shader_overrides
        .iter()
        .map(|item| (item.id.clone(), item.source.clone()))
        .collect();

    let gpu_textures = if request.profile.textures == TextureCompression::Auto {
        cook::gpu_textures(&places)
    } else {
        Default::default()
    };
    let built_in_materials = if server {
        Default::default()
    } else {
        let mut used = built_in_materials::used(&places);
        if let Ok(runtime) = project.runtime()
            && runtime.language == asterune_build::Language::Rust
            && let Ok(native) =
                asterune_build::native::NativeProject::new(project.root(), runtime.clone())
        {
            used.extend(built_in_materials::used_by_rust(&native)?);
        }
        used
    };
    let configuration = request.profile.configuration;
    let applied = protect::apply(
        game_file,
        &game_bytes,
        protect::Protection {
            compile: configuration
                .compiles_scripts()
                .then_some(configuration.keeps_names()),
            strip_server: !server && request.profile.network == Network::OnlineClient,
        },
    )?;
    let game_bytes = applied.bytes;
    manifest.shipped_scripts = Some(protect::script_hashes(game_file, &game_bytes)?);
    let mut protection = applied.stamp;
    protection.player_locked = request.profile.locks_player();
    protection.materials_baked = materials_baked;

    let server_profiles = if server {
        let path = project.root().join(PROFILES_FILE);
        Some(match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| {
                tr!(
                    "export.errors.path_not_server_profile_file",
                    path = path.display().to_string()
                )
            })?,
            Err(_) => {
                let built_in = asterune_server_core::profiles::builtin();
                let mut profiles = std::collections::BTreeMap::new();
                profiles.insert(
                    built_in.id.clone(),
                    ProfileEntry {
                        label: Some(built_in.label.clone()),
                        max_players: Some(built_in.max_players),
                        lifecycle: Some(built_in.lifecycle),
                        join_policy: Some(built_in.join_policy),
                        ..Default::default()
                    },
                );
                ProfileFile {
                    format_version: FORMAT_VERSION,
                    profiles,
                }
            }
        })
    } else {
        None
    };

    let templates = &templates.fitted(project.runtime().ok());
    let mut preflight = preflight::run(&preflight::Request {
        project,
        places: &places,
        templates,
        profile: &request.profile,
        signing: request.signing.as_ref(),
        signing_missing: request.signing_missing,
        directory: &request.directory,
        targets: &request.targets,
        name: &title,
        application: &application,
        icon: icon_path.as_deref(),
    });
    if request.profile.product == Product::Client
        && !application
            .capabilities
            .allowed
            .contains(&asterune_core_types::capabilities::Capability::NativeModules)
        && asterune_build::native::astra_modules::discover(project.root())
            .is_ok_and(|found| !found.is_empty())
    {
        preflight.findings.push(preflight::Finding::warning(
            "native-modules-not-allowed",
            asterune_build::native::astra_modules::SOURCE_DIR,
            "NativeModules is disabled. Calls to require(\"@native/…\") will fail in the exported game",
            "Turn on Project Settings → Capabilities → NativeModules, or remove native/.",
        ));
    }
    if !shader_overrides.is_empty() && request.profile.product == Product::Client {
        match check_shaders(shader_overrides) {
            Ok((problems, uses)) => {
                for problem in problems {
                    preflight.findings.push(preflight::Finding::error(
                        "shader-override-invalid",
                        problem
                            .file
                            .as_ref()
                            .map_or(problem.id.clone(), |file| file.display().to_string()),
                        problem.to_string(),
                        "Fix the override, or remove it from runtime.shaders (asterune shaders remove <id>)."
                            .to_owned(),
                    ));
                }
                for (id, _) in uses.into_iter().filter(|(_, count)| *count == 0) {
                    preflight.findings.push(preflight::Finding::warning(
                        "shader-override-unused",
                        id.clone(),
                        format!(
                            "shader override {id} does not match any startup pipeline (module may be excluded or shadowed)"
                        ),
                        "Check runtime.modules or remove the override.".to_owned(),
                    ));
                }
            }
            Err(error) => preflight.findings.push(preflight::Finding::warning(
                "shader-override-unchecked",
                crate::project::APPLICATION_FILE,
                format!("failed to validate shader overrides: {error:#}"),
                "The player will validate overrides at startup and fall back to built-in shaders on failure."
                    .to_owned(),
            )),
        }
    }
    let broken: Vec<String> = places
        .iter()
        .flat_map(|(_, arena)| {
            reference_check::check_scene(arena, &project.library())
                .into_iter()
                .map(|problem| {
                    let owner = arena
                        .full_name(problem.owner)
                        .unwrap_or_else(|| problem.owner.to_string());
                    format!("{owner}.{}", problem.property)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    if !broken.is_empty() {
        preflight
            .findings
            .push(preflight::broken_references(&broken));
    }
    if !applied.failures.is_empty() {
        preflight
            .findings
            .push(preflight::scripts_do_not_compile(&applied.failures));
    }
    if console_capped {
        preflight.findings.push(preflight::console_capped());
    }
    if let Some(problem) = icon_problem {
        preflight.findings.push(preflight::icon_unreadable(
            icon_path.as_deref().unwrap_or(Path::new("icon")),
            &problem,
        ));
    }
    if let Some(icon) = icon.as_ref()
        && !icon.is_square()
    {
        preflight.findings.push(preflight::icon_not_square(
            icon_path.as_deref().unwrap_or(Path::new("icon")),
        ));
    }
    if partition == content::Partition::Server {
        let unusable = plan.unusable;
        if unusable > 0 {
            preflight
                .findings
                .push(preflight::server_assets_partitioned(unusable, plan.count));
        }
        if plan.excluded.len() > unusable {
            preflight.findings.push(preflight::assets_excluded(
                plan.excluded.len() - unusable,
                plan.count,
            ));
        }
    } else if !plan.excluded.is_empty() {
        preflight
            .findings
            .push(preflight::assets_excluded(plan.excluded.len(), plan.count));
    }

    Ok(Prepared {
        preflight,
        name,
        has_library,
        product: request.profile.product,
        server_profiles,
        manifest,
        application,
        game_file,
        game_bytes,
        assets,
        plan,
        icon,
        icon_path,
        places: places.into_iter().map(|(key, _)| key).collect(),
        project_root: project.root().to_path_buf(),
        protection,
        built_in_materials,
        gpu_textures,
        templates: templates.clone(),
        natives: Default::default(),
    })
}

#[doc(hidden)]
pub fn materials_used(project: &ExportSource) -> Result<BTreeSet<&'static str>> {
    let (game_file, bytes) = match &project.game {
        Some(game) => (GAME_FILE, game.pack(true)?),
        None => (PLACE_FILE, project.place.astx(true)?),
    };
    Ok(built_in_materials::used(&shipped_scenes(
        game_file, &bytes,
    )?))
}

pub fn shipped_scenes(game_file: &str, bytes: &[u8]) -> Result<Vec<(String, InstanceArena)>> {
    use asterune_game_core::serialize::load_astx;
    if game_file != PLACE_FILE {
        let bundle = game::load_bundle(bytes).map_err(|error| {
            anyhow::anyhow!(
                "{}",
                tr!(
                    "export.messages.packed_game_validation_failed_error",
                    error = error.to_string()
                )
            )
        })?;
        bundle
            .scenes
            .into_iter()
            .map(|place| {
                let arena = load_astx(&place.astx).map_err(|error| {
                    anyhow::anyhow!(
                        "{}",
                        tr!(
                            "export.errors.failed_reload_place_key_error",
                            key = place.entry.key.to_string(),
                            error = error.to_string()
                        )
                    )
                })?;
                Ok((place.entry.key, arena))
            })
            .collect()
    } else {
        let arena = load_astx(bytes).map_err(|error| {
            anyhow::anyhow!(
                "{}",
                tr!(
                    "export.messages.packed_place_validation_failed_error",
                    error = error.to_string()
                )
            )
        })?;
        Ok(vec![(String::new(), arena)])
    }
}

pub fn partial_refusal(
    outcome: &ExportOutcome,
    requested: bool,
    allow_partial: bool,
) -> Option<String> {
    if !requested || allow_partial || outcome.skipped.is_empty() {
        return None;
    }
    Some(format!(
        "Failed export targets ({}): {}. Pass --allow-partial to keep successful builds",
        outcome.skipped.len(),
        outcome
            .skipped
            .iter()
            .map(|(target, _)| target.key())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

pub fn describe(outcome: &ExportOutcome) -> Vec<String> {
    let mut lines = Vec::new();
    for (target, path) in &outcome.written {
        lines.push(format!(
            "Exported {} for {}: {}",
            outcome.name,
            target.label(),
            path.display()
        ));
    }
    for (target, reason) in &outcome.skipped {
        lines.push(tr!(
            "export.messages.not_exported_target_reason",
            target = target.label(),
            reason = reason
        ));
    }
    lines
}

#[cfg(test)]
mod tests;
