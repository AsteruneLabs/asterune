use asterune_platform::time::Duration;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::task::Poll;

use anyhow::{Context, Result, bail};
use asterune_engine::player::VrSupport;

use super::config::{Emulation, LaunchSettings, PlayTopology, vr_only_default};
use super::content::LastSnapshot;
use super::native::NativeExecutables;
use super::run::Run;
use crate::project::application;
use crate::{OpenScenes, StudioProject, library};

impl Run {
    pub(super) fn start_local(
        &mut self,
        settings: &LaunchSettings,
        project: &StudioProject,
        parked: &OpenScenes,
        topology: PlayTopology,
        token: &str,
        native: Option<&NativeExecutables>,
        snapshot_request: Option<&Path>,
        last: &mut LastSnapshot,
    ) -> Result<()> {
        let (snapshot, game) = last.reuse_or_write(project, parked)?;
        let path = snapshot.path().to_path_buf();
        self.snapshot = Some(snapshot);
        let assets = library::root(project);
        let assets = asterune_platform::fs::is_dir(&assets)
            .then(|| asterune_fs::canonicalize(&assets).ok())
            .flatten();
        let endpoint = if topology.server {
            let listen = free_local_port().context("no free port for the playtest server")?;
            let status =
                free_status_port().context("no free port for the playtest server's status")?;
            self.start_server(
                settings,
                project,
                &path,
                assets.as_deref(),
                listen,
                status,
                token,
                native.and_then(|native| native.server.as_deref()),
                snapshot_request,
            )?;
            self.status = Some(status);
            self.listen = Some(listen);
            if native.is_none() || !rust_breakpoints_set(settings.debug_launch.as_deref()) {
                self.wait_for_server(status, SERVER_PATIENCE)?;
            } else {
                self.waiting_clients = Some(Vec::new());
            }
            Some(format!("127.0.0.1:{listen}"))
        } else {
            topology.connect.map(|port| format!("127.0.0.1:{port}"))
        };
        for index in 0..topology.clients {
            let label = if topology.clients <= 1 {
                "Client".to_owned()
            } else {
                format!("Client {}", index + 1)
            };
            self.start_client(
                settings,
                project,
                &path,
                assets.as_deref(),
                &label,
                endpoint.as_deref(),
                game,
                token,
                native.and_then(|native| native.client.as_deref()),
                snapshot_request.filter(|_| !topology.server),
                snapshot_request.is_some(),
            )?;
        }
        Ok(())
    }

    fn start_client(
        &mut self,
        settings: &LaunchSettings,
        project: &StudioProject,
        snapshot: &Path,
        assets: Option<&Path>,
        label: &str,
        endpoint: Option<&str>,
        game: bool,
        token: &str,
        native: Option<&Path>,
        snapshot_request: Option<&Path>,
        relaunched: bool,
    ) -> Result<()> {
        let mut command = match native {
            Some(exe) => {
                let mut command = Command::new(exe);
                command
                    .arg("--game")
                    .arg(snapshot)
                    .arg("--name")
                    .arg(&project.manifest().name);
                if let Some(path) = snapshot_request {
                    command.arg("--snapshot-request").arg(path);
                }
                command
            }
            None => {
                let exe = match asterune_env::PLAY_EXE.os() {
                    Some(exe) => PathBuf::from(exe),
                    None if cfg!(target_family = "wasm") => "asterune-studio".into(),
                    None => std::env::current_exe()?,
                };
                let mut command = Command::new(exe);
                command
                    .arg("play-internal")
                    .arg(snapshot)
                    .arg(&project.manifest().name)
                    .args(untrusted_flag(project));
                if let Some(path) = snapshot_request {
                    command.arg("--snapshot-request").arg(path);
                }
                command
            }
        };
        if let Some(mapping) = shader_mapping(project, snapshot)? {
            command.arg("--shaders").arg(mapping);
        }
        command.env(asterune_env::PROJECT.name(), project.root());
        command
            .env(asterune_env::LOG_PIPE.name(), token)
            .env(asterune_env::NO_CRASH_DIALOG.name(), "1");
        settings.profile_from_launch(&mut command);
        settings.debug_from_launch(&mut command);
        settings.inspect_from_launch(&mut command);
        settings.log_from_launch(&mut command);
        settings.materials_from_launch(&mut command);
        match &settings.devtools_launch {
            Some(launch) => {
                command.env(asterune_env::DEV_TOOLS.name(), launch);
            }
            None => {
                command.env_remove(asterune_env::DEV_TOOLS.name());
            }
        }
        let emulation = settings.emulation.or_else(|| vr_only_default(project));
        if let Some(size) = settings.embed_size.filter(|_| emulation.is_none()) {
            match super::embed::EmbedView::create(token, label, self.embeds.len()) {
                Ok(view) => {
                    command.env(asterune_env::EMBED.name(), view.config(size).to_json());
                    tracing::info!("Embedding {label} in viewport ({})", view.path().display());
                    self.embeds.push(view);
                }
                Err(error) => {
                    tracing::warn!(
                        "Running {label} in separate window (failed to create frame channel): {error}"
                    );
                    command.env_remove(asterune_env::EMBED.name());
                }
            }
        } else {
            command.env_remove(asterune_env::EMBED.name());
        }
        Emulation::apply(emulation, &mut command);
        if emulation == Some(Emulation::VrHeadset)
            && application::read(project.root())
                .is_ok_and(|application| application.settings.vr == VrSupport::Required)
        {
            command.arg("--vr-required");
        }
        match assets {
            Some(assets) => {
                command.env(asterune_env::PROJECT_ASSETS.name(), assets);
            }
            None => {
                command.env_remove(asterune_env::PROJECT_ASSETS.name());
            }
        }
        command.env(asterune_env::PROJECT_DIR.name(), project.root());
        match asterune_studio_services::project::native_modules::server_list(project.root()) {
            Some(list) => command.env(asterune_env::NATIVES_LIST.name(), list),
            None => command.env_remove(asterune_env::NATIVES_LIST.name()),
        };
        if let Some(key) = project.scene_key().filter(|_| game) {
            command.arg(crate::PLAY_SCENE_FLAG).arg(key);
        }
        if let Some(endpoint) = endpoint {
            command
                .arg("--connect")
                .arg(endpoint)
                .arg("--player")
                .arg(label);
        }
        if relaunched {
            self.relaunch
                .push(super::run::Relaunch::of(&command, label));
        }
        match &mut self.waiting_clients {
            Some(waiting) => {
                waiting.push((command, label.to_owned()));
                Ok(())
            }
            None => self.spawn(command, label, "failed to launch local playtest"),
        }
    }

    pub(super) fn start_waiting_clients(&mut self) -> Result<()> {
        let (Some(waiting), Some(status)) = (&self.waiting_clients, self.status) else {
            return Ok(());
        };
        if waiting.is_empty() {
            self.waiting_clients = None;
            return Ok(());
        }
        if !self.has("Server") {
            self.waiting_clients = None;
            bail!("the dedicated server exited before becoming ready");
        }
        let ready = http_get(status, "/ready", Duration::from_millis(20))
            .is_ok_and(|answer| answer.starts_with("HTTP/1.1 200"));
        if !ready {
            return Ok(());
        }
        for (command, label) in self.waiting_clients.take().unwrap_or_default() {
            self.spawn(command, &label, "failed to launch local playtest")?;
        }
        Ok(())
    }

    fn start_server(
        &mut self,
        settings: &LaunchSettings,
        project: &StudioProject,
        snapshot: &Path,
        assets: Option<&Path>,
        listen: u16,
        status: u16,
        token: &str,
        native: Option<&Path>,
        snapshot_request: Option<&Path>,
    ) -> Result<()> {
        let server = native.map(Path::to_path_buf).or_else(server_program).ok_or_else(|| {
            anyhow::anyhow!(
                "no dedicated server to run: build one with `cargo build -p asterune-server`, or \
                 stage a template with `node engine/scripts/build-server.mjs`"
            )
        })?;
        let mut command = Command::new(server);
        command
            .arg("--game")
            .arg(snapshot)
            .arg("--listen")
            .arg(format!("127.0.0.1:{listen}"))
            .arg("--status")
            .arg(format!("127.0.0.1:{status}"))
            .arg("--name")
            .arg(&project.manifest().name)
            .args(untrusted_flag(project))
            .current_dir(asterune_platform::fs::temp_dir())
            .env(asterune_env::LOG_PIPE.name(), token)
            .env_remove(asterune_env::INSPECT.name());
        settings.profile_from_launch(&mut command);
        settings.debug_from_launch(&mut command);
        settings.log_from_launch(&mut command);
        match assets {
            Some(assets) => {
                command.env(asterune_env::PROJECT_ASSETS.name(), assets);
            }
            None => {
                command.env_remove(asterune_env::PROJECT_ASSETS.name());
            }
        }
        command.env(asterune_env::PROJECT_DIR.name(), project.root());
        if let Some(key) = project.scene_key().filter(|_| project.game().is_some()) {
            command.arg(crate::PLAY_SCENE_FLAG).arg(key);
        }
        if let Some(path) = snapshot_request {
            command.arg("--snapshot-request").arg(path);
            self.relaunch
                .push(super::run::Relaunch::of(&command, "Server"));
        }
        self.spawn(command, "Server", "failed to launch the dedicated server")
    }

    pub(super) fn wait_for_server(&mut self, status: u16, patience: Duration) -> Result<()> {
        wait_until_ready(status, patience, || match self.poll() {
            Poll::Pending => Ok(()),
            Poll::Ready(Some(exit)) => {
                bail!("the dedicated server exited before becoming ready ({exit})")
            }
            Poll::Ready(None) => bail!("the dedicated server exited before becoming ready"),
        })
    }
}

const SERVER_PATIENCE: Duration = Duration::from_secs(30);

fn untrusted_flag(project: &StudioProject) -> Option<&'static str> {
    super::untrusted(project).then_some(crate::UNTRUSTED_FLAG)
}

fn rust_breakpoints_set(debug_launch: Option<&str>) -> bool {
    const RUST_FILE: u64 = 1 << 62;
    debug_launch
        .and_then(|settings| serde_json::from_str::<serde_json::Value>(settings).ok())
        .and_then(|settings| {
            settings["breakpoints"].as_object().map(|files| {
                files.iter().any(|(uid, lines)| {
                    uid.parse::<u64>().is_ok_and(|uid| uid & RUST_FILE != 0)
                        && lines.as_array().is_some_and(|lines| !lines.is_empty())
                })
            })
        })
        .unwrap_or(false)
}
pub(super) fn free_local_port() -> Option<u16> {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").ok()?;
    socket.local_addr().ok().map(|address| address.port())
}

fn wait_until_ready(
    status: u16,
    patience: Duration,
    mut check_process: impl FnMut() -> Result<()>,
) -> Result<()> {
    let deadline = asterune_platform::time::Instant::now() + patience;
    let mut last: Option<String> = None;
    while asterune_platform::time::Instant::now() < deadline {
        check_process()?;
        match http_get(status, "/ready", Duration::from_millis(500)) {
            Ok(answer) if answer.starts_with("HTTP/1.1 200") => return Ok(()),
            Ok(answer) => last = Some(answer.lines().next().unwrap_or_default().to_owned()),
            Err(error) => last = Some(error.to_string()),
        }
        asterune_platform::thread::sleep(Duration::from_millis(50));
    }
    match last {
        Some(why) => bail!("the playtest server did not become ready within {patience:?}: {why}"),
        None => bail!("the playtest server did not become ready within {patience:?}"),
    }
}

const METRICS_EVERY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct MetricsWatch {
    inner: std::sync::Arc<std::sync::Mutex<Metrics>>,
}

#[derive(Default)]
struct Metrics {
    port: Option<u16>,
    latest: Option<serde_json::Value>,
    fetched: Option<asterune_platform::time::Instant>,
    fetching: bool,
}

impl MetricsWatch {
    pub(super) fn latest(&self, port: u16) -> Option<serde_json::Value> {
        let mut metrics = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if metrics.port != Some(port) {
            *metrics = Metrics {
                port: Some(port),
                ..Metrics::default()
            };
        }
        let stale = metrics
            .fetched
            .is_none_or(|fetched| fetched.elapsed() >= METRICS_EVERY);
        if stale && !metrics.fetching {
            metrics.fetching = true;
            let inner = std::sync::Arc::clone(&self.inner);
            let spawned = asterune_platform::thread::Builder::new()
                .name("server-metrics".into())
                .spawn(move || {
                    let answer = http_get(port, "/metrics", Duration::from_millis(200))
                        .ok()
                        .and_then(|body| {
                            serde_json::from_str(
                                body.split_once("\r\n\r\n")
                                    .map_or(body.as_str(), |(_, body)| body),
                            )
                            .ok()
                        });
                    let mut metrics = inner.lock().unwrap_or_else(|p| p.into_inner());
                    if metrics.port == Some(port) {
                        metrics.latest = answer;
                        metrics.fetched = Some(asterune_platform::time::Instant::now());
                    }
                    metrics.fetching = false;
                });
            if spawned.is_err() {
                metrics.fetching = false;
            }
        }
        metrics.latest.clone()
    }
}

pub(super) fn http_get(port: u16, path: &str, patience: Duration) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let address: std::net::SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .expect("a loopback address this built itself");
    let mut stream = std::net::TcpStream::connect_timeout(&address, patience)?;
    stream.set_read_timeout(Some(patience))?;
    stream.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").as_bytes(),
    )?;
    stream.flush()?;
    let mut answer = String::new();
    let _ = stream.take(64 * 1024).read_to_string(&mut answer);
    Ok(answer)
}

fn server_program() -> Option<PathBuf> {
    use crate::export::{ExportTarget, PlayerProfile, Product, Templates};
    let host = ExportTarget::host()?;
    [PlayerProfile::Release, PlayerProfile::Debug]
        .into_iter()
        .find_map(|profile| {
            Templates::locate_product(profile, Product::DedicatedServer)
                .get(host)
                .map(Path::to_path_buf)
        })
}

pub(super) fn free_status_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .ok()?
        .local_addr()
        .ok()
        .map(|address| address.port())
}

#[cfg(test)]
mod tests;

pub(super) fn shader_mapping(project: &StudioProject, snapshot: &Path) -> Result<Option<PathBuf>> {
    let Ok(manifest) = application::read(project.root()) else {
        return Ok(None);
    };
    if manifest.runtime.shaders.is_empty() {
        return Ok(None);
    }
    let mapping: std::collections::BTreeMap<&String, String> = manifest
        .runtime
        .shaders
        .iter()
        .map(|(id, file)| (id, project.root().join(file).to_string_lossy().into_owned()))
        .collect();
    let path = snapshot.with_extension("shaders.json");
    asterune_platform::fs::write(&path, serde_json::to_string_pretty(&mapping)?)?;
    Ok(Some(path))
}
