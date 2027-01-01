use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};

use super::gui_gizmo::GuiReadout;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(transparent)]
#[astra(id = "InstanceId")]
pub struct InstanceRef(pub u64);

/// The overlay, or that what the interface drew last is still right.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GuiOverlay {
    Same,
    Draw {
        signature: String,
        model: OverlayModel,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct OverlayModel {
    /// The selected elements, the first one primary.
    pub items: Vec<OverlayItem>,
    /// The primary element's handles: resize, or its Padding's or Layout's
    /// when one of those is focused.
    pub handles: Vec<OverlayHandle>,
    /// The box gizmo of the primary element's Padding and Layout.
    #[serde(rename = "box")]
    pub owner: Option<OverlayBox>,
    /// Hit test result for the viewport or Explorer row under the pointer.
    pub hover: Option<OverlayHover>,
    /// The lines a drag snaps to, `[x1, y1, x2, y2]`.
    pub guides: Vec<[f32; 4]>,
    /// Insertion position in the target layout.
    pub insert: Option<[f32; 4]>,
    /// Drag feedback displayed beside the pointer.
    pub readout: Option<OverlayReadout>,
    /// The Layout a moved element is inside.
    pub layout_parent: Option<OverlayLayout>,
    pub grid: Option<OverlayGrid>,
    pub dragging: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub struct OverlayItem {
    pub id: InstanceRef,
    /// Unrotated bounds and rotation around the center in degrees.
    pub rect: [f32; 5],
    /// The box its turned rect fills.
    pub bounds: [f32; 4],
    pub primary: bool,
    /// A Layout places it (its position is not its own).
    pub placed: bool,
    pub name: String,
    /// Rounded dimensions in local pixels.
    pub size: [f32; 2],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub enum OverlayHandleKind {
    Resize,
    Padding,
    Gap,
    RowGap,
}

/// A handle on the primary element.
#[derive(Serialize, Deserialize, AstraType)]
pub struct OverlayHandle {
    pub name: String,
    pub kind: OverlayHandleKind,
    pub x: f32,
    pub y: f32,
    /// Element rotation in degrees.
    pub rotation: f32,
    /// A gap handle drags up and down.
    pub vertical: Option<bool>,
}

/// Box orientation around `pivot`.
#[derive(Serialize, Deserialize, AstraType)]
pub struct OverlayTurn {
    pub pivot: [f32; 2],
    pub rotation: f32,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub enum OverlayFocus {
    Padding,
    Layout,
}

/// An element's Padding bands, the gaps its Layout leaves and the children
/// it places. A focused row shows it strongly, with its values.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct OverlayBox {
    pub id: InstanceRef,
    pub rect: [f32; 4],
    pub content: [f32; 4],
    /// Left, top, right and bottom, rounded.
    pub padding: [f32; 4],
    pub has_padding: bool,
    /// Optional layout flow, such as `Row` or `Column`.
    pub flow: Option<String>,
    pub gap: f32,
    pub row_gap: f32,
    pub gaps: Vec<[f32; 4]>,
    pub children: Vec<[f32; 4]>,
    /// Rectangles use the element's local coordinate system and rotate with it.
    pub turn: OverlayTurn,
    /// The row of Properties focused on it.
    pub focus: Option<OverlayFocus>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub struct OverlayHover {
    pub id: InstanceRef,
    pub rect: [f32; 5],
    pub name: String,
    pub class: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub struct OverlayLayout {
    pub rect: [f32; 4],
    pub content: [f32; 4],
    pub gaps: Vec<[f32; 4]>,
    pub turn: OverlayTurn,
}

/// The grid a move or resize falls on: its lines within its parent's
/// content box.
#[derive(Serialize, Deserialize, AstraType)]
pub struct OverlayGrid {
    pub step: f32,
    pub origin: [f32; 2],
    pub within: [f32; 4],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "PascalCase")]
pub enum PaddingSide {
    Left,
    Top,
    Right,
    Bottom,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OverlayReadout {
    Position {
        x: f32,
        y: f32,
    },
    Size {
        width: f32,
        height: f32,
    },
    Padding {
        side: Option<PaddingSide>,
        value: f32,
    },
    Gap {
        value: f32,
    },
    Order {
        index: u32,
        count: u32,
    },
}

impl From<GuiReadout> for OverlayReadout {
    fn from(readout: GuiReadout) -> Self {
        match readout {
            GuiReadout::Position(x, y) => Self::Position { x, y },
            GuiReadout::Size(width, height) => Self::Size { width, height },
            GuiReadout::Padding(side, value) => Self::Padding {
                side: side.and_then(|side| {
                    [
                        PaddingSide::Left,
                        PaddingSide::Top,
                        PaddingSide::Right,
                        PaddingSide::Bottom,
                    ]
                    .into_iter()
                    .nth(side)
                }),
                value,
            },
            GuiReadout::Gap(value) => Self::Gap { value },
            GuiReadout::Order(index, count) => Self::Order {
                index: index as u32,
                count: count as u32,
            },
        }
    }
}
