use super::*;
use crate::gui::{GuiClip, GuiObjectComponent, GuiObjectKind};
use crate::instance::{InstanceArena, InstanceComponent};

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
        kind: GuiObjectKind,
        class: ClassId,
        parent: Option<InstanceId>,
        rect: [f32; 4],
        edit: impl FnOnce(&mut GuiObjectComponent),
    ) -> InstanceId {
        let mut component = GuiObjectComponent::new(kind);
        edit(&mut component);
        let id = self.arena.allocate(
            class,
            "Element",
            InstanceComponent::GuiObject(component.clone()),
        );
        self.arena
            .set_parent(id, Some(parent.unwrap_or(self.root)))
            .unwrap();
        self.layouts.push(GuiLayoutRect {
            instance_id: id,
            class,
            x: rect[0],
            y: rect[1],
            w: rect[2],
            h: rect[3],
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

    fn button(&mut self, parent: Option<InstanceId>, rect: [f32; 4]) -> InstanceId {
        self.add(
            GuiObjectKind::TextButton,
            ClassId::TextButton,
            parent,
            rect,
            |_| {},
        )
    }

    fn frame(
        &mut self,
        parent: Option<InstanceId>,
        rect: [f32; 4],
        scope: FocusScope,
        arrows: ArrowKeys,
    ) -> InstanceId {
        self.add(GuiObjectKind::Frame, ClassId::Frame, parent, rect, |gui| {
            gui.focus.scope = scope;
            gui.focus.arrow_keys = arrows;
        })
    }

    fn map(&self) -> FocusMap {
        FocusMap::build(&self.arena, &[&self.layouts])
    }
}

fn nothing(_: InstanceId) -> Option<InstanceId> {
    None
}

#[test]
fn default_focus_includes_buttons_and_text_boxes_only() {
    assert!(
        GuiObjectComponent::new(GuiObjectKind::TextButton)
            .focus
            .focusable
    );
    assert!(
        GuiObjectComponent::new(GuiObjectKind::ImageButton)
            .focus
            .focusable
    );
    assert!(
        GuiObjectComponent::new(GuiObjectKind::TextBox)
            .focus
            .focusable
    );
    assert!(
        !GuiObjectComponent::new(GuiObjectKind::Frame)
            .focus
            .focusable
    );
    assert!(
        !GuiObjectComponent::new(GuiObjectKind::TextLabel)
            .focus
            .focusable
    );
    assert!(!press_focuses(ClassId::TextButton));
    assert!(press_focuses(ClassId::TextBox));
    assert!(press_focuses(ClassId::Frame));
}

#[test]
fn tab_prioritizes_positive_order_and_wraps() {
    let mut screen = Screen::new();
    let a = screen.button(None, [0.0, 0.0, 10.0, 10.0]);
    let b = screen.button(None, [20.0, 0.0, 10.0, 10.0]);
    let c = screen.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        None,
        [40.0, 0.0, 10.0, 10.0],
        |gui| {
            gui.focus.order = 1;
        },
    );
    let skipped = screen.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        None,
        [60.0, 0.0, 10.0, 10.0],
        |gui| {
            gui.focus.order = -1;
        },
    );
    let map = screen.map();
    assert_eq!(map.tab_sequence(None, &nothing), vec![c, a, b]);
    assert_eq!(map.next_tab(None, false, &nothing), Some(c));
    assert_eq!(map.next_tab(None, true, &nothing), Some(b));
    assert_eq!(map.next_tab(Some(b), false, &nothing), Some(c));
    assert_eq!(map.next_tab(Some(c), true, &nothing), Some(b));
    assert!(map.may_focus(skipped));
}

#[test]
fn tab_skips_hidden_disabled_and_unfocusable_elements() {
    let mut screen = Screen::new();
    let shown = screen.button(None, [0.0, 0.0, 10.0, 10.0]);
    let hidden = screen.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        None,
        [0.0, 20.0, 10.0, 10.0],
        |gui| {
            gui.visible = false;
        },
    );
    let disabled = screen.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        None,
        [0.0, 40.0, 10.0, 10.0],
        |gui| {
            gui.interactable = false;
        },
    );
    let off = screen.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        None,
        [0.0, 60.0, 10.0, 10.0],
        |gui| {
            gui.focus.focusable = false;
        },
    );
    let empty = screen.button(None, [0.0, 80.0, 0.0, 10.0]);
    let map = screen.map();
    assert!(map.may_focus(shown));
    for id in [hidden, disabled, off, empty] {
        assert!(!map.may_focus(id));
    }
    assert_eq!(map.tab_sequence(None, &nothing), vec![shown]);
}

#[test]
fn group_uses_single_tab_stop_and_arrow_navigation() {
    let mut screen = Screen::new();
    let before = screen.button(None, [0.0, 0.0, 10.0, 10.0]);
    let toolbar = screen.frame(
        None,
        [0.0, 20.0, 100.0, 10.0],
        FocusScope::Group,
        ArrowKeys::Horizontal,
    );
    let one = screen.button(Some(toolbar), [0.0, 20.0, 10.0, 10.0]);
    let two = screen.button(Some(toolbar), [20.0, 20.0, 10.0, 10.0]);
    let three = screen.button(Some(toolbar), [40.0, 20.0, 10.0, 10.0]);
    let after = screen.button(None, [0.0, 40.0, 10.0, 10.0]);
    let map = screen.map();
    assert_eq!(map.tab_sequence(None, &nothing), vec![before, one, after]);
    let remembered = |scope: InstanceId| (scope == toolbar).then_some(three);
    assert_eq!(
        map.tab_sequence(None, &remembered),
        vec![before, three, after]
    );
    assert_eq!(map.next_tab(Some(three), false, &remembered), Some(after));
    assert_eq!(
        map.group_move(one, GroupKey::Arrow(Direction::Right)),
        GroupMove::To(two)
    );
    assert_eq!(
        map.group_move(one, GroupKey::Arrow(Direction::Left)),
        GroupMove::To(three)
    );
    assert_eq!(map.group_move(two, GroupKey::Last), GroupMove::To(three));
    assert_eq!(map.group_move(three, GroupKey::First), GroupMove::To(one));
    assert_eq!(
        map.group_move(two, GroupKey::Arrow(Direction::Down)),
        GroupMove::NotInGroup
    );
    assert_eq!(map.spatial(two, Direction::Down, &nothing), Some(after));
    assert_eq!(
        map.group_move(before, GroupKey::Arrow(Direction::Right)),
        GroupMove::NotInGroup
    );
}

#[test]
fn tab_enters_group_at_checked_or_selected_member() {
    let mut screen = Screen::new();
    let radios = screen.frame(
        None,
        [0.0, 0.0, 100.0, 10.0],
        FocusScope::Group,
        ArrowKeys::Horizontal,
    );
    let one = screen.button(Some(radios), [0.0, 0.0, 10.0, 10.0]);
    let two = screen.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        Some(radios),
        [20.0, 0.0, 10.0, 10.0],
        |gui| {
            gui.focus.access = Some(Box::new(crate::gui::access::GuiAccess {
                checked: crate::gui::access::Checked::On,
                ..Default::default()
            }));
        },
    );
    let after = screen.button(None, [0.0, 40.0, 10.0, 10.0]);
    let map = screen.map();
    assert_eq!(map.tab_sequence(None, &nothing), vec![two, after]);
    let remembered = |scope: InstanceId| (scope == radios).then_some(one);
    assert_eq!(map.tab_sequence(None, &remembered), vec![two, after]);
}

#[test]
fn grid_navigation_stops_at_edges() {
    let mut screen = Screen::new();
    let grid = screen.frame(
        None,
        [0.0, 0.0, 100.0, 100.0],
        FocusScope::Group,
        ArrowKeys::Both,
    );
    let top_left = screen.button(Some(grid), [0.0, 0.0, 10.0, 10.0]);
    let top_right = screen.button(Some(grid), [20.0, 0.0, 10.0, 10.0]);
    let bottom_left = screen.button(Some(grid), [0.0, 20.0, 10.0, 10.0]);
    let map = screen.map();
    assert_eq!(
        map.group_move(top_left, GroupKey::Arrow(Direction::Right)),
        GroupMove::To(top_right)
    );
    assert_eq!(
        map.group_move(top_left, GroupKey::Arrow(Direction::Down)),
        GroupMove::To(bottom_left)
    );
    assert_eq!(
        map.group_move(top_left, GroupKey::Arrow(Direction::Up)),
        GroupMove::Stayed
    );
}

#[test]
fn spatial_navigation_prefers_links_then_alignment() {
    let mut screen = Screen::new();
    let centre = screen.button(None, [100.0, 100.0, 20.0, 20.0]);
    let right_far_aligned = screen.button(None, [200.0, 100.0, 20.0, 20.0]);
    let right_near_off = screen.button(None, [140.0, 300.0, 20.0, 20.0]);
    let above = screen.button(None, [100.0, 40.0, 20.0, 20.0]);
    let map = screen.map();
    assert_eq!(
        map.spatial(centre, Direction::Right, &nothing),
        Some(right_far_aligned)
    );
    assert_eq!(map.spatial(centre, Direction::Up, &nothing), Some(above));
    assert_eq!(map.spatial(above, Direction::Left, &nothing), None);

    let mut linked = Screen::new();
    let from = linked.add(
        GuiObjectKind::TextButton,
        ClassId::TextButton,
        None,
        [0.0, 0.0, 10.0, 10.0],
        |_| {},
    );
    let near = linked.button(None, [20.0, 0.0, 10.0, 10.0]);
    let far = linked.button(None, [400.0, 400.0, 10.0, 10.0]);
    *linked.layouts[0]
        .component
        .focus
        .neighbour_mut(Direction::Right.index()) = Some(far);
    let map = linked.map();
    assert_eq!(map.spatial(from, Direction::Right, &nothing), Some(far));
    assert_ne!(map.spatial(from, Direction::Right, &nothing), Some(near));
    let _ = right_near_off;
}

#[test]
fn tab_stays_within_topmost_focus_trap() {
    let mut screen = Screen::new();
    let behind = screen.button(None, [0.0, 0.0, 10.0, 10.0]);
    let dialog = screen.frame(
        None,
        [0.0, 0.0, 200.0, 200.0],
        FocusScope::Trap,
        ArrowKeys::None,
    );
    let ok = screen.button(Some(dialog), [10.0, 100.0, 10.0, 10.0]);
    let cancel = screen.button(Some(dialog), [30.0, 100.0, 10.0, 10.0]);
    let map = screen.map();
    assert_eq!(map.top_trap(), Some(dialog));
    assert_eq!(map.tab_sequence(None, &nothing), vec![ok, cancel]);
    assert_eq!(map.next_tab(Some(cancel), false, &nothing), Some(ok));
    assert!(!map.may_focus(behind));
    assert_eq!(map.first_under(&screen.arena, dialog, &nothing), Some(ok));
    assert_eq!(map.spatial(ok, Direction::Up, &nothing), None);
}

#[test]
fn f6_restores_focus_per_region() {
    let mut screen = Screen::new();
    let toolbar = screen.frame(
        None,
        [0.0, 0.0, 300.0, 20.0],
        FocusScope::Region,
        ArrowKeys::None,
    );
    let save = screen.button(Some(toolbar), [0.0, 0.0, 10.0, 10.0]);
    let panel = screen.frame(
        None,
        [0.0, 30.0, 300.0, 200.0],
        FocusScope::Region,
        ArrowKeys::None,
    );
    let first_row = screen.button(Some(panel), [0.0, 40.0, 10.0, 10.0]);
    let second_row = screen.button(Some(panel), [0.0, 60.0, 10.0, 10.0]);
    let viewport = screen.add(
        GuiObjectKind::Frame,
        ClassId::Frame,
        None,
        [0.0, 240.0, 300.0, 200.0],
        |gui| {
            gui.focus.scope = FocusScope::Region;
            gui.focus.focusable = true;
        },
    );
    let empty = screen.frame(
        None,
        [0.0, 450.0, 10.0, 10.0],
        FocusScope::Region,
        ArrowKeys::None,
    );
    let map = screen.map();
    assert_eq!(map.next_region(None, false, &nothing), Some(save));
    assert_eq!(
        map.next_region(Some(save), false, &nothing),
        Some(first_row)
    );
    let remembered = |scope: InstanceId| (scope == panel).then_some(second_row);
    assert_eq!(
        map.next_region(Some(save), false, &remembered),
        Some(second_row)
    );
    assert_eq!(
        map.next_region(Some(first_row), false, &nothing),
        Some(viewport)
    );
    assert_eq!(map.next_region(Some(viewport), false, &nothing), Some(save));
    assert_eq!(map.next_region(Some(save), true, &nothing), Some(viewport));
    let _ = empty;
}

#[test]
fn removal_advances_focus_within_scope() {
    let mut screen = Screen::new();
    let list = screen.frame(
        None,
        [0.0, 0.0, 100.0, 100.0],
        FocusScope::Region,
        ArrowKeys::None,
    );
    let one = screen.button(Some(list), [0.0, 0.0, 10.0, 10.0]);
    let two = screen.button(Some(list), [0.0, 20.0, 10.0, 10.0]);
    let three = screen.button(Some(list), [0.0, 40.0, 10.0, 10.0]);
    let outside = screen.button(None, [200.0, 0.0, 10.0, 10.0]);
    let trail = screen.map().trail(two).unwrap();
    screen.layouts.retain(|layout| layout.instance_id != two);
    let map = screen.map();
    assert_eq!(map.repair(&trail, &nothing), Some(three));
    screen.layouts.retain(|layout| layout.instance_id != three);
    assert_eq!(screen.map().repair(&trail, &nothing), Some(one));
    let lonely = FocusTrail {
        reading: usize::MAX,
        scopes: Vec::new(),
    };
    assert_eq!(screen.map().repair(&lonely, &nothing), Some(outside));
    assert_eq!(Screen::new().map().repair(&lonely, &nothing), None);
}

#[test]
fn scrolling_reveals_offscreen_element() {
    let frame = InstanceId::default();
    let view = [0.0, 100.0, 200.0, 100.0];
    let below = scroll_into_view([0.0, 250.0, 50.0, 20.0], &[(frame, view)]);
    assert_eq!(below, vec![(frame, [0.0, 70.0])]);
    let above = scroll_into_view([0.0, 80.0, 50.0, 20.0], &[(frame, view)]);
    assert_eq!(above, vec![(frame, [0.0, -20.0])]);
    assert!(scroll_into_view([0.0, 120.0, 50.0, 20.0], &[(frame, view)]).is_empty());
}
