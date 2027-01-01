use asterune_bridge::host::DeviceView;
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::StudioHost;
use super::document_contract::read;
use super::playtest_contract::DevToolsPatch;
use crate::devices::{AdbDevice, Screenshot};

/// Address Studio listens on for device connections.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Listening {
    pub address: String,
    pub port: u16,
    /// Devices on the network may connect (not only over USB).
    pub network: bool,
    /// This machine's addresses on the network.
    pub addresses: Vec<String>,
}

/// A pairing offered: the code a device types, and how long it lasts.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pairing {
    pub code: String,
    pub seconds_left: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Adb {
    /// adb was found.
    pub available: bool,
    pub devices: Vec<AdbDevice>,
}

/// Everything the Devices pane shows.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct State {
    pub revision: u64,
    pub listening: Option<Listening>,
    pub problem: Option<String>,
    pub pairing: Option<Pairing>,
    pub devices: Vec<DeviceView>,
    pub adb: Adb,
    /// The Bridge app to install, when Studio has it.
    pub bridge_apk: Option<String>,
    pub screenshots: Vec<Screenshot>,
    pub running: bool,
    pub processes: Vec<String>,
}

/// A pairing opened.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Paired {
    pub code: String,
    pub state: State,
}

/// A run started on a device.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Started {
    pub run: String,
    pub state: State,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Look {
    passive: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Network {
    on: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Device {
    device: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Serial {
    serial: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Run {
    device: String,
    orientation: Option<String>,
    debug: Option<bool>,
    devtools: Option<DevToolsPatch>,
}

pub(crate) static DEVICES: Domain<StudioHost, HostFailure> = Domain {
    name: "Devices",
    doc: "Pairs phones through Asterune Bridge, lists adb devices and launches the project on a device.",
    source: "crates/studio/src/host/devices_contract.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("devices.state" => "state", "Everything the Devices pane shows (Studio starts listening the first time unless `passive`).", Look => State,
            |host: &StudioHost, request: Look| host.devices_answer("devices.state", &request), HostFailure::malformed),
        operation!("devices.pair" => "pair", "Offers a pairing: its code.", () => Paired,
            |host: &StudioHost, (): ()| host.devices_answer("devices.pair", &Value::Null), HostFailure::malformed),
        operation!("devices.cancelPairing" => "cancelPairing", "Unpairs the device.", () => State,
            |host: &StudioHost, (): ()| host.devices_answer("devices.cancelPairing", &Value::Null), HostFailure::malformed),
        operation!("devices.network" => "setNetwork", "Lets devices on the network connect, or only over USB.", Network => State,
            |host: &StudioHost, request: Network| host.devices_answer("devices.network", &request), HostFailure::malformed),
        operation!("devices.forget" => "forget", "Forgets a paired device.", Device => State,
            |host: &StudioHost, request: Device| host.devices_answer("devices.forget", &request), HostFailure::malformed),
        operation!("devices.setUpUsb" => "setUpUsb", "Points a USB device at Studio and installs Bridge on it.", Serial => State,
            |host: &StudioHost, request: Serial| host.devices_answer("devices.setUpUsb", &request), HostFailure::malformed),
        operation!("devices.screenshot" => "screenshot", "Requests a screenshot from the device.", Device => Nothing,
            |host: &StudioHost, request: Device| host.devices_answer::<_, Value>("devices.screenshot", &request).map(|_| Nothing), HostFailure::malformed),
        operation!("devices.run" => "run", "Plays the open game on a device.", Run => Started,
            |host: &StudioHost, request: Run| {
                let mut payload = serde_json::to_value(&request).unwrap_or(Value::Null);
                payload["devtools"] = request.devtools.as_ref().map_or(Value::Null, DevToolsPatch::wire);
                host.devices_answer("devices.run", &payload)
            }, HostFailure::malformed),
        operation!("devices.stop" => "stop", "Stops the run on the device.", () => State,
            |host: &StudioHost, (): ()| host.devices_answer("devices.stop", &Value::Null), HostFailure::malformed),
    ],
    events: &[],
};

impl StudioHost {
    fn devices_answer<R: Serialize, T: DeserializeOwned>(
        &self,
        wire: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or(Value::Null);
        let answer = self
            .devices_invoke(wire, &payload)
            .map_err(|problem| HostFailure::new("failed", problem))?;
        read(wire, answer)
    }
}
