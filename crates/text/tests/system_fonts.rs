#![cfg(any(windows, target_os = "macos"))]

use asterune_text::{FontId, GuiFontFace, measure_text_face, set_system_fonts};

const LINE: &str = "The quick brown fox";

#[test]
fn switching_fonts_remeasures_interface_text_only() {
    let interface = || measure_text_face(LINE, 40.0, 0.0, GuiFontFace::Regular.on_system())[0];
    let game = || measure_text_face(LINE, 40.0, 0.0, GuiFontFace::Regular)[0];
    let bundled = game();
    assert_eq!(interface(), bundled);

    set_system_fonts(true);
    assert_ne!(interface(), bundled);
    assert_eq!(game(), bundled);
    let drawn = FontId::from(GuiFontFace::Regular.on_system());
    let file = drawn.file().bytes.as_ptr();

    set_system_fonts(false);
    assert_eq!(interface(), bundled);
    assert_eq!(drawn.file().bytes.as_ptr(), file);
}
