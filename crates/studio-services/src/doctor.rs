use std::path::{Path, PathBuf};

use asterune_game_core::game;
use asterune_game_core::game::BUNDLE_VERSION;
use asterune_luau_contract::AstraType;
use asterune_player_meta::player::PlayerManifest;
use serde::{Deserialize, Serialize};

use crate::export::{
    ExportTarget, PlayerProfile, Product, TemplateDescriptor, Templates, content, signing,
};
use crate::project::{APPLICATION_FILE, application};

/// Check result.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Ok,
    Warn,
    Fail,
    NotNeeded,
}

impl Verdict {
    pub const fn mark(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "FAIL",
            Self::NotNeeded => "--",
        }
    }
}

/// Release readiness check and suggested fix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub group: String,
    pub name: String,
    pub state: Verdict,
    pub detail: String,
    /// Recommended action and available fix.
    pub repair: Option<String>,
}

impl Check {
    fn new(
        group: &str,
        name: impl Into<String>,
        state: Verdict,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            group: group.to_owned(),
            name: name.into(),
            state,
            detail: detail.into(),
            repair: None,
        }
    }

    fn with_repair(mut self, repair: impl Into<String>) -> Self {
        self.repair = Some(repair.into());
        self
    }

    pub fn line(&self) -> String {
        let repair = match &self.repair {
            Some(repair) => format!("\n      {repair}"),
            None => String::new(),
        };
        format!(
            "  {:<5} {:<28} {}{repair}",
            self.state.mark(),
            self.name,
            self.detail
        )
    }
}

/// Release build diagnostics for this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
    pub engine_version: String,
    pub engine_commit: String,
    pub engine_abi: u32,
    /// The project it was run against, when it was run against one.
    pub project: Option<String>,
    pub checks: Vec<Check>,
}

impl Diagnosis {
    pub fn failures(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.state == Verdict::Fail)
            .count()
    }

    pub fn warnings(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.state == Verdict::Warn)
            .count()
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Asterune Studio: engine {} ({}), ABI {}",
            self.engine_version, self.engine_commit, self.engine_abi
        )];
        if let Some(project) = &self.project {
            lines.push(format!("Project: {project}"));
        }
        let mut group = String::new();
        for check in &self.checks {
            if check.group != group {
                group = check.group.clone();
                lines.push(String::new());
                lines.push(group.clone());
            }
            lines.push(check.line());
        }
        lines.push(String::new());
        lines.push(match (self.failures(), self.warnings()) {
            (0, 0) => "All checks passed.".to_owned(),
            (0, warnings) => format!("0 errors, {warnings} warning{}.", plural(warnings)),
            (failures, 0) => format!("{failures} error{}, 0 warnings.", plural(failures)),
            (failures, warnings) => {
                format!(
                    "{failures} error{}, {warnings} warning{}.",
                    plural(failures),
                    plural(warnings)
                )
            }
        });
        lines
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("the report is plain JSON")
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

pub fn run(project: Option<&Path>, profile: PlayerProfile) -> Diagnosis {
    let mut checks = Vec::new();
    templates(&mut checks, profile);
    let project_name = match project {
        Some(root) => {
            self_project(&mut checks, root);
            Some(root.display().to_string())
        }
        None => {
            checks.push(
                Check::new(
                    "Project",
                    "project",
                    Verdict::NotNeeded,
                    "no project specified",
                )
                .with_repair(
                    "Pass a project directory to check export profiles and signing tools.",
                ),
            );
            None
        }
    };
    Diagnosis {
        engine_version: asterune_version::VERSION.to_owned(),
        engine_commit: asterune_version::COMMIT.to_owned(),
        engine_abi: asterune_player_meta::ENGINE_ABI,
        project: project_name,
        checks,
    }
}

fn templates(checks: &mut Vec<Check>, profile: PlayerProfile) {
    product_templates(checks, profile, Product::Client);
    product_templates(checks, profile, Product::DedicatedServer);
}

fn product_templates(checks: &mut Vec<Check>, profile: PlayerProfile, product: Product) {
    let group: &'static str = match product {
        Product::Client => "Player templates",
        Product::DedicatedServer => "Server templates",
    };
    let env = product.templates_var().name();
    match product.templates_var().os() {
        Some(value) if !value.is_empty() => {
            let path = PathBuf::from(&value);
            checks.push(Check::new(
                group,
                env,
                if asterune_platform::fs::is_dir(&path) {
                    Verdict::Ok
                } else {
                    Verdict::Warn
                },
                format!(
                    "{}{}",
                    path.display(),
                    if asterune_platform::fs::is_dir(&path) {
                        ""
                    } else {
                        " (not a directory)"
                    }
                ),
            ));
        }
        _ => checks.push(Check::new(group, env, Verdict::NotNeeded, "not set")),
    }
    let located = Templates::locate_product(profile, product);
    for target in ExportTarget::ALL {
        if !target.runs(product) {
            continue;
        }
        let host = if ExportTarget::host() == Some(target) {
            " (host)"
        } else {
            ""
        };
        match located.template(target) {
            None => checks.push(
                Check::new(
                    group,
                    format!("{}{host}", target.label()),
                    match product {
                        Product::Client => Verdict::Warn,
                        Product::DedicatedServer => Verdict::NotNeeded,
                    },
                    format!(
                        "missing {} {} template",
                        profile.key(),
                        product.label().to_ascii_lowercase()
                    ),
                )
                .with_repair(format!(
                    "Place template at {}/{}/{}, or set {env} to a templates directory. \
                     Run `node {}` to stage the host template.",
                    product.templates_directory(),
                    target.key(),
                    target.template_binary(product),
                    product.build_script()
                )),
            ),
            Some(template) => match &template.problem {
                Some(problem) => checks.push(
                    Check::new(
                        group,
                        format!("{}{host}", target.label()),
                        Verdict::Fail,
                        problem.clone(),
                    )
                    .with_repair(format!("Rebuild or restage {}.", template.player.display())),
                ),
                None => {
                    let caveats = template.caveats();
                    checks.push(Check::new(
                        group,
                        format!("{}{host}", target.label()),
                        if caveats.is_empty() {
                            Verdict::Ok
                        } else {
                            Verdict::Warn
                        },
                        format!(
                            "engine {} / ABI {} / {}{}",
                            template.descriptor.engine_version,
                            template.descriptor.engine_abi,
                            template.descriptor.profile.key(),
                            if caveats.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", caveats.join(", "))
                            }
                        ),
                    ));
                }
            },
        }
    }
    if product == Product::DedicatedServer {
        return;
    }
    checks.push(Check::new(
        group,
        "output formats",
        Verdict::Ok,
        format!(
            "template schema {}, player manifest {}, game bundle {}",
            TemplateDescriptor::SCHEMA_VERSION,
            PlayerManifest::FORMAT_VERSION,
            BUNDLE_VERSION
        ),
    ));
}

fn self_project(checks: &mut Vec<Check>, root: &Path) {
    let group = "Project";
    let manifest = [
        crate::project::MANIFEST_FILE,
        asterune_game_core::game::MANIFEST_FILE,
    ]
    .into_iter()
    .find(|name| asterune_platform::fs::is_file(root.join(name)));
    match manifest {
        Some(name) => checks.push(Check::new(group, "manifest", Verdict::Ok, name)),
        None if asterune_platform::fs::is_dir(root.join("src")) => checks.push(Check::new(
            group,
            "manifest",
            Verdict::Ok,
            "scene project (src/)",
        )),
        None => checks.push(
            Check::new(
                group,
                "manifest",
                Verdict::Fail,
                format!("no project manifest found in {}", root.display()),
            )
            .with_repair("Specify a valid project directory."),
        ),
    }

    let settings = match application::read(root) {
        Ok(manifest) => {
            let problems = manifest.problems();
            if problems.is_empty() {
                checks.push(Check::new(
                    group,
                    "runtime",
                    Verdict::Ok,
                    format!(
                        "{} ({} preset)",
                        manifest.runtime.language.id(),
                        manifest.runtime.preset
                    ),
                ));
            } else {
                checks.push(
                    Check::new(group, "runtime", Verdict::Fail, problems.join("; ")).with_repair(
                        format!("Fix the \"runtime\" section of {APPLICATION_FILE}."),
                    ),
                );
            }
            Some(manifest.settings)
        }
        Err(error) => {
            checks.push(
                Check::new(group, APPLICATION_FILE, Verdict::Fail, format!("{error:#}"))
                    .with_repair(format!(
                        "Fix {APPLICATION_FILE}: required for playtest and export."
                    )),
            );
            None
        }
    };
    match settings {
        Some(settings) if settings.id.as_deref().is_some_and(|id| !id.trim().is_empty()) => {
            checks.push(Check::new(
                group,
                APPLICATION_FILE,
                Verdict::Ok,
                settings.id.clone().unwrap_or_default(),
            ));
            if let Some(icon) = content::icon_path(root, settings.icon.as_deref()) {
                let state = if asterune_platform::fs::is_file(&icon) { Verdict::Ok } else { Verdict::Fail };
                checks.push(
                    Check::new(group, "icon", state, icon.display().to_string())
                        .with_repair(if asterune_platform::fs::is_file(&icon) { String::new() } else { "Icon file not found.".to_owned() }),
                );
            } else {
                checks.push(
                    Check::new(group, "icon", Verdict::NotNeeded, "none (using default engine icon)")
                        .with_repair(format!("Set \"icon\" in {}.", APPLICATION_FILE)),
                );
            }
        }
        Some(_) => checks.push(
            Check::new(
                group,
                APPLICATION_FILE,
                Verdict::Warn,
                "application ID not set",
            )
            .with_repair("Studio generates the ID on first export. Until then, renaming the project also changes the default ID."),
        ),
        None => {}
    }

    let group = "Export profiles";
    let settings = match crate::export::profiles::read(root) {
        Err(error) => {
            checks.push(
                Check::new(
                    group,
                    crate::export::profiles::PROFILES_FILE,
                    Verdict::Fail,
                    format!("{error:#}"),
                )
                .with_repair("Fix the file, or delete it to fall back to the built-in profiles."),
            );
            return;
        }
        Ok(settings) => settings,
    };
    checks.push(Check::new(
        group,
        crate::export::profiles::PROFILES_FILE,
        Verdict::Ok,
        if settings.written {
            format!(
                "{} profile{}",
                settings.profiles.len(),
                plural(settings.profiles.len())
            )
        } else {
            format!(
                "not written ({} built-in profiles)",
                settings.profiles.len()
            )
        },
    ));
    for warning in &settings.warnings {
        checks.push(Check::new(group, "profile", Verdict::Warn, warning.clone()));
    }
    for profile in &settings.profiles {
        let mut state = Verdict::Ok;
        let mut notes = vec![format!(
            "{} / {} / {}",
            profile.product.key(),
            profile.player.key(),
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
        )];
        if profile.product == Product::DedicatedServer {
            let templates = Templates::locate_product(profile.player, Product::DedicatedServer);
            let buildable = if profile.targets.is_empty() {
                !templates.available().is_empty()
            } else {
                profile
                    .targets
                    .iter()
                    .all(|target| templates.get(*target).is_some())
            };
            if !buildable {
                state = Verdict::Warn;
                notes.push("missing server template for targets".to_owned());
            }
        }
        if let Some(named) = &profile.signing {
            if settings.signing.contains_key(named) {
                notes.push(format!("signing {named}"));
            } else {
                state = Verdict::Fail;
                notes.push(format!("undefined signing profile {named:?}"));
            }
        }
        checks.push(Check::new(
            group,
            profile.label.clone(),
            state,
            notes.join(" · "),
        ));
    }

    let group = "Multiplayer";
    let game = game::is_game_project(root)
        .then(|| game::read_manifest(root).ok())
        .flatten();
    if game.is_none() {
        checks.push(Check::new(
            group,
            "server profiles",
            Verdict::NotNeeded,
            "single-scene project (dedicated servers require a game project)",
        ));
    } else {
        match asterune_server_core::profiles::read(root) {
            Ok(servers) => {
                checks.push(Check::new(
                    group,
                    asterune_server_core::profiles::PROFILES_FILE,
                    Verdict::Ok,
                    if servers.written {
                        format!(
                            "{} profile{}",
                            servers.profiles.len(),
                            plural(servers.profiles.len())
                        )
                    } else {
                        "not written (using built-in default profile)".to_owned()
                    },
                ));
                for profile in &servers.profiles {
                    let missing: Vec<&str> = game
                        .as_ref()
                        .map(|game| {
                            profile
                                .places
                                .iter()
                                .filter(|place| game.scene(place).is_none())
                                .map(String::as_str)
                                .collect()
                        })
                        .unwrap_or_default();
                    let opens = if profile.places.is_empty() {
                        "any scene".to_owned()
                    } else {
                        profile.places.join(", ")
                    };
                    let mut notes = vec![format!(
                        "{} players · {} · {} · {opens}",
                        profile.max_players,
                        profile.lifecycle.key(),
                        profile.join_policy.key()
                    )];
                    let state = if missing.is_empty() {
                        Verdict::Ok
                    } else {
                        notes.push(format!("unknown scene: {}", missing.join(", ")));
                        Verdict::Fail
                    };
                    let mut check = Check::new(
                        group,
                        format!("--profile {}", profile.id),
                        state,
                        notes.join(" · "),
                    );
                    if state != Verdict::Ok {
                        check = check.with_repair(format!(
                            "Specify a valid scene key in {} or Project Settings > Multiplayer.",
                            asterune_server_core::profiles::PROFILES_FILE
                        ));
                    }
                    checks.push(check);
                }
            }
            Err(error) => checks.push(
                Check::new(
                    group,
                    asterune_server_core::profiles::PROFILES_FILE,
                    Verdict::Fail,
                    format!("{error:#}"),
                )
                .with_repair(
                    "Fix the file, or delete it to fall back to the built-in profile.".to_owned(),
                ),
            ),
        }
    }

    let group = "Signing";
    if settings.signing.is_empty() {
        checks.push(
            Check::new(group, "signing runs", Verdict::NotNeeded, "none defined")
                .with_repair(format!(
                    "Run `asterune-studio export <project> <out> --write-profile` to generate {} with signing examples.",
                    crate::export::profiles::PROFILES_FILE
                )),
        );
        return;
    }
    let referenced: std::collections::BTreeSet<&str> = settings
        .profiles
        .iter()
        .filter_map(|profile| profile.signing.as_deref())
        .collect();
    for (name, entry) in &settings.signing {
        if !referenced.contains(name.as_str()) {
            checks.push(
                Check::new(
                    group,
                    name.clone(),
                    Verdict::NotNeeded,
                    format!(
                        "unused ({} step{})",
                        entry.steps.len(),
                        plural(entry.steps.len())
                    ),
                )
                .with_repair(format!(
                    "Reference it via \"signing\" in a profile in {} to enable validation.",
                    crate::export::profiles::PROFILES_FILE
                )),
            );
            continue;
        }
        for step in &entry.steps {
            let label = step.label.clone().unwrap_or_else(|| step.command.clone());
            match signing::find_program(&step.command) {
                Some(path) => checks.push(Check::new(
                    group,
                    format!("{name} · {label}"),
                    Verdict::Ok,
                    path.display().to_string(),
                )),
                None => checks.push(
                    Check::new(
                        group,
                        format!("{name} · {label}"),
                        if step.required {
                            Verdict::Fail
                        } else {
                            Verdict::Warn
                        },
                        format!("{:?} not found on PATH", step.command),
                    )
                    .with_repair("Install the tool or specify its full path in the profile file."),
                ),
            }
            for variable in &step.requires {
                let set = std::env::var_os(variable).is_some_and(|value| !value.is_empty());
                checks.push(
                    Check::new(
                        group,
                        format!("{name} · {variable}"),
                        if set {
                            Verdict::Ok
                        } else if step.required {
                            Verdict::Fail
                        } else {
                            Verdict::Warn
                        },
                        if set { "set".to_owned() } else { "not set".to_owned() },
                    )
                    .with_repair(if set {
                        String::new()
                    } else {
                        format!("Set {variable} in the export environment (do not store secrets in project files).")
                    }),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("doctor-{tag}"))
    }

    #[test]
    fn doctor_reports_server_profiles() {
        let root = asterune_testkit::scratch_path("doctor-multiplayer");
        crate::test_support::write_game(&root, "Tower", &["lobby"]);
        asterune_platform::fs::write(
            root.join("asterune.server.json"),
            "{\n\t\"formatVersion\": 1,\n\t\"profiles\": {\n\t\t\"lobby\": { \"places\": [\"lobby\"] },\n\t\t\"ghost\": { \"places\": [\"nowhere\"] }\n\t}\n}\n",
        )
        .unwrap();

        let report = run(Some(&root), PlayerProfile::Release);
        let named = |name: &str| {
            report
                .checks
                .iter()
                .find(|check| check.name == name)
                .cloned()
        };
        assert_eq!(
            named("--profile lobby").map(|check| check.state),
            Some(Verdict::Ok),
            "{:#?}",
            report.checks
        );
        let ghost = named("--profile ghost").expect("the ghost profile is reported");
        assert_eq!(ghost.state, Verdict::Fail, "{ghost:?}");
        assert!(ghost.detail.contains("nowhere"), "{ghost:?}");
        assert!(
            ghost
                .repair
                .as_ref()
                .is_some_and(|repair| !repair.is_empty()),
            "a failure with no repair"
        );
        assert!(
            report.failures() > 0,
            "a profile that opens on nothing is something to fix"
        );

        let place = root.join("just-a-place");
        asterune_platform::fs::create_dir_all(place.join("src")).unwrap();
        let report = run(Some(&place), PlayerProfile::Release);
        assert_eq!(
            report
                .checks
                .iter()
                .find(|check| check.name == "server profiles")
                .map(|check| check.state),
            Some(Verdict::NotNeeded)
        );

        asterune_platform::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn doctor_without_project_reports_toolchain() {
        let report = run(None, PlayerProfile::Release);
        assert_eq!(report.engine_version, asterune_version::VERSION);
        for product in [Product::Client, Product::DedicatedServer] {
            assert!(
                report
                    .checks
                    .iter()
                    .any(|check| check.name == product.templates_var().name()),
                "{} is not in the report",
                product.templates_var().name()
            );
        }
        for target in ExportTarget::ALL {
            assert!(
                report
                    .checks
                    .iter()
                    .any(|check| check.name.starts_with(target.label())),
                "{} is not in the report",
                target.label()
            );
        }
        let text = report.lines().join("\n");
        assert!(text.contains("Player templates"), "{text}");
        assert!(report.to_json().contains("\"engineAbi\""));
    }

    #[test]
    fn doctor_fails_missing_signing_run() {
        let root = scratch("signing");
        asterune_platform::fs::write(
            root.join(crate::project::MANIFEST_FILE),
            r#"{"format":1,"projectId":"t","name":"T"}"#,
        )
        .unwrap();
        asterune_platform::fs::write(
            root.join(crate::export::profiles::PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"linux-release": {"signing": "nowhere"}}}"#,
        )
        .unwrap();
        let report = run(Some(&root), PlayerProfile::Release);
        let failing: Vec<&Check> = report
            .checks
            .iter()
            .filter(|check| check.state == Verdict::Fail)
            .collect();
        assert!(
            failing.iter().any(|check| check.detail.contains("nowhere")),
            "{:#?}",
            report.checks
        );
        assert!(report.failures() > 0);

        asterune_platform::fs::write(
            root.join(crate::export::profiles::PROFILES_FILE),
            "{ not json",
        )
        .unwrap();
        let report = run(Some(&root), PlayerProfile::Release);
        assert!(
            report
                .checks
                .iter()
                .any(|check| check.name == crate::export::profiles::PROFILES_FILE
                    && check.state == Verdict::Fail),
            "{:#?}",
            report.checks
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
