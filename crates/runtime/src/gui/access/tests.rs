use super::*;
use crate::gui::{GuiClip, GuiObjectComponent, GuiObjectKind};
use crate::instance::InstanceComponent;

struct Screen {
    arena: InstanceArena,
    root: InstanceId,
    layouts: Vec<GuiLayoutRect>,
}

impl Screen {
    fn new() -> Self {
        let mut arena = InstanceArena::new();
        let root = arena.allocate(ClassId::Folder, "Root", InstanceComponent::None);
        Self {
            arena,
            root,
            layouts: Vec::new(),
        }
    }

    fn add(
        &mut self,
        name: &str,
        kind: GuiObjectKind,
        class: ClassId,
        parent: Option<InstanceId>,
        edit: impl FnOnce(&mut GuiObjectComponent),
    ) -> InstanceId {
        let mut component = GuiObjectComponent::new(kind);
        edit(&mut component);
        let id = self
            .arena
            .allocate(class, name, InstanceComponent::GuiObject(component.clone()));
        self.arena
            .set_parent(id, Some(parent.unwrap_or(self.root)))
            .unwrap();
        let at = self.layouts.len() as f32 * 10.0;
        self.layouts.push(GuiLayoutRect {
            instance_id: id,
            class,
            x: 0.0,
            y: at,
            w: 100.0,
            h: 10.0,
            z_index: 1,
            rotation_degrees: 0.0,
            clips_descendants: false,
            visible: component.visible,
            clip: GuiClip::default(),
            opacity: 1.0,
            component,
            padding: [0.0; 4],
            transform: None,
        });
        id
    }

    fn frame(&mut self, name: &str, parent: Option<InstanceId>) -> InstanceId {
        self.add(name, GuiObjectKind::Frame, ClassId::Frame, parent, |_| {})
    }

    fn label(&mut self, name: &str, parent: Option<InstanceId>, text: &str) -> InstanceId {
        let text = text.to_owned();
        self.add(
            name,
            GuiObjectKind::TextLabel,
            ClassId::TextLabel,
            parent,
            move |gui| {
                if let Some(properties) = gui.text.as_mut() {
                    properties.text = text;
                }
            },
        )
    }

    fn button(
        &mut self,
        name: &str,
        parent: Option<InstanceId>,
        edit: impl FnOnce(&mut GuiObjectComponent),
    ) -> InstanceId {
        self.add(
            name,
            GuiObjectKind::TextButton,
            ClassId::TextButton,
            parent,
            edit,
        )
    }

    fn tree(&self, focused: Option<InstanceId>) -> AccessTree {
        build(&self.arena, &[&self.layouts], focused)
    }
}

fn with(edit: impl FnOnce(&mut GuiAccess)) -> Option<Box<GuiAccess>> {
    let mut access = GuiAccess::default();
    edit(&mut access);
    Some(Box::new(access))
}

#[test]
fn button_accessible_name_deduplicates_child_labels() {
    let mut screen = Screen::new();
    let save = screen.button("Save", None, |gui| {
        if let Some(text) = gui.text.as_mut() {
            text.text.clear();
        }
    });
    screen.label("Icon", Some(save), "");
    let caption = screen.label("Caption", Some(save), "Save <b>all</b>");
    if let Some(text) = screen
        .layouts
        .iter_mut()
        .find(|layout| layout.instance_id == caption)
        .and_then(|layout| layout.component.text.as_mut())
    {
        text.rich_text = true;
    }
    let tree = screen.tree(Some(save));
    let node = tree.named("Save").expect("the button is in the tree");
    assert_eq!(node.role, AccessibleRole::Button);
    assert_eq!(
        node.name, "Save all",
        "its label's words, without the markup"
    );
    assert!(node.focused && node.focusable);
    assert!(
        tree.named("Caption").is_none(),
        "the label is the button's name, not a node"
    );
    assert!(tree.named("Icon").is_none(), "an empty label says nothing");
}

#[test]
fn accessibility_tree_flattens_empty_frames() {
    let mut screen = Screen::new();
    let outer = screen.frame("Outer", None);
    let inner = screen.frame("Inner", Some(outer));
    screen.label("Title", Some(inner), "Settings");
    let tree = screen.tree(None);
    assert!(tree.named("Outer").is_none() && tree.named("Inner").is_none());
    let title = tree.named("Title").expect("the label speaks");
    assert_eq!(title.parent, Some(0), "it hangs from the screen");
    assert_eq!(title.role, AccessibleRole::Label);
}

#[test]
fn traps_are_dialogs_and_regions_are_landmarks() {
    let mut screen = Screen::new();
    let dialog = screen.add("Sheet", GuiObjectKind::Frame, ClassId::Frame, None, |gui| {
        gui.focus.scope = FocusScope::Trap;
        gui.focus.access = with(|access| access.name = "Rename".into());
    });
    let ok = screen.button("Ok", Some(dialog), |gui| {
        if let Some(text) = gui.text.as_mut() {
            text.text = "OK".into();
        }
    });
    let panel = screen.add("Panel", GuiObjectKind::Frame, ClassId::Frame, None, |gui| {
        gui.focus.scope = FocusScope::Region;
    });
    let tree = screen.tree(Some(ok));
    let sheet = tree.named("Sheet").unwrap();
    assert_eq!(
        (sheet.role, sheet.name.as_str()),
        (AccessibleRole::Dialog, "Rename")
    );
    assert_eq!(
        tree.named("Ok").unwrap().parent.map(|at| tree.nodes[at].id),
        Some(dialog),
        "the button is inside the dialog"
    );
    assert_eq!(tree.find(panel).unwrap().role, AccessibleRole::Region);
}

#[test]
fn set_roles_names_and_states_are_reported() {
    let mut screen = Screen::new();
    let toggle = screen.button("Grid", None, |gui| {
        gui.focus.access = with(|access| {
            access.role = AccessibleRole::Switch;
            access.name = "Show grid".into();
            access.checked = Checked::On;
        });
    });
    let slider = screen.button("Volume", None, |gui| {
        gui.focus.access = with(|access| {
            access.role = AccessibleRole::Slider;
            access.value = 0.25;
            access.min = 0.0;
            access.max = 1.0;
        });
    });
    let decoration = screen.frame("Glow", None);
    screen.label("GlowText", Some(decoration), "✨");
    if let Some(layout) = screen
        .layouts
        .iter_mut()
        .find(|layout| layout.instance_id == decoration)
    {
        layout.component.focus.access = with(|access| access.hidden = true);
    }
    let tree = screen.tree(None);
    let node = tree.find(toggle).unwrap();
    assert_eq!(
        (node.role, node.checked),
        (AccessibleRole::Switch, Checked::On)
    );
    assert_eq!(node.name, "Show grid");
    let node = tree.find(slider).unwrap();
    assert_eq!((node.value, node.range), (Some(0.25), Some((0.0, 1.0))));
    assert!(
        tree.named("GlowText").is_none(),
        "hidden takes its children with it"
    );

    let json = tree.to_json();
    let children = json["children"].as_array().unwrap();
    assert_eq!(children[0]["role"], "Switch");
    assert_eq!(children[0]["checked"], true);
    assert_eq!(children[1]["max"], 1.0);
}

#[test]
fn text_box_exposes_placeholder_name_and_text_value() {
    let mut screen = Screen::new();
    let field = screen.add(
        "Search",
        GuiObjectKind::TextBox,
        ClassId::TextBox,
        None,
        |gui| {
            if let Some(text) = gui.text.as_mut() {
                text.text = "wall".into();
                text.placeholder = "Search the place".into();
            }
        },
    );
    let tree = screen.tree(None);
    let node = tree.find(field).unwrap();
    assert_eq!(node.role, AccessibleRole::TextInput);
    assert_eq!(node.name, "Search the place");
    assert_eq!(node.text.as_deref(), Some("wall"));
}

#[test]
fn accessibility_record_round_trips_with_sparse_defaults() {
    assert!(GuiAccess::default().is_default());
    let access = GuiAccess {
        name: "Close".into(),
        role: AccessibleRole::Button,
        expanded: Expanded::Collapsed,
        ..GuiAccess::default()
    };
    let json = serde_json::to_string(&access).unwrap();
    assert!(
        !json.contains("description"),
        "unset fields are not written: {json}"
    );
    let back: GuiAccess = serde_json::from_str(&json).unwrap();
    assert_eq!(back, access);
    assert_eq!(GuiAccess::default(), GuiAccess::NONE);
    for role in AccessibleRole::ALL {
        assert_eq!(AccessibleRole::from_wire(role.wire_value()), role);
        assert_eq!(
            crate::enums::ACCESSIBLE_ROLES[usize::from(role.wire_value())].0,
            format!("{role:?}"),
            "the enum table and the roles agree"
        );
    }
}

#[test]
fn rich_text_images_expose_alt_text() {
    assert_eq!(
        plain_text(
            r#"<b>Ship</b> it <img src="asterune://emoji" alt=":rocket:"/>  now"#,
            true
        ),
        "Ship it :rocket: now"
    );
    assert_eq!(
        plain_text(r#"a <img src="x"/> b"#, true),
        "a b",
        "no alt: nothing said"
    );
    assert_eq!(
        plain_text("<b>half", true),
        "half",
        "broken markup still loses its tags"
    );
}
