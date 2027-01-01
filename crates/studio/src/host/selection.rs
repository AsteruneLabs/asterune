use asterune_game_core::HostFailure;
use asterune_game_core::instance::InstanceId;
use asterune_luau_contract::{AstraType, Domain, Event, operation, shape_of};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::StudioHost;

/// An instance's id, as a reply or a request field reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(transparent)]
#[astra(id = "InstanceId")]
pub(crate) struct InstanceRef(pub InstanceId);

/// One component row chosen in Properties: its owner and the component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
pub(crate) struct ComponentRow {
    pub id: InstanceRef,
    pub name: String,
}

/// Selected instances in selection order and their selected component rows. Properties displays the
/// first instance.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Selection {
    pub ids: Vec<InstanceRef>,
    pub component_focus: Vec<ComponentRow>,
}

#[derive(Deserialize, AstraType)]
struct Select {
    ids: Vec<InstanceRef>,
}

#[derive(Deserialize, AstraType)]
struct Focus {
    rows: Vec<ComponentRow>,
    #[serde(default)]
    targets: Vec<InstanceRef>,
}

fn selection_of(document: &crate::StudioDocument) -> Selection {
    Selection {
        ids: document.selection().map(InstanceRef).collect(),
        component_focus: document
            .component_focus()
            .iter()
            .map(|(id, name)| ComponentRow {
                id: InstanceRef(*id),
                name: name.clone(),
            })
            .collect(),
    }
}

impl StudioHost {
    pub(super) fn select_ids(&self, ids: Vec<InstanceId>) {
        self.project.borrow_mut().document_mut().set_selection(ids);
        self.announce_selection();
    }

    pub(super) fn selection_state(&self) -> Selection {
        selection_of(self.project.borrow().document())
    }

    pub(super) fn push_selection_of(&self, document: &crate::StudioDocument) {
        let mut event = asterune_luau_contract::encode_reply(&selection_of(document));
        event["kind"] = json!("selection");
        self.push(event);
    }
}

pub(crate) static SELECTION: Domain<StudioHost, HostFailure> = Domain {
    name: "Selection",
    doc: "Reads and updates the selection. Selection changes leave undo history and the saved state intact.",
    source: "crates/studio/src/host/selection.rs",
    codes: &["malformed"],
    operations: &[
        operation!("document.selection" => "get", "Returns the current selection.", () => Selection,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.selection_state()), HostFailure::malformed),
        operation!("document.select" => "set", "Chooses exactly these instances (none clears the selection): what is chosen after.", Select => Selection,
            |host: &StudioHost, request: Select| {
                host.select_ids(request.ids.into_iter().map(|id| id.0).collect());
                Ok::<_, HostFailure>(host.selection_state())
            }, HostFailure::malformed),
        operation!("document.focusComponents" => "focus", "Chooses component rows (their owners are chosen with them) and other instances beside them: what is chosen after.", Focus => Selection,
            |host: &StudioHost, request: Focus| {
                let rows = request.rows.into_iter().map(|row| (row.id.0, row.name)).collect();
                let targets: Vec<InstanceId> = request.targets.into_iter().map(|id| id.0).collect();
                host.project.borrow_mut().document_mut().focus_components(rows, &targets);
                host.announce_selection();
                Ok::<_, HostFailure>(host.selection_state())
            }, HostFailure::malformed),
    ],
    events: &[Event {
        wire: "selection",
        client: "onChanged",
        doc: "Sends the current selection with each document notification.",
        payload: shape_of::<Selection>,
    }],
};
