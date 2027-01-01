use super::*;

fn runs(text: &RichText) -> Vec<(&str, RichStyle)> {
    text.runs
        .iter()
        .map(|run| (&text.content[run.range.clone()], run.style))
        .collect()
}

#[test]
fn tags_style_content_and_strip_markup() {
    let parsed = parse("a <b>bold</b> and <i>slanted</i>").unwrap();
    assert_eq!(parsed.content, "a bold and slanted");
    let styled = runs(&parsed);
    assert_eq!(styled[1].0, "bold");
    assert_eq!(styled[1].1.weight, Some(700));
    assert_eq!(styled[3].0, "slanted");
    assert_eq!(styled[3].1.italic, Some(true));
    assert_eq!(styled[2].1, RichStyle::default());
}

#[test]
fn nested_tags_inherit_and_restore() {
    let parsed =
        parse(r##"<font color="#ff0000">red <u>under <b>bold</b></u> red</font> plain"##).unwrap();
    let styled = runs(&parsed);
    assert_eq!(styled[0].0, "red ");
    assert_eq!(styled[0].1.color, Some([1.0, 0.0, 0.0]));
    assert_eq!(styled[1].0, "under ");
    assert!(styled[1].1.underline);
    assert_eq!(styled[2].0, "bold");
    assert!(styled[2].1.underline && styled[2].1.weight == Some(700));
    assert_eq!(styled[2].1.color, Some([1.0, 0.0, 0.0]));
    assert_eq!(styled[3].0, " red");
    assert!(!styled[3].1.underline);
    assert_eq!(styled[4], (" plain", RichStyle::default()));
}

#[test]
fn runs_cover_content() {
    let parsed = parse("x<b>y</b><i></i>z<u>w</u>").unwrap();
    let mut at = 0;
    for run in &parsed.runs {
        assert_eq!(run.range.start, at, "runs touch");
        assert!(run.range.end > run.range.start, "no empty runs");
        at = run.range.end;
    }
    assert_eq!(at, parsed.content.len(), "and cover everything");
}

#[test]
fn adjacent_runs_in_one_style_merge() {
    let parsed = parse("a&amp;b<b></b>c").unwrap();
    assert_eq!(parsed.content, "a&bc");
    assert_eq!(parsed.runs.len(), 1);
}

#[test]
fn colours_parse_in_three_spellings() {
    for markup in [
        r##"<font color="#f80">x</font>"##,
        r##"<font color="#FF8800">x</font>"##,
        r#"<font color="rgb(255, 136, 0)">x</font>"#,
        r#"<font color='rgb(255,136,0)'>x</font>"#,
    ] {
        let parsed = parse(markup).unwrap_or_else(|error| panic!("{markup}: {error}"));
        let color = parsed.runs[0].style.color.unwrap();
        assert!((color[0] - 1.0).abs() < 1e-6 && (color[1] - 136.0 / 255.0).abs() < 1e-6);
        assert_eq!(color[2], 0.0);
    }
}

#[test]
fn font_tag_attributes() {
    let parsed = parse(
        r#"<font weight="semibold" face="Mono" transparency="0.25">a</font><font weight="300">b</font>"#,
    )
    .unwrap();
    let style = parsed.runs[0].style;
    assert_eq!(style.weight, Some(600));
    assert_eq!(style.mono, Some(true));
    assert_eq!(style.transparency, Some(0.25));
    assert_eq!(parsed.runs[1].style.weight, Some(300));
}

#[test]
fn mark_tag_default_colour() {
    let parsed =
        parse(r##"<mark>a</mark><mark color="#000000" transparency="0.5">b</mark>"##).unwrap();
    assert!(parsed.runs[0].style.mark.is_some());
    let mark = parsed.runs[1].style.mark.unwrap();
    assert_eq!(mark.color, [0.0; 3]);
    assert_eq!(mark.transparency, 0.5);
    assert!(parsed.runs[1].style.decorated());
}

#[test]
fn entities_and_breaks_become_characters() {
    let parsed = parse("1 &lt; 2 &amp;&amp; 3 &gt; 2<br/>&quot;q&quot; &apos;&#65;&#x42;").unwrap();
    assert_eq!(parsed.content, "1 < 2 && 3 > 2\n\"q\" 'AB");
    assert_eq!(parse("a<br>b").unwrap().content, "a\nb");
    assert_eq!(parse("a<br />b").unwrap().content, "a\nb");
}

#[test]
fn bare_ampersand_or_angle_is_text() {
    assert_eq!(parse("a < b & c").unwrap().content, "a < b & c");
    assert_eq!(parse("x <3").unwrap().content, "x <3");
    assert_eq!(parse("&notanentity;").unwrap().content, "&notanentity;");
    assert_eq!(
        parse("fish & chips; done").unwrap().content,
        "fish & chips; done"
    );
}

#[test]
fn comments_dropped() {
    assert_eq!(parse("a<!-- <b>not a tag</b> -->b").unwrap().content, "ab");
}

#[test]
fn uppercase_tag() {
    let parsed = parse("say <uc>hello</uc> <uppercase>ßtraße</uppercase>").unwrap();
    assert_eq!(parsed.content, "say HELLO SSTRASSE");
}

#[test]
fn unsupported_reference_tags_accepted() {
    let parsed = parse(
        r##"<stroke color="#000" thickness="2">a</stroke><smallcaps>b</smallcaps><font size="40">c</font>"##,
    )
    .unwrap();
    assert_eq!(parsed.content, "abc");
}

#[test]
fn unclosed_trailing_tag_auto_closed() {
    let parsed = parse("<b>still bold").unwrap();
    assert_eq!(parsed.content, "still bold");
    assert_eq!(parsed.runs[0].style.weight, Some(700));
}

#[test]
fn invalid_markup_rejected() {
    for markup in [
        "<b>crossed <i>tags</b></i>",
        "stray </b>",
        "<blink>no</blink>",
        r#"<font colour="red">x</font>"#,
        r#"<font color="red">x</font>"#,
        r#"<font color=#fff>x</font>"#,
        r#"<font transparency="lots">x</font>"#,
        "<b",
        "<!-- never closed",
        r#"<b class="x">x</b>"#,
    ] {
        assert!(parse(markup).is_err(), "{markup:?} parsed");
    }
}

#[test]
fn quoted_angle_in_attribute() {
    let parsed = parse(r#"<font face="a>b">x</font>"#).unwrap();
    assert_eq!(parsed.content, "x");
}

#[test]
fn run_at_finds_run() {
    let parsed = parse("ab<b>cd</b>ef").unwrap();
    assert_eq!(parsed.run_at(0).unwrap().range, 0..2);
    assert_eq!(parsed.run_at(2).unwrap().range, 2..4);
    assert_eq!(parsed.run_at(5).unwrap().range, 4..6);
    assert_eq!(parsed.run_at(99).unwrap().range, 4..6);
    assert!(parsed.changes_faces());
    assert!(!parse("<u>x</u>").unwrap().changes_faces());
}

#[test]
fn escape_round_trips_through_parse() {
    let text = r#"if a < b and c > d then print("x & y") end"#;
    assert_eq!(parse(&escape(text)).unwrap().content, text);
}

#[test]
fn parse_cache_matches_fresh_parse() {
    let markup = "<b>cached</b> text";
    let first = parse_cached(markup).unwrap();
    let second = parse_cached(markup).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(*first, parse(markup).unwrap());
    assert!(parse_cached("<b>broken</i>").is_none());
    for index in 0..(CACHE_LIMIT * 2) {
        parse_cached(&format!("<i>{index}</i>"));
    }
    assert_eq!(parse_cached("<i>0</i>").unwrap().content, "0");
}

#[test]
fn long_log_parses_in_linear_time() {
    let line = r##"<font color="#ff5555"><b>ERROR:</b> World.Script:12: attempt to index nil</font><br/>"##;
    let markup = line.repeat(20_000);
    let started = std::time::Instant::now();
    let parsed = parse(&markup).unwrap();
    assert_eq!(parsed.content.matches('\n').count(), 20_000);
    assert!(started.elapsed().as_secs_f32() < 5.0);
}

#[test]
fn links_preserve_order_and_hrefs() {
    let parsed = parse(
        r#"See <a href="https://a.example/?x=1&amp;y=2"><u>one</u></a> and <a href="b">two</a>."#,
    )
    .unwrap();
    assert_eq!(parsed.content, "See one and two.");
    assert_eq!(parsed.links, ["https://a.example/?x=1&y=2", "b"]);
    assert_eq!(parsed.link_at(0), None);
    assert_eq!(parsed.link_at(4), Some(1));
    assert_eq!(parsed.link_at(12), Some(2));
    let underlined = parsed.run_at(5).unwrap().style;
    assert!(underlined.underline && underlined.link == Some(1));
    assert!(parse("<a>no href</a>").is_err());
    assert!(parse(r#"<a href="x" target="y">bad</a>"#).is_err());
}

#[test]
fn images_count_as_single_characters() {
    let parsed =
        parse(r#"go <b>now <img src="example://a.png" alt=":rocket:"/></b><img src='b.png'>!"#)
            .unwrap();
    assert_eq!(parsed.content, "go now \u{FFFC}\u{FFFC}!");
    let styled = runs(&parsed);
    assert_eq!(styled[2].0, "\u{FFFC}");
    assert_eq!(styled[2].1.image, Some(1));
    assert_eq!(
        styled[2].1.weight,
        Some(700),
        "an image keeps the style around it"
    );
    assert_eq!(styled[3].1.image, Some(2), "two images are two runs");
    assert_eq!(styled[4], ("!", RichStyle::default()));
    assert_eq!(parsed.images[0].src, "example://a.png");
    assert_eq!(parsed.image_at("go now ".len()).unwrap().alt, ":rocket:");
    assert_eq!(parsed.image_at(0), None);
    assert_eq!(parsed.plain(), "go now :rocket:!");
}

#[test]
fn image_sizes_rect_and_tint() {
    let parsed = parse(
        r##"<img src="s" width="24"/><img src="s" height="1.5em"/><img src="s" width="20px" height="10" rect="72, 0, 72, 72" color="#ff0000" transparency="0.5"/>"##,
    )
    .unwrap();
    let [plain, tall, cell] = [&parsed.images[0], &parsed.images[1], &parsed.images[2]];
    assert_eq!(plain.size(16.0), [24.0, 24.0], "one size makes a square");
    assert_eq!(tall.size(16.0), [24.0, 24.0]);
    assert_eq!(tall.size(20.0), [30.0, 30.0], "em follows the text size");
    assert_eq!(cell.size(16.0), [20.0, 10.0]);
    assert_eq!(cell.rect, Some([72.0, 0.0, 72.0, 72.0]));
    assert_eq!(cell.color, [1.0, 0.0, 0.0]);
    assert_eq!(cell.transparency, 0.5);
    assert_eq!(
        parse(r#"<img src="s"/>"#).unwrap().images[0].size(14.0),
        [14.0, 14.0],
        "1em by default"
    );
}

#[test]
fn invalid_images_rejected() {
    for markup in [
        r#"<img/>"#,
        r#"<img src=""/>"#,
        r#"<img src="s" width="wide"/>"#,
        r#"<img src="s" width="-2"/>"#,
        r#"<img src="s" rect="1,2,3"/>"#,
        r#"<img src="s" rect="0,0,0,4"/>"#,
        r#"<img src="s" size="3"/>"#,
        r#"<img src="s"></img>"#,
    ] {
        assert!(parse(markup).is_err(), "{markup} is refused");
    }
}

#[test]
fn copied_pictures_read_as_alt_text() {
    let parsed = parse(r#"go <img src="s" alt=":rocket:"/> now"#).unwrap();
    let picture = "go ".len();
    let after = picture + IMAGE.len_utf8();
    assert_eq!(
        parsed.plain_between(0, parsed.content.len()),
        "go :rocket: now"
    );
    assert_eq!(
        parsed.plain_between(picture, after),
        ":rocket:",
        "the picture alone"
    );
    assert_eq!(
        parsed.plain_between(after, parsed.content.len()),
        " now",
        "after it"
    );
    assert_eq!(parsed.plain_between(0, 2), "go");
}
