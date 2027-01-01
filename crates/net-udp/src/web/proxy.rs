use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use anyhow::{Context, Result, ensure};
use tokio_tungstenite::tungstenite::http::HeaderMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proxy {
    network: IpAddr,
    prefix: u32,
}

fn bits(address: IpAddr) -> (u128, u32) {
    match address {
        IpAddr::V4(address) => (u128::from(address.to_bits()) << 96, 32),
        IpAddr::V6(address) => (address.to_bits(), 128),
    }
}

impl FromStr for Proxy {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let wrong = || format!("{text:?} is not an address or a range like 10.0.0.0/8");
        let network: IpAddr = address.trim().parse().with_context(wrong)?;
        let (_, length) = bits(network);
        let prefix = match prefix {
            Some(prefix) => prefix.trim().parse().with_context(wrong)?,
            None => length,
        };
        ensure!(prefix <= length, wrong());
        Ok(Self { network, prefix })
    }
}

impl Proxy {
    fn covers(&self, address: IpAddr) -> bool {
        let ((network, length), (address, other)) = (bits(self.network), bits(address));
        length == other
            && (network ^ address)
                .checked_shr(128 - self.prefix)
                .is_none_or(|differs| differs == 0)
    }
}

pub(super) fn is_trusted(proxies: &[Proxy], address: IpAddr) -> bool {
    let address = address.to_canonical();
    proxies.iter().any(|proxy| proxy.covers(address))
}

pub(super) fn visitor(proxies: &[Proxy], from: SocketAddr, headers: &HeaderMap) -> SocketAddr {
    let mut at = from.ip().to_canonical();
    let passed_on: Vec<&str> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .collect();
    for address in passed_on.into_iter().rev() {
        if !is_trusted(proxies, at) {
            break;
        }
        let address = address
            .parse::<IpAddr>()
            .or_else(|_| address.parse::<SocketAddr>().map(|address| address.ip()));
        let Ok(address) = address else { break };
        at = address.to_canonical();
    }
    if at == from.ip().to_canonical() {
        return from;
    }
    SocketAddr::new(at, from.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(proxies: &[&str], from: &str, headers: &[&str]) -> String {
        let proxies: Vec<Proxy> = proxies.iter().map(|text| text.parse().unwrap()).collect();
        let mut map = HeaderMap::new();
        for header in headers {
            map.append("x-forwarded-for", header.parse().unwrap());
        }
        visitor(&proxies, format!("{from}:9").parse().unwrap(), &map)
            .ip()
            .to_string()
    }

    #[test]
    fn forwarded_address_counts_from_trusted_proxy_only() {
        for (proxies, from, headers, address) in [
            (
                &["10.0.0.1"][..],
                "10.0.0.1",
                &["203.0.113.7"][..],
                "203.0.113.7",
            ),
            (&["10.0.0.1"], "10.0.0.2", &["203.0.113.7"], "10.0.0.2"),
            (&[], "10.0.0.1", &["203.0.113.7"], "10.0.0.1"),
            (&["10.0.0.1"], "10.0.0.1", &[], "10.0.0.1"),
            (
                &["10.0.0.1"],
                "10.0.0.1",
                &["1.1.1.1, 203.0.113.7"],
                "203.0.113.7",
            ),
            (
                &["10.0.0.1"],
                "10.0.0.1",
                &["1.1.1.1", "203.0.113.7"],
                "203.0.113.7",
            ),
            (
                &["10.0.0.0/8"],
                "10.0.0.1",
                &["203.0.113.7, 10.9.9.9"],
                "203.0.113.7",
            ),
            (
                &["10.0.0.0/8"],
                "10.0.0.1",
                &["10.1.1.1, 10.9.9.9"],
                "10.1.1.1",
            ),
            (
                &["10.0.0.1"],
                "10.0.0.1",
                &["203.0.113.7, unknown"],
                "10.0.0.1",
            ),
            (
                &["10.0.0.1"],
                "10.0.0.1",
                &["203.0.113.7:4711"],
                "203.0.113.7",
            ),
            (&["::1"], "[::1]", &["[2001:db8::7]:4711"], "2001:db8::7"),
            (
                &["127.0.0.1"],
                "[::ffff:127.0.0.1]",
                &["203.0.113.7"],
                "203.0.113.7",
            ),
        ] {
            assert_eq!(
                seen(proxies, from, headers),
                address,
                "{proxies:?} {from} {headers:?}"
            );
        }
    }

    #[test]
    fn proxy_range_covers_addresses_only() {
        let covers = |range: &str, address: &str| {
            let range: Proxy = range.parse().unwrap();
            range.covers(address.parse().unwrap())
        };
        assert!(covers("172.16.0.0/12", "172.31.255.255"));
        assert!(!covers("172.16.0.0/12", "172.32.0.0"));
        assert!(covers("192.0.2.1", "192.0.2.1"));
        assert!(!covers("192.0.2.1", "192.0.2.0"));
        assert!(covers("0.0.0.0/0", "203.0.113.7"));
        assert!(!covers("0.0.0.0/0", "2001:db8::7"));
        assert!(covers("fd00::/8", "fd12::1"));
        assert!(!covers("fd00::/8", "fe80::1"));
        for refused in ["proxy.internal", "10.0.0.0/33", "10.0.0.0/", "::/129", ""] {
            assert!(refused.parse::<Proxy>().is_err(), "{refused}");
        }
    }
}
