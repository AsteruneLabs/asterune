#[cfg(target_os = "linux")]
mod desktop {
    use crate::GuiFontFace;
    use crate::text_metrics::system::desktop::{Listed, kde_family, pango_family, pick};

    #[test]
    fn pango_description_names_family() {
        for (value, family) in [
            ("'IBM Plex Sans  10'\n", "IBM Plex Sans"),
            ("'Cantarell Bold 11'", "Cantarell"),
            ("'Fira Sans Semi-Light Italic 10.5'", "Fira Sans"),
            ("\"Ubuntu Sans, 11\"", "Ubuntu Sans"),
            ("'Source Code Pro'", "Source Code Pro"),
        ] {
            assert_eq!(pango_family(value).as_deref(), Some(family), "{value}");
        }
        assert_eq!(pango_family("''"), None);
    }

    #[test]
    fn kde_settings_name_family() {
        let settings = "[WM]\nfont=Wrong,9\n[General]\nfixed=JetBrains Mono,10,-1,5\nfont=Inter,10,-1,5,400\n[KDE]\n";
        assert_eq!(kde_family(settings, false).as_deref(), Some("Inter"));
        assert_eq!(
            kde_family(settings, true).as_deref(),
            Some("JetBrains Mono")
        );
        assert_eq!(kde_family("[KDE]\n", false).as_deref(), Some("Noto Sans"));
    }

    fn picked(family: &[Listed], face: GuiFontFace) -> (String, u32, u32) {
        let source = pick(family, face).unwrap();
        let path = source.path.to_str().unwrap().to_owned();
        (path, source.index, source.weight)
    }

    #[test]
    fn static_family_yields_nearest_normal_width_face() {
        let family: Vec<Listed> = [
            "0|180|0|75|/CondensedSemiBold.ttf",
            "0|80|0|100|/Regular.ttf",
            "0|200|0|100|/Bold.ttf",
            "0|80|100|100|/Italic.ttf",
            "0|200|100|100|/BoldItalic.ttf",
        ]
        .into_iter()
        .map(|line| Listed::parse(line).unwrap())
        .collect();
        for (face, file) in [
            (GuiFontFace::Light, "/Regular.ttf"),
            (GuiFontFace::Medium, "/Regular.ttf"),
            (GuiFontFace::SemiBold, "/Bold.ttf"),
            (GuiFontFace::Bold, "/Bold.ttf"),
            (GuiFontFace::Italic, "/Italic.ttf"),
        ] {
            assert_eq!(picked(&family, face).0, file, "{face:?}");
        }
    }

    #[test]
    fn variable_family_yields_requested_weight() {
        let family = [
            Listed::parse("2|[0 200]|0|[75 100]|/Variable|Font.ttc").unwrap(),
            Listed::parse("65538|80|0|100|/Variable|Font.ttc").unwrap(),
        ];
        for (face, weight) in [
            (GuiFontFace::Light, 300),
            (GuiFontFace::Medium, 500),
            (GuiFontFace::Bold, 700),
        ] {
            let file = "/Variable|Font.ttc".to_owned();
            assert_eq!(picked(&family, face), (file, 2, weight));
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod stand_in {
    use crate::{
        FaceSpec, FontId, GuiFontFace, TextStyle, layout_text, rich_text, set_system_fonts,
    };
    use crate::{layout_rich_text, measure_text_face};
    use skrifa::MetadataProvider;
    use skrifa::instance::{LocationRef, Size};

    fn capital_middle(face: GuiFontFace) -> f32 {
        let layout = layout_text("H", TextStyle::from_face(face, 100.0), None);
        let glyph = &layout.lines[0].glyphs[0];
        let font = skrifa::FontRef::new(glyph.font.file().bytes).unwrap();
        let height = font
            .glyph_metrics(Size::new(100.0), LocationRef::default())
            .bounds(skrifa::GlyphId::from(glyph.glyph_id))
            .unwrap()
            .y_max;
        layout.ascent - height * 0.5
    }

    #[test]
    fn capitals_sit_where_bundled_ones_do() {
        set_system_fonts(true);
        let (ours, theirs) = (GuiFontFace::Regular, GuiFontFace::Regular.on_system());
        assert_ne!(FontId::from(ours), FontId::from(theirs));
        assert!((capital_middle(ours) - capital_middle(theirs)).abs() < 0.01);
        let height =
            |face| layout_text("H", TextStyle::from_face(face, 100.0), None).aligned_height;
        assert!((height(ours) - height(theirs)).abs() < 0.01);
    }

    #[test]
    fn missing_letters_come_from_bundled_face() {
        set_system_fonts(true);
        let face = GuiFontFace::SemiBold.on_system();
        let layout = layout_text("aЖ語", TextStyle::from_face(face, 20.0), None);
        let glyphs = &layout.lines[0].glyphs;
        assert_eq!(glyphs[0].font, FontId::from(face));
        assert_eq!(glyphs[1].font, FontId::from(GuiFontFace::SemiBold));
        assert!(glyphs[2].font.face().is_none());
        assert!(glyphs.iter().all(|glyph| glyph.glyph_id != 0));
    }

    #[test]
    fn missing_style_uses_regular_and_missing_family_stays_bundled() {
        set_system_fonts(true);
        let bytes = |face: GuiFontFace| FontId::from(face).file().bytes.as_ptr();
        let regular = GuiFontFace::Regular.on_system();
        assert_eq!(bytes(GuiFontFace::Italic.on_system()), bytes(regular));
        assert_eq!(
            FontId::from(GuiFontFace::Mono.on_system()),
            FontId::from(GuiFontFace::Mono)
        );
    }

    #[test]
    fn system_spec_applies_to_rich_runs() {
        set_system_fonts(true);
        let rich = rich_text::parse("a<b>b</b>").unwrap();
        let fonts = |system| {
            let spec = FaceSpec {
                weight: 400,
                italic: false,
                mono: false,
                custom: None,
                system,
            };
            let style = TextStyle::from_face(spec.face(), 20.0);
            let layout = layout_rich_text(&rich, spec, style, None);
            [0, 1].map(|at| layout.lines[0].glyphs[at].font)
        };
        let (regular, bold) = (GuiFontFace::Regular, GuiFontFace::Bold);
        assert_eq!(fonts(false), [regular.into(), bold.into()]);
        assert_eq!(
            fonts(true),
            [regular.on_system().into(), bold.on_system().into()]
        );
    }

    #[test]
    fn measured_width_matches_layout() {
        set_system_fonts(true);
        let face = GuiFontFace::Bold.on_system();
        let measured = measure_text_face("AVATAR To", 20.0, 0.0, face)[0];
        let layout = layout_text("AVATAR To", TextStyle::from_face(face, 20.0), None);
        assert_eq!(measured, layout.lines[0].width.ceil());
        let separate: f32 = "AVATAR To"
            .chars()
            .map(|c| layout_text(&c.to_string(), TextStyle::from_face(face, 20.0), None).bounds[0])
            .sum();
        assert!(layout.lines[0].width < separate - 1.0, "no kerning");
    }
}
