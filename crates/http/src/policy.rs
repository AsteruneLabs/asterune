use std::net::IpAddr;
#[cfg(not(target_family = "wasm"))]
use std::{net::SocketAddr, sync::Arc};

#[derive(Clone, Debug)]
pub struct EgressPolicy {
    pub enabled: bool,
    pub allow_private_networks: bool,
    pub allowed_hosts: Vec<String>,
}

impl Default for EgressPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_private_networks: false,
            allowed_hosts: Vec::new(),
        }
    }
}

impl EgressPolicy {
    pub fn off() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    pub fn open() -> Self {
        Self {
            allow_private_networks: true,
            ..Self::default()
        }
    }

    pub(crate) fn kept_to<S: AsRef<str>>(&self, hosts: &[S]) -> Option<Self> {
        let allowed_hosts: Vec<String> = hosts
            .iter()
            .map(|host| {
                let host = host.as_ref().trim();
                match host.strip_prefix("*.") {
                    Some(domain) => format!(".{domain}"),
                    None => host.to_owned(),
                }
            })
            .filter(|host| !host.is_empty() && host != ".")
            .collect();
        (!allowed_hosts.is_empty()).then(|| Self {
            allowed_hosts,
            ..self.clone()
        })
    }

    pub fn admits_host(&self, host: &str) -> bool {
        if self.allowed_hosts.is_empty() {
            return true;
        }
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.allowed_hosts.iter().any(|allowed| {
            let allowed = allowed.trim().trim_end_matches('.').to_ascii_lowercase();
            match allowed.strip_prefix('.') {
                Some(domain) => host == domain || host.ends_with(&format!(".{domain}")),
                None => host == allowed,
            }
        })
    }

    pub fn admits_url(&self, url: &url::Url) -> Result<(), String> {
        let host = url
            .host_str()
            .ok_or_else(|| "that URL names no host".to_owned())?
            .trim_matches(['[', ']']);
        if !self.admits_host(host) {
            return Err(format!("the Http policy does not allow requests to {host}"));
        }
        if !self.allow_private_networks
            && let Ok(address) = host.parse::<IpAddr>()
            && is_private(address)
        {
            return Err(private(host, address));
        }
        Ok(())
    }

    pub fn check_url(&self, text: &str, schemes: &[&str]) -> Result<url::Url, String> {
        if !self.enabled {
            return Err("Http is turned off here".into());
        }
        let url: url::Url = text.parse().map_err(|_| format!("{text} is not a URL"))?;
        if !schemes.contains(&url.scheme()) {
            return Err(format!(
                "Http will not make a {} request here",
                url.scheme()
            ));
        }
        self.admits_url(&url)?;
        Ok(url)
    }
}

fn private(host: &str, address: IpAddr) -> String {
    format!(
        "{host} resolves to {address}, which is inside a private network; \
         an operator who meant this can allow it in the Http policy"
    )
}

pub fn is_private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_unspecified()
                || ip.is_documentation()
                || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
                || ip.octets()[0] == 0
                || ip.octets()[0] >= 240
        }
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_multicast()
                || ip.is_unspecified()
                || (ip.segments()[0] & 0xffc0) == 0xfe80
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| is_private(IpAddr::V4(mapped)))
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) async fn resolve_checked(
    policy: &EgressPolicy,
    host: &str,
    port: u16,
) -> Result<Vec<SocketAddr>, String> {
    if !policy.admits_host(host) {
        return Err(format!("the Http policy does not allow requests to {host}"));
    }
    let found: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|error| format!("{host} could not be resolved: {error}"))?
        .collect();
    if found.is_empty() {
        return Err(format!("{host} resolves to nothing"));
    }
    if !policy.allow_private_networks
        && let Some(address) = found.iter().find(|address| is_private(address.ip()))
    {
        return Err(private(host, address.ip()));
    }
    Ok(found)
}

#[cfg(not(target_family = "wasm"))]
pub(crate) struct Resolver(pub(crate) Arc<EgressPolicy>);

#[cfg(not(target_family = "wasm"))]
impl reqwest::dns::Resolve for Resolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let policy = Arc::clone(&self.0);
        Box::pin(async move {
            let found = resolve_checked(&policy, name.as_str(), 0)
                .await
                .map_err(|why| -> Box<dyn std::error::Error + Send + Sync> { why.into() })?;
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses_rejected() {
        for address in [
            "127.0.0.1",
            "0.0.0.0",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "224.0.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(
                is_private(address.parse().unwrap()),
                "{address} was treated as public"
            );
        }
        for address in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(
                !is_private(address.parse().unwrap()),
                "{address} was treated as private"
            );
        }
    }

    #[test]
    fn allowlist_matches_hosts_and_subdomains() {
        let policy = EgressPolicy {
            allowed_hosts: vec!["api.example.com".into(), ".internal.test".into()],
            ..EgressPolicy::default()
        };
        assert!(policy.admits_host("api.example.com"));
        assert!(
            policy.admits_host("API.Example.com"),
            "a host is not case sensitive"
        );
        assert!(
            policy.admits_host("api.example.com."),
            "a trailing dot is the same host"
        );
        assert!(!policy.admits_host("evil.com"));
        assert!(
            !policy.admits_host("api.example.com.evil.com"),
            "a suffix is not a match"
        );
        assert!(policy.admits_host("internal.test"));
        assert!(policy.admits_host("build.internal.test"));
        assert!(!policy.admits_host("notinternal.test"));
        assert!(EgressPolicy::default().admits_host("anywhere.example"));
    }

    #[test]
    fn literals_and_schemes_are_checked() {
        let policy = EgressPolicy::default();
        assert!(
            policy
                .check_url("http://127.0.0.1:9/secret", &["http"])
                .unwrap_err()
                .contains("private")
        );
        assert!(
            policy
                .check_url("http://[::1]/", &["http"])
                .unwrap_err()
                .contains("private")
        );
        assert!(
            policy
                .check_url("ftp://example.com/", &["http", "https"])
                .is_err()
        );
        assert!(
            EgressPolicy::off()
                .check_url("https://example.com/", &["https"])
                .unwrap_err()
                .contains("off")
        );
        assert!(
            EgressPolicy::open()
                .check_url("http://127.0.0.1:9/", &["http"])
                .is_ok()
        );
    }
}
