use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize};

use super::StudioHost;

/// The project's packages, as the lock has them.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Tree {
    /// Changes whenever anything below does: equal keys, equal trees.
    pub key: String,
    /// The Packages root's row.
    pub root: u64,
    pub packages: Vec<Package>,
    /// Why the lock does not resolve, when it does not.
    pub problem: Option<String>,
    /// Package errors and suggested fixes for the project banner and Problems pane.
    pub status: Option<Status>,
    /// Feature conflicts and disabled or copied components missing from the installed package
    /// version.
    pub notes: Vec<Note>,
    /// The scene row of the package scene open as the place, if one is.
    pub open: Option<u64>,
    /// The project's language (`astra` or `rust`).
    pub language: String,
    /// The engine's packages the project does not use yet.
    pub available: Vec<Available>,
    /// True if updates have been checked for this lockfile. See each package's `update` field for
    /// results.
    pub checked: bool,
    /// Proposed package changes awaiting `packages.apply` or `packages.dismiss`.
    pub sheet: Option<Sheet>,
}

/// A newer version of a package than the lock's, found by Check for
/// updates.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Update {
    pub version: String,
    /// The project's range takes it: Update gets it. Otherwise moving to it
    /// changes the range.
    pub in_range: bool,
}

/// Previews the effects of adding, updating or removing a package.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Sheet {
    Working {
        title: String,
    },
    Failed {
        title: String,
        message: String,
    },
    Update {
        name: Option<String>,
        to: Option<String>,
        changes: Vec<Change>,
        lost: Vec<String>,
    },
    Remove {
        name: String,
        uses: Vec<Use>,
        #[serde(rename = "neededBy")]
        needed_by: Vec<String>,
        copies: Vec<String>,
    },
    Versions {
        url: String,
        versions: Vec<String>,
    },
    Offer {
        offered: Offered,
    },
    Make {
        name: String,
        folder: String,
        moves: Vec<Move>,
        instances: Vec<Use>,
        requires: Vec<Rewrite>,
        #[serde(rename = "byHand")]
        by_hand: Vec<Line>,
    },
    Publish {
        name: String,
        version: String,
        tag: String,
        tests: bool,
        refused: Option<String>,
    },
}

/// A file or folder that moves, from the project's root.
#[derive(Clone, Serialize, Deserialize, AstraType)]
pub(crate) struct Move {
    pub from: String,
    pub to: String,
}

/// A `require` path rewritten, in the file where it lands.
#[derive(Clone, Serialize, Deserialize, AstraType)]
pub(crate) struct Rewrite {
    pub file: String,
    pub line: u64,
    pub from: String,
    pub to: String,
}

/// A line to look at: a `require` by instance path naming moved code.
#[derive(Clone, Serialize, Deserialize, AstraType)]
pub(crate) struct Line {
    pub file: String,
    pub line: u64,
    pub text: String,
}

/// One package an update changes.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Change {
    pub name: String,
    /// Unset when the update brings it in.
    pub from: Option<String>,
    /// Unset when the update drops it.
    pub to: Option<String>,
    pub source: String,
    /// Changelog entries between the two versions, if available.
    pub changelog: Option<String>,
    /// Permissions added by the new version.
    pub new_permissions: Vec<String>,
}

/// A place that uses a package: `instance` (of one of its scenes),
/// `require` or `feature` (a list that switches one of its features on).
#[derive(Clone, Serialize, Deserialize, AstraType)]
pub(crate) struct Use {
    pub file: String,
    pub line: u64,
    pub how: String,
}

/// A package to add, as its manifest says.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Offered {
    pub name: String,
    pub version: String,
    pub description: String,
    /// `engine`, `git` or `folder`.
    pub source: String,
    /// Human-readable source name.
    pub origin: String,
    pub roles: Vec<String>,
    pub languages: Vec<String>,
    pub permissions: Vec<String>,
    pub features: Vec<String>,
    pub dependencies: Vec<String>,
    /// Why this project cannot add it.
    pub refused: Option<String>,
}

/// `packages.preview`: work out an `update` (of `name`, or every package;
/// to `to` past its range), a `remove` or a `publish` (of folder package
/// `name`).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Preview {
    pub action: String,
    pub name: Option<String>,
    pub to: Option<String>,
    pub background: Option<bool>,
}

/// `packages.offer`: read a package to add: one of the `engine`'s (`name`),
/// a `git` repository (`url`; with no `version`, its versions first) or a
/// `folder` (`path`).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct OfferRequest {
    pub kind: String,
    pub name: Option<String>,
    pub url: Option<String>,
    pub version: Option<String>,
    pub path: Option<String>,
    pub background: Option<bool>,
}

/// `packages.apply`: do what the sheet shows.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Apply {
    pub background: Option<bool>,
}

/// Result of applying changes. Omitted while the task is running.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Applied {
    pub task: Option<u64>,
    pub acted: Option<Acted>,
}

/// `packages.create`: a new package of the project's own.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Create {
    /// `@scope/name`.
    pub name: String,
    pub description: String,
    pub roles: Vec<String>,
    pub languages: Vec<String>,
}

/// `packages.planMake`: work out making `name` from the project's scenes
/// (keys) and code (`Shared/Combat`).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct PlanMake {
    pub name: String,
    pub scenes: Vec<String>,
    pub code: Vec<String>,
}

/// `packages.checkUpdates`.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Check {
    pub background: Option<bool>,
}

/// One of the engine's packages the project could add.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Available {
    /// Row in the Packages window.
    pub id: u64,
    pub name: String,
    pub version: String,
    pub description: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

/// Package operation result, including a notification and Output messages for changes that could
/// not be reapplied.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Acted {
    pub message: String,
    pub report: Vec<String>,
}

/// Returns errors preventing packages from running.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    /// Row under the Packages root.
    pub id: u64,
    /// `stale`, `not-fetched` or `unresolved`.
    pub kind: String,
    /// Short: its row's name.
    pub title: String,
    pub text: String,
    /// `update` or `fetch`: `packages.fix`'s argument.
    pub fix: Option<String>,
}

/// Something the project asks of its packages that is not there.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Note {
    /// Row under the Packages root.
    pub id: u64,
    /// `feature`, `stale-off` or `stale-copy`.
    pub kind: String,
    /// Short: its row's name.
    pub title: String,
    pub text: String,
    /// The package's row.
    pub package: Option<u64>,
    /// A copy the note is about (one its package no longer has): the
    /// place's instance, to open.
    pub copy: Option<u64>,
}

/// `packages.fix`'s request.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Fix {
    pub fix: String,
    pub background: Option<bool>,
}

/// `packages.fix`'s answer: the task, when it runs as one.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Fixing {
    pub task: Option<u64>,
}

/// One package the project uses.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Package {
    /// The package's row: stable while Studio runs.
    pub id: u64,
    /// `@scope/name`.
    pub name: String,
    pub version: String,
    /// `engine`, `git` or `folder`.
    pub source: String,
    /// Display name of the package source, including its path or Git revision when applicable.
    pub origin: String,
    /// A folder package: the project's own, edited in place.
    pub editable: bool,
    /// Listed by the project, not only needed by another package.
    pub direct: bool,
    pub description: String,
    pub roles: Vec<String>,
    pub languages: Vec<String>,
    pub permissions: Vec<String>,
    /// The packages it needs.
    pub dependencies: Vec<String>,
    /// The project's packages that need it.
    pub needed_by: Vec<String>,
    /// A newer version, when Check for updates found one.
    pub update: Option<Update>,
    pub features: Vec<Feature>,
    pub scenes: Vec<Scene>,
    /// Source files in depth-first order, grouped by game root.
    pub files: Vec<File>,
    /// The rows that hold its scenes, its features and (an editor-role
    /// package) its Studio plugin.
    pub groups: Groups,
}

/// The ids of a package's group rows.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Groups {
    pub scenes: u64,
    pub features: u64,
    pub plugin: u64,
}

/// A feature a package offers (`docs/packages.md`).
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Feature {
    pub id: u64,
    pub name: String,
    /// `@scope/name:feature`, as scenes and `asterune.json` list it.
    pub key: String,
    pub description: String,
    pub slots: Vec<String>,
    /// On for the project (`asterune.json` `"features"`).
    pub project: bool,
    /// In the open scene's own list (its `about.features`); none while the
    /// open place is a package's scene.
    pub scene: Option<bool>,
    /// On in the open scene, as a playtest starting there switches it.
    pub on: bool,
    /// Why it is off there.
    pub reason: Option<String>,
}

/// One of a package's scenes.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Scene {
    pub id: u64,
    /// Package-relative key, such as `Hands/Left`.
    pub key: String,
    pub name: String,
    /// Title from the package description.
    pub title: String,
    /// The class of its root: a Folder's scene is a level.
    pub class: String,
}

/// A folder or script of a package's code.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct File {
    pub id: u64,
    pub name: String,
    /// Instance path within the package used by `off` and the manifest's `native` field.
    pub path: String,
    /// The file it is read from, relative to the package
    /// (`Client/Animate.client.astra`); none for a plain folder.
    pub file: Option<String>,
    /// `Folder`, `Script` or `ModuleScript`.
    pub class: String,
    /// Execution side (`server` or `client`). Omitted for modules that run on the requiring side.
    pub side: Option<String>,
    /// Below its game root's row (the root is 0).
    pub depth: u64,
    pub children: bool,
    /// The native core script that runs in its place until the project
    /// keeps a copy (`character/Animate`).
    pub native: Option<String>,
    /// The project's copy, an instance of the open place, when it keeps one.
    pub copy: Option<u64>,
    /// Turned off for this project (`asterune.json`).
    pub off: bool,
}

/// A row of the Packages root: a package's script, or the project's copy
/// of one.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Row {
    pub id: u64,
}

/// The project's copy, an instance of the place.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Copied {
    pub id: u64,
}

/// A copy gone: the package's script's row again.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Reverted {
    pub id: u64,
}

/// Compare a script's copy (`id`: the package's script or the copy) with
/// the package's: `text` is the copy's text unsaved in the editor, when it
/// has some.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct CompareRequest {
    pub id: u64,
    #[serde(default)]
    pub text: Option<String>,
}

/// A script's copy compared with the package's.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Compared {
    pub name: String,
    /// A unified diff, from the package's to the project's (empty: the same).
    pub diff: String,
}

/// A feature switched for the project or the open scene.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct FeatureSwitch {
    pub key: String,
    pub scope: String,
    pub on: bool,
}

/// A package's scene copied into the project: its key there.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct SceneCopy {
    pub key: String,
}

/// A script turned off (or on) for the project.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Off {
    pub id: u64,
    pub off: bool,
}

fn refused(problem: String) -> HostFailure {
    HostFailure::new("refused", problem)
}

pub(crate) static PACKAGES: Domain<StudioHost, HostFailure> = Domain {
    name: "Packages",
    doc: "Lists project packages, their contents and local customizations.",
    source: "crates/studio/src/host/packages_contract.rs",
    codes: &["malformed", "refused"],
    operations: &[
        operation!("packages.tree" => "tree", "The project's packages, for the Explorer's Packages root.", () => Tree,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.packages_tree()), HostFailure::malformed),
        operation!("packages.copy" => "copy", "Edit a copy: the package's script copied where the project keeps its copies, as one edit.", Row => Copied,
            |host: &StudioHost, request: Row| host.package_copy(request.id).map(|id| Copied { id }).map_err(refused), HostFailure::malformed),
        operation!("packages.revert" => "revert", "The project's copy of a package's script goes, as one edit.", Row => Reverted,
            |host: &StudioHost, request: Row| host.package_revert(request.id).map(|id| Reverted { id }).map_err(refused), HostFailure::malformed),
        operation!("packages.compare" => "compare", "A copy beside the package's script, as a unified diff.", CompareRequest => Compared,
            |host: &StudioHost, request: CompareRequest| host.package_compare(request.id, request.text).map(|(name, diff)| Compared { name, diff }).map_err(refused), HostFailure::malformed),
        operation!("packages.copyScene" => "copyScene", "Make a project copy: the package's scene becomes the project's, and the project's instances of it follow.", Row => SceneCopy,
            |host: &StudioHost, request: Row| host.package_copy_scene(request.id).map(|key| SceneCopy { key }).map_err(refused), HostFailure::malformed),
        operation!("packages.preview" => "preview", "Works out an update (of one package, or every one), a removal or publishing a folder package, writing nothing: the tree's sheet. A task with `background`.", Preview => Fixing,
            |host: &StudioHost, request: Preview| host.package_preview(&request).map(|task| Fixing { task }).map_err(refused), HostFailure::malformed),
        operation!("packages.offer" => "offer", "Reads a package to add (the engine's, a git repository's versions or one of them, a folder), writing nothing: the tree's sheet. A task with `background`.", OfferRequest => Fixing,
            |host: &StudioHost, request: OfferRequest| host.package_offer(&request).map(|task| Fixing { task }).map_err(refused), HostFailure::malformed),
        operation!("packages.apply" => "apply", "Does what the sheet shows: the update as worked out, the removal, the addition.", Apply => Applied,
            |host: &StudioHost, request: Apply| host.package_apply(request.background.unwrap_or(false)).map_err(refused), HostFailure::malformed),
        operation!("packages.dismiss" => "dismiss", "Puts the sheet away, doing nothing.", () => Nothing,
            |host: &StudioHost, (): ()| { host.package_dismiss(); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
        operation!("packages.planMake" => "planMake", "Works out moving the project's scenes and code into a new package of its own (the moves, its instances, the `require`s rewritten), writing nothing: the tree's sheet.", PlanMake => Nothing,
            |host: &StudioHost, request: PlanMake| host.package_plan_make(&request).map(|()| Nothing).map_err(refused), HostFailure::malformed),
        operation!("packages.create" => "create", "Creates and lists a local package under packages/<scope>/<name>/. Editor packages include a Studio plugin.", Create => Acted,
            |host: &StudioHost, request: Create| host.package_create(&request).map_err(refused), HostFailure::malformed),
        operation!("packages.checkUpdates" => "checkUpdates", "Looks for newer versions of the project's packages (git ones over the network), remembered for this lock. A task with `background`.", Check => Fixing,
            |host: &StudioHost, request: Check| host.package_check_updates(request.background.unwrap_or(false)).map(|task| Fixing { task }).map_err(refused), HostFailure::malformed),
        operation!("packages.fix" => "fix", "Fetches the packages the cache lacks (`fetch`) or updates the lock (`update`): a task with `background`.", Fix => Fixing,
            |host: &StudioHost, request: Fix| host.package_fix(&request.fix, request.background.unwrap_or(false)).map(|task| Fixing { task }).map_err(refused), HostFailure::malformed),
        operation!("packages.setFeature" => "setFeature", "Switches a feature on or off for the project (asterune.json) or the open scene (its about).", FeatureSwitch => Nothing,
            |host: &StudioHost, request: FeatureSwitch| host.package_set_feature(&request.key, &request.scope, request.on).map(|()| Nothing).map_err(refused), HostFailure::malformed),
        operation!("packages.setOff" => "setOff", "Turns a package's script off (or on) for this project.", Off => Nothing,
            |host: &StudioHost, request: Off| host.package_set_off(request.id, request.off).map(|()| Nothing).map_err(refused), HostFailure::malformed),
    ],
    events: &[],
};
