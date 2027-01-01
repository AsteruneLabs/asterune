use serde::{Deserialize, Serialize};

use super::{GuiLayoutRect, clamp_text_index};
use crate::gui::focus::FocusScope;
use crate::instance::{ClassId, InstanceArena, InstanceId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AccessibleRole {
    #[default]
    Auto,
    None,
    Button,
    CheckBox,
    Switch,
    RadioButton,
    Tab,
    TabList,
    TabPanel,
    List,
    ListItem,
    Tree,
    TreeItem,
    Grid,
    GridCell,
    Menu,
    MenuBar,
    MenuItem,
    Toolbar,
    Slider,
    ComboBox,
    TextInput,
    Label,
    Heading,
    Image,
    Link,
    ProgressBar,
    Group,
    Region,
    Dialog,
    Status,
    Splitter,
}

impl AccessibleRole {
    pub const ALL: [Self; 32] = [
        Self::Auto,
        Self::None,
        Self::Button,
        Self::CheckBox,
        Self::Switch,
        Self::RadioButton,
        Self::Tab,
        Self::TabList,
        Self::TabPanel,
        Self::List,
        Self::ListItem,
        Self::Tree,
        Self::TreeItem,
        Self::Grid,
        Self::GridCell,
        Self::Menu,
        Self::MenuBar,
        Self::MenuItem,
        Self::Toolbar,
        Self::Slider,
        Self::ComboBox,
        Self::TextInput,
        Self::Label,
        Self::Heading,
        Self::Image,
        Self::Link,
        Self::ProgressBar,
        Self::Group,
        Self::Region,
        Self::Dialog,
        Self::Status,
        Self::Splitter,
    ];

    pub const fn wire_value(self) -> u8 {
        self as u8
    }

    pub fn from_wire(value: u8) -> Self {
        Self::ALL
            .get(usize::from(value))
            .copied()
            .unwrap_or(Self::Auto)
    }

    pub fn name(self) -> &'static str {
        crate::enums::ACCESSIBLE_ROLES
            .get(usize::from(self.wire_value()))
            .map_or("Auto", |(name, _)| name)
    }

    pub fn named_by_content(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::CheckBox
                | Self::Switch
                | Self::RadioButton
                | Self::Tab
                | Self::ListItem
                | Self::TreeItem
                | Self::GridCell
                | Self::MenuItem
                | Self::Link
                | Self::Heading
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Checked {
    #[default]
    None,
    Off,
    On,
    Mixed,
}

impl Checked {
    pub fn wire_value(self) -> u8 {
        self as u8
    }

    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::Off,
            2 => Self::On,
            3 => Self::Mixed,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Expanded {
    #[default]
    None,
    Collapsed,
    Expanded,
}

impl Expanded {
    pub fn wire_value(self) -> u8 {
        self as u8
    }

    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::Collapsed,
            2 => Self::Expanded,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiAccess {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "is_auto")]
    pub role: AccessibleRole,
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(skip_serializing_if = "is_unchecked")]
    pub checked: Checked,
    #[serde(skip_serializing_if = "is_closed")]
    pub expanded: Expanded,
    #[serde(skip_serializing_if = "is_false")]
    pub selected: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub value: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub min: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub max: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "is_origin")]
    pub caret: i32,
}

fn is_origin(value: &i32) -> bool {
    *value == 0
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

fn is_auto(role: &AccessibleRole) -> bool {
    *role == AccessibleRole::Auto
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_unchecked(value: &Checked) -> bool {
    *value == Checked::None
}

fn is_closed(value: &Expanded) -> bool {
    *value == Expanded::None
}

impl GuiAccess {
    pub const NONE: Self = Self {
        name: String::new(),
        description: String::new(),
        role: AccessibleRole::Auto,
        hidden: false,
        checked: Checked::None,
        expanded: Expanded::None,
        selected: false,
        value: 0.0,
        min: 0.0,
        max: 0.0,
        text: String::new(),
        caret: 0,
    };

    pub fn is_default(&self) -> bool {
        *self == Self::NONE
    }

    pub fn ranged(&self) -> Option<(f64, f64, f64)> {
        (self.max > self.min).then_some((self.value, self.min, self.max))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AccessNode {
    pub id: InstanceId,
    pub element: String,
    pub role: AccessibleRole,
    pub name: String,
    pub description: String,
    pub bounds: [f32; 4],
    pub focusable: bool,
    pub focused: bool,
    pub disabled: bool,
    pub checked: Checked,
    pub expanded: Expanded,
    pub selected: bool,
    pub value: Option<f64>,
    pub range: Option<(f64, f64)>,
    pub text: Option<String>,
    pub caret: Option<(usize, usize)>,
    pub active_descendant: Option<InstanceId>,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessTree {
    pub nodes: Vec<AccessNode>,
}

impl AccessTree {
    pub fn find(&self, id: InstanceId) -> Option<&AccessNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn named(&self, element: &str) -> Option<&AccessNode> {
        self.nodes.iter().find(|node| node.element == element)
    }

    pub fn unnamed_controls(&self) -> Vec<String> {
        self.nodes
            .iter()
            .filter(|node| node.focusable && !node.disabled)
            .filter(|node| node.role != AccessibleRole::Group)
            .filter(|node| node.name.trim().is_empty())
            .map(|node| format!("{} ({})", node.element, node.role.name()))
            .collect()
    }

    pub fn to_json(&self) -> serde_json::Value {
        if self.nodes.is_empty() {
            return serde_json::Value::Null;
        }
        self.node_json(0)
    }

    fn node_json(&self, index: usize) -> serde_json::Value {
        let node = &self.nodes[index];
        let mut out = serde_json::Map::new();
        out.insert("role".into(), node.role.name().into());
        if !node.name.is_empty() {
            out.insert("name".into(), node.name.clone().into());
        }
        if !node.description.is_empty() {
            out.insert("description".into(), node.description.clone().into());
        }
        if !node.element.is_empty() {
            out.insert("element".into(), node.element.clone().into());
        }
        if node.focusable {
            out.insert("focusable".into(), true.into());
        }
        if node.focused {
            out.insert("focused".into(), true.into());
        }
        if node.disabled {
            out.insert("disabled".into(), true.into());
        }
        match node.checked {
            Checked::None => {}
            Checked::Off => {
                out.insert("checked".into(), false.into());
            }
            Checked::On => {
                out.insert("checked".into(), true.into());
            }
            Checked::Mixed => {
                out.insert("checked".into(), "mixed".into());
            }
        }
        match node.expanded {
            Expanded::None => {}
            Expanded::Collapsed => {
                out.insert("expanded".into(), false.into());
            }
            Expanded::Expanded => {
                out.insert("expanded".into(), true.into());
            }
        }
        if node.selected {
            out.insert("selected".into(), true.into());
        }
        if let Some(value) = node.value {
            out.insert("value".into(), value.into());
        }
        if let Some((min, max)) = node.range {
            out.insert("min".into(), min.into());
            out.insert("max".into(), max.into());
        }
        if let Some(text) = &node.text {
            out.insert("text".into(), text.clone().into());
        }
        if let Some(active) = node.active_descendant.and_then(|id| self.find(id)) {
            out.insert("active".into(), active.element.clone().into());
        }
        if !node.children.is_empty() {
            out.insert(
                "children".into(),
                node.children
                    .iter()
                    .map(|child| self.node_json(*child))
                    .collect::<Vec<_>>()
                    .into(),
            );
        }
        serde_json::Value::Object(out)
    }
}

pub fn plain_text(text: &str, rich: bool) -> String {
    if rich && let Some(parsed) = crate::gui::rich_text::parse_cached(text) {
        return parsed
            .plain()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' if rich => in_tag = true,
            '>' if rich && in_tag => in_tag = false,
            _ if in_tag => {}
            _ => out.push(ch),
        }
    }
    let out = if rich {
        out.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    } else {
        out
    };
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn inferred_role(layout: &GuiLayoutRect) -> AccessibleRole {
    let component = &layout.component;
    match component.focus.scope {
        FocusScope::Trap => return AccessibleRole::Dialog,
        FocusScope::Region => return AccessibleRole::Region,
        FocusScope::Group | FocusScope::None => {}
    }
    match layout.class {
        ClassId::TextButton | ClassId::ImageButton => AccessibleRole::Button,
        ClassId::TextBox => AccessibleRole::TextInput,
        ClassId::TextLabel => AccessibleRole::Label,
        ClassId::ImageLabel => AccessibleRole::Image,
        _ if component.focus.focusable => AccessibleRole::Group,
        _ if component.focus.scope == FocusScope::Group => AccessibleRole::Group,
        _ => AccessibleRole::None,
    }
}

fn own_text(layout: &GuiLayoutRect) -> String {
    match &layout.component.text {
        Some(text) => plain_text(&text.text, text.rich_text),
        None => String::new(),
    }
}

struct Draft<'a> {
    layout: &'a GuiLayoutRect,
    role: AccessibleRole,
    name: String,
    kept: bool,
}

pub fn build(
    arena: &InstanceArena,
    layers: &[&[GuiLayoutRect]],
    focused: Option<InstanceId>,
) -> AccessTree {
    let layouts: Vec<&GuiLayoutRect> = layers
        .iter()
        .flat_map(|layer| layer.iter())
        .filter(|layout| layout.shown())
        .collect();
    let mut index_of: std::collections::HashMap<InstanceId, usize> =
        std::collections::HashMap::with_capacity(layouts.len());
    let mut drafts: Vec<Draft<'_>> = Vec::with_capacity(layouts.len());
    for layout in &layouts {
        if index_of.contains_key(&layout.instance_id) {
            continue;
        }
        let access = layout.component.focus.access.as_deref();
        let role = match access.map(|access| access.role) {
            Some(role) if role != AccessibleRole::Auto => role,
            _ => inferred_role(layout),
        };
        let name = match access {
            Some(access) if !access.name.is_empty() => access.name.clone(),
            _ => own_text(layout),
        };
        index_of.insert(layout.instance_id, drafts.len());
        drafts.push(Draft {
            layout,
            role,
            name,
            kept: true,
        });
    }

    let hidden_self = |id: InstanceId| {
        index_of
            .get(&id)
            .and_then(|&index| drafts[index].layout.component.focus.access.as_deref())
            .is_some_and(|access| access.hidden)
    };
    let ancestors = |id: InstanceId| {
        let mut chain = Vec::new();
        let mut cursor = arena.get(id).and_then(|node| node.parent);
        while let Some(parent) = cursor {
            chain.push(parent);
            cursor = arena.get(parent).and_then(|node| node.parent);
        }
        chain
    };
    let mut gone = vec![false; drafts.len()];
    for (index, draft) in drafts.iter().enumerate() {
        let id = draft.layout.instance_id;
        if hidden_self(id) || ancestors(id).into_iter().any(hidden_self) {
            gone[index] = true;
        }
    }

    let mut absorbed = vec![false; drafts.len()];
    for index in 0..drafts.len() {
        if gone[index] {
            continue;
        }
        let id = drafts[index].layout.instance_id;
        let mut owner = None;
        for ancestor in ancestors(id) {
            if let Some(&at) = index_of.get(&ancestor)
                && !gone[at]
                && drafts[at].role.named_by_content()
            {
                owner = Some(at);
                break;
            }
        }
        let Some(owner) = owner else { continue };
        let draft = &drafts[index];
        let interactive = draft.layout.component.focus.focusable
            || matches!(
                draft.layout.class,
                ClassId::TextButton | ClassId::ImageButton | ClassId::TextBox
            );
        if interactive {
            continue;
        }
        if matches!(
            draft.role,
            AccessibleRole::Label | AccessibleRole::Image | AccessibleRole::None
        ) {
            absorbed[index] = true;
            let text = draft.name.clone();
            let owner_has_own = drafts[owner]
                .layout
                .component
                .focus
                .access
                .as_deref()
                .is_some_and(|access| !access.name.is_empty())
                || !own_text(drafts[owner].layout).is_empty();
            if !text.is_empty() && !owner_has_own {
                let named = &mut drafts[owner].name;
                if !named.is_empty() {
                    named.push(' ');
                }
                named.push_str(&text);
            }
        }
    }

    for (index, draft) in drafts.iter_mut().enumerate() {
        let empty_label = matches!(draft.role, AccessibleRole::Label) && draft.name.is_empty();
        let unnamed_image = matches!(draft.role, AccessibleRole::Image) && draft.name.is_empty();
        draft.kept = !gone[index]
            && !absorbed[index]
            && draft.role != AccessibleRole::None
            && !empty_label
            && !unnamed_image;
    }

    let mut tree = AccessTree::default();
    tree.nodes.push(AccessNode {
        id: InstanceId::default(),
        element: String::new(),
        role: AccessibleRole::Group,
        name: String::new(),
        description: String::new(),
        bounds: [0.0; 4],
        focusable: false,
        focused: false,
        disabled: false,
        checked: Checked::None,
        expanded: Expanded::None,
        selected: false,
        value: None,
        range: None,
        text: None,
        caret: None,
        active_descendant: None,
        children: Vec::new(),
        parent: None,
    });
    let mut node_of: std::collections::HashMap<InstanceId, usize> = Default::default();
    for draft in drafts.iter().filter(|draft| draft.kept) {
        let layout = draft.layout;
        let component = &layout.component;
        let access = component.focus.access.as_deref();
        let parent = ancestors(layout.instance_id)
            .into_iter()
            .find_map(|ancestor| node_of.get(&ancestor).copied())
            .unwrap_or(0);
        let (text, caret) = match (access, &component.text, &component.text_box) {
            (Some(access), _, _) if !access.text.is_empty() => {
                let at = clamp_text_index(&access.text, access.caret.max(0) as usize);
                (Some(access.text.clone()), Some((at, at)))
            }
            (_, Some(text), Some(text_box)) if layout.class == ClassId::TextBox => {
                let caret = clamp_text_index(&text.text, text_box.cursor_position);
                let anchor = text_box
                    .selection_start
                    .map_or(caret, |start| clamp_text_index(&text.text, start));
                (Some(text.text.clone()), Some((anchor, caret)))
            }
            (_, Some(text), None) if layout.class == ClassId::TextBox => {
                (Some(text.text.clone()), None)
            }
            _ => (None, None),
        };
        let name = if layout.class == ClassId::TextBox
            && access.is_none_or(|access| access.name.is_empty())
        {
            component
                .text
                .as_ref()
                .map(|text| plain_text(&text.placeholder, false))
                .unwrap_or_default()
        } else {
            draft.name.clone()
        };
        let index = tree.nodes.len();
        tree.nodes.push(AccessNode {
            id: layout.instance_id,
            element: arena
                .get(layout.instance_id)
                .map(|node| node.name.clone())
                .unwrap_or_default(),
            role: draft.role,
            name,
            description: access
                .map(|access| access.description.clone())
                .unwrap_or_default(),
            bounds: [layout.x, layout.y, layout.w, layout.h],
            focusable: component.focus.focusable && component.interactable,
            focused: focused == Some(layout.instance_id),
            disabled: !component.interactable,
            checked: access.map_or(Checked::None, |access| access.checked),
            expanded: access.map_or(Expanded::None, |access| access.expanded),
            selected: access.is_some_and(|access| access.selected),
            value: access
                .and_then(GuiAccess::ranged)
                .map(|(value, _, _)| value),
            range: access
                .and_then(GuiAccess::ranged)
                .map(|(_, min, max)| (min, max)),
            text,
            caret,
            active_descendant: component.focus.active_descendant,
            children: Vec::new(),
            parent: Some(parent),
        });
        tree.nodes[parent].children.push(index);
        node_of.insert(layout.instance_id, index);
    }
    tree
}

#[cfg(test)]
mod tests;
