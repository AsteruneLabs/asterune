use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde_json::{Value, json};

use super::manifest::{self, Manifest};
use super::store::{self, Package};
use crate::i18n::tr;
use crate::session;

#[derive(Clone, Debug)]
pub struct Preview {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub commit: String,
    pub url: String,
    pub reference: Option<String>,
}

enum Outcome {
    Installed(Package, Manifest),
    Previewed(Preview),
}

enum Progress {
    Stage(&'static str, String),
    Done(Result<Outcome, String>),
}

pub struct Job {
    pub serial: u64,
    receiver: Receiver<Progress>,
    done: bool,
    installed: Option<Package>,
    pinned: Option<(String, String)>,
    previewed: Option<Preview>,
    approved: Option<String>,
}

impl Job {
    pub fn done(&self) -> bool {
        self.done
    }

    pub fn installed(&self) -> Option<&Package> {
        self.installed.as_ref()
    }

    pub fn pinned(&self) -> Option<&(String, String)> {
        self.pinned.as_ref()
    }

    pub fn previewed(&self) -> Option<&Preview> {
        self.previewed.as_ref()
    }

    pub fn approved(&self) -> Option<&str> {
        self.approved.as_deref()
    }

    pub fn poll(&mut self) -> Option<Value> {
        match self.receiver.try_recv() {
            Ok(Progress::Stage(stage, message)) => Some(json!({
                "kind": "plugins.job",
                "job": self.serial,
                "stage": stage,
                "message": message,
            })),
            Ok(Progress::Done(Ok(Outcome::Installed(package, manifest)))) => {
                self.done = true;
                let event = json!({
                    "kind": "plugins.job",
                    "job": self.serial,
                    "stage": "done",
                    "message": format!("Installed {} {} ({})", manifest.name, manifest.version, short(&package.commit)),
                    "id": manifest.id,
                    "name": manifest.name,
                });
                self.installed = Some(package);
                Some(event)
            }
            Ok(Progress::Done(Ok(Outcome::Previewed(preview)))) => {
                self.done = true;
                let event = json!({
                    "kind": "plugins.job",
                    "job": self.serial,
                    "stage": "preview",
                    "message": format!("{} {} is available ({})", preview.manifest.name, preview.manifest.version, short(&preview.commit)),
                    "id": preview.manifest.id,
                    "name": preview.manifest.name,
                });
                self.previewed = Some(preview);
                Some(event)
            }
            Ok(Progress::Done(Err(message))) => {
                self.done = true;
                Some(json!({
                    "kind": "plugins.job",
                    "job": self.serial,
                    "stage": "failed",
                    "message": message,
                }))
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.done = true;
                Some(json!({
                    "kind": "plugins.job",
                    "job": self.serial,
                    "stage": "failed",
                    "message": "Plugin installation stopped before completion",
                }))
            }
        }
    }
}

pub fn short(commit: &str) -> &str {
    &commit[..commit.len().min(7)]
}

pub fn acceptable_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() {
        return Err(tr!("plugins.messages.repository_url_e_g_https_github_com"));
    }
    if url.starts_with('-') {
        return Err(tr!("plugins.errors.invalid_repository_address"));
    }
    let remote = ["https://", "http://", "ssh://", "git://", "git@", "file://"]
        .iter()
        .any(|prefix| url.starts_with(prefix));
    if remote || Path::new(url).is_absolute() {
        return Ok(());
    }
    Err(tr!(
        "plugins.errors.invalid_repository_address_url_use_https_git",
        url = url
    ))
}

fn git(args: &[&str], dir: Option<&Path>) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .stdin(std::process::Stdio::null());
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let output = asterune_spawn::output(&mut command).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            "Git is not installed. Install it from git-scm.com, then try again".to_owned()
        }
        _ => tr!(
            "plugins.errors.failed_start_git_error",
            error = error.to_string()
        ),
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("git failed")
        .trim()
        .trim_start_matches("fatal: ")
        .to_owned();
    Err(line)
}

fn unique_suffix() -> String {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nonce = asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    format!("{}-{nonce}-{serial}", asterune_platform::process_id())
}

/// Checks a plugin out into `incoming` (which must not exist yet): the newest
/// commit of `reference` (or the default branch), or exactly `commit`. Reads
/// its manifest, which must be `expected`'s when given. On failure `incoming`
/// is gone.
fn fetch(
    incoming: &Path,
    url: &str,
    reference: Option<&str>,
    commit: Option<&str>,
    expected: Option<&str>,
    report: &dyn Fn(&'static str, String),
) -> Result<(Manifest, String), String> {
    let cleanup = |error: String| {
        let _ = asterune_platform::fs::remove_dir_all(incoming);
        Err(error)
    };
    let target = incoming.to_string_lossy().into_owned();
    match commit {
        None => {
            asterune_platform::fs::create_dir(incoming).map_err(|error| {
                tr!(
                    "plugins.errors.failed_create_installation_folder_error",
                    error = error.to_string()
                )
            })?;
            report("cloning", format!("Cloning {url}"));
            let mut args = vec!["clone", "--depth", "1", "--quiet"];
            if let Some(reference) = reference {
                args.push("--branch");
                args.push(reference);
            }
            args.push("--");
            args.push(url);
            args.push(&target);
            if let Err(error) = git(&args, None) {
                return cleanup(error);
            }
        }
        Some(commit) => {
            if commit.len() < 7 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(tr!("plugins.errors.invalid_commit_commit", commit = commit));
            }
            asterune_platform::fs::create_dir(incoming).map_err(|error| {
                tr!(
                    "plugins.errors.failed_create_installation_folder_error",
                    error = error.to_string()
                )
            })?;
            report(
                "cloning",
                tr!(
                    "plugins.messages.fetching_url_commit",
                    url = url,
                    commit = short(commit)
                ),
            );
            if let Err(error) = git(&["init", "-q"], Some(incoming)) {
                return cleanup(error);
            }
            let shallow = git(
                &["fetch", "-q", "--depth", "1", "--", url, commit],
                Some(incoming),
            );
            if shallow.is_err()
                && let Err(error) = git(
                    &[
                        "fetch",
                        "-q",
                        "--",
                        url,
                        "+refs/heads/*:refs/remotes/origin/*",
                        "+refs/tags/*:refs/tags/*",
                    ],
                    Some(incoming),
                )
            {
                return cleanup(error);
            }
            let target = if shallow.is_ok() {
                "FETCH_HEAD"
            } else {
                commit
            };
            if let Err(error) = git(&["checkout", "-q", "--detach", target], Some(incoming)) {
                return cleanup(tr!(
                    "plugins.errors.commit_commit_not_found_url_error",
                    commit = short(commit),
                    url = url,
                    error = error
                ));
            }
        }
    }
    report("checking", "Reading package.json".into());
    let text = match asterune_platform::fs::read_to_string(incoming.join(manifest::FILE)) {
        Ok(text) => text,
        Err(_) => {
            return cleanup(
                "Missing package.json at the repository root. Choose a Studio plugin repository"
                    .into(),
            );
        }
    };
    let manifest = match manifest::parse(&text) {
        Ok(manifest) => manifest,
        Err(error) => return cleanup(error),
    };
    if let Some(expected) = expected
        && manifest.id != expected
    {
        return cleanup(format!(
            "repository package ID changed from {expected} to {}",
            manifest.id
        ));
    }
    let head = match git(&["rev-parse", "HEAD"], Some(incoming)) {
        Ok(head) => head,
        Err(error) => return cleanup(error),
    };
    if let Some(commit) = commit
        && !head.starts_with(commit)
    {
        return cleanup(tr!(
            "plugins.messages.commit_mismatch_url_resolved_head_requested_commit",
            url = url,
            head = short(&head),
            commit = short(commit)
        ));
    }
    Ok((manifest, head))
}

static PROMOTION: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn history_for(packages: &Path) -> PathBuf {
    packages
        .parent()
        .map(|parent| parent.join("plugin-history"))
        .unwrap_or_else(|| packages.join("..").join("plugin-history"))
}

fn promote(
    incoming: &Path,
    destination: &Path,
    history: Option<&Path>,
) -> Result<Option<store::Previous>, String> {
    let _promotion = PROMOTION.lock().unwrap_or_else(|error| error.into_inner());
    let mut previous = None;
    let suffix = unique_suffix();
    let parent = destination.parent().unwrap_or(destination);
    let name = destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let retired = parent.join(format!(".retired-{name}-{suffix}"));
    asterune_platform::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    if asterune_platform::fs::exists(destination) {
        previous = asterune_platform::fs::read_to_string(destination.join(manifest::FILE))
            .ok()
            .and_then(|text| manifest::parse(&text).ok())
            .zip(git(&["rev-parse", "HEAD"], Some(destination)).ok())
            .map(|(manifest, commit)| store::Previous {
                commit,
                version: manifest.version,
            });
        asterune_platform::fs::rename(destination, &retired).map_err(|error| {
            tr!(
                "plugins.errors.failed_replace_installed_copy_error",
                error = error.to_string()
            )
        })?;
    }
    if let Err(error) = asterune_platform::fs::rename(incoming, destination) {
        let _ = asterune_platform::fs::rename(&retired, destination);
        let _ = asterune_platform::fs::remove_dir_all(incoming);
        return Err(tr!(
            "plugins.errors.failed_install_plugin_files_error",
            error = error.to_string()
        ));
    }
    match (history, asterune_platform::fs::exists(&retired)) {
        (Some(history), true) => {
            let kept = match parent.file_name().map(|scope| scope.to_string_lossy()) {
                Some(scope) if scope.starts_with('@') => history.join(&*scope).join(&name),
                _ => history.join(&name),
            };
            let _ = asterune_platform::fs::create_dir_all(kept.parent().unwrap_or(history));
            let _ = asterune_platform::fs::remove_dir_all(&kept);
            if asterune_platform::fs::rename(&retired, &kept).is_err() {
                let _ = asterune_platform::fs::remove_dir_all(&retired);
                previous = None;
            }
        }
        (_, true) => {
            let _ = asterune_platform::fs::remove_dir_all(&retired);
            previous = None;
        }
        _ => {}
    }
    Ok(previous)
}

fn install_into(
    packages: &Path,
    url: &str,
    reference: Option<&str>,
    expected: Option<&str>,
    report: &dyn Fn(&'static str, String),
) -> Result<(Package, Manifest), String> {
    asterune_platform::fs::create_dir_all(packages).map_err(|error| {
        tr!(
            "plugins.errors.failed_create_packages_error",
            packages = packages.display().to_string(),
            error = error.to_string()
        )
    })?;
    let incoming = packages.join(format!(".incoming-{}", unique_suffix()));
    let (manifest, commit) = fetch(&incoming, url, reference, None, expected, report)?;
    let destination = packages.join(&manifest.id);
    let history = history_for(packages);
    let previous = promote(&incoming, &destination, Some(&history))?;
    Ok((
        Package {
            id: manifest.id.clone(),
            url: url.to_owned(),
            reference: reference.map(str::to_owned),
            commit,
            installed: session::now_seconds(),
            previous,
        },
        manifest,
    ))
}

pub fn install(
    serial: u64,
    url: &str,
    reference: Option<&str>,
    expected: Option<&str>,
    approved: Option<String>,
    packages: Option<PathBuf>,
) -> Result<Job, String> {
    acceptable_url(url)?;
    let packages = packages
        .or_else(store::packages_dir)
        .ok_or_else(|| tr!("plugins.messages.plugin_installation_requires_settings_folder"))?;
    let (sender, receiver) = channel();
    let url = url.trim().to_owned();
    let reference = reference
        .map(str::trim)
        .filter(|reference| !reference.is_empty())
        .map(str::to_owned);
    let expected = expected.map(str::to_owned);
    asterune_platform::thread::Builder::new()
        .name("plugin-install".into())
        .spawn(move || {
            let progress = sender.clone();
            let report = move |stage: &'static str, message: String| {
                let _ = progress.send(Progress::Stage(stage, message));
            };
            let result = install_into(
                &packages,
                &url,
                reference.as_deref(),
                expected.as_deref(),
                &report,
            )
            .map(|(package, manifest)| Outcome::Installed(package, manifest));
            let _ = sender.send(Progress::Done(result));
        })
        .map_err(|error| {
            tr!(
                "plugins.errors.failed_start_installation_error",
                error = error.to_string()
            )
        })?;
    Ok(Job {
        serial,
        receiver,
        done: false,
        installed: None,
        pinned: None,
        previewed: None,
        approved,
    })
}

fn spawn(
    serial: u64,
    work: impl FnOnce(&dyn Fn(&'static str, String)) -> Result<Outcome, String> + Send + 'static,
) -> Result<Job, String> {
    let (sender, receiver) = channel();
    asterune_platform::thread::Builder::new()
        .name("plugin-git".into())
        .spawn(move || {
            let progress = sender.clone();
            let report = move |stage: &'static str, message: String| {
                let _ = progress.send(Progress::Stage(stage, message));
            };
            let _ = sender.send(Progress::Done(work(&report)));
        })
        .map_err(|error| {
            tr!(
                "plugins.errors.failed_start_git_operation_error",
                error = error.to_string()
            )
        })?;
    Ok(Job {
        serial,
        receiver,
        done: false,
        installed: None,
        pinned: None,
        previewed: None,
        approved: None,
    })
}

pub fn preview(
    serial: u64,
    url: &str,
    reference: Option<&str>,
    expected: &str,
    staging: PathBuf,
) -> Result<Job, String> {
    acceptable_url(url)?;
    let url = url.trim().to_owned();
    let reference = reference.map(str::to_owned);
    let expected = expected.to_owned();
    spawn(serial, move |report| {
        asterune_platform::fs::create_dir_all(&staging).map_err(|error| {
            tr!(
                "plugins.errors.failed_create_staging_error",
                staging = staging.display().to_string(),
                error = error.to_string()
            )
        })?;
        let flat = expected.trim_start_matches('@').replace('/', "-");
        let dir = staging.join(format!(".preview-{flat}-{}", unique_suffix()));
        let (manifest, commit) = fetch(
            &dir,
            &url,
            reference.as_deref(),
            None,
            Some(&expected),
            report,
        )?;
        Ok(Outcome::Previewed(Preview {
            dir,
            manifest,
            commit,
            url,
            reference,
        }))
    })
}

pub fn apply_preview(preview: &Preview, packages: &Path) -> Result<Package, String> {
    let destination = packages.join(&preview.manifest.id);
    let previous = promote(&preview.dir, &destination, Some(&history_for(packages)))?;
    Ok(Package {
        id: preview.manifest.id.clone(),
        url: preview.url.clone(),
        reference: preview.reference.clone(),
        commit: preview.commit.clone(),
        installed: session::now_seconds(),
        previous,
    })
}

pub fn roll_back(package: &Package, packages: &Path) -> Result<Package, String> {
    let history = history_for(packages);
    let kept = history.join(&package.id);
    if !asterune_platform::fs::is_file(kept.join(manifest::FILE)) {
        return Err(tr!(
            "plugins.messages.no_previous_version_id",
            id = package.id
        ));
    }
    let destination = packages.join(&package.id);
    let incoming = packages.join(format!(".incoming-{}", unique_suffix()));
    asterune_platform::fs::rename(&kept, &incoming).map_err(|error| error.to_string())?;
    let previous = promote(&incoming, &destination, Some(&history))?;
    let commit = git(&["rev-parse", "HEAD"], Some(&destination))?;
    Ok(Package {
        commit,
        installed: session::now_seconds(),
        previous,
        ..package.clone()
    })
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn finish(job: &mut Job) -> Vec<Value> {
    let mut events = Vec::new();
    let started = asterune_platform::time::Instant::now();
    while !job.done() && started.elapsed() < asterune_platform::time::Duration::from_secs(60) {
        match job.poll() {
            Some(event) => events.push(event),
            None => {
                asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(10))
            }
        }
    }
    events
}
