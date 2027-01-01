use asterune_platform::time::Duration;
use std::ffi::OsString;
use std::path::Path;

use crate::lighting::{HeadlessBake, HeadlessBakeReport};
use anyhow::{Result, anyhow, bail};
use asterune_game_core::baked_lighting::BakeQuality;

use super::{flag_value, required_path};

pub fn bake(
    mut args: impl Iterator<Item = OsString>,
    bake_without_window: fn(&Path, &HeadlessBake) -> Result<HeadlessBakeReport>,
) -> Result<()> {
    let root = required_path(args.next(), "project path")?;
    let mut options = HeadlessBake {
        place: None,
        scope: "all".into(),
        quality: BakeQuality::Production,
        timeout: Duration::from_secs(1800),
    };
    while let Some(flag) = args.next() {
        let flag = flag
            .into_string()
            .map_err(|value| anyhow!("unknown flag {value:?}"))?;
        match flag.as_str() {
            "--scene" => options.place = Some(flag_value(&flag, args.next(), "a scene key")?),
            "--quality" => {
                let name = flag_value(&flag, args.next(), "preview or production")?;
                options.quality = BakeQuality::parse(&name).ok_or_else(|| {
                    anyhow!("invalid quality {name:?}: expected preview or production")
                })?;
            }
            "--stale" => options.scope = "stale".into(),
            "--timeout" => {
                let seconds: u64 = flag_value(&flag, args.next(), "seconds")?.parse()?;
                options.timeout = Duration::from_secs(seconds.max(1));
            }
            other => bail!("unknown flag {other:?}"),
        }
    }
    let report = bake_without_window(&root, &options)?;
    let status = &report.status;
    if report.up_to_date {
        println!(
            "{} ({} baked)",
            report.said,
            status["baked"].as_u64().unwrap_or(0)
        );
        return Ok(());
    }
    println!(
        "{} in {:.1} s: {} baked, {} stale, {} not baked",
        if report.said.is_empty() {
            "Baked"
        } else {
            report.said.as_str()
        },
        report.seconds,
        status["baked"].as_u64().unwrap_or(0),
        status["stale"].as_u64().unwrap_or(0),
        status["notBaked"].as_u64().unwrap_or(0),
    );
    Ok(())
}
