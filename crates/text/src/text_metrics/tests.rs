use super::*;
use crate::TextProperties;

const KERN_PAIRS: [(char, char, i32); 15] = [
    ('A', 'V', -41),
    ('V', 'A', -41),
    ('T', 'a', -70),
    ('T', 'o', -65),
    ('Y', 'o', -50),
    ('L', 'T', -70),
    ('A', 'T', -65),
    ('P', '.', -100),
    ('F', ',', -80),
    ('W', '.', -30),
    ('r', '.', -80),
    ('y', ',', -55),
    ('A', 'v', -20),
    ('o', 'x', -12),
    ('A', 'B', 0),
];

#[test]
fn kerning_matches_shaper() {
    let size = 100.0;
    for (left, right, units) in KERN_PAIRS {
        let pair = line_advance_width(&format!("{left}{right}"), size, GuiFontFace::Regular, 0.0);
        let apart = line_advance_width(&left.to_string(), size, GuiFontFace::Regular, 0.0)
            + line_advance_width(&right.to_string(), size, GuiFontFace::Regular, 0.0);
        let expected = units as f32 * size / 1000.0;
        assert!(
            (pair - apart - expected).abs() < 0.01,
            "{left}{right}: kerned by {}, expected {expected}",
            pair - apart
        );
    }
}

#[test]
fn layout_positions_kerned_pair() {
    let style = TextStyle::new(GuiFontFace::Regular, 40);
    let layout = layout_text("AV", style, None);
    let line = &layout.lines[0];
    assert_eq!(line.glyphs.len(), 2);
    let a_alone = line_advance_width("A", 40.0, GuiFontFace::Regular, 0.0);
    let expected = a_alone - 41.0 * 40.0 / 1000.0;
    assert!(
        (line.glyphs[1].x - expected).abs() < 0.01,
        "V sits at {}, expected {expected}",
        line.glyphs[1].x
    );
    assert!((line.width - layout.bounds[0]).abs() < 0.001);
}

#[test]
fn text_measure_uses_proportional_metrics() {
    let narrow = measure_text("iiii", 24.0, f32::INFINITY);
    let wide = measure_text("WWWW", 24.0, f32::INFINITY);
    assert!(wide[0] > narrow[0] * 2.0);
    let pair = measure_text("AV", 24.0, f32::INFINITY)[0];
    let separate = measure_text("A V", 24.0, f32::INFINITY)[0];
    assert!(pair < separate);
}

#[test]
fn text_wraps_words_then_glyphs() {
    let unwrapped = measure_text("hello world", 18.0, f32::INFINITY);
    let wrapped = measure_text("hello world", 18.0, unwrapped[0] * 0.6);
    assert!(wrapped[0] < unwrapped[0]);
    let two_lines = 18.0 + gui_line_step(18.0, 1.0);
    assert_eq!(wrapped[1], two_lines);
    assert_eq!(measure_text("a\nb", 18.0, f32::INFINITY)[1], two_lines);
    assert!(measure_text("WWWW", 18.0, 10.0)[1] >= two_lines * 2.0);
}

#[test]
fn line_step_pixel_aligned() {
    for size in [8.0, 11.0, 13.0, 14.0, 15.0, 24.0, 37.0] {
        for height in [0.8, 1.0, 1.25, 2.0] {
            let step = gui_line_step(size, height);
            assert_eq!(step, step.round(), "{size}px x{height} stepped by {step}");
            assert!(step >= 1.0);
        }
    }
    assert_eq!(gui_line_step(13.0, 1.0), 17.0);
    assert_eq!(gui_line_step(20.0, 1.0), 26.0);
}

#[test]
fn clusters_index_string() {
    let style = TextStyle::new(GuiFontFace::Regular, 16);
    let layout = layout_text("ab\ncd", style, None);
    assert_eq!(layout.lines.len(), 2);
    assert_eq!(layout.lines[0].glyphs[0].cluster, 0);
    assert_eq!(layout.lines[0].glyphs[1].cluster, 1);
    assert_eq!(layout.lines[1].glyphs[0].cluster, 3);
    assert_eq!(layout.lines[1].glyphs[1].cluster, 4);
}

#[test]
fn clusters_count_graphemes() {
    let style = TextStyle::new(GuiFontFace::Regular, 16);
    let text = "e\u{301}a";
    let layout = layout_text(text, style, None);
    let clusters: Vec<usize> = layout.lines[0].glyphs.iter().map(|g| g.cluster).collect();
    assert_eq!(
        clusters,
        vec![0, 0, 1],
        "the accent shares its base's cluster"
    );
    assert_eq!(grapheme_prefix(text, 0), 0);
    assert_eq!(grapheme_prefix(text, 1), "e\u{301}".len());
    assert_eq!(grapheme_prefix(text, 2), text.len());
    assert_eq!(grapheme_prefix(text, 9), text.len());
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}x";
    assert_eq!(grapheme_prefix(family, 1), family.len() - 1);
}

#[test]
fn grapheme_limit_applies_to_rich_text() {
    let mut text = TextProperties::new("<b>short</b> and a much longer tail");
    text.rich_text = true;
    text.text_size = 16.0;
    let whole = measure_properties(&text, f32::INFINITY);
    text.max_visible_graphemes = 5;
    let cut = measure_properties(&text, f32::INFINITY);
    assert!(cut[0] < whole[0] * 0.5, "{cut:?} vs {whole:?}");
    let mut plain = TextProperties::new("short");
    plain.font_weight = 700;
    plain.text_size = 16.0;
    assert_eq!(cut, measure_properties(&plain, f32::INFINITY));
}

#[test]
fn wrap_measures_tabs_like_layout() {
    let style = TextStyle::new(GuiFontFace::Mono, 14);
    let column = line_advance_width(" ", 14.0, GuiFontFace::Mono, 0.0);
    let text = "ab\tcdef gh";
    let layout = layout_text(text, style, Some(column * 10.0 + 0.5));
    let rows: Vec<String> = layout
        .lines
        .iter()
        .map(|line| line.glyphs.iter().map(|g| g.character).collect())
        .collect();
    assert_eq!(rows, vec!["abcdef".to_owned(), "gh".to_owned()], "{rows:?}");
    for line in &layout.lines {
        assert!(
            line.width <= column * 10.0 + 0.5,
            "no drawn row is wider than the limit"
        );
    }
    assert!(
        (layout.lines[0].width - column * 8.0).abs() < 0.01,
        "{}",
        layout.lines[0].width
    );
}

#[test]
fn line_ranges_follow_wrap() {
    let style = TextStyle::new(GuiFontFace::Mono, 14);
    let column = line_advance_width("x", 14.0, GuiFontFace::Mono, 0.0);
    let text = "one two three\n\nfour";
    let ranges = line_ranges(text, style, Faces::Uniform(style.face), Some(column * 8.5));
    assert_eq!(
        ranges,
        vec![0..7, 8..13, 14..14, 15..19],
        "one two | three | (empty) | four"
    );
    let layout = layout_text(text, style, Some(column * 8.5));
    for (line, range) in layout.lines.iter().zip(&ranges) {
        if let Some(first) = line.glyphs.first() {
            assert_eq!(first.byte, range.start);
        }
    }
}

#[test]
fn measure_cache_matches_fresh_measure() {
    let style = TextStyle::new(GuiFontFace::Regular, 12);
    let fresh = layout_text("rendives", style, None).bounds;
    let first = measure_text_tracked("rendives", 12.0, 0.0, GuiFontFace::Regular, 0.0, 1.0);
    assert_eq!(first, [fresh[0].ceil(), fresh[1].ceil()]);
    assert_eq!(
        measure_text_tracked("rendives", 12.0, 0.0, GuiFontFace::Regular, 0.0, 1.0),
        first
    );
    assert_ne!(
        measure_text_tracked("rendives", 24.0, 0.0, GuiFontFace::Regular, 0.0, 1.0),
        first
    );
    assert_ne!(
        measure_text_tracked("rendives", 12.0, 0.0, GuiFontFace::Bold, 0.0, 1.0),
        first
    );
    assert_ne!(
        measure_text_tracked("rendives", 12.0, 0.0, GuiFontFace::Regular, 2.0, 1.0),
        first
    );
    assert_ne!(
        measure_text_tracked("haunt", 12.0, 0.0, GuiFontFace::Regular, 0.0, 1.0),
        first
    );
    let wrapped = measure_text_tracked("hello world", 18.0, 30.0, GuiFontFace::Regular, 0.0, 1.0);
    let loose = measure_text_tracked("hello world", 18.0, 30.0, GuiFontFace::Regular, 0.0, 2.0);
    assert!(loose[1] > wrapped[1]);
}

#[test]
fn measure_cache_handles_hash_collision() {
    let key = MeasureKey {
        text_hash: hash_text("rendives"),
        style: TextStyle::new(GuiFontFace::Regular, 12),
        max_width: 0.0_f32.to_bits(),
        fallbacks: 0,
        limit: -1,
        rich_flags: 0,
    };
    measure_cache_put(key, "rendives", [1.0, 2.0]);
    assert_eq!(measure_cache_get(&key, "rendives"), Some([1.0, 2.0]));
    assert_eq!(measure_cache_get(&key, "something else"), None);
}

#[test]
fn font_weight_maps_to_face() {
    assert_eq!(GuiFontFace::from_weight(400, false), GuiFontFace::Regular);
    assert_eq!(GuiFontFace::from_weight(700, false), GuiFontFace::Bold);
    assert_eq!(GuiFontFace::from_weight(300, false), GuiFontFace::Light);
    assert_eq!(GuiFontFace::from_weight(600, false), GuiFontFace::SemiBold);
    assert_eq!(GuiFontFace::from_weight(100, false), GuiFontFace::Light);
    assert_eq!(GuiFontFace::from_weight(900, false), GuiFontFace::Bold);
    assert_eq!(GuiFontFace::from_weight(400, true), GuiFontFace::Italic);
    assert_eq!(GuiFontFace::from_weight(700, true), GuiFontFace::Italic);
}

#[test]
fn legacy_font_enum_maps_to_weight_and_style() {
    assert_eq!(GuiFontFace::from_font_wire(0), (400, false, false));
    assert_eq!(GuiFontFace::from_font_wire(19), (700, false, false));
    assert_eq!(GuiFontFace::from_font_wire(5), (300, false, false));
    assert_eq!(GuiFontFace::from_font_wire(18), (600, false, false));
    assert_eq!(GuiFontFace::from_font_wire(6), (400, true, false));
    assert_eq!(GuiFontFace::from_font_wire(9), (500, false, false));
    assert_eq!(GuiFontFace::from_font_wire(999), (400, false, false));
}

#[test]
fn bold_face_wider_than_light() {
    let light = measure_text_face("Weight", 32.0, f32::INFINITY, GuiFontFace::Light)[0];
    let bold = measure_text_face("Weight", 32.0, f32::INFINITY, GuiFontFace::Bold)[0];
    assert!(bold > light);
}

#[test]
fn faces_share_line_box() {
    for face in GuiFontFace::ALL {
        assert!(measure_text_face("Ag", 24.0, f32::INFINITY, face)[0] > 0.0);
        assert!(
            (gui_line_box(face, 100.0) - 130.0).abs() < 0.01,
            "{face:?} line box is {}",
            gui_line_box(face, 100.0)
        );
    }
}

#[test]
fn fractional_font_size_rounds() {
    let rounded = measure_text("Handgloves", 14.0, f32::INFINITY);
    assert_eq!(measure_text("Handgloves", 13.6, f32::INFINITY), rounded);
    assert_eq!(round_font_size(13.5), 14);
    assert_eq!(round_font_size(0.2), 1);
    assert_eq!(round_font_size(9000.0), 512);
}

fn regular() -> crate::FaceSpec {
    crate::FaceSpec {
        weight: 400,
        italic: false,
        mono: false,
        custom: None,
        system: false,
    }
}

#[test]
fn inline_image_width_matches_source() {
    let style = TextStyle::new(GuiFontFace::Regular, 20);
    let rich = crate::rich_text::parse(r#"ab<img src="x" width="30"/>cd"#).unwrap();
    let layout = layout_rich_text(&rich, regular(), style, None);
    let line = &layout.lines[0];
    let ab = line_advance_width("ab", 20.0, GuiFontFace::Regular, 0.0);
    let cd = line_advance_width("cd", 20.0, GuiFontFace::Regular, 0.0);
    let image = line
        .glyphs
        .iter()
        .find(|glyph| glyph.character == crate::rich_text::IMAGE)
        .unwrap();
    assert!((image.x - ab).abs() < 0.01, "after ab: {} vs {ab}", image.x);
    assert_eq!(image.advance, 30.0);
    assert!(
        (line.width - (ab + 30.0 + cd)).abs() < 0.01,
        "{} vs {}",
        line.width,
        ab + 30.0 + cd
    );
    let faces = Faces::Rich {
        spec: regular(),
        rich: &rich,
    };
    let after = advance_between(&rich.content, 0, rich.content.len() - 2, style, faces);
    assert!((after - (ab + 30.0)).abs() < 0.01, "the caret after it");
    let picked = index_at_advance_between(
        &rich.content,
        0,
        rich.content.len(),
        ab + 25.0,
        style,
        faces,
    );
    assert_eq!(
        picked,
        2 + crate::rich_text::IMAGE.len_utf8(),
        "a click on its right side lands after it"
    );
    let em = crate::rich_text::parse(r#"<img src="x"/>"#).unwrap();
    assert_eq!(
        layout_rich_text(&em, regular(), style, None).bounds[0],
        20.0
    );
}

#[test]
fn letter_spacing_applies_to_both_image_edges() {
    let mut style = TextStyle::new(GuiFontFace::Regular, 20);
    style.letter_spacing = 3.0;
    let rich = crate::rich_text::parse(r#"ab<img src="x" width="30"/>cd"#).unwrap();
    let line = &layout_rich_text(&rich, regular(), style, None).lines[0];
    let ab = line_advance_width("ab", 20.0, GuiFontFace::Regular, 3.0);
    let cd = line_advance_width("cd", 20.0, GuiFontFace::Regular, 3.0);
    let c = line
        .glyphs
        .iter()
        .find(|glyph| glyph.character == 'c')
        .unwrap();
    assert!((c.x - (ab + 3.0 + 30.0 + 3.0)).abs() < 0.01, "c at {}", c.x);
    assert!(
        (line.width - (ab + 3.0 + 30.0 + 3.0 + cd)).abs() < 0.01,
        "{}",
        line.width
    );
}

#[test]
fn images_wrap_like_words() {
    let style = TextStyle::new(GuiFontFace::Regular, 16);
    let rich =
        crate::rich_text::parse(r#"a <img src="x" width="40"/> <img src="x" width="40"/> b"#)
            .unwrap();
    let a = line_advance_width("a ", 16.0, GuiFontFace::Regular, 0.0);
    let layout = layout_rich_text(&rich, regular(), style, Some(a + 60.0));
    let pictures: Vec<usize> = layout
        .lines
        .iter()
        .map(|line| {
            line.glyphs
                .iter()
                .filter(|glyph| glyph.character == crate::rich_text::IMAGE)
                .count()
        })
        .collect();
    assert_eq!(
        pictures,
        vec![1, 1],
        "the second picture goes to the next line"
    );
    let faces = Faces::Rich {
        spec: regular(),
        rich: &rich,
    };
    assert_eq!(
        line_ranges(&rich.content, style, faces, Some(a + 60.0)).len(),
        2
    );
}

#[test]
fn shaped_text_places_images() {
    let style = TextStyle::new(GuiFontFace::Regular, 20);
    let plain = crate::rich_text::parse("שלום").unwrap();
    let with = crate::rich_text::parse(r#"שלום<img src="x" width="24"/>"#).unwrap();
    let without = layout_rich_text(&plain, regular(), style, None).bounds[0];
    let layout = layout_rich_text(&with, regular(), style, None);
    assert!(
        (layout.bounds[0] - (without + 24.0)).abs() < 0.01,
        "{} vs {}",
        layout.bounds[0],
        without + 24.0
    );
    let image = layout.lines[0]
        .glyphs
        .iter()
        .find(|glyph| glyph.character == crate::rich_text::IMAGE)
        .expect("the picture is placed");
    assert_eq!((image.glyph_id, image.advance), (0, 24.0));
}
