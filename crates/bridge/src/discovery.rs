use asterune_platform::time::Duration;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

use serde::{Deserialize, Serialize};

use crate::wire::{BEACON_PORT, DEFAULT_PORT, PROTOCOL};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beacon {
    pub service: String,
    pub protocol: u32,
    pub studio_id: String,
    pub studio_name: String,
    pub project: String,
    pub port: u16,
}

pub const SERVICE: &str = "asterune-studio";

impl Beacon {
    pub fn new(studio_id: &str, studio_name: &str, project: &str, port: u16) -> Self {
        Self {
            service: SERVICE.to_owned(),
            protocol: PROTOCOL,
            studio_id: studio_id.to_owned(),
            studio_name: studio_name.to_owned(),
            project: project.to_owned(),
            port,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a beacon is plain JSON")
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let beacon: Self = serde_json::from_slice(bytes).ok()?;
        (beacon.service == SERVICE).then_some(beacon)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub address: String,
    pub via: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beacon: Option<Beacon>,
}

pub fn usual_addresses(emulator: bool) -> Vec<Found> {
    let mut all = vec![Found {
        address: format!("127.0.0.1:{DEFAULT_PORT}"),
        via: "usb".to_owned(),
        beacon: None,
    }];
    if emulator {
        all.push(Found {
            address: format!("10.0.2.2:{DEFAULT_PORT}"),
            via: "emulator".to_owned(),
            beacon: None,
        });
    }
    all
}

pub struct Beaconer {
    socket: UdpSocket,
    port: u16,
}

impl Beaconer {
    pub fn new() -> std::io::Result<Self> {
        Self::to_port(BEACON_PORT)
    }

    pub fn to_port(port: u16) -> std::io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        socket.set_broadcast(true)?;
        Ok(Self { socket, port })
    }

    pub fn send(&self, beacon: &Beacon) -> std::io::Result<()> {
        let bytes = beacon.encode();
        self.socket
            .send_to(&bytes, (Ipv4Addr::BROADCAST, self.port))
            .map(|_| ())
    }
}

pub struct Listener {
    socket: UdpSocket,
}

impl Listener {
    pub fn new() -> std::io::Result<Self> {
        Self::on_port(BEACON_PORT)
    }

    pub fn on_port(port: u16) -> std::io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        socket.set_read_timeout(Some(Duration::from_millis(250)))?;
        Ok(Self { socket })
    }

    pub fn hear(&self) -> Option<Found> {
        let mut buffer = [0u8; 2048];
        let (length, from) = self.socket.recv_from(&mut buffer).ok()?;
        let beacon = Beacon::decode(&buffer[..length])?;
        let address = SocketAddr::new(from.ip(), beacon.port).to_string();
        Some(Found {
            address,
            via: "wifi".to_owned(),
            beacon: Some(beacon),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beacons_round_trip_and_strangers_are_ignored() {
        let beacon = Beacon::new("s1", "Studio on desk", "Tower", 47460);
        assert_eq!(Beacon::decode(&beacon.encode()), Some(beacon));
        assert_eq!(Beacon::decode(br#"{"service":"other","protocol":1}"#), None);
        assert_eq!(Beacon::decode(b"garbage"), None);
    }

    #[test]
    fn beacon_identifies_source_studio() {
        let listener = Listener::on_port(0).unwrap();
        let port = listener.socket.local_addr().unwrap().port();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let beacon = Beacon::new("s1", "Studio", "Tower", 51234);
        sender
            .send_to(&beacon.encode(), ("127.0.0.1", port))
            .unwrap();
        let found = listener.hear().expect("the beacon arrives");
        assert_eq!(found.address, "127.0.0.1:51234");
        assert_eq!(found.via, "wifi");
    }

    #[test]
    fn discovery_prefers_usb_and_limits_emulator_host() {
        assert_eq!(usual_addresses(false).len(), 1);
        let all = usual_addresses(true);
        assert_eq!(all[0].via, "usb");
        assert_eq!(all[1].address, "10.0.2.2:47460");
    }
}
