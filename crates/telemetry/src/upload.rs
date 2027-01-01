#[cfg(not(target_family = "wasm"))]
use asterune_platform::time::Duration;
use std::path::{Path, PathBuf};

use crate::outbox::{self, Outbox};

pub enum Pass {
    Done,
    Retry,
}

#[cfg(not(target_family = "wasm"))]
use reqwest::blocking::Client;

#[cfg(target_family = "wasm")]
enum Client {}

pub struct Uploader {
    endpoint: String,
    client: Option<Client>,
    user_agent: String,
    directory: PathBuf,
}

impl Uploader {
    pub fn new(endpoint: String, user_agent: String, directory: PathBuf) -> Self {
        Self {
            endpoint: endpoint.trim_end_matches('/').to_owned(),
            client: None,
            user_agent,
            directory,
        }
    }

    pub fn run(&mut self, outbox: &Outbox) -> Pass {
        let mut forgotten = outbox::forgotten(&self.directory);
        while let Some(install) = forgotten.first().cloned() {
            match self.erase(&install) {
                Sent::Taken | Sent::Refused(_) => {
                    forgotten.remove(0);
                    outbox::write_forgotten(&self.directory, &forgotten);
                }
                Sent::Later => return Pass::Retry,
            }
        }
        for path in outbox.list() {
            match self.send(&path) {
                Sent::Taken => {
                    let _ = asterune_platform::fs::remove_file(&path);
                }
                Sent::Refused(why) => {
                    tracing::warn!("The telemetry server refused a report ({why}); it is dropped");
                    let _ = asterune_platform::fs::remove_file(&path);
                }
                Sent::Later => return Pass::Retry,
            }
        }
        Pass::Done
    }

    #[cfg(target_family = "wasm")]
    fn erase(&mut self, _install: &str) -> Sent {
        Sent::Later
    }

    #[cfg(target_family = "wasm")]
    fn send(&mut self, _path: &Path) -> Sent {
        Sent::Later
    }

    #[cfg(not(target_family = "wasm"))]
    fn client(&mut self) -> Option<&Client> {
        if self.client.is_none() {
            self.client = Client::builder()
                .tls_backend_preconfigured(asterune_tls::client_config())
                .timeout(Duration::from_secs(30))
                .user_agent(self.user_agent.clone())
                .build()
                .ok();
        }
        self.client.as_ref()
    }

    #[cfg(not(target_family = "wasm"))]
    fn erase(&mut self, install: &str) -> Sent {
        let url = format!("{}/v1/installs/{install}", self.endpoint);
        let Some(client) = self.client() else {
            return Sent::Later;
        };
        match client.delete(url).send() {
            Ok(response) if response.status().as_u16() == 404 => Sent::Taken,
            Ok(response) => classify(response.status().as_u16()),
            Err(error) => {
                tracing::debug!("Telemetry erase failed: {error}");
                Sent::Later
            }
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn send(&mut self, path: &Path) -> Sent {
        let Ok(body) = asterune_platform::fs::read(path) else {
            return Sent::Refused("its file cannot be read".to_owned());
        };
        let Ok(compressed) = zstd::encode_all(body.as_slice(), 3) else {
            return Sent::Refused("it cannot be compressed".to_owned());
        };
        let url = format!("{}/v1/reports", self.endpoint);
        let Some(client) = self.client() else {
            return Sent::Later;
        };
        let response = client
            .post(url)
            .header("Content-Type", "application/json")
            .header("Content-Encoding", "zstd")
            .body(compressed)
            .send();
        match response {
            Ok(response) => match classify(response.status().as_u16()) {
                Sent::Refused(status) => Sent::Refused(refusal(status, response.text().ok())),
                sent => sent,
            },
            Err(error) => {
                tracing::debug!("Telemetry upload failed: {error}");
                Sent::Later
            }
        }
    }
}

enum Sent {
    Taken,
    Refused(String),
    Later,
}

fn classify(status: u16) -> Sent {
    match status {
        200..=299 | 409 => Sent::Taken,
        408 | 425 | 429 | 500..=599 => Sent::Later,
        300..=399 | 404 => Sent::Later,
        other => Sent::Refused(other.to_string()),
    }
}

#[cfg(not(target_family = "wasm"))]
fn refusal(status: String, body: Option<String>) -> String {
    let reason: Option<String> = body
        .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
        .and_then(|body| Some(body.get("error")?.as_str()?.chars().take(200).collect()));
    match reason {
        Some(reason) => format!("{status}: {reason}"),
        None => status,
    }
}
