use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    pub const fn empty(at: u32) -> Self {
        Self { start: at, end: at }
    }

    pub fn cover(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    pub fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(self) -> bool {
        self.end <= self.start
    }

    pub fn touches(self, offset: u32) -> bool {
        self.start <= offset && offset <= self.end
    }

    pub fn contains(self, offset: u32) -> bool {
        self.start <= offset && offset < self.end
    }

    pub fn encloses(self, other: Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }

    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize,
)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

impl Position {
    pub const fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug, Default)]
pub struct LineIndex {
    starts: Vec<u32>,
    len: u32,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let bytes = text.as_bytes();
        let mut starts = Vec::with_capacity(bytes.len() / 32 + 1);
        starts.push(0);
        let mut i = 0;
        let len = bytes.len();
        const LOW: u64 = 0x7F7F_7F7F_7F7F_7F7F;
        const NL: u64 = 0x0A0A_0A0A_0A0A_0A0A;
        while i + 8 <= len {
            let word = u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
            let x = word ^ NL;
            let mut m = !(((x & LOW) + LOW) | x | LOW);
            while m != 0 {
                let offset = (m.trailing_zeros() >> 3) as usize;
                starts.push((i + offset + 1) as u32);
                m &= m - 1;
            }
            i += 8;
        }
        while i < len {
            if bytes[i] == b'\n' {
                starts.push(i as u32 + 1);
            }
            i += 1;
        }
        Self {
            starts,
            len: len as u32,
        }
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    pub fn line_start(&self, line: u32) -> u32 {
        self.starts.get(line as usize).copied().unwrap_or(self.len)
    }

    pub fn line_end(&self, line: u32) -> u32 {
        match self.starts.get(line as usize + 1) {
            Some(next) => next - 1,
            None => self.len,
        }
    }

    pub fn position(&self, offset: u32) -> Position {
        let offset = offset.min(self.len);
        let line = match self.starts.binary_search(&offset) {
            Ok(line) => line,
            Err(next) => next - 1,
        };
        Position {
            line: line as u32,
            column: offset - self.starts[line],
        }
    }

    pub fn offset(&self, position: Position) -> u32 {
        let start = self.line_start(position.line);
        let end = self.line_end(position.line);
        (start + position.column).min(end.max(start))
    }

    pub fn range(&self, span: Span) -> Range {
        Range {
            start: self.position(span.start),
            end: self.position(span.end),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_round_trip() {
        let text = "local a\nlocal bb\n\nreturn";
        let index = LineIndex::new(text);
        assert_eq!(index.line_count(), 4);
        assert_eq!(index.position(0), Position::new(0, 0));
        assert_eq!(index.position(8), Position::new(1, 0));
        assert_eq!(index.position(17), Position::new(2, 0));
        assert_eq!(index.position(18), Position::new(3, 0));
        assert_eq!(index.offset(Position::new(1, 6)), 14);
        assert_eq!(
            index.offset(Position::new(1, 99)),
            16,
            "clamped to the line"
        );
        assert_eq!(index.line_end(0), 7);
        assert_eq!(index.line_end(3), text.len() as u32);
    }

    #[test]
    fn line_index_finds_newlines_across_words() {
        let cases = [
            "",
            "\n",
            "1234567",
            "1234567\n",
            "12345678\n",
            "\n\n\n\n\n\n\n\n",
            "0123456\n89abcde\nf",
            "\n\x0b234567",
            "\u{8a}\u{8b}\n\x0b\n\n\x0a\x0b",
            "a\nb\nc\nd\ne\nf\ng\nh\ni\nj",
        ];
        for text in cases {
            let index = LineIndex::new(text);
            let mut expected = vec![0u32];
            for (i, b) in text.bytes().enumerate() {
                if b == b'\n' {
                    expected.push((i + 1) as u32);
                }
            }
            assert_eq!(index.line_count(), expected.len(), "case: {text:?}");
            for (line, &start) in expected.iter().enumerate() {
                assert_eq!(index.line_start(line as u32), start, "case: {text:?}");
            }
        }
    }
}
