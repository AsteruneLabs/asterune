use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::i18n::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub work_tree: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    Branch(String),
    Detached(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Busy,
}

impl Operation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
            Self::Busy => "busy",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Merge => "A merge is in progress; commit or abort it",
            Self::Rebase => "A rebase is in progress; finish or abort it",
            Self::CherryPick => "A cherry-pick is in progress; finish or abort it",
            Self::Revert => "A revert is in progress; finish or abort it",
            Self::Busy => "index.lock is held; delete it if git is not running",
        }
    }
}

impl Repository {
    pub fn find(folder: &Path) -> Option<Self> {
        let start = folder
            .canonicalize()
            .map(asterune_fs::path::simplified)
            .unwrap_or_else(|_| folder.to_path_buf());
        for directory in start.ancestors() {
            let dot_git = directory.join(".git");
            let git_dir = if asterune_platform::fs::is_dir(&dot_git) {
                dot_git
            } else if asterune_platform::fs::is_file(&dot_git) {
                let text = asterune_platform::fs::read_to_string(&dot_git).ok()?;
                let pointed = text
                    .lines()
                    .find_map(|line| line.strip_prefix("gitdir:"))?
                    .trim();
                directory.join(pointed)
            } else {
                continue;
            };
            if !asterune_platform::fs::is_file(git_dir.join("HEAD")) {
                continue;
            }
            let common_dir = asterune_platform::fs::read_to_string(git_dir.join("commondir"))
                .ok()
                .map(|text| git_dir.join(text.trim()))
                .unwrap_or_else(|| git_dir.clone());
            return Some(Self {
                work_tree: directory.to_path_buf(),
                git_dir,
                common_dir,
            });
        }
        None
    }

    pub fn head(&self) -> Option<Head> {
        let text = asterune_platform::fs::read_to_string(self.git_dir.join("HEAD")).ok()?;
        let text = text.trim();
        if let Some(reference) = text.strip_prefix("ref:") {
            let reference = reference.trim();
            let name = reference.strip_prefix("refs/heads/").unwrap_or(reference);
            return Some(Head::Branch(name.to_owned()));
        }
        (text.len() >= 7).then(|| Head::Detached(text[..7].to_owned()))
    }

    pub fn operation(&self) -> Option<Operation> {
        let has = |name: &str| asterune_platform::fs::exists(self.git_dir.join(name));
        if has("rebase-merge") || has("rebase-apply") {
            Some(Operation::Rebase)
        } else if has("MERGE_HEAD") {
            Some(Operation::Merge)
        } else if has("CHERRY_PICK_HEAD") {
            Some(Operation::CherryPick)
        } else if has("REVERT_HEAD") {
            Some(Operation::Revert)
        } else if has("index.lock") {
            Some(Operation::Busy)
        } else {
            None
        }
    }

    pub fn exclude(&self, folder: &Path, files: &[&str]) -> Result<bool> {
        let folder = folder
            .canonicalize()
            .map(asterune_fs::path::simplified)
            .unwrap_or_else(|_| folder.to_path_buf());
        let relative = folder
            .strip_prefix(&self.work_tree)
            .unwrap_or(Path::new(""));
        let prefix: String = relative
            .components()
            .map(|part| format!("{}/", escape_pattern(&part.as_os_str().to_string_lossy())))
            .collect();
        let path = self.common_dir.join("info").join("exclude");
        let existing = asterune_platform::fs::read_to_string(&path).unwrap_or_default();
        let present: Vec<&str> = existing.lines().map(str::trim).collect();
        let missing: Vec<String> = files
            .iter()
            .map(|file| format!("/{prefix}{}", escape_pattern(file)))
            .filter(|line| !present.contains(&line.as_str()))
            .collect();
        if missing.is_empty() {
            return Ok(false);
        }
        let has_header = present.contains(&HEADER);
        let mut text = existing;
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        if !has_header {
            text.push_str(HEADER);
            text.push('\n');
        }
        for line in missing {
            text.push_str(&line);
            text.push('\n');
        }
        if let Some(parent) = path.parent() {
            asterune_platform::fs::create_dir_all(parent).with_context(|| {
                tr!(
                    "sync.errors.failed_create_parent",
                    parent = parent.display().to_string()
                )
            })?;
        }
        asterune_platform::fs::write(&path, text).with_context(|| {
            tr!(
                "export.errors.failed_write_path",
                path = path.display().to_string()
            )
        })?;
        Ok(true)
    }
}

const HEADER: &str = "# Asterune Studio: generated beside the scripts, rewritten on every edit";

fn escape_pattern(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (index, c) in name.chars().enumerate() {
        if matches!(c, '*' | '?' | '[' | '\\') || (index == 0 && matches!(c, '#' | '!')) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("git-{name}"))
    }

    #[test]
    fn nested_folder_finds_repo_and_branch() {
        let root = scratch("find");
        asterune_platform::fs::create_dir_all(root.join(".git")).unwrap();
        asterune_platform::fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/rounds\n")
            .unwrap();
        asterune_platform::fs::create_dir_all(root.join("game/scripts")).unwrap();
        let repository = Repository::find(&root.join("game/scripts")).expect("found from inside");
        assert_eq!(repository.work_tree, root);
        assert_eq!(
            repository.head(),
            Some(Head::Branch("feature/rounds".into()))
        );
        asterune_platform::fs::write(
            root.join(".git/HEAD"),
            "3f5e0c1d9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d\n",
        )
        .unwrap();
        assert_eq!(repository.head(), Some(Head::Detached("3f5e0c1".into())));
        let loose = root.join("game/loose");
        asterune_platform::fs::create_dir_all(loose.join(".git")).unwrap();
        assert_eq!(
            Repository::find(&loose).unwrap().work_tree,
            root,
            "passed over for the real one above"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn linked_worktree_state() {
        let root = scratch("worktree");
        let main = root.join("main/.git");
        asterune_platform::fs::create_dir_all(main.join("worktrees/second")).unwrap();
        asterune_platform::fs::write(main.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        asterune_platform::fs::write(
            main.join("worktrees/second/HEAD"),
            "ref: refs/heads/second\n",
        )
        .unwrap();
        asterune_platform::fs::write(main.join("worktrees/second/commondir"), "../..\n").unwrap();
        asterune_platform::fs::create_dir_all(root.join("second")).unwrap();
        asterune_platform::fs::write(
            root.join("second/.git"),
            format!("gitdir: {}\n", main.join("worktrees/second").display()),
        )
        .unwrap();

        let repository = Repository::find(&root.join("second")).unwrap();
        assert_eq!(repository.head(), Some(Head::Branch("second".into())));
        assert_eq!(repository.operation(), None);
        asterune_platform::fs::write(main.join("worktrees/second/MERGE_HEAD"), "abc\n").unwrap();
        assert_eq!(
            repository.operation(),
            Some(Operation::Merge),
            "the worktree's own merge"
        );
        assert_eq!(
            Repository::find(&root.join("main")).unwrap().operation(),
            None,
            "not the main checkout's"
        );

        assert!(
            repository
                .exclude(&root.join("second"), &["sourcemap.json"])
                .unwrap()
        );
        let exclude = asterune_platform::fs::read_to_string(main.join("info/exclude")).unwrap();
        assert!(
            exclude.lines().any(|line| line == "/sourcemap.json"),
            "{exclude}"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn git_operations_and_excludes() {
        let root = scratch("operations");
        asterune_platform::fs::create_dir_all(root.join(".git")).unwrap();
        asterune_platform::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let repository = Repository::find(&root).unwrap();
        for (marker, operation) in [
            ("MERGE_HEAD", Operation::Merge),
            ("CHERRY_PICK_HEAD", Operation::CherryPick),
            ("REVERT_HEAD", Operation::Revert),
            ("index.lock", Operation::Busy),
        ] {
            asterune_platform::fs::write(root.join(".git").join(marker), "").unwrap();
            assert_eq!(repository.operation(), Some(operation), "{marker}");
            asterune_platform::fs::remove_file(root.join(".git").join(marker)).unwrap();
        }
        asterune_platform::fs::create_dir_all(root.join(".git/rebase-merge")).unwrap();
        assert_eq!(repository.operation(), Some(Operation::Rebase));
        asterune_platform::fs::remove_dir_all(root.join(".git/rebase-merge")).unwrap();
        assert_eq!(repository.operation(), None);

        asterune_platform::fs::create_dir_all(root.join("my game [v2]/code")).unwrap();
        let folder = root.join("my game [v2]/code");
        assert!(repository.exclude(&folder, &["sourcemap.json"]).unwrap());
        assert!(
            !repository.exclude(&folder, &["sourcemap.json"]).unwrap(),
            "a second time writes nothing"
        );
        let exclude =
            asterune_platform::fs::read_to_string(root.join(".git/info/exclude")).unwrap();
        assert_eq!(
            exclude
                .lines()
                .filter(|line| line.contains("sourcemap.json"))
                .count(),
            1,
            "{exclude}"
        );
        assert!(
            exclude.contains("/my game \\[v2]/code/sourcemap.json"),
            "{exclude}"
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
