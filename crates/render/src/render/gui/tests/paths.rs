use asterune_runtime::gui::GuiLinePaint;

use crate::render::gui::expand::{prepare_instances_with_paths, render_gui_to_rgba};
use crate::render::gui::render_data::flatten_path;
use crate::render::gui::types::{
    GuiGradient, GuiGradientKind, GuiGradientStop, GuiPath, GuiQuad, GuiRenderData, GuiSurface,
};

const SIZE: (u32, u32) = (192, 128);

fn line(points: Vec<[f32; 2]>, thickness: f32, color: [f32; 4]) -> GuiPath {
    GuiPath {
        points,
        closed: false,
        thickness,
        color,
        gradient: None,
        dash: [0.0; 2],
        glow: 0.0,
        glow_opacity: 0.0,
        fill: [0.0; 4],
    }
}

fn frame(paths: Vec<GuiPath>, gradients: Vec<GuiGradient>) -> GuiRenderData {
    let quads = (0..paths.len())
        .map(|index| GuiQuad {
            surface: GuiSurface::Path { path: index as u32 },
            ..GuiQuad::new([0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32], [1.0; 4])
        })
        .collect();
    GuiRenderData {
        quads,
        paths,
        gradients,
        ..GuiRenderData::default()
    }
}

fn render(data: &GuiRenderData) -> Option<Vec<u8>> {
    render_gui_to_rgba(data, SIZE, [0.0, 0.0, 0.0, 1.0])
}

fn pixel(frame: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIZE.0 + x) * 4) as usize;
    [frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]
}

fn paint(points: Vec<[f32; 2]>) -> GuiLinePaint {
    GuiLinePaint {
        points,
        curved: false,
        closed: false,
        thickness: 2.0,
        color: [1.0; 3],
        opacity: 1.0,
        stops: Vec::new(),
        dash: [0.0; 2],
        glow: 0.0,
        glow_opacity: 0.0,
        fill: [1.0; 3],
        fill_opacity: 0.0,
    }
}

#[test]
fn translucent_path_joins_without_doubling() {
    let points: Vec<[f32; 2]> = (0..=14)
        .map(|step| [10.0 + step as f32 * 10.0, 60.5])
        .collect();
    let pieces = line(points, 6.0, [1.0, 1.0, 1.0, 0.5]);
    let whole = line(vec![[10.0, 60.5], [150.0, 60.5]], 6.0, [1.0, 1.0, 1.0, 0.5]);
    let Some(pieced) = render(&frame(vec![pieces], Vec::new())) else {
        return;
    };
    let solid = render(&frame(vec![whole], Vec::new())).expect("rendered once already");
    let expected = pixel(&solid, 75, 60);
    assert!(
        expected[0] > 60 && expected[0] < 220,
        "half see-through: {expected:?}"
    );
    for x in [20, 25, 30, 35, 40, 70, 100, 140] {
        assert_eq!(pixel(&pieced, x, 60), expected, "x {x}");
    }
}

#[test]
fn bent_path_joins_without_gaps_or_doubling() {
    let elbow = line(
        vec![[20.0, 100.0], [80.0, 30.0], [140.0, 100.0]],
        10.0,
        [1.0, 1.0, 1.0, 0.5],
    );
    let Some(frame) = render(&frame(vec![elbow], Vec::new())) else {
        return;
    };
    let middle = pixel(&frame, 50, 65);
    assert_eq!(
        pixel(&frame, 80, 27),
        middle,
        "the outside of the bend is filled"
    );
    assert_eq!(
        pixel(&frame, 80, 34),
        middle,
        "the inside of the bend is painted once"
    );
}

#[test]
fn closed_path_fills_inside() {
    let mut triangle = line(
        vec![[20.0, 100.0], [80.0, 10.0], [140.0, 100.0]],
        0.0,
        [0.0; 4],
    );
    triangle.closed = true;
    triangle.fill = [0.0, 1.0, 0.0, 1.0];
    let Some(frame) = render(&frame(vec![triangle], Vec::new())) else {
        return;
    };
    assert_eq!(pixel(&frame, 80, 70)[..3], [0, 255, 0], "inside");
    assert_eq!(pixel(&frame, 30, 30)[..3], [0, 0, 0], "outside");
    assert_eq!(pixel(&frame, 80, 110)[..3], [0, 0, 0], "below its base");
}

#[test]
fn dashes_leave_gaps_with_round_ends() {
    let mut dashed = line(vec![[10.0, 60.5], [150.0, 60.5]], 4.0, [1.0; 4]);
    dashed.dash = [10.0, 10.0];
    let Some(frame) = render(&frame(vec![dashed], Vec::new())) else {
        return;
    };
    assert_eq!(pixel(&frame, 15, 60)[..3], [255; 3], "in a dash");
    assert_eq!(pixel(&frame, 25, 60)[..3], [0; 3], "in a gap");
    assert_eq!(pixel(&frame, 35, 60)[..3], [255; 3], "the next dash");
    assert!(pixel(&frame, 21, 60)[0] > 100, "the dash's round end");
}

#[test]
fn gradient_follows_path_distance() {
    let mut u = line(
        vec![[30.0, 10.0], [30.0, 100.0], [130.0, 100.0], [130.0, 10.0]],
        6.0,
        [1.0; 4],
    );
    u.gradient = Some(0);
    let red_to_blue = GuiGradient {
        kind: GuiGradientKind::Linear {
            direction: [1.0, 0.0],
        },
        stops: vec![
            GuiGradientStop {
                at: 0.0,
                color: [1.0, 0.0, 0.0],
                opacity: 1.0,
            },
            GuiGradientStop {
                at: 1.0,
                color: [0.0, 0.0, 1.0],
                opacity: 1.0,
            },
        ],
    };
    let Some(frame) = render(&frame(vec![u], vec![red_to_blue])) else {
        return;
    };
    let start = pixel(&frame, 30, 14);
    let end = pixel(&frame, 130, 14);
    assert!(
        start[0] > 200 && start[2] < 50,
        "the start is red: {start:?}"
    );
    assert!(end[2] > 200 && end[0] < 50, "the end is blue: {end:?}");
}

#[test]
fn glow_fades_out_past_line() {
    let mut glowing = line(vec![[10.0, 60.5], [150.0, 60.5]], 2.0, [1.0; 4]);
    glowing.glow = 12.0;
    glowing.glow_opacity = 1.0;
    let Some(frame) = render(&frame(vec![glowing], Vec::new())) else {
        return;
    };
    let near = pixel(&frame, 80, 64)[0];
    let far = pixel(&frame, 80, 70)[0];
    assert!(near > far && far > 0, "fading: {near} then {far}");
    assert_eq!(pixel(&frame, 80, 76)[0], 0, "gone past the glow");
}

#[test]
fn curved_path_is_flattened_close_to_bezier() {
    let mut curve = paint(vec![[0.0, 0.0], [100.0, 0.0], [0.0, 100.0], [100.0, 100.0]]);
    curve.curved = true;
    let flat = flatten_path(&curve);
    assert_eq!(flat.first(), Some(&[0.0, 0.0]));
    assert_eq!(flat.last(), Some(&[100.0, 100.0]));
    assert!(
        flat.len() > 8,
        "a bend this sharp takes many pieces: {}",
        flat.len()
    );
    for step in 0..=200 {
        let t = step as f32 / 200.0;
        let u = 1.0 - t;
        let x = 3.0 * u * u * t * 100.0 + t * t * t * 100.0;
        let y = 3.0 * u * t * t * 100.0 + t * t * t * 100.0;
        let nearest = flat
            .windows(2)
            .map(|piece| {
                let (a, b) = (glam::Vec2::from(piece[0]), glam::Vec2::from(piece[1]));
                let p = glam::Vec2::new(x, y);
                let h = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                (p - a - (b - a) * h).length()
            })
            .fold(f32::MAX, f32::min);
        assert!(nearest < 0.15, "t {t}: {nearest} from the pieces");
    }
}

#[test]
fn flattening_merges_crowded_points_and_drops_repeated_close() {
    let mut crowded = paint(vec![
        [0.0, 0.0],
        [0.3, 0.0],
        [0.6, 0.0],
        [10.0, 0.0],
        [10.0, 0.2],
    ]);
    assert_eq!(
        flatten_path(&crowded),
        vec![[0.0, 0.0], [10.0, 0.0], [10.0, 0.2]],
        "the end is kept"
    );
    crowded.points = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 0.0]];
    crowded.closed = true;
    assert_eq!(
        flatten_path(&crowded).len(),
        3,
        "closing joins the start without repeating it"
    );
}

#[test]
fn path_emits_instance_per_segment_and_fill() {
    let mut square = line(
        vec![[10.0, 10.0], [50.0, 10.0], [50.0, 50.0], [10.0, 50.0]],
        2.0,
        [1.0; 4],
    );
    square.closed = true;
    square.fill = [1.0, 0.0, 0.0, 1.0];
    let data = frame(vec![square], Vec::new());
    let prepared = prepare_instances_with_paths(&data.quads, &[], &data.paths, SIZE, &[]);
    assert_eq!(prepared.instances.len(), 1 + 4, "a fill and four sides");
    assert_eq!(prepared.points.len(), 1 + 5);
    assert_eq!(
        prepared.points[5],
        [10.0, 10.0, 160.0, 0.0],
        "closed, 160 round"
    );
}

#[test]
fn path_inherits_element_rotation() {
    let data = GuiRenderData {
        quads: vec![GuiQuad {
            surface: GuiSurface::Path { path: 0 },
            rotation_degrees: 90.0,
            rotation_origin: [50.0, 50.0],
            ..GuiQuad::new([0.0, 0.0, 100.0, 100.0], [1.0; 4])
        }]
        .into(),
        paths: vec![line(vec![[50.0, 50.0], [80.0, 50.0]], 2.0, [1.0; 4])],
        ..GuiRenderData::default()
    };
    let prepared = prepare_instances_with_paths(&data.quads, &[], &data.paths, SIZE, &[]);
    let end = prepared.points[2];
    assert!(
        (end[0] - 50.0).abs() < 1e-4 && (end[1] - 80.0).abs() < 1e-4,
        "{end:?}"
    );
}
