#[cfg(not(target_family = "wasm"))]
pub use blocking::fetch_bytes;
#[cfg(target_family = "wasm")]
pub use page::{arriving, fetch_bytes};

const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub struct TransientFetch(pub String);

impl std::fmt::Display for TransientFetch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TransientFetch {}

pub fn is_transient(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| cause.downcast_ref::<TransientFetch>().is_some())
}

#[cfg(not(target_family = "wasm"))]
mod blocking {
    use std::io::Read;
    use std::sync::OnceLock;

    use anyhow::{Result, bail};
    use asterune_platform::time::Duration;

    use super::{MAX_ASSET_BYTES, TransientFetch};

    const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

    fn client() -> &'static reqwest::blocking::Client {
        static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
        CLIENT.get_or_init(|| {
            reqwest::blocking::Client::builder()
                .tls_backend_preconfigured(asterune_tls::client_config())
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(REQUEST_TIMEOUT)
                .build()
                .expect("failed to build engine http client")
        })
    }

    pub fn fetch_bytes(url: &str) -> Result<Vec<u8>> {
        let response = client()
            .get(url)
            .send()
            .map_err(|error| TransientFetch(format!("failed to fetch {url}: {error}")))?;
        let status = response.status();
        if status.is_server_error()
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || status == reqwest::StatusCode::REQUEST_TIMEOUT
        {
            return Err(TransientFetch(format!("fetching {url} returned {status}")).into());
        }
        if !status.is_success() {
            bail!("fetching {url} returned {status}");
        }

        let mut limited = response.take(MAX_ASSET_BYTES + 1);
        let mut bytes = Vec::new();
        limited
            .read_to_end(&mut bytes)
            .map_err(|error| TransientFetch(format!("failed to read body of {url}: {error}")))?;
        if bytes.len() as u64 > MAX_ASSET_BYTES {
            bail!("asset {url} exceeds {MAX_ASSET_BYTES} bytes");
        }
        Ok(bytes)
    }
}

#[cfg(target_family = "wasm")]
mod page {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use anyhow::{Result, anyhow};
    use asterune_http::page::{DownloadError, download};

    use super::{MAX_ASSET_BYTES, TransientFetch};

    type Download = Option<Result<Vec<u8>, DownloadError>>;

    thread_local! {
        static DOWNLOADS: RefCell<HashMap<String, Download>> = RefCell::default();
    }

    pub fn arriving(url: &str) -> bool {
        let known = DOWNLOADS.with_borrow(|downloads| downloads.get(url).map(Option::is_none));
        known.unwrap_or_else(|| {
            DOWNLOADS.with_borrow_mut(|downloads| downloads.insert(url.to_owned(), None));
            let url = url.to_owned();
            wasm_bindgen_futures::spawn_local(async move {
                let done = download(&url, MAX_ASSET_BYTES, |_, _| ()).await;
                DOWNLOADS.with_borrow_mut(|downloads| downloads.insert(url, Some(done)));
            });
            true
        })
    }

    pub fn fetch_bytes(url: &str) -> Result<Vec<u8>> {
        if arriving(url) {
            return Err(TransientFetch(format!("{url} has not arrived yet")).into());
        }
        match DOWNLOADS.with_borrow_mut(|downloads| downloads.remove(url)) {
            Some(Some(Ok(bytes))) => Ok(bytes),
            Some(Some(Err(error))) if error.transient => Err(TransientFetch(error.why).into()),
            Some(Some(Err(error))) => Err(anyhow!(error.why)),
            Some(None) | None => Err(TransientFetch(format!("{url} did not arrive")).into()),
        }
    }
}
