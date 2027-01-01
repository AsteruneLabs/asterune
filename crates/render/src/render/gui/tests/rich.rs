use asterune_runtime::gui::{
    GuiLayerComponent, GuiObjectComponent, GuiObjectKind, TextXAlignment, TextYAlignment, rich_text,
};
use asterune_runtime::instance::{ClassId, InstanceArena, InstanceComponent};
use asterune_runtime::reflection::UDimValue;
use asterune_text as text_metrics;
use asterune_text::GuiFontFace;

use crate::render::glyph::GlyphAtlas;
use crate::render::gpu_lease::GpuLease;
use crate::render::gui::expand::{expand_render_data, glyph_color};
use crate::render::gui::render_data::rich_slice;
use crate::render::gui::types::{GuiRenderData, GuiSurface};

fn text_screen(
    kind: GuiObjectKind,
    size: (i32, i32),
    edit: impl FnOnce(&mut GuiObjectComponent),
) -> (InstanceArena, u64) {
    let mut arena = InstanceArena::new();
    let player_gui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "ScreenGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    arena.set_parent(screen, Some(player_gui)).unwrap();
    let mut component = GuiObjectComponent::new(kind);
    component.size = [
        UDimValue {
            scale: 0.0,
            offset: size.0,
        },
        UDimValue {
            scale: 0.0,
            offset: size.1,
        },
    ];
    component.background_transparency = 1.0;
    component.border_size_pixel = 0;
    let text = component.text.as_mut().unwrap();
    text.text_size = 14.0;
    text.font_size = 14;
    text.text_color = [1.0; 3];
    text.text_x_alignment = TextXAlignment::Left;
    text.text_y_alignment = TextYAlignment::Top;
    edit(&mut component);
    let class = match kind {
        GuiObjectKind::TextBox => ClassId::TextBox,
        _ => ClassId::TextLabel,
    };
    let id = arena.allocate(class, "Text", InstanceComponent::GuiObject(component));
    arena.set_parent(id, Some(screen)).unwrap();
    (arena, id)
}

#[test]
fn rich_label_draws_runs() {
    let (arena, _) = text_screen(GuiObjectKind::TextLabel, (300, 40), |gui| {
        let text = gui.text.as_mut().unwrap();
        text.rich_text = true;
        text.text = r##"<font color="#ff0000">red</font> <b>bold</b>"##.into();
    });
    let data = GuiRenderData::from_arena(&arena, (400, 200), (0.0, 0.0, 0.0, 0.0));
    let run = data.text_runs.last().expect("a run");
    assert_eq!(run.text, "red bold");
    let rich = run.rich.as_ref().expect("with its markup");
    assert_eq!(rich.text.runs[0].style.color, Some([1.0, 0.0, 0.0]));
    assert_eq!(
        glyph_color(run, Some(&rich.text.runs[0].style))[..3],
        [1.0, 0.0, 0.0]
    );
    assert_eq!(glyph_color(run, Some(&rich.text.runs[1].style)), run.color);
    assert!(
        rich.faces
            .iter()
            .any(|(_, face)| *face == GuiFontFace::Bold)
    );

    let (arena, _) = text_screen(GuiObjectKind::TextLabel, (300, 40), |gui| {
        let text = gui.text.as_mut().unwrap();
        text.rich_text = true;
        text.text = "<b>not closed properly</i>".into();
    });
    let data = GuiRenderData::from_arena(&arena, (400, 200), (0.0, 0.0, 0.0, 0.0));
    let run = data.text_runs.last().expect("a run");
    assert_eq!(run.text, "<b>not closed properly</i>");
    assert!(run.rich.is_none());
}

#[test]
fn long_text_visible_lines_only() {
    let lines: Vec<String> = (0..2000).map(|index| format!("line {index}")).collect();
    let whole = lines.join("\n");
    let pitch = text_metrics::gui_line_step(14.0, 1.0);
    let (mut arena, id) = text_screen(
        GuiObjectKind::TextLabel,
        (300, 2000 * pitch as i32),
        |gui| {
            gui.text.as_mut().unwrap().text = whole.clone();
        },
    );
    arena
        .edit_gui(id, |gui| gui.position[1].offset = -(1000 * pitch as i32))
        .unwrap();
    let screen = arena.get(id).unwrap().parent.unwrap();
    let mut well = GuiObjectComponent::new(GuiObjectKind::Frame);
    well.size = [
        UDimValue {
            scale: 0.0,
            offset: 300,
        },
        UDimValue {
            scale: 0.0,
            offset: 200,
        },
    ];
    well.clips_descendants = true;
    well.background_transparency = 1.0;
    let well = arena.allocate(ClassId::Frame, "Well", InstanceComponent::GuiObject(well));
    arena.set_parent(well, Some(screen)).unwrap();
    arena.set_parent(id, Some(well)).unwrap();
    let data = GuiRenderData::from_arena(&arena, (400, 200), (0.0, 0.0, 0.0, 0.0));
    let run = data.text_runs.last().expect("a run");
    let drawn: Vec<&str> = run.text.split('\n').collect();
    assert!(drawn.len() < 30, "{} lines handed over", drawn.len());
    let first: usize = drawn[0].trim_start_matches("line ").parse().unwrap();
    assert!((998..=1000).contains(&first), "starting at line {first}");
    let expected = -(1000.0 * pitch) + first as f32 * pitch;
    assert!(
        (run.rect[1] - expected).abs() < 0.5,
        "{} vs {expected}",
        run.rect[1]
    );
}

#[test]
fn sliced_rich_text_runs() {
    let rich = rich_text::parse("plain\n<b>bold</b> tail\n<u>under</u>\nend").unwrap();
    let start = rich.content.find("bold").unwrap();
    let end = rich.content.find("\nend").unwrap();
    let slice = rich_slice(&rich, start..end);
    assert_eq!(slice.content, "bold tail\nunder");
    let styled: Vec<(&str, bool, bool)> = slice
        .runs
        .iter()
        .map(|run| {
            (
                &slice.content[run.range.clone()],
                run.style.weight == Some(700),
                run.style.underline,
            )
        })
        .collect();
    assert_eq!(
        styled,
        vec![
            ("bold", true, false),
            (" tail\n", false, false),
            ("under", false, true)
        ]
    );
}

#[test]
fn selection_drawn_per_line() {
    let text: String = (0..400).map(|index| format!("row {index}\n")).collect();
    let (arena, id) = text_screen(GuiObjectKind::TextBox, (300, 180), |gui| {
        gui.text.as_mut().unwrap().text = text.clone();
        gui.text.as_mut().unwrap().font_mono = true;
        let properties = gui.text_box.as_mut().unwrap();
        properties.multi_line = true;
        properties.text_editable = false;
        properties.selection_start = Some(text.find("row 2").unwrap() + 2);
        properties.cursor_position = text.len();
    });
    let data = GuiRenderData::from_arena_with_interaction(
        &arena,
        (400, 400),
        (0.0, 0.0, 0.0, 0.0),
        None,
        None,
        Some(id),
    );
    let highlights: Vec<[f32; 4]> = data
        .quads
        .iter()
        .filter(|quad| quad.color[3] > 0.0 && quad.color[0] < 0.4 && quad.color[2] > 0.7)
        .map(|quad| quad.rect)
        .collect();
    let pitch = text_metrics::gui_line_step(14.0, 1.0);
    assert!(!highlights.is_empty());
    assert!(
        highlights.len() < 20,
        "{} highlight rects for a 180px box",
        highlights.len()
    );
    assert_eq!(highlights[0][1], 2.0 * pitch, "the first is on row 2");
    for pair in highlights.windows(2) {
        assert_eq!(
            pair[1][1] - pair[0][1],
            pitch,
            "one per line, a pitch apart"
        );
    }
}

#[test]
fn marks_and_underlines_wrap_glyphs() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_rich_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .unwrap();
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let (arena, _) = text_screen(GuiObjectKind::TextLabel, (300, 40), |gui| {
        let text = gui.text.as_mut().unwrap();
        text.rich_text = true;
        text.font_mono = true;
        text.text =
            r##"ab <mark color="#00ff00"><u><font color="#0000ff">cd</font></u></mark> ef"##.into();
    });
    let data = GuiRenderData::from_arena(&arena, (400, 200), (0.0, 0.0, 0.0, 0.0));
    let quads = expand_render_data(&mut atlas, &queue, &data).unwrap();
    let mark = quads
        .iter()
        .position(|quad| quad.color == [0.0, 1.0, 0.0, 1.0])
        .expect("a highlight");
    let blue: Vec<usize> = quads
        .iter()
        .enumerate()
        .filter(|(_, quad)| quad.color == [0.0, 0.0, 1.0, 1.0])
        .map(|(index, _)| index)
        .collect();
    assert_eq!(blue.len(), 3, "{quads:#?}");
    assert!(
        blue.iter().all(|index| *index > mark),
        "the highlight is under them"
    );
    let underline = quads[*blue.last().unwrap()].rect;
    let cell = text_metrics::line_advance_width("M", 14.0, GuiFontFace::Mono, 0.0);
    assert!(
        (quads[mark].rect[2] - cell * 2.0).abs() <= 1.0,
        "as wide as its two cells"
    );
    assert!((underline[2] - cell * 2.0).abs() <= 1.0);
    assert!(
        (quads[mark].rect[0] - cell * 3.0).abs() <= 1.0,
        "starting on the third cell"
    );
}

#[test]
fn inline_images_draw_in_place() {
    let _lease = GpuLease::acquire();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        label: Some("gui_rich_images_device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::default(),
        default_queue: Default::default(),
    }))
    .unwrap();
    let mut atlas = GlyphAtlas::new(&device, &queue).unwrap();
    let (arena, _) = text_screen(GuiObjectKind::TextLabel, (300, 40), |gui| {
        let text = gui.text.as_mut().unwrap();
        text.rich_text = true;
        text.font_mono = true;
        text.text = r##"ab<img src="asterune://emoji" rect="72,0,72,72" width="20" alt="x"/>cd<img src="asterune://icon/anchor" color="#ff0000" height="16"/>"##.into();
    });
    let data = GuiRenderData::from_arena(&arena, (400, 200), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(
        data.images,
        vec!["asterune://emoji".to_owned()],
        "the sheet is loaded"
    );
    let quads = expand_render_data(&mut atlas, &queue, &data).unwrap();
    let cell = text_metrics::line_advance_width("M", 14.0, GuiFontFace::Mono, 0.0);

    let picture = quads
        .iter()
        .find(|quad| matches!(quad.surface, GuiSurface::Image { image: 0, .. }))
        .expect("the picture is drawn");
    assert!(
        (picture.rect[0] - cell * 2.0).abs() <= 1.0,
        "after ab: {:?}",
        picture.rect
    );
    assert_eq!(picture.rect[2..], [20.0, 20.0]);
    assert_eq!(picture.rect[1], -3.0, "on the 14px line's middle");
    assert_eq!(
        picture.uv_rect,
        [72.0, 0.0, 72.0, 72.0],
        "its cell of the sheet"
    );

    let icon = quads
        .iter()
        .find(|quad| quad.color == [1.0, 0.0, 0.0, 1.0])
        .expect("the tinted icon");
    assert!(
        (icon.rect[0] - (cell * 4.0 + 20.0)).abs() <= 1.0,
        "after cd: {:?}",
        icon.rect
    );
    assert_eq!(icon.rect[2..], [16.0, 16.0]);

    let letters: Vec<f32> = quads
        .iter()
        .filter(|quad| matches!(quad.surface, GuiSurface::Glyph { text_px } if text_px > 0.0))
        .filter(|quad| quad.color != [1.0, 0.0, 0.0, 1.0])
        .map(|quad| quad.rect[0])
        .collect();
    assert_eq!(
        letters.len(),
        4,
        "four letters and no empty-glyph boxes: {letters:?}"
    );
    assert!(
        letters[2] >= picture.rect[0] + 20.0 - 1.0,
        "c comes after the picture"
    );
}
