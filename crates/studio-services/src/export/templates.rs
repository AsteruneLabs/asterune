use super::*;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateDescriptor {
    pub schema_version: u16,
    pub target: String,
    #[serde(default)]
    pub product: Product,
    pub profile: PlayerProfile,
    pub engine_version: String,
    pub engine_abi: u32,
    pub player_manifest_versions: Vec<u16>,
    pub game_bundle_versions: Vec<u32>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    pub preset: String,
    pub modules: Vec<String>,
}

pub mod feature {
    pub const VOLUME: &str = "volume";
    pub const KEY_SLOT: &str = "key-slot";
    pub const ALL: [&str; 2] = [VOLUME, KEY_SLOT];
}

pub fn features_needed(profile: &ExportProfile) -> Vec<&'static str> {
    let mut needed = Vec::new();
    if profile.product == Product::Client && profile.layout == profiles::Layout::Volume {
        needed.push(feature::VOLUME);
    }
    if profile.needs_key() {
        needed.push(feature::KEY_SLOT);
    }
    needed
}

impl TemplateDescriptor {
    pub const SCHEMA_VERSION: u16 = 2;
    pub const FILE: &'static str = "asterune.template.json";

    pub fn of_this_engine(target: ExportTarget, profile: PlayerProfile) -> Self {
        Self::of_this_engine_for(target, profile, Product::Client)
    }

    pub fn of_this_engine_for(
        target: ExportTarget,
        profile: PlayerProfile,
        product: Product,
    ) -> Self {
        Self {
            schema_version: Self::SCHEMA_VERSION,
            target: target.key().to_owned(),
            product,
            profile,
            engine_version: asterune_version::VERSION.to_owned(),
            engine_abi: asterune_player_meta::ENGINE_ABI,
            player_manifest_versions: vec![PlayerManifest::FORMAT_VERSION],
            game_bundle_versions: BUNDLE_VERSIONS_READ.to_vec(),
            features: match product {
                Product::Client => feature::ALL.iter().map(|name| (*name).to_owned()).collect(),
                Product::DedicatedServer => Vec::new(),
            },
            sha256: String::new(),
            preset: asterune_build::Preset::Full.id().to_owned(),
            modules: match product {
                Product::Client => asterune_build::templates::modules(asterune_build::Preset::Full)
                    .iter()
                    .map(|module| module.id().to_owned())
                    .collect(),
                Product::DedicatedServer => Vec::new(),
            },
        }
    }

    pub fn module_set(&self) -> Vec<asterune_build::Module> {
        self.modules
            .iter()
            .filter_map(|id| asterune_build::Module::parse(id))
            .collect()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("the descriptor is plain JSON")
    }

    pub fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| {
            tr!(
                "export.errors.failed_read_path",
                path = path.display().to_string()
            )
        })?;
        let descriptor: Self = serde_json::from_slice(&bytes).with_context(|| {
            tr!(
                "export.errors.path_not_player_template_descriptor",
                path = path.display().to_string()
            )
        })?;
        if descriptor.schema_version != Self::SCHEMA_VERSION {
            bail!(
                "{}",
                tr!(
                    "export.messages.schema_version_mismatch_path_file_schema_version",
                    path = path.display().to_string(),
                    schema_version = descriptor.schema_version,
                    value = Self::SCHEMA_VERSION
                )
            );
        }
        Ok(descriptor)
    }

    pub fn incompatibility(&self, target: ExportTarget) -> Option<String> {
        self.incompatibility_for(target, self.product)
    }

    pub fn incompatibility_for(&self, target: ExportTarget, product: Product) -> Option<String> {
        if self.product != product {
            return Some(tr!(
                "export.messages.product_type_mismatch_template_value_requested_product",
                value = self.product.label().to_ascii_lowercase(),
                product = product.label().to_ascii_lowercase()
            ));
        }
        if !self.target.eq_ignore_ascii_case(target.key()) {
            return Some(tr!(
                "export.messages.target_mismatch_template_target_requested_target2",
                target = self.target,
                target2 = target.key()
            ));
        }
        if self.engine_abi != asterune_player_meta::ENGINE_ABI {
            return Some(tr!(
                "export.messages.engine_abi_mismatch_template_engine_abi_studio",
                engine_abi = self.engine_abi,
                value = asterune_player_meta::ENGINE_ABI,
                engine_version = self.engine_version
            ));
        }
        if !self
            .player_manifest_versions
            .contains(&PlayerManifest::FORMAT_VERSION)
        {
            return Some(tr!(
                "export.messages.player_manifest_version_mismatch_player_supports_player",
                player_manifest_versions = format!("{:?}", self.player_manifest_versions),
                value = PlayerManifest::FORMAT_VERSION
            ));
        }
        if !self.game_bundle_versions.contains(&BUNDLE_VERSION) {
            return Some(tr!(
                "export.messages.game_bundle_version_mismatch_player_supports_game",
                game_bundle_versions = format!("{:?}", self.game_bundle_versions),
                value = BUNDLE_VERSION
            ));
        }
        None
    }
}

pub const TEMPLATES_DIRECTORY: &str = "player-templates";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TemplateSource {
    Staged,
    LocalBuild,
    NativeBuild,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub target: ExportTarget,
    pub player: PathBuf,
    pub source: TemplateSource,
    pub descriptor: TemplateDescriptor,
    pub problem: Option<String>,
    pub unused: Vec<asterune_build::Module>,
    pub absent: Vec<asterune_build::Module>,
}

impl Template {
    pub fn is_usable_native(&self) -> bool {
        self.problem.is_none()
    }

    pub fn is_usable(&self) -> bool {
        self.problem.is_none()
    }

    pub fn profile(&self) -> PlayerProfile {
        self.descriptor.profile
    }

    pub fn unused_note(&self) -> Option<String> {
        (!self.unused.is_empty()).then(|| {
            let ids: Vec<&str> = self.unused.iter().map(|module| module.id()).collect();
            format!(
                "The {} template includes modules this game does not use: {}",
                self.descriptor.preset,
                ids.join(", ")
            )
        })
    }

    pub fn absent_note(&self) -> Option<String> {
        (!self.absent.is_empty()).then(|| {
            let ids: Vec<&str> = self.absent.iter().map(|module| module.id()).collect();
            format!(
                "The web player lacks these modules: {}. Calls to them have no effect",
                ids.join(" or ")
            )
        })
    }

    pub fn caveats(&self) -> Vec<&'static str> {
        let mut caveats = Vec::new();
        if self.descriptor.profile == PlayerProfile::Debug {
            caveats.push("debug build");
        }
        if self.source == TemplateSource::LocalBuild {
            caveats.push("unverified developer build");
        } else if self.source == TemplateSource::Staged
            && !asterune_platform::fs::is_file(super::build::licenses_of(&self.player))
        {
            caveats.push("Rebuild this template to include its third-party license notices");
        }
        if self.source == TemplateSource::Staged
            && self.descriptor.product == Product::Client
            && self.descriptor.target == ExportTarget::WindowsX86_64.key()
            && !asterune_platform::fs::is_file(
                self.player.with_file_name(super::build::SHADER_COMPILER),
            )
        {
            caveats.push("Rebuild this template to include the DirectX shader compiler");
        }
        if self.descriptor.product == Product::Client
            && !feature::ALL
                .iter()
                .all(|wanted| self.descriptor.features.iter().any(|have| have == wanted))
        {
            caveats
                .push("Rebuild this template with volume and sealing support for Shipping builds");
        }
        caveats
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Templates {
    found: Vec<Template>,
    candidates: Vec<Template>,
    product: Product,
}

impl Templates {
    pub fn locate() -> Self {
        Self::locate_with(PlayerProfile::Release)
    }

    pub fn locate_with(profile: PlayerProfile) -> Self {
        Self::locate_product(profile, Product::Client)
    }

    pub fn locate_product(profile: PlayerProfile, product: Product) -> Self {
        let executable = std::env::current_exe().ok();
        Self::locate_from_product(
            product.templates_var().path().as_deref(),
            executable.as_deref(),
            profile,
            product,
        )
    }

    pub fn locate_from(
        env_root: Option<&Path>,
        executable: Option<&Path>,
        profile: PlayerProfile,
    ) -> Self {
        Self::locate_from_product(env_root, executable, profile, Product::Client)
    }

    pub fn locate_from_product(
        env_root: Option<&Path>,
        executable: Option<&Path>,
        profile: PlayerProfile,
        product: Product,
    ) -> Self {
        let beside = executable
            .and_then(Path::parent)
            .map(|dir| dir.join(product.templates_directory()));
        let mut found = Vec::new();
        let mut all = Vec::new();
        for target in ExportTarget::ALL {
            if !target.runs(product) {
                continue;
            }
            let mut roots: Vec<PathBuf> = Vec::new();
            if let Some(root) = env_root {
                roots.push(root.join(target.key()));
            }
            if let Some(beside) = &beside {
                roots.push(beside.join(target.key()));
            }
            let roots: Vec<PathBuf> = roots
                .into_iter()
                .flat_map(|root| {
                    std::iter::once(root.clone()).chain(
                        asterune_build::templates::PRESETS
                            .iter()
                            .filter(|preset| **preset != asterune_build::Preset::Full)
                            .map(move |preset| root.join(preset.id())),
                    )
                })
                .collect();
            let candidates: Vec<Template> = roots
                .into_iter()
                .map(|root| (root.join(target.template_binary(product)), root))
                .filter(|(player, _)| asterune_platform::fs::is_file(player))
                .map(|(player, root)| {
                    Self::describe(
                        target,
                        player,
                        root.join(TemplateDescriptor::FILE),
                        profile,
                        product,
                    )
                })
                .collect();
            all.extend(candidates.iter().filter(|c| c.is_usable()).cloned());
            let staged = candidates
                .iter()
                .find(|candidate| candidate.is_usable())
                .cloned()
                .or_else(|| candidates.first().cloned());
            let template = match staged {
                Some(template) => Some(template),
                None if Some(target) == ExportTarget::host() => executable
                    .and_then(Path::parent)
                    .and_then(Path::parent)
                    .map(|target_dir| {
                        target_dir
                            .join(profile.key())
                            .join(target.template_binary(product))
                    })
                    .filter(|path| asterune_platform::fs::is_file(path))
                    .map(|player| Template {
                        target,
                        player,
                        source: TemplateSource::LocalBuild,
                        descriptor: TemplateDescriptor::of_this_engine_for(
                            target, profile, product,
                        ),
                        problem: None,
                        unused: Vec::new(),
                        absent: Vec::new(),
                    }),
                None => None,
            };
            if let Some(template) = template {
                if template.source == TemplateSource::LocalBuild {
                    all.push(template.clone());
                }
                found.push(template);
            }
        }
        Self {
            found,
            candidates: all,
            product,
        }
    }

    pub fn fitted(&self, runtime: Option<&asterune_build::Runtime>) -> Self {
        if let Some(runtime) = runtime.filter(|runtime| {
            runtime.language == asterune_build::Language::Rust && runtime.problems().is_empty()
        }) {
            return self.native(runtime);
        }
        let Some(runtime) = runtime.filter(|runtime| {
            self.product == Product::Client
                && runtime.language == asterune_build::Language::Astra
                && runtime.problems().is_empty()
        }) else {
            return self.clone();
        };
        let needed = runtime.modules_for(Some(asterune_build::Target::Client));
        let mut fitted = self.clone();
        for template in &mut fitted.found {
            let (needed, absent): (Vec<_>, Vec<_>) = needed.iter().partition(|module| {
                template.target != ExportTarget::Web || module.runs_in_a_page()
            });
            let offered: Vec<(Template, Vec<asterune_build::Module>)> = self
                .candidates
                .iter()
                .filter(|candidate| candidate.target == template.target)
                .map(|candidate| (candidate.clone(), candidate.descriptor.module_set()))
                .collect();
            match asterune_build::templates::choose(&needed, &offered, |(_, modules)| modules) {
                Some(((chosen, _), fit)) => {
                    *template = chosen.clone();
                    template.absent = absent;
                    template.unused = match fit {
                        asterune_build::templates::Fit::Carries(unused) => unused,
                        _ => Vec::new(),
                    };
                }
                None if template.is_usable() => {
                    let lacks = match asterune_build::templates::Fit::of(
                        &template.descriptor.module_set(),
                        &needed,
                    ) {
                        asterune_build::templates::Fit::Lacks(lacks) => lacks,
                        _ => Vec::new(),
                    };
                    let ids: Vec<&str> = lacks.iter().map(|module| module.id()).collect();
                    template.problem = Some(format!(
                        "No player template includes all required modules (missing {}). Build one with `node engine/scripts/build-player.mjs --preset full`",
                        ids.join(", ")
                    ));
                }
                None => {}
            }
        }
        fitted
    }

    fn describe(
        target: ExportTarget,
        player: PathBuf,
        descriptor_path: PathBuf,
        wanted: PlayerProfile,
        product: Product,
    ) -> Template {
        let descriptor = match TemplateDescriptor::read(&descriptor_path) {
            Ok(descriptor) => descriptor,
            Err(error) => {
                let problem = if asterune_platform::fs::exists(&descriptor_path) {
                    format!("{error:#}")
                } else {
                    format!(
                        "Missing {}. Studio cannot verify the engine version or build profile. Rebuild the template with `node {}`",
                        TemplateDescriptor::FILE,
                        product.build_script()
                    )
                };
                return Template {
                    target,
                    player,
                    source: TemplateSource::Staged,
                    descriptor: TemplateDescriptor::of_this_engine_for(
                        target,
                        PlayerProfile::Release,
                        product,
                    ),
                    problem: Some(problem),
                    unused: Vec::new(),
                    absent: Vec::new(),
                };
            }
        };
        let problem = descriptor
            .incompatibility_for(target, product)
            .or_else(|| {
                (descriptor.profile != wanted).then(|| {
                    tr!(
                        "export.actions.build_type_mismatch_template_descriptor_requested_wanted",
                        descriptor = descriptor.profile.key(),
                        wanted = wanted.key()
                    )
                })
            })
            .or_else(|| digest_problem(&player, &descriptor));
        Template {
            target,
            player,
            source: TemplateSource::Staged,
            descriptor,
            problem,
            unused: Vec::new(),
            absent: Vec::new(),
        }
    }

    fn native(&self, runtime: &asterune_build::Runtime) -> Self {
        let mut found = Vec::new();
        let cross = asterune_build::native::desktop::Found::here();
        for target in ExportTarget::ALL {
            let mut descriptor = TemplateDescriptor::of_this_engine_for(
                target,
                PlayerProfile::Release,
                self.product,
            );
            descriptor.preset = runtime.preset.id().to_owned();
            let role = if self.product == Product::DedicatedServer {
                asterune_build::Target::Server
            } else {
                asterune_build::Target::Client
            };
            descriptor.modules = runtime
                .modules_for(Some(role))
                .iter()
                .map(|module| module.id().to_owned())
                .collect();
            let problem = native_problem(target, &cross);
            found.push(Template {
                target,
                player: PathBuf::new(),
                source: TemplateSource::NativeBuild,
                descriptor,
                problem,
                unused: Vec::new(),
                absent: Vec::new(),
            });
        }
        Self {
            candidates: found.clone(),
            found,
            product: self.product,
        }
    }

    pub fn set_native(&mut self, target: ExportTarget, executable: PathBuf) {
        for template in self
            .found
            .iter_mut()
            .filter(|template| template.target == target)
        {
            template.player = executable.clone();
        }
    }

    pub fn get(&self, target: ExportTarget) -> Option<&Path> {
        self.template(target)
            .filter(|template| template.is_usable())
            .map(|template| template.player.as_path())
    }

    pub fn template(&self, target: ExportTarget) -> Option<&Template> {
        self.found.iter().find(|template| template.target == target)
    }

    pub const fn product(&self) -> Product {
        self.product
    }

    pub fn refusal(&self, target: ExportTarget) -> String {
        let product = self.product;
        let kind = product.label().to_ascii_lowercase();
        match self.template(target) {
            Some(template) => tr!(
                "export.messages.unsupported_target_kind_template_template_value",
                target = target.label(),
                kind = kind,
                template = template.player.display().to_string(),
                value = template
                    .problem
                    .clone()
                    .unwrap_or_else(|| "No failure reason available".to_owned())
            ),
            None => tr!(
                "export.messages.missing_target_kind_template_place_template_product",
                target = target.label(),
                kind = kind,
                product = product.templates_directory(),
                target2 = target.key(),
                target3 = target.template_binary(product),
                product2 = product.templates_var().name()
            ),
        }
    }

    pub fn available(&self) -> Vec<ExportTarget> {
        ExportTarget::ALL
            .into_iter()
            .filter(|target| self.get(*target).is_some())
            .collect()
    }
}

pub(super) fn digest_problem(player: &Path, descriptor: &TemplateDescriptor) -> Option<String> {
    let digest_len = 64;
    if descriptor.sha256.len() != digest_len
        || !descriptor
            .sha256
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        return Some(format!(
            "{} has no valid SHA-256 digest for the player ({:?}). Rebuild the template with `node engine/scripts/build-player.mjs`",
            TemplateDescriptor::FILE,
            descriptor.sha256
        ));
    }
    let bytes = match fs::read(player) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Some(tr!(
                "export.errors.failed_read_player_error",
                error = error.to_string()
            ));
        }
    };
    let digest = sha256_hex(&bytes);
    (digest != descriptor.sha256.to_ascii_lowercase()).then(|| {
        tr!(
            "export.messages.player_digest_not_match_value_file_replaced",
            value = TemplateDescriptor::FILE
        )
    })
}

fn native_problem(
    target: ExportTarget,
    cross: &asterune_build::native::desktop::Found,
) -> Option<String> {
    use asterune_build::native::desktop::{Desktop, toolchain};
    let Some(desktop) = Desktop::parse(target.key()) else {
        return Some(format!(
            "Rust game exports are not yet supported for {}",
            target.label()
        ));
    };
    let Some(host) = Desktop::host() else {
        return Some(format!(
            "This system cannot build Rust games for {}",
            target.label()
        ));
    };
    match toolchain(desktop, host, cross) {
        Ok(_) => None,
        Err(error) => Some(error.to_string()),
    }
}
