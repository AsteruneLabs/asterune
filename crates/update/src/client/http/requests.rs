use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use asterune_platform::time::Duration;
pub use reqwest::blocking::Client;

use super::{Progress, part_path, sha256_file};
use crate::client::Error;
use crate::manifest::Artifact;

pub fn client() -> Result<Client, Error> {
    reqwest::blocking::Client::builder()
        .tls_backend_preconfigured(asterune_tls::client_config())
        .user_agent("Asterune")
        .connect_timeout(Duration::from_secs(15))
        .timeout(None)
        .build()
        .map_err(|error| Error::Network(error.to_string()))
}

pub fn fetch(client: &Client, url: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|error| Error::Network(format!("{url}: {error}")))?;
    if !response.status().is_success() {
        return Err(Error::Network(format!("{url}: {}", response.status())));
    }
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| Error::Network(format!("{url}: {error}")))?;
    if bytes.len() as u64 > limit {
        return Err(Error::Network(format!("{url}: larger than {limit} bytes")));
    }
    Ok(bytes)
}

pub fn download(
    client: &Client,
    artifact: &Artifact,
    destination: &Path,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    if asterune_platform::fs::is_file(destination) && sha256_file(destination)? == artifact.sha256 {
        return Ok(());
    }
    if let Some(parent) = destination.parent() {
        asterune_platform::fs::create_dir_all(parent)?;
    }
    let part = part_path(destination);
    let mut have = asterune_platform::fs::metadata(&part)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if have > artifact.size {
        let _ = asterune_platform::fs::remove_file(&part);
        have = 0;
    }
    if have < artifact.size {
        let mut request = client.get(&artifact.url);
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let mut response = request
            .send()
            .map_err(|error| Error::Network(format!("{}: {error}", artifact.url)))?;
        let resumed = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        if !response.status().is_success() {
            return Err(Error::Network(format!(
                "{}: {}",
                artifact.url,
                response.status()
            )));
        }
        if !resumed {
            have = 0;
        }
        let mut file = asterune_platform::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)?;
        let mut buffer = vec![0u8; 1 << 16];
        progress(Progress {
            done: have,
            total: artifact.size,
        });
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let read = response
                .read(&mut buffer)
                .map_err(|error| Error::Network(format!("{}: {error}", artifact.url)))?;
            if read == 0 {
                break;
            }
            have += read as u64;
            if have > artifact.size {
                drop(file);
                let _ = asterune_platform::fs::remove_file(&part);
                return Err(Error::Verify(format!(
                    "{} is larger than the manifest says",
                    artifact.url
                )));
            }
            file.write_all(&buffer[..read])?;
            progress(Progress {
                done: have,
                total: artifact.size,
            });
        }
        file.sync_all()?;
    }
    if have != artifact.size {
        return Err(Error::Network(format!(
            "{}: the download stopped at {have} of {} bytes",
            artifact.url, artifact.size
        )));
    }
    let digest = sha256_file(&part)?;
    if digest != artifact.sha256 {
        let _ = asterune_platform::fs::remove_file(&part);
        return Err(Error::Verify(format!(
            "{} does not match the signed manifest (sha256 {digest})",
            artifact.url
        )));
    }
    asterune_platform::fs::rename(&part, destination)?;
    Ok(())
}
