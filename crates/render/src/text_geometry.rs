use std::ops::Range;

use asterune_runtime::gui;
use asterune_runtime::gui::{
    GuiClipRect, TextBoxProperties, TextContent, TextProperties, TextXAlignment, TextYAlignment,
};
use asterune_text::rich_text::RichText;
use asterune_text::{self as text_metrics, FaceSpec, Faces, TextStyle};

pub fn box_content<'a>(
    text: &'a TextProperties,
    text_box: Option<&TextBoxProperties>,
    focused: bool,
) -> TextContent<'a> {
    match text_box {
        Some(properties) if properties.text_editable && focused => TextContent::Plain(&text.text),
        _ => text.content(),
    }
}

pub struct TextGeometry<'a> {
    text: &'a str,
    rich: Option<&'a RichText>,
    style: TextStyle,
    spec: FaceSpec,
    lines: Option<Vec<Range<usize>>>,
    x_alignment: TextXAlignment,
    y_alignment: TextYAlignment,
    rect: [f32; 4],
    scroll_x: f32,
}

impl<'a> TextGeometry<'a> {
    pub fn new(
        content: &'a TextContent<'a>,
        properties: &TextProperties,
        point_size: f32,
        rect: [f32; 4],
    ) -> Self {
        let text = content.as_str();
        let style = TextStyle::from_face(properties.face(), point_size)
            .with_tracking(properties.letter_spacing, properties.line_height);
        let spec = properties.face_spec();
        let faces = match content.rich() {
            Some(rich) => Faces::Rich { spec, rich },
            None => Faces::Uniform(style.face),
        };
        let wrap = properties.text_wrapped.then_some(rect[2]);
        let single = wrap.is_none()
            && text.is_ascii()
            && !text
                .bytes()
                .any(|byte| matches!(byte, b'\n' | b'\r' | 0x0b | 0x0c));
        let lines = (!single).then(|| text_metrics::line_ranges(text, style, faces, wrap));
        Self {
            text,
            rich: content.rich(),
            style,
            spec,
            lines,
            x_alignment: properties.text_x_alignment,
            y_alignment: properties.text_y_alignment,
            rect,
            scroll_x: 0.0,
        }
    }

    pub fn style(&self) -> TextStyle {
        self.style
    }

    pub fn faces(&self) -> Faces<'a> {
        match self.rich {
            Some(rich) => Faces::Rich {
                spec: self.spec,
                rich,
            },
            None => Faces::Uniform(self.style.face),
        }
    }

    pub fn pitch(&self) -> f32 {
        text_metrics::gui_line_step(self.style.size(), self.style.line_height)
    }

    pub fn line_box(&self) -> f32 {
        text_metrics::gui_line_box(self.style.face, self.style.size())
    }

    pub fn line_count(&self) -> usize {
        self.lines.as_ref().map_or(1, Vec::len)
    }

    pub fn line_of(&self, index: usize) -> usize {
        self.lines.as_ref().map_or(0, |lines| {
            lines
                .partition_point(|line| line.start <= index)
                .saturating_sub(1)
        })
    }

    pub fn line_bytes(&self, line: usize) -> Range<usize> {
        self.lines.as_ref().map_or(0..self.text.len(), |lines| {
            lines[line.min(lines.len() - 1)].clone()
        })
    }

    pub fn line_width(&self, line: usize) -> f32 {
        let range = self.line_bytes(line);
        text_metrics::advance_between(self.text, range.start, range.end, self.style, self.faces())
    }

    pub fn top(&self) -> f32 {
        let block = (self.line_count() as f32 - 1.0) * self.pitch() + self.line_box();
        match self.y_alignment {
            TextYAlignment::Top => 0.0,
            TextYAlignment::Center => (self.rect[3] - block) * 0.5,
            TextYAlignment::Bottom => self.rect[3] - block,
        }
    }

    pub fn line_y(&self, line: usize) -> f32 {
        self.rect[1] + self.top() + line as f32 * self.pitch()
    }

    pub fn line_x(&self, line: usize) -> f32 {
        let leading = match self.x_alignment {
            TextXAlignment::Left => 0.0,
            TextXAlignment::Center => (self.rect[2] - self.line_width(line)) * 0.5,
            TextXAlignment::Right => self.rect[2] - self.line_width(line),
        };
        self.rect[0] + leading - self.scroll_x
    }

    pub fn caret(&self, index: usize) -> (f32, usize) {
        let index = gui::clamp_text_index(self.text, index);
        let line = self.line_of(index);
        let range = self.line_bytes(line);
        let advance = text_metrics::caret_advance_between(
            self.text,
            range.start,
            range.end,
            index,
            self.style,
            self.faces(),
        );
        (self.line_x(line) + advance, line)
    }

    pub fn selection_spans(&self, line: usize, from: usize, to: usize) -> Vec<[f32; 2]> {
        let range = self.line_bytes(line);
        let x = self.line_x(line);
        text_metrics::selection_between(
            self.text,
            range.start,
            range.end,
            from,
            to,
            self.style,
            self.faces(),
        )
        .into_iter()
        .map(|[left, right]| [x + left, x + right])
        .collect()
    }

    pub fn index_at(&self, x: f32, y: f32) -> usize {
        if self.text.is_empty() {
            return 0;
        }
        let line = ((y - self.rect[1] - self.top()) / self.pitch()).floor();
        let line = (line.max(0.0) as usize).min(self.line_count() - 1);
        let range = self.line_bytes(line);
        text_metrics::index_at_advance_between(
            self.text,
            range.start,
            range.end,
            x - self.line_x(line),
            self.style,
            self.faces(),
        )
    }

    pub fn scroll_single_line(&mut self, caret: Option<usize>) {
        if self.line_count() != 1 {
            return;
        }
        let advance = self.line_width(0);
        let width = self.rect[2];
        self.scroll_x = 0.0;
        self.scroll_x = match caret {
            Some(caret) => {
                let (x, _) = self.caret(caret);
                (x - self.rect[0] - width + 2.0).max(0.0).min(advance)
            }
            None => (advance - width).max(0.0),
        };
    }

    pub fn scroll_x(&self) -> f32 {
        self.scroll_x
    }

    pub fn visible_lines(&self, clip: Option<GuiClipRect>) -> Range<usize> {
        let count = self.line_count();
        let Some(clip) = clip else {
            return 0..count;
        };
        let origin = self.rect[1] + self.top();
        let pitch = self.pitch();
        let first = ((clip.y - origin) / pitch).floor() - 1.0;
        let last = ((clip.y + clip.h - origin) / pitch).ceil() + 1.0;
        let first = first.clamp(0.0, count as f32) as usize;
        let last = (last.max(0.0) as usize).min(count);
        first..last.max(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn properties(text: &str) -> TextProperties {
        let mut properties = TextProperties::new(text);
        properties.text_size = 14.0;
        properties.font_size = 14;
        properties.font_mono = true;
        properties.text_x_alignment = TextXAlignment::Left;
        properties.text_y_alignment = TextYAlignment::Top;
        properties
    }

    #[test]
    fn line_positions_use_layout_pitch() {
        let text = (0..60)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let properties = properties(&text);
        let content = properties.content();
        let geometry = TextGeometry::new(&content, &properties, 14.0, [10.0, 20.0, 400.0, 900.0]);
        let layout = text_metrics::layout_text(&text, geometry.style(), None);
        assert_eq!(geometry.pitch(), layout.line_step);
        let forty = geometry.line_bytes(40).start;
        let (_, line) = geometry.caret(forty);
        assert_eq!(line, 40);
        assert_eq!(geometry.line_y(40), 20.0 + 40.0 * layout.line_step);
        let hit = geometry.index_at(12.0, geometry.line_y(40) + geometry.pitch() * 0.5);
        assert_eq!(geometry.line_of(hit), 40);
    }

    #[test]
    fn click_outside_text_clamps() {
        let properties = properties("alpha\nbeta");
        let content = properties.content();
        let geometry = TextGeometry::new(&content, &properties, 14.0, [0.0, 0.0, 400.0, 100.0]);
        assert_eq!(geometry.index_at(-50.0, -50.0), 0);
        assert_eq!(geometry.index_at(1000.0, 1000.0), "alpha\nbeta".len());
        assert_eq!(
            geometry.index_at(1000.0, 1.0),
            5,
            "the end of the first line"
        );
    }

    #[test]
    fn rich_box_measures_run_faces() {
        let mut properties = properties("<b>ERROR:</b> nil");
        properties.rich_text = true;
        properties.font_mono = false;
        let mut text_box = TextBoxProperties {
            text_editable: false,
            ..TextBoxProperties::default()
        };
        let content = box_content(&properties, Some(&text_box), true);
        assert_eq!(content.as_str(), "ERROR: nil");
        let geometry = TextGeometry::new(&content, &properties, 14.0, [0.0, 0.0, 400.0, 40.0]);
        let (bold_end, _) = geometry.caret(6);
        let plain = text_metrics::line_advance_width(
            "ERROR:",
            14.0,
            text_metrics::GuiFontFace::Regular,
            0.0,
        );
        assert!(
            bold_end > plain,
            "the bold run is wider than the same letters regular"
        );
        assert_eq!(geometry.index_at(bold_end + 0.2, 5.0), 6);

        text_box.text_editable = true;
        assert_eq!(
            box_content(&properties, Some(&text_box), true).as_str(),
            "<b>ERROR:</b> nil"
        );
        assert_eq!(
            box_content(&properties, Some(&text_box), false).as_str(),
            "ERROR: nil"
        );
    }

    #[test]
    fn visible_lines_limited_to_clip() {
        let text = vec!["x"; 1000].join("\n");
        let properties = properties(&text);
        let content = properties.content();
        let geometry =
            TextGeometry::new(&content, &properties, 14.0, [0.0, -5000.0, 400.0, 20000.0]);
        let clip = GuiClipRect {
            x: 0.0,
            y: 0.0,
            w: 400.0,
            h: 200.0,
        };
        let visible = geometry.visible_lines(Some(clip));
        let pitch = geometry.pitch();
        assert!(visible.start as f32 * pitch <= 5000.0);
        assert!((visible.end as f32) * pitch >= 5200.0);
        assert!(visible.len() < 20, "{visible:?}");
    }

    #[test]
    fn single_line_field_scrolls_to_caret() {
        let text = "a field holding far more than fits in the box it is drawn in";
        let mut properties = properties(text);
        properties.font_mono = true;
        let content = properties.content();
        let mut geometry = TextGeometry::new(&content, &properties, 14.0, [0.0, 0.0, 120.0, 24.0]);
        geometry.scroll_single_line(Some(text.len()));
        let (x, _) = geometry.caret(text.len());
        assert!(
            x <= 120.0 && x > 100.0,
            "the caret at the end is in view: {x}"
        );
        geometry.scroll_single_line(Some(0));
        assert_eq!(geometry.scroll_x(), 0.0);
    }

    #[test]
    fn right_to_left_caret_starts_at_right() {
        let text = "שלום עולם";
        let mut properties = properties(text);
        properties.font_mono = false;
        let content = properties.content();
        let geometry = TextGeometry::new(&content, &properties, 14.0, [0.0, 0.0, 400.0, 24.0]);
        let width = geometry.line_width(0);
        let (start, _) = geometry.caret(0);
        let (end, _) = geometry.caret(text.len());
        assert!((start - width).abs() < 0.01, "{start} vs {width}");
        assert!(end.abs() < 0.01, "{end}");
        let second = text.find('ל').unwrap();
        let (x, _) = geometry.caret(second);
        assert!(x < start && x > end);
        assert_eq!(geometry.index_at(x, 5.0), second);
        assert_eq!(geometry.index_at(width + 20.0, 5.0), 0);
        assert_eq!(geometry.index_at(-20.0, 5.0), text.len());
        let spans = geometry.selection_spans(0, 0, second);
        assert_eq!(spans.len(), 1);
        assert!(spans[0][0] >= x - 0.01 && (spans[0][1] - width).abs() < 0.01);
    }

    #[test]
    fn ideographs_wrap_inside_box() {
        let text = "これは折り返しのテストです";
        let mut properties = properties(text);
        properties.font_mono = false;
        properties.text_wrapped = true;
        let content = properties.content();
        let geometry = TextGeometry::new(&content, &properties, 14.0, [0.0, 0.0, 60.0, 200.0]);
        assert!(geometry.line_count() >= 3, "{}", geometry.line_count());
        let last = text.len();
        let (_, line) = geometry.caret(last);
        assert_eq!(line, geometry.line_count() - 1);
    }
}
