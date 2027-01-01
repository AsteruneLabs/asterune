#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Location {
    pub begin: Position,
    pub end: Position,
}

impl Location {
    pub fn new(begin: Position, end: Position) -> Location {
        Location { begin, end }
    }
    pub fn span(begin: Position, len: u32) -> Location {
        Location {
            begin,
            end: Position {
                line: begin.line,
                column: begin.column + len,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Eof,
    Char(u8),
    Equal,
    LessEqual,
    GreaterEqual,
    NotEqual,
    Dot2,
    Dot3,
    SkinnyArrow,
    DoubleColon,
    FloorDiv,
    InterpStringBegin,
    InterpStringMid,
    InterpStringEnd,
    InterpStringSimple,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
    FloorDivAssign,
    ModAssign,
    PowAssign,
    ConcatAssign,
    RawString,
    QuotedString,
    Number,
    Name,
    Comment,
    BlockComment,
    Attribute,
    AttributeOpen,
    BrokenString,
    BrokenComment,
    BrokenUnicode,
    BrokenInterpDoubleBrace,
    Reserved(Kw),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kw {
    And,
    Break,
    Do,
    Else,
    Elseif,
    End,
    False,
    For,
    Function,
    If,
    In,
    Local,
    Nil,
    Not,
    Or,
    Repeat,
    Return,
    Then,
    True,
    Until,
    While,
}

const RESERVED: [(&str, Kw); 21] = [
    ("and", Kw::And),
    ("break", Kw::Break),
    ("do", Kw::Do),
    ("else", Kw::Else),
    ("elseif", Kw::Elseif),
    ("end", Kw::End),
    ("false", Kw::False),
    ("for", Kw::For),
    ("function", Kw::Function),
    ("if", Kw::If),
    ("in", Kw::In),
    ("local", Kw::Local),
    ("nil", Kw::Nil),
    ("not", Kw::Not),
    ("or", Kw::Or),
    ("repeat", Kw::Repeat),
    ("return", Kw::Return),
    ("then", Kw::Then),
    ("true", Kw::True),
    ("until", Kw::Until),
    ("while", Kw::While),
];

pub fn kw_name(kw: Kw) -> &'static str {
    RESERVED.iter().find(|(_, k)| *k == kw).unwrap().0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BraceType {
    InterpolatedString,
    Normal,
}

#[derive(Clone, Copy, Debug)]
pub struct Lexeme {
    pub tok: Tok,
    pub location: Location,
    pub start: u32,
    pub len: u32,
    pub codepoint: u32,
    pub has_data: bool,
}

impl Lexeme {
    fn new(location: Location, tok: Tok) -> Lexeme {
        Lexeme {
            tok,
            location,
            start: 0,
            len: 0,
            codepoint: 0,
            has_data: false,
        }
    }
    fn with_data(location: Location, tok: Tok, start: usize, len: usize) -> Lexeme {
        Lexeme {
            tok,
            location,
            start: start as u32,
            len: len as u32,
            codepoint: 0,
            has_data: true,
        }
    }

    pub fn data<'a>(&self, source: &'a [u8]) -> &'a [u8] {
        &source[self.start as usize..(self.start + self.len) as usize]
    }

    pub fn describe(&self, source: &[u8]) -> String {
        let d = |s: &[u8]| String::from_utf8_lossy(s).into_owned();
        match self.tok {
            Tok::Eof => "<eof>".into(),
            Tok::Equal => "'=='".into(),
            Tok::LessEqual => "'<='".into(),
            Tok::GreaterEqual => "'>='".into(),
            Tok::NotEqual => "'~='".into(),
            Tok::Dot2 => "'..'".into(),
            Tok::Dot3 => "'...'".into(),
            Tok::SkinnyArrow => "'->'".into(),
            Tok::DoubleColon => "'::'".into(),
            Tok::FloorDiv => "'//'".into(),
            Tok::AddAssign => "'+='".into(),
            Tok::SubAssign => "'-='".into(),
            Tok::MulAssign => "'*='".into(),
            Tok::DivAssign => "'/='".into(),
            Tok::FloorDivAssign => "'//='".into(),
            Tok::ModAssign => "'%='".into(),
            Tok::PowAssign => "'^='".into(),
            Tok::ConcatAssign => "'..='".into(),
            Tok::RawString | Tok::QuotedString => {
                if self.has_data {
                    format!("\"{}\"", d(self.data(source)))
                } else {
                    "string".into()
                }
            }
            Tok::InterpStringBegin => {
                if self.has_data {
                    format!("`{}{{", d(self.data(source)))
                } else {
                    "the beginning of an interpolated string".into()
                }
            }
            Tok::InterpStringMid => {
                if self.has_data {
                    format!("}}{}{{", d(self.data(source)))
                } else {
                    "the middle of an interpolated string".into()
                }
            }
            Tok::InterpStringEnd => {
                if self.has_data {
                    format!("}}{}`", d(self.data(source)))
                } else {
                    "the end of an interpolated string".into()
                }
            }
            Tok::InterpStringSimple => {
                if self.has_data {
                    format!("`{}`", d(self.data(source)))
                } else {
                    "interpolated string".into()
                }
            }
            Tok::Number => {
                if self.has_data {
                    format!("'{}'", d(self.data(source)))
                } else {
                    "number".into()
                }
            }
            Tok::Name => {
                if self.has_data {
                    format!("'{}'", d(self.data(source)))
                } else {
                    "identifier".into()
                }
            }
            Tok::Comment | Tok::BlockComment => "comment".into(),
            Tok::Attribute => {
                if self.has_data {
                    format!("'{}'", d(self.data(source)))
                } else {
                    "attribute".into()
                }
            }
            Tok::AttributeOpen => "'@['".into(),
            Tok::BrokenString => "malformed string".into(),
            Tok::BrokenComment => "unfinished comment".into(),
            Tok::BrokenInterpDoubleBrace => "'{{', which is invalid (did you mean '\\{'?)".into(),
            Tok::BrokenUnicode => {
                if self.codepoint != 0 {
                    format!("Unicode character U+{:x}", self.codepoint)
                } else {
                    "invalid UTF-8 sequence".into()
                }
            }
            Tok::Char(c) => format!("'{}'", c as char),
            Tok::Reserved(kw) => format!("'{}'", kw_name(kw)),
        }
    }
}

#[inline]
pub fn is_space(ch: u8) -> bool {
    matches!(ch, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
}
#[inline]
pub fn is_alpha(ch: u8) -> bool {
    ch.is_ascii_alphabetic()
}
#[inline]
pub fn is_digit(ch: u8) -> bool {
    ch.is_ascii_digit()
}
#[inline]
pub fn is_hex_digit(ch: u8) -> bool {
    ch.is_ascii_hexdigit()
}

pub struct Lexer<'a> {
    pub buffer: &'a [u8],
    offset: usize,
    line: u32,
    line_offset: usize,
    pub lexeme: Lexeme,
    pub prev_location: Location,
    skip_comments: bool,
    brace_stack: Vec<BraceType>,
}

impl<'a> Lexer<'a> {
    pub fn new(buffer: &'a [u8]) -> Lexer<'a> {
        Lexer {
            buffer,
            offset: 0,
            line: 0,
            line_offset: 0,
            lexeme: Lexeme::new(Location::default(), Tok::Eof),
            prev_location: Location::default(),
            skip_comments: false,
            brace_stack: Vec::new(),
        }
    }

    pub fn set_skip_comments(&mut self, skip: bool) {
        self.skip_comments = skip;
    }

    #[inline]
    fn peekch(&self) -> u8 {
        self.buffer.get(self.offset).copied().unwrap_or(0)
    }
    #[inline]
    fn peekch_at(&self, n: usize) -> u8 {
        self.buffer.get(self.offset + n).copied().unwrap_or(0)
    }
    #[inline]
    fn position(&self) -> Position {
        Position {
            line: self.line,
            column: (self.offset - self.line_offset) as u32,
        }
    }
    #[inline]
    fn consume(&mut self) {
        self.offset += 1;
    }
    #[inline]
    fn consume_any(&mut self) {
        if self.buffer.get(self.offset) == Some(&b'\n') {
            self.line += 1;
            self.line_offset = self.offset + 1;
        }
        self.offset += 1;
    }

    pub fn current(&self) -> &Lexeme {
        &self.lexeme
    }

    pub fn next(&mut self) -> Lexeme {
        let skip = self.skip_comments;
        self.next_with(skip, true)
    }

    pub fn next_with(&mut self, skip_comments: bool, update_prev: bool) -> Lexeme {
        let mut update_prev = update_prev;
        loop {
            while is_space(self.peekch()) {
                self.consume_any();
            }
            if update_prev {
                self.prev_location = self.lexeme.location;
            }
            self.lexeme = self.read_next();
            update_prev = false;
            if !(skip_comments && matches!(self.lexeme.tok, Tok::Comment | Tok::BlockComment)) {
                break;
            }
        }
        self.lexeme
    }

    pub fn nextline(&mut self) {
        while self.peekch() != 0 && self.peekch() != b'\r' && self.peekch() != b'\n' {
            self.consume();
        }
        self.next();
    }

    pub fn lookahead(&mut self) -> Lexeme {
        let (offset, line, line_offset, lexeme, prev) = (
            self.offset,
            self.line,
            self.line_offset,
            self.lexeme,
            self.prev_location,
        );
        let stack_size = self.brace_stack.len();
        let top = self
            .brace_stack
            .last()
            .copied()
            .unwrap_or(BraceType::Normal);
        let result = self.next();
        self.offset = offset;
        self.line = line;
        self.line_offset = line_offset;
        self.lexeme = lexeme;
        self.prev_location = prev;
        if self.brace_stack.len() < stack_size {
            self.brace_stack.push(top);
        } else if self.brace_stack.len() > stack_size {
            self.brace_stack.pop();
        }
        result
    }

    pub fn peek_brace_stack_top(&self) -> Option<BraceType> {
        self.brace_stack.last().copied()
    }

    fn read_comment_body(&mut self) -> Lexeme {
        let start = self.position();
        self.consume();
        self.consume();
        let start_offset = self.offset;
        if self.peekch() == b'[' {
            let sep = self.skip_long_separator();
            if sep >= 0 {
                return self.read_long_string(start, sep, Tok::BlockComment, Tok::BrokenComment);
            }
        }
        while self.peekch() != 0 && self.peekch() != b'\r' && self.peekch() != b'\n' {
            self.consume();
        }
        Lexeme::with_data(
            Location::new(start, self.position()),
            Tok::Comment,
            start_offset,
            self.offset - start_offset,
        )
    }

    fn skip_long_separator(&mut self) -> i32 {
        let start = self.peekch();
        self.consume();
        let mut count = 0;
        while self.peekch() == b'=' {
            self.consume();
            count += 1;
        }
        if start == self.peekch() {
            count
        } else {
            -count - 1
        }
    }

    fn read_long_string(&mut self, start: Position, sep: i32, ok: Tok, broken: Tok) -> Lexeme {
        self.consume();
        let start_offset = self.offset;
        while self.peekch() != 0 {
            if self.peekch() == b']' {
                if self.skip_long_separator() == sep {
                    self.consume();
                    let end_offset = self.offset - sep as usize - 2;
                    return Lexeme::with_data(
                        Location::new(start, self.position()),
                        ok,
                        start_offset,
                        end_offset - start_offset,
                    );
                }
            } else {
                self.consume_any();
            }
        }
        Lexeme::new(Location::new(start, self.position()), broken)
    }

    fn read_backslash_in_string(&mut self) {
        self.consume();
        match self.peekch() {
            b'\r' => {
                self.consume();
                if self.peekch() == b'\n' {
                    self.consume_any();
                }
            }
            0 => {}
            b'z' => {
                self.consume();
                while is_space(self.peekch()) {
                    self.consume_any();
                }
            }
            _ => self.consume_any(),
        }
    }

    fn read_quoted_string(&mut self) -> Lexeme {
        let start = self.position();
        let delimiter = self.peekch();
        self.consume();
        let start_offset = self.offset;
        while self.peekch() != delimiter {
            match self.peekch() {
                0 | b'\r' | b'\n' => {
                    return Lexeme::new(Location::new(start, self.position()), Tok::BrokenString);
                }
                b'\\' => self.read_backslash_in_string(),
                _ => self.consume(),
            }
        }
        self.consume();
        Lexeme::with_data(
            Location::new(start, self.position()),
            Tok::QuotedString,
            start_offset,
            self.offset - start_offset - 1,
        )
    }

    fn read_interpolated_string_section(
        &mut self,
        start: Position,
        format_type: Tok,
        end_type: Tok,
    ) -> Lexeme {
        let start_offset = self.offset;
        while self.peekch() != b'`' {
            match self.peekch() {
                0 | b'\r' | b'\n' => {
                    return Lexeme::new(Location::new(start, self.position()), Tok::BrokenString);
                }
                b'\\' => {
                    if self.peekch_at(1) == b'u' && self.peekch_at(2) == b'{' {
                        self.consume();
                        self.consume();
                        self.consume();
                        continue;
                    }
                    self.read_backslash_in_string();
                }
                b'{' => {
                    self.brace_stack.push(BraceType::InterpolatedString);
                    if self.peekch_at(1) == b'{' {
                        let broken = Lexeme::with_data(
                            Location::new(start, self.position()),
                            Tok::BrokenInterpDoubleBrace,
                            start_offset,
                            self.offset - start_offset,
                        );
                        self.consume();
                        self.consume();
                        return broken;
                    }
                    self.consume();
                    return Lexeme::with_data(
                        Location::new(start, self.position()),
                        format_type,
                        start_offset,
                        self.offset - start_offset - 1,
                    );
                }
                _ => self.consume(),
            }
        }
        self.consume();
        Lexeme::with_data(
            Location::new(start, self.position()),
            end_type,
            start_offset,
            self.offset - start_offset - 1,
        )
    }

    pub fn read_number(&mut self, start: Position, start_offset: usize) -> Lexeme {
        loop {
            self.consume();
            let c = self.peekch();
            if !(is_digit(c) || c == b'.' || c == b'_') {
                break;
            }
        }
        if self.peekch() == b'e' || self.peekch() == b'E' {
            self.consume();
            if self.peekch() == b'+' || self.peekch() == b'-' {
                self.consume();
            }
        }
        while is_alpha(self.peekch()) || is_digit(self.peekch()) || self.peekch() == b'_' {
            self.consume();
        }
        Lexeme::with_data(
            Location::new(start, self.position()),
            Tok::Number,
            start_offset,
            self.offset - start_offset,
        )
    }

    fn read_name(&mut self) -> (usize, usize) {
        let start_offset = self.offset;
        loop {
            self.consume();
            let c = self.peekch();
            if !(is_alpha(c) || is_digit(c) || c == b'_') {
                break;
            }
        }
        (start_offset, self.offset - start_offset)
    }

    fn name_lexeme(&self, start: Position, s: usize, n: usize) -> Lexeme {
        let word = &self.buffer[s..s + n];
        let tok = RESERVED
            .iter()
            .find(|(w, _)| w.as_bytes() == word)
            .map(|&(_, kw)| Tok::Reserved(kw))
            .unwrap_or(Tok::Name);
        Lexeme::with_data(Location::new(start, self.position()), tok, s, n)
    }

    fn simple(&mut self, start: Position, tok: Tok, len: u32) -> Lexeme {
        for _ in 0..len {
            self.consume();
        }
        Lexeme::new(Location::span(start, len), tok)
    }

    fn read_next(&mut self) -> Lexeme {
        let start = self.position();
        let c = self.peekch();
        let c1 = self.peekch_at(1);
        match c {
            0 => Lexeme::new(Location::span(start, 0), Tok::Eof),
            b'-' => {
                if c1 == b'>' {
                    self.simple(start, Tok::SkinnyArrow, 2)
                } else if c1 == b'=' {
                    self.simple(start, Tok::SubAssign, 2)
                } else if c1 == b'-' {
                    self.read_comment_body()
                } else {
                    self.simple(start, Tok::Char(b'-'), 1)
                }
            }
            b'[' => {
                let sep = self.skip_long_separator();
                if sep >= 0 {
                    self.read_long_string(start, sep, Tok::RawString, Tok::BrokenString)
                } else if sep == -1 {
                    Lexeme::new(Location::span(start, 1), Tok::Char(b'['))
                } else {
                    Lexeme::new(Location::new(start, self.position()), Tok::BrokenString)
                }
            }
            b'{' => {
                self.consume();
                if !self.brace_stack.is_empty() {
                    self.brace_stack.push(BraceType::Normal);
                }
                Lexeme::new(Location::span(start, 1), Tok::Char(b'{'))
            }
            b'}' => {
                self.consume();
                match self.brace_stack.pop() {
                    None => Lexeme::new(Location::span(start, 1), Tok::Char(b'}')),
                    Some(BraceType::Normal) => {
                        Lexeme::new(Location::span(start, 1), Tok::Char(b'}'))
                    }
                    Some(BraceType::InterpolatedString) => self.read_interpolated_string_section(
                        start,
                        Tok::InterpStringMid,
                        Tok::InterpStringEnd,
                    ),
                }
            }
            b'=' => {
                if c1 == b'=' {
                    self.simple(start, Tok::Equal, 2)
                } else {
                    self.simple(start, Tok::Char(b'='), 1)
                }
            }
            b'<' => {
                if c1 == b'=' {
                    self.simple(start, Tok::LessEqual, 2)
                } else {
                    self.simple(start, Tok::Char(b'<'), 1)
                }
            }
            b'>' => {
                if c1 == b'=' {
                    self.simple(start, Tok::GreaterEqual, 2)
                } else {
                    self.simple(start, Tok::Char(b'>'), 1)
                }
            }
            b'~' => {
                if c1 == b'=' {
                    self.simple(start, Tok::NotEqual, 2)
                } else {
                    self.simple(start, Tok::Char(b'~'), 1)
                }
            }
            b'"' | b'\'' => self.read_quoted_string(),
            b'`' => {
                self.consume();
                self.read_interpolated_string_section(
                    start,
                    Tok::InterpStringBegin,
                    Tok::InterpStringSimple,
                )
            }
            b'.' => {
                self.consume();
                if self.peekch() == b'.' {
                    self.consume();
                    if self.peekch() == b'.' {
                        self.consume();
                        Lexeme::new(Location::span(start, 3), Tok::Dot3)
                    } else if self.peekch() == b'=' {
                        self.consume();
                        Lexeme::new(Location::span(start, 3), Tok::ConcatAssign)
                    } else {
                        Lexeme::new(Location::span(start, 2), Tok::Dot2)
                    }
                } else if is_digit(self.peekch()) {
                    let so = self.offset - 1;
                    self.read_number(start, so)
                } else {
                    Lexeme::new(Location::span(start, 1), Tok::Char(b'.'))
                }
            }
            b'+' => {
                if c1 == b'=' {
                    self.simple(start, Tok::AddAssign, 2)
                } else {
                    self.simple(start, Tok::Char(b'+'), 1)
                }
            }
            b'/' => {
                if c1 == b'=' {
                    self.simple(start, Tok::DivAssign, 2)
                } else if c1 == b'/' {
                    if self.peekch_at(2) == b'=' {
                        self.simple(start, Tok::FloorDivAssign, 3)
                    } else {
                        self.simple(start, Tok::FloorDiv, 2)
                    }
                } else {
                    self.simple(start, Tok::Char(b'/'), 1)
                }
            }
            b'*' => {
                if c1 == b'=' {
                    self.simple(start, Tok::MulAssign, 2)
                } else {
                    self.simple(start, Tok::Char(b'*'), 1)
                }
            }
            b'%' => {
                if c1 == b'=' {
                    self.simple(start, Tok::ModAssign, 2)
                } else {
                    self.simple(start, Tok::Char(b'%'), 1)
                }
            }
            b'^' => {
                if c1 == b'=' {
                    self.simple(start, Tok::PowAssign, 2)
                } else {
                    self.simple(start, Tok::Char(b'^'), 1)
                }
            }
            b':' => {
                if c1 == b':' {
                    self.simple(start, Tok::DoubleColon, 2)
                } else {
                    self.simple(start, Tok::Char(b':'), 1)
                }
            }
            b'(' | b')' | b']' | b';' | b',' | b'#' | b'?' | b'&' | b'|' => {
                self.simple(start, Tok::Char(c), 1)
            }
            b'@' => {
                if c1 == b'[' {
                    self.simple(start, Tok::AttributeOpen, 2)
                } else {
                    self.consume();
                    if is_alpha(self.peekch()) || self.peekch() == b'_' {
                        let (s, n) = self.read_name();
                        Lexeme::with_data(
                            Location::new(start, self.position()),
                            Tok::Attribute,
                            s,
                            n,
                        )
                    } else {
                        Lexeme::with_data(
                            Location::new(start, self.position()),
                            Tok::Attribute,
                            self.offset,
                            0,
                        )
                    }
                }
            }
            _ => {
                if is_digit(c) {
                    let so = self.offset;
                    self.read_number(start, so)
                } else if is_alpha(c) || c == b'_' {
                    let (s, n) = self.read_name();
                    self.name_lexeme(start, s, n)
                } else if c & 0x80 != 0 {
                    self.read_utf8_error()
                } else {
                    self.simple(start, Tok::Char(c), 1)
                }
            }
        }
    }

    fn read_utf8_error(&mut self) -> Lexeme {
        let start = self.position();
        let c = self.peekch() as u32;
        let (size, mut codepoint) = if c & 0b1000_0000 == 0 {
            (1, c & 0x7f)
        } else if c & 0b1110_0000 == 0b1100_0000 {
            (2, c & 0b1_1111)
        } else if c & 0b1111_0000 == 0b1110_0000 {
            (3, c & 0b1111)
        } else if c & 0b1111_1000 == 0b1111_0000 {
            (4, c & 0b111)
        } else {
            self.consume();
            return Lexeme::new(Location::new(start, self.position()), Tok::BrokenUnicode);
        };
        self.consume();
        for _ in 1..size {
            if self.peekch() & 0b1100_0000 != 0b1000_0000 {
                return Lexeme::new(Location::new(start, self.position()), Tok::BrokenUnicode);
            }
            codepoint = (codepoint << 6) | (self.peekch() as u32 & 0b11_1111);
            self.consume();
        }
        let mut l = Lexeme::new(Location::new(start, self.position()), Tok::BrokenUnicode);
        l.codepoint = codepoint;
        l
    }
}

fn unescape(ch: u8) -> u8 {
    match ch {
        b'a' => 7,
        b'b' => 8,
        b'f' => 12,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'v' => 11,
        _ => ch,
    }
}

fn to_utf8(out: &mut Vec<u8>, code: u32) -> bool {
    if code < 0x80 {
        out.push(code as u8);
    } else if code < 0x800 {
        out.push((0xC0 | (code >> 6)) as u8);
        out.push((0x80 | (code & 0x3F)) as u8);
    } else if code < 0x10000 {
        out.push((0xE0 | (code >> 12)) as u8);
        out.push((0x80 | ((code >> 6) & 0x3F)) as u8);
        out.push((0x80 | (code & 0x3F)) as u8);
    } else if code < 0x110000 {
        out.push((0xF0 | (code >> 18)) as u8);
        out.push((0x80 | ((code >> 12) & 0x3F)) as u8);
        out.push((0x80 | ((code >> 6) & 0x3F)) as u8);
        out.push((0x80 | (code & 0x3F)) as u8);
    } else {
        return false;
    }
    true
}

fn hexval(ch: u8) -> u32 {
    if is_digit(ch) {
        (ch - b'0') as u32
    } else {
        ((ch | b' ') - b'a' + 10) as u32
    }
}

pub fn fixup_quoted_string(data: &[u8]) -> Option<Vec<u8>> {
    if !data.contains(&b'\\') {
        return Some(data.to_vec());
    }
    let size = data.len();
    let mut out = Vec::with_capacity(size);
    let mut i = 0;
    while i < size {
        if data[i] != b'\\' {
            out.push(data[i]);
            i += 1;
            continue;
        }
        if i + 1 == size {
            return None;
        }
        let escape = data[i + 1];
        i += 2;
        match escape {
            b'\n' => out.push(b'\n'),
            b'\r' => {
                out.push(b'\n');
                if i < size && data[i] == b'\n' {
                    i += 1;
                }
            }
            0 => return None,
            b'x' => {
                if i + 2 > size {
                    return None;
                }
                let mut code = 0;
                for j in 0..2 {
                    let ch = data[i + j];
                    if !is_hex_digit(ch) {
                        return None;
                    }
                    code = 16 * code + hexval(ch);
                }
                out.push(code as u8);
                i += 2;
            }
            b'z' => {
                while i < size && is_space(data[i]) {
                    i += 1;
                }
            }
            b'u' => {
                if i + 3 > size || data[i] != b'{' {
                    return None;
                }
                i += 1;
                if data[i] == b'}' {
                    return None;
                }
                let mut code: u32 = 0;
                for _ in 0..16 {
                    if i == size {
                        return None;
                    }
                    let ch = data[i];
                    if ch == b'}' {
                        break;
                    }
                    if !is_hex_digit(ch) {
                        return None;
                    }
                    code = code.wrapping_mul(16).wrapping_add(hexval(ch));
                    i += 1;
                }
                if i == size || data[i] != b'}' {
                    return None;
                }
                i += 1;
                if !to_utf8(&mut out, code) {
                    return None;
                }
            }
            _ => {
                if is_digit(escape) {
                    let mut code = (escape - b'0') as u32;
                    for _ in 0..2 {
                        if i == size || !is_digit(data[i]) {
                            break;
                        }
                        code = 10 * code + (data[i] - b'0') as u32;
                        i += 1;
                    }
                    if code > 255 {
                        return None;
                    }
                    out.push(code as u8);
                } else {
                    out.push(unescape(escape));
                }
            }
        }
    }
    Some(out)
}

pub fn fixup_multiline_string(data: &[u8]) -> Vec<u8> {
    let mut src = data;
    if src.starts_with(b"\r\n") {
        src = &src[2..];
    } else if src.starts_with(b"\n") {
        src = &src[1..];
    }
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        if src[i] == b'\r' && src.get(i + 1) == Some(&b'\n') {
            out.push(b'\n');
            i += 2;
        } else {
            out.push(src[i]);
            i += 1;
        }
    }
    out
}
