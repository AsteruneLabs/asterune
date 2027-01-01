use std::path::Path;

use asterune_game_core::scripting;
use asterune_luau_lang::api;
use asterune_project_assets::assets::icons::VECTOR_SOURCES;
use serde_json::{Value, json};

use super::manifest::{self, API_VERSION, Manifest};
use super::scaffold::{TYPES_INSTANCE, TYPES_STUDIO, TYPES_TEST, TYPES_UI};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Note => "note",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub severity: Severity,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub message: String,
}

impl Finding {
    fn new(
        severity: Severity,
        file: Option<&str>,
        line: Option<u32>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            file: file.map(str::to_owned),
            line,
            message: message.into(),
        }
    }

    pub fn location(&self) -> Option<String> {
        let file = self.file.as_ref()?;
        Some(match self.line {
            Some(line) => format!("{file}:{line}"),
            None => file.clone(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Validation {
    pub manifest: Option<Manifest>,
    pub files: usize,
    pub specs: usize,
    pub findings: Vec<Finding>,
}

impl Validation {
    pub fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|finding| finding.severity == severity)
            .count()
    }

    pub fn passed(&self, strict: bool) -> bool {
        self.count(Severity::Error) == 0 && (!strict || self.count(Severity::Warning) == 0)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.manifest.as_ref().map(|manifest| manifest.id.clone()),
            "name": self.manifest.as_ref().map(|manifest| manifest.name.clone()),
            "version": self.manifest.as_ref().map(|manifest| manifest.version.clone()),
            "api": self.manifest.as_ref().map(|manifest| manifest.api),
            "files": self.files,
            "specs": self.specs,
            "errors": self.count(Severity::Error),
            "warnings": self.count(Severity::Warning),
            "findings": self.findings.iter().map(|finding| json!({
                "severity": finding.severity.name(),
                "file": finding.file,
                "line": finding.line,
                "message": finding.message,
            })).collect::<Vec<_>>(),
        })
    }
}

const API_MODULES: &[&str] = &["@studio", "@studio/ui"];

fn requires(source: &str) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let code = line.split("--").next().unwrap_or_default();
        let mut rest = code;
        while let Some(at) = rest.find("require(") {
            rest = &rest[at + "require(".len()..];
            let trimmed = rest.trim_start();
            let Some(quote) = trimmed.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            let inner = &trimmed[1..];
            if let Some(end) = inner.find(quote) {
                found.push((index as u32 + 1, inner[..end].to_owned()));
            }
        }
    }
    found
}

fn check_requires(
    validation: &mut Validation,
    sources: &std::collections::BTreeMap<String, String>,
) {
    for (file, source) in sources {
        let test = file.starts_with("tests/");
        for (line, path) in requires(source) {
            if path.starts_with("@studio") {
                if API_MODULES.contains(&path.as_str()) || (test && path == "@studio/test") {
                    continue;
                }
                let message = if path == "@studio/test" {
                    "Only test files under tests/ can require @studio/test".to_owned()
                } else {
                    format!(
                        "Unknown plugin API module {path}. Use \"@studio\" or \"@studio/ui\". Tests can also use \"@studio/test\""
                    )
                };
                validation.findings.push(Finding::new(
                    Severity::Error,
                    Some(file),
                    Some(line),
                    message,
                ));
                continue;
            }
            if !(path.starts_with("./") || path.starts_with("../") || path.starts_with("@self/")) {
                validation.findings.push(Finding::new(
                    Severity::Error,
                    Some(file),
                    Some(line),
                    format!("Invalid module path in require(\"{path}\"). Start the path with ./, ../, or @self/"),
                ));
                continue;
            }
            if resolve(file, &path).is_some_and(|candidates| {
                candidates.iter().any(|target| sources.contains_key(target))
            }) {
                continue;
            }
            validation.findings.push(Finding::new(
                Severity::Error,
                Some(file),
                Some(line),
                format!("Plugin module not found: require(\"{path}\")"),
            ));
        }
    }
}

fn resolve(from: &str, spec: &str) -> Option<Vec<String>> {
    let module = from
        .strip_suffix(".astra")
        .or_else(|| from.strip_suffix(".lua"))
        .unwrap_or(from);
    let module = if module == "init" {
        ""
    } else {
        module.strip_suffix("/init").unwrap_or(module)
    };
    let mut base: Vec<&str> = module.split('/').filter(|part| !part.is_empty()).collect();
    let rest = if let Some(rest) = spec.strip_prefix("@self/") {
        rest
    } else if let Some(rest) = spec.strip_prefix("./") {
        base.pop();
        rest
    } else {
        base.pop();
        spec
    };
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                base.pop()?;
            }
            part => base.push(part),
        }
    }
    let path = base.join("/");
    let candidates = if path.is_empty() {
        vec!["init.astra".to_owned(), "init.lua".to_owned()]
    } else {
        vec![
            format!("{path}.astra"),
            format!("{path}.lua"),
            format!("{path}/init.astra"),
            format!("{path}/init.lua"),
        ]
    };
    Some(candidates)
}

fn plugin_workspace(
    sources: &std::collections::BTreeMap<String, String>,
) -> (
    asterune_luau_lang::Workspace,
    Vec<(asterune_luau_lang::DocId, String)>,
) {
    use asterune_luau_lang::{DocId, Workspace};
    let mut workspace = Workspace::new(api::shared_engine_env());
    workspace.resolve_files(true);
    for (doc, file, _, source) in sdk_packages() {
        workspace.set_package(doc, file, &source);
    }
    let mut documents = Vec::new();
    for (index, (file, source)) in sources.iter().enumerate() {
        let doc = DocId(100 + index as u32);
        workspace.set_document(doc, file.clone(), source);
        documents.push((doc, file.clone()));
    }
    (workspace, documents)
}

fn sdk_packages() -> [(
    asterune_luau_lang::DocId,
    &'static str,
    &'static str,
    String,
); 4] {
    use asterune_luau_lang::DocId;
    [
        (
            DocId(1),
            "@studio",
            ".asterune/astra/packages/@asterune/studio-api/init.astra",
            TYPES_STUDIO
                .replace("require(\"@self/ui\")", "require(\"@studio/ui\")")
                .replace(
                    "require(\"@self/instance\")",
                    "require(\"@studio/instance\")",
                ),
        ),
        (
            DocId(2),
            "@studio/ui",
            ".asterune/astra/packages/@asterune/studio-api/ui.astra",
            TYPES_UI.replace("require(\"./instance\")", "require(\"@studio/instance\")"),
        ),
        (
            DocId(3),
            "@studio/test",
            ".asterune/astra/packages/@asterune/studio-api/test.astra",
            TYPES_TEST.to_owned(),
        ),
        (
            DocId(4),
            "@studio/instance",
            ".asterune/astra/packages/@asterune/studio-api/instance.astra",
            TYPES_INSTANCE.to_owned(),
        ),
    ]
}

fn check_types(validation: &mut Validation, sources: &std::collections::BTreeMap<String, String>) {
    use asterune_luau_lang::{LineIndex, Severity as Level};
    let (workspace, documents) = plugin_workspace(sources);
    for (doc, file) in documents {
        let Some(analysis) = workspace.analysis(doc) else {
            continue;
        };
        let lines = LineIndex::new(&sources[&file]);
        for diagnostic in &analysis.diagnostics {
            if !matches!(diagnostic.severity, Level::Error | Level::Warning) {
                continue;
            }
            let line = lines.position(diagnostic.span.start).line + 1;
            validation.findings.push(Finding::new(
                Severity::Warning,
                Some(&file),
                Some(line),
                diagnostic.message.clone(),
            ));
        }
    }
}

pub fn escapes(root: &Path) -> Result<Vec<Finding>, String> {
    use asterune_luau_lang::{LineIndex, Severity as Level, escapes};
    let sources = super::read_sources(root)?;
    let (workspace, documents) = plugin_workspace(&sources);
    let stubs = sdk_packages().map(|(doc, _, file, source)| (doc, file.to_owned(), source));
    let plugin = documents
        .into_iter()
        .map(|(doc, file)| (doc, file.clone(), sources[&file].clone()));
    let mut findings = Vec::new();
    for (doc, file, source) in stubs.into_iter().chain(plugin) {
        let Some(analysis) = workspace.analysis(doc) else {
            continue;
        };
        let lines = LineIndex::new(&source);
        let line = |span: asterune_luau_lang::Span| lines.position(span.start).line + 1;
        if doc.0 < 100 {
            for diagnostic in &analysis.diagnostics {
                if matches!(diagnostic.severity, Level::Error | Level::Warning) {
                    let at = Some(line(diagnostic.span));
                    findings.push(Finding::new(
                        Severity::Warning,
                        Some(&file),
                        at,
                        diagnostic.message.clone(),
                    ));
                }
            }
        }
        let found = escapes::escapes(&analysis.parsed)
            .into_iter()
            .chain(escapes::inferred(&analysis));
        for (span, escape) in found {
            findings.push(Finding::new(
                Severity::Warning,
                Some(&file),
                Some(line(span)),
                escape.code(),
            ));
        }
    }
    Ok(findings)
}

fn is_icon(name: &str) -> bool {
    VECTOR_SOURCES.iter().any(|(icon, _)| *icon == name)
}

fn icons_like(name: &str) -> Vec<&'static str> {
    let stem = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    let words: Vec<&str> = stem.split('-').filter(|word| word.len() >= 3).collect();
    let mut found: Vec<&'static str> = VECTOR_SOURCES
        .iter()
        .map(|(icon, _)| *icon)
        .filter(|icon| {
            let other = icon.rsplit('/').next().unwrap_or(icon);
            words
                .iter()
                .any(|word| other.contains(&word[..word.len().min(5)]))
        })
        .collect();
    found.sort_by_key(|icon| (icon.len(), *icon));
    found.truncate(3);
    found
}

fn unknown_icon(name: &str) -> String {
    let like = icons_like(name);
    let hint = if like.is_empty() {
        String::from("Use an icon from engine/assets/icons, e.g. \"class/puzzle-piece\"")
    } else {
        format!(
            "did you mean {}?",
            like.iter()
                .map(|icon| format!("\"{icon}\""))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!("\"{name}\" is not a Studio icon (falling back to default); {hint}")
}

fn check_icons(
    validation: &mut Validation,
    manifest: &Manifest,
    sources: &std::collections::BTreeMap<String, String>,
) {
    if let Some(icon) = &manifest.icon
        && !is_icon(icon)
    {
        validation.findings.push(Finding::new(
            Severity::Warning,
            Some(manifest::FILE),
            None,
            unknown_icon(icon),
        ));
    }
    for (file, source) in sources {
        for (index, line) in source.lines().enumerate() {
            let code = line.split("--").next().unwrap_or_default();
            let mut rest = code;
            while let Some(at) = rest.find("icon") {
                rest = &rest[at + 4..];
                let after = rest.trim_start();
                let Some(after) = after.strip_prefix('=') else {
                    continue;
                };
                let after = after.trim_start();
                let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                    continue;
                };
                let inner = &after[1..];
                let Some(end) = inner.find(quote) else {
                    continue;
                };
                let name = &inner[..end];
                if !name.is_empty() && !name.contains('{') && !is_icon(name) {
                    validation.findings.push(Finding::new(
                        Severity::Warning,
                        Some(file),
                        Some(index as u32 + 1),
                        unknown_icon(name),
                    ));
                }
            }
        }
    }
}

fn check_stubs(validation: &mut Validation, root: &Path) {
    if root.ancestors().any(|dir| {
        asterune_platform::fs::is_file(dir.join("engine/assets/studio/plugins/types/package.json"))
    }) {
        return;
    }
    let dir = root.join(super::scaffold::api_dir());
    let shown = super::scaffold::api_dir()
        .to_string_lossy()
        .replace('\\', "/");
    if !asterune_platform::fs::is_dir(&dir) {
        validation.findings.push(Finding::new(
            Severity::Note,
            None,
            None,
            format!("Plugin API types missing from {shown}. Run `asterune-studio plugin types <folder>` to enable completion and type checking"),
        ));
        return;
    }
    for (name, current) in super::scaffold::API_FILES {
        let relative = format!("{shown}/{name}");
        match asterune_platform::fs::read_to_string(dir.join(name)) {
            Ok(text) if text.replace("\r\n", "\n") == current => {}
            Ok(_) => validation.findings.push(Finding::new(
                Severity::Warning,
                Some(&relative),
                None,
                "Plugin API types differ from this Studio version. Select Update types in Plugins or run `asterune-studio plugin types <folder>`",
            )),
            Err(_) => validation.findings.push(Finding::new(
                Severity::Note,
                Some(&relative),
                None,
                "Missing type file. Run `asterune-studio plugin types <folder>` to generate it",
            )),
        }
    }
}

pub fn validate(root: &Path) -> Validation {
    let mut validation = Validation::default();
    let manifest_path = root.join(manifest::FILE);
    let text = match asterune_platform::fs::read_to_string(&manifest_path) {
        Ok(text) => text,
        Err(_) => {
            validation.findings.push(Finding::new(
                Severity::Error,
                Some(manifest::FILE),
                None,
                format!("Cannot read package.json in {}", root.display()),
            ));
            return validation;
        }
    };
    let manifest = match manifest::parse(&text) {
        Ok(manifest) => manifest,
        Err(problem) => {
            validation.findings.push(Finding::new(
                Severity::Error,
                Some(manifest::FILE),
                None,
                problem,
            ));
            return validation;
        }
    };
    for warning in &manifest.warnings {
        validation.findings.push(Finding::new(
            Severity::Warning,
            Some(manifest::FILE),
            None,
            warning.clone(),
        ));
    }
    let declared = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .is_some_and(|json| json["editor"].get("api").is_some());
    if !declared {
        validation.findings.push(Finding::new(
            Severity::Note,
            Some(manifest::FILE),
            None,
            format!("Missing editor.api. Add \"api\": {API_VERSION} to \"editor\" so older Studio versions can detect incompatible plugins before loading them"),
        ));
    } else if manifest.api < API_VERSION {
        validation.findings.push(Finding::new(
            Severity::Note,
            Some(manifest::FILE),
            None,
            format!("Plugin targets API {}. Studio API {API_VERSION} supports this version without changes", manifest.api),
        ));
    }

    let sources = match super::read_sources(root) {
        Ok(sources) => sources,
        Err(problem) => {
            validation
                .findings
                .push(Finding::new(Severity::Error, None, None, problem));
            validation.manifest = Some(manifest);
            return validation;
        }
    };
    let tests = super::read_tests(root).unwrap_or_default();
    let main = manifest.main.replace('\\', "/");
    if !sources.contains_key(&main) {
        validation.findings.push(Finding::new(
            Severity::Error,
            Some(manifest::FILE),
            None,
            format!("entry module {main} not found (configured by editor.main, default editor/init.astra)"),
        ));
    }
    validation.files = sources.len() + tests.len();
    validation.specs = tests.keys().filter(|path| super::is_spec(path)).count();

    let mut all = sources.clone();
    all.extend(tests);
    let mut compiled = true;
    for (file, source) in &all {
        for problem in scripting::analyze_script_source(source) {
            compiled = false;
            validation.findings.push(Finding::new(
                Severity::Error,
                Some(file),
                Some(problem.line as u32 + 1),
                problem.message,
            ));
        }
    }
    check_requires(&mut validation, &all);
    check_icons(&mut validation, &manifest, &all);
    if compiled {
        check_types(&mut validation, &all);
    }
    check_stubs(&mut validation, root);
    validation.findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    validation.manifest = Some(manifest);
    validation
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = asterune_testkit::scratch_path("plugin-validate");
        for (path, text) in files {
            let path = dir.join(path);
            asterune_platform::fs::create_dir_all(path.parent().unwrap()).unwrap();
            asterune_platform::fs::write(path, text).unwrap();
        }
        dir
    }

    const MANIFEST: &str = r#"{ "name": "@acme/check", "version": "1.0.0", "asterune": "*", "roles": ["editor"], "editor": { "name": "Check", "api": 2 } }"#;

    #[test]
    fn valid_plugin_discovers_specs() {
        let dir = folder(&[
            ("package.json", MANIFEST),
            (
                "editor/init.astra",
                "local Studio = require(\"@studio\")\nlocal Util = require(\"@self/Util\")\nreturn function(plugin: Studio.Plugin)\n\tplugin:command({ id = \"go\", title = \"Go\", run = function() print(Util.double(2)) end })\nend\n",
            ),
            (
                "editor/Util.astra",
                "return { double = function(x: number): number return x * 2 end }\n",
            ),
            (
                "tests/go.spec.astra",
                "local T = require(\"@studio/test\")\nlocal Util = require(\"../editor/Util\")\nT.it(\"doubles\", function() T.expect(Util.double(2)).toBe(4) end)\n",
            ),
        ]);
        crate::plugins::scaffold::write_types(&dir).unwrap();
        let validation = validate(&dir);
        let _ = asterune_platform::fs::remove_dir_all(&dir);
        assert!(validation.findings.is_empty(), "{:#?}", validation.findings);
        assert_eq!((validation.files, validation.specs), (3, 1));
        assert!(validation.passed(true));
    }

    #[test]
    fn validation_reports_all_type_escapes() {
        let dir = folder(&[
            ("package.json", MANIFEST),
            (
                "editor/init.astra",
                "local Studio = require(\"@studio\")\nlocal loose: any = 1\nlocal cast = loose :: number\nlocal lost = loose.field\nreturn function(plugin: Studio.Plugin)\n\tprint(cast, lost)\nend\n",
            ),
        ]);
        crate::plugins::scaffold::write_types(&dir).unwrap();
        let validation = validate(&dir);
        let found = escapes(&dir).unwrap();
        let _ = asterune_platform::fs::remove_dir_all(&dir);
        assert!(
            validation.findings.is_empty(),
            "authors are not held to it: {:#?}",
            validation.findings
        );
        let named: Vec<(Option<u32>, &str)> = found
            .iter()
            .map(|finding| (finding.line, finding.message.as_str()))
            .collect();
        assert_eq!(
            named,
            [
                (Some(2), "explicit-any"),
                (Some(3), "type-assertion"),
                (Some(4), "inferred-any")
            ],
            "{found:#?}"
        );
    }

    #[test]
    fn static_validation_detects_plugin_errors() {
        let dir = folder(&[
            (
                "package.json",
                r#"{ "name": "@acme/check", "version": "1.0.0", "asterune": "*", "roles": ["editor"], "editor": { "name": "Check" } }"#,
            ),
            (
                "editor/init.astra",
                "local Missing = require(\"./Missing\")\nlocal Test = require(\"@studio/test\")\nlocal Bad = require(\"Util\")\nreturn function(plugin)\n\tplugin:command({ id = \"go\", title = \"Go\", run = function() end })\nend\n",
            ),
            ("editor/Broken.astra", "local x = \nreturn x\n"),
            (
                "editor/Ui.astra",
                "return { icon = \"class/sparkles\", other = { icon = \"class/puzzle-piece\" } }\n",
            ),
            (
                ".asterune/astra/packages/@asterune/studio-api/init.astra",
                "-- an old copy\n",
            ),
        ]);
        let validation = validate(&dir);
        let _ = asterune_platform::fs::remove_dir_all(&dir);
        let has = |severity: Severity, file: &str, line: Option<u32>, text: &str| {
            validation.findings.iter().any(|finding| {
                finding.severity == severity
                    && finding.file.as_deref() == Some(file)
                    && finding.line == line
                    && finding.message.contains(text)
            })
        };
        assert!(
            has(Severity::Error, "editor/Broken.astra", Some(2), ""),
            "{:#?}",
            validation.findings
        );
        assert!(
            has(
                Severity::Error,
                "editor/init.astra",
                Some(1),
                "Plugin module not found"
            ),
            "{:#?}",
            validation.findings
        );
        assert!(
            has(
                Severity::Error,
                "editor/init.astra",
                Some(2),
                "Only test files under tests/"
            ),
            "{:#?}",
            validation.findings
        );
        assert!(
            has(
                Severity::Error,
                "editor/init.astra",
                Some(3),
                "Invalid module path"
            ),
            "{:#?}",
            validation.findings
        );
        assert!(
            has(Severity::Note, "package.json", None, "\"api\": 2"),
            "{:#?}",
            validation.findings
        );
        assert!(
            has(
                Severity::Warning,
                ".asterune/astra/packages/@asterune/studio-api/init.astra",
                None,
                "Plugin API types differ"
            ),
            "{:#?}",
            validation.findings
        );
        assert!(
            has(
                Severity::Warning,
                "editor/Ui.astra",
                Some(1),
                "\"class/sparkles\" is not a Studio icon"
            ),
            "{:#?}",
            validation.findings
        );
        assert_eq!(
            validation
                .findings
                .iter()
                .filter(|finding| finding.message.contains("not a Studio icon"))
                .count(),
            1,
            "{:#?}",
            validation.findings
        );
        assert!(!validation.passed(false));
    }

    #[test]
    fn invalid_manifest_stops_validation() {
        let dir = folder(&[(
            "package.json",
            r#"{ "version": "1.0.0", "asterune": "*", "roles": ["editor"] }"#,
        )]);
        let validation = validate(&dir);
        let _ = asterune_platform::fs::remove_dir_all(&dir);
        assert_eq!(validation.findings.len(), 1, "{:#?}", validation.findings);
        assert_eq!(validation.findings[0].severity, Severity::Error);
        assert_eq!(validation.findings[0].file.as_deref(), Some("package.json"));
    }
}
