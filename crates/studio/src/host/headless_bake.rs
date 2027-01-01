use asterune_platform::time::{Duration, Instant};
use std::path::Path;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use asterune_engine::HostBridge;
use asterune_engine::shell::{self, ShellConfig};
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;
use crate::settings;
use crate::studio_assets::STUDIO_MAIN;
use crate::tasks::State;
use crate::{HeadlessBake, HeadlessBakeReport};

pub fn bake_without_window(root: &Path, options: &HeadlessBake) -> Result<HeadlessBakeReport> {
    let started = Instant::now();
    let project = match &options.place {
        Some(key) => crate::StudioProject::open_scene(root, key)?,
        None => crate::StudioProject::open(root)?,
    };
    let scratch = asterune_platform::fs::temp_dir()
        .join(format!("asterune-bake-{}", asterune_platform::process_id()));
    asterune_platform::fs::create_dir_all(&scratch)
        .context("Failed to create a temporary settings folder")?;
    settings::pin_for_test(Some(scratch.join("studio.json")));
    let result = drive(project, options, started);
    settings::pin_for_test(None);
    let _ = asterune_platform::fs::remove_dir_all(&scratch);
    result
}

fn drive(
    project: crate::StudioProject,
    options: &HeadlessBake,
    started: Instant,
) -> Result<HeadlessBakeReport> {
    let host = StudioHost::new(project);
    host.lighting.unwatched.set(true);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let config = ShellConfig {
        title: "Studio bake".into(),
        size: (1280, 720),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    };
    let mut probe = shell::probe(&config, bridge, (1280, 720), 4, true)
        .context("failed to start headless Studio instance")?;
    if probe.rgba.is_none() {
        bail!("no GPU available for baking");
    }
    let settle = Instant::now();
    while host.project.borrow().is_pending() && settle.elapsed() < options.timeout {
        probe.step(1);
    }
    for _ in 0..4 {
        probe.step(1);
        probe.capture();
    }

    if options.scope == "stale" {
        let measuring = Instant::now();
        while !host.lighting_measured() && measuring.elapsed() < Duration::from_secs(10) {
            probe.step(1);
            probe.capture();
        }
    }
    let answer = match host.invoke(
        "lighting.bake",
        &json!({ "scope": options.scope, "quality": options.quality.name().to_ascii_lowercase() }),
    ) {
        Ok(answer) => answer,
        Err(problem)
            if options.scope == "stale"
                && problem.message == tr!("lighting.errors.nothing_stale") =>
        {
            let status = host
                .invoke("lighting.status", &Value::Null)
                .map_err(|problem| anyhow!(problem))?;
            return Ok(HeadlessBakeReport {
                said: problem.message,
                status,
                seconds: started.elapsed().as_secs_f64(),
                up_to_date: true,
            });
        }
        Err(problem) => bail!(problem),
    };
    let task = answer["task"]
        .as_u64()
        .ok_or_else(|| anyhow!("bake failed to start"))?;
    let mut last_stage = String::new();
    while host.running_bake().is_some() {
        if started.elapsed() > options.timeout {
            host.invoke("lighting.cancel", &Value::Null).ok();
            bail!("bake timed out after {} s", options.timeout.as_secs());
        }
        probe.step(1);
        probe.capture();
        if let Some(record) = host.tasks.borrow().record(task)
            && let Some(stage) = &record.stage
            && *stage != last_stage
        {
            last_stage = stage.clone();
            eprintln!(
                "bake: {:>3}% {stage}",
                (record.fraction.unwrap_or(0.0) * 100.0).round() as u32
            );
        }
    }
    let record = host
        .tasks
        .borrow()
        .record(task)
        .ok_or_else(|| anyhow!("bake task record missing"))?;
    match record.state {
        State::Done => {}
        State::Cancelled => bail!("bake cancelled"),
        _ => bail!(
            "bake failed: {}",
            record.error.as_deref().unwrap_or("unknown error")
        ),
    }
    host.invoke("project.save", &json!({}))
        .map_err(|problem| anyhow!(problem))?;
    let measuring = Instant::now();
    while measuring.elapsed() < Duration::from_secs(2) {
        probe.step(1);
        probe.capture();
    }
    let status = host
        .invoke("lighting.status", &Value::Null)
        .map_err(|problem| anyhow!(problem))?;
    Ok(HeadlessBakeReport {
        said: record.message.clone().unwrap_or_default(),
        status,
        seconds: started.elapsed().as_secs_f64(),
        up_to_date: false,
    })
}
