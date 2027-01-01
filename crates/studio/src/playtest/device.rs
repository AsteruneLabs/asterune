use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use asterune_bridge::host::{Host, RunRequest, RunSink, Source};
use asterune_bridge::wire::Stream;
use asterune_fs::tree::{Kind, Walk};

use super::config::LaunchSettings;
use super::content::Content;
use super::output::LineRouter;
use super::process::{DeviceStatus, PlayProcess};
use super::run::Run;
use crate::{OpenScenes, StudioProject, library};

pub(crate) struct DeviceTarget {
    pub host: Arc<Host>,
    pub device: String,
    pub label: String,
    pub orientation: String,
}

struct DeviceSink {
    router: LineRouter,
    ended: Arc<Mutex<DeviceStatus>>,
}

impl RunSink for DeviceSink {
    fn line(&mut self, stream: Stream, text: &str) {
        let error = stream == Stream::Err;
        for line in text.lines() {
            self.router.route(line.to_owned(), error);
        }
    }

    fn ended(&mut self, reason: Option<String>) {
        if let Some(reason) = &reason {
            self.router
                .route(format!("Device playtest ended: {reason}"), true);
        }
        if let Ok(mut ended) = self.ended.lock() {
            *ended = DeviceStatus::Finished(reason);
        }
    }
}

impl Run {
    pub(super) fn start_device(
        &mut self,
        settings: &LaunchSettings,
        project: &StudioProject,
        parked: &OpenScenes,
        target: DeviceTarget,
        token: &str,
    ) -> Result<String> {
        let content = Content::capture_whole(project, parked)?;
        let game = content.is_game();
        let file = content.filename();
        let mut files = vec![(
            file.to_owned(),
            Source::Bytes(Arc::new(content.into_bytes())),
        )];
        let library = library::root(project);
        let assets = asset_files(&library, &mut files)?.then(|| "assets".to_owned());
        let env = settings.device_env(token);
        let ended = Arc::new(Mutex::new(DeviceStatus::Running));
        let sink = DeviceSink {
            router: self.output.router(&target.label),
            ended: Arc::clone(&ended),
        };
        let run = target.host.run(
            &target.device,
            RunRequest {
                name: project.manifest().name.clone(),
                files,
                game: file.to_owned(),
                assets,
                place: project.scene_key().filter(|_| game).map(str::to_owned),
                connect: None,
                env,
                orientation: target.orientation.clone(),
                keep_data: false,
                untrusted: super::untrusted(project),
            },
            Box::new(sink),
        )?;
        self.push(PlayProcess::device(
            target.label,
            run.clone(),
            target.host,
            ended,
        ));
        Ok(run)
    }
}

fn asset_files(root: &Path, files: &mut Vec<(String, Source)>) -> Result<bool> {
    for entry in Walk::new(root).skip_hidden() {
        let entry = match entry {
            Err(error)
                if error.path() == root
                    && error.io_error().kind() == std::io::ErrorKind::NotFound =>
            {
                return Ok(false);
            }
            entry => entry?,
        };
        match entry.kind() {
            Kind::Symlink => bail!(
                "cannot send symbolic link {} to a device",
                entry.path().display()
            ),
            Kind::File => {
                let relative = entry
                    .relative()
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                files.push((
                    format!("assets/{relative}"),
                    Source::Path(entry.path().to_owned()),
                ));
            }
            Kind::Directory | Kind::Other => {}
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
