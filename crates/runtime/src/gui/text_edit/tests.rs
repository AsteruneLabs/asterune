use super::*;

fn at(position: usize) -> Caret {
    Caret {
        position,
        anchor: None,
    }
}

fn edit(text: &str, caret: Caret, edit: Edit, insert: &str) -> (String, Caret) {
    let mut owned = text.to_owned();
    let caret = apply(&mut owned, caret, edit, insert);
    (owned, caret)
}

#[test]
fn insert_and_delete_at_caret() {
    let (text, caret) = edit("helo", at(3), Edit::Insert, "l");
    assert_eq!(text, "hello");
    assert_eq!(caret.position, 4);

    let (text, caret) = edit("hello", at(3), Edit::Backspace { word: false }, "");
    assert_eq!(text, "helo");
    assert_eq!(caret.position, 2);

    let (text, caret) = edit("hello", at(0), Edit::Delete { word: false }, "");
    assert_eq!(text, "ello");
    assert_eq!(caret.position, 0);
}

#[test]
fn selection_is_replaced_and_collapses_to_edge() {
    let selected = Caret {
        position: 5,
        anchor: Some(2),
    };
    let (text, caret) = edit("abcdefg", selected, Edit::Insert, "X");
    assert_eq!(text, "abXfg");
    assert_eq!(caret.position, 3);
    assert_eq!(caret.anchor, None);

    let (text, caret) = edit("abcdefg", selected, Edit::Backspace { word: false }, "");
    assert_eq!(text, "abfg");
    assert_eq!(caret.position, 2);

    let (_, caret) = edit(
        "abcdefg",
        selected,
        Edit::Left {
            word: false,
            extend: false,
        },
        "",
    );
    assert_eq!(
        (caret.position, caret.anchor),
        (2, None),
        "left goes to the start"
    );
    let (_, caret) = edit(
        "abcdefg",
        selected,
        Edit::Right {
            word: false,
            extend: false,
        },
        "",
    );
    assert_eq!(
        (caret.position, caret.anchor),
        (5, None),
        "right to the end"
    );
}

#[test]
fn shift_extends_and_shrinks_selection() {
    let (_, caret) = edit(
        "abcdef",
        at(3),
        Edit::Right {
            word: false,
            extend: true,
        },
        "",
    );
    assert_eq!((caret.position, caret.anchor), (4, Some(3)));
    let (_, caret) = edit(
        "abcdef",
        caret,
        Edit::Left {
            word: false,
            extend: true,
        },
        "",
    );
    assert_eq!(
        (caret.position, caret.anchor),
        (3, None),
        "back onto the anchor is nothing selected"
    );
}

#[test]
fn word_movement_stops_at_punctuation() {
    let source = "player.Character:Move()";
    let end = source.len();
    let (_, caret) = edit(
        source,
        at(end),
        Edit::Left {
            word: true,
            extend: false,
        },
        "",
    );
    assert_eq!(&source[caret.position..], "Move()");
    let (_, caret) = edit(
        source,
        caret,
        Edit::Left {
            word: true,
            extend: false,
        },
        "",
    );
    assert_eq!(&source[caret.position..], "Character:Move()");

    let (text, _) = edit(source, at(end), Edit::Backspace { word: true }, "");
    assert_eq!(text, "player.Character:");
}

#[test]
fn vertical_movement_preserves_column() {
    let text = "alpha\nbe\ngamma";
    let (_, caret) = edit(text, at(4), Edit::Down { extend: false }, "");
    assert_eq!(caret.position, 8, "clamped to the end of the short line");
    let (_, caret) = edit(text, caret, Edit::Down { extend: false }, "");
    assert_eq!(
        &text[caret.position..],
        "mma",
        "and back out to the column on a long one"
    );

    let (_, caret) = edit(text, at(0), Edit::Up { extend: false }, "");
    assert_eq!(
        caret.position, 0,
        "up from the first line goes to the start"
    );
    let (_, caret) = edit(text, at(text.len()), Edit::Down { extend: false }, "");
    assert_eq!(
        caret.position,
        text.len(),
        "and down from the last to the end"
    );
}

#[test]
fn home_and_end_move_by_line_and_document() {
    let text = "alpha\nbeta";
    let (_, caret) = edit(text, at(8), Edit::LineStart { extend: false }, "");
    assert_eq!(caret.position, 6);
    let (_, caret) = edit(text, at(7), Edit::LineEnd { extend: false }, "");
    assert_eq!(caret.position, text.len());
    let (_, caret) = edit(text, at(7), Edit::DocumentStart { extend: false }, "");
    assert_eq!(caret.position, 0);

    let (_, caret) = edit(text, at(0), Edit::SelectAll, "");
    assert_eq!(caret.selection(), Some((0, text.len())));
}

#[test]
fn caret_clamps_to_char_boundary() {
    let text = "héllo";
    assert_eq!(clamp(text, 2), 1, "inside the é");
    assert_eq!(clamp(text, 900), text.len());

    let (text, caret) = edit("héllo", at(2), Edit::Insert, "!");
    assert_eq!(text, "h!éllo");
    assert_eq!(caret.position, 2);

    let (text, _) = edit("héllo", at(3), Edit::Backspace { word: false }, "");
    assert_eq!(text, "hllo", "one character, not one byte");
}

#[test]
fn insertion_respects_max_chars() {
    let full = "x".repeat(MAX_CHARS);
    let (text, _) = edit(&full, at(0), Edit::Insert, "more");
    assert_eq!(text.chars().count(), MAX_CHARS);
    let almost = "é".repeat(MAX_CHARS - 1);
    let (text, _) = edit(&almost, at(0), Edit::Insert, "ab");
    assert_eq!(text.chars().count(), MAX_CHARS);
}

#[test]
fn text_box_accepts_long_script() {
    let script = "print('hello')\n".repeat(400);
    let caret = Caret {
        position: script.len(),
        anchor: None,
    };
    let (text, _) = edit(&script, caret, Edit::Insert, "-- more");
    assert!(text.ends_with("-- more"));
}

#[test]
fn double_click_selects_word() {
    let text = "local part = world:FindFirstChild(\"Base\")\nnext";
    let word = |index| {
        let (start, end) = super::word_at(text, index);
        &text[start..end]
    };
    assert_eq!(word(2), "local");
    assert_eq!(word(0), "local");
    assert_eq!(word(5), "local", "just past the end still takes the word");
    assert_eq!(word(8), "part");
    assert_eq!(word(18), "world", "the boundary after a word belongs to it");
    assert_eq!(word(25), "FindFirstChild");
    let (start, end) = super::word_at("a :: b", 3);
    assert_eq!(&"a :: b"[start..end], "::", "punctuation selects as a run");
    assert_eq!(word(text.len()), "next");
    let newline = text.find('\n').unwrap();
    assert_eq!(word(newline), "\")", "a word never runs over a line end");
    assert_eq!(super::word_at("", 0), (0, 0));
}

#[test]
fn triple_click_selects_line() {
    let text = "one\ntwo\nthree";
    assert_eq!(super::line_at(text, 5), (4, 8));
    assert_eq!(super::line_at(text, 0), (0, 4));
    assert_eq!(super::line_at(text, text.len()), (8, text.len()));
}
