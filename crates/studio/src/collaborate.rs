pub(crate) mod agents;
pub(crate) mod branches;
pub(crate) mod editor;
pub(crate) mod files;
pub(crate) mod folder;
pub(crate) mod history;
pub(crate) mod live;
pub(crate) mod presence;
pub(crate) mod social;
pub(crate) mod test;

use asterune_platform::time::Duration;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use asterune_collaborate_protocol::Role;
use asterune_collaborate_protocol::client::{
    Account, Api, DeviceLink, InviteInfo, InviteSummary, MemberInfo, ProjectInfo, ServerInfo,
    TokenStore, Tokens, parse_invite,
};
use serde::{Deserialize, Serialize};

thread_local! {
    static HUB: RefCell<Rc<RefCell<CollaborateHub>>> = RefCell::new(Rc::new(RefCell::new(CollaborateHub::default())));
}

pub(crate) fn hub() -> Rc<RefCell<CollaborateHub>> {
    HUB.with(|hub| Rc::clone(&hub.borrow()))
}

pub(crate) fn leave_home() -> bool {
    HUB.with(|hub| {
        let idle = hub.borrow().borrow().busy.is_empty();
        if idle {
            *hub.borrow_mut() = Rc::default();
        }
        idle
    })
}

#[cfg(test)]
pub(crate) fn fresh_hub_for_test() {
    HUB.with(|hub| *hub.borrow_mut() = Rc::new(RefCell::new(CollaborateHub::load(None))));
}

pub const EXPERIMENT: &str = "collaborate";

pub fn enabled() -> bool {
    crate::settings::experiment(EXPERIMENT).as_deref() == Some("on")
}

pub fn open_link(link: &str) -> Result<(), String> {
    if !enabled() {
        return Err("Enable Collaborate in Settings › Advanced › Experiments".into());
    }
    hub().borrow_mut().inspect_invite(link)
}

pub fn is_link(argument: &str) -> bool {
    argument.starts_with("asterune://collaborate/") || argument.starts_with("asterune:collaborate/")
}

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) fn device_name() -> String {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|name| !name.is_empty())
        .or_else(|| {
            asterune_platform::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
        });
    match host {
        Some(host) => format!("Asterune Studio on {host}"),
        None => "Asterune Studio".to_owned(),
    }
}

pub(crate) fn open_in_browser(url: &str) {
    let launcher = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    if let Err(error) = asterune_spawn::detached(std::process::Command::new(launcher).arg(url)) {
        tracing::warn!(%error, "Failed to open browser");
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SavedServer {
    url: String,
    info: Option<ServerInfo>,
}

fn directory() -> Option<PathBuf> {
    asterune_studio_services::session::state_directory().map(|state| state.join("collaborate"))
}

#[derive(Default)]
struct Credentials {
    path: Option<PathBuf>,
    tokens: BTreeMap<String, Tokens>,
}

impl Credentials {
    fn load(directory: Option<&Path>) -> Self {
        let path = directory.map(|directory| directory.join("credentials.json"));
        let tokens = path
            .as_ref()
            .and_then(|path| asterune_platform::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { path, tokens }
    }

    fn put(&mut self, url: &str, tokens: Option<&Tokens>) {
        match tokens {
            Some(tokens) => {
                self.tokens.insert(url.to_owned(), tokens.clone());
            }
            None => {
                self.tokens.remove(url);
            }
        }
        let Some(path) = &self.path else {
            return;
        };
        let Ok(text) = serde_json::to_vec_pretty(&self.tokens) else {
            return;
        };
        if let Err(error) = write_private(path, &text) {
            tracing::warn!(%error, "Failed to save Collaborate credentials");
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("partial");
    {
        use std::io::Write;
        let mut options = asterune_platform::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&partial)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    asterune_platform::fs::rename(&partial, path)
}

/// A server this machine knows.
pub(crate) struct Server {
    pub url: String,
    pub info: Option<ServerInfo>,
    pub tokens: Arc<TokenStore>,
}

pub(crate) enum Done {
    Server(String, Result<ServerInfo, String>),
    SignedIn(String, Result<Tokens, String>),
    Invite(String, Result<(String, String, InviteInfo), String>),
    Joined(String, Result<Option<ProjectInfo>, String>),
    Projects(String, Result<Vec<ProjectInfo>, String>),
    Cloned(Result<PathBuf, String>),
    Created(String, PathBuf, Result<ProjectInfo, String>),
    Invited(Result<String, String>),
    DeviceCode(Result<DeviceLink, String>),
    Members(
        String,
        Result<(Vec<MemberInfo>, Option<Vec<InviteSummary>>), String>,
    ),
    Managed(String, Result<(), String>),
}

#[derive(Clone, Debug)]
pub(crate) struct Invite {
    pub link: String,
    pub server: String,
    pub code: String,
    pub info: InviteInfo,
}

pub(crate) struct CollaborateHub {
    servers: Vec<Server>,
    credentials: Arc<Mutex<Credentials>>,
    directory: Option<PathBuf>,
    done: (Sender<(u64, Done)>, Receiver<(u64, Done)>),
    next_job: u64,
    pub busy: BTreeMap<u64, String>,
    pub invite: Option<Invite>,
    pub projects: BTreeMap<String, Vec<ProjectInfo>>,
    pub members: BTreeMap<String, Vec<MemberInfo>>,
    pub invites: BTreeMap<String, Vec<InviteSummary>>,
    pub problem: Option<String>,
    pub cloned: Option<PathBuf>,
    pub created: Option<(String, PathBuf, ProjectInfo)>,
    /// The invite link made last.
    pub invite_link: Option<String>,
    pub device_code: Option<DeviceLink>,
    pub revision: u64,
}

impl Default for CollaborateHub {
    fn default() -> Self {
        Self::load(directory())
    }
}

impl CollaborateHub {
    pub(crate) fn load(directory: Option<PathBuf>) -> Self {
        let credentials = Arc::new(Mutex::new(Credentials::load(directory.as_deref())));
        let saved: Vec<SavedServer> = directory
            .as_ref()
            .and_then(|directory| asterune_platform::fs::read(directory.join("servers.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut hub = Self {
            servers: Vec::new(),
            credentials,
            directory,
            done: channel(),
            next_job: 1,
            busy: BTreeMap::new(),
            invite: None,
            projects: BTreeMap::new(),
            members: BTreeMap::new(),
            invites: BTreeMap::new(),
            problem: None,
            cloned: None,
            created: None,
            invite_link: None,
            device_code: None,
            revision: 1,
        };
        for server in saved {
            if let Ok(api) = Api::new(&server.url) {
                hub.remember(api, server.info);
            }
        }
        hub
    }

    pub(crate) fn servers(&self) -> &[Server] {
        &self.servers
    }

    pub(crate) fn server(&self, url: &str) -> Option<&Server> {
        let url = url.trim_end_matches('/');
        self.servers.iter().find(|server| server.url == url)
    }

    fn remember(&mut self, api: Api, info: Option<ServerInfo>) -> &Server {
        let url = api.base().to_owned();
        if let Some(index) = self.servers.iter().position(|server| server.url == url) {
            if info.is_some() {
                self.servers[index].info = info;
                self.save_servers();
            }
            return &self.servers[index];
        }
        let tokens = self
            .credentials
            .lock()
            .map(|credentials| credentials.tokens.get(&url).cloned())
            .unwrap_or_default();
        let credentials = Arc::clone(&self.credentials);
        let key = url.clone();
        let store = TokenStore::new(
            api,
            tokens,
            Box::new(move |tokens| {
                if let Ok(mut credentials) = credentials.lock() {
                    credentials.put(&key, tokens);
                }
            }),
        );
        self.servers.push(Server {
            url,
            info,
            tokens: Arc::new(store),
        });
        self.save_servers();
        self.servers.last().expect("pushed above")
    }

    fn save_servers(&self) {
        let Some(directory) = &self.directory else {
            return;
        };
        let saved: Vec<SavedServer> = self
            .servers
            .iter()
            .map(|server| SavedServer {
                url: server.url.clone(),
                info: server.info.clone(),
            })
            .collect();
        let path = directory.join("servers.json");
        let written = asterune_platform::fs::create_dir_all(directory).and_then(|()| {
            asterune_fs::atomic::write(
                &path,
                &serde_json::to_vec_pretty(&saved).unwrap_or_default(),
            )
        });
        if let Err(error) = written {
            tracing::warn!(%error, "Failed to save Collaborate servers");
        }
    }

    fn job(&mut self, label: String, work: impl FnOnce() -> Done + Send + 'static) {
        let id = self.next_job;
        self.next_job += 1;
        self.busy.insert(id, label);
        self.revision += 1;
        let sender = self.done.0.clone();
        asterune_platform::thread::Builder::new()
            .name("collaborate-job".into())
            .spawn(move || {
                let _ = sender.send((id, work()));
            })
            .expect("a thread for a Collaborate job");
    }

    pub(crate) fn add_server(&mut self, url: &str) -> Result<(), String> {
        let api = Api::new(url).map_err(|error| error.to_string())?;
        let url = api.base().to_owned();
        self.remember(api.clone(), None);
        self.revision += 1;
        self.job(format!("server:{url}"), move || {
            Done::Server(url, api.server_info().map_err(|error| error.to_string()))
        });
        Ok(())
    }

    pub(crate) fn forget_server(&mut self, url: &str) {
        if let Some(server) = self.server(url) {
            server.tokens.set(None);
        }
        let url = url.trim_end_matches('/');
        self.servers.retain(|server| server.url != url);
        self.projects.remove(url);
        self.members.remove(url);
        self.invites.remove(url);
        self.save_servers();
        self.revision += 1;
    }

    pub(crate) fn sign_in(
        &mut self,
        url: &str,
        provider: &str,
        invite: Option<String>,
    ) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let api = server.tokens.api().clone();
        let url = server.url.clone();
        let provider = provider.to_owned();
        self.job(format!("signIn:{url}"), move || {
            let tokens = api
                .sign_in(
                    &provider,
                    invite.as_deref(),
                    &device_name(),
                    &|address| open_in_browser(address),
                    SIGN_IN_TIMEOUT,
                )
                .map_err(|error| error.to_string());
            Done::SignedIn(url, tokens)
        });
        Ok(())
    }

    pub(crate) fn sign_out(&mut self, url: &str) {
        let Some(server) = self.server(url) else {
            return;
        };
        let url = server.url.clone();
        let tokens = Arc::clone(&server.tokens);
        if let Ok(token) = tokens.access() {
            let api = tokens.api().clone();
            asterune_platform::thread::later(move || {
                let _ = api.sign_out(&token);
            });
        }
        tokens.set(None);
        self.projects.remove(&url);
        self.members.remove(&url);
        self.invites.remove(&url);
        self.revision += 1;
    }

    pub(crate) fn inspect_invite(&mut self, link: &str) -> Result<(), String> {
        let (server, code) = parse_invite(link).ok_or_else(|| "Invalid invite link".to_owned())?;
        let api = Api::new(&server).map_err(|error| error.to_string())?;
        let link = link.to_owned();
        self.job(format!("invite:{link}"), move || {
            let info = api
                .invite(&code)
                .map(|info| (api.base().to_owned(), code, info))
                .map_err(|error| error.to_string());
            Done::Invite(link, info)
        });
        Ok(())
    }

    pub(crate) fn accept_invite(
        &mut self,
        name: &str,
        provider: Option<&str>,
    ) -> Result<(), String> {
        let invite = self
            .invite
            .clone()
            .ok_or_else(|| "Preview the invite link before accepting it".to_owned())?;
        let api = Api::new(&invite.server).map_err(|error| error.to_string())?;
        let tokens = Arc::clone(&self.remember(api.clone(), None).tokens);
        let url = api.base().to_owned();
        if tokens.account().is_some() {
            self.job(format!("join:{url}"), move || {
                let joined = tokens
                    .access()
                    .and_then(|token| api.join_with_invite(&invite.code, &token))
                    .map(|()| None)
                    .map_err(|error| error.to_string());
                Done::Joined(url, joined)
            });
            return Ok(());
        }
        if invite.info.needs_provider || !invite.info.providers.is_empty() {
            let provider = provider
                .map(str::to_owned)
                .or_else(|| {
                    invite
                        .info
                        .providers
                        .first()
                        .map(|provider| provider.id.clone())
                })
                .ok_or_else(|| "This server has no sign-in methods configured".to_owned())?;
            return self.sign_in(&url, &provider, Some(invite.code));
        }
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("display name is required".to_owned());
        }
        self.job(format!("signIn:{url}"), move || {
            let made = api
                .accept_invite(&invite.code, &name, &device_name())
                .map_err(|error| error.to_string());
            Done::SignedIn(url, made)
        });
        Ok(())
    }

    pub(crate) fn link_device(&mut self, url: &str) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let tokens = Arc::clone(&server.tokens);
        let url = server.url.clone();
        self.job(format!("linkDevice:{url}"), move || {
            Done::DeviceCode(
                tokens
                    .access()
                    .and_then(|token| tokens.api().link_device(&token))
                    .map_err(|error| error.to_string()),
            )
        });
        Ok(())
    }

    pub(crate) fn claim_device(&mut self, url: &str, code: &str) -> Result<(), String> {
        let code = code.trim().to_uppercase();
        if code.is_empty() {
            return Err("enter the link code shown in the other Studio instance".to_owned());
        }
        let api = Api::new(url).map_err(|error| error.to_string())?;
        self.remember(api.clone(), None);
        let url = api.base().to_owned();
        self.job(format!("signIn:{url}"), move || {
            let tokens = api
                .claim_device(&code, &device_name())
                .map_err(|error| error.to_string());
            Done::SignedIn(url, tokens)
        });
        Ok(())
    }

    pub(crate) fn list_projects(&mut self, url: &str) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let tokens = Arc::clone(&server.tokens);
        let url = server.url.clone();
        self.job(format!("projects:{url}"), move || {
            let projects = tokens
                .access()
                .and_then(|token| tokens.api().projects(&token))
                .map_err(|error| error.to_string());
            Done::Projects(url, projects)
        });
        Ok(())
    }

    pub(crate) fn clone_project(
        &mut self,
        url: &str,
        project: &str,
        parent: PathBuf,
    ) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let tokens = Arc::clone(&server.tokens);
        let url = server.url.clone();
        let project = project.to_owned();
        self.job(format!("clone:{project}"), move || {
            Done::Cloned(
                folder::clone_project(&tokens, &url, &project, &parent)
                    .map_err(|error| format!("{error:#}")),
            )
        });
        Ok(())
    }

    pub(crate) fn create_project(
        &mut self,
        url: &str,
        name: &str,
        root: PathBuf,
    ) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let tokens = Arc::clone(&server.tokens);
        let url = server.url.clone();
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("project name is required".to_owned());
        }
        self.job(format!("share:{name}"), move || {
            let made = tokens
                .access()
                .and_then(|token| tokens.api().create_project(&token, &name))
                .map_err(|error| error.to_string());
            Done::Created(url, root, made)
        });
        Ok(())
    }

    pub(crate) fn create_invite(
        &mut self,
        url: &str,
        project: Option<i64>,
        role: Role,
        uses: u32,
        hours: Option<u32>,
    ) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let tokens = Arc::clone(&server.tokens);
        let url = server.url.clone();
        self.invite_link = None;
        let hours = u64::from(hours.unwrap_or(24 * 7));
        self.job("invite".to_owned(), move || {
            let made = tokens.access().and_then(|token| {
                tokens
                    .api()
                    .invite_link(&token, project, role, uses.max(1), hours)
            });
            Done::Invited(made.map_err(|error| error.to_string()))
        });
        let _ = self.fetch_members(&url);
        Ok(())
    }

    pub(crate) fn role(&self, url: &str) -> Option<Role> {
        let account = self.account(url)?;
        self.members
            .get(url.trim_end_matches('/'))?
            .iter()
            .find(|member| member.account == account.id)
            .map(|member| member.role)
    }

    pub(crate) fn fetch_members(&mut self, url: &str) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let tokens = Arc::clone(&server.tokens);
        let url = server.url.clone();
        if self
            .busy
            .values()
            .any(|job| *job == format!("members:{url}"))
        {
            return Ok(());
        }
        self.job(format!("members:{url}"), move || {
            let fetched = tokens.access().and_then(|token| {
                let members = tokens.api().members(&token)?;
                let me = tokens.account().map(|account| account.id);
                let admin = members
                    .iter()
                    .any(|member| Some(member.account) == me && member.role == Role::Admin);
                let invites = if admin {
                    Some(tokens.api().invites(&token)?)
                } else {
                    None
                };
                Ok((members, invites))
            });
            Done::Members(url, fetched.map_err(|error| error.to_string()))
        });
        Ok(())
    }

    fn manage(
        &mut self,
        url: &str,
        label: &str,
        work: impl FnOnce(&Api, &str) -> asterune_collaborate_protocol::client::ApiResult<()>
        + Send
        + 'static,
    ) -> Result<(), String> {
        let server = self
            .server(url)
            .ok_or_else(|| format!("Unknown Collaborate server: {url}"))?;
        let tokens = Arc::clone(&server.tokens);
        let url = server.url.clone();
        self.job(format!("{label}:{url}"), move || {
            let done = tokens.access().and_then(|token| work(tokens.api(), &token));
            Done::Managed(url, done.map_err(|error| error.to_string()))
        });
        Ok(())
    }

    pub(crate) fn set_role(&mut self, url: &str, account: i64, role: Role) -> Result<(), String> {
        self.manage(url, "role", move |api, token| {
            api.set_member_role(token, account, role)
        })
    }

    pub(crate) fn remove_member(&mut self, url: &str, account: i64) -> Result<(), String> {
        self.manage(url, "remove", move |api, token| {
            api.remove_member(token, account)
        })
    }

    pub(crate) fn revoke_invite(&mut self, url: &str, id: &str) -> Result<(), String> {
        let id = id.to_owned();
        self.manage(url, "revoke", move |api, token| {
            api.revoke_invite(token, &id)
        })
    }

    pub(crate) fn pump(&mut self) -> bool {
        let mut changed = false;
        while let Ok((id, done)) = self.done.1.try_recv() {
            self.busy.remove(&id);
            changed = true;
            match done {
                Done::Server(url, Ok(info)) => {
                    if let Ok(api) = Api::new(&url) {
                        self.remember(api, Some(info));
                    }
                }
                Done::SignedIn(url, Ok(tokens)) => {
                    if let Some(server) = self.server(&url) {
                        server.tokens.set(Some(tokens));
                    }
                    if self
                        .invite
                        .as_ref()
                        .is_some_and(|invite| invite.server == url)
                    {
                        self.invite = None;
                    }
                    let _ = self.list_projects(&url);
                }
                Done::Invite(link, Ok((server, code, info))) => {
                    self.invite = Some(Invite {
                        link,
                        server,
                        code,
                        info,
                    });
                }
                Done::Joined(url, Ok(_)) => {
                    self.invite = None;
                    let _ = self.list_projects(&url);
                }
                Done::Projects(url, Ok(projects)) => {
                    self.projects.insert(url, projects);
                }
                Done::Cloned(Ok(path)) => self.cloned = Some(path),
                Done::Created(url, root, Ok(project)) => {
                    self.projects
                        .entry(url.clone())
                        .or_default()
                        .push(project.clone());
                    self.created = Some((url, root, project));
                }
                Done::Invited(Ok(link)) => self.invite_link = Some(link),
                Done::DeviceCode(Ok(link)) => self.device_code = Some(link),
                Done::Members(url, Ok((members, invites))) => {
                    self.members.insert(url.clone(), members);
                    match invites {
                        Some(invites) => self.invites.insert(url, invites),
                        None => self.invites.remove(&url),
                    };
                }
                Done::Managed(url, done) => {
                    if let Err(problem) = done {
                        self.problem = Some(problem);
                    }
                    let _ = self.fetch_members(&url);
                }
                Done::Created(_, _, Err(problem)) | Done::Invited(Err(problem)) => {
                    self.problem = Some(problem)
                }
                Done::Server(_, Err(problem))
                | Done::SignedIn(_, Err(problem))
                | Done::Invite(_, Err(problem))
                | Done::Joined(_, Err(problem))
                | Done::Projects(_, Err(problem))
                | Done::Cloned(Err(problem))
                | Done::DeviceCode(Err(problem))
                | Done::Members(_, Err(problem)) => self.problem = Some(problem),
            }
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    pub(crate) fn account(&self, url: &str) -> Option<Account> {
        self.server(url).and_then(|server| server.tokens.account())
    }
}

#[cfg(test)]
mod tests;
