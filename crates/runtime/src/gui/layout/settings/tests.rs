use super::*;
use crate::gui::layout::resolve::{GuiClip, resolve_gui_layout};
use crate::gui::{GuiLayerComponent, GuiLayoutComponent, GuiLayoutKind, GuiObjectKind, LayoutMode};
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::reflection::UDimValue;

fn udim(scale: f32, offset: i32) -> UDimValue {
    UDimValue { scale, offset }
}

fn screen(arena: &mut InstanceArena) -> InstanceId {
    arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    )
}

fn object(
    arena: &mut InstanceArena,
    parent: InstanceId,
    class: ClassId,
    component: GuiObjectComponent,
) -> InstanceId {
    let id = arena.allocate(class, class.name(), InstanceComponent::GuiObject(component));
    arena.set_parent(id, Some(parent)).unwrap();
    id
}

#[test]
fn size_constraints_before_stack() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut row = GuiObjectComponent::new(GuiObjectKind::Frame);
    row.size = [udim(1.0, 0), udim(0.0, 32)];
    let row = object(&mut arena, root, ClassId::Frame, row);
    arena.add_gui_component(row, GuiLayoutComponent::new(GuiLayoutKind::Layout));
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.size = [udim(0.42, 0), udim(1.0, 0)];
    let label = object(&mut arena, row, ClassId::TextLabel, label);
    let mut limit = GuiLayoutComponent::new(GuiLayoutKind::SizeConstraint);
    limit.min_size = [84.0, 0.0];
    limit.max_size = [150.0, f32::MAX];
    arena.add_gui_component(label, limit);
    let mut descendant = GuiObjectComponent::new(GuiObjectKind::Frame);
    descendant.size = [udim(0.0, 10), udim(0.0, 10)];
    let descendant = object(&mut arena, label, ClassId::Frame, descendant);
    let mut editor = GuiObjectComponent::new(GuiObjectKind::Frame);
    editor.size = [udim(0.0, 0), udim(1.0, 0)];
    editor.grow = 1.0;
    let editor = object(&mut arena, row, ClassId::Frame, editor);
    for (width, label_width) in [(180, 84.0), (300, 126.0), (800, 150.0)] {
        let layouts = resolve_gui_layout(&arena, root, (width, 100), (0.0, 0.0, 0.0, 0.0));
        let rect = |id| layouts.iter().find(|rect| rect.instance_id == id).unwrap();
        assert_eq!(rect(label).w, label_width);
        assert_eq!(rect(editor).x, label_width);
        assert_eq!(rect(editor).w, width as f32 - label_width);
        assert_eq!(
            rect(descendant).w,
            10.0,
            "a limit must not constrain descendants"
        );
    }
}

#[test]
fn size_limit_keeps_anchor() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.anchor_point = [0.5, 0.5];
    card.position = [udim(0.5, 0), udim(0.5, 0)];
    card.size = [udim(1.0, -40), udim(1.0, -40)];
    let card = object(&mut arena, root, ClassId::Frame, card);
    let mut limit = GuiLayoutComponent::new(GuiLayoutKind::SizeConstraint);
    limit.max_size = [400.0, 200.0];
    arena.add_gui_component(card, limit);
    let layouts = resolve_gui_layout(&arena, root, (1000, 600), (0.0, 0.0, 0.0, 0.0));
    let rect = layouts
        .iter()
        .find(|rect| rect.instance_id == card)
        .unwrap();
    assert_eq!(
        [rect.x, rect.y, rect.w, rect.h],
        [300.0, 200.0, 400.0, 200.0]
    );
}

#[test]
fn resolves_scale_against_viewport() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
    frame.position = [udim(0.5, 0), udim(0.5, 0)];
    frame.size = [udim(0.5, 0), udim(0.5, 0)];
    object(&mut arena, root, ClassId::Frame, frame);

    let layout = resolve_gui_layout(&arena, root, (1920, 1080), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        layout[0].rect(),
        GuiClipRect {
            x: 960.0,
            y: 540.0,
            w: 960.0,
            h: 540.0
        }
    );
}

#[test]
fn centred_card_pixel_snapped() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.anchor_point = [0.5, 0.5];
    card.position = [udim(0.5, 0), udim(0.5, 0)];
    card.size = [udim(0.0, 860), udim(0.0, 620)];
    let card_id = object(&mut arena, root, ClassId::Frame, card);
    let mut row = GuiObjectComponent::new(GuiObjectKind::Frame);
    row.position = [udim(0.0, 28), udim(0.0, 28)];
    row.size = [udim(1.0, -56), udim(0.0, 41)];
    object(&mut arena, card_id, ClassId::Frame, row);
    let mut sheet = GuiObjectComponent::new(GuiObjectKind::Frame);
    sheet.anchor_point = [0.5, 0.5];
    sheet.position = [udim(0.5, 0), udim(0.5, 0)];
    sheet.size = [udim(0.0, 381), udim(0.0, 381)];
    let sheet_id = object(&mut arena, card_id, ClassId::Frame, sheet);
    let mut nested = GuiObjectComponent::new(GuiObjectKind::Frame);
    nested.anchor_point = [0.5, 0.5];
    nested.position = [udim(0.5, 0), udim(0.5, 0)];
    nested.size = [udim(0.0, 45), udim(0.0, 45)];
    object(&mut arena, sheet_id, ClassId::Frame, nested);

    let layout = resolve_gui_layout(&arena, root, (1921, 1081), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(layout.len(), 4);
    for rect in &layout {
        let GuiClipRect { x, y, w, h } = rect.rect();
        assert_eq!(
            [x, y, w, h],
            [x.round(), y.round(), w.round(), h.round()],
            "{:?} did not land on the pixel grid",
            rect.instance_id
        );
    }
}

#[test]
fn rotated_subtree_unsnapped() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut dial = GuiObjectComponent::new(GuiObjectKind::Frame);
    dial.position = [udim(0.0, 10), udim(0.0, 10)];
    dial.size = [udim(0.0, 100), udim(0.0, 100)];
    dial.rotation_degrees = 30.0;
    let dial_id = object(&mut arena, root, ClassId::Frame, dial);
    let mut hand = GuiObjectComponent::new(GuiObjectKind::Frame);
    hand.position = [udim(0.0, 7), udim(0.0, 7)];
    hand.size = [udim(0.0, 9), udim(0.0, 9)];
    object(&mut arena, dial_id, ClassId::Frame, hand);

    let layout = resolve_gui_layout(&arena, root, (1920, 1080), (0.0, 0.0, 0.0, 0.0));
    let hand = layout
        .iter()
        .find(|rect| rect.rotation_degrees == 30.0 && rect.w == 9.0)
        .expect("the rotated child is laid out");
    assert_ne!(hand.x, hand.x.round());
}

#[test]
fn rotated_element_unsnapped() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    // Two strokes of one curve, placed at fractional points: the turned one
    // must stay where it was put to meet its neighbour; the level one snaps.
    for degrees in [12.0, 0.0] {
        let mut stroke = GuiObjectComponent::new(GuiObjectKind::Frame);
        stroke.position = [udim(10.3 / 1920.0, 0), udim(5.6 / 1080.0, 0)];
        stroke.size = [udim(0.0, 20), udim(0.0, 2)];
        stroke.rotation_degrees = degrees;
        object(&mut arena, root, ClassId::Frame, stroke);
    }

    let layout = resolve_gui_layout(&arena, root, (1920, 1080), (0.0, 0.0, 0.0, 0.0));
    let turned = layout
        .iter()
        .find(|rect| rect.rotation_degrees == 12.0)
        .unwrap();
    assert!(
        (turned.x - 10.3).abs() < 1e-4 && (turned.y - 5.6).abs() < 1e-4,
        "{turned:?}"
    );
    let level = layout
        .iter()
        .find(|rect| rect.rotation_degrees == 0.0)
        .unwrap();
    assert_eq!([level.x, level.y], [10.0, 6.0]);
}

#[test]
fn snapping_neighbours_flush() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut left = GuiObjectComponent::new(GuiObjectKind::Frame);
    left.position = [udim(0.0, 0), udim(0.0, 0)];
    left.size = [udim(0.5, 0), udim(0.0, 10)];
    object(&mut arena, root, ClassId::Frame, left);
    let mut right = GuiObjectComponent::new(GuiObjectKind::Frame);
    right.position = [udim(0.5, 0), udim(0.0, 0)];
    right.size = [udim(0.5, 0), udim(0.0, 10)];
    object(&mut arena, root, ClassId::Frame, right);

    let layout = resolve_gui_layout(&arena, root, (1921, 1080), (0.0, 0.0, 0.0, 0.0));
    let first = layout[0].rect();
    let second = layout[1].rect();
    assert_eq!([first.x, first.w], [0.0, 961.0]);
    assert_eq!([second.x, second.w], [961.0, 960.0]);
    assert_eq!(first.x + first.w, second.x);
    assert_eq!(second.x + second.w, 1921.0);
}

#[test]
fn applies_offsets_and_gui_inset() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.position = [udim(0.0, 10), udim(0.0, 10)];
    label.size = [udim(0.0, 120), udim(0.0, 30)];
    object(&mut arena, root, ClassId::TextLabel, label);

    let layout = resolve_gui_layout(&arena, root, (800, 600), (5.0, 20.0, 7.0, 8.0));
    assert_eq!(
        layout[0].rect(),
        GuiClipRect {
            x: 15.0,
            y: 30.0,
            w: 120.0,
            h: 30.0
        }
    );
}

#[test]
fn automatic_size_fits_list_descendants_and_padding() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut parent = GuiObjectComponent::new(GuiObjectKind::Frame);
    parent.size = [udim(0.0, 10), udim(0.0, 10)];
    parent.automatic_size = 3;
    let parent = object(&mut arena, root, ClassId::Frame, parent);

    let mut list = GuiLayoutComponent::new(GuiLayoutKind::Layout);
    list.flow = crate::gui::Flow::Column;
    list.gap = udim(0.0, 3);
    arena.add_gui_component(parent, list);

    let mut padding = GuiLayoutComponent::new(GuiLayoutKind::Padding);
    padding.padding_left = udim(0.0, 2);
    padding.padding_right = udim(0.0, 2);
    padding.padding_top = udim(0.0, 2);
    padding.padding_bottom = udim(0.0, 2);
    arena.add_gui_component(parent, padding);

    for size in [[20, 5], [30, 7]] {
        let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
        child.size = [udim(0.0, size[0]), udim(0.0, size[1])];
        object(&mut arena, parent, ClassId::Frame, child);
    }

    let layout = resolve_gui_layout(&arena, root, (100, 100), (0.0, 0.0, 0.0, 0.0));
    let parent = layout
        .iter()
        .find(|layout| layout.instance_id == parent)
        .unwrap();
    assert_eq!([parent.w, parent.h], [34.0, 19.0]);
}

#[test]
fn automatic_size_converges_and_skips_free_children() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);

    let mut outer = GuiObjectComponent::new(GuiObjectKind::Frame);
    outer.automatic_size = 3;
    outer.size = [udim(0.0, 0), udim(0.0, 0)];
    let outer = object(&mut arena, root, ClassId::Frame, outer);

    let mut middle = GuiObjectComponent::new(GuiObjectKind::Frame);
    middle.automatic_size = 3;
    middle.size = [udim(0.0, 0), udim(0.0, 0)];
    let middle = object(&mut arena, outer, ClassId::Frame, middle);

    let mut inner = GuiObjectComponent::new(GuiObjectKind::Frame);
    inner.size = [udim(0.0, 40), udim(0.0, 24)];
    object(&mut arena, middle, ClassId::Frame, inner);

    let mut marker = GuiObjectComponent::new(GuiObjectKind::Frame);
    marker.layout = LayoutMode::Free;
    marker.position = [udim(0.0, 200), udim(0.0, 200)];
    marker.size = [udim(0.0, 10), udim(0.0, 10)];
    object(&mut arena, middle, ClassId::Frame, marker);

    let layout = resolve_gui_layout(&arena, root, (400, 400), (0.0, 0.0, 0.0, 0.0));
    let rect = |id| {
        layout
            .iter()
            .find(|layout| layout.instance_id == id)
            .map(|layout| [layout.w, layout.h])
            .expect("laid out")
    };
    assert_eq!(rect(middle), [40.0, 24.0]);
    assert_eq!(
        rect(outer),
        [40.0, 24.0],
        "the outer box takes the size the inner one only learned on a later pass"
    );
}

#[test]
fn nested_anchor_uses_parent_rect() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut parent = GuiObjectComponent::new(GuiObjectKind::Frame);
    parent.position = [udim(0.0, 100), udim(0.0, 50)];
    parent.size = [udim(0.0, 400), udim(0.0, 200)];
    parent.border_size_pixel = 20;
    let parent_id = object(&mut arena, root, ClassId::Frame, parent);
    let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
    child.position = [udim(0.5, 0), udim(0.5, 0)];
    child.size = [udim(0.0, 100), udim(0.0, 40)];
    child.anchor_point = [0.5, 0.5];
    object(&mut arena, parent_id, ClassId::Frame, child);

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        layout[1].rect(),
        GuiClipRect {
            x: 250.0,
            y: 130.0,
            w: 100.0,
            h: 40.0
        }
    );
}

#[test]
fn z_index_sort_stable() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut high = GuiObjectComponent::new(GuiObjectKind::Frame);
    high.z_index = 8;
    let high_id = object(&mut arena, root, ClassId::Frame, high);
    let mut low = GuiObjectComponent::new(GuiObjectKind::Frame);
    low.z_index = 2;
    let low_id = object(&mut arena, root, ClassId::Frame, low);
    let mut high_child = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    high_child.z_index = 8;
    let high_child_id = object(&mut arena, high_id, ClassId::TextLabel, high_child);

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let ids: Vec<_> = layout.iter().map(|rect| rect.instance_id).collect();
    assert_eq!(ids, vec![low_id, high_id, high_child_id]);
}

#[test]
fn child_draws_over_parent_regardless_of_z_index() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.z_index = 30;
    let card_id = object(&mut arena, root, ClassId::Frame, card);
    let mut content = GuiObjectComponent::new(GuiObjectKind::Frame);
    content.z_index = 1;
    let content_id = object(&mut arena, card_id, ClassId::Frame, content);
    let mut behind = GuiObjectComponent::new(GuiObjectKind::Frame);
    behind.z_index = 20;
    let behind_id = object(&mut arena, root, ClassId::Frame, behind);

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let ids: Vec<_> = layout.iter().map(|rect| rect.instance_id).collect();
    assert_eq!(
        ids,
        vec![behind_id, card_id, content_id],
        "siblings order by ZIndex; a child follows its own parent"
    );
}

#[test]
fn global_z_index_orders_across_branches() {
    let mut arena = InstanceArena::new();
    let layer = GuiLayerComponent {
        z_index_behavior: 0,
        ..GuiLayerComponent::default()
    };
    let root = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(layer),
    );
    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.z_index = 30;
    let card_id = object(&mut arena, root, ClassId::Frame, card);
    let mut content = GuiObjectComponent::new(GuiObjectKind::Frame);
    content.z_index = 1;
    let content_id = object(&mut arena, card_id, ClassId::Frame, content);
    let mut equal = GuiObjectComponent::new(GuiObjectKind::Frame);
    equal.z_index = 30;
    let equal_id = object(&mut arena, card_id, ClassId::Frame, equal);
    let mut behind = GuiObjectComponent::new(GuiObjectKind::Frame);
    behind.z_index = 20;
    let behind_id = object(&mut arena, root, ClassId::Frame, behind);

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let ids: Vec<_> = layout.iter().map(|rect| rect.instance_id).collect();
    assert_eq!(ids, vec![content_id, behind_id, card_id, equal_id]);
}

#[test]
fn text_queue_follows_general_queue_per_z() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let text = object(
        &mut arena,
        root,
        ClassId::TextLabel,
        GuiObjectComponent::new(GuiObjectKind::TextLabel),
    );
    let frame = object(
        &mut arena,
        root,
        ClassId::Frame,
        GuiObjectComponent::new(GuiObjectKind::Frame),
    );
    let button = object(
        &mut arena,
        root,
        ClassId::TextButton,
        GuiObjectComponent::new(GuiObjectKind::TextButton),
    );
    let layout = resolve_gui_layout(&arena, root, (100, 100), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        layout
            .iter()
            .map(|rect| rect.instance_id)
            .collect::<Vec<_>>(),
        vec![frame, button, text]
    );
}

#[test]
fn parent_rotation_accumulates() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut parent = GuiObjectComponent::new(GuiObjectKind::Frame);
    parent.position = [udim(0.0, 100), udim(0.0, 100)];
    parent.size = [udim(0.0, 100), udim(0.0, 100)];
    parent.rotation_degrees = 90.0;
    let parent_id = object(&mut arena, root, ClassId::Frame, parent);
    let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
    child.size = [udim(0.0, 20), udim(0.0, 10)];
    child.rotation_degrees = 15.0;
    let child_id = object(&mut arena, parent_id, ClassId::Frame, child);

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let child = layout
        .iter()
        .find(|layout| layout.instance_id == child_id)
        .unwrap();
    assert!((child.x - 185.0).abs() < 0.001);
    assert!((child.y - 105.0).abs() < 0.001);
    assert_eq!(child.rotation_degrees, 105.0);
}

#[test]
fn parent_rotation_before_child_anchor() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut parent = GuiObjectComponent::new(GuiObjectKind::Frame);
    parent.size = [udim(0.0, 100), udim(0.0, 100)];
    parent.rotation_degrees = 90.0;
    let parent = object(&mut arena, root, ClassId::Frame, parent);
    let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
    child.position = [udim(0.0, 10), udim(0.0, 0)];
    child.size = [udim(0.0, 20), udim(0.0, 10)];
    child.anchor_point = [0.5, 0.5];
    let child = object(&mut arena, parent, ClassId::Frame, child);

    let layout = resolve_gui_layout(&arena, root, (200, 200), (0.0, 0.0, 0.0, 0.0));
    let child = layout
        .iter()
        .find(|rect| rect.instance_id == child)
        .unwrap();
    assert!((child.x - 75.0).abs() < 1e-4);
    assert!((child.y - 10.0).abs() < 1e-4);
    assert_eq!([child.w, child.h], [20.0, 10.0]);
    assert_eq!(child.rotation_degrees, 90.0);
}

#[test]
fn propagates_visibility_and_intersects_ancestor_clips() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut outer = GuiObjectComponent::new(GuiObjectKind::Frame);
    outer.position = [udim(0.0, 10), udim(0.0, 20)];
    outer.size = [udim(0.0, 100), udim(0.0, 80)];
    outer.clips_descendants = true;
    outer.visible = false;
    let outer_id = object(&mut arena, root, ClassId::Frame, outer);
    let mut inner = GuiObjectComponent::new(GuiObjectKind::Frame);
    inner.position = [udim(0.0, 50), udim(0.0, 40)];
    inner.size = [udim(0.0, 100), udim(0.0, 100)];
    inner.clips_descendants = true;
    let inner_id = object(&mut arena, outer_id, ClassId::Frame, inner);
    let child_id = object(
        &mut arena,
        inner_id,
        ClassId::TextLabel,
        GuiObjectComponent::new(GuiObjectKind::TextLabel),
    );

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let child = layout
        .iter()
        .find(|rect| rect.instance_id == child_id)
        .unwrap();
    assert!(!child.visible);
    assert_eq!(
        child.clip.rect,
        Some(GuiClipRect {
            x: 60.0,
            y: 60.0,
            w: 50.0,
            h: 40.0
        })
    );
}

#[test]
fn clips_preserved_under_rotation_and_nesting() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut outer = GuiObjectComponent::new(GuiObjectKind::Frame);
    outer.position = [udim(0.0, 100), udim(0.0, 100)];
    outer.size = [udim(0.0, 200), udim(0.0, 100)];
    outer.clips_descendants = true;
    outer.corner_radius = 20.0;
    let outer_id = object(&mut arena, root, ClassId::Frame, outer);

    let mut turned = GuiObjectComponent::new(GuiObjectKind::Frame);
    turned.size = [udim(0.0, 100), udim(0.0, 40)];
    turned.rotation_degrees = 45.0;
    let turned_id = object(&mut arena, outer_id, ClassId::Frame, turned);

    let mut square = GuiObjectComponent::new(GuiObjectKind::Frame);
    square.position = [udim(0.0, 10), udim(0.0, 10)];
    square.size = [udim(0.0, 100), udim(0.0, 50)];
    square.clips_descendants = true;
    let square_id = object(&mut arena, outer_id, ClassId::Frame, square);
    let leaf_id = object(
        &mut arena,
        square_id,
        ClassId::Frame,
        GuiObjectComponent::new(GuiObjectKind::Frame),
    );

    let mut spinner = GuiObjectComponent::new(GuiObjectKind::Frame);
    spinner.position = [udim(0.0, 400), udim(0.0, 300)];
    spinner.size = [udim(0.0, 100), udim(0.0, 100)];
    spinner.rotation_degrees = 90.0;
    spinner.clips_descendants = true;
    let spinner_id = object(&mut arena, root, ClassId::Frame, spinner);
    let spun_id = object(
        &mut arena,
        spinner_id,
        ClassId::Frame,
        GuiObjectComponent::new(GuiObjectKind::Frame),
    );

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let find = |id| layout.iter().find(|rect| rect.instance_id == id).unwrap();
    let outer_rect = GuiClipRect {
        x: 100.0,
        y: 100.0,
        w: 200.0,
        h: 100.0,
    };

    let turned = find(turned_id);
    assert_eq!(turned.rotation_degrees, 45.0);
    assert_eq!(
        turned.clip.rect,
        Some(outer_rect),
        "the scissor does not turn with the child"
    );
    let mask = turned.clip.mask.expect("the rounded clipper is a mask");
    assert_eq!(
        (mask.rect, mask.radii, mask.rotation),
        (outer_rect, [20.0; 4], None)
    );
    assert!(
        !turned.clip.contains([101.0, 101.0]),
        "the clipped corner is outside"
    );
    assert!(turned.clip.contains([200.0, 150.0]));
    assert!(!turned.clip.contains([99.0, 150.0]));

    let leaf = find(leaf_id);
    assert_eq!(
        leaf.clip.rect,
        Some(GuiClipRect {
            x: 110.0,
            y: 110.0,
            w: 100.0,
            h: 50.0
        }),
        "the square clipper intersects the scissor"
    );
    assert_eq!(
        leaf.clip.mask,
        Some(mask),
        "and keeps the rounded ancestor's corners"
    );

    let spun = find(spun_id);
    assert_eq!(spun.rotation_degrees, 90.0);
    assert_eq!(spun.clip.rect, None, "a turned clipper cannot be a scissor");
    let mask = spun.clip.mask.expect("so it is a mask");
    assert_eq!(mask.rotation, Some((90.0, [450.0, 350.0])));
    assert!(spun.clip.contains([401.0, 301.0]));
    assert!(!spun.clip.contains([399.0, 350.0]));

    let mut wide = GuiObjectComponent::new(GuiObjectKind::Frame);
    wide.position = [udim(0.0, 500), udim(0.0, 100)];
    wide.size = [udim(0.0, 200), udim(0.0, 20)];
    wide.rotation_degrees = 90.0;
    wide.clips_descendants = true;
    let wide_id = object(&mut arena, root, ClassId::Frame, wide);
    let tall_id = object(
        &mut arena,
        wide_id,
        ClassId::Frame,
        GuiObjectComponent::new(GuiObjectKind::Frame),
    );
    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let tall = layout
        .iter()
        .find(|rect| rect.instance_id == tall_id)
        .unwrap();
    assert!(tall.clip.contains([600.0, 20.0]));
    assert!(tall.clip.contains([600.0, 200.0]));
    assert!(
        !tall.clip.contains([520.0, 110.0]),
        "where the unturned rectangle was"
    );
    assert!(!tall.clip.contains([615.0, 110.0]));
}

#[test]
fn rotated_clip_intersection() {
    let outer = GuiClip::default().intersect(
        GuiClipRect {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 100.0,
        },
        [0.0; 4],
        Some((30.0, [100.0, 50.0])),
    );
    let inner_rect = GuiClipRect {
        x: 150.0,
        y: 40.0,
        w: 100.0,
        h: 100.0,
    };
    let same = outer.intersect(inner_rect, [0.0; 4], Some((30.0, [200.0, 90.0])));
    let mask = same.mask.unwrap();
    assert_eq!(
        mask.rotation,
        Some((30.0, [100.0, 50.0])),
        "kept in the outer's frame"
    );
    assert!(
        mask.rect.w < 100.0 && mask.rect.h < 100.0,
        "and cut down: {:?}",
        mask.rect
    );
    let differently = outer.intersect(inner_rect, [0.0; 4], Some((60.0, [200.0, 90.0])));
    assert_eq!(
        differently.mask.unwrap().rotation,
        Some((60.0, [200.0, 90.0]))
    );
}

#[test]
fn scroll_offset_clamped() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);

    let mut scroll = GuiObjectComponent::new(GuiObjectKind::ScrollingFrame);
    scroll.position = [udim(0.0, 0), udim(0.0, 0)];
    scroll.size = [udim(0.0, 100), udim(0.0, 100)];
    let scrolling = scroll.scrolling.as_mut().unwrap();
    scrolling.canvas_size = [udim(0.0, 100), udim(0.0, 200)];
    scrolling.canvas_position = [0.0, 500.0];
    let scroll_id = object(&mut arena, root, ClassId::ScrollingFrame, scroll);

    let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
    child.position = [udim(0.0, 0), udim(0.0, 0)];
    child.size = [udim(0.0, 100), udim(0.0, 20)];
    let child_id = object(&mut arena, scroll_id, ClassId::Frame, child);

    let layout = resolve_gui_layout(&arena, root, (1920, 1080), (0.0, 0.0, 0.0, 0.0));
    let child = layout
        .iter()
        .find(|rect| rect.instance_id == child_id)
        .unwrap();
    assert_eq!(child.y, -100.0);
}

#[test]
fn disabled_or_invalid_roots_produce_no_layout() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let InstanceComponent::GuiLayer(layer) = &mut arena.get_mut(root).unwrap().component else {
        unreachable!()
    };
    layer.enabled = false;
    object(
        &mut arena,
        root,
        ClassId::Frame,
        GuiObjectComponent::default(),
    );
    let invalid = arena.allocate(ClassId::Folder, "Folder", InstanceComponent::None);

    let disabled = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(disabled.len(), 1);
    assert!(!disabled[0].visible);
    assert!(resolve_gui_layout(&arena, invalid, (800, 600), (0.0, 0.0, 0.0, 0.0)).is_empty());
    assert!(resolve_gui_layout(&arena, u64::MAX, (800, 600), (0.0, 0.0, 0.0, 0.0)).is_empty());
}

#[test]
fn child_layout_inherits_parent_rotation() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut parent = GuiObjectComponent::new(GuiObjectKind::Frame);
    parent.size = [udim(0.0, 100), udim(0.0, 100)];
    parent.rotation_degrees = 90.0;
    let parent = object(&mut arena, root, ClassId::Frame, parent);
    arena.add_gui_component(parent, GuiLayoutComponent::new(GuiLayoutKind::Layout));
    let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
    child.size = [udim(0.0, 20), udim(0.0, 10)];
    let child = object(&mut arena, parent, ClassId::Frame, child);

    let layout = resolve_gui_layout(&arena, root, (200, 200), (0.0, 0.0, 0.0, 0.0));
    let child = layout
        .iter()
        .find(|rect| rect.instance_id == child)
        .unwrap();
    let centre = [child.x + child.w * 0.5, child.y + child.h * 0.5];
    assert!((centre[0] - 95.0).abs() < 1e-3, "{centre:?}");
    assert!((centre[1] - 10.0).abs() < 1e-3, "{centre:?}");
}

#[test]
fn skewed_clipper_clips_sheared_box() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut slant = GuiObjectComponent::new(GuiObjectKind::Frame);
    slant.position = [udim(0.0, 100), udim(0.0, 100)];
    slant.size = [udim(0.0, 100), udim(0.0, 40)];
    slant.skew = [1.0, 0.0];
    slant.clips_descendants = true;
    let slant_id = object(&mut arena, root, ClassId::Frame, slant);
    let mut fill = GuiObjectComponent::new(GuiObjectKind::Frame);
    fill.size = [udim(1.0, 0), udim(1.0, 0)];
    let fill_id = object(&mut arena, slant_id, ClassId::Frame, fill);

    let layout = resolve_gui_layout(&arena, root, (800, 600), (0.0, 0.0, 0.0, 0.0));
    let fill = layout
        .iter()
        .find(|rect| rect.instance_id == fill_id)
        .unwrap();
    assert_eq!(
        fill.transform.map(|moved| moved.apply([100.0, 100.0])),
        Some([120.0, 100.0]),
        "the child is sheared about its parent's centre"
    );
    assert_eq!(
        fill.clip.rect,
        Some(GuiClipRect {
            x: 80.0,
            y: 100.0,
            w: 140.0,
            h: 40.0
        }),
        "the scissor bounds the sheared box"
    );
    assert!(
        fill.clip.contains([215.0, 102.0]),
        "past the laid-out top right"
    );
    assert!(
        !fill.clip.contains([105.0, 102.0]),
        "left of the sheared top edge"
    );
    assert!(
        fill.clip.contains([85.0, 138.0]),
        "past the laid-out bottom left"
    );
}

fn rect_of(arena: &InstanceArena, root: InstanceId, id: InstanceId) -> GuiClipRect {
    resolve_gui_layout(arena, root, (400, 300), (0.0, 0.0, 0.0, 0.0))
        .iter()
        .find(|layout| layout.instance_id == id)
        .expect("laid out")
        .rect()
}

#[test]
fn scaled_auto_size_keeps_anchor() {
    for (anchor, at) in [
        ([0.0, 0.0], [200.0, 150.0]),
        ([0.5, 0.5], [100.0, 110.0]),
        ([1.0, 1.0], [0.0, 70.0]),
    ] {
        let mut arena = InstanceArena::new();
        let root = screen(&mut arena);
        let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
        card.automatic_size = 3;
        card.anchor_point = anchor;
        card.position = [udim(0.5, 0), udim(0.5, 0)];
        let card = object(&mut arena, root, ClassId::Frame, card);
        let mut scale = GuiLayoutComponent::new(GuiLayoutKind::Scale);
        scale.scale = 2.0;
        arena.add_gui_component(card, scale);
        let mut child = GuiObjectComponent::new(GuiObjectKind::Frame);
        child.size = [udim(0.0, 100), udim(0.0, 40)];
        object(&mut arena, card, ClassId::Frame, child);
        let expected = GuiClipRect {
            x: at[0],
            y: at[1],
            w: 200.0,
            h: 80.0,
        };
        assert_eq!(rect_of(&arena, root, card), expected, "anchor {anchor:?}");
    }
}

#[test]
fn auto_stack_ignores_dependent_children() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.automatic_size = 2;
    card.size = [udim(0.0, 200), udim(0.0, 0)];
    let card = object(&mut arena, root, ClassId::Frame, card);
    let mut stack = GuiLayoutComponent::new(GuiLayoutKind::Layout);
    stack.flow = crate::gui::Flow::Column;
    arena.add_gui_component(card, stack);
    let mut padding = GuiLayoutComponent::new(GuiLayoutKind::Padding);
    padding.padding_top = udim(0.0, 8);
    padding.padding_bottom = udim(0.0, 8);
    arena.add_gui_component(card, padding);
    let mut row = GuiObjectComponent::new(GuiObjectKind::Frame);
    row.size = [udim(1.0, 0), udim(0.0, 30)];
    object(&mut arena, card, ClassId::Frame, row);
    let mut half = GuiObjectComponent::new(GuiObjectKind::Frame);
    half.size = [udim(1.0, 0), udim(0.5, 0)];
    let half = object(&mut arena, card, ClassId::Frame, half);
    assert_eq!(rect_of(&arena, root, card).h, 46.0, "30, padded 8 a side");
    assert_eq!(rect_of(&arena, root, half).h, 15.0);
}

#[test]
fn auto_size_shrinks_past_filling_child() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.automatic_size = 2;
    card.size = [udim(0.0, 200), udim(0.0, 0)];
    let card = object(&mut arena, root, ClassId::Frame, card);
    let mut backdrop = GuiObjectComponent::new(GuiObjectKind::Frame);
    backdrop.size = [udim(1.0, 0), udim(1.0, 0)];
    object(&mut arena, card, ClassId::Frame, backdrop);
    let mut content = GuiObjectComponent::new(GuiObjectKind::Frame);
    content.size = [udim(0.0, 100), udim(0.0, 60)];
    let content = object(&mut arena, card, ClassId::Frame, content);
    assert_eq!(rect_of(&arena, root, card).h, 60.0);
    arena.edit_gui(content, |gui| {
        gui.size = [udim(0.0, 100), udim(0.0, 30)];
    });
    assert_eq!(rect_of(&arena, root, card).h, 30.0);
}

#[test]
fn aspect_ratio_keeps_anchor() {
    for (anchor, position, at) in [
        ([0.0, 0.0], [0.0, 0.0], [0.0, 0.0]),
        ([0.5, 0.5], [0.5, 0.5], [150.0, 100.0]),
        ([1.0, 1.0], [1.0, 1.0], [300.0, 200.0]),
    ] {
        let mut arena = InstanceArena::new();
        let root = screen(&mut arena);
        let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
        card.anchor_point = anchor;
        card.position = [udim(position[0], 0), udim(position[1], 0)];
        card.size = [udim(0.0, 200), udim(0.0, 100)];
        let card = object(&mut arena, root, ClassId::Frame, card);
        let mut aspect = GuiLayoutComponent::new(GuiLayoutKind::AspectRatioConstraint);
        aspect.aspect_ratio = 1.0;
        arena.add_gui_component(card, aspect);
        let expected = GuiClipRect {
            x: at[0],
            y: at[1],
            w: 100.0,
            h: 100.0,
        };
        assert_eq!(rect_of(&arena, root, card), expected, "anchor {anchor:?}");
    }
}

fn column_with(
    arena: &mut InstanceArena,
    root: InstanceId,
    padding: i32,
    child: GuiObjectComponent,
) -> (InstanceId, InstanceId) {
    let mut card = GuiObjectComponent::new(GuiObjectKind::Frame);
    card.automatic_size = 2;
    card.size = [udim(0.0, 200 + 2 * padding), udim(0.0, 0)];
    let card = object(arena, root, ClassId::Frame, card);
    let mut stack = GuiLayoutComponent::new(GuiLayoutKind::Layout);
    stack.flow = crate::gui::Flow::Column;
    arena.add_gui_component(card, stack);
    let mut pad = GuiLayoutComponent::new(GuiLayoutKind::Padding);
    pad.padding_left = udim(0.0, padding);
    pad.padding_right = udim(0.0, padding);
    pad.padding_top = udim(0.0, padding);
    pad.padding_bottom = udim(0.0, padding);
    arena.add_gui_component(card, pad);
    let mut row = GuiObjectComponent::new(GuiObjectKind::Frame);
    row.size = [udim(1.0, 0), udim(0.0, 30)];
    object(arena, card, ClassId::Frame, row);
    let child = object(arena, card, ClassId::Frame, child);
    (card, child)
}

#[test]
fn auto_size_ignores_dependent_aspect_child() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let mut square = GuiObjectComponent::new(GuiObjectKind::Frame);
    square.size = [udim(0.0, 40), udim(1.0, 0)];
    let (card, square) = column_with(&mut arena, root, 0, square);
    let mut aspect = GuiLayoutComponent::new(GuiLayoutKind::AspectRatioConstraint);
    aspect.aspect_ratio = 1.0;
    arena.add_gui_component(square, aspect);
    assert_eq!(rect_of(&arena, root, card).h, 30.0);
}

#[test]
fn auto_size_counts_aspect_child_width() {
    let mut arena = InstanceArena::new();
    let root = screen(&mut arena);
    let banner = GuiObjectComponent::new(GuiObjectKind::Frame);
    let (card, banner) = column_with(&mut arena, root, 10, banner);
    let mut aspect = GuiLayoutComponent::new(GuiLayoutKind::AspectRatioConstraint);
    aspect.aspect_ratio = 2.0;
    aspect.aspect_type = 1;
    aspect.dominant_axis = 0;
    arena.add_gui_component(banner, aspect);
    assert_eq!(rect_of(&arena, root, card).h, 150.0, "10 + 30 + 100 + 10");
    arena.edit_gui(card, |gui| gui.size = [udim(0.0, 120), udim(0.0, 0)]);
    assert_eq!(rect_of(&arena, root, card).h, 100.0, "10 + 30 + 50 + 10");
}
