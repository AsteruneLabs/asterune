use asterune_engine::remote;
use asterune_engine::remote::Pixels;

use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize};

use super::*;
use crate::dialog::{Answer, Dialog};
use crate::home::launch::{Launch, set_next};
use crate::home::{projects, thumbnails};
use crate::{home, session};

pub(super) struct ThumbnailShot {
    answer: std::sync::mpsc::Receiver<Result<Pixels, String>>,
    rect: [f32; 4],
    scene: Option<String>,
}

pub(super) struct ScenePictures {
    known: RefCell<std::collections::HashMap<String, Option<String>>>,
    written: (
        std::sync::mpsc::Sender<String>,
        std::sync::mpsc::Receiver<String>,
    ),
}

impl Default for ScenePictures {
    fn default() -> Self {
        Self {
            known: RefCell::default(),
            written: std::sync::mpsc::channel(),
        }
    }
}

impl ScenePictures {
    pub(super) fn of(&self, root: &std::path::Path, key: &str) -> Option<String> {
        self.known
            .borrow_mut()
            .entry(key.to_owned())
            .or_insert_with(|| thumbnails::published(&thumbnails::scene_path(root, key), "scene"))
            .clone()
    }
}

impl StudioHost {
    /// The projects opened lately, this one aside.
    fn recent_projects(&self) -> Recent {
        let here = asterune_fs::canonicalize(self.project.borrow().root()).ok();
        Recent {
            recent: projects::recent()
                .into_iter()
                .filter(|entry| entry.available && Some(&entry.path) != here.as_ref())
                .take(8)
                .map(|entry| RecentEntry {
                    path: entry.path.display().to_string(),
                    name: entry.name,
                    opened: entry.opened as f64,
                    pinned: entry.pinned,
                    available: entry.available,
                })
                .collect(),
            now: session::now_seconds() as f64,
        }
    }

    /// Destination after this window closes.
    fn leave_for(&self, request: Leave) -> Result<(), String> {
        let launch = match request.to {
            Some(LeaveTo::Home) => Some(Launch::Home {
                new_project: false,
                notice: None,
            }),
            Some(LeaveTo::New) => Some(Launch::Home {
                new_project: true,
                notice: None,
            }),
            Some(LeaveTo::Open) => {
                let path = request
                    .path
                    .map(std::path::PathBuf::from)
                    .ok_or_else(|| "home.leave needs a path to open".to_owned())?;
                if projects::kind_of(&path).is_none() {
                    return Err(tr!(
                        "home.errors.not_a_project",
                        folder = path.display().to_string()
                    ));
                }
                Some(Launch::Open { path })
            }
            None => None,
        };
        set_next(launch);
        Ok(())
    }

    fn choose_project(&self) {
        if self.project_chooser.borrow().is_some() {
            return;
        }
        let start = self
            .project
            .borrow()
            .root()
            .parent()
            .map(std::path::Path::to_path_buf);
        let title = tr!("home.actions.open_project_title");
        *self.project_chooser.borrow_mut() = Some(home::choose_folder(title, start));
    }

    pub(super) fn pump_project_chooser(&self) {
        let answer = match self.project_chooser.borrow_mut().as_mut().map(Dialog::poll) {
            None | Some(Answer::Waiting) => return,
            Some(answer) => answer,
        };
        *self.project_chooser.borrow_mut() = None;
        if let Answer::Chosen(path) = answer {
            self.push(json!({
                "kind": "projectChosen",
                "path": path,
                "project": projects::kind_of(&path).is_some(),
            }));
        }
    }

    pub(super) fn pump_thumbnail(&self) {
        let answered = {
            let shot = self.thumbnail_shot.borrow();
            match shot.as_ref().map(|shot| shot.answer.try_recv()) {
                None => None,
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) => return,
                Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => Some(None),
                Some(Ok(answer)) => Some(Some(answer)),
            }
        };
        let playing = self.playtest.borrow_mut().is_running();
        if let Some(answer) = answered {
            let (rect, scene) = self
                .thumbnail_shot
                .borrow_mut()
                .take()
                .map(|shot| (shot.rect, shot.scene))
                .unwrap_or_default();
            if let Some(Ok(pixels)) = answer {
                if playing || thumbnails::crop((pixels.0, pixels.1), rect).is_none() {
                    self.thumbnails.borrow_mut().saved();
                    return;
                }
                let root = self.project.borrow().root().to_path_buf();
                let written = self.scene_pictures.written.0.clone();
                let _ = asterune_platform::thread::start("project-thumbnail", move || {
                    match thumbnails::write(&root, &pixels, rect, scene.as_deref()) {
                        Ok(()) => {
                            if let Some(scene) = scene {
                                let _ = written.send(scene);
                            }
                        }
                        Err(error) => {
                            tracing::warn!("Cannot write project thumbnail: {error:#}")
                        }
                    }
                });
            } else {
                self.thumbnails.borrow_mut().saved();
            }
            return;
        }
        while let Ok(key) = self.scene_pictures.written.1.try_recv() {
            self.scene_pictures.known.borrow_mut().remove(&key);
            self.push(serde_json::json!({ "kind": "scenesChanged", "key": key }));
        }
        let Some(rect) = self.viewport_rect() else {
            return;
        };
        let ready = self.loading.borrow().is_none()
            && self.in_context.get().is_none()
            && self
                .project
                .borrow()
                .document()
                .selection()
                .next()
                .is_none()
            && !playing;
        if !self
            .thumbnails
            .borrow_mut()
            .take_now(asterune_platform::time::Instant::now(), ready)
        {
            return;
        }
        let (sender, answer) = std::sync::mpsc::channel();
        remote::request_screenshot(move |result| {
            let _ = sender.send(result);
        });
        let scene = self.project.borrow().scene_key().map(str::to_owned);
        *self.thumbnail_shot.borrow_mut() = Some(ThumbnailShot {
            answer,
            rect,
            scene,
        });
    }
}

/// A project opened lately.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct RecentEntry {
    path: String,
    name: String,
    /// Last open time in Unix seconds.
    opened: f64,
    pinned: bool,
    /// Still there, and still a project.
    available: bool,
}

/// The projects opened lately, and now (for "2 hours ago").
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct Recent {
    recent: Vec<RecentEntry>,
    now: f64,
}

/// Destination after this window closes.
#[derive(Clone, Copy, Debug, Deserialize, AstraType)]
#[serde(rename_all = "lowercase")]
enum LeaveTo {
    Home,
    New,
    Open,
}

#[derive(Deserialize, AstraType)]
struct Leave {
    to: Option<LeaveTo>,
    path: Option<String>,
}

pub(crate) static PROJECT_MENU: Domain<StudioHost, HostFailure> = Domain {
    name: "ProjectMenu",
    doc: "Lists recent projects, switches projects and opens the project folder.",
    source: "crates/studio/src/host/home.rs",
    codes: &["malformed"],
    operations: &[
        operation!("home.recent" => "recent", "The projects opened lately, this one aside.", () => Recent,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.recent_projects()), HostFailure::malformed),
        operation!("home.leave" => "leave", "Sets the destination after closing. Omit it to close without reopening.", Leave => Nothing,
            |host: &StudioHost, request: Leave| host.leave_for(request).map(|()| Nothing).map_err(HostFailure::from), HostFailure::malformed),
        operation!("home.chooseProject" => "chooseProject", "Opens a project folder picker and reports the selection through `projectChosen`.", () => Nothing,
            |host: &StudioHost, (): ()| {
                host.choose_project();
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("home.reveal" => "reveal", "Shows this project's folder in the file manager.", () => Nothing,
            |host: &StudioHost, (): ()| {
                let root = host.project.borrow().root().to_path_buf();
                reveal(&root).map_err(|error| HostFailure::from(error.to_string()))?;
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
    ],
    events: &[],
};

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_platform::time::Instant;

    #[test]
    fn thumbnail_waits_for_playtest_to_end() {
        let root = asterune_testkit::scratch("thumbnail-playing");
        let host = StudioHost::new(StudioProject::create(&root, "Picture").unwrap());
        *host.scene.viewport.borrow_mut() = Some([0.0, 0.0, 800.0, 600.0]);
        *host.thumbnails.borrow_mut() = thumbnails::Thumbnails::due_now();

        host.playtest.borrow_mut().pretend_running(true);
        host.pump_thumbnail();
        assert!(host.thumbnail_shot.borrow().is_none());

        host.playtest.borrow_mut().pretend_running(false);
        host.pump_thumbnail();
        assert!(host.thumbnail_shot.borrow().is_some());

        let (sender, answer) = std::sync::mpsc::channel();
        sender.send(Ok((800, 600, vec![0; 800 * 600 * 4]))).unwrap();
        host.thumbnail_shot.borrow_mut().as_mut().unwrap().answer = answer;
        host.playtest.borrow_mut().pretend_running(true);
        host.pump_thumbnail();
        assert!(host.thumbnail_shot.borrow().is_none());
        assert!(
            host.thumbnails
                .borrow_mut()
                .take_now(Instant::now() + thumbnails::Thumbnails::SPACING * 2, true),
            "a frame of the game leaves the picture due"
        );
    }

    #[test]
    fn unusable_thumbnail_frames_are_retried() {
        let root = asterune_testkit::scratch("thumbnail-retry");
        let project = StudioProject::create(&root, "Picture").unwrap();
        let host = StudioHost::new(project);
        for result in [Err("capture failed".to_owned()), Ok((100, 100, Vec::new()))] {
            *host.thumbnails.borrow_mut() = thumbnails::Thumbnails::opened(&root);
            let now = asterune_platform::time::Instant::now() + thumbnails::Thumbnails::SPACING;
            assert!(host.thumbnails.borrow_mut().take_now(now, true));
            let (sender, answer) = std::sync::mpsc::channel();
            sender.send(result).unwrap();
            *host.thumbnail_shot.borrow_mut() = Some(ThumbnailShot {
                answer,
                rect: [0.0, 0.0, 800.0, 600.0],
                scene: None,
            });
            host.pump_thumbnail();
            assert!(host.thumbnail_shot.borrow().is_none());
            assert!(
                host.thumbnails
                    .borrow_mut()
                    .take_now(now + thumbnails::Thumbnails::SPACING, true),
                "a failed frame leaves another picture due"
            );
        }
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
