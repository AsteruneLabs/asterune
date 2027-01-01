use std::ffi::OsString;

use anyhow::{Context, Result, anyhow, bail};

use super::required_path;
use crate::export::local_site::{LocalSite, PORT};

pub fn serve(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let first = args.next();
    if first.as_deref().and_then(|value| value.to_str()) == Some("--help") {
        println!(
            "asterune-studio serve <directory> [--port <n>]\n\n\
             Serves a web export to browsers on this machine until it is stopped (Ctrl+C).\n\
             Without --port it takes {PORT}, or any free port when that is in use."
        );
        return Ok(());
    }
    let root = required_path(first, "a web export's directory")?;
    let mut port = None;
    while let Some(argument) = args.next() {
        match argument.to_str() {
            Some("--port") => {
                let value = args.next().and_then(|value| value.into_string().ok());
                let value = value.ok_or_else(|| anyhow!("--port requires a number"))?;
                port = Some(value.parse().context("--port requires a number")?);
            }
            _ => bail!("unknown argument {argument:?}"),
        }
    }
    let site = LocalSite::open(&root, port)?;
    println!("{}", site.url());
    site.run();
    Ok(())
}
