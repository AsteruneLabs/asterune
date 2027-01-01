use std::ffi::OsString;

use anyhow::{Result, anyhow, bail};

pub fn mcp(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    use crate::mcp::{self, clients, session};
    let mut project: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut action = String::new();
    let mut wanted: Vec<String> = Vec::new();
    while let Some(argument) = args.next() {
        let argument = argument.to_string_lossy().into_owned();
        match argument.as_str() {
            "install" | "uninstall" | "status" | "config" if action.is_empty() => {
                action = argument;
            }
            "--project" => {
                project = args
                    .next()
                    .map(|value| value.to_string_lossy().into_owned());
                if project.is_none() {
                    bail!("--project requires a project name or directory");
                }
            }
            "--port" => {
                port = Some(
                    args.next()
                        .ok_or_else(|| anyhow!("--port requires a port number"))?
                        .to_string_lossy()
                        .parse()?,
                );
            }
            other if other.parse::<u16>().is_ok() && action.is_empty() => {
                port = Some(other.parse()?);
            }
            other if action == "install" || action == "uninstall" => {
                wanted.push(other.to_owned());
            }
            other => bail!("unknown mcp argument {other:?}"),
        }
    }
    match action.as_str() {
        "install" | "uninstall" => {
            let executable = clients::executable()?;
            let installing = action == "install";
            let chosen: Vec<_> = if wanted.is_empty() {
                clients::CLIENTS
                    .iter()
                    .filter(|client| client.present())
                    .collect()
            } else {
                wanted
                    .iter()
                    .map(|name| {
                        clients::find(name).ok_or_else(|| {
                            anyhow!(
                                "unknown MCP client {name:?}: expected one of {}",
                                clients::CLIENTS
                                    .iter()
                                    .map(|client| client.id)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })
                    })
                    .collect::<Result<_>>()?
            };
            if chosen.is_empty() {
                println!(
                    "No supported MCP client detected. Add this configuration manually:\n\n{}",
                    clients::snippet(&executable)
                );
                return Ok(());
            }
            for client in chosen {
                if installing {
                    let path = client.install(&executable)?;
                    println!("{}: configured in {}", client.label, path.display());
                } else if client.uninstall()? {
                    println!("{}: removed", client.label);
                } else {
                    println!("{}: nothing to remove", client.label);
                }
            }
            if installing {
                println!(
                    "\nRestart the client, open a project in Studio, and ask it to inspect the scene."
                );
            }
        }
        "config" => println!("{}", clients::snippet(&clients::executable()?)),
        "status" => {
            let open = session::live();
            if open.is_empty() {
                println!(
                    "No Studio window is open with agent access.\nOpen one: asterune-studio open <project>"
                );
            }
            for entry in &open {
                println!(
                    "{}: 127.0.0.1:{} (pid {}{})",
                    entry.label(),
                    entry.port,
                    entry.pid,
                    if entry.fresh() { "" } else { ", unresponsive" }
                );
            }
            for client in clients::CLIENTS {
                if let Some(command) = client.installed() {
                    println!("{}: configured to run {command}", client.label);
                }
            }
        }
        _ => {
            let target = match port.map(mcp::BridgeConfig::from_env) {
                Some(Ok(config)) => mcp::Target::Pinned(config),
                Some(Err(_)) | None => mcp::Target::Open { project },
            };
            mcp::run_stdio(target)?;
        }
    }
    Ok(())
}
