use crate::gui::{
    GuiLayerComponent, GuiLayoutComponent, GuiLayoutKind, GuiLayoutRect, GuiLayoutStats,
    GuiObjectComponent, GuiObjectKind, resolve_gui_layout, resolve_gui_layout_rect, screen_canvas,
};
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::reflection::UDimValue;

const VIEWPORT: (u32, u32) = (1280, 720);
const INSET: (f32, f32, f32, f32) = (0.0, 0.0, 0.0, 0.0);

fn screen_of(arena: &mut InstanceArena, rows: usize) -> (InstanceId, Vec<InstanceId>) {
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "Screen",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    let mut ids = Vec::new();
    for row in 0..rows {
        let mut component = GuiObjectComponent::new(GuiObjectKind::Frame);
        component.position = [
            UDimValue {
                scale: 0.0,
                offset: 0,
            },
            UDimValue {
                scale: 0.0,
                offset: row as i32 * 32,
            },
        ];
        component.size = [
            UDimValue {
                scale: 1.0,
                offset: 0,
            },
            UDimValue {
                scale: 0.0,
                offset: 32,
            },
        ];
        let id = arena.allocate(
            ClassId::Frame,
            "Row",
            InstanceComponent::GuiObject(component),
        );
        arena.set_parent(id, Some(screen)).unwrap();
        ids.push(id);
    }
    (screen, ids)
}

fn work(body: impl FnOnce()) -> GuiLayoutStats {
    let before = GuiLayoutStats::peek();
    body();
    GuiLayoutStats::peek().since(before)
}

#[test]
fn incremental_text_layout_matches_rebuild_and_preserves_snapshots() {
    let mut arena = InstanceArena::new();
    let (screen, _) = screen_of(&mut arena, 0);
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.text.as_mut().unwrap().text = "old".into();
    label.text.as_mut().unwrap().text_scaled = true;
    label.text.as_mut().unwrap().rich_text = true;
    let id = arena.allocate(
        ClassId::TextLabel,
        "Counter",
        InstanceComponent::GuiObject(label),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    let canvas = screen_canvas(&arena, screen, VIEWPORT, INSET).unwrap().0;
    let held = super::super::resolve_gui_layout_shared(&arena, screen, canvas, true);
    resolve_gui_layout(&arena, screen, (640, 360), INSET);
    let revision = arena.class_revision(crate::instance::ComponentClass::Gui);
    arena
        .edit_gui(id, |gui| {
            gui.text.as_mut().unwrap().text = "<b>1234567890</b>".into()
        })
        .unwrap();
    assert!(arena.class_revision(crate::instance::ComponentClass::Gui) > revision);
    assert_eq!(held[0].component.text.as_ref().unwrap().text, "old");
    let mut cached_views = Vec::new();
    for viewport in [VIEWPORT, (640, 360)] {
        let mut cached = Vec::new();
        let stats = work(|| {
            cached = resolve_gui_layout(&arena, screen, viewport, INSET);
        });
        assert_eq!(stats.passes, 0, "fixed text must keep geometry cached");
        cached_views.push((viewport, cached));
    }
    for (viewport, cached) in cached_views {
        arena.get_mut(id).unwrap();
        assert_eq!(cached, resolve_gui_layout(&arena, screen, viewport, INSET));
    }
    arena.edit_gui(id, |gui| gui.automatic_size = 1).unwrap();
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    arena
        .edit_gui(id, |gui| {
            gui.text.as_mut().unwrap().text = "longer content requires measurement".into()
        })
        .unwrap();
    assert!(
        work(|| {
            resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
        })
        .passes
            > 0
    );
}

#[test]
fn unchanged_screen_resolve_uses_cache() {
    let mut arena = InstanceArena::new();
    let (screen, _) = screen_of(&mut arena, 40);

    let first = work(|| {
        resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    });
    assert_eq!(first.passes, 1);
    assert_eq!(first.rects, 40);

    let second = work(|| {
        resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    });
    assert_eq!(second.requests, 1, "it was still asked for");
    assert_eq!(second.passes, 0, "and answered out of the memo");
}

#[test]
fn non_gui_changes_preserve_layout_cache() {
    let mut arena = InstanceArena::new();
    let (screen, rows) = screen_of(&mut arena, 40);
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);

    let model = arena.allocate(
        ClassId::Object,
        "Zombie",
        InstanceComponent::Object(Default::default()),
    );
    let folder = arena.allocate(ClassId::Folder, "Zombies", InstanceComponent::None);
    arena.set_parent(model, Some(folder)).unwrap();
    arena.destroy(model).unwrap();
    let unrelated = work(|| {
        resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    });
    assert_eq!(unrelated.passes, 0, "laid out once, kept");

    let modifier = arena.allocate(ClassId::Folder, "Padding", InstanceComponent::None);
    arena.set_parent(modifier, Some(rows[3])).unwrap();
    let added = work(|| {
        resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    });
    assert_eq!(added.passes, 1);
    arena.destroy(rows[0]).unwrap();
    let removed = work(|| {
        let layout = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
        assert_eq!(layout.len(), 39);
    });
    assert_eq!(removed.passes, 1);
}

#[test]
fn hud_changes_preserve_other_layer_layouts() {
    let mut arena = InstanceArena::new();
    let (hud, _) = screen_of(&mut arena, 4);
    let (panel, _) = screen_of(&mut arena, 40);
    resolve_gui_layout(&arena, hud, VIEWPORT, INSET);
    resolve_gui_layout(&arena, panel, VIEWPORT, INSET);

    let marker = arena.allocate(
        ClassId::Frame,
        "Marker",
        InstanceComponent::GuiObject(GuiObjectComponent::new(GuiObjectKind::Frame)),
    );
    arena.set_parent(marker, Some(hud)).unwrap();
    let shown = work(|| {
        resolve_gui_layout(&arena, panel, VIEWPORT, INSET);
        assert_eq!(resolve_gui_layout(&arena, hud, VIEWPORT, INSET).len(), 5);
    });
    assert_eq!(shown.passes, 1, "the HUD again, the panel kept");
    arena.destroy(marker).unwrap();
    let gone = work(|| {
        resolve_gui_layout(&arena, panel, VIEWPORT, INSET);
        assert_eq!(resolve_gui_layout(&arena, hud, VIEWPORT, INSET).len(), 4);
    });
    assert_eq!(gone.passes, 1);

    let holder = arena.allocate(ClassId::Folder, "UI", InstanceComponent::None);
    arena.set_parent(hud, Some(holder)).unwrap();
    let moved = work(|| {
        resolve_gui_layout(&arena, panel, VIEWPORT, INSET);
    });
    assert_eq!(moved.passes, 1);
}

#[test]
fn rect_reads_share_one_layout_pass() {
    let mut arena = InstanceArena::new();
    let (screen, rows) = screen_of(&mut arena, 40);
    let (canvas, enabled) = screen_canvas(&arena, screen, VIEWPORT, INSET).unwrap();

    let stats = work(|| {
        for (index, id) in rows.iter().enumerate() {
            let rect = resolve_gui_layout_rect(&arena, screen, canvas, enabled, *id)
                .expect("every row is in the layout");
            assert_eq!(rect.y, index as f32 * 32.0);
        }
    });
    assert_eq!(stats.requests, 40);
    assert_eq!(stats.passes, 1, "forty reads, one walk");
}

#[test]
fn paint_edits_keep_geometry_reads_cached_and_draw_fresh() {
    let mut arena = InstanceArena::new();
    let (screen, rows) = screen_of(&mut arena, 40);
    let (canvas, enabled) = screen_canvas(&arena, screen, VIEWPORT, INSET).unwrap();
    let stroke = (rows[0], GuiLayoutKind::Stroke);
    arena.add_gui_component(rows[0], GuiLayoutComponent::new(GuiLayoutKind::Stroke));
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    for frame in 1..=10 {
        let level = frame as f32 / 10.0;
        arena
            .edit_gui(rows[1], |gui| gui.background_transparency = level)
            .unwrap();
        arena
            .edit_gui_component(stroke.0, stroke.1, |layout| {
                layout.stroke_color = [level, 0.0, 0.0]
            })
            .unwrap();
        let reads = work(|| {
            for (index, id) in rows.iter().enumerate() {
                let rect = resolve_gui_layout_rect(&arena, screen, canvas, enabled, *id).unwrap();
                assert_eq!(rect.y, index as f32 * 32.0);
            }
        });
        assert_eq!(
            reads.passes, 0,
            "frame {frame}: geometry reads lay nothing out"
        );
    }
    let mut drawn = Vec::new();
    let draw = work(|| drawn = resolve_gui_layout(&arena, screen, VIEWPORT, INSET));
    assert_eq!(draw.passes, 1);
    assert_eq!(
        drawn,
        resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
    );
    let painted = drawn
        .iter()
        .find(|rect| rect.instance_id == rows[1])
        .unwrap();
    assert_eq!(painted.component.background_transparency, 1.0);
    let stroked = drawn
        .iter()
        .find(|rect| rect.instance_id == rows[0])
        .unwrap();
    assert_eq!(stroked.component.border_color, [1.0, 0.0, 0.0]);
    arena
        .edit_gui(rows[0], |gui| gui.position[1].offset = 5)
        .unwrap();
    let moved = work(|| {
        let rect = resolve_gui_layout_rect(&arena, screen, canvas, enabled, rows[0]).unwrap();
        assert_eq!(rect.y, 5.0);
    });
    assert_eq!(moved.passes, 1);
}

#[test]
fn noop_write_preserves_layout_cache() {
    let mut arena = InstanceArena::new();
    let (screen, rows) = screen_of(&mut arena, 40);
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);

    arena.edit_gui(rows[0], |gui| gui.visible = true).unwrap();
    let unchanged = work(|| {
        resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    });
    assert_eq!(unchanged.passes, 0);

    arena.edit_gui(rows[0], |gui| gui.visible = false).unwrap();
    let changed = work(|| {
        resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    });
    assert_eq!(changed.passes, 1, "a real change is a real relayout");
}

#[test]
fn write_invalidates_screen() {
    let mut arena = InstanceArena::new();
    let (hud, hud_rows) = screen_of(&mut arena, 40);
    let (core, _) = screen_of(&mut arena, 40);
    resolve_gui_layout(&arena, hud, VIEWPORT, INSET);
    resolve_gui_layout(&arena, core, VIEWPORT, INSET);

    arena
        .edit_gui(hud_rows[3], |gui| gui.position[0].offset = 4)
        .unwrap();
    let stats = work(|| {
        resolve_gui_layout(&arena, core, VIEWPORT, INSET);
        resolve_gui_layout(&arena, hud, VIEWPORT, INSET);
    });
    assert_eq!(stats.passes, 1, "only the screen that was written to");
    assert_eq!(stats.rects, 40);
}

#[test]
fn topology_change_invalidates_all_layouts() {
    let mut arena = InstanceArena::new();
    let (hud, _) = screen_of(&mut arena, 4);
    let (core, core_rows) = screen_of(&mut arena, 4);
    resolve_gui_layout(&arena, hud, VIEWPORT, INSET);
    resolve_gui_layout(&arena, core, VIEWPORT, INSET);

    arena.set_parent(core_rows[0], Some(hud)).unwrap();
    let stats = work(|| {
        resolve_gui_layout(&arena, hud, VIEWPORT, INSET);
        resolve_gui_layout(&arena, core, VIEWPORT, INSET);
    });
    assert_eq!(stats.passes, 2);
    assert_eq!(
        stats.rects,
        5 + 3,
        "the row moved from one screen to the other"
    );
}

#[test]
fn canvas_size_is_part_of_cache_key() {
    let mut arena = InstanceArena::new();
    let (screen, _) = screen_of(&mut arena, 4);

    let wide = resolve_gui_layout(&arena, screen, (1280, 720), INSET);
    let narrow_stats = work(|| {
        let narrow = resolve_gui_layout(&arena, screen, (640, 720), INSET);
        assert_eq!(narrow[0].w, 640.0);
    });
    assert_eq!(narrow_stats.passes, 1);
    assert_eq!(wide[0].w, 1280.0);

    let again = work(|| {
        resolve_gui_layout(&arena, screen, (1280, 720), INSET);
    });
    assert_eq!(again.passes, 0);
}

fn nested_content(arena: &mut InstanceArena) -> (InstanceId, InstanceId, InstanceId) {
    let (screen, _) = screen_of(arena, 0);
    let mut scroll = GuiObjectComponent::new(GuiObjectKind::ScrollingFrame);
    scroll.size = [
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
        UDimValue {
            scale: 0.0,
            offset: 100,
        },
    ];
    scroll.scrolling.as_mut().unwrap().canvas_size[1].offset = 1000;
    let scroller = arena.allocate(
        ClassId::ScrollingFrame,
        "Scroller",
        InstanceComponent::GuiObject(scroll),
    );
    arena.set_parent(scroller, Some(screen)).unwrap();
    let mut parent = scroller;
    for _ in 0..12 {
        let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
        frame.size[0].scale = 1.0;
        frame.automatic_size = 2;
        let id = arena.allocate(
            ClassId::Frame,
            "Automatic",
            InstanceComponent::GuiObject(frame),
        );
        arena.set_parent(id, Some(parent)).unwrap();
        parent = id;
    }
    let mut leaf = GuiObjectComponent::new(GuiObjectKind::Frame);
    leaf.size = [
        UDimValue {
            scale: 1.0,
            offset: 0,
        },
        UDimValue {
            scale: 0.0,
            offset: 80,
        },
    ];
    let leaf = arena.allocate(ClassId::Frame, "Leaf", InstanceComponent::GuiObject(leaf));
    arena.set_parent(leaf, Some(parent)).unwrap();
    (screen, scroller, leaf)
}

#[test]
fn warming_after_edit_resolves_and_indexes_without_locking_solver() {
    let mut arena = InstanceArena::new();
    let (screen, _, leaf) = nested_content(&mut arena);
    super::super::warm_gui_layouts(&arena, VIEWPORT, INSET);
    arena
        .edit_gui(leaf, |gui| gui.size[1].offset = 120)
        .unwrap();
    super::super::warm_gui_layouts(&arena, VIEWPORT, INSET);
    let canvas = screen_canvas(&arena, screen, VIEWPORT, INSET).unwrap().0;
    let stats = work(|| {
        assert_eq!(
            resolve_gui_layout_rect(&arena, screen, canvas, true, leaf)
                .unwrap()
                .h,
            120.0
        );
    });
    assert_eq!(stats.passes, 0, "warming also prepares the rectangle index");
}

#[test]
fn cyclic_automatic_sizes_do_not_accumulate_previous_guesses() {
    let mut arena = InstanceArena::new();
    let (screen, scroller, leaf) = nested_content(&mut arena);
    arena
        .edit_gui(leaf, |gui| {
            gui.size[1] = UDimValue {
                scale: 1.0,
                offset: 10,
            };
        })
        .unwrap();
    let first = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    let height = first
        .iter()
        .find(|rect| rect.instance_id == leaf)
        .unwrap()
        .h;
    for offset in [10.0, 20.0, 40.0] {
        arena
            .edit_gui(scroller, |gui| {
                gui.scrolling.as_mut().unwrap().canvas_position[1] = offset
            })
            .unwrap();
        let output = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
        assert_eq!(
            output
                .iter()
                .find(|rect| rect.instance_id == leaf)
                .unwrap()
                .h,
            height
        );
        assert_eq!(
            output,
            resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
        );
    }
}

#[test]
fn nested_automatic_sizes_settle_without_one_pass_per_ancestor() {
    let mut arena = InstanceArena::new();
    let (screen, _, _) = nested_content(&mut arena);
    let stats = work(|| {
        let output = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
        assert!(
            output
                .iter()
                .filter(|rect| rect.component.automatic_size != 0)
                .all(|rect| rect.h == 80.0)
        );
    });
    assert!(stats.passes <= 3, "twelve nested frames: {stats:?}");
}

#[test]
fn scrolling_reuses_sizes_but_updates_positions_and_clips() {
    let mut arena = InstanceArena::new();
    let (screen, scroller, leaf) = nested_content(&mut arena);
    let before = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    for offset in [40.0, 120.0, 900.0, 0.0] {
        arena
            .edit_gui(scroller, |gui| {
                gui.scrolling.as_mut().unwrap().canvas_position[1] = offset
            })
            .unwrap();
        let mut output = Vec::new();
        let stats = work(|| output = resolve_gui_layout(&arena, screen, VIEWPORT, INSET));
        assert_eq!(stats.passes, 1, "only positions and clips need resolving");
        assert_eq!(
            output,
            resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET),
            "warm and cold layouts agree"
        );
        let find = |layouts: &[GuiLayoutRect]| {
            layouts
                .iter()
                .find(|rect| rect.instance_id == leaf)
                .unwrap()
                .clone()
        };
        assert_eq!(find(&output).h, find(&before).h);
        assert_eq!(find(&output).y, find(&before).y - offset);
    }
}

#[test]
fn translation_under_fixed_parent_reuses_sizes_and_updates_clips() {
    let mut arena = InstanceArena::new();
    let (screen, scroller, leaf) = nested_content(&mut arena);
    let automatic = arena.get(scroller).unwrap().children[0];
    let before = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    for offset in [40, 120, 0] {
        arena
            .edit_gui(automatic, |gui| gui.position[1].offset = offset)
            .unwrap();
        let mut output = Vec::new();
        let stats = work(|| output = resolve_gui_layout(&arena, screen, VIEWPORT, INSET));
        assert_eq!(stats.passes, 1);
        assert_eq!(
            output,
            resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
        );
        let child = output.iter().find(|rect| rect.instance_id == leaf).unwrap();
        let original = before.iter().find(|rect| rect.instance_id == leaf).unwrap();
        assert_eq!(child.h, original.h);
        assert_eq!(child.y, original.y + offset as f32);
    }
}

#[test]
fn translation_under_automatic_parent_remeasures_and_can_shrink() {
    let mut arena = InstanceArena::new();
    let (screen, _, leaf) = nested_content(&mut arena);
    let parent = arena.get(leaf).unwrap().parent.unwrap();
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    for offset in [120, 0] {
        arena
            .edit_gui(leaf, |gui| gui.position[1].offset = offset)
            .unwrap();
        let output = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
        assert_eq!(
            output,
            resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
        );
        assert_eq!(
            output
                .iter()
                .find(|rect| rect.instance_id == parent)
                .unwrap()
                .h,
            80.0 + offset as f32
        );
    }
}

#[test]
fn paint_updates_reuse_sizes_and_refresh_components_and_clipping() {
    let mut arena = InstanceArena::new();
    let (screen, scroller, leaf) = nested_content(&mut arena);
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    arena
        .edit_gui(scroller, |gui| {
            gui.background_color = [0.3, 0.4, 0.5];
            gui.corner_radius = 16.0;
            gui.opacity = 0.5;
            gui.gui_state = 1;
        })
        .unwrap();
    let mut output = Vec::new();
    let stats = work(|| output = resolve_gui_layout(&arena, screen, VIEWPORT, INSET));
    assert_eq!(stats.passes, 1);
    assert_eq!(
        output,
        resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
    );
    let child = output.iter().find(|rect| rect.instance_id == leaf).unwrap();
    assert_eq!(child.opacity, 0.5);
    assert_eq!(child.clip.mask.unwrap().radii, [16.0; 4]);
}

#[test]
fn corner_and_stroke_changes_reuse_sizes_and_refresh_decorations() {
    let mut arena = InstanceArena::new();
    let (screen, scroller, leaf) = nested_content(&mut arena);
    let corner = (scroller, GuiLayoutKind::Corner);
    arena.add_gui_component(scroller, GuiLayoutComponent::new(GuiLayoutKind::Corner));
    let stroke = (scroller, GuiLayoutKind::Stroke);
    arena.add_gui_component(scroller, GuiLayoutComponent::new(GuiLayoutKind::Stroke));
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    arena
        .edit_gui_component(corner.0, corner.1, |layout| {
            layout.corner_radius.offset = 16
        })
        .unwrap();
    arena
        .edit_gui_component(stroke.0, stroke.1, |layout| {
            layout.stroke_color = [0.3, 0.4, 0.5];
            layout.stroke_thickness = 3.0;
        })
        .unwrap();
    let mut output = Vec::new();
    let stats = work(|| output = resolve_gui_layout(&arena, screen, VIEWPORT, INSET));
    assert_eq!(stats.passes, 1);
    assert_eq!(
        output,
        resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
    );
    assert_eq!(
        output
            .iter()
            .find(|rect| rect.instance_id == leaf)
            .unwrap()
            .clip
            .mask
            .unwrap()
            .radii,
        [16.0; 4]
    );
    let parent = output
        .iter()
        .find(|rect| rect.instance_id == scroller)
        .unwrap();
    assert_eq!(parent.component.border_color, [0.3, 0.4, 0.5]);
    assert_eq!(parent.component.border_size_pixel, 3);
}

#[test]
fn pending_edits_remeasure_before_scroll() {
    let mut arena = InstanceArena::new();
    let (screen, scroller, leaf) = nested_content(&mut arena);
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    for height in [140, 20] {
        arena
            .edit_gui(leaf, |gui| gui.size[1].offset = height)
            .unwrap();
        arena
            .edit_gui(scroller, |gui| {
                gui.scrolling.as_mut().unwrap().canvas_position[1] += 10.0
            })
            .unwrap();
        let warm = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
        assert_eq!(
            warm,
            resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
        );
        assert!(
            warm.iter()
                .filter(|rect| rect.component.automatic_size != 0)
                .all(|rect| rect.h == height as f32)
        );
    }
}

#[test]
fn local_paint_edit_patches_layout_without_recomputing() {
    let mut arena = InstanceArena::new();
    let (screen, _) = screen_of(&mut arena, 0);
    let mut tile = GuiObjectComponent::new(GuiObjectKind::ImageLabel);
    tile.size = [
        UDimValue {
            scale: 0.0,
            offset: 96,
        },
        UDimValue {
            scale: 0.0,
            offset: 96,
        },
    ];
    tile.background_color = [0.1, 0.2, 0.3];
    tile.image.as_mut().unwrap().image = "asset://thumb-a".into();
    let id = arena.allocate(
        ClassId::ImageLabel,
        "Tile",
        InstanceComponent::GuiObject(tile),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    let initial = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    let revision = arena.class_revision(crate::instance::ComponentClass::Gui);

    arena
        .edit_gui(id, |gui| {
            gui.background_color = [0.8, 0.7, 0.6];
            gui.background_transparency = 0.25;
            gui.gui_state = 2;
            gui.image.as_mut().unwrap().image = "asset://thumb-b".into();
        })
        .unwrap();
    assert!(arena.class_revision(crate::instance::ComponentClass::Gui) > revision);

    let mut patched = Vec::new();
    let stats = work(|| patched = resolve_gui_layout(&arena, screen, VIEWPORT, INSET));
    assert_eq!(stats.passes, 0);
    assert_eq!(
        patched,
        resolve_gui_layout(&arena.share(), screen, VIEWPORT, INSET)
    );
    assert_eq!(initial[0].component.background_color, [0.1, 0.2, 0.3]);
    assert_eq!(patched[0].component.background_color, [0.8, 0.7, 0.6]);
    assert_eq!(patched[0].component.background_transparency, 0.25);
    assert_eq!(patched[0].component.gui_state, 2);
    assert_eq!(
        patched[0].component.image.as_ref().unwrap().image,
        "asset://thumb-b"
    );
}

#[test]
fn text_color_edit_keeps_stroke_outline() {
    let mut arena = InstanceArena::new();
    let (screen, _) = screen_of(&mut arena, 0);
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.text.as_mut().unwrap().text = "Outlined".into();
    let id = arena.allocate(
        ClassId::TextLabel,
        "Label",
        InstanceComponent::GuiObject(label),
    );
    arena.set_parent(id, Some(screen)).unwrap();
    let mut stroke = GuiLayoutComponent::new(GuiLayoutKind::Stroke);
    stroke.stroke_color = [0.9, 0.1, 0.2];
    stroke.stroke_transparency = 0.25;
    arena.add_gui_component(id, stroke);
    resolve_gui_layout(&arena, screen, VIEWPORT, INSET);

    arena
        .edit_gui(id, |gui| {
            gui.text.as_mut().unwrap().text_color = [0.0, 1.0, 0.0];
        })
        .unwrap();

    let drawn = resolve_gui_layout(&arena, screen, VIEWPORT, INSET);
    let text = drawn[0].component.text.as_ref().unwrap();
    assert_eq!(text.text_color, [0.0, 1.0, 0.0]);
    assert_eq!(text.text_stroke_color, [0.9, 0.1, 0.2]);
    assert_eq!(text.text_stroke_transparency, 0.25);
}

#[test]
fn gui_special_ids_refresh_on_add_and_destroy() {
    let mut arena = InstanceArena::new();
    let empty = arena.gui_special_ids();
    assert!(empty.screens.is_empty());
    assert!(empty.world_layers.is_empty());
    assert!(empty.surfaces.is_empty());
    assert!(empty.scene_frames.is_empty());

    let screen = arena.allocate(
        ClassId::ScreenGui,
        "Hud",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    let billboard = arena.allocate(
        ClassId::BillboardGui,
        "Tag",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    let surface = arena.allocate(
        ClassId::SurfaceGui,
        "Panel",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    let scene_frame = arena.allocate(
        ClassId::SceneFrame,
        "Viewport",
        InstanceComponent::GuiObject(GuiObjectComponent::new(GuiObjectKind::SceneFrame)),
    );
    arena.set_parent(scene_frame, Some(screen)).unwrap();

    let populated = arena.gui_special_ids();
    assert_eq!(populated.screens, vec![screen]);
    assert_eq!(populated.world_layers, vec![billboard, surface]);
    assert_eq!(populated.surfaces, vec![surface]);
    assert_eq!(populated.scene_frames, vec![scene_frame]);

    arena.destroy(billboard).unwrap();
    arena.destroy(scene_frame).unwrap();
    let updated = arena.gui_special_ids();
    assert_eq!(updated.screens, vec![screen]);
    assert_eq!(updated.world_layers, vec![surface]);
    assert_eq!(updated.surfaces, vec![surface]);
    assert!(updated.scene_frames.is_empty());
}
