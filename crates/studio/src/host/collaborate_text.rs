use asterune_collaborate_protocol::DocKey;
use asterune_collaborate_protocol::text::{Splice, diff_splices};
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::StudioHost;
use crate::collaborate::editor::Shown;
use crate::collaborate_contract::failed;

/// A script, by its instance id.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Script {
    pub script: u64,
}

/// One change to a text, in UTF-8 bytes from 0, on character boundaries:
/// `removed` bytes at `at` become `inserted`.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug, PartialEq)]
pub(crate) struct Patch {
    pub at: u64,
    pub removed: u64,
    pub inserted: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Open {
    pub script: u64,
    pub text: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Edit {
    pub script: u64,
    pub edits: Vec<Patch>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Undo {
    pub script: u64,
    pub redo: Option<bool>,
}

/// Apply patches in order to the result of the previous patch. Local scripts set `collaborate` to
/// false.
#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Patches {
    pub collaborate: bool,
    pub patches: Vec<Patch>,
}

impl Patches {
    fn alone() -> Self {
        Self {
            collaborate: false,
            patches: Vec::new(),
        }
    }

    fn of(splices: Vec<Splice>) -> Self {
        Self {
            collaborate: true,
            patches: splices.into_iter().map(Patch::from).collect(),
        }
    }
}

impl From<Splice> for Patch {
    fn from(splice: Splice) -> Self {
        Self {
            at: splice.at.into(),
            removed: splice.removed.into(),
            inserted: splice.inserted,
        }
    }
}

impl Patch {
    fn splice(&self) -> Option<Splice> {
        Some(Splice {
            at: u32::try_from(self.at).ok()?,
            removed: u32::try_from(self.removed).ok()?,
            inserted: self.inserted.clone(),
        })
    }
}

pub(crate) static COLLABORATE_TEXT: Domain<StudioHost, HostFailure> = Domain {
    name: "CollaborateText",
    doc: "Synchronizes script and Rust edits. Remote patches preserve carets, and undo affects only local edits.",
    source: "crates/studio/src/host/collaborate_text.rs",
    codes: &["malformed"],
    operations: &[
        operation!("collaborateText.open" => "open", "Starts showing a script: the patches that make `text` the script's. `collaborate` false: the script is worked on alone.", Open => Patches,
            |host: &StudioHost, request: Open| host.collaborate_text_open(request), HostFailure::malformed),
        operation!("collaborateText.edit" => "edit", "The editor's typing: sent now. Answers what others typed since.", Edit => Patches,
            |host: &StudioHost, request: Edit| host.collaborate_text_edit(request), HostFailure::malformed),
        operation!("collaborateText.undo" => "undo", "Undoes (or redoes) this editor's last typing, leaving others'.", Undo => Patches,
            |host: &StudioHost, request: Undo| host.collaborate_text_undo(request), HostFailure::malformed),
        operation!("collaborateText.close" => "close", "Stops showing a script.", Script => Nothing,
            |host: &StudioHost, request: Script| { host.collaborate.borrow_mut().shown.remove(&request.script); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
    ],
    events: &[Event {
        wire: "collaborateTextWaiting",
        client: "onWaiting",
        doc: "Others typed in a script an editor shows: ask with `edit` (no edits) for the patches.",
        payload: shape_of::<Script>,
    }],
};

impl StudioHost {
    pub(super) fn collaborate_script_key(&self, script: u64) -> Option<DocKey> {
        if crate::code::files::is_code(script) {
            let path = self
                .code
                .borrow()
                .files
                .as_ref()?
                .path(script)?
                .to_path_buf();
            let root = self.project.borrow().root().to_path_buf();
            let relative = path.strip_prefix(&root).ok()?;
            let relative = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            return crate::collaborate::files::shared_path(&root, &relative)
                .then_some(DocKey::File(relative));
        }
        let project = self.project.borrow();
        let document = project.document();
        let node = document.arena().get(script)?;
        if !matches!(
            node.component,
            asterune_game_core::instance::InstanceComponent::Script(_)
        ) {
            return None;
        }
        document.collaborate_record_of(script).map(DocKey::Script)
    }

    fn collaborate_text_open(&self, request: Open) -> Result<Patches, HostFailure> {
        self.capture_collaborate_edits();
        let Some(key) = self.collaborate_script_key(request.script) else {
            self.collaborate.borrow_mut().shown.remove(&request.script);
            return Ok(Patches::alone());
        };
        let mut collaborate = self.collaborate.borrow_mut();
        let collaborate = &mut *collaborate;
        let Some(live) = collaborate.live.as_mut().filter(|live| live.joined) else {
            collaborate.shown.remove(&request.script);
            return Ok(Patches::alone());
        };
        let shown = Shown::of(&live.text(&key));
        let patches = diff_splices(&request.text, &shown.text());
        collaborate.shown.insert(request.script, (key, shown));
        Ok(Patches::of(patches))
    }

    fn collaborate_text_edit(&self, request: Edit) -> Result<Patches, HostFailure> {
        let splices: Vec<Splice> = request
            .edits
            .iter()
            .map(Patch::splice)
            .collect::<Option<_>>()
            .ok_or_else(|| failed("Script edit position out of range"))?;
        self.capture_collaborate_edits();
        let patches = {
            let mut collaborate = self.collaborate.borrow_mut();
            let collaborate = &mut *collaborate;
            let (Some(live), Some((key, shown))) = (
                collaborate.live.as_mut(),
                collaborate.shown.get_mut(&request.script),
            ) else {
                return Err(failed("Reopen the script to reconnect it to Collaborate"));
            };
            if let Some(reason) = live.read_only() {
                let mut patches = shown.refuse(&splices).ok_or_else(|| {
                    failed(
                        "The editor is out of sync. Reopen the script to load the current version",
                    )
                })?;
                patches.extend(shown.catch_up(&live.text(key)));
                self.push(json!({ "kind": "output", "severity": "warning", "text": reason }));
                return Ok(Patches::of(patches));
            }
            let updates = shown.edit(&splices).ok_or_else(|| {
                failed("The editor is out of sync. Reopen the script to load the current version")
            })?;
            let typed = !updates.is_empty();
            for update in updates {
                live.send_text(key.clone(), update);
            }
            let patches = shown.catch_up(&live.text(key));
            (typed || !patches.is_empty())
                .then(|| key.clone())
                .map(|key| (key, patches))
        };
        let Some((key, patches)) = patches else {
            return Ok(Patches::of(Vec::new()));
        };
        self.take_collaborate_text(&key);
        Ok(Patches::of(patches))
    }

    fn collaborate_text_undo(&self, request: Undo) -> Result<Patches, HostFailure> {
        self.capture_collaborate_edits();
        let (key, patches) = {
            let mut collaborate = self.collaborate.borrow_mut();
            let collaborate = &mut *collaborate;
            let (Some(live), Some((key, shown))) = (
                collaborate.live.as_mut(),
                collaborate.shown.get_mut(&request.script),
            ) else {
                return Err(failed("Reopen the script to reconnect it to Collaborate"));
            };
            let mut patches = Vec::new();
            if live.read_only().is_none()
                && let Some((update, patch)) = shown.undo(request.redo == Some(true))
            {
                live.send_text(key.clone(), update);
                patches.extend(patch);
            }
            patches.extend(shown.catch_up(&live.text(key)));
            (key.clone(), patches)
        };
        self.take_collaborate_text(&key);
        Ok(Patches::of(patches))
    }

    fn take_collaborate_text(&self, key: &DocKey) {
        let record = match key {
            DocKey::Script(record) => record,
            DocKey::File(path) => {
                if let Some(live) = &mut self.collaborate.borrow_mut().live {
                    live.file_due(path);
                }
                return;
            }
        };
        let applied = {
            let collaborate = self.collaborate.borrow();
            let Some(live) = &collaborate.live else {
                return;
            };
            self.project.borrow_mut().document_mut().collaborate_apply(
                live.view(),
                [*record],
                &live.blobs,
            )
        };
        let revision = self.project.borrow().document().revision();
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = &mut collaborate.live else {
            return;
        };
        match applied {
            Ok(applied) if applied.deferred => {}
            Ok(applied) => {
                live.captured = revision;
                drop(collaborate);
                if applied.changed > 0 {
                    self.announce_document();
                }
            }
            Err(error) => {
                tracing::debug!("Deferring script text update: {error:#}");
                live.try_later(vec![*record], false);
            }
        }
    }

    pub(super) fn hear_collaborate_text(&self, key: &DocKey, update: &[u8]) {
        let mut told = Vec::new();
        for (script, (shown_key, shown)) in &mut self.collaborate.borrow_mut().shown {
            if shown_key == key {
                if !shown.is_waiting() {
                    told.push(*script);
                }
                shown.hear(update.to_vec());
            }
        }
        for script in told {
            self.push(json!({ "kind": "collaborateTextWaiting", "script": script }));
        }
    }
}
