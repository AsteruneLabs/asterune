use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use anyhow::{Context, Result};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

const LOOK: Duration = if cfg!(test) {
    Duration::from_millis(20)
} else {
    Duration::from_secs(30)
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Certificate {
    pub chain: PathBuf,
    pub key: PathBuf,
}

#[derive(Eq, PartialEq)]
struct Pem {
    chain: Vec<u8>,
    key: Vec<u8>,
}

impl Certificate {
    fn read(&self) -> Result<Pem> {
        let read = |path: &PathBuf| {
            std::fs::read(path).with_context(|| format!("failed to read {}", path.display()))
        };
        Ok(Pem {
            chain: read(&self.chain)?,
            key: read(&self.key)?,
        })
    }
}

impl Pem {
    fn certified(&self) -> Result<CertifiedKey> {
        let chain = CertificateDer::pem_slice_iter(&self.chain)
            .collect::<Result<Vec<_>, _>>()
            .context("the web certificate is not PEM")?;
        anyhow::ensure!(
            !chain.is_empty(),
            "the web certificate's file holds no certificate"
        );
        let key = PrivateKeyDer::from_pem_slice(&self.key)
            .context("the web certificate's key is not PEM")?;
        CertifiedKey::from_der(chain, key, &rustls::crypto::aws_lc_rs::default_provider())
            .context("the web certificate and its key do not go together")
    }
}

pub(super) struct Served {
    files: Certificate,
    now: RwLock<Arc<CertifiedKey>>,
}

impl std::fmt::Debug for Served {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.files.fmt(formatter)
    }
}

impl ResolvesServerCert for Served {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let now = self.now.read().unwrap_or_else(PoisonError::into_inner);
        Some(Arc::clone(&now))
    }
}

impl Served {
    pub(super) fn new(files: &Certificate) -> Result<Arc<Self>> {
        let read = files.read()?;
        let served = Arc::new(Self {
            files: files.clone(),
            now: RwLock::new(Arc::new(read.certified()?)),
        });
        tokio::spawn(follow(Arc::downgrade(&served), files.clone(), read));
        Ok(served)
    }

    pub(super) fn tls(
        self: &Arc<Self>,
        versions: &[&'static rustls::SupportedProtocolVersion],
        name: Option<&[u8]>,
    ) -> Result<rustls::ServerConfig> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)?
            .with_no_client_auth()
            .with_cert_resolver(Arc::<Self>::clone(self));
        config.alpn_protocols.extend(name.map(<[u8]>::to_vec));
        Ok(config)
    }
}

async fn follow(served: std::sync::Weak<Served>, files: Certificate, read: Pem) {
    let mut last = Ok(read);
    loop {
        tokio::time::sleep(LOOK).await;
        let files = files.clone();
        let found = tokio::task::spawn_blocking(move || files.read()).await;
        let Some(served) = served.upgrade() else {
            return;
        };
        let found = found
            .map_err(anyhow::Error::from)
            .flatten()
            .map_err(|error| format!("{error:#}"));
        if found == last {
            continue;
        }
        let renewed = match &found {
            Ok(pem) => pem.certified().map_err(|error| format!("{error:#}")),
            Err(error) => Err(error.clone()),
        };
        match renewed {
            Ok(renewed) => {
                *served.now.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(renewed);
                tracing::info!("The web certificate was renewed");
            }
            Err(error) => {
                tracing::warn!(error, "The web certificate from before stays in use");
            }
        }
        last = found;
    }
}
