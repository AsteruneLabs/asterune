use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::devices::DeviceHub;
use crate::i18n;
use crate::i18n::tr;
use crate::playtest::DeviceTarget;

fn text<'a>(payload: &'a Value, field: &str) -> Result<&'a str, String> {
    payload
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| tr!("devices.errors.field_required", field = field))
}

impl StudioHost {
    fn devices_project_name(&self) -> String {
        self.project.borrow().manifest().name.clone()
    }

    fn devices_ready(&self) {
        let name = self.devices_project_name();
        self.devices.borrow_mut().ensure_started(&name);
    }

    pub(super) fn devices_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        let passive = method == "devices.state" && payload.flag("passive");
        let started = self.devices.borrow().started();
        if !passive || started || DeviceHub::wanted_at_start() {
            self.devices_ready();
        }
        match method {
            "devices.state" => Ok(self.devices_state()),
            "devices.pair" => {
                let code = self
                    .devices
                    .borrow_mut()
                    .open_pairing()
                    .map_err(|error| format!("{error:#}"))?;
                Ok(json!({ "code": code, "state": self.devices_state() }))
            }
            "devices.cancelPairing" => {
                self.devices.borrow_mut().close_pairing();
                Ok(self.devices_state())
            }
            "devices.network" => {
                let on = payload.flag("on");
                self.devices.borrow_mut().set_network(on);
                Ok(self.devices_state())
            }
            "devices.forget" => {
                let device = text(payload, "device")?;
                self.devices.borrow_mut().forget(device);
                Ok(self.devices_state())
            }
            "devices.setUpUsb" => {
                let serial = text(payload, "serial")?;
                self.devices
                    .borrow_mut()
                    .set_up_usb(serial)
                    .map_err(|error| format!("{error:#}"))?;
                Ok(self.devices_state())
            }
            "devices.screenshot" => {
                let device = text(payload, "device")?;
                self.devices
                    .borrow_mut()
                    .screenshot(device)
                    .map_err(|error| format!("{error:#}"))?;
                Ok(Value::Null)
            }
            "devices.run" => {
                let device = text(payload, "device")?;
                self.devices_run(device, payload)
            }
            "devices.stop" => {
                let stopped = self.playtest.borrow_mut().stop().map_err(|error| {
                    tr!(
                        "devices.errors.failed_stop_run_problem",
                        problem = format!("{error:#}")
                    )
                })?;
                if stopped {
                    self.push(json!({ "kind": "output", "text": "Device run stopped" }));
                }
                Ok(self.devices_state())
            }
            other => Err(unknown_method(other)),
        }
    }

    fn devices_run(&self, device: &str, payload: &Value) -> Result<Value, String> {
        if self.project.borrow().is_pending() {
            return Err(tr!("common.labels.place_loading_progress"));
        }
        let (host, view) = {
            let hub = self.devices.borrow();
            let host = hub
                .host()
                .ok_or_else(|| tr!("devices.labels.device_connections_disabled"))?;
            let view = host
                .devices()
                .into_iter()
                .find(|view| view.id == device)
                .ok_or_else(|| tr!("devices.labels.device_not_paired"))?;
            (host, view)
        };
        if !view.connected {
            return Err(tr!(
                "devices.messages.device_disconnected_open_asterune_bridge_device",
                device = view.info.name.as_str()
            ));
        }
        let debugged = payload.boolean("debug").unwrap_or(true);
        let launch = Self::devtools_launch(payload)?;
        self.prepare_debug_launch(debugged);
        self.playtest.borrow_mut().set_devtools_launch(launch);
        let orientation = payload
            .text("orientation")
            .unwrap_or("landscape")
            .to_owned();
        let label = if view.info.name.trim().is_empty() {
            "Device".to_owned()
        } else {
            view.info.name.clone()
        };
        let run = self
            .playtest
            .borrow_mut()
            .start_device(
                &self.project.borrow(),
                &self.parked.borrow(),
                DeviceTarget {
                    host,
                    device: device.to_owned(),
                    label: label.clone(),
                    orientation,
                },
            )
            .map_err(|error| {
                tr!(
                    "devices.errors.failed_start_game_device_problem",
                    device = label.as_str(),
                    problem = format!("{error:#}")
                )
            })?;
        self.push(json!({
            "kind": "output",
            "text": tr!("devices.messages.sending_project_device", project = self.devices_project_name(), device = label.as_str()),
        }));
        Ok(json!({ "run": run, "state": self.devices_state() }))
    }

    fn devices_state(&self) -> Value {
        let mut state = self.devices.borrow().state();
        let mut playtest = self.playtest.borrow_mut();
        state["running"] = json!(playtest.is_running());
        state["processes"] = json!(playtest.labels());
        state
    }

    pub(super) fn pump_devices(&self) {
        let (changed, notices) = {
            let Ok(mut hub) = self.devices.try_borrow_mut() else {
                return;
            };
            (hub.pump(), hub.take_notices())
        };
        for notice in notices {
            let title = notice.text("title").unwrap_or_default();
            let detail = notice.text("detail").unwrap_or_default();
            let severity = match notice.text("tone") {
                Some("warning") => "warning",
                Some("danger") => "error",
                _ => "info",
            };
            self.push_output_from(
                &i18n::sentences(&[format!("{title}."), detail.to_owned()]),
                severity,
                "Devices",
            );
            let tone = if severity == "info" {
                notice.text("tone").unwrap_or("info")
            } else {
                severity
            };
            self.toast(
                tone,
                (&tr!("shell.labels.devices"), "devices"),
                title,
                detail,
            );
        }
        if changed {
            self.push(json!({ "kind": "devices" }));
        }
    }
}
