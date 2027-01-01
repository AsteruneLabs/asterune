use asterune_platform::thread::JoinHandle;
use asterune_platform::time::{Duration, Instant};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Digest;

#[cfg(target_family = "wasm")]
mod page;
#[cfg(target_family = "wasm")]
use page::{reqwest, run_socket};
#[cfg(not(target_family = "wasm"))]
mod socket;
#[cfg(not(target_family = "wasm"))]
use socket::run_socket;

use crate::model::{Snapshot, State};
pub use crate::now_ms;
use crate::op::{Batch, Op};
use crate::pending::{self, PendingLog};
use crate::presence::Participant;
use crate::session::{Gap, RegionEvent, Session, Update};
use crate::wire::{self, ClientMsg, Formats, Hello, Refusal, ServerMsg, Welcome};
use crate::{Author, Clash, RegionKey};

fn random_token(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).expect("the OS has randomness");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer)
}

pub fn new_replica() -> u64 {
    let mut buffer = [0u8; 8];
    getrandom::fill(&mut buffer).expect("the OS has randomness");
    (u64::from_le_bytes(buffer) >> 1).max(1)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.status == 0 {
            write!(f, "could not reach the server: {}", self.message)
        } else {
            write!(f, "{} ({})", self.message, self.status)
        }
    }
}

impl std::error::Error for ApiError {}

impl ApiError {
    fn network(error: impl std::fmt::Display) -> Self {
        Self {
            status: 0,
            code: "network".into(),
            message: error.to_string(),
        }
    }

    fn local(message: impl Into<String>) -> Self {
        Self {
            status: 0,
            code: "client".into(),
            message: message.into(),
        }
    }

    pub fn is_unauthorized(&self) -> bool {
        self.status == 401
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub protocol: u8,
    pub providers: Vec<ProviderInfo>,
    pub open_signup: bool,
    pub relay: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub email: Option<String>,
    pub colour: u8,
    pub role: crate::Role,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at_ms: u64,
    pub device: i64,
    pub account: Account,
}

#[derive(Deserialize)]
struct IssuedTokens {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    device: i64,
    account: Account,
}

impl From<IssuedTokens> for Tokens {
    fn from(issued: IssuedTokens) -> Self {
        Self {
            access_token: issued.access_token,
            refresh_token: issued.refresh_token,
            expires_at_ms: now_ms() + issued.expires_in * 1000,
            device: issued.device,
            account: issued.account,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteInfo {
    pub server: String,
    pub project: Option<String>,
    pub role: crate::Role,
    pub providers: Vec<ProviderInfo>,
    pub needs_provider: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub id: i64,
    pub slug: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDetail {
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub workspaces: Vec<WorkspaceSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberInfo {
    pub account: i64,
    pub name: String,
    pub email: Option<String>,
    pub colour: u8,
    pub role: crate::Role,
    pub last_seen_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSummary {
    pub name: String,
    pub seq: u64,
    pub locked: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteSummary {
    pub id: String,
    pub role: String,
    pub project: Option<String>,
    pub uses_left: i64,
    pub expires_ms: Option<i64>,
    pub note: Option<String>,
    pub created_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceLink {
    pub code: String,
    pub expires_ms: u64,
    pub server: String,
}

pub fn parse_invite(link: &str) -> Option<(String, String)> {
    let link = link.trim();
    if let Some(query) = link.strip_prefix("asterune://collaborate/join?") {
        let page = reqwest::Url::parse(&format!("http://x/?{query}"))
            .ok()?
            .query_pairs()
            .find(|(key, _)| key == "invite")
            .map(|(_, value)| value.into_owned())?;
        return if page.starts_with("asterune:") {
            None
        } else {
            parse_invite(&page)
        };
    }
    let (base, code) = link.rsplit_once("/invite/")?;
    let code = code.trim_end_matches('/');
    if base.is_empty() || code.is_empty() || code.contains(['/', '?', '#']) {
        return None;
    }
    Some((base.to_owned(), code.to_owned()))
}

#[derive(Clone)]
pub struct Api {
    base: String,
    http: reqwest::blocking::Client,
    refused: Arc<AtomicBool>,
}

impl Api {
    pub fn new(base: &str) -> ApiResult<Self> {
        let http = reqwest::blocking::Client::builder();
        #[cfg(not(target_family = "wasm"))]
        let http = http.tls_backend_preconfigured(asterune_tls::client_config());
        let http = http
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(600))
            .user_agent(concat!("asterune-studio/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(ApiError::network)?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            http,
            refused: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn socket_url(&self) -> String {
        let rest = self
            .base
            .strip_prefix("https://")
            .map(|rest| format!("wss://{rest}"))
            .or_else(|| {
                self.base
                    .strip_prefix("http://")
                    .map(|rest| format!("ws://{rest}"))
            })
            .unwrap_or_else(|| self.base.clone());
        format!("{rest}/collaborate/v1/socket")
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn failure(&self, response: reqwest::blocking::Response) -> ApiError {
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.refused.store(true, Ordering::Relaxed);
        }
        let text = response.text().unwrap_or_default();
        let body: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        ApiError {
            status: status.as_u16(),
            code: body
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("error")
                .to_owned(),
            message: body
                .get("message")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| status.canonical_reason().unwrap_or("error").to_owned()),
        }
    }

    fn finish<T: DeserializeOwned>(
        &self,
        response: reqwest::Result<reqwest::blocking::Response>,
    ) -> ApiResult<T> {
        let response = response.map_err(ApiError::network)?;
        if response.status().is_success() {
            return response.json().map_err(ApiError::network);
        }
        Err(self.failure(response))
    }

    fn get<T: DeserializeOwned>(&self, path: &str, token: Option<&str>) -> ApiResult<T> {
        let mut request = self.http.get(self.url(path));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        self.finish(request.send())
    }

    fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        token: Option<&str>,
        body: &impl Serialize,
    ) -> ApiResult<T> {
        let mut request = self.http.post(self.url(path)).json(body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        self.finish(request.send())
    }

    pub fn server_info(&self) -> ApiResult<ServerInfo> {
        self.get("/auth/v1/server", None)
    }

    pub fn invite(&self, code: &str) -> ApiResult<InviteInfo> {
        self.get(&format!("/auth/v1/invites/{code}"), None)
    }

    pub fn accept_invite(&self, code: &str, name: &str, device_name: &str) -> ApiResult<Tokens> {
        let issued: IssuedTokens = self.post(
            &format!("/auth/v1/invites/{code}/accept"),
            None,
            &serde_json::json!({ "name": name, "device_name": device_name }),
        )?;
        Ok(issued.into())
    }

    pub fn join_with_invite(&self, code: &str, token: &str) -> ApiResult<()> {
        let _: serde_json::Value = self.post(
            &format!("/auth/v1/invites/{code}/accept"),
            Some(token),
            &serde_json::json!({}),
        )?;
        Ok(())
    }

    pub fn refresh(&self, refresh_token: &str, account: Account, device: i64) -> ApiResult<Tokens> {
        #[derive(Deserialize)]
        struct Refreshed {
            access_token: String,
            refresh_token: String,
            expires_in: u64,
        }
        let refreshed: Refreshed = self.post(
            "/auth/v1/token",
            None,
            &serde_json::json!({ "grant_type": "refresh_token", "refresh_token": refresh_token }),
        )?;
        self.refused.store(false, Ordering::Relaxed);
        Ok(Tokens {
            access_token: refreshed.access_token,
            refresh_token: refreshed.refresh_token,
            expires_at_ms: now_ms() + refreshed.expires_in * 1000,
            device,
            account,
        })
    }

    pub fn sign_in(
        &self,
        provider: &str,
        invite: Option<&str>,
        device_name: &str,
        open: &dyn Fn(&str),
        timeout: Duration,
    ) -> ApiResult<Tokens> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(ApiError::network)?;
        let redirect = format!(
            "http://127.0.0.1:{}/callback",
            listener.local_addr().map_err(ApiError::network)?.port()
        );
        let verifier = random_token(48);
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(verifier.as_bytes()));
        let state = random_token(16);
        let mut url = reqwest::Url::parse(&self.url(&format!("/auth/v1/signin/{provider}")))
            .map_err(|error| ApiError::local(error.to_string()))?;
        url.query_pairs_mut()
            .append_pair("redirect_uri", &redirect)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        if let Some(invite) = invite {
            url.query_pairs_mut().append_pair("invite", invite);
        }
        open(url.as_str());
        let query = loopback_callback(&listener, &state, timeout, &self.url("/"))?;
        if let Some(error) = query.iter().find(|(key, _)| key == "error") {
            return Err(ApiError {
                status: 401,
                code: "signin".into(),
                message: error.1.clone(),
            });
        }
        let code = query
            .iter()
            .find(|(key, _)| key == "code")
            .map(|(_, value)| value.clone())
            .ok_or_else(|| ApiError::local("the browser came back without a code"))?;
        self.exchange(&code, &verifier, device_name)
    }

    pub fn exchange(&self, code: &str, verifier: &str, device_name: &str) -> ApiResult<Tokens> {
        let issued: IssuedTokens = self.post(
            "/auth/v1/token",
            None,
            &serde_json::json!({
                "grant_type": "authorization_code",
                "code": code,
                "code_verifier": verifier,
                "device_name": device_name,
            }),
        )?;
        Ok(issued.into())
    }

    pub fn link_device(&self, token: &str) -> ApiResult<DeviceLink> {
        self.post("/auth/v1/devices/link", Some(token), &serde_json::json!({}))
    }

    pub fn claim_device(&self, code: &str, device_name: &str) -> ApiResult<Tokens> {
        let issued: IssuedTokens = self.post(
            "/auth/v1/devices/claim",
            None,
            &serde_json::json!({ "code": code, "device_name": device_name }),
        )?;
        Ok(issued.into())
    }

    pub fn me(&self, token: &str) -> ApiResult<Account> {
        self.get("/auth/v1/me", Some(token))
    }

    pub fn sign_out(&self, token: &str) -> ApiResult<()> {
        let response = self
            .http
            .post(self.url("/auth/v1/logout"))
            .bearer_auth(token)
            .send();
        let response = response.map_err(ApiError::network)?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(self.failure(response))
        }
    }

    pub fn projects(&self, token: &str) -> ApiResult<Vec<ProjectInfo>> {
        self.get("/collaborate/v1/projects", Some(token))
    }

    pub fn create_project(&self, token: &str, name: &str) -> ApiResult<ProjectInfo> {
        self.post(
            "/collaborate/v1/projects",
            Some(token),
            &serde_json::json!({ "name": name }),
        )
    }

    pub fn project(&self, token: &str, project: &str) -> ApiResult<serde_json::Value> {
        self.get(&format!("/collaborate/v1/projects/{project}"), Some(token))
    }

    pub fn project_detail(&self, token: &str, project: &str) -> ApiResult<ProjectDetail> {
        self.get(&format!("/collaborate/v1/projects/{project}"), Some(token))
    }

    pub fn members(&self, token: &str) -> ApiResult<Vec<MemberInfo>> {
        self.get("/collaborate/v1/members", Some(token))
    }

    pub fn set_member_role(&self, token: &str, account: i64, role: crate::Role) -> ApiResult<()> {
        self.send_empty(
            self.http
                .put(self.url(&format!("/collaborate/v1/members/{account}")))
                .bearer_auth(token)
                .json(&serde_json::json!({ "role": role })),
        )
    }

    pub fn remove_member(&self, token: &str, account: i64) -> ApiResult<()> {
        self.send_empty(
            self.http
                .delete(self.url(&format!("/collaborate/v1/members/{account}")))
                .bearer_auth(token),
        )
    }

    pub fn invites(&self, token: &str) -> ApiResult<Vec<InviteSummary>> {
        self.get("/auth/v1/invites", Some(token))
    }

    pub fn invite_link(
        &self,
        token: &str,
        project: Option<i64>,
        role: crate::Role,
        uses: u32,
        hours: u64,
    ) -> ApiResult<String> {
        let created: serde_json::Value = self.post(
            "/auth/v1/invites",
            Some(token),
            &serde_json::json!({
                "project": project,
                "role": role,
                "uses": uses,
                "expires_in_hours": hours,
            }),
        )?;
        created
            .get("url")
            .and_then(|url| url.as_str())
            .map(str::to_owned)
            .ok_or_else(|| ApiError::local("the server sent no link"))
    }

    pub fn revoke_invite(&self, token: &str, id: &str) -> ApiResult<()> {
        self.send_empty(
            self.http
                .delete(self.url(&format!("/auth/v1/invites/{id}")))
                .bearer_auth(token),
        )
    }

    fn send_empty(&self, request: reqwest::blocking::RequestBuilder) -> ApiResult<()> {
        let response = request.send().map_err(ApiError::network)?;
        if response.status().is_success() {
            return Ok(());
        }
        Err(self.failure(response))
    }

    pub fn create_invite(
        &self,
        token: &str,
        project: Option<i64>,
        role: crate::Role,
        uses: u32,
    ) -> ApiResult<String> {
        self.invite_link(token, project, role, uses, 24 * 7)
    }

    pub fn snapshot(
        &self,
        token: &str,
        project: &str,
        workspace: &str,
        text_client: u64,
    ) -> ApiResult<(State, u64)> {
        let response = self
            .http
            .get(self.url(&format!(
                "/collaborate/v1/projects/{project}/workspaces/{workspace}/snapshot"
            )))
            .bearer_auth(token)
            .send()
            .map_err(ApiError::network)?;
        if !response.status().is_success() {
            return Err(self.failure(response));
        }
        let seq: u64 = response
            .headers()
            .get("x-collaborate-seq")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| ApiError::local("the snapshot has no seq"))?;
        let packed = response.bytes().map_err(ApiError::network)?;
        let raw =
            zstd::decode_all(&packed[..]).map_err(|error| ApiError::local(error.to_string()))?;
        let snapshot = Snapshot::decode(&raw).map_err(ApiError::local)?;
        let state = State::from_snapshot_owned(snapshot, text_client)
            .map_err(|error| ApiError::local(format!("{error:?}")))?;
        Ok((state, seq))
    }

    pub fn state_at(
        &self,
        token: &str,
        project: &str,
        workspace: &str,
        seq: u64,
        text_client: u64,
    ) -> ApiResult<(State, u64)> {
        let response = self
            .http
            .get(self.url(&format!(
                "/collaborate/v1/projects/{project}/workspaces/{workspace}/state?seq={seq}"
            )))
            .bearer_auth(token)
            .send()
            .map_err(ApiError::network)?;
        if !response.status().is_success() {
            return Err(self.failure(response));
        }
        let reached: u64 = response
            .headers()
            .get("x-collaborate-seq")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| ApiError::local("the state has no seq"))?;
        let packed = response.bytes().map_err(ApiError::network)?;
        let raw =
            zstd::decode_all(&packed[..]).map_err(|error| ApiError::local(error.to_string()))?;
        let snapshot = Snapshot::decode(&raw).map_err(ApiError::local)?;
        let state = State::from_snapshot_owned(snapshot, text_client)
            .map_err(|error| ApiError::local(format!("{error:?}")))?;
        Ok((state, reached))
    }

    pub fn regions(
        &self,
        token: &str,
        project: &str,
        workspace: &str,
        after: u64,
        upto: u64,
    ) -> ApiResult<Vec<(Author, RegionKey, Vec<u8>)>> {
        let mut out = Vec::new();
        let mut after = after;
        while after < upto {
            let response = self
                .http
                .get(self.url(&format!(
                    "/collaborate/v1/projects/{project}/workspaces/{workspace}/regions?after={after}&upto={upto}"
                )))
                .bearer_auth(token)
                .send()
                .map_err(ApiError::network)?;
            if !response.status().is_success() {
                return Err(self.failure(response));
            }
            let reached = response
                .headers()
                .get("x-collaborate-upto")
                .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
                .ok_or_else(|| ApiError::local("the server named no end to its regions page"))?;
            if reached <= after {
                return Err(ApiError::local("the server's regions page did not move on"));
            }
            let packed = response.bytes().map_err(ApiError::network)?;
            let raw = zstd::decode_all(&packed[..])
                .map_err(|error| ApiError::local(error.to_string()))?;
            let page: Vec<(Author, RegionKey, Vec<u8>)> =
                bincode::deserialize(&raw).map_err(|error| ApiError::local(error.to_string()))?;
            out.extend(page);
            after = reached;
        }
        Ok(out)
    }

    pub fn missing_blobs(
        &self,
        token: &str,
        project: &str,
        hashes: &[String],
    ) -> ApiResult<Vec<String>> {
        #[derive(Deserialize)]
        struct Missing {
            missing: Vec<String>,
        }
        let missing: Missing = self.post(
            &format!("/collaborate/v1/projects/{project}/blobs/missing"),
            Some(token),
            &serde_json::json!({ "hashes": hashes }),
        )?;
        Ok(missing.missing)
    }

    pub fn upload_blob(
        &self,
        token: &dyn Fn() -> ApiResult<String>,
        project: &str,
        bytes: &[u8],
    ) -> ApiResult<String> {
        const CHUNK: usize = 8 << 20;
        let hash = blob_name(bytes);
        let path = self.url(&format!("/collaborate/v1/projects/{project}/blobs/{hash}"));
        let head = self
            .http
            .head(&path)
            .bearer_auth(token()?)
            .send()
            .map_err(ApiError::network)?;
        if head.status().is_success() {
            return Ok(hash);
        }
        if head.status() != reqwest::StatusCode::NOT_FOUND {
            return Err(self.failure(head));
        }
        let mut offset: usize = head
            .headers()
            .get("upload-offset")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
            .min(bytes.len());
        loop {
            let end = (offset + CHUNK).min(bytes.len());
            let last = end == bytes.len();
            let mut request = self
                .http
                .put(&path)
                .bearer_auth(token()?)
                .header("upload-offset", offset.to_string())
                .body(bytes[offset..end].to_vec());
            if !last {
                request = request.header("upload-incomplete", "?1");
            }
            let done: serde_json::Value = self.finish(request.send())?;
            if last {
                return Ok(hash);
            }
            offset = done
                .get("offset")
                .and_then(|v| v.as_u64())
                .unwrap_or(end as u64) as usize;
        }
    }

    pub fn download_blob(&self, token: &str, project: &str, hash: &str) -> ApiResult<Vec<u8>> {
        let response = self
            .http
            .get(self.url(&format!("/collaborate/v1/projects/{project}/blobs/{hash}")))
            .bearer_auth(token)
            .send()
            .map_err(ApiError::network)?;
        if !response.status().is_success() {
            return Err(self.failure(response));
        }
        let bytes = response.bytes().map_err(ApiError::network)?.to_vec();
        if blob_name(&bytes) != hash {
            return Err(ApiError::local("the blob arrived damaged"));
        }
        Ok(bytes)
    }
}

pub fn blob_name(bytes: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    if bytes.len() >= 128 * 1024 {
        hasher.update_rayon(bytes);
    } else {
        hasher.update(bytes);
    }
    hasher.finalize().to_hex()[..32].to_owned()
}

fn loopback_callback(
    listener: &std::net::TcpListener,
    state: &str,
    timeout: Duration,
    done: &str,
) -> ApiResult<Vec<(String, String)>> {
    use std::io::{BufRead, BufReader, Write};
    listener.set_nonblocking(true).map_err(ApiError::network)?;
    let deadline = Instant::now() + timeout;
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() > deadline {
                    return Err(ApiError::local("sign-in timed out"));
                }
                asterune_platform::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(error) => return Err(ApiError::network(error)),
        };
        stream.set_nonblocking(false).map_err(ApiError::network)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(ApiError::network)?;
        let mut line = String::new();
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut line).is_err() {
            continue;
        }
        let target = line.split_whitespace().nth(1).unwrap_or_default();
        let Some(query) = target.strip_prefix("/callback?") else {
            let _ = (&stream).write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        };
        let pairs: Vec<(String, String)> = reqwest::Url::parse(&format!("http://x/?{query}"))
            .map_or_else(
                |_| Vec::new(),
                |url| url.query_pairs().into_owned().collect(),
            );
        if !pairs
            .iter()
            .any(|(key, value)| key == "state" && value == state)
        {
            let _ = (&stream).write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        }
        let body = "<!doctype html><meta charset=utf-8><title>Signed in</title><p style=\"font:16px system-ui;text-align:center;margin-top:20vh\">You can close this tab and go back to Asterune Studio.</p>";
        let _ = write!(
            &stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nReferrer-Policy: no-referrer\r\n\r\n{body}",
            body.len()
        );
        let _ = done;
        return Ok(pairs);
    }
}

pub struct TokenStore {
    api: Api,
    tokens: Mutex<Option<Tokens>>,
    until: Mutex<Option<Instant>>,
    saved: Box<dyn Fn(Option<&Tokens>) + Send + Sync>,
}

fn monotonic_expiry(tokens: Option<&Tokens>) -> Option<Instant> {
    let left = tokens?.expires_at_ms.saturating_sub(now_ms());
    Some(Instant::now() + Duration::from_millis(left))
}

impl TokenStore {
    pub fn new(
        api: Api,
        tokens: Option<Tokens>,
        saved: Box<dyn Fn(Option<&Tokens>) + Send + Sync>,
    ) -> Self {
        Self {
            api,
            until: Mutex::new(monotonic_expiry(tokens.as_ref())),
            tokens: Mutex::new(tokens),
            saved,
        }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    pub fn account(&self) -> Option<Account> {
        self.tokens
            .lock()
            .expect("tokens")
            .as_ref()
            .map(|tokens| tokens.account.clone())
    }

    pub fn device(&self) -> Option<i64> {
        self.tokens
            .lock()
            .expect("tokens")
            .as_ref()
            .map(|tokens| tokens.device)
    }

    pub fn set(&self, tokens: Option<Tokens>) {
        (self.saved)(tokens.as_ref());
        *self.until.lock().expect("tokens") = monotonic_expiry(tokens.as_ref());
        self.api.refused.store(false, Ordering::Relaxed);
        *self.tokens.lock().expect("tokens") = tokens;
    }

    pub fn expire_access(&self) {
        if let Some(tokens) = self.tokens.lock().expect("tokens").as_mut() {
            tokens.expires_at_ms = 0;
        }
    }

    pub fn access(&self) -> ApiResult<String> {
        let mut guard = self.tokens.lock().expect("tokens");
        let Some(tokens) = guard.as_ref() else {
            return Err(ApiError {
                status: 401,
                code: "signed_out".into(),
                message: "sign in first".into(),
            });
        };
        let margin = Duration::from_secs(60);
        let refused = self.api.refused.swap(false, Ordering::Relaxed);
        let ticking = self
            .until
            .lock()
            .expect("tokens")
            .is_none_or(|until| Instant::now() + margin < until);
        if !refused && ticking && tokens.expires_at_ms > now_ms() + margin.as_millis() as u64 {
            return Ok(tokens.access_token.clone());
        }
        match self
            .api
            .refresh(&tokens.refresh_token, tokens.account.clone(), tokens.device)
        {
            Ok(fresh) => {
                (self.saved)(Some(&fresh));
                *self.until.lock().expect("tokens") = monotonic_expiry(Some(&fresh));
                let access = fresh.access_token.clone();
                *guard = Some(fresh);
                Ok(access)
            }
            Err(error) if error.is_unauthorized() => {
                (self.saved)(None);
                *guard = None;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
}

#[derive(Debug)]
pub enum LinkEvent {
    Message(ServerMsg),
    Disconnected(String),
    Refused { code: Refusal, message: String },
}

#[cfg_attr(
    target_family = "wasm",
    expect(dead_code, reason = "a page has no link")
)]
enum LinkCommand {
    Send(ClientMsg),
    Retry,
    Reconnect,
    Close,
}

pub struct Link {
    commands: Sender<LinkCommand>,
    events: Receiver<LinkEvent>,
    connected: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

pub type HelloSource = Box<dyn FnMut(bool) -> Result<Hello, ApiError> + Send>;

impl Link {
    pub fn open(url: String, mut hello: HelloSource, wake: Option<Box<dyn Fn() + Send>>) -> Self {
        let (commands, inbox) = mpsc::channel();
        let (outbox, events) = mpsc::channel();
        let connected = Arc::new(AtomicBool::new(false));
        let flag = connected.clone();
        let thread = asterune_platform::thread::Builder::new()
            .name("collaborate-link".into())
            .spawn(move || {
                let emit = |event: LinkEvent| {
                    let _ = outbox.send(event);
                    if let Some(wake) = &wake {
                        wake();
                    }
                };
                let mut backoff = Duration::from_millis(250);
                let mut refused = false;
                let mut stale = false;
                let mut retried = false;
                loop {
                    if refused {
                        match inbox.recv() {
                            Ok(LinkCommand::Retry | LinkCommand::Reconnect) => refused = false,
                            Ok(LinkCommand::Send(_)) => continue,
                            Ok(LinkCommand::Close) | Err(_) => return,
                        }
                    }
                    let outcome = match hello(std::mem::take(&mut stale)) {
                        Ok(hello) => match run_socket(&url, hello, &inbox, &emit, &flag) {
                            Ended::Refused(Refusal::Unauthorized, _) if !retried => {
                                retried = true;
                                stale = true;
                                continue;
                            }
                            outcome => outcome,
                        },
                        Err(error) if error.is_unauthorized() => {
                            Ended::Refused(Refusal::Unauthorized, error.message)
                        }
                        Err(error) => Ended::Dropped(error.to_string(), false),
                    };
                    flag.store(false, Ordering::Relaxed);
                    if matches!(outcome, Ended::Dropped(_, true)) {
                        retried = false;
                    }
                    match outcome {
                        Ended::Closed => return,
                        Ended::Refused(code, message) => {
                            emit(LinkEvent::Refused { code, message });
                            if code == Refusal::Unavailable {
                                refused = false;
                            } else {
                                refused = true;
                                continue;
                            }
                        }
                        Ended::Dropped(reason, welcomed) => {
                            emit(LinkEvent::Disconnected(reason));
                            if welcomed {
                                backoff = Duration::from_millis(250);
                            }
                        }
                    }
                    let jitter = Duration::from_millis(now_ms() % 250);
                    let until = Instant::now() + backoff + jitter;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                    loop {
                        let left = until.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        match inbox.recv_timeout(left) {
                            Ok(LinkCommand::Close) | Err(RecvTimeoutError::Disconnected) => return,
                            Ok(LinkCommand::Retry | LinkCommand::Reconnect) => break,
                            Ok(LinkCommand::Send(_)) | Err(RecvTimeoutError::Timeout) => {}
                        }
                    }
                }
            })
            .expect("a link thread");
        Self {
            commands,
            events,
            connected,
            thread: Some(thread),
        }
    }

    pub fn send(&self, message: ClientMsg) {
        let _ = self.commands.send(LinkCommand::Send(message));
    }

    pub fn retry(&self) {
        let _ = self.commands.send(LinkCommand::Retry);
    }

    pub fn reconnect(&self) {
        let _ = self.commands.send(LinkCommand::Reconnect);
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn try_event(&self) -> Option<LinkEvent> {
        self.events.try_recv().ok()
    }

    pub fn wait_event(&self, timeout: Duration) -> Option<LinkEvent> {
        self.events.recv_timeout(timeout).ok()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.commands.send(LinkCommand::Close);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg_attr(
    target_family = "wasm",
    expect(dead_code, reason = "a page has no link")
)]
enum Ended {
    Closed,
    Refused(Refusal, String),
    Dropped(String, bool),
}

#[derive(Debug)]
pub enum ReplicaEvent {
    Update(Update),
    Welcome(Box<Welcome>),
    Message(ServerMsg),
    Disconnected(String),
    Refused { code: Refusal, message: String },
}

#[derive(Clone, Debug)]
pub struct Target {
    pub project: String,
    pub workspace: String,
    pub formats: Formats,
    pub studio_version: String,
    pub replica: u64,
}

pub struct Replica {
    session: Session,
    link: Link,
    tokens: Arc<TokenStore>,
    target: Target,
    seq: Arc<AtomicU64>,
    resync: Arc<AtomicBool>,
    log: Option<PendingLog>,
    log_failure: Option<String>,
    log_retry: Instant,
    logged: u64,
    fetching: Option<u64>,
    participants: Vec<Participant>,
    me: Option<Participant>,
    hash_checked: Option<(u64, Instant)>,
    loading: Option<Loading>,
}

type Loaded = ApiResult<(State, u64, Vec<(RegionKey, Vec<u8>, RegionEvent)>)>;

struct Loading {
    welcome: Box<Welcome>,
    diverged: bool,
    loaded: Receiver<Loaded>,
}

const HASH_EVERY_ENTRIES: u64 = 1_000;
const HASH_EVERY_TIME: Duration = Duration::from_secs(30);

impl Replica {
    pub fn open(
        tokens: Arc<TokenStore>,
        target: Target,
        session: Session,
        log: Option<PendingLog>,
    ) -> Self {
        let seq = Arc::new(AtomicU64::new(session.seq()));
        let shared = seq.clone();
        let resync = Arc::new(AtomicBool::new(false));
        let resyncing = resync.clone();
        let source = tokens.clone();
        let hello_target = target.clone();
        let hello: HelloSource = Box::new(move |stale| {
            if stale {
                source.expire_access();
            }
            let account = source.account();
            Ok(Hello {
                protocol: wire::PROTOCOL,
                studio_version: hello_target.studio_version.clone(),
                formats: hello_target.formats.clone(),
                token: source.access()?,
                project: hello_target.project.clone(),
                workspace: hello_target.workspace.clone(),
                have_seq: if resyncing.load(Ordering::Relaxed) {
                    0
                } else {
                    shared.load(Ordering::Relaxed)
                },
                replica: hello_target.replica,
                name: account.map(|account| account.name).unwrap_or_default(),
            })
        });
        let link = Link::open(tokens.api().socket_url(), hello, None);
        let logged = if log.is_some() {
            session.last_number()
        } else {
            0
        };
        Self {
            session,
            link,
            tokens,
            target,
            seq,
            resync,
            log,
            log_failure: None,
            log_retry: Instant::now(),
            logged,
            fetching: None,
            participants: Vec::new(),
            me: None,
            hash_checked: None,
            loading: None,
        }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    pub fn me(&self) -> Option<&Participant> {
        self.me.as_ref()
    }

    pub fn participants(&self) -> &[Participant] {
        &self.participants
    }

    pub fn is_live(&self) -> bool {
        self.link.is_connected() && self.session.is_connected()
    }

    pub fn author(&self) -> Author {
        self.session.me()
    }

    pub fn send(&self, message: ClientMsg) {
        self.link.send(message);
    }

    pub fn retry(&self) {
        self.link.retry();
    }

    pub fn edit(&mut self, ops: Vec<Op>, label: &str, agent: Option<u32>) -> Option<u64> {
        let mut last = None;
        for run in crate::op::split(ops, crate::op::SPLIT_BYTES) {
            let Some(batch) = self.session.edit(run, label, agent, now_ms()).cloned() else {
                continue;
            };
            self.log_record(&pending::Record::Batch(batch.clone()));
            last = Some(batch.number);
        }
        self.flush();
        last
    }

    pub fn keep_mine(&mut self, clashes: &[Clash]) -> Update {
        let (update, batch) = self.session.keep_mine(clashes, now_ms());
        if let Some(batch) = batch {
            self.log_record(&pending::Record::Batch(batch));
        }
        self.link.send(ClientMsg::ClashesResolved(
            clashes
                .iter()
                .map(|clash| (clash.batch, clash.op))
                .collect(),
        ));
        self.flush();
        update
    }

    pub fn keep_theirs(&mut self, clashes: &[Clash]) {
        self.link.send(ClientMsg::ClashesResolved(
            clashes
                .iter()
                .map(|clash| (clash.batch, clash.op))
                .collect(),
        ));
    }

    pub fn check_hash(&self) -> bool {
        let ready =
            self.is_live() && self.session.pending_ops() == 0 && !self.session.is_catching_up();
        if ready {
            self.link.send(ClientMsg::Hash {
                seq: self.session.seq(),
                hash: self.session.confirmed().hash(),
            });
        }
        ready
    }

    fn log_record(&mut self, record: &pending::Record) {
        if self.log_failure.is_some() {
            self.repair_log();
            return;
        }
        let Some(log) = &mut self.log else {
            return;
        };
        match log.append(record) {
            Ok(()) => {
                if let pending::Record::Batch(batch) = record {
                    self.logged = self.logged.max(batch.number);
                }
            }
            Err(error) => {
                self.log_failure = Some(error.to_string());
                self.log_retry = Instant::now() + Duration::from_secs(2);
            }
        }
    }

    pub fn log_failure(&self) -> Option<&str> {
        self.log_failure.as_deref()
    }

    fn repair_log(&mut self) {
        if Instant::now() < self.log_retry {
            return;
        }
        self.log_retry = Instant::now() + Duration::from_secs(2);
        let missing: Vec<Batch> = self
            .session
            .pending()
            .map(|pending| pending.batch.clone())
            .filter(|batch| batch.number > self.logged)
            .collect();
        let Some(log) = &mut self.log else {
            return;
        };
        for batch in missing {
            let number = batch.number;
            if let Err(error) = log.append(&pending::Record::Batch(batch)) {
                self.log_failure = Some(error.to_string());
                return;
            }
            self.logged = number;
        }
        self.log_failure = None;
    }

    fn flush(&mut self) {
        for batch in self.session.outgoing(now_ms()) {
            self.link.send(ClientMsg::Submit(batch));
        }
    }

    fn fetch(&mut self, since: u64) {
        if self.fetching != Some(since) {
            self.fetching = Some(since);
            self.link.send(ClientMsg::Fetch { since });
        }
    }

    fn gap(&mut self, gap: Gap) {
        self.fetch(gap.have);
    }

    fn welcomed(&mut self, welcome: Box<Welcome>, out: &mut Vec<ReplicaEvent>) {
        if !welcome.clashes.is_empty() {
            out.push(ReplicaEvent::Update(Update {
                clashes: welcome.clashes.clone(),
                ..Update::default()
            }));
        }
        self.log_record(&pending::Record::Acked(welcome.acked));
        out.push(ReplicaEvent::Welcome(welcome));
        self.flush();
    }

    fn load_snapshot(&mut self, welcome: Box<Welcome>, diverged: bool) {
        let (done, loaded) = mpsc::channel();
        let failed = done.clone();
        let tokens = Arc::clone(&self.tokens);
        let (project, workspace) = (self.target.project.clone(), self.target.workspace.clone());
        let text_client = self.session.view().text_client();
        let had = self.session.seq();
        let me = self.session.me();
        let spawned = asterune_platform::thread::Builder::new()
            .name("collaborate-snapshot".into())
            .spawn(move || {
                let fetched = tokens.access().and_then(|token| {
                    let api = tokens.api();
                    let (state, seq) = api.snapshot(&token, &project, &workspace, text_client)?;
                    if diverged {
                        return Ok((state, seq, Vec::new()));
                    }
                    let regions = api
                        .regions(&token, &project, &workspace, had, seq)?
                        .into_iter()
                        .map(|(author, region, delta)| {
                            let event =
                                if (author.account, author.device) == (me.account, me.device) {
                                    RegionEvent::Confirmed
                                } else {
                                    RegionEvent::Remote
                                };
                            (region, delta, event)
                        })
                        .collect();
                    Ok((state, seq, regions))
                });
                let _ = done.send(fetched);
            });
        if let Err(error) = spawned {
            let _ = failed.send(Err(ApiError::network(error)));
        }
        self.loading = Some(Loading {
            welcome,
            diverged,
            loaded,
        });
    }

    fn finish_loading(&mut self, wait: Duration, out: &mut Vec<ReplicaEvent>) {
        let Some(loading) = &self.loading else {
            return;
        };
        let fetched = match loading.loaded.recv_timeout(wait) {
            Ok(fetched) => fetched,
            Err(RecvTimeoutError::Timeout) => return,
            Err(RecvTimeoutError::Disconnected) => {
                Err(ApiError::network("the snapshot thread ended"))
            }
        };
        let Loading {
            welcome, diverged, ..
        } = self.loading.take().expect("checked above");
        match fetched {
            Ok((state, seq, regions)) => {
                let mut update = self.session.reset(state, seq, welcome.acked);
                update.regions.splice(0..0, regions);
                update.reloaded = diverged;
                out.push(ReplicaEvent::Update(update));
                self.fetching = None;
                if self.session.seq() < welcome.seq {
                    self.fetch(self.session.seq());
                }
            }
            Err(error) => out.push(ReplicaEvent::Disconnected(format!(
                "could not load the workspace: {error}"
            ))),
        }
        self.welcomed(welcome, out);
    }

    pub fn all_regions(
        &self,
    ) -> impl FnOnce() -> ApiResult<Vec<(RegionKey, Vec<u8>, RegionEvent)>> + Send + 'static {
        let tokens = Arc::clone(&self.tokens);
        let (project, workspace) = (self.target.project.clone(), self.target.workspace.clone());
        let seq = self.session.seq();
        let own: Vec<_> = self
            .session
            .pending()
            .flat_map(|pending| &pending.batch.ops)
            .filter_map(|op| match op {
                Op::Region { region, delta } => {
                    Some((region.clone(), delta.clone(), RegionEvent::Local))
                }
                _ => None,
            })
            .collect();
        move || {
            let token = tokens.access()?;
            let mut regions: Vec<_> = tokens
                .api()
                .regions(&token, &project, &workspace, 0, seq)?
                .into_iter()
                .map(|(_, region, delta)| (region, delta, RegionEvent::Remote))
                .collect();
            regions.extend(own);
            Ok(regions)
        }
    }

    pub fn poll(&mut self, wait: Duration) -> Vec<ReplicaEvent> {
        let mut out = Vec::new();
        if self.loading.is_some() {
            self.finish_loading(wait, &mut out);
        }
        let mut next = if self.loading.is_some() {
            None
        } else if wait.is_zero() || !out.is_empty() {
            self.link.try_event()
        } else {
            self.link.wait_event(wait)
        };
        while let Some(event) = next {
            self.event(event, &mut out);
            next = if self.loading.is_some() {
                None
            } else {
                self.link.try_event()
            };
        }
        self.seq.store(self.session.seq(), Ordering::Relaxed);
        if self.log_failure.is_some() {
            self.repair_log();
        }
        let seq = self.session.seq();
        let due = self.hash_checked.is_none_or(|(at, when)| {
            seq != at
                && (seq - at.min(seq) >= HASH_EVERY_ENTRIES || when.elapsed() >= HASH_EVERY_TIME)
        });
        if due && self.check_hash() {
            self.hash_checked = Some((seq, Instant::now()));
        }
        out
    }

    fn event(&mut self, event: LinkEvent, out: &mut Vec<ReplicaEvent>) {
        match event {
            LinkEvent::Disconnected(reason) => {
                self.session.disconnected();
                self.fetching = None;
                out.push(ReplicaEvent::Disconnected(reason));
            }
            LinkEvent::Refused { code, message } => {
                self.session.disconnected();
                out.push(ReplicaEvent::Refused { code, message });
            }
            LinkEvent::Message(message) => self.message(message, out),
        }
    }

    fn message(&mut self, message: ServerMsg, out: &mut Vec<ReplicaEvent>) {
        match message {
            ServerMsg::Welcome(welcome) => {
                self.fetching = None;
                let diverged = self.resync.swap(false, Ordering::Relaxed);
                self.me = Some(welcome.you.clone());
                self.participants = welcome.participants.clone();
                self.participants.push(welcome.you.clone());
                if welcome.snapshot {
                    self.load_snapshot(welcome, diverged);
                    return;
                }
                out.push(ReplicaEvent::Update(
                    self.session.welcome(welcome.seq, welcome.acked),
                ));
                self.welcomed(welcome, out);
            }
            ServerMsg::Entries(entries) => {
                let (update, gap) = self.session.receive_all(&entries);
                if !update.is_empty() {
                    out.push(ReplicaEvent::Update(update));
                }
                if let Some(gap) = gap {
                    self.gap(gap);
                }
                if self
                    .fetching
                    .is_some_and(|since| self.session.seq() > since)
                {
                    self.fetching = None;
                }
                self.flush();
            }
            ServerMsg::Ack {
                number,
                seq,
                skipped,
                clashes,
            } => match self.session.ack(number, seq, &skipped, clashes) {
                Ok(update) => {
                    self.log_record(&pending::Record::Acked(number));
                    if !update.is_empty() {
                        out.push(ReplicaEvent::Update(update));
                    }
                }
                Err(gap) => self.gap(gap),
            },
            ServerMsg::Reject { number, reason } => {
                let update = self.session.reject(number, reason);
                self.log_record(&pending::Record::Acked(number));
                out.push(ReplicaEvent::Update(update));
            }
            ServerMsg::Diverged { seq } => {
                tracing::warn!("this copy differs from the server's at {seq}; reloading");
                self.resync.store(true, Ordering::Relaxed);
                self.link.reconnect();
            }
            ServerMsg::Joined(participant) => {
                self.participants.retain(|known| known.id != participant.id);
                self.participants.push(participant.clone());
                out.push(ReplicaEvent::Message(ServerMsg::Joined(participant)));
            }
            ServerMsg::Left(id) => {
                self.participants.retain(|known| known.id != id);
                out.push(ReplicaEvent::Message(ServerMsg::Left(id)));
            }
            ServerMsg::Rules(rules) => {
                if let Some(me) = &mut self.me {
                    me.role = rules.role;
                }
                out.push(ReplicaEvent::Message(ServerMsg::Rules(rules)));
            }
            other => out.push(ReplicaEvent::Message(other)),
        }
    }

    pub fn compact_log(&mut self) {
        let waiting: Vec<Batch> = self
            .session
            .pending()
            .map(|pending| pending.batch.clone())
            .collect();
        let last = self.session.last_number();
        if let Some(log) = &mut self.log
            && let Err(error) = log.compact(&waiting, last)
        {
            tracing::warn!("could not compact the pending log: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_log_is_rewritten_after_full_disk() {
        let Some(dir) = crate::pending::small_disk::enter(
            "client::tests::pending_log_is_rewritten_after_full_disk",
        ) else {
            return;
        };
        let ballast = dir.join("ballast");
        let path = dir.join("pending.log");
        let (log, _, _) = PendingLog::open(&path).unwrap();
        let api = Api::new("http://127.0.0.1:9").unwrap();
        let tokens = Arc::new(TokenStore::new(api, None, Box::new(|_| {})));
        let me = Author {
            account: 1,
            device: 7,
            agent: None,
        };
        let session = Session::new(me, crate::State::new(7), 0);
        let target = Target {
            project: "castle".into(),
            workspace: "main".into(),
            formats: Formats {
                scene: 3,
                region: 1,
                cell: 1,
                sdk: "26.1".into(),
            },
            studio_version: "test".into(),
            replica: 7,
        };
        let mut replica = Replica::open(tokens, target, session, Some(log));
        let edit = |replica: &mut Replica, id: u64| {
            let name = crate::Value::string(&"n".repeat(20_000));
            let record = crate::Record::new(id, "Part", None).with(crate::Field::Name, name);
            let made = replica.edit(
                vec![crate::Op::Create {
                    records: vec![record],
                }],
                "Add",
                None,
            );
            assert!(made.is_some());
        };
        asterune_platform::fs::write(&ballast, vec![0u8; 512 << 10]).unwrap();
        let mut made = 0;
        while replica.log_failure().is_none() {
            made += 1;
            edit(&mut replica, made);
            assert!(made < 100, "the disk never filled");
        }
        for _ in 0..3 {
            made += 1;
            edit(&mut replica, made);
        }
        asterune_platform::fs::remove_file(&ballast).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while replica.log_failure().is_some() {
            replica.poll(Duration::from_millis(50));
            assert!(Instant::now() < deadline, "the log was never rewritten");
        }
        drop(replica);
        let (_, waiting, last) = PendingLog::open(&path).unwrap();
        assert_eq!(waiting.len() as u64, made, "every edit is in the log");
        assert_eq!(last, made);
    }

    #[test]
    fn invite_links_split() {
        assert_eq!(
            parse_invite(" https://h.example.com/invite/abc_DEF-1 "),
            Some(("https://h.example.com".to_string(), "abc_DEF-1".to_string()))
        );
        assert_eq!(parse_invite("https://h.example.com/invite/"), None);
        assert_eq!(parse_invite("https://h.example.com/projects/x"), None);
        assert_eq!(
            parse_invite(
                "asterune://collaborate/join?invite=https%3A%2F%2Fh.example.com%2Finvite%2Fq9"
            ),
            Some(("https://h.example.com".into(), "q9".into()))
        );
        assert_eq!(parse_invite("asterune://collaborate/join?other=1"), None);
    }

    #[test]
    fn socket_url_follows_scheme() {
        assert_eq!(
            Api::new("https://h.example.com/").unwrap().socket_url(),
            "wss://h.example.com/collaborate/v1/socket"
        );
        assert_eq!(
            Api::new("http://127.0.0.1:7800").unwrap().socket_url(),
            "ws://127.0.0.1:7800/collaborate/v1/socket"
        );
    }
}
