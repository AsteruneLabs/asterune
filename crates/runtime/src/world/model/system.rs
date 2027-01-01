use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::capabilities::{Capabilities, ShippedScripts};
use crate::providers::files::{
    FileInfo, FileLocation, FileProvider, FileRoot, NoFiles, OpenFile, OpenMode, READ_LIMIT,
};
use crate::providers::system::{
    HardwareInfo, HeadlessSystem, Pick, PickRequest, ProcessOutput, ProcessRequest, SystemProvider,
};
use crate::world::model::{EventLog, World};

const WATCH_PERIOD: f64 = 0.5;
const JOBS_AT_ONCE: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickedFile {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub is_folder: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SystemValue {
    Done,
    Bool(bool),
    Bytes(Vec<u8>),
    Text(String),
    Info(Option<FileInfo>),
    Listing(Vec<FileInfo>),
    Picked(Vec<PickedFile>),
    Process(ProcessOutput),
    Socket(u64),
    #[cfg(feature = "native-modules")]
    Native(crate::providers::native::NativeValue),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SystemResult {
    pub call: u64,
    pub result: Result<SystemValue, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileChange {
    pub watch: u64,
    pub path: String,
    pub exists: bool,
}

enum Raw {
    Value(SystemValue),
    Paths(Vec<PathBuf>),
    Stream(Box<dyn crate::providers::sockets::Stream>),
}

type Inbox = Arc<parking_lot::Mutex<Vec<(u64, Result<Raw, String>)>>>;

struct Watch {
    at: FileLocation,
    seen: Option<(Option<f64>, u64)>,
}

type Reply = Box<dyn FnOnce(Result<Raw, String>) + Send>;

type Work = Box<dyn FnOnce(Reply) + Send + Sync>;

pub(crate) struct SystemState {
    capabilities: Arc<Capabilities>,
    shipped: ShippedScripts,
    files: Arc<dyn FileProvider>,
    machine: Arc<dyn SystemProvider>,
    natives: Arc<crate::providers::NativeModules>,
    next_call: u64,
    running: HashMap<u64, ()>,
    waiting: std::collections::VecDeque<(u64, Work)>,
    inbox: Inbox,
    results: EventLog<SystemResult>,
    handles: HashMap<u64, parking_lot::Mutex<Box<dyn OpenFile>>>,
    picked: HashMap<u64, PickedFile>,
    watches: HashMap<u64, Watch>,
    watched_at: f64,
    changes: EventLog<FileChange>,
    gpu: Option<(String, String, Option<u64>)>,
    arguments: Vec<String>,
    quit: bool,
    pub(super) quit_after_close: bool,
}

impl Default for SystemState {
    fn default() -> Self {
        Self {
            capabilities: Arc::new(Capabilities::default()),
            shipped: ShippedScripts::All,
            files: Arc::new(NoFiles),
            machine: Arc::new(HeadlessSystem),
            natives: Default::default(),
            next_call: 0,
            running: HashMap::new(),
            waiting: Default::default(),
            inbox: Default::default(),
            results: Default::default(),
            handles: HashMap::new(),
            picked: HashMap::new(),
            watches: HashMap::new(),
            watched_at: f64::NEG_INFINITY,
            changes: Default::default(),
            gpu: None,
            arguments: Vec::new(),
            quit: false,
            quit_after_close: false,
        }
    }
}

impl std::fmt::Debug for SystemState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SystemState")
            .field("capabilities", &self.capabilities)
            .field("running", &self.running.len())
            .finish_non_exhaustive()
    }
}

fn refused(operation: &'static str, reason: impl Into<String>) -> crate::world_api::WorldError {
    crate::world_api::WorldError::Refused {
        operation,
        reason: reason.into(),
    }
}

type Answer<T> = Result<T, crate::world_api::WorldError>;

impl World {
    pub fn set_capabilities(&mut self, capabilities: Capabilities, shipped: ShippedScripts) {
        self.system.capabilities = Arc::new(capabilities);
        self.system.shipped = shipped;
    }

    pub fn capabilities(&self) -> &Capabilities {
        &self.system.capabilities
    }

    pub fn shipped_scripts(&self) -> &ShippedScripts {
        &self.system.shipped
    }

    pub fn use_system_providers(
        &mut self,
        files: Arc<dyn FileProvider>,
        machine: Arc<dyn SystemProvider>,
    ) {
        self.system.files = files;
        self.system.machine = machine;
    }

    pub fn use_native_modules(&mut self, natives: Arc<crate::providers::NativeModules>) {
        self.system.natives = natives;
    }

    pub fn native_modules(&self) -> &Arc<crate::providers::NativeModules> {
        &self.system.natives
    }

    #[cfg(feature = "native-modules")]
    pub fn call_native_async(
        &mut self,
        module: Arc<crate::providers::native::NativeModule>,
        function: String,
        args: Vec<crate::providers::native::NativeValue>,
    ) -> u64 {
        self.start_system_job(move || module.call(&function, args, None).map(SystemValue::Native))
    }

    pub fn file_provider(&self) -> Arc<dyn FileProvider> {
        Arc::clone(&self.system.files)
    }

    pub fn system_provider(&self) -> Arc<dyn SystemProvider> {
        Arc::clone(&self.system.machine)
    }

    pub fn set_launch_arguments(&mut self, arguments: Vec<String>) {
        self.system.arguments = arguments;
    }

    pub fn launch_arguments(&self) -> &[String] {
        &self.system.arguments
    }

    pub fn set_gpu_info(&mut self, name: String, backend: String, memory: Option<u64>) {
        self.system.gpu = Some((name, backend, memory));
    }

    pub fn hardware_info(&self) -> HardwareInfo {
        let mut info = self.system.machine.hardware();
        if let Some((name, backend, memory)) = &self.system.gpu {
            info.gpu = Some(name.clone());
            info.gpu_backend = Some(backend.clone());
            info.video_memory = *memory;
        }
        info
    }

    pub fn request_quit(&mut self) {
        let state = &self.window.state;
        let unasked =
            (state.close_listeners > 0 || state.close_held) && state.close_asked_at.is_none();
        if unasked && !self.system.quit && !self.system.quit_after_close {
            self.system.quit_after_close = true;
            self.window.state.close_asked_at = Some(self.clock.unix_time());
            self.window
                .events
                .push(crate::world::WindowEvent::CloseRequested);
            return;
        }
        self.system.quit = true;
    }

    pub fn quit_requested(&self) -> bool {
        self.system.quit
    }

    pub(super) fn next_system_id(&mut self) -> u64 {
        self.system.next_call += 1;
        self.system.next_call
    }

    pub(super) fn start_stream_job(
        &mut self,
        work: impl FnOnce() -> Result<Box<dyn crate::providers::sockets::Stream>, String>
        + Send
        + Sync
        + 'static,
    ) -> u64 {
        self.start_raw_job(move || work().map(Raw::Stream))
    }

    fn start_raw_job(
        &mut self,
        work: impl FnOnce() -> Result<Raw, String> + Send + Sync + 'static,
    ) -> u64 {
        self.start_work(move |reply| reply(work()))
    }

    fn start_work(&mut self, work: impl FnOnce(Reply) + Send + Sync + 'static) -> u64 {
        let call = self.next_system_id();
        if self.system.running.len() >= JOBS_AT_ONCE {
            self.system.waiting.push_back((call, Box::new(work)));
        } else {
            self.launch_job(call, Box::new(work));
        }
        call
    }

    fn launch_job(&mut self, call: u64, work: Work) {
        self.system.running.insert(call, ());
        let inbox = Arc::clone(&self.system.inbox);
        asterune_platform::thread::later(move || {
            work(Box::new(move |result| inbox.lock().push((call, result))));
        });
    }

    pub fn start_system_job(
        &mut self,
        work: impl FnOnce() -> Result<SystemValue, String> + Send + Sync + 'static,
    ) -> u64 {
        self.start_raw_job(move || work().map(Raw::Value))
    }

    pub fn cancel_system_job(&mut self, call: u64) -> bool {
        if let Some(index) = self.system.waiting.iter().position(|(id, _)| *id == call) {
            self.system.waiting.remove(index);
            return true;
        }
        self.system.running.remove(&call).is_some()
    }

    pub fn system_job_running(&self, call: u64) -> bool {
        self.system.running.contains_key(&call)
            || self.system.waiting.iter().any(|(id, _)| *id == call)
    }

    pub fn collect_system_jobs(&mut self) {
        let finished = std::mem::take(&mut *self.system.inbox.lock());
        for (call, result) in finished {
            if self.system.running.remove(&call).is_none() {
                continue;
            }
            let result = result.map(|raw| match raw {
                Raw::Value(value) => value,
                Raw::Paths(paths) => SystemValue::Picked(
                    paths
                        .into_iter()
                        .map(|path| self.grant_picked(path))
                        .collect(),
                ),
                Raw::Stream(stream) => self.adopt_stream(stream),
            });
            self.system.results.push(SystemResult { call, result });
        }
        while self.system.running.len() < JOBS_AT_ONCE
            && let Some((call, work)) = self.system.waiting.pop_front()
        {
            self.launch_job(call, work);
        }
        self.poll_sockets();
        self.poll_platform();
        let now = self.clock.unix_time();
        if now - self.system.watched_at >= WATCH_PERIOD {
            self.system.watched_at = now;
            self.poll_watches();
        }
    }

    pub fn finish_system_jobs(&mut self) {
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(30);
        while !self.system.running.is_empty() || !self.system.waiting.is_empty() {
            self.collect_system_jobs();
            if asterune_platform::time::Instant::now() > deadline {
                break;
            }
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        }
        self.collect_system_jobs();
    }

    pub fn system_results(&self) -> &EventLog<SystemResult> {
        &self.system.results
    }

    pub fn file_changes(&self) -> &EventLog<FileChange> {
        &self.system.changes
    }

    pub fn picked_file(&self, id: u64) -> Option<&PickedFile> {
        self.system.picked.get(&id)
    }

    pub fn grant_picked(&mut self, path: PathBuf) -> PickedFile {
        if let Some(existing) = self
            .system
            .picked
            .values()
            .find(|picked| picked.path == path)
        {
            return existing.clone();
        }
        self.system.next_call += 1;
        let picked = PickedFile {
            id: self.system.next_call,
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            is_folder: asterune_platform::fs::is_dir(&path),
            path,
        };
        self.system.picked.insert(picked.id, picked.clone());
        picked
    }

    fn quota_check(&self, at: &FileLocation, adding: u64, replacing: bool) -> Answer<()> {
        let Some(root) = at.root() else {
            return Ok(());
        };
        if !root.writable() {
            return Err(refused(
                "Files:Write",
                format!("{}: the game's own files are read-only", at.display()),
            ));
        }
        if !root.has_quota() {
            return Ok(());
        }
        let quota = self.system.capabilities.file_quota;
        let files = &self.system.files;
        let existing = if replacing {
            files.info(at).ok().flatten().map_or(0, |info| info.size)
        } else {
            0
        };
        let used = files.usage(root).saturating_sub(existing);
        if used.saturating_add(adding) > quota {
            return Err(refused(
                "Files:Write",
                format!(
                    "{}: {} would hold {} bytes, more than its quota of {quota} (Project Settings → Capabilities → File quota)",
                    at.display(),
                    root.name(),
                    used.saturating_add(adding)
                ),
            ));
        }
        Ok(())
    }

    fn file_error(operation: &'static str) -> impl Fn(String) -> crate::world_api::WorldError {
        move |reason| refused(operation, reason)
    }

    pub fn read_file(&self, at: &FileLocation) -> Answer<Vec<u8>> {
        self.system
            .files
            .read(at, READ_LIMIT)
            .map_err(Self::file_error("Files:Read"))
    }

    pub fn write_file(&mut self, at: &FileLocation, bytes: &[u8], append: bool) -> Answer<()> {
        self.quota_check(at, bytes.len() as u64, !append)?;
        self.system
            .files
            .write(at, bytes, append)
            .map_err(Self::file_error("Files:Write"))
    }

    pub fn file_info(&self, at: &FileLocation) -> Answer<Option<FileInfo>> {
        self.system
            .files
            .info(at)
            .map_err(Self::file_error("Files:GetInfo"))
    }

    pub fn list_files(&self, at: &FileLocation) -> Answer<Vec<FileInfo>> {
        self.system
            .files
            .list(at)
            .map_err(Self::file_error("Files:List"))
    }

    pub fn make_folder(&mut self, at: &FileLocation) -> Answer<()> {
        self.quota_check(at, 0, false)?;
        self.system
            .files
            .make_folder(at)
            .map_err(Self::file_error("Files:MakeFolder"))
    }

    pub fn remove_file(&mut self, at: &FileLocation, recursive: bool) -> Answer<bool> {
        self.quota_check(at, 0, false)?;
        self.system
            .files
            .remove(at, recursive)
            .map_err(Self::file_error("Files:Remove"))
    }

    pub fn move_file(&mut self, from: &FileLocation, to: &FileLocation) -> Answer<()> {
        self.quota_check(from, 0, false)?;
        let size = self
            .system
            .files
            .info(from)
            .ok()
            .flatten()
            .map_or(0, |info| info.size);
        if from.root() != to.root() {
            self.quota_check(to, size, true)?;
        } else {
            self.quota_check(to, 0, false)?;
        }
        self.system
            .files
            .rename(from, to)
            .map_err(Self::file_error("Files:Move"))
    }

    pub fn copy_file(&mut self, from: &FileLocation, to: &FileLocation) -> Answer<()> {
        let size = self
            .system
            .files
            .info(from)
            .map_err(Self::file_error("Files:Copy"))?
            .map_or(0, |info| info.size);
        self.quota_check(to, size, true)?;
        self.system
            .files
            .copy(from, to)
            .map_err(Self::file_error("Files:Copy"))
    }

    pub fn read_file_async(&mut self, at: FileLocation) -> u64 {
        let files = Arc::clone(&self.system.files);
        self.start_system_job(move || files.read(&at, READ_LIMIT).map(SystemValue::Bytes))
    }

    pub fn write_file_async(
        &mut self,
        at: FileLocation,
        bytes: Vec<u8>,
        append: bool,
    ) -> Answer<u64> {
        self.quota_check(&at, bytes.len() as u64, !append)?;
        let files = Arc::clone(&self.system.files);
        Ok(self
            .start_system_job(move || files.write(&at, &bytes, append).map(|()| SystemValue::Done)))
    }

    pub fn list_files_async(&mut self, at: FileLocation) -> u64 {
        let files = Arc::clone(&self.system.files);
        self.start_system_job(move || files.list(&at).map(SystemValue::Listing))
    }

    pub fn copy_file_async(&mut self, from: FileLocation, to: FileLocation) -> Answer<u64> {
        let size = self
            .system
            .files
            .info(&from)
            .ok()
            .flatten()
            .map_or(0, |info| info.size);
        self.quota_check(&to, size, true)?;
        let files = Arc::clone(&self.system.files);
        Ok(self.start_system_job(move || files.copy(&from, &to).map(|()| SystemValue::Done)))
    }

    pub fn open_file(&mut self, at: &FileLocation, mode: OpenMode) -> Answer<u64> {
        if mode.writes() {
            self.quota_check(at, 0, false)?;
        }
        let handle = self
            .system
            .files
            .open(at, mode)
            .map_err(Self::file_error("Files:Open"))?;
        self.system.next_call += 1;
        let id = self.system.next_call;
        self.system
            .handles
            .insert(id, parking_lot::Mutex::new(handle));
        Ok(id)
    }

    pub fn with_open_file<T>(
        &self,
        handle: u64,
        use_it: impl FnOnce(&mut dyn OpenFile) -> Result<T, String>,
    ) -> Answer<T> {
        let file = self
            .system
            .handles
            .get(&handle)
            .ok_or_else(|| refused("FileHandle", "the file is closed"))?;
        let mut file = file.lock();
        use_it(file.as_mut()).map_err(|reason| refused("FileHandle", reason))
    }

    pub fn close_file(&mut self, handle: u64) -> bool {
        match self.system.handles.remove(&handle) {
            Some(file) => {
                let _ = file.lock().flush();
                true
            }
            None => false,
        }
    }

    pub fn watch_file(&mut self, at: FileLocation) -> u64 {
        let seen = self.signature(&at);
        self.system.next_call += 1;
        let id = self.system.next_call;
        self.system.watches.insert(id, Watch { at, seen });
        id
    }

    pub fn unwatch_file(&mut self, watch: u64) -> bool {
        self.system.watches.remove(&watch).is_some()
    }

    fn signature(&self, at: &FileLocation) -> Option<(Option<f64>, u64)> {
        let info = self.system.files.info(at).ok().flatten()?;
        let size = if info.is_folder {
            self.system
                .files
                .list(at)
                .map(|listed| {
                    listed.iter().fold(listed.len() as u64, |sum, info| {
                        sum.wrapping_mul(31)
                            .wrapping_add(info.size)
                            .wrapping_add(info.modified.unwrap_or(0.0).to_bits())
                    })
                })
                .unwrap_or(0)
        } else {
            info.size
        };
        Some((info.modified, size))
    }

    fn poll_watches(&mut self) {
        let ids: Vec<u64> = self.system.watches.keys().copied().collect();
        for id in ids {
            let Some(watch) = self.system.watches.get(&id) else {
                continue;
            };
            let at = watch.at.clone();
            let now = self.signature(&at);
            let Some(watch) = self.system.watches.get_mut(&id) else {
                continue;
            };
            if watch.seen != now {
                watch.seen = now;
                self.system.changes.push(FileChange {
                    watch: id,
                    path: at.display(),
                    exists: now.is_some(),
                });
            }
        }
    }

    pub fn pick_open_files(&mut self, request: PickRequest) -> u64 {
        self.pick(Pick::Open, request)
    }

    pub fn pick_save_file(&mut self, request: PickRequest) -> u64 {
        self.pick(Pick::Save, request)
    }

    pub fn pick_folder(&mut self, request: PickRequest) -> u64 {
        self.pick(Pick::Folder, request)
    }

    fn pick(&mut self, what: Pick, request: PickRequest) -> u64 {
        let machine = Arc::clone(&self.system.machine);
        self.start_work(move |reply| {
            let answer = |picked: Result<Vec<PathBuf>, String>| reply(picked.map(Raw::Paths));
            machine.pick(what, &request, Box::new(answer));
        })
    }

    pub fn file_root_path(&self, root: FileRoot) -> Option<PathBuf> {
        self.system.files.root_path(root)
    }

    pub fn set_clipboard(&mut self, text: &str) -> Answer<()> {
        self.system
            .machine
            .set_clipboard(text)
            .map_err(|reason| refused("OS:SetClipboard", reason))
    }

    pub fn read_clipboard(&mut self) -> u64 {
        let machine = Arc::clone(&self.system.machine);
        self.start_system_job(move || machine.clipboard().map(SystemValue::Text))
    }

    pub fn open_url(&mut self, url: &str) -> Answer<u64> {
        let url = url.trim();
        let lower = url.to_ascii_lowercase();
        let allowed = ["http://", "https://", "mailto:"]
            .iter()
            .any(|scheme| lower.starts_with(scheme) && lower.len() > scheme.len());
        if !allowed {
            return Err(refused(
                "OS:OpenUrl",
                format!("opens only http, https and mailto links, not '{url}'"),
            ));
        }
        if url.chars().any(char::is_control) {
            return Err(refused(
                "OS:OpenUrl",
                "a link cannot hold control characters",
            ));
        }
        if self.data_model.context() == crate::datamodel::RuntimeContext::Server {
            return Err(refused(
                "OS:OpenUrl",
                "a server has no player to open links for",
            ));
        }
        let machine = Arc::clone(&self.system.machine);
        let url = url.to_owned();
        Ok(self.start_system_job(move || machine.open_url(&url).map(SystemValue::Bool)))
    }

    pub fn notify_desktop(&mut self, title: &str, body: &str) -> Answer<bool> {
        if self.window.focused {
            return Ok(false);
        }
        self.system
            .machine
            .notify(title, body)
            .map(|()| true)
            .map_err(|reason| refused("OS:SendNotification", reason))
    }

    pub fn run_process(&mut self, request: ProcessRequest) -> Answer<u64> {
        if request.program.trim().is_empty() {
            return Err(refused("OS:RunAsync", "names no program"));
        }
        let machine = Arc::clone(&self.system.machine);
        Ok(self.start_system_job(move || machine.run(&request).map(SystemValue::Process)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datamodel::RuntimeContext;
    use crate::providers::files::MemoryFiles;
    use crate::providers::system::{ScriptedSystem, SystemCall};

    fn world_with(files: MemoryFiles, machine: ScriptedSystem) -> World {
        let mut world = World::new_with_context(RuntimeContext::Client);
        world.use_system_providers(Arc::new(files), Arc::new(machine));
        world
    }

    fn saves(path: &str) -> FileLocation {
        FileLocation::in_root(FileRoot::Saves, path).unwrap()
    }

    #[test]
    fn saves_write_then_read_roundtrips() {
        let files = MemoryFiles::new();
        let mut world = world_with(files.clone(), ScriptedSystem::new());
        world
            .write_file(&saves("slots/1.json"), b"{\"level\":3}", false)
            .unwrap();
        assert_eq!(
            world.read_file(&saves("slots/1.json")).unwrap(),
            b"{\"level\":3}"
        );
        assert_eq!(files.get("Saves/slots/1.json").unwrap(), b"{\"level\":3}");
    }

    #[test]
    fn path_escaping_root_refused() {
        assert!(FileLocation::in_root(FileRoot::Saves, "../../etc/passwd").is_err());
        assert!(FileLocation::in_root(FileRoot::Saves, "/etc/passwd").is_err());
        assert_eq!(saves("a/../b.txt"), saves("b.txt"));
    }

    #[test]
    fn quota_exceeded_rejects_write() {
        let files = MemoryFiles::new().with("Saves/old.bin", vec![0; 600]);
        let mut world = world_with(files.clone(), ScriptedSystem::new());
        world.set_capabilities(
            Capabilities {
                file_quota: 1000,
                ..Capabilities::default()
            },
            ShippedScripts::All,
        );
        let error = world
            .write_file(&saves("new.bin"), &[0; 500], false)
            .unwrap_err();
        assert!(error.to_string().contains("quota of 1000"), "{error}");
        assert!(files.get("Saves/new.bin").is_none());
        world
            .write_file(&saves("old.bin"), &[0; 1000], false)
            .unwrap();
        world
            .write_file(
                &FileLocation::in_root(FileRoot::Cache, "c.bin").unwrap(),
                &[0; 900],
                false,
            )
            .unwrap();
    }

    #[test]
    fn game_root_is_read_only() {
        let mut world = world_with(MemoryFiles::new(), ScriptedSystem::new());
        let at = FileLocation::in_root(FileRoot::Game, "config.json").unwrap();
        let error = world.write_file(&at, b"{}", false).unwrap_err();
        assert!(error.to_string().contains("read-only"), "{error}");
    }

    #[test]
    fn async_read_arrives_after_collect() {
        let files = MemoryFiles::new().with("Saves/a.txt", "hello");
        let mut world = world_with(files, ScriptedSystem::new());
        let call = world.read_file_async(saves("a.txt"));
        world.finish_system_jobs();
        let results: Vec<_> = world.system_results().since(0).cloned().collect();
        assert_eq!(
            results,
            [SystemResult {
                call,
                result: Ok(SystemValue::Bytes(b"hello".to_vec()))
            }]
        );
    }

    #[test]
    fn cancelled_read_skips_resume() {
        let files = MemoryFiles::new().with("Saves/a.txt", "hello");
        let mut world = world_with(files, ScriptedSystem::new());
        let call = world.read_file_async(saves("a.txt"));
        assert!(world.cancel_system_job(call));
        world.finish_system_jobs();
        assert_eq!(world.system_results().since(0).count(), 0);
        assert!(!world.system_job_running(call));
    }

    #[test]
    fn picked_paths_become_grants() {
        let machine = ScriptedSystem::new().picking(vec![PathBuf::from("/tmp/level.lvl")]);
        let mut world = world_with(MemoryFiles::new(), machine.clone());
        let call = world.pick_open_files(PickRequest::default());
        world.finish_system_jobs();
        let result = world.system_results().since(0).next().cloned().unwrap();
        assert_eq!(result.call, call);
        let Ok(SystemValue::Picked(picked)) = result.result else {
            panic!("expected picked files");
        };
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].name, "level.lvl");
        assert_eq!(
            world.picked_file(picked[0].id).unwrap().path,
            PathBuf::from("/tmp/level.lvl")
        );
        assert!(matches!(machine.calls()[0], SystemCall::PickOpen(_)));
    }

    #[test]
    fn open_url_rejects_file_scheme() {
        let machine = ScriptedSystem::new().agreeing();
        let mut world = world_with(MemoryFiles::new(), machine.clone());
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://",
            "ftp://x",
        ] {
            assert!(world.open_url(url).is_err(), "{url}");
        }
        let call = world.open_url("https://example.com/a").unwrap();
        world.finish_system_jobs();
        let result = world.system_results().since(0).next().cloned().unwrap();
        assert_eq!(
            result,
            SystemResult {
                call,
                result: Ok(SystemValue::Bool(true))
            }
        );
        assert_eq!(
            machine.calls(),
            [SystemCall::OpenUrl("https://example.com/a".into())]
        );
    }

    #[test]
    fn open_url_refused_on_server() {
        let mut world = World::new_with_context(RuntimeContext::Server);
        world.use_system_providers(
            Arc::new(MemoryFiles::new()),
            Arc::new(ScriptedSystem::new()),
        );
        assert!(world.open_url("https://example.com").is_err());
    }

    #[test]
    fn notify_skipped_while_focused() {
        let machine = ScriptedSystem::new();
        let mut world = world_with(MemoryFiles::new(), machine.clone());
        world.window_focus_changed(true);
        assert!(
            !world
                .notify_desktop("Ready", "Your match is ready")
                .unwrap()
        );
        assert!(machine.calls().is_empty());
        world.window_focus_changed(false);
        assert!(
            world
                .notify_desktop("Ready", "Your match is ready")
                .unwrap()
        );
        assert_eq!(
            machine.calls(),
            [SystemCall::Notify {
                title: "Ready".into(),
                body: "Your match is ready".into()
            }]
        );
    }

    #[test]
    fn watch_reports_outside_change() {
        let files = MemoryFiles::new().with("Saves/config.json", "{}");
        let mut world = world_with(files.clone(), ScriptedSystem::new());
        let watch = world.watch_file(saves("config.json"));
        world.collect_system_jobs();
        assert_eq!(world.file_changes().since(0).count(), 0);
        files
            .write(&saves("config.json"), b"{\"a\":1}", false)
            .unwrap();
        world.system.watched_at = f64::NEG_INFINITY;
        world.collect_system_jobs();
        let changes: Vec<_> = world.file_changes().since(0).cloned().collect();
        assert_eq!(
            changes,
            [FileChange {
                watch,
                path: "Saves/config.json".into(),
                exists: true
            }]
        );
    }

    #[test]
    fn open_file_handle_reads_in_pieces() {
        let files = MemoryFiles::new().with("Saves/big.txt", "line one\nline two\n");
        let mut world = world_with(files, ScriptedSystem::new());
        let handle = world.open_file(&saves("big.txt"), OpenMode::Read).unwrap();
        let first = world.with_open_file(handle, |file| file.read(4)).unwrap();
        assert_eq!(first, b"line");
        assert!(world.close_file(handle));
        assert!(world.with_open_file(handle, |file| file.read(1)).is_err());
    }
}
