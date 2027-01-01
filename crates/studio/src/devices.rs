use asterune_platform::time::{Duration, Instant};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use asterune_bridge::crypto;
use asterune_bridge::host::{Host, HostConfig, HostEvent};
use asterune_bridge::wire::DEFAULT_PORT;
use serde::Serialize;
use serde_json::{Value, json};

use crate::i18n::tr;
use crate::settings;

pub(crate) const BRIDGE_PACKAGE: &str = "com.asterune.bridge";

fn port() -> u16 {
    asterune_env::BRIDGE_PORT.parse().unwrap_or(DEFAULT_PORT)
}

fn bridge_directory() -> Option<PathBuf> {
    #[cfg(test)]
    {
        static DIRECTORY: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        Some(
            DIRECTORY
                .get_or_init(|| asterune_testkit::scratch_path("bridge"))
                .clone(),
        )
    }
    #[cfg(not(test))]
    {
        Some(settings::location()?.parent()?.join("bridge"))
    }
}

fn studio_id(directory: Option<&Path>) -> String {
    let Some(directory) = directory else {
        return crypto::nonce();
    };
    let path = directory.join("studio-id");
    if let Ok(id) = asterune_platform::fs::read_to_string(&path)
        && id.trim().len() >= 16
    {
        return id.trim().to_owned();
    }
    let id = crypto::nonce();
    let _ = asterune_platform::fs::create_dir_all(directory);
    let _ = asterune_platform::fs::write(&path, &id);
    id
}

fn machine_name() -> String {
    let from_file = asterune_platform::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    from_file
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "this computer".to_owned())
}

/// A phone or emulator `adb` can see.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Serialize,
    serde::Deserialize,
    asterune_luau_contract::AstraType,
)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdbDevice {
    pub serial: String,
    /// "device", "unauthorized", "offline", …
    pub state: String,
    pub model: String,
    pub emulator: bool,
    /// True if `adb reverse` forwards the device loopback address to Studio.
    pub reversed: bool,
    /// Bridge installation status. Omitted until checked.
    pub bridge: Option<bool>,
    /// Current device operation, such as installing Bridge.
    pub busy: Option<String>,
    /// Most recent device error.
    pub problem: Option<String>,
}

#[derive(Default)]
struct AdbState {
    program: Option<PathBuf>,
    port: u16,
    devices: Vec<AdbDevice>,
    revision: u64,
    stop: bool,
}

/// A picture a device sent.
#[derive(Clone, Debug, Serialize, serde::Deserialize, asterune_luau_contract::AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Screenshot {
    pub device: String,
    pub path: String,
    /// The picture as the interface shows it (`asterune://generated/…`).
    pub image: Option<String>,
    pub width: u32,
    pub height: u32,
    pub taken: u64,
}

#[derive(Default)]
pub(crate) struct DeviceHub {
    host: Option<Arc<Host>>,
    network: bool,
    problem: Option<String>,
    adb: Arc<Mutex<AdbState>>,
    adb_thread: Option<asterune_platform::thread::JoinHandle<()>>,
    screenshots: VecDeque<Screenshot>,
    notices: VecDeque<Value>,
    revision: u64,
    last_adb_revision: u64,
    project: String,
    shots: u64,
}

impl Drop for DeviceHub {
    fn drop(&mut self) {
        if let Ok(mut adb) = self.adb.lock() {
            adb.stop = true;
        }
        if let Some(thread) = self.adb_thread.take() {
            let _ = thread.join();
        }
    }
}

impl DeviceHub {
    pub(crate) fn wanted_at_start() -> bool {
        if settings::enabled("devices.network") {
            return true;
        }
        bridge_directory()
            .and_then(|directory| asterune_platform::fs::read(directory.join("pairings.json")).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|file| {
                file.get("devices")?
                    .as_object()
                    .map(|devices| !devices.is_empty())
            })
            .unwrap_or(false)
    }

    pub(crate) fn started(&self) -> bool {
        self.adb_thread.is_some()
    }

    pub(crate) fn ensure_started(&mut self, project: &str) {
        self.project = project.to_owned();
        if let Some(host) = &self.host {
            host.set_project(project);
        } else if self.problem.is_none() {
            self.network = settings::enabled("devices.network");
            self.listen();
        }
        if self.adb_thread.is_none() {
            let adb = Arc::clone(&self.adb);
            self.adb_thread = asterune_platform::thread::Builder::new()
                .name("studio-adb".into())
                .spawn(move || watch_adb(adb))
                .ok();
        }
    }

    fn listen(&mut self) {
        self.let_go();
        let directory = bridge_directory();
        let pairings = directory
            .as_ref()
            .map(|directory| directory.join("pairings.json"))
            .unwrap_or_else(|| {
                asterune_platform::fs::temp_dir().join("asterune-bridge-pairings.json")
            });
        let mut config = HostConfig::local(
            &studio_id(directory.as_deref()),
            &format!("Studio on {}", machine_name()),
            pairings,
        );
        config.project = self.project.clone();
        let port = port();
        config.bind = if self.network {
            std::net::SocketAddr::from(([0, 0, 0, 0], port))
        } else {
            std::net::SocketAddr::from(([127, 0, 0, 1], port))
        };
        config.beacon = self.network;
        match Host::start(config) {
            Ok(host) => {
                if let Ok(mut adb) = self.adb.lock() {
                    if adb.port != host.address().port() {
                        for device in &mut adb.devices {
                            device.reversed = false;
                        }
                    }
                    adb.port = host.address().port();
                }
                self.host = Some(Arc::new(host));
                self.problem = None;
            }
            Err(error) => {
                self.problem = Some(tr!(
                    "devices.messages.error_devices_connect_first_active_studio_instance",
                    error = format!("{:#}", error)
                ));
            }
        }
        self.revision += 1;
    }

    fn let_go(&mut self) {
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
    }

    pub(crate) fn host(&self) -> Option<Arc<Host>> {
        self.host.clone()
    }

    pub(crate) fn set_network(&mut self, on: bool) {
        let _ = settings::set_deferred("devices.network", &json!(on));
        if self.network == on && self.host.is_some() {
            return;
        }
        self.network = on;
        self.let_go();
        self.problem = None;
        self.listen();
    }

    pub(crate) fn pump(&mut self) -> bool {
        let mut changed = false;
        let adb_revision = self.adb.lock().map(|adb| adb.revision).unwrap_or_default();
        if adb_revision != self.last_adb_revision {
            self.last_adb_revision = adb_revision;
            changed = true;
        }
        let Some(host) = self.host.clone() else {
            return changed;
        };
        for event in host.drain_events() {
            changed = true;
            match event {
                HostEvent::DevicesChanged | HostEvent::Run { .. } => {}
                HostEvent::Paired { name, .. } => self.notice(
                    "success",
                    &tr!("devices.messages.name_paired", name = name),
                    "It connects to Studio by itself from now on.",
                ),
                HostEvent::PairingFailed { reason } => {
                    self.notice("warning", "Pairing did not work", &reason)
                }
                HostEvent::Problem { message } => self.notice("warning", "Device", &message),
                HostEvent::Screenshot {
                    run,
                    width,
                    height,
                    png,
                    ..
                } => {
                    let device = host
                        .devices()
                        .into_iter()
                        .find(|device| device.run.as_ref().is_some_and(|view| view.run == run))
                        .map(|device| device.info.name)
                        .unwrap_or_else(|| "Device".to_owned());
                    match save_screenshot(&device, &png) {
                        Ok(path) => {
                            self.shots += 1;
                            let image = publish_thumbnail(self.shots, &png);
                            self.screenshots.push_front(Screenshot {
                                device,
                                path: path.to_string_lossy().into_owned(),
                                image,
                                width,
                                height,
                                taken: asterune_platform::time::SystemTime::now()
                                    .duration_since(asterune_platform::time::UNIX_EPOCH)
                                    .map(|elapsed| elapsed.as_secs())
                                    .unwrap_or_default(),
                            });
                            while self.screenshots.len() > 12 {
                                if let Some(old) = self.screenshots.pop_back()
                                    && let Some(image) = old.image
                                {
                                    asterune_engine::retire_generated_image(&image);
                                }
                            }
                        }
                        Err(error) => self.notice(
                            "warning",
                            "Failed to save screenshot",
                            &format!("{error:#}"),
                        ),
                    }
                }
            }
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    fn notice(&mut self, tone: &str, title: &str, detail: &str) {
        self.notices
            .push_back(json!({ "tone": tone, "title": title, "detail": detail }));
        while self.notices.len() > 8 {
            self.notices.pop_front();
        }
    }

    pub(crate) fn take_notices(&mut self) -> Vec<Value> {
        self.notices.drain(..).collect()
    }

    pub(crate) fn state(&self) -> Value {
        let host = self.host.as_ref();
        let adb = self.adb.lock().ok();
        let adb_devices = adb
            .as_ref()
            .map(|adb| adb.devices.clone())
            .unwrap_or_default();
        let pairing = host
            .and_then(|host| host.pairing())
            .map(|(code, left)| json!({ "code": code, "secondsLeft": left.as_secs() }));
        json!({
            "revision": self.revision,
            "listening": host.map(|host| json!({
                "address": host.address().to_string(),
                "port": host.address().port(),
                "network": self.network,
                "addresses": if self.network { local_addresses() } else { Vec::new() },
            })),
            "problem": self.problem,
            "pairing": pairing,
            "devices": host.map(|host| host.devices()).unwrap_or_default(),
            "adb": {
                "available": adb.as_ref().is_some_and(|adb| adb.program.is_some()),
                "devices": adb_devices,
            },
            "bridgeApk": bridge_apk().map(|path| path.to_string_lossy().into_owned()),
            "screenshots": self.screenshots,
        })
    }

    pub(crate) fn open_pairing(&mut self) -> Result<String> {
        let host = self
            .host
            .as_ref()
            .ok_or_else(|| anyhow!("{}", tr!("devices.labels.device_connections_disabled")))?;
        self.revision += 1;
        Ok(host.open_pairing())
    }

    pub(crate) fn close_pairing(&mut self) {
        if let Some(host) = &self.host {
            host.close_pairing();
        }
        self.revision += 1;
    }

    pub(crate) fn forget(&mut self, device: &str) {
        if let Some(host) = &self.host {
            host.forget(device);
        }
        self.revision += 1;
    }

    pub(crate) fn screenshot(&mut self, device: &str) -> Result<()> {
        let host = self
            .host
            .as_ref()
            .ok_or_else(|| anyhow!("{}", tr!("devices.labels.device_connections_disabled")))?;
        let run = host
            .devices()
            .into_iter()
            .find(|view| view.id == device)
            .and_then(|view| view.run)
            .filter(|run| run.linked && run.state == "running")
            .ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!("devices.messages.capture_screenshot_during_device_playtest")
                )
            })?;
        host.screenshot(&run.run)?;
        Ok(())
    }

    pub(crate) fn set_up_usb(&mut self, serial: &str) -> Result<()> {
        let program = self
            .adb
            .lock()
            .ok()
            .and_then(|adb| adb.program.clone())
            .ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!("devices.errors.adb_not_found_install_android_platform_tools")
                )
            })?;
        let port = self
            .host
            .as_ref()
            .map(|host| host.address().port())
            .ok_or_else(|| anyhow!("{}", tr!("devices.labels.device_connections_disabled")))?;
        let code = self.open_pairing()?;
        let apk = bridge_apk();
        let adb = Arc::clone(&self.adb);
        let serial = serial.to_owned();
        mark(&adb, &serial, Some("Setting up…".into()), None);
        asterune_platform::thread::Builder::new()
            .name("studio-adb-setup".into())
            .spawn(move || {
                let result = set_up(&program, &serial, port, &code, apk.as_deref(), &adb);
                match result {
                    Ok(()) => mark(&adb, &serial, None, None),
                    Err(error) => mark(&adb, &serial, None, Some(format!("{error:#}"))),
                }
            })?;
        Ok(())
    }
}

fn mark(adb: &Arc<Mutex<AdbState>>, serial: &str, busy: Option<String>, problem: Option<String>) {
    if let Ok(mut adb) = adb.lock() {
        if let Some(device) = adb
            .devices
            .iter_mut()
            .find(|device| device.serial == serial)
        {
            device.busy = busy;
            if problem.is_some() || device.busy.is_none() {
                device.problem = problem;
            }
        }
        adb.revision += 1;
    }
}

fn set_up(
    program: &Path,
    serial: &str,
    port: u16,
    code: &str,
    apk: Option<&Path>,
    adb: &Arc<Mutex<AdbState>>,
) -> Result<()> {
    let installed = has_bridge(program, serial);
    if !installed {
        let apk = apk.ok_or_else(|| {
            anyhow!("Asterune Bridge is missing. Run `node engine/scripts/build-android.mjs`")
        })?;
        mark(
            adb,
            serial,
            Some("Installing Asterune Bridge…".into()),
            None,
        );
        run_adb(
            program,
            &["-s", serial, "install", "-r", &apk.to_string_lossy()],
        )
        .with_context(|| tr!("devices.labels.installing_asterune_bridge"))?;
    }
    mark(adb, serial, Some("Connecting to Studio…".into()), None);
    reverse(program, serial, port)?;
    mark(adb, serial, Some("Opening the Bridge…".into()), None);
    run_adb(
        program,
        &[
            "-s",
            serial,
            "shell",
            "am",
            "start",
            "-n",
            &format!("{BRIDGE_PACKAGE}/.MainActivity"),
            "--es",
            "pair_code",
            code,
            "--es",
            "studio",
            &format!("127.0.0.1:{port}"),
        ],
    )
    .with_context(|| tr!("devices.labels.opening_asterune_bridge"))?;
    if let Ok(mut state) = adb.lock()
        && let Some(device) = state
            .devices
            .iter_mut()
            .find(|device| device.serial == serial)
    {
        device.bridge = Some(true);
        device.reversed = true;
    }
    Ok(())
}

pub(crate) fn bridge_apk() -> Option<PathBuf> {
    if let Some(path) = asterune_env::BRIDGE_APK.os() {
        let path = PathBuf::from(path);
        return asterune_platform::fs::is_file(&path).then_some(path);
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(directory) = exe.parent()
    {
        candidates.push(directory.join("bridge").join("asterune-bridge.apk"));
    }
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/platform/android");
    candidates.push(tree.join("dist/asterune-bridge.apk"));
    candidates.push(tree.join("app/build/outputs/apk/bridge/release/app-bridge-release.apk"));
    candidates.push(tree.join("app/build/outputs/apk/bridge/debug/app-bridge-debug.apk"));
    candidates
        .into_iter()
        .find(|path| asterune_platform::fs::is_file(path))
}

fn adb_program() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for variable in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(sdk) = std::env::var_os(variable) {
            candidates.push(PathBuf::from(sdk).join("platform-tools").join(adb_name()));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(
            PathBuf::from(&home)
                .join("Android/Sdk/platform-tools")
                .join(adb_name()),
        );
        candidates.push(
            PathBuf::from(&home)
                .join("Library/Android/sdk/platform-tools")
                .join(adb_name()),
        );
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Android/Sdk/platform-tools")
                .join(adb_name()),
        );
    }
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            candidates.push(directory.join(adb_name()));
        }
    }
    candidates
        .into_iter()
        .find(|path| asterune_platform::fs::is_file(path))
}

fn adb_name() -> &'static str {
    if cfg!(windows) { "adb.exe" } else { "adb" }
}

fn run_adb(program: &Path, args: &[&str]) -> Result<String> {
    let output = asterune_spawn::output(Command::new(program).args(args)).with_context(|| {
        tr!(
            "devices.errors.failed_run_program",
            program = program.display().to_string()
        )
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "{}",
            tr!(
                "devices.messages.adb_args_stderr",
                args = args.join(" "),
                stderr = stderr.trim().lines().last().unwrap_or("failed")
            )
        );
    }
    Ok(stdout)
}

fn has_bridge(program: &Path, serial: &str) -> bool {
    run_adb(
        program,
        &[
            "-s",
            serial,
            "shell",
            "pm",
            "list",
            "packages",
            BRIDGE_PACKAGE,
        ],
    )
    .is_ok_and(|listing| {
        listing
            .lines()
            .any(|line| line.trim() == format!("package:{BRIDGE_PACKAGE}"))
    })
}

fn reverse(program: &Path, serial: &str, port: u16) -> Result<()> {
    let spec = format!("tcp:{}", DEFAULT_PORT);
    run_adb(
        program,
        &["-s", serial, "reverse", &spec, &format!("tcp:{port}")],
    )
    .map(|_| ())
    .with_context(|| tr!("devices.messages.configuring_studio_connection_adb_reverse"))
}

pub(crate) fn parse_devices(listing: &str) -> Vec<AdbDevice> {
    listing
        .lines()
        .skip_while(|line| !line.starts_with("List of devices"))
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?.to_owned();
            let state = parts.next()?.to_owned();
            let fields: BTreeMap<&str, &str> =
                parts.filter_map(|part| part.split_once(':')).collect();
            let model = fields
                .get("model")
                .map(|model| model.replace('_', " "))
                .unwrap_or_default();
            Some(AdbDevice {
                emulator: serial.starts_with("emulator-"),
                serial,
                state,
                model,
                ..AdbDevice::default()
            })
        })
        .collect()
}

fn watch_adb(adb: Arc<Mutex<AdbState>>) {
    let program = adb_program();
    if let Ok(mut state) = adb.lock() {
        state.program = program.clone();
        state.revision += 1;
    }
    let Some(program) = program else {
        return;
    };
    let mut next = Instant::now();
    loop {
        if adb.lock().map(|state| state.stop).unwrap_or(true) {
            return;
        }
        if Instant::now() < next {
            asterune_platform::thread::sleep(Duration::from_millis(100));
            continue;
        }
        next = Instant::now() + Duration::from_secs(2);
        let Ok(listing) = run_adb(&program, &["devices", "-l"]) else {
            continue;
        };
        let seen = parse_devices(&listing);
        let (known, port) = adb
            .lock()
            .map(|state| (state.devices.clone(), state.port))
            .unwrap_or_default();
        let mut merged = Vec::new();
        for mut device in seen {
            if let Some(old) = known.iter().find(|old| old.serial == device.serial) {
                device.reversed = old.reversed && old.state == device.state;
                device.bridge = old.bridge;
                device.busy = old.busy.clone();
                device.problem = old.problem.clone();
            }
            if device.state == "device" {
                if !device.reversed && port != 0 {
                    device.reversed = reverse(&program, &device.serial, port).is_ok();
                }
                if device.bridge.is_none() {
                    device.bridge = Some(has_bridge(&program, &device.serial));
                }
            }
            merged.push(device);
        }
        if let Ok(mut state) = adb.lock()
            && state.devices != merged
        {
            for device in &mut merged {
                if let Some(current) = state.devices.iter().find(|old| old.serial == device.serial)
                {
                    device.busy = current.busy.clone();
                    device.problem = current.problem.clone();
                    device.bridge = device.bridge.or(current.bridge);
                }
            }
            state.devices = merged;
            state.revision += 1;
        }
    }
}

fn local_addresses() -> Vec<String> {
    let mut addresses = Vec::new();
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0")
        && socket.connect("192.0.2.1:9").is_ok()
        && let Ok(local) = socket.local_addr()
        && !local.ip().is_loopback()
        && !local.ip().is_unspecified()
    {
        addresses.push(local.ip().to_string());
    }
    addresses
}

fn publish_thumbnail(number: u64, png: &[u8]) -> Option<String> {
    let picture = image::load_from_memory(png).ok()?;
    let thumbnail = picture.thumbnail(640, 640).to_rgba8();
    let id = format!("{}devices/shot-{number}", asterune_engine::GENERATED_SCHEME);
    let (width, height) = thumbnail.dimensions();
    asterune_engine::publish_generated_image(&id, width, height, thumbnail.into_raw());
    Some(id)
}

fn save_screenshot(device: &str, png: &[u8]) -> Result<PathBuf> {
    let directory = bridge_directory()
        .map(|directory| directory.join("screenshots"))
        .unwrap_or_else(|| asterune_platform::fs::temp_dir().join("asterune-screenshots"));
    asterune_platform::fs::create_dir_all(&directory)?;
    let stamp = asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let name: String = device
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let path = directory.join(format!("{name}-{stamp}.png"));
    asterune_platform::fs::write(&path, png)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adb_listing_is_read_with_models_and_emulators() {
        let listing = "* daemon started successfully\nList of devices attached\n\
            emulator-5554          device product:sdk_gphone64 model:sdk_gphone16k_x86_64 device:emu64xa16k transport_id:1\n\
            R5CT10ABCDE            unauthorized usb:1-2 transport_id:3\n\
            0123456789ABCDEF       device usb:3-1 product:husky model:Pixel_8_Pro device:husky transport_id:4\n\n";
        let devices = parse_devices(listing);
        assert_eq!(devices.len(), 3);
        assert!(devices[0].emulator);
        assert_eq!(devices[1].state, "unauthorized");
        assert_eq!(devices[1].model, "");
        assert_eq!(devices[2].model, "Pixel 8 Pro");
        assert!(!devices[2].emulator);
        assert!(parse_devices("List of devices attached\n\n").is_empty());
    }
}
