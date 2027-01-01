use super::*;

const SCREEN: (Vec3, Vec3) = (Vec3::X, Vec3::Y);

fn origin() -> EditorTransform {
    EditorTransform {
        position: [1.0, 2.0, 3.0],
        rotation: [0.0, 0.0, 0.0],
        size: [4.0, 1.0, 2.0],
    }
}

fn axis(axis: EditorAxis) -> GizmoHandle {
    GizmoHandle::Axis {
        axis,
        negative: false,
    }
}

fn moved(handle: GizmoHandle, snap: f32, amount: f32, secondary: f32) -> GizmoEdit {
    apply(
        GizmoTool::Move,
        handle,
        false,
        snap,
        origin(),
        amount,
        secondary,
        SCREEN,
        Reach::unlimited(),
    )
}

#[test]
fn move_snaps_face_to_grid() {
    let edit = moved(axis(EditorAxis::Y), 1.0, 2.4, 0.0);
    assert_eq!(
        edit.position,
        Some([1.0, 4.5, 3.0]),
        "the underside should have landed on a grid line"
    );
    assert_eq!(
        edit.amount, 2.5,
        "the readout is the travel, not the rounding"
    );
    assert_eq!(edit.size, None, "a move wrote a size");

    let free = moved(axis(EditorAxis::Y), 0.0, 2.4, 0.0);
    assert!((free.position.unwrap()[1] - 4.4).abs() < 1e-5);
}

#[test]
fn rest_on_surface_places_box_flush() {
    let size = Vec3::new(4.0, 2.0, 6.0);
    let floor = rest_on_surface(Vec3::new(3.0, 10.0, -5.0), Vec3::Y, size, 0.0, Vec3::ZERO);
    assert_eq!(
        floor,
        Vec3::new(3.0, 11.0, -5.0),
        "the underside should be exactly on the floor"
    );
    let wall = rest_on_surface(Vec3::new(8.0, 4.0, 0.0), Vec3::X, size, 0.0, Vec3::ZERO);
    assert_eq!(
        wall,
        Vec3::new(10.0, 4.0, 0.0),
        "the near face should be flat against the wall"
    );
}

#[test]
fn snapped_placement_flush() {
    let size = Vec3::new(4.0, 2.0, 6.0);
    let placed = rest_on_surface(Vec3::new(3.4, 11.0, -5.2), Vec3::Y, size, 1.0, Vec3::ZERO);
    assert_eq!(
        placed.y, 12.0,
        "the box was lifted off the floor by the grid"
    );
    assert_eq!(
        [placed.x - 2.0, placed.z - 3.0],
        [1.0, -8.0],
        "the box's faces should have landed on grid lines"
    );
}

#[test]
fn grip_offset_projected_to_surface() {
    let placed = rest_on_surface(
        Vec3::ZERO,
        Vec3::Y,
        Vec3::splat(2.0),
        0.0,
        Vec3::new(5.0, 99.0, -3.0),
    );
    assert_eq!(placed, Vec3::new(5.0, 1.0, -3.0));
}

#[test]
fn group_rotation_orbits_pivot() {
    let pivot = EditorTransform {
        position: [0.0, 0.0, 0.0],
        rotation: [0.0, 0.0, 0.0],
        size: [10.0, 1.0, 10.0],
    };
    let edit = GizmoEdit {
        rotation: Some([0.0, 90.0, 0.0]),
        amount: 90.0,
        ..Default::default()
    };
    let parts = [
        PartTransform {
            id: 1,
            transform: EditorTransform {
                position: [4.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0],
                size: [1.0, 1.0, 1.0],
            },
        },
        PartTransform {
            id: 2,
            transform: EditorTransform {
                position: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0],
                size: [1.0, 1.0, 1.0],
            },
        },
    ];
    let edits = distribute(pivot, &edit, &parts);
    let moved = edits[0].position.expect("the outer part moved");
    assert!(moved[0].abs() < 1e-4, "{moved:?} did not leave the X axis");
    assert!(
        (moved[2] + 4.0).abs() < 1e-4,
        "{moved:?} orbited the wrong way"
    );
    assert!(
        (edits[0].rotation.expect("and turned")[1] - 90.0).abs() < 1e-3,
        "the part should have turned with the group"
    );
    let centre = edits[1]
        .position
        .expect("the part on the pivot still writes");
    assert!(
        centre.iter().all(|axis| axis.abs() < 1e-4),
        "a part on the pivot should stay put"
    );
}

#[test]
fn single_part_uses_primary_edit() {
    let edit = GizmoEdit {
        position: Some([1.0, 2.0, 3.0]),
        size: Some([4.0, 5.0, 6.0]),
        ..Default::default()
    };
    let parts = [PartTransform {
        id: 7,
        transform: origin(),
    }];
    let edits = distribute(origin(), &edit, &parts);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].position, edit.position);
    assert_eq!(edits[0].size, edit.size);
}

#[test]
fn collision_move_stops_at_contact() {
    let edit = apply(
        GizmoTool::Move,
        axis(EditorAxis::Y),
        false,
        1.0,
        origin(),
        2.4,
        0.0,
        SCREEN,
        Reach {
            first: 1.7,
            second: f32::INFINITY,
        },
    );
    assert_eq!(edit.amount, 1.7, "the drag should have stopped at the wall");
    let y = edit.position.expect("a move writes a position")[1];
    assert!((y - 3.7).abs() < 1e-5, "{y} is not against the wall");
}

#[test]
fn collision_resize_grows_flush_shrink_unblocked() {
    let pull = |amount: f32, limit: f32| {
        apply(
            GizmoTool::Scale,
            axis(EditorAxis::X),
            false,
            0.0,
            origin(),
            amount,
            0.0,
            SCREEN,
            Reach {
                first: limit,
                second: f32::INFINITY,
            },
        )
    };
    let grown = pull(3.0, 1.25);
    assert_eq!(
        grown.size.expect("a resize writes a size")[0],
        5.25,
        "the face should have stopped on the surface"
    );
    let x = grown.position.expect("and a position")[0];
    assert!((x - 1.625).abs() < 1e-5, "{x} did not hold the far face");

    let shrunk = pull(-2.0, 0.0);
    assert_eq!(
        shrunk.size.expect("a resize writes a size")[0],
        2.0,
        "a shrink was held by a limit that is only about growth"
    );
}

#[test]
fn negative_axis_handle_moves_backwards() {
    let edit = moved(
        GizmoHandle::Axis {
            axis: EditorAxis::Y,
            negative: true,
        },
        0.0,
        2.0,
        0.0,
    );
    assert_eq!(edit.position, Some([1.0, 0.0, 3.0]));
}

#[test]
fn local_move_uses_part_axis() {
    let turned = EditorTransform {
        rotation: [0.0, 90.0, 0.0],
        ..origin()
    };
    let edit = apply(
        GizmoTool::Move,
        axis(EditorAxis::X),
        true,
        0.0,
        turned,
        1.0,
        0.0,
        SCREEN,
        Reach::unlimited(),
    );
    let value = edit.position.unwrap();
    assert!((value[0] - 1.0).abs() < 1e-4, "{value:?}");
    assert!((value[2] - 2.0).abs() < 1e-4, "{value:?}");
}

#[test]
fn plane_move_uses_plane_axes() {
    let edit = moved(GizmoHandle::Plane(EditorAxis::Y), 0.0, 3.0, -2.0);
    let value = edit.position.unwrap();
    assert!((value[0] - (1.0 - 2.0)).abs() < 1e-5, "{value:?}");
    assert_eq!(value[1], 2.0, "a ground-plane drag changed the height");
    assert!((value[2] - (3.0 + 3.0)).abs() < 1e-5, "{value:?}");
    assert_eq!(edit.secondary, Some(-2.0));
}

#[test]
fn screen_move_follows_camera() {
    let edit = apply(
        GizmoTool::Move,
        GizmoHandle::Screen,
        false,
        0.0,
        origin(),
        5.0,
        1.0,
        (Vec3::Z, Vec3::Y),
        Reach::unlimited(),
    );
    assert_eq!(edit.position, Some([1.0, 3.0, 8.0]));
}

#[test]
fn plane_drag_snaps_both_axes() {
    let edit = moved(GizmoHandle::Plane(EditorAxis::Y), 1.0, 2.6, -0.4);
    assert_eq!(edit.amount, 3.0);
    assert_eq!(edit.secondary, Some(0.0));
}

#[test]
fn rotation_snaps_and_reads_degrees() {
    let edit = apply(
        GizmoTool::Rotate,
        axis(EditorAxis::Y),
        false,
        15.0,
        origin(),
        32.0,
        0.0,
        SCREEN,
        Reach::unlimited(),
    );
    assert_eq!(edit.amount, 30.0, "32 degrees snaps to two 15s");
    let value = edit.rotation.unwrap();
    assert!((value[1] - 30.0).abs() < 1e-4, "{value:?}");
    assert_eq!(edit.position, None, "a rotation moved the part");
}

#[test]
fn screen_rotation_uses_view_axis() {
    let edit = apply(
        GizmoTool::Rotate,
        GizmoHandle::Screen,
        false,
        0.0,
        origin(),
        90.0,
        0.0,
        SCREEN,
        Reach::unlimited(),
    );
    let turned = EditorTransform {
        rotation: edit.rotation.unwrap(),
        ..origin()
    }
    .quat();
    let image = turned * Vec3::X;
    assert!(image.distance(Vec3::Y) < 1e-4, "{image:?}");
}

#[test]
fn resize_anchors_opposite_face() {
    let edit = apply(
        GizmoTool::Scale,
        axis(EditorAxis::X),
        false,
        0.0,
        origin(),
        1.0,
        0.0,
        SCREEN,
        Reach::unlimited(),
    );
    assert_eq!(edit.size, Some([5.0, 1.0, 2.0]));
    assert_eq!(edit.position, Some([1.5, 2.0, 3.0]));
    let before = origin().position[0] - origin().size[0] * 0.5;
    let after = edit.position.unwrap()[0] - edit.size.unwrap()[0] * 0.5;
    assert!((before - after).abs() < 1e-5, "the far face moved");
}

#[test]
fn scale_arrows_anchor_opposite_faces() {
    let pull = |negative: bool| {
        apply(
            GizmoTool::Scale,
            GizmoHandle::Axis {
                axis: EditorAxis::X,
                negative,
            },
            false,
            0.0,
            origin(),
            1.0,
            0.0,
            SCREEN,
            Reach::unlimited(),
        )
    };
    assert_eq!(pull(false).position, Some([1.5, 2.0, 3.0]));
    assert_eq!(pull(true).position, Some([0.5, 2.0, 3.0]));
    assert_eq!(pull(false).size, pull(true).size, "one arrow grew less");
}

#[test]
fn scale_clamps_to_minimum_extent() {
    let collapsed = apply(
        GizmoTool::Scale,
        axis(EditorAxis::Y),
        false,
        0.0,
        origin(),
        -100.0,
        0.0,
        SCREEN,
        Reach::unlimited(),
    );
    assert_eq!(collapsed.size.unwrap()[1], MINIMUM_EXTENT);
}

#[test]
fn uniform_resize_preserves_proportions() {
    let edit = apply(
        GizmoTool::Scale,
        GizmoHandle::Screen,
        false,
        0.0,
        origin(),
        2.0,
        0.0,
        SCREEN,
        Reach::unlimited(),
    );
    let size = edit.size.unwrap();
    assert!((size[0] - 6.0).abs() < 1e-4, "{size:?}");
    assert!((size[0] / size[1] - 4.0).abs() < 1e-4, "{size:?}");
    assert_eq!(edit.position, None, "a uniform resize moved the part");
}

#[test]
fn gizmo_handle_names_round_trip() {
    for tool in [GizmoTool::Move, GizmoTool::Rotate, GizmoTool::Scale] {
        for handle in tool.handles() {
            assert_eq!(GizmoHandle::parse(handle.name()), Some(*handle));
        }
    }
    assert_eq!(GizmoHandle::parse("W"), None);
}

#[test]
fn editor_transform_euler_round_trip() {
    let rotation = Quat::from_euler(EulerRot::XYZ, 0.3_f32, -0.7_f32, 1.1_f32);
    let transform = EditorTransform::new(Vec3::ZERO, rotation, Vec3::ONE);
    let recovered = transform.quat();
    assert!(
        recovered.dot(rotation).abs() > 0.9999,
        "{transform:?} lost the rotation"
    );
}

mod layout_and_look {
    use glam::{Quat, Vec2, Vec3};

    use super::super::layout::{GizmoLayout, Shape, layout};
    use super::super::paint::{Guide, Look, paint_at};
    use super::super::*;
    use crate::editor_view::camera::EditorCamera;

    fn camera(yaw: f32, pitch: f32) -> EditorCamera {
        let mut camera = EditorCamera::new();
        camera.set_size(1600, 900);
        camera.place(Vec3::ZERO, 24.0, yaw, pitch);
        camera
    }

    fn cube() -> EditorTransform {
        EditorTransform {
            position: [0.0; 3],
            rotation: [0.0; 3],
            size: [4.0, 2.0, 2.0],
        }
    }

    fn laid(camera: &EditorCamera, tool: GizmoTool) -> GizmoLayout {
        layout(camera, tool, cube(), Vec3::ZERO, false, 110.0).expect("the pivot is in view")
    }

    fn named(name: &str) -> GizmoHandle {
        GizmoHandle::parse(name).expect("a handle name")
    }

    #[test]
    fn visible_handle_is_pickable() {
        let camera = camera(0.6, 0.5);
        let gizmo = laid(&camera, GizmoTool::Move);
        let x = gizmo
            .handles
            .iter()
            .find(|shape| shape.handle == named("X"))
            .unwrap();
        let Shape::Arrow { from, to, .. } = &x.shape else {
            panic!("X is an arrow");
        };
        let from = from.expect("a long arm has a shaft");
        assert_eq!(gizmo.pick(x.anchor), Some(named("X")), "at its tip");
        assert_eq!(
            gizmo.pick(from.lerp(*to, 0.6)),
            Some(named("X")),
            "and along its shaft, not only at a knob"
        );
        assert_eq!(
            gizmo.pick(gizmo.origin),
            Some(GizmoHandle::Screen),
            "the centre is free move"
        );
        assert_eq!(gizmo.pick(gizmo.origin + Vec2::new(600.0, 300.0)), None);
    }

    #[test]
    fn camera_aligned_axis_fades_and_ignores_picking() {
        let camera = camera(0.0, 0.0);
        let gizmo = laid(&camera, GizmoTool::Move);
        assert!(
            gizmo
                .handles
                .iter()
                .all(|shape| shape.handle.name() != "Z" && shape.handle.name() != "-Z"),
            "Z would be a dot that jumps about: {:?}",
            gizmo
                .handles
                .iter()
                .map(|shape| shape.handle.name())
                .collect::<Vec<_>>()
        );
        assert!(
            gizmo
                .handles
                .iter()
                .any(|shape| shape.handle.name() == "XY"),
            "the facing square stays"
        );
        assert!(
            gizmo
                .handles
                .iter()
                .all(|shape| shape.handle.name() != "YZ"),
            "an edge-on square goes"
        );
    }

    #[test]
    fn foreshortened_arms_are_shorter() {
        let camera = camera(0.25, 0.3);
        let gizmo = laid(&camera, GizmoTool::Move);
        let reach = |name: &str| {
            let shape = gizmo
                .handles
                .iter()
                .find(|shape| shape.handle.name() == name)
                .unwrap();
            shape.anchor.distance(gizmo.origin)
        };
        assert!(
            reach("X") > reach("Z"),
            "X lies across the view, Z mostly towards it"
        );
        assert!(reach("X") <= gizmo.arm * 1.15);
    }

    #[test]
    fn ring_picking_covers_near_half() {
        let camera = camera(0.6, 0.5);
        let gizmo = laid(&camera, GizmoTool::Rotate);
        for name in ["X", "Y", "Z"] {
            let shape = gizmo
                .handles
                .iter()
                .find(|shape| shape.handle.name() == name)
                .unwrap();
            let Shape::Ring { points, front, .. } = &shape.shape else {
                panic!("{name} is a ring");
            };
            let mut taken = 0;
            let mut near = 0;
            for (point, is_near) in points.iter().zip(front) {
                if *is_near {
                    near += 1;
                    taken += usize::from(gizmo.pick(*point) == Some(shape.handle));
                }
            }
            assert!(
                taken * 10 >= near * 7,
                "{name}: {taken} of {near} near points take the ring (others may cross another ring)"
            );
        }
        let view = gizmo
            .handles
            .iter()
            .find(|shape| shape.handle == GizmoHandle::Screen)
            .unwrap();
        assert_eq!(gizmo.pick(view.anchor), Some(GizmoHandle::Screen));
    }

    #[test]
    fn scale_gizmo_has_cube_and_plane_handles() {
        let camera = camera(0.6, 0.5);
        let gizmo = laid(&camera, GizmoTool::Scale);
        let x = gizmo
            .handles
            .iter()
            .find(|shape| shape.handle.name() == "X")
            .unwrap();
        let Shape::Arrow { faces, .. } = &x.shape else {
            panic!("X is an arm");
        };
        assert!(
            (1..=3).contains(&faces.len()) && faces.iter().all(|face| face.points.len() == 4),
            "a cube shows one to three square faces: {faces:?}"
        );
        assert!(
            gizmo
                .handles
                .iter()
                .any(|shape| matches!(shape.shape, Shape::Plane { .. }))
        );
    }

    #[test]
    fn gizmo_draws_whole_triangles_and_dims_inactive_handles() {
        let camera = camera(0.6, 0.5);
        for tool in [GizmoTool::Move, GizmoTool::Rotate, GizmoTool::Scale] {
            let gizmo = laid(&camera, tool);
            let resting = paint_at(&gizmo, &Look::default(), &camera, 1.0);
            assert!(!resting.is_empty(), "{tool:?} draws");
            assert_eq!(resting.len() % 3, 0);
            assert!(resting.iter().all(|vertex| {
                vertex
                    .position
                    .iter()
                    .chain(&vertex.color)
                    .all(|v| v.is_finite())
            }));
            let held = paint_at(
                &gizmo,
                &Look {
                    held: Some(named("X")),
                    guide: Some(match tool {
                        GizmoTool::Rotate => Guide::Turn {
                            axis: Vec3::X,
                            from: Vec3::Y,
                            degrees: 75.0,
                            radius: 1.0,
                        },
                        _ => Guide::Slide { direction: Vec3::X },
                    }),
                    ..Look::default()
                },
                &camera,
                1.0,
            );
            let ink = |vertices: &[crate::render::GizmoVertex]| {
                vertices.iter().map(|vertex| vertex.color[3]).sum::<f32>()
            };
            assert!(
                ink(&held) < ink(&resting),
                "{tool:?}: the others fade while X is held"
            );
        }
    }

    #[test]
    fn local_axes_follow_part_rotation() {
        let camera = camera(0.6, 0.5);
        let turned = EditorTransform::new(
            Vec3::ZERO,
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
            Vec3::ONE,
        );
        let world = layout(&camera, GizmoTool::Move, turned, Vec3::ZERO, false, 110.0).unwrap();
        let local = layout(&camera, GizmoTool::Move, turned, Vec3::ZERO, true, 110.0).unwrap();
        let tip = |gizmo: &GizmoLayout| {
            gizmo
                .handles
                .iter()
                .find(|shape| shape.handle.name() == "X")
                .unwrap()
                .anchor
        };
        assert!(tip(&world).distance(tip(&local)) > 10.0);
    }
}
