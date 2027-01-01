use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{builtin, builtin_hash};

pub const SHADERS_DIR: &str = "shaders";
pub const BASES_DIR: &str = "shaders/.base";
const BASES_FILE: &str = "shaders/.base/bases.json";

pub fn bare(id: &str) -> &str {
    id.strip_prefix("builtin://").unwrap_or(id)
}

pub fn full(id: &str) -> String {
    format!("builtin://{}", bare(id))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    pub sdk: String,
    pub hash: String,
}

fn read_bases(root: &Path) -> BTreeMap<String, Base> {
    let Ok(text) = asterune_platform::fs::read_to_string(root.join(BASES_FILE)) else {
        return BTreeMap::new();
    };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&text)
    else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(id, value)| {
            Some((
                id,
                Base {
                    sdk: value.get("sdk")?.as_str()?.to_owned(),
                    hash: value.get("hash")?.as_str()?.to_owned(),
                },
            ))
        })
        .collect()
}

fn write_bases(root: &Path, bases: &BTreeMap<String, Base>) -> Result<()> {
    let map: serde_json::Map<String, serde_json::Value> = bases
        .iter()
        .map(|(id, base)| {
            (
                id.clone(),
                serde_json::json!({ "sdk": base.sdk, "hash": base.hash }),
            )
        })
        .collect();
    let path = root.join(BASES_FILE);
    asterune_platform::fs::create_dir_all(path.parent().unwrap())?;
    asterune_platform::fs::write(&path, serde_json::to_string_pretty(&map)? + "\n")
        .with_context(|| path.display().to_string())
}

pub fn create_override(root: &Path, id: &str, sdk: &str) -> Result<String> {
    let id = bare(id);
    let Some(source) = builtin(id) else {
        bail!("there is no built-in shader builtin://{id} (asterune shaders list shows them)");
    };
    let relative = format!("{SHADERS_DIR}/{id}.wgsl");
    let file = root.join(&relative);
    if asterune_platform::fs::exists(&file) {
        bail!(
            "{} already exists; it is the project's, so it is not replaced",
            file.display()
        );
    }
    asterune_platform::fs::create_dir_all(file.parent().unwrap())?;
    asterune_platform::fs::write(&file, source).with_context(|| file.display().to_string())?;
    let base = root.join(BASES_DIR).join(format!("{id}.wgsl"));
    asterune_platform::fs::create_dir_all(base.parent().unwrap())?;
    asterune_platform::fs::write(&base, source).with_context(|| base.display().to_string())?;
    let mut bases = read_bases(root);
    bases.insert(
        full(id),
        Base {
            sdk: sdk.to_owned(),
            hash: builtin_hash(id).unwrap_or_default(),
        },
    );
    write_bases(root, &bases)?;
    Ok(relative)
}

pub fn forget_base(root: &Path, id: &str) -> Result<()> {
    let mut bases = read_bases(root);
    if bases.remove(&full(id)).is_some() {
        write_bases(root, &bases)?;
    }
    let base = root.join(BASES_DIR).join(format!("{}.wgsl", bare(id)));
    if asterune_platform::fs::exists(&base) {
        asterune_platform::fs::remove_file(base)?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    Current,
    UpstreamChanged {
        base: Base,
        base_text: Option<String>,
        upstream: String,
        ours: String,
    },
    Unrecorded,
    Gone,
}

pub fn standing(root: &Path, id: &str, file: &str) -> Result<Standing> {
    let Some(upstream) = builtin(id) else {
        return Ok(Standing::Gone);
    };
    let Some(base) = read_bases(root).remove(&full(id)) else {
        return Ok(Standing::Unrecorded);
    };
    if builtin_hash(id).as_deref() == Some(base.hash.as_str()) {
        return Ok(Standing::Current);
    }
    let ours_path = root.join(file);
    let ours = asterune_platform::fs::read_to_string(&ours_path)
        .with_context(|| ours_path.display().to_string())?;
    let base_text = asterune_platform::fs::read_to_string(
        root.join(BASES_DIR).join(format!("{}.wgsl", bare(id))),
    )
    .ok();
    Ok(Standing::UpstreamChanged {
        base,
        base_text,
        upstream: upstream.to_owned(),
        ours,
    })
}

pub fn rebase(root: &Path, id: &str, sdk: &str) -> Result<()> {
    let id = bare(id);
    let Some(source) = builtin(id) else {
        bail!("there is no built-in shader builtin://{id}");
    };
    let base = root.join(BASES_DIR).join(format!("{id}.wgsl"));
    asterune_platform::fs::create_dir_all(base.parent().unwrap())?;
    asterune_platform::fs::write(&base, source)?;
    let mut bases = read_bases(root);
    bases.insert(
        full(id),
        Base {
            sdk: sdk.to_owned(),
            hash: builtin_hash(id).unwrap_or_default(),
        },
    );
    write_bases(root, &bases)
}

pub fn diff(from: &str, to: &str, context: usize) -> String {
    let a: Vec<&str> = from.lines().collect();
    let b: Vec<&str> = to.lines().collect();
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut ops: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            ops.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            ops.push(('-', a[i]));
            i += 1;
        } else {
            ops.push(('+', b[j]));
            j += 1;
        }
    }
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| *kind != ' ')
        .map(|(index, _)| index)
        .collect();
    let mut out = String::new();
    let mut shown_to = 0;
    for &index in &changed {
        let start = index.saturating_sub(context).max(shown_to);
        let end = (index + context + 1).min(ops.len());
        if start > shown_to && shown_to > 0 {
            out.push_str("@@\n");
        }
        for (kind, line) in &ops[start..end.max(start)] {
            out.push(*kind);
            out.push_str(line);
            out.push('\n');
        }
        shown_to = shown_to.max(end);
    }
    out
}

pub fn three_way(base: &str, upstream: &str, ours: &str) -> String {
    format!(
        "--- what the engine changed (base → this SDK)\n{}\n--- what the project changed (base → its file)\n{}",
        diff(base, upstream, 2),
        diff(base, ours, 2)
    )
}

pub fn read_overrides(
    root: &Path,
    shaders: &BTreeMap<String, String>,
) -> Result<Vec<crate::ShaderOverride>> {
    shaders
        .iter()
        .map(|(id, file)| {
            let path: PathBuf = root.join(file);
            let source = asterune_platform::fs::read_to_string(&path)
                .with_context(|| format!("{id}'s override {}", path.display()))?;
            Ok(crate::ShaderOverride {
                id: id.clone(),
                source,
                file: Some(path),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "asterune-shaders-{tag}-{}-{}",
            std::process::id(),
            asterune_platform::time::SystemTime::now()
                .duration_since(asterune_platform::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn new_override_copies_builtin_and_records_base() {
        let root = scratch("create");
        let file = create_override(&root, "builtin://post/tonemap", "26.1").unwrap();
        assert_eq!(file, "shaders/post/tonemap.wgsl");
        assert_eq!(
            asterune_platform::fs::read_to_string(root.join(&file)).unwrap(),
            builtin("post/tonemap").unwrap()
        );
        assert_eq!(
            standing(&root, "builtin://post/tonemap", &file).unwrap(),
            Standing::Current
        );
        assert!(create_override(&root, "post/tonemap", "26.1").is_err());
        assert!(create_override(&root, "post/nothing", "26.1").is_err());
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn builtin_upgrade_reports_both_change_sets() {
        let root = scratch("upgrade");
        let file = create_override(&root, "post/tonemap", "2025.9").unwrap();
        let old = builtin("post/tonemap")
            .unwrap()
            .replacen("fn ", "fn  ", 1)
            .replace("LOCAL_GRID_W: f32 = 128.0", "LOCAL_GRID_W: f32 = 96.0");
        asterune_platform::fs::write(root.join(BASES_DIR).join("post/tonemap.wgsl"), &old).unwrap();
        let mut bases = read_bases(&root);
        bases.get_mut("builtin://post/tonemap").unwrap().hash = "sha256:old".into();
        write_bases(&root, &bases).unwrap();
        let ours = format!("{old}\n// the project's change\n");
        asterune_platform::fs::write(root.join(&file), &ours).unwrap();
        let Standing::UpstreamChanged {
            base,
            base_text,
            upstream,
            ours,
        } = standing(&root, "post/tonemap", &file).unwrap()
        else {
            panic!("the engine's built-in changed");
        };
        assert_eq!(base.sdk, "2025.9");
        let view = three_way(&base_text.unwrap(), &upstream, &ours);
        assert!(view.contains("+const LOCAL_GRID_W: f32 = 128.0"), "{view}");
        assert!(view.contains("+// the project's change"), "{view}");
        rebase(&root, "post/tonemap", "26.1").unwrap();
        assert_eq!(
            standing(&root, "post/tonemap", &file).unwrap(),
            Standing::Current
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn diff_includes_changed_lines_with_context() {
        let diff = diff("a\nb\nc\nd\ne\nf\ng\n", "a\nb\nc\nD\ne\nf\ng\n", 1);
        assert_eq!(diff, " c\n-d\n+D\n e\n");
    }
}
