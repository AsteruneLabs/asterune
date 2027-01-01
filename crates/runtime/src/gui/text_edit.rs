use asterune_core_types::text::{
    next_grapheme_boundary as next, previous_grapheme_boundary as previous,
};

use super::TextBoxProperties;
pub use asterune_core_types::text::clamp_text_index as clamp;

pub const MAX_CHARS: usize = super::MAX_TEXT_CHARS;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Caret {
    pub position: usize,
    pub anchor: Option<usize>,
}

impl Caret {
    pub fn read(properties: &TextBoxProperties, text: &str) -> Self {
        Self {
            position: clamp(text, properties.cursor_position),
            anchor: properties
                .selection_start
                .map(|anchor| clamp(text, anchor))
                .filter(|anchor| *anchor != clamp(text, properties.cursor_position)),
        }
    }

    pub fn write(self, properties: &mut TextBoxProperties) {
        properties.cursor_position = self.position;
        properties.selection_start = self.anchor;
    }

    pub fn selection(self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.position {
            return None;
        }
        Some((anchor.min(self.position), anchor.max(self.position)))
    }

    pub fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            let anchor = self.anchor.unwrap_or(self.position);
            self.anchor = if anchor == to { None } else { Some(anchor) };
        } else {
            self.anchor = None;
        }
        self.position = to;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edit {
    Insert,
    Backspace { word: bool },
    Delete { word: bool },
    Left { word: bool, extend: bool },
    Right { word: bool, extend: bool },
    Up { extend: bool },
    Down { extend: bool },
    LineStart { extend: bool },
    LineEnd { extend: bool },
    DocumentStart { extend: bool },
    DocumentEnd { extend: bool },
    SelectAll,
}

pub fn apply(text: &mut String, caret: Caret, edit: Edit, insert: &str) -> Caret {
    let mut caret = Caret {
        position: clamp(text, caret.position),
        anchor: caret.anchor.map(|anchor| clamp(text, anchor)),
    };
    match edit {
        Edit::Insert => {
            delete_selection(text, &mut caret);
            let value: String = if text.len() + insert.len() <= MAX_CHARS {
                insert.to_owned()
            } else {
                let room = MAX_CHARS.saturating_sub(text.chars().count());
                insert.chars().take(room).collect()
            };
            if value.is_empty() {
                return caret;
            }
            text.insert_str(caret.position, &value);
            caret.position += value.len();
            caret.anchor = None;
        }
        Edit::Backspace { word } => {
            if delete_selection(text, &mut caret) {
                return caret;
            }
            let from = if word {
                word_left(text, caret.position)
            } else {
                previous(text, caret.position)
            };
            if from < caret.position {
                text.replace_range(from..caret.position, "");
                caret.position = from;
            }
        }
        Edit::Delete { word } => {
            if delete_selection(text, &mut caret) {
                return caret;
            }
            let to = if word {
                word_right(text, caret.position)
            } else {
                next(text, caret.position)
            };
            if to > caret.position {
                text.replace_range(caret.position..to, "");
            }
        }
        Edit::Left { word, extend } => {
            let to = match (extend, caret.selection()) {
                (false, Some((start, _))) if !word => start,
                _ => {
                    if word {
                        word_left(text, caret.position)
                    } else {
                        previous(text, caret.position)
                    }
                }
            };
            caret.move_to(to, extend);
        }
        Edit::Right { word, extend } => {
            let to = match (extend, caret.selection()) {
                (false, Some((_, end))) if !word => end,
                _ => {
                    if word {
                        word_right(text, caret.position)
                    } else {
                        next(text, caret.position)
                    }
                }
            };
            caret.move_to(to, extend);
        }
        Edit::Up { extend } => {
            let to = vertical(text, caret.position, -1);
            caret.move_to(to, extend);
        }
        Edit::Down { extend } => {
            let to = vertical(text, caret.position, 1);
            caret.move_to(to, extend);
        }
        Edit::LineStart { extend } => {
            let to = line_start(text, caret.position);
            caret.move_to(to, extend);
        }
        Edit::LineEnd { extend } => {
            let to = line_end(text, caret.position);
            caret.move_to(to, extend);
        }
        Edit::DocumentStart { extend } => caret.move_to(0, extend),
        Edit::DocumentEnd { extend } => {
            let end = text.len();
            caret.move_to(end, extend);
        }
        Edit::SelectAll => {
            caret.anchor = if text.is_empty() { None } else { Some(0) };
            caret.position = text.len();
        }
    }
    caret
}

pub fn selected<'a>(text: &'a str, properties: &TextBoxProperties) -> Option<&'a str> {
    let (start, end) = selected_range(text, properties)?;
    text.get(start..end)
}

pub fn selected_range(text: &str, properties: &TextBoxProperties) -> Option<(usize, usize)> {
    Caret::read(properties, text).selection()
}

fn delete_selection(text: &mut String, caret: &mut Caret) -> bool {
    let Some((start, end)) = caret.selection() else {
        return false;
    };
    text.replace_range(start..end, "");
    caret.position = start;
    caret.anchor = None;
    true
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn word_left(text: &str, index: usize) -> usize {
    let mut at = clamp(text, index);
    while at > 0 {
        let previous_at = previous(text, at);
        let character = text[previous_at..at].chars().next().unwrap_or(' ');
        if is_word(character) {
            break;
        }
        at = previous_at;
    }
    while at > 0 {
        let previous_at = previous(text, at);
        let character = text[previous_at..at].chars().next().unwrap_or(' ');
        if !is_word(character) {
            break;
        }
        at = previous_at;
    }
    at
}

fn word_right(text: &str, index: usize) -> usize {
    let mut at = clamp(text, index);
    while at < text.len() {
        let character = text[at..].chars().next().unwrap_or(' ');
        if is_word(character) {
            break;
        }
        at += character.len_utf8();
    }
    while at < text.len() {
        let character = text[at..].chars().next().unwrap_or(' ');
        if !is_word(character) {
            break;
        }
        at += character.len_utf8();
    }
    at
}

pub fn word_at(text: &str, index: usize) -> (usize, usize) {
    let index = clamp(text, index);
    let after = text[index..]
        .chars()
        .next()
        .filter(|character| *character != '\n');
    let before = text[..index]
        .chars()
        .next_back()
        .filter(|character| *character != '\n');
    let class = |character: char| {
        if is_word(character) {
            0
        } else if character.is_whitespace() {
            1
        } else {
            2
        }
    };
    let Some(probe) = (match (before, after) {
        (Some(left), Some(right)) if is_word(left) && !is_word(right) => Some(left),
        (_, Some(right)) => Some(right),
        (Some(left), None) => Some(left),
        (None, None) => None,
    }) else {
        return (index, index);
    };
    let wanted = class(probe);
    let mut start = index;
    while let Some(character) = text[..start].chars().next_back() {
        if character == '\n' || class(character) != wanted {
            break;
        }
        start -= character.len_utf8();
    }
    let mut end = index;
    while let Some(character) = text[end..].chars().next() {
        if character == '\n' || class(character) != wanted {
            break;
        }
        end += character.len_utf8();
    }
    (start, end)
}

pub fn line_at(text: &str, index: usize) -> (usize, usize) {
    let start = line_start(text, index);
    let end = line_end(text, index);
    (start, if end < text.len() { end + 1 } else { end })
}

pub fn line_start(text: &str, index: usize) -> usize {
    let index = clamp(text, index);
    text[..index].rfind('\n').map_or(0, |at| at + 1)
}

pub fn line_end(text: &str, index: usize) -> usize {
    let index = clamp(text, index);
    text[index..].find('\n').map_or(text.len(), |at| index + at)
}

fn vertical(text: &str, index: usize, direction: i32) -> usize {
    let index = clamp(text, index);
    let start = line_start(text, index);
    let column = text[start..index].chars().count();
    let target_start = if direction < 0 {
        if start == 0 {
            return 0;
        }
        line_start(text, start - 1)
    } else {
        let end = line_end(text, index);
        if end >= text.len() {
            return text.len();
        }
        end + 1
    };
    let target_end = line_end(text, target_start);
    let mut at = target_start;
    for _ in 0..column {
        if at >= target_end {
            break;
        }
        at = next(text, at);
    }
    at.min(target_end)
}

#[cfg(test)]
mod tests;
