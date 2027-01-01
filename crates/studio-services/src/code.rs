pub mod analyzer;
pub mod debugger;
pub mod files;
pub mod gdb;
pub mod toolchain;
pub mod trust;
#[cfg(all(windows, target_arch = "x86_64"))]
pub mod windows_debugger;

use asterune_platform::time::{Duration, Instant};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use asterune_build::native::{self, NativeProject, Role, Sdk};

pub use files::{CodeFiles, is_code};

use analyzer::Analyzer;
use toolchain::Toolchain;

const ASK_FOR: Duration = Duration::from_secs(20);

pub struct Ask {
    key: String,
    id: i64,
    answer: mpsc::Receiver<Result<serde_json::Value, String>>,
    since: Instant,
}

pub enum Asked {
    Answer(Result<serde_json::Value, String>),
    Pending,
}

pub struct Install {
    pub what: &'static str,
    answer: mpsc::Receiver<Result<(), String>>,
}

#[derive(Default)]
pub struct CodeState {
    root: Option<PathBuf>,
    pub files: Option<CodeFiles>,
    pub live: HashMap<u64, String>,
    pub analyzer: Option<Analyzer>,
    pub analyzer_problem: Option<String>,
    pub analyzer_off: bool,
    toolchain: Option<(Instant, Toolchain)>,
    pub install: Option<Install>,
    pub install_problem: Option<String>,
    pub revision: u64,
    told: u64,
    pub semantic: HashMap<u64, Semantic>,
    pub debuggers: std::collections::BTreeMap<String, Box<dyn debugger::NativeDebugger>>,
    pub attaching: std::collections::BTreeMap<String, debugger::Attaching>,
    pub debugger_problem: Option<String>,
    pub asks: HashMap<&'static str, Ask>,
    starting: Option<mpsc::Receiver<anyhow::Result<Analyzer>>>,
    pub watch: CodeWatch,
    pub history: HashMap<u64, FileStep>,
    pub refactor: Option<(String, serde_json::Value)>,
    pub actions: Vec<serde_json::Value>,
    pub analysis_role: Option<Role>,
    pub role_check: Option<crate::tasks::Spawned<Vec<(Role, native::Diagnostic)>>>,
    pub role_diagnostics: Vec<(Role, native::Diagnostic)>,
    pub test_run: Option<crate::tasks::Spawned<()>>,
    pub test_cases: std::sync::Arc<TestCases>,
    pub test_filter: Option<String>,
    pub test_problem: Option<String>,
}

#[derive(Debug, Default)]
pub struct TestCases {
    list: std::sync::Mutex<Vec<native::TestCase>>,
    changed: std::sync::atomic::AtomicBool,
}

impl TestCases {
    pub fn begin(&self, roles: &[Role], filter: Option<&str>) {
        self.edit(|list| {
            list.retain(|case| {
                filter.is_some() && !(roles.contains(&case.role) && covers(filter, case))
            });
        });
    }

    pub fn finish(&self, role: Role, filter: Option<&str>, found: Vec<native::TestCase>) {
        self.edit(|list| {
            list.retain(|case| case.role != role || !covers(filter, case));
            list.extend(found);
        });
    }

    pub fn edit(&self, edit: impl FnOnce(&mut Vec<native::TestCase>)) {
        edit(&mut self.locked());
        self.changed
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn list(&self) -> Vec<native::TestCase> {
        self.locked().clone()
    }

    pub fn take_changed(&self) -> bool {
        self.changed
            .swap(false, std::sync::atomic::Ordering::AcqRel)
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, Vec<native::TestCase>> {
        self.list
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn covers(filter: Option<&str>, case: &native::TestCase) -> bool {
    filter.is_none_or(|filter| case.name.contains(filter)) || case.name == native::WHOLE_RUN
}

#[derive(Clone, Debug, Default)]
pub struct FileStep {
    pub files: Vec<(PathBuf, Option<Vec<u8>>, Option<Vec<u8>>)>,
}

impl FileStep {
    pub fn between(
        before: &std::collections::BTreeMap<PathBuf, Vec<u8>>,
        after: &std::collections::BTreeMap<PathBuf, Vec<u8>>,
    ) -> Self {
        let mut files = Vec::new();
        for (path, was) in before {
            match after.get(path) {
                Some(now) if now == was => {}
                now => files.push((path.clone(), Some(was.clone()), now.cloned())),
            }
        }
        for (path, now) in after {
            if !before.contains_key(path) {
                files.push((path.clone(), None, Some(now.clone())));
            }
        }
        Self { files }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn apply(&self, undo: bool) -> std::io::Result<Vec<PathBuf>> {
        let edited: Vec<String> = self
            .files
            .iter()
            .filter(|(path, before, after)| {
                let expected = if undo { after } else { before };
                asterune_platform::fs::read(path).ok() != *expected
            })
            .map(|(path, ..)| {
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
            })
            .collect();
        if !edited.is_empty() {
            return Err(std::io::Error::other(format!(
                "Files changed since this edit: {}. No changes applied. Resolve the differences manually",
                edited.join(", ")
            )));
        }
        let mut written = Vec::new();
        for (path, before, after) in &self.files {
            let target = if undo { before } else { after };
            if target.is_none() && asterune_platform::fs::exists(path) {
                asterune_platform::fs::remove_file(path)?;
                let mut folder = path.parent();
                while let Some(dir) = folder {
                    if asterune_platform::fs::remove_dir(dir).is_err() {
                        break;
                    }
                    folder = dir.parent();
                }
                written.push(path.clone());
            }
        }
        for (path, before, after) in &self.files {
            let target = if undo { before } else { after };
            if let Some(bytes) = target {
                if let Some(parent) = path.parent() {
                    asterune_platform::fs::create_dir_all(parent)?;
                }
                crate::atomic_file::write(path, bytes).map_err(std::io::Error::other)?;
                written.push(path.clone());
            }
        }
        Ok(written)
    }
}

#[derive(Default)]
pub struct CodeWatch {
    seen: HashMap<PathBuf, (u64, Option<asterune_platform::time::SystemTime>)>,
    own: HashMap<PathBuf, (u64, Option<asterune_platform::time::SystemTime>)>,
    inputs: Vec<PathBuf>,
    checked: Option<Instant>,
    listed: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Changed {
    Created,
    Modified,
    Deleted,
}

fn stamp(path: &Path) -> Option<(u64, Option<asterune_platform::time::SystemTime>)> {
    let metadata = asterune_platform::fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

impl CodeWatch {
    pub fn own(&mut self, path: &Path) {
        if let Some(stamp) = stamp(path) {
            self.own.insert(path.to_path_buf(), stamp);
        }
    }

    pub fn changes(&mut self, list: impl FnOnce() -> Vec<PathBuf>) -> Vec<(PathBuf, Changed)> {
        let now = Instant::now();
        if self
            .checked
            .is_some_and(|checked| now.duration_since(checked) < Duration::from_millis(500))
        {
            return Vec::new();
        }
        let first = self.checked.is_none();
        self.checked = Some(now);
        if self
            .listed
            .is_none_or(|listed| now.duration_since(listed) >= Duration::from_secs(2))
        {
            self.listed = Some(now);
            self.inputs = list();
        }
        let mut changes = Vec::new();
        let mut seen = HashMap::with_capacity(self.inputs.len());
        for path in &self.inputs {
            let Some(now) = stamp(path) else {
                continue;
            };
            match self.seen.get(path) {
                None if !first => changes.push((path.clone(), Changed::Created)),
                Some(before) if *before != now => changes.push((path.clone(), Changed::Modified)),
                _ => {}
            }
            seen.insert(path.clone(), now);
        }
        for path in self.seen.keys() {
            if !seen.contains_key(path) && stamp(path).is_none() {
                changes.push((path.clone(), Changed::Deleted));
            }
        }
        self.seen = seen;
        changes.retain(|(path, _)| {
            let own = self.own.get(path).copied();
            own.is_none() || own != stamp(path)
        });
        self.own.clear();
        changes.sort();
        changes
    }
}

pub struct Semantic {
    pub text: u64,
    pub revision: u64,
    pub tokens: Option<Vec<analyzer::Token>>,
    pub pending: Option<std::sync::mpsc::Receiver<Result<serde_json::Value, String>>>,
}

impl CodeState {
    pub fn follow(&mut self, root: &Path, gameplay: Option<&str>) {
        let same = self.root.as_deref() == Some(root)
            && self
                .files
                .as_ref()
                .map(|files| files.package().file_name().map(|name| name.to_owned()))
                == gameplay.map(|package| Some(package.into()));
        if same {
            return;
        }
        if gameplay.is_some()
            && let Err(error) = NativeProject::open(root).and_then(|project| {
                let sdk = Sdk::locate()?;
                native::prepare(&project, &sdk)?;
                native::editor_settings(&project)
            })
        {
            tracing::warn!("Failed to write Cargo configuration for Rust game: {error}");
        }
        *self = Self {
            root: Some(root.to_path_buf()),
            files: gameplay.map(|package| CodeFiles::new(root, package)),
            toolchain: self.toolchain.take(),
            revision: self.revision + 1,
            analyzer_off: cfg!(any(test, feature = "test-support")),
            ..Self::default()
        };
    }

    pub fn is_rust(&self) -> bool {
        self.files.is_some()
    }

    pub fn toolchain(&mut self) -> Toolchain {
        if let Some((when, found)) = &self.toolchain
            && when.elapsed() < Duration::from_secs(5)
        {
            return found.clone();
        }
        let found = toolchain::probe();
        self.toolchain = Some((Instant::now(), found.clone()));
        found
    }

    pub fn text(&self, id: u64) -> Option<String> {
        if let Some(text) = self.live.get(&id) {
            return Some(text.clone());
        }
        let path = self.files.as_ref()?.path(id)?;
        asterune_platform::fs::read_to_string(path).ok()
    }

    pub fn ensure_analyzer(&mut self) {
        if self.analyzer_off || !self.is_rust() {
            return;
        }
        if let Some(analyzer) = &mut self.analyzer {
            if analyzer.running() {
                return;
            }
            self.analyzer = None;
            self.analyzer_problem = Some("rust-analyzer stopped".into());
            return;
        }
        if self.analyzer_problem.is_some() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        if !trust::trusted(&root) {
            return;
        }
        if self.starting.is_some() {
            return;
        }
        let Some(binary) = self.toolchain().analyzer else {
            return;
        };
        let (tell, answer) = mpsc::channel();
        let role = self.analysis_role.unwrap_or(Role::Offline);
        let started = asterune_platform::thread::Builder::new()
            .name("rust-analyzer-start".into())
            .spawn(move || {
                let _ = tell.send(start_analyzer(&root, &binary, role));
            });
        match started {
            Ok(_) => self.starting = Some(answer),
            Err(error) => self.analyzer_problem = Some(error.to_string()),
        }
        self.revision += 1;
    }

    pub fn untrusted(&mut self) {
        self.analyzer = None;
        self.starting = None;
        self.asks.clear();
        self.revision += 1;
    }

    pub fn analyzer_starting(&self) -> bool {
        self.starting.is_some()
    }

    fn started(&mut self, analyzer: Analyzer) {
        self.analyzer = Some(analyzer);
        let open: Vec<(u64, String)> = self
            .live
            .iter()
            .map(|(id, text)| (*id, text.clone()))
            .collect();
        for (id, text) in open {
            let path = self
                .files
                .as_ref()
                .and_then(|files| files.path(id))
                .map(Path::to_path_buf);
            if let (Some(path), Some(analyzer)) = (path, &mut self.analyzer) {
                analyzer.sync(&path, &text);
            }
        }
        self.revision += 1;
    }

    pub fn ask(&mut self, method: &'static str, params: serde_json::Value, key: String) -> Asked {
        let Some(analyzer) = &self.analyzer else {
            return Asked::Answer(Err("rust-analyzer is not running".into()));
        };
        if let Some(ask) = self.asks.get(method)
            && ask.key == key
        {
            return match ask.answer.try_recv() {
                Ok(answer) => {
                    self.asks.remove(method);
                    Asked::Answer(answer)
                }
                Err(mpsc::TryRecvError::Empty) if ask.since.elapsed() < ASK_FOR => Asked::Pending,
                Err(_) => {
                    let ask = self.asks.remove(method).expect("there");
                    analyzer.cancel(ask.id);
                    Asked::Answer(Err("rust-analyzer did not respond".into()))
                }
            };
        }
        if let Some(old) = self.asks.remove(method) {
            analyzer.cancel(old.id);
        }
        match analyzer.request_tagged(method, params) {
            Ok((id, answer)) => {
                self.asks.insert(
                    method,
                    Ask {
                        key,
                        id,
                        answer,
                        since: Instant::now(),
                    },
                );
                Asked::Pending
            }
            Err(error) => Asked::Answer(Err(error)),
        }
    }

    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        if let Some(starting) = &self.starting {
            match starting.try_recv() {
                Ok(Ok(analyzer)) => {
                    self.starting = None;
                    self.started(analyzer);
                    changed = true;
                }
                Ok(Err(error)) => {
                    self.starting = None;
                    self.analyzer_problem = Some(format!("{error:#}"));
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.starting = None;
                    self.analyzer_problem = Some("rust-analyzer did not start".into());
                    changed = true;
                }
            }
        }
        if let Some(install) = &self.install
            && let Ok(result) = install.answer.try_recv()
        {
            self.install_problem = result.err();
            self.install = None;
            self.toolchain = None;
            self.analyzer_problem = None;
            changed = true;
        }
        if let Some(analyzer) = &self.analyzer {
            let revision = analyzer.revision();
            if revision != self.told {
                self.told = revision;
                changed = true;
            }
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    pub fn install(&mut self) -> Result<&'static str, String> {
        if self.install.is_some() {
            return Err("Installation already in progress".into());
        }
        let toolchain = toolchain::probe();
        let what = if toolchain.cargo.is_none() {
            "rust"
        } else {
            "rust-analyzer"
        };
        let Some(mut command) = toolchain::install_command(&toolchain) else {
            return Err(if toolchain.cargo.is_some() && !toolchain.rustup {
                "This toolchain has no rustup. Install rust-analyzer separately".into()
            } else {
                "No missing Rust tools".into()
            });
        };
        let (tell, answer) = mpsc::channel();
        asterune_platform::thread::Builder::new()
            .name("rust-install".into())
            .spawn(move || {
                let result = command
                    .stdin(std::process::Stdio::null())
                    .output()
                    .map_err(|error| error.to_string())
                    .and_then(|output| {
                        if output.status.success() {
                            Ok(())
                        } else {
                            let said = String::from_utf8_lossy(&output.stderr);
                            Err(said
                                .lines()
                                .last()
                                .unwrap_or("Rust toolchain installation failed")
                                .to_owned())
                        }
                    });
                let _ = tell.send(result);
            })
            .map_err(|error| error.to_string())?;
        self.install = Some(Install { what, answer });
        self.install_problem = None;
        self.revision += 1;
        Ok(what)
    }

    pub fn stop_analyzer(&mut self) {
        self.analyzer = None;
        self.starting = None;
        self.asks.clear();
        self.analyzer_off = true;
        self.revision += 1;
    }

    pub fn allow_analyzer(&mut self) {
        self.analyzer_off = false;
        self.analyzer_problem = None;
        self.revision += 1;
    }
}

fn start_analyzer(root: &Path, binary: &Path, role: Role) -> anyhow::Result<Analyzer> {
    let project = NativeProject::open(root)?;
    let sdk = Sdk::locate()?;
    let generated = native::write_root(&project, &sdk, role)?;
    let target = sdk.target_dir().join("rust-analyzer");
    Analyzer::start(binary, root, &generated.join("Cargo.toml"), &target)
}

impl CodeState {
    pub fn set_analysis_role(&mut self, role: Role) {
        if self.analysis_role.unwrap_or(Role::Offline) == role {
            return;
        }
        self.analysis_role = Some(role);
        self.analyzer = None;
        self.starting = None;
        self.asks.clear();
        self.semantic.clear();
        self.analyzer_problem = None;
        self.revision += 1;
        self.ensure_analyzer();
    }
}

#[cfg(test)]
mod tests {
    use asterune_build::native::{Outcome, TestCase};

    use super::*;

    fn case(name: &str, role: Role, outcome: Outcome) -> TestCase {
        TestCase {
            name: name.to_owned(),
            role,
            outcome,
            message: None,
            location: None,
            output: String::new(),
        }
    }

    #[test]
    fn untrusted_project_drops_starting_analyzer() {
        let (tell, answer) = mpsc::channel();
        let mut code = CodeState {
            starting: Some(answer),
            ..CodeState::default()
        };
        code.untrusted();
        assert!(!code.analyzer_starting());
        assert!(
            tell.send(Err(anyhow::anyhow!("late"))).is_err(),
            "nothing takes the analyzer once it is up"
        );
    }

    fn listed(cases: &TestCases) -> Vec<(String, Role, Outcome)> {
        let mut listed: Vec<_> = cases
            .list()
            .into_iter()
            .map(|case| (case.name, case.role, case.outcome))
            .collect();
        listed.sort_by(|a, b| (&a.0, a.1.id()).cmp(&(&b.0, b.1.id())));
        listed
    }

    #[test]
    fn filtered_test_run_replaces_only_matching_cases() {
        use Outcome::{Failed, Passed};
        use Role::{Offline, Server};
        let cases = TestCases::default();
        cases.edit(|list| {
            list.extend([
                case("shared::tests::it_breaks", Offline, Failed),
                case("shared::tests::it_breaks", Server, Failed),
                case("shared::tests::it_holds", Offline, Passed),
                case(native::WHOLE_RUN, Offline, Failed),
            ]);
        });
        let kept = [
            ("shared::tests::it_breaks".to_owned(), Server, Failed),
            ("shared::tests::it_holds".to_owned(), Offline, Passed),
        ];

        cases.begin(&[Offline], Some("it_breaks"));
        assert_eq!(listed(&cases), kept);

        let fixed = case("shared::tests::it_breaks", Offline, Passed);
        cases.edit(|list| list.push(fixed.clone()));
        cases.finish(Offline, Some("it_breaks"), vec![fixed]);
        let mut expected = vec![("shared::tests::it_breaks".to_owned(), Offline, Passed)];
        expected.extend(kept);
        assert_eq!(listed(&cases), expected);

        cases.begin(&[Offline], None);
        assert_eq!(listed(&cases), [], "a run of every test starts afresh");
    }
}
