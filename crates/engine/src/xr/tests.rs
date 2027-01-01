use glam::{Mat4, Quat, Vec3, Vec4};

use super::*;
use crate::render;

#[test]
fn runtime_manifests_require_library() {
    for bytes in [
        b"not json".as_slice(),
        b"{}",
        br#"{"runtime":{"library_path":"runtime.so"}}"#,
        br#"{"file_format_version":"2.0.0","runtime":{"library_path":"runtime.so"}}"#,
        br#"{"file_format_version":"1.0.0","runtime":{"name":"SteamVR"}}"#,
        br#"{"file_format_version":"1.0.0","runtime":{"library_path":""}}"#,
        br#"{"file_format_version":"1.0.0","runtime":{"library_path":3}}"#,
    ] {
        assert_eq!(runtime_manifest_name(bytes), None);
    }
    assert_eq!(
        runtime_manifest_name(
            br#"{"file_format_version":"1.0.0","runtime":{"library_path":"libmonado.so"}}"#
        ),
        Some("Monado".into())
    );
    assert_eq!(
        runtime_manifest_name(br#"{"file_format_version":"1.0.0","runtime":{"name":"Custom","library_path":"runtime.so"}}"#),
        Some("Custom".into())
    );
}

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64"
))]
#[test]
fn linux_discovery_prefers_native_abi_manifest_in_each_directory() {
    let directory = std::path::Path::new("/example/config");
    assert_eq!(
        linux_runtime_manifests(directory),
        [
            directory.join("openxr/1/active_runtime.x86_64.json"),
            directory.join("openxr/1/active_runtime.json"),
        ]
    );
}

fn ndc(matrix: Mat4, point: Vec3) -> Vec3 {
    let clip = matrix * point.extend(1.0);
    clip.truncate() / clip.w
}

#[test]
fn centred_frustum_matches_desktop_projection() {
    let fov_y = 70f32.to_radians();
    let aspect = 16.0 / 9.0;
    let ours = off_center_infinite_reverse_z(EyeFov::symmetric(fov_y, aspect), 0.05);
    let desktop = render::perspective_infinite_reverse_z(fov_y, aspect, 0.05);
    for (a, b) in ours.to_cols_array().iter().zip(desktop.to_cols_array()) {
        assert!((a - b).abs() < 1e-5, "{ours:?} != {desktop:?}");
    }
}

#[test]
fn off_centre_frustum_maps_edges_to_screen_edges() {
    let fov = EyeFov::from_angles(
        -54f32.to_radians(),
        43f32.to_radians(),
        55f32.to_radians(),
        -55f32.to_radians(),
    );
    let projection = off_center_infinite_reverse_z(fov, 0.05);
    let depth = 10.0;
    let left_edge = ndc(projection, Vec3::new(fov.left * depth, 0.0, -depth));
    let right_edge = ndc(projection, Vec3::new(fov.right * depth, 0.0, -depth));
    let top_edge = ndc(projection, Vec3::new(0.0, fov.up * depth, -depth));
    assert!((left_edge.x + 1.0).abs() < 1e-5, "{left_edge}");
    assert!((right_edge.x - 1.0).abs() < 1e-5, "{right_edge}");
    assert!((top_edge.y - 1.0).abs() < 1e-5, "{top_edge}");
    assert!((ndc(projection, Vec3::new(0.0, 0.0, -0.05)).z - 1.0).abs() < 1e-5);
    assert!(ndc(projection, Vec3::new(0.0, 0.0, -100.0)).z < 0.001);
    assert!(ndc(projection, Vec3::new(0.0, 0.0, -depth)).x > 0.0);
    let behind = projection * Vec4::new(0.0, 0.0, 1.0, 1.0);
    assert!(behind.w < 0.0, "points behind the eye are clipped");
}

#[test]
fn play_space_maps_room_to_world() {
    let space = PlaySpace {
        position: Vec3::new(10.0, 2.0, -4.0),
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        world_scale: 3.0,
    };
    let point = space.point(Vec3::new(0.0, 0.0, -1.0));
    assert!(
        (point - Vec3::new(7.0, 2.0, -4.0)).length() < 1e-5,
        "{point}"
    );
    let head = space.point(Vec3::new(0.0, 1.5, 0.0));
    assert!((head.y - 6.5).abs() < 1e-5);
    let view = space.view(Vec3::new(0.0, 1.5, 0.0), Quat::IDENTITY);
    let seen = view.transform_point3(point);
    assert!(
        seen.z < 0.0,
        "the point ahead is in front of the eye: {seen}"
    );
}

#[test]
fn auto_scale_aligns_headset_with_avatar_eyes() {
    let scale = automatic_scale(4.5, 1.6);
    assert!((1.6 * scale - 4.5).abs() < 1e-5);
    assert_eq!(automatic_scale(4.5, 0.0), DEFAULT_WORLD_SCALE);
    assert_eq!(automatic_scale(4.5, f32::NAN), DEFAULT_WORLD_SCALE);
}

#[test]
fn heading_projects_onto_floor() {
    assert!(heading(Quat::IDENTITY).abs() < 1e-6);
    let quarter = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    assert!((heading(quarter) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    let tilted = quarter * Quat::from_rotation_x(-0.6);
    assert!((heading(tilted) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
}

#[cfg(target_os = "windows")]
#[test]
fn machine_registry_text_reads_only_text_values() {
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let root = std::env::var("SystemRoot").unwrap();
    assert!(
        machine_registry_text(key, "SystemRoot")
            .is_some_and(|found| found.eq_ignore_ascii_case(&root))
    );
    assert_eq!(machine_registry_text(key, "InstallDate"), None, "a number");
    assert_eq!(machine_registry_text(key, "AsteruneNoSuchValue"), None);
}
