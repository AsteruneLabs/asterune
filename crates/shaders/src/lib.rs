pub mod project;

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

pub const LIVE: bool = cfg!(live_shaders);

#[cfg(live_shaders)]
const LIVE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../render/src/shaders");

#[cfg(not(live_shaders))]
pub fn builtins() -> &'static [(&'static str, &'static str)] {
    include!(concat!(env!("OUT_DIR"), "/builtin_shaders.rs"))
}

#[cfg(live_shaders)]
pub fn builtins() -> &'static [(&'static str, &'static str)] {
    static LISTING: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    LISTING.get_or_init(|| {
        let root = std::path::Path::new(LIVE_ROOT);
        let mut found = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let entries = asterune_platform::fs::read_dir(&dir).unwrap_or_else(|error| {
                panic!(
                    "this development build reads its built-in shaders from {}: {error} \
                     (a distributed build embeds them: build with `--profile dist`)",
                    dir.display()
                )
            });
            for entry in entries.flatten() {
                let path = entry.path();
                if asterune_platform::fs::is_dir(&path) {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "wgsl") {
                    let id = path
                        .strip_prefix(root)
                        .unwrap()
                        .with_extension("")
                        .to_string_lossy()
                        .replace('\\', "/");
                    let text =
                        asterune_platform::fs::read_to_string(&path).unwrap_or_else(|error| {
                            panic!(
                                "failed to read the built-in shader {}: {error}",
                                path.display()
                            )
                        });
                    let id: &'static str = Box::leak(id.into_boxed_str());
                    let text: &'static str = Box::leak(text.into_boxed_str());
                    found.push((id, text));
                }
            }
        }
        found.sort_unstable_by_key(|(id, _)| *id);
        found
    })
}

pub fn source(id: &str) -> &'static str {
    builtin(id).unwrap_or_else(|| panic!("there is no built-in shader builtin://{id}"))
}

pub fn builtin_hash(id: &str) -> Option<String> {
    use sha2::Digest;
    builtin(id).map(|source| {
        let digest = sha2::Sha256::digest(source.as_bytes());
        let mut out = String::from("sha256:");
        for byte in digest {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    })
}

pub fn builtin(id: &str) -> Option<&'static str> {
    let id = id.strip_prefix("builtin://").unwrap_or(id);
    let builtins = builtins();
    builtins
        .binary_search_by_key(&id, |(name, _)| name)
        .ok()
        .map(|index| builtins[index].1)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderOverride {
    pub id: String,
    pub source: String,
    pub file: Option<std::path::PathBuf>,
}

pub fn read_mapping(path: &std::path::Path) -> anyhow::Result<Vec<ShaderOverride>> {
    use anyhow::Context;
    let text = asterune_platform::fs::read_to_string(path)
        .with_context(|| format!("failed to read the shader mapping {}", path.display()))?;
    let mapping: std::collections::BTreeMap<String, String> = serde_json::from_str(&text)
        .with_context(|| format!("{} is not a shader mapping", path.display()))?;
    let base = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    mapping
        .into_iter()
        .map(|(id, file)| {
            let file = base.join(file);
            let source = asterune_platform::fs::read_to_string(&file)
                .with_context(|| format!("failed to read {id}'s override {}", file.display()))?;
            Ok(ShaderOverride {
                id,
                source,
                file: Some(file),
            })
        })
        .collect()
}

pub fn with_overlay(mut project: Vec<ShaderOverride>) -> Vec<ShaderOverride> {
    let Some(path) = asterune_env::SHADER_OVERLAY.path() else {
        return project;
    };
    match read_mapping(&path) {
        Ok(overlay) => {
            let norm = |id: &str| id.strip_prefix("builtin://").unwrap_or(id).to_owned();
            project.retain(|item| !overlay.iter().any(|over| norm(&over.id) == norm(&item.id)));
            project.extend(overlay);
        }
        Err(error) => tracing::error!("shader overlay: {error:#}"),
    }
    project
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderProblem {
    pub id: String,
    pub file: Option<std::path::PathBuf>,
    pub line: Option<usize>,
    pub message: String,
}

impl std::fmt::Display for ShaderProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.file, self.line) {
            (Some(file), Some(line)) => write!(f, "{}:{line}: ", file.display())?,
            (Some(file), None) => write!(f, "{}: ", file.display())?,
            (None, Some(line)) => write!(f, "{} line {line}: ", self.id)?,
            (None, None) => write!(f, "{}: ", self.id)?,
        }
        write!(f, "{}", self.message)
    }
}

struct Applied {
    id: String,
    builtin: &'static str,
    source: Arc<str>,
    file: Option<std::path::PathBuf>,
}

#[derive(Default)]
pub struct ShaderSet {
    applied: Vec<Applied>,
    problems: Mutex<Vec<ShaderProblem>>,
    uses: Mutex<Vec<usize>>,
}

impl ShaderSet {
    pub fn new(overrides: Vec<ShaderOverride>) -> Self {
        let mut applied: Vec<Applied> = Vec::new();
        let mut problems = Vec::new();
        for item in overrides {
            let id = item.id.strip_prefix("builtin://").unwrap_or(&item.id);
            let Some(builtin) = builtin(id).filter(|text| !text.trim().is_empty()) else {
                problems.push(ShaderProblem {
                    id: item.id.clone(),
                    file: item.file.clone(),
                    line: None,
                    message: format!("there is no built-in shader builtin://{id} to override"),
                });
                continue;
            };
            if applied.iter().any(|seen| seen.id == id) {
                problems.push(ShaderProblem {
                    id: item.id.clone(),
                    file: item.file.clone(),
                    line: None,
                    message: format!(
                        "builtin://{id} is overridden twice; the project must name one file"
                    ),
                });
                continue;
            }
            applied.push(Applied {
                id: id.to_owned(),
                builtin,
                source: Arc::from(item.source.as_str()),
                file: item.file,
            });
        }
        let uses = vec![0; applied.len()];
        Self {
            applied,
            problems: Mutex::new(problems),
            uses: Mutex::new(uses),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.applied.is_empty()
    }

    pub fn ids(&self) -> Vec<String> {
        self.applied
            .iter()
            .map(|applied| format!("builtin://{}", applied.id))
            .collect()
    }

    pub fn problems(&self) -> Vec<ShaderProblem> {
        self.problems.lock().unwrap().clone()
    }

    pub fn uses(&self) -> Vec<(String, usize)> {
        self.applied
            .iter()
            .zip(self.uses.lock().unwrap().iter())
            .map(|(applied, uses)| (format!("builtin://{}", applied.id), *uses))
            .collect()
    }

    pub fn resolve<'a>(&self, source: Cow<'a, str>) -> Cow<'a, str> {
        if self.applied.is_empty() {
            return source;
        }
        let mut text = String::new();
        let mut regions: Vec<(usize, usize, usize)> = Vec::new();
        let mut rest: &str = &source;
        let mut touched = vec![false; self.applied.len()];
        'scan: while !rest.is_empty() {
            for (index, applied) in self.applied.iter().enumerate() {
                if rest.starts_with(applied.builtin) {
                    let start = text.len();
                    text.push_str(&applied.source);
                    regions.push((start, text.len(), index));
                    touched[index] = true;
                    rest = &rest[applied.builtin.len()..];
                    continue 'scan;
                }
            }
            let next = self
                .applied
                .iter()
                .filter_map(|applied| rest[1..].find(applied.builtin).map(|at| at + 1))
                .min()
                .unwrap_or(rest.len());
            text.push_str(&rest[..next]);
            rest = &rest[next..];
        }
        if regions.is_empty() {
            return source;
        }
        if let Err((at, message)) = check(&text) {
            let region = regions
                .iter()
                .find(|(start, end, _)| (*start..*end).contains(&at));
            let (id, file, line) = match region {
                Some((start, _, index)) => {
                    let applied = &self.applied[*index];
                    let line = text[*start..at].matches('\n').count() + 1;
                    (applied.id.clone(), applied.file.clone(), Some(line))
                }
                None => {
                    let index = regions[0].2;
                    (
                        self.applied[index].id.clone(),
                        self.applied[index].file.clone(),
                        None,
                    )
                }
            };
            let piece = region
                .is_none()
                .then(|| piece_at(&text, at, &regions))
                .flatten();
            let message = match piece {
                Some((piece, piece_line)) => format!(
                    "{message} (in builtin://{piece}, line {piece_line}, which reads what the override changed)"
                ),
                None => message,
            };
            let problem = ShaderProblem {
                id: format!("builtin://{id}"),
                file,
                line,
                message: format!("{message}; the built-in shader is used instead"),
            };
            tracing::error!("shader override: {problem}");
            let mut problems = self.problems.lock().unwrap();
            if !problems.contains(&problem) {
                problems.push(problem);
            }
            return source;
        }
        let mut uses = self.uses.lock().unwrap();
        for (index, touched) in touched.into_iter().enumerate() {
            if touched {
                uses[index] += 1;
            }
        }
        Cow::Owned(text)
    }
}

fn piece_at(
    text: &str,
    at: usize,
    regions: &[(usize, usize, usize)],
) -> Option<(&'static str, usize)> {
    builtins()
        .iter()
        .filter(|(_, piece)| piece.len() > 32)
        .find_map(|(id, piece)| {
            let mut from = 0;
            while let Some(found) = text[from..].find(piece) {
                let start = from + found;
                let end = start + piece.len();
                let in_override = regions.iter().any(|(s, e, _)| start < *e && *s < end);
                if (start..end).contains(&at) && !in_override {
                    return Some((*id, text[start..at].matches('\n').count() + 1));
                }
                from = start + 1;
            }
            None
        })
}

pub fn check(text: &str) -> Result<(), (usize, String)> {
    let module = naga::front::wgsl::parse_str(text).map_err(|error| {
        let at = error.labels().next().map_or(0, |(span, _)| {
            span.to_range().map_or(0, |range| range.start)
        });
        (at, error.message().to_owned())
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|error| {
        let at = error
            .spans()
            .next()
            .and_then(|(span, _)| span.to_range())
            .map_or(0, |range| range.start);
        (at, error.as_inner().to_string())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_shaders_match_sorted_directory() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../render/src/shaders");
        let mut on_disk = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in asterune_platform::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "wgsl") {
                    let id = path.strip_prefix(&root).unwrap().with_extension("");
                    let id = id.to_string_lossy().replace('\\', "/");
                    on_disk.push((id, asterune_platform::fs::read_to_string(&path).unwrap()));
                }
            }
        }
        on_disk.sort();
        let listed: Vec<(String, String)> = builtins()
            .iter()
            .map(|(id, text)| (id.to_string(), text.to_string()))
            .collect();
        assert!(
            listed == on_disk,
            "the listing differs from {}",
            root.display()
        );
        for (id, text) in &on_disk {
            assert_eq!(builtin(id), Some(text.as_str()), "{id}");
        }
        assert_eq!(
            builtin("builtin://post/tonemap"),
            Some(source("post/tonemap"))
        );
        assert!(builtin("post/nothing").is_none());
    }

    const PIECE: &str = "fn shade(x: f32) -> f32 { return x; }\n";
    const MAIN: &str =
        "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(shade(0.5)); }\n";

    fn set_with(source: &str) -> ShaderSet {
        let set = ShaderSet {
            applied: vec![Applied {
                id: "test/shade".into(),
                builtin: PIECE,
                source: Arc::from(source),
                file: Some("shaders/shade.wgsl".into()),
            }],
            ..ShaderSet::default()
        };
        *set.uses.lock().unwrap() = vec![0];
        set
    }

    #[test]
    fn override_replaces_all_builtin_occurrences() {
        let set = set_with("fn shade(x: f32) -> f32 { return x * 2.0; }\n");
        let source: &'static str = Box::leak(format!("{PIECE}{MAIN}{PIECE}").into_boxed_str());
        let doubled = set.resolve(Cow::Borrowed(source));
        assert_eq!(doubled, source, "an invalid result keeps the built-in");
        let set = set_with("fn shade(x: f32) -> f32 { return x * 2.0; }\n");
        let source: &'static str = Box::leak(format!("{PIECE}{MAIN}").into_boxed_str());
        let resolved = set.resolve(Cow::Borrowed(source));
        assert!(
            resolved.contains("x * 2.0") && !resolved.contains("return x; }"),
            "{resolved}"
        );
        assert_eq!(set.uses(), [("builtin://test/shade".to_owned(), 1)]);
        assert_eq!(
            set.resolve(Cow::Borrowed(MAIN)),
            MAIN,
            "no built-in, nothing to do"
        );
        assert!(set.problems().is_empty());
    }

    #[test]
    fn external_shader_error_identifies_failing_piece() {
        let set = ShaderSet::new(vec![ShaderOverride {
            id: "builtin://post/tonemap_curve".into(),
            source: "fn not_the_curve() {}\n".into(),
            file: Some("shaders/curve.wgsl".into()),
        }]);
        let source: &'static str = Box::leak(
            format!(
                "{}{}",
                builtin("post/tonemap_curve").unwrap(),
                builtin("post/tonemap").unwrap()
            )
            .into_boxed_str(),
        );
        assert_eq!(set.resolve(Cow::Borrowed(source)), source);
        let problems = set.problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        let said = problems[0].to_string();
        assert!(said.contains("in builtin://post/tonemap, line "), "{said}");
    }

    #[test]
    fn invalid_override_falls_back_and_reports_line() {
        let set = set_with("fn shade(x: f32) -> f32 {\n    return y;\n}\n");
        let source: &'static str = Box::leak(format!("{PIECE}{MAIN}").into_boxed_str());
        assert_eq!(
            set.resolve(Cow::Borrowed(source)),
            source,
            "the built-in is used instead"
        );
        let problems = set.problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].line, Some(2), "{}", problems[0]);
        assert!(
            problems[0].to_string().starts_with("shaders/shade.wgsl:2:"),
            "{}",
            problems[0]
        );
    }

    #[test]
    fn unknown_and_doubled_overrides_are_problems() {
        let set = ShaderSet::new(vec![
            ShaderOverride {
                id: "builtin://post/nothing".into(),
                source: String::new(),
                file: None,
            },
            ShaderOverride {
                id: "builtin://post/tonemap".into(),
                source: "a".into(),
                file: None,
            },
            ShaderOverride {
                id: "post/tonemap".into(),
                source: "b".into(),
                file: None,
            },
        ]);
        assert_eq!(set.ids(), ["builtin://post/tonemap"]);
        let problems = set.problems();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].message.contains("no built-in"));
        assert!(problems[1].message.contains("overridden twice"));
    }
}
