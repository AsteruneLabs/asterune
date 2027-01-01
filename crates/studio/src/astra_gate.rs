use std::collections::BTreeMap;

use asterune_astra_project::discover::{Registry, discover};
use asterune_astra_project::program::{Program, program};
use asterune_luau_lang::{DocId, ProgramBuilder, Severity, Workspace};

use crate::studio_assets::STUDIO;

const DEBT: &str = include_str!("astra_gate/debt.txt");
const DEBT_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/astra_gate/debt.txt");

fn problems(workspace: &Workspace, doc: DocId, name: &str) -> Vec<String> {
    let analysis = workspace.analysis(doc).expect("checked");
    analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity != Severity::Hint)
        .map(|diagnostic| {
            let line = analysis.parsed.lines.position(diagnostic.span.start).line + 1;
            format!("{name}:{line}: {}: {}", diagnostic.code, diagnostic.message)
        })
        .collect()
}

fn gated_documents() -> (Workspace, Vec<(DocId, String)>) {
    let gated = ["@asterune/studio", "@asterune/ui", "@asterune/astrux"];
    let (workspace, program, _) = studio_program_with(&[]);
    let documents = program
        .documents
        .iter()
        .filter(|document| gated.contains(&document.package.as_str()))
        .map(|document| (document.doc, document.name.clone()))
        .collect();
    (workspace, documents)
}

fn checkout() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn registry() -> Registry {
    let mut packages = Vec::new();
    for dir in ["engine/assets/scripts", "engine/assets/studio"] {
        let found = discover(&checkout().join(dir));
        assert!(found.errors.is_empty(), "{:?}", found.errors);
        packages.extend(found.packages);
    }
    Registry::new(packages)
}

fn studio_program_with(extra: &[(String, String)]) -> (Workspace, Program, Vec<DocId>) {
    let registry = registry();
    let studio = registry.find("@asterune/studio").expect("Studio's package");
    let mut next = 0;
    let mut docs = |_: &std::path::Path| {
        next += 1;
        DocId(next)
    };
    let mut program = program(studio, &registry, &mut docs);
    let screen = program
        .tree
        .root()
        .and_then(|root| program.tree.child(root, "EngineUI"))
        .and_then(|engine_ui| program.tree.child(engine_ui, "AstGui"))
        .expect("the windows' screen");
    let mut extras = Vec::new();
    for (index, (name, _)) in extra.iter().enumerate() {
        let node = program.tree.add(
            1_000_000 + index as u64,
            name.clone(),
            "Script",
            Some(screen),
        );
        next += 1;
        program.tree.set_document(node, DocId(next));
        extras.push(DocId(next));
    }
    let env = asterune_luau_lang::api::shared_engine_env();
    let mut workspace = program.workspace(env, &|file| {
        asterune_platform::fs::read_to_string(file).expect("a readable module")
    });
    for ((name, source), doc) in extra.iter().zip(&extras) {
        workspace.set_document(*doc, name.as_str(), source);
    }
    (workspace, program, extras)
}

fn feature_specs() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/host/tests");
    let mut specs: Vec<(String, String)> = asterune_platform::fs::read_dir(dir)
        .expect("the specs' folder")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.to_string_lossy().ends_with("_feature.astra"))
        .map(|path| {
            let name = path
                .file_stem()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            (
                name,
                asterune_platform::fs::read_to_string(&path).expect("a readable spec"),
            )
        })
        .collect();
    specs.sort();
    specs
}

#[test]
fn feature_specs_pass_type_check() {
    let specs = feature_specs();
    let (workspace, _, docs) = studio_program_with(&specs);
    let mut found = Vec::new();
    for ((name, _), doc) in specs.iter().zip(docs) {
        found.extend(problems(&workspace, doc, name));
        let analysis = workspace.analysis(doc).expect("checked");
        let escapes = asterune_luau_lang::escapes::escapes(&analysis.parsed)
            .into_iter()
            .chain(asterune_luau_lang::escapes::inferred(&analysis));
        for (span, escape) in escapes {
            let line = analysis.parsed.lines.position(span.start).line + 1;
            found.push(format!("{name}:{line}: {}", escape.code()));
        }
    }
    assert!(
        found.is_empty(),
        "{} problems in the specs:\n{}",
        found.len(),
        found.join("\n")
    );
}

const MISTAKES: &[(&str, &str, &str)] = &[
    (
        "a payload of the wrong kind",
        "could not be converted into 'number'",
        r#"
local SettingsHost = require("@studio-internal/host/generated/SettingsHost")
local function save(host: SettingsHost.Client)
	local _ = host.write({ kind = "number", key = "camera.speed", value = "fast" }) -- mistake
end
return save
"#,
    ),
    (
        "a setting written with another kind's setter",
        "\"camera.speed\"",
        r#"
local SettingsHost = require("@studio-internal/host/generated/SettingsHost")
local function save(host: SettingsHost.Client)
	local _ = host.write({ kind = "boolean", key = "camera.speed", value = true }) -- mistake
end
return save
"#,
    ),
    (
        "a fake whose reply is not the domain's",
        "Type '{ string }' could not be converted into '{ InstanceId }'",
        r#"
local Runtime = require("@asterune/runtime")
local SelectionHost = require("@studio-internal/host/generated/SelectionHost")
local function fake(client: SelectionHost.Client): SelectionHost.Client
	return {
		get = function() return Runtime.Result.ok({ ids = { "Part" }, componentFocus = {} }) end, -- mistake
		set = client.set,
		focus = client.focus,
		onChanged = client.onChanged,
	}
end
return fake
"#,
    ),
    (
        "a field of another variant",
        "code",
        r#"
local SelectionHost = require("@studio-internal/host/generated/SelectionHost")
local function say(failure: SelectionHost.Failure): string
	if failure.kind == "Unavailable" then
		return failure.code -- mistake
	end
	return failure.message
end
return say
"#,
    ),
    (
        "a case left out before absurd",
        "InvalidReply",
        r#"
local Runtime = require("@asterune/runtime")
local SelectionHost = require("@studio-internal/host/generated/SelectionHost")
local function say(failure: SelectionHost.Failure): string
	if failure.kind == "Unavailable" then
		return "no host"
	elseif failure.kind == "Rejected" then
		return failure.message
	end
	return Runtime.absurd(failure) -- mistake
end
return say
"#,
    ),
    (
        "a raw number standing in for an opaque id",
        "InstanceId",
        r#"
local SelectionHost = require("@studio-internal/host/generated/SelectionHost")
local function choose(client: SelectionHost.Client)
	local _ = client.set({ 42 }) -- mistake
end
return choose
"#,
    ),
    (
        "a component without a prop it needs",
        "view",
        r#"
local InboxChip = require("@studio-internal/features/inbox/InboxChip")
local function chip(onHint: InboxChip.Hint)
	return InboxChip.InboxChip({ key = "inbox", onHint = onHint }) -- mistake
end
return chip
"#,
    ),
    (
        "a command whose callback takes the wrong thing",
        "number",
        r#"
local Runtime = require("@asterune/runtime")
local Commands = require("@studio-internal/shell/Commands")
local function add(commands: Commands.Registry, scope: Runtime.Scope)
	local function accepts(_: unknown): Runtime.Result<string, Runtime.Unit>
		return Runtime.Result.ok("x")
	end
	commands.register(scope, {
		id = "x",
		title = "X",
		run = function(count: number) print(count) end, -- mistake
	}, accepts)
end
return add
"#,
    ),
];

#[test]
fn checker_reports_known_invalid_fixtures() {
    let fixtures: Vec<(String, String)> = MISTAKES
        .iter()
        .enumerate()
        .map(|(index, (_, _, source))| (format!("Mistake{index}"), format!("--!strict{source}")))
        .collect();
    let (workspace, _, docs) = studio_program_with(&fixtures);
    let mut wrong = Vec::new();
    for (((what, expected, _), (_, source)), doc) in MISTAKES.iter().zip(&fixtures).zip(docs) {
        let analysis = workspace.analysis(doc).expect("checked");
        let marked = source
            .lines()
            .position(|line| line.ends_with("-- mistake"))
            .expect("a fixture marks its mistake") as u32
            + 1;
        let found: Vec<(u32, String)> = analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity != Severity::Hint)
            .map(|diagnostic| {
                let line = analysis.parsed.lines.position(diagnostic.span.start).line + 1;
                (line, diagnostic.message.clone())
            })
            .collect();
        let caught = matches!(&found[..], [(line, message)] if *line == marked && message.contains(expected));
        if !caught {
            wrong.push(format!(
                "{what}: wanted one problem on line {marked} saying {expected:?}, got {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn module_name(path: &str) -> &str {
    let mut steps = path.rsplit('/');
    let file = steps.next().unwrap_or(path);
    let stem = file.split('.').next().unwrap_or(file);
    match (stem, steps.next()) {
        ("init", Some(folder)) => folder,
        _ => stem,
    }
}

fn fingerprint(path: &str, code: &str, message: &str, line: &str) -> String {
    let module = module_name(path);
    let message = message.replace(['\t', '\n'], " ");
    format!("{module}\t{code}\t{message}\t{}", line.trim())
}

fn print_inferred_origins(wanted: &[&str]) {
    let (workspace, studio) = gated_documents();
    for (doc, path) in studio {
        let module = module_name(&path);
        if !wanted.contains(&module) {
            continue;
        }
        let analysis = workspace.analysis(doc).expect("every module is checked");
        for (span, _) in asterune_luau_lang::escapes::inferred(&analysis) {
            let line = analysis.parsed.lines.position(span.start).line + 1;
            let origin = asterune_luau_lang::escapes::origin(&analysis, span).unwrap_or_default();
            eprintln!("{module}:{line}: inferred any {origin}");
        }
    }
}

fn current_debt() -> BTreeMap<String, usize> {
    let (workspace, studio) = gated_documents();
    let mut debt: BTreeMap<String, usize> = BTreeMap::new();
    for (doc, path) in studio {
        let analysis = workspace.analysis(doc).expect("every module is checked");
        assert!(
            analysis.mode == asterune_luau_lang::Mode::Strict,
            "{path} must be --!strict"
        );
        let source = workspace.document(doc).expect("a document").source.clone();
        for diagnostic in &analysis.diagnostics {
            if diagnostic.severity == Severity::Hint {
                continue;
            }
            let at = analysis.parsed.lines.position(diagnostic.span.start);
            let line = source.lines().nth(at.line as usize).unwrap_or("");
            *debt
                .entry(fingerprint(
                    &path,
                    diagnostic.code,
                    &diagnostic.message,
                    line,
                ))
                .or_default() += 1;
        }
        let escapes = asterune_luau_lang::escapes::escapes(&analysis.parsed)
            .into_iter()
            .chain(asterune_luau_lang::escapes::inferred(&analysis));
        for (span, escape) in escapes {
            let at = analysis.parsed.lines.position(span.start);
            let line = source.lines().nth(at.line as usize).unwrap_or("");
            *debt
                .entry(fingerprint(&path, escape.code(), "", line))
                .or_default() += 1;
        }
    }
    debt
}

fn recorded_debt() -> BTreeMap<String, usize> {
    DEBT.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (count, rest) = line.split_once('\t').expect("count, then the fingerprint");
            (rest.to_owned(), count.parse().expect("a count"))
        })
        .collect()
}

fn write_debt(debt: &BTreeMap<String, usize>) {
    let mut text = String::from(
        "# Studio's Astra problems still to fix: count, module, rule, message, line.\n\
         # Only shrinks; see crates/studio/src/astra_gate.rs.\n",
    );
    for (fingerprint, count) in debt {
        text.push_str(&format!("{count}\t{fingerprint}\n"));
    }
    asterune_platform::fs::write(DEBT_PATH, text).expect("writing the debt list");
}

#[test]
fn linked_studio_type_errors_stay_within_baseline() {
    let current = current_debt();
    if let Some(modules) = asterune_env::ASTRA_DEBT_OF.string() {
        let wanted: Vec<&str> = modules.split(',').map(str::trim).collect();
        let mut total = 0;
        for (fingerprint, count) in &current {
            let module = fingerprint.split('\t').next().unwrap_or("");
            if wanted.contains(&module) {
                total += count;
                eprintln!("{count}\t{fingerprint}");
            }
        }
        eprintln!("{total} problems in {modules}");
        print_inferred_origins(&wanted);
        return;
    }
    if asterune_env::UPDATE_ASTRA_DEBT.is_set() {
        write_debt(&current);
        return;
    }
    let recorded = recorded_debt();
    let grown: Vec<String> = current
        .iter()
        .filter(|(fingerprint, count)| recorded.get(*fingerprint).is_none_or(|was| *count > was))
        .map(|(fingerprint, count)| format!("{count}× {fingerprint}"))
        .collect();
    assert!(
        grown.is_empty(),
        "new Astra problems in Studio (fix them; a checker change rewrites the list with \
         ASTERUNE_UPDATE_ASTRA_DEBT=1):\n{}",
        grown.join("\n")
    );
    let total: usize = current.values().sum();
    let was: usize = recorded.values().sum();
    assert!(
        total == was,
        "Studio's Astra debt shrank from {was} to {total}: rewrite the list with ASTERUNE_UPDATE_ASTRA_DEBT=1"
    );
}

const PUBLIC: &[(&str, &[&str])] = &[
    ("activity", &["Activity"]),
    (
        "animation",
        &[
            "Animation",
            "AnimationFlows",
            "AnimationProps",
            "AnimationViews",
            "KeyInspect",
        ],
    ),
    (
        "animgraph",
        &[
            "AnimGraph",
            "AnimGraphInspect",
            "AnimGraphFlows",
            "AnimGraphPanel",
            "GraphLooks",
        ],
    ),
    ("assets", &["Assets", "AssetCatalog", "AssetsPanel"]),
    ("chrome", &["Chrome", "ChromeProps"]),
    ("code", &["Code", "CodeFlows", "CodeRows"]),
    (
        "console",
        &[
            "Console",
            "ConsolePanel",
            "ConsoleProps",
            "Find",
            "FindPanel",
            "Problems",
            "ProblemsPanel",
            "ProblemInspect",
            "TestsPanel",
        ],
    ),
    ("debugger", &["Debugger", "DebuggerPanel"]),
    ("devices", &["Devices", "DevicesLooks", "DevicesPanel"]),
    ("dialogs", &["Dialogs", "RenameDialog"]),
    ("edit", &["Edit", "EditFlows"]),
    ("editor", &["Editor", "EditorTabs", "CodeView"]),
    (
        "explorer",
        &[
            "Explorer",
            "ExplorerModeSwitch",
            "ExplorerPanel",
            "ExplorerProps",
            "InsertMenu",
            "SceneSearch",
        ],
    ),
    ("export", &["Export"]),
    ("focus", &["Focus"]),
    ("foliage", &["Foliage", "FoliageInspect"]),
    ("gesture", &["Gesture"]),
    ("import", &["Import", "AssetImportDialog"]),
    ("inspector", &["Inspector", "InspectorBar"]),
    (
        "inbox",
        &[
            "Inbox",
            "InboxChip",
            "InboxDeck",
            "InboxNotes",
            "InboxPopover",
        ],
    ),
    (
        "layout",
        &[
            "Layout",
            "DockModel",
            "DockProps",
            "DockTabs",
            "DockView",
            "LayoutFlows",
        ],
    ),
    ("lighting", &["Lighting"]),
    ("lineage", &["Lineage"]),
    ("open", &["Open"]),
    ("live", &["Live", "LiveViews"]),
    ("menus", &["Menus", "MenuState", "SelectionMenuCommands"]),
    ("modelling", &["Modelling", "ModelingPanel"]),
    ("modes", &["Modes"]),
    ("packages", &["Packages"]),
    ("nativeMenu", &["NativeMenu"]),
    ("output", &["Output", "OutputPanel"]),
    (
        "pickers",
        &[
            "Pickers",
            "ColorPicker",
            "MaterialFlyout",
            "MaterialPicker",
            "ReferencePicker",
        ],
    ),
    ("scenes", &["Scenes", "NewScene", "ScenesFlows"]),
    ("playtest", &["Playtest"]),
    ("plugin", &["Plugin", "PluginGizmos", "PluginToolCard"]),
    (
        "preferences",
        &["Preferences", "PreferenceStore", "PreferencesState"],
    ),
    ("profiler", &["Profiler", "ProfilerViews"]),
    ("projects", &["Projects"]),
    (
        "properties",
        &[
            "Properties",
            "PropertiesHeader",
            "PropertiesPanel",
            "PropertiesProps",
            "PropertyControls",
            "PropertyMetrics",
            "PropertyModel",
            "PropertyRows",
        ],
    ),
    ("rig", &["Rig", "RigPanel"]),
    ("save", &["SaveWorkflow"]),
    ("search", &["Search", "CommandPalette"]),
    ("selection", &["Selection"]),
    ("session", &["Session", "SessionFlows"]),
    (
        "settings",
        &[
            "Settings",
            "SettingsCatalog",
            "SettingsFlow",
            "SettingsKit",
            "SettingsSheet",
            "SettingsSpecs",
            "SettingInspect",
        ],
    ),
    ("shortcuts", &["Shortcuts"]),
    ("tasks", &["Tasks", "TasksRunning", "TaskInspect"]),
    ("updates", &["Updates", "UpdatesNews", "UpdatesText"]),
    ("terrain", &["Terrain", "TerrainStamps"]),
    ("tools", &["Tools", "ToolsModel", "ToolsPanel"]),
    (
        "imageview",
        &[
            "ImageView",
            "ImageViewPanel",
            "ImageInspect",
            "ImageSourcePicker",
        ],
    ),
    (
        "texgraph",
        &["TextureGraph", "TextureGraphPanel", "TextureGraphInspect"],
    ),
    ("workspace", &["AssetWorkspace", "AssetWorkspaceView"]),
    ("bakes", &["Bakes", "BakesPanel", "BakeInspect"]),
    (
        "collaborate",
        &[
            "Collaborate",
            "CollaborateChip",
            "CollaborateFlyouts",
            "CollaboratePeople",
            "CollaborateInspect",
            "CollaboratePresence",
            "CollaborateSocial",
            "CollaborateTalk",
            "CollaborateViews",
            "CollaborateHistory",
            "CollaborateTimeline",
            "CollaborateBranch",
            "CollaborateBranches",
            "CollaborateTest",
            "CollaboratePanel",
            "CollaborateMenus",
        ],
    ),
    ("curves", &["CurveEdit", "CurvePointInspect"]),
    ("fracture", &["Fracture"]),
    (
        "viewport",
        &[
            "Viewport",
            "AxisWidget",
            "MeshStatsOverlay",
            "NameTags",
            "PeopleOverlay",
            "CommentOverlay",
            "ViewportMenus",
            "GuiBoxOverlay",
            "LoadingOverlay",
            "Marquee",
            "PlayStage",
            "RigPreview",
            "SelectionHud",
            "ViewportGizmo",
            "ViewportHost",
            "ViewportMarkers",
            "ViewportOverlay",
            "ViewportProps",
        ],
    ),
];

struct Requires {
    found: Vec<(String, bool)>,
    depth: usize,
}

impl asterune_luau_lang::ast::Visitor for Requires {
    fn expr(&mut self, expr: &asterune_luau_lang::ast::Expr) -> bool {
        use asterune_luau_lang::ast::ExprKind;
        if let ExprKind::Call {
            callee,
            method: None,
            args,
            ..
        } = &expr.kind
            && matches!(&callee.kind, ExprKind::Name(name) if name.text == "require")
        {
            match args.first().map(|arg| &arg.kind) {
                Some(ExprKind::String(path)) => self.found.push((path.clone(), self.depth == 0)),
                _ => self.found.push((String::new(), false)),
            }
        }
        true
    }
    fn function(&mut self, body: &asterune_luau_lang::ast::FunctionBody) -> bool {
        self.depth += 1;
        asterune_luau_lang::ast::walk_block(self, &body.body);
        self.depth -= 1;
        false
    }
}

fn studio_requires() -> Vec<(String, Vec<(String, bool)>)> {
    STUDIO
        .scripts()
        .map(|script| {
            let path = script
                .file
                .strip_prefix(STUDIO.dir)
                .map_or(script.file, |rest| rest.trim_start_matches('/'))
                .to_owned();
            let parsed = asterune_luau_lang::parse(script.source.get());
            let mut requires = Requires {
                found: Vec::new(),
                depth: 0,
            };
            asterune_luau_lang::ast::walk_block(&mut requires, &parsed.chunk.block);
            (path, requires.found)
        })
        .collect()
}

fn feature_of(path: &str) -> Option<&str> {
    path.strip_prefix("features/")?.split('/').next()
}

fn feature_module(required: &str) -> Option<(&str, &str)> {
    let rest = required.strip_prefix("@studio-internal/features/")?;
    rest.split_once('/')
}

#[test]
fn cross_feature_imports_use_public_modules() {
    let mut wrong = Vec::new();
    let mut folders = std::collections::BTreeSet::new();
    for (path, requires) in studio_requires() {
        if let Some(feature) = feature_of(&path) {
            folders.insert(feature.to_owned());
        }
        for (required, _) in requires {
            let Some((feature, module)) = feature_module(&required) else {
                continue;
            };
            if feature_of(&path) == Some(feature) {
                continue;
            }
            let public = PUBLIC.iter().find(|(name, _)| *name == feature);
            if !public.is_some_and(|(_, modules)| modules.contains(&module)) {
                wrong.push(format!("{path} requires {feature}/{module}"));
            }
        }
    }
    for folder in &folders {
        assert!(
            PUBLIC.iter().any(|(name, _)| name == folder),
            "features/{folder} has no public modules in PUBLIC: list its entry"
        );
    }
    for (name, _) in PUBLIC {
        assert!(
            folders.contains(*name),
            "PUBLIC lists features/{name}, which is gone"
        );
    }
    assert!(
        wrong.is_empty(),
        "a feature's module reached from outside it must be one of its public modules \
         (PUBLIC), or move to the one it belongs to:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn feature_dependencies_are_acyclic() {
    let mut edges: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
    for (path, requires) in studio_requires() {
        let Some(from) = feature_of(&path) else {
            continue;
        };
        for (required, _) in requires {
            if let Some((to, _)) = feature_module(&required)
                && to != from
            {
                edges
                    .entry(from.to_owned())
                    .or_default()
                    .insert(to.to_owned());
            }
        }
    }
    let mut cycles = Vec::new();
    for start in edges.keys() {
        let mut seen = std::collections::BTreeSet::new();
        let mut stack: Vec<Vec<String>> = vec![vec![start.clone()]];
        while let Some(trail) = stack.pop() {
            let last = trail.last().expect("a trail has a feature");
            for next in edges.get(last).into_iter().flatten() {
                if next == start {
                    cycles.push(format!("{} -> {start}", trail.join(" -> ")));
                } else if seen.insert(next.clone()) {
                    let mut longer = trail.clone();
                    longer.push(next.clone());
                    stack.push(longer);
                }
            }
        }
    }
    assert!(
        cycles.is_empty(),
        "features depend back on each other; give what they share one owner:\n{}",
        cycles.join("\n")
    );
}

#[test]
fn hooks_package_limits_casts_to_one() {
    let (workspace, program, _) = studio_program_with(&[]);
    let doc = program
        .documents
        .iter()
        .find(|document| document.package == "@asterune/hooks")
        .expect("the hooks package is installed")
        .doc;
    let problems = problems(&workspace, doc, "the hooks package");
    assert!(problems.is_empty(), "{problems:?}");
    let analysis = workspace.analysis(doc).expect("checked");
    let source = workspace.document(doc).expect("a document").source.clone();
    let escapes: Vec<String> = asterune_luau_lang::escapes::escapes(&analysis.parsed)
        .into_iter()
        .chain(asterune_luau_lang::escapes::inferred(&analysis))
        .map(|(span, _)| {
            let line = analysis.parsed.lines.position(span.start).line as usize;
            source.lines().nth(line).unwrap_or("").trim().to_owned()
        })
        .collect();
    assert!(
        escapes
            .iter()
            .all(|line| line == "return (value :: any) :: T"),
        "an escape beside `unchecked`: {escapes:?}"
    );
}

#[test]
fn studio_excludes_hooks_package() {
    let using: Vec<String> = studio_requires()
        .into_iter()
        .filter(|(_, found)| {
            found
                .iter()
                .any(|(required, _)| required == "@asterune/hooks")
        })
        .map(|(path, _)| path)
        .collect();
    assert!(
        using.is_empty(),
        "Studio builds with setup components, not positional hooks: {using:?}"
    );
}

#[test]
fn requires_are_unique_and_top_level() {
    let wrong: Vec<String> = studio_requires()
        .into_iter()
        .flat_map(|(path, requires)| {
            requires
                .into_iter()
                .filter(|(_, static_)| !static_)
                .map(move |(required, _)| format!("{path}: require({required:?})"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "a require is a literal path at the module's top level, never inside a function \
         or computed (the module graph is read from the source):\n{}",
        wrong.join("\n")
    );
}

#[test]
fn host_bridge_access_requires_transport() {
    struct Reads(usize);
    impl asterune_luau_lang::ast::Visitor for Reads {
        fn expr(&mut self, expr: &asterune_luau_lang::ast::Expr) -> bool {
            if matches!(&expr.kind, asterune_luau_lang::ast::ExprKind::Name(name) if name.text == "StudioHost")
            {
                self.0 += 1;
            }
            true
        }
    }
    let mut wrong = Vec::new();
    for script in STUDIO.scripts() {
        if script.file.ends_with("/host/Transport.astra") {
            continue;
        }
        let parsed = asterune_luau_lang::parse(script.source.get());
        let mut reads = Reads(0);
        asterune_luau_lang::ast::walk_block(&mut reads, &parsed.chunk.block);
        if reads.0 > 0 {
            wrong.push(script.file);
        }
    }
    assert!(
        wrong.is_empty(),
        "StudioHost is read outside host/Transport: {wrong:?}"
    );
}

const SETTINGS_MENU_MODULES: &[&str] = &[
    "SettingsSchema",
    "Preferences",
    "SettingsBridge",
    "MenuCatalog",
    "MenuSettings",
];

#[test]
fn settings_menu_modules_pass_type_check() {
    let registry = registry();
    let core = registry.find("@asterune/core").expect("the core package");
    let mut next = 0;
    let program = program(core, &registry, &mut |_: &std::path::Path| {
        next += 1;
        DocId(next)
    });
    let env = asterune_luau_lang::api::shared_engine_env();
    let workspace = program.workspace(env, &|file| {
        asterune_platform::fs::read_to_string(file).expect("a readable module")
    });
    let mut found = Vec::new();
    let mut seen = 0;
    for document in program
        .own()
        .filter(|document| SETTINGS_MENU_MODULES.contains(&module_name(&document.name)))
    {
        seen += 1;
        found.extend(problems(&workspace, document.doc, &document.name));
    }
    assert_eq!(seen, SETTINGS_MENU_MODULES.len());
    assert!(
        found.is_empty(),
        "the settings menu does not check:\n{}",
        found.join("\n")
    );
}

#[test]
fn runtime_package_passes_type_check() {
    let (workspace, program, _) = studio_program_with(&[]);
    let runtime: Vec<_> = program
        .documents
        .iter()
        .filter(|document| document.package == "@asterune/runtime")
        .map(|document| (document.doc, document.name.clone()))
        .collect();
    assert!(runtime.len() >= 9, "the runtime's modules: {runtime:?}");
    let mut found = Vec::new();
    for (doc, path) in runtime {
        let analysis = workspace.analysis(doc).expect("checked");
        let source = workspace.document(doc).expect("a document").source.clone();
        let line_of = |at: u32| analysis.parsed.lines.position(at).line as usize + 1;
        found.extend(problems(&workspace, doc, &path));
        let escapes = asterune_luau_lang::escapes::escapes(&analysis.parsed)
            .into_iter()
            .chain(asterune_luau_lang::escapes::inferred(&analysis));
        for (span, escape) in escapes {
            let line = source
                .lines()
                .nth(line_of(span.start) - 1)
                .unwrap_or("")
                .trim()
                .to_owned();
            found.push(format!(
                "{path}:{}: {}: {line}",
                line_of(span.start),
                escape.code()
            ));
        }
    }
    assert!(
        found.is_empty(),
        "the runtime is not clean:\n{}",
        found.join("\n")
    );
}

fn contracts() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../engine/assets/studio/host/generated");
    [
        &crate::host::animation_contract(),
        &crate::host::animgraph_contract(),
        &crate::host::tasks_contract(),
        &crate::host::selection_contract(),
        &crate::host::lighting_contract(),
        &crate::host::geometry_contract(),
        &crate::host::image_view_contract(),
        &crate::host::texture_graph_contract(),
        &crate::host::bakes_contract(),
        &crate::host::lineage_contract(),
        &crate::host::curves_contract(),
        &crate::host::uvs_contract(),
        &crate::host::workspace_contract(),
        &crate::host::agents_contract(),
        &crate::host::project_menu_contract(),
        &crate::home::home_contract(),
        &crate::host::session_contract(),
        &crate::host::window_contract(),
        &crate::host::desktop_contract(),
        &crate::host::viewport_contract(),
        &crate::host::splash_contract(),
        &crate::host::profiler_contract(),
        &crate::host::debugger_contract(),
        &crate::host::document_contract(),
        &crate::host::rig_contract(),
        &crate::host::live_contract(),
        &crate::host::playtest_contract(),
        &crate::host::output_contract(),
        &crate::host::import_contract(),
        &crate::host::export_contract(),
        &crate::host::devices_contract(),
        &crate::host::code_contract(),
        &crate::host::language_contract(),
        &crate::host::assets_contract(),
        &crate::host::project_contract(),
        &crate::host::i18n_contract(),
        &crate::host::collaborate_text_contract(),
        &crate::host::collaborate_presence_contract(),
        &crate::host::collaborate_social_contract(),
        &crate::host::collaborate_history_contract(),
        &crate::host::collaborate_branch_contract(),
        &crate::host::collaborate_test_contract(),
        &crate::host::settings_contract(),
        &crate::host::terrain_contract(),
        &crate::host::foliage_contract(),
        &crate::host::plugins_contract(),
        &crate::host::packages_contract(),
        &crate::host::studio_events_contract(),
        &crate::updates_contract::updates_contract(),
        &crate::collaborate_contract::collaborate_contract(),
    ]
    .into_iter()
    .map(|(name, text)| {
        (
            root.join(format!("{name}Host.astra")).display().to_string(),
            text.clone(),
        )
    })
    .collect()
}

#[test]
fn host_contract_clients_are_current() {
    let update = asterune_env::UPDATE_HOST_CONTRACT.is_set();
    let mut stale = Vec::new();
    for (path, text) in contracts() {
        let on_disk = asterune_platform::fs::read_to_string(&path).unwrap_or_default();
        if on_disk != text {
            if update {
                asterune_platform::fs::write(&path, &text).expect("writing a generated client");
            } else {
                stale.push(path);
            }
        }
    }
    assert!(
        stale.is_empty(),
        "generated host clients are out of date (ASTERUNE_UPDATE_HOST_CONTRACT=1 rewrites them): {stale:?}"
    );
}

#[test]
fn generated_actions_module_passes_type_check() {
    use asterune_game_core::input_actions::{InputAssets, astra_actions_module};
    let mut assets = InputAssets::from_json(
        r#"{ "actions": { "Jump": { "type": "Button" }, "Move": { "type": "Vector2" },
             "Throttle": { "type": "Axis1" }, "Aim": { "type": "Vector3" } } }"#,
        None,
        "t",
    )
    .unwrap();
    assets.merge(
        InputAssets::from_json(
            r#"{ "actions": { "Sprint": { "type": "Button" } } }"#,
            Some("@asterune/character"),
            "t",
        )
        .unwrap(),
    );
    let module = astra_actions_module(&assets);
    let user = r#"--!strict
local Actions = require(script.Parent.Actions)
local jumping: boolean = Actions.Jump.Value
local move: Vector2 = Actions.Move.Value
local throttle: number = Actions.Throttle.Value
local aim: Vector3 = Actions.Aim.Value
local sprinting: boolean = Actions.AsteruneCharacter.Sprint.Held
Actions.Jump.Triggered:Connect(function(pressed: boolean) end)
local _ = { jumping, move, throttle, aim, sprinting }
"#;
    let mut builder = ProgramBuilder::new();
    let top = builder.root();
    let root = builder.folder(top, "Shared", "Folder");
    let actions = builder.script(root, "Actions", "ModuleScript", "Actions", &module);
    let using = builder.script(root, "UsesActions", "ModuleScript", "UsesActions", user);
    let workspace = builder.build(asterune_luau_lang::api::shared_engine_env());
    for (doc, name) in [(actions, "Actions"), (using, "UsesActions")] {
        let problems = problems(&workspace, doc, name);
        assert!(problems.is_empty(), "{problems:?}\n{module}");
    }
}
