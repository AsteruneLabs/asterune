use crate::text::Span;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum TokenKind {
    Name,
    Number,
    String,
    LongString,
    InterpSimple,
    InterpBegin,
    InterpMid,
    InterpEnd,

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

    Plus,
    Minus,
    Star,
    Slash,
    DoubleSlash,
    Percent,
    Caret,
    Hash,
    Ampersand,
    Pipe,
    PipeForward,
    Equal,
    NotEqual,
    LessEqual,
    GreaterEqual,
    Less,
    Greater,
    Assign,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    DoubleSlashAssign,
    PercentAssign,
    CaretAssign,
    ConcatAssign,
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    DoubleColon,
    Semicolon,
    Colon,
    Comma,
    Dot,
    Concat,
    Ellipsis,
    Arrow,
    Question,
    At,

    Error,
    Eof,
}

impl TokenKind {
    pub fn is_keyword(self) -> bool {
        use TokenKind::*;
        matches!(
            self,
            And | Break
                | Do
                | Else
                | Elseif
                | End
                | False
                | For
                | Function
                | If
                | In
                | Local
                | Nil
                | Not
                | Or
                | Repeat
                | Return
                | Then
                | True
                | Until
                | While
        )
    }

    pub fn is_string(self) -> bool {
        matches!(
            self,
            TokenKind::String
                | TokenKind::LongString
                | TokenKind::InterpSimple
                | TokenKind::InterpBegin
                | TokenKind::InterpMid
                | TokenKind::InterpEnd
        )
    }

    pub fn describe(self) -> &'static str {
        use TokenKind::*;
        match self {
            Name => "identifier",
            Number => "number",
            String | LongString | InterpSimple | InterpBegin | InterpMid | InterpEnd => "string",
            And => "'and'",
            Break => "'break'",
            Do => "'do'",
            Else => "'else'",
            Elseif => "'elseif'",
            End => "'end'",
            False => "'false'",
            For => "'for'",
            Function => "'function'",
            If => "'if'",
            In => "'in'",
            Local => "'local'",
            Nil => "'nil'",
            Not => "'not'",
            Or => "'or'",
            Repeat => "'repeat'",
            Return => "'return'",
            Then => "'then'",
            True => "'true'",
            Until => "'until'",
            While => "'while'",
            Plus => "'+'",
            Minus => "'-'",
            Star => "'*'",
            Slash => "'/'",
            DoubleSlash => "'//'",
            Percent => "'%'",
            Caret => "'^'",
            Hash => "'#'",
            Ampersand => "'&'",
            Pipe => "'|'",
            PipeForward => "'|>'",
            Equal => "'=='",
            NotEqual => "'~='",
            LessEqual => "'<='",
            GreaterEqual => "'>='",
            Less => "'<'",
            Greater => "'>'",
            Assign => "'='",
            PlusAssign => "'+='",
            MinusAssign => "'-='",
            StarAssign => "'*='",
            SlashAssign => "'/='",
            DoubleSlashAssign => "'//='",
            PercentAssign => "'%='",
            CaretAssign => "'^='",
            ConcatAssign => "'..='",
            LeftParen => "'('",
            RightParen => "')'",
            LeftBrace => "'{'",
            RightBrace => "'}'",
            LeftBracket => "'['",
            RightBracket => "']'",
            DoubleColon => "'::'",
            Semicolon => "';'",
            Colon => "':'",
            Comma => "','",
            Dot => "'.'",
            Concat => "'..'",
            Ellipsis => "'...'",
            Arrow => "'->'",
            Question => "'?'",
            At => "'@'",
            Error => "malformed token",
            Eof => "<eof>",
        }
    }
}

pub fn keyword(text: &str) -> Option<TokenKind> {
    keyword_bytes(text.as_bytes())
}

#[inline]
fn keyword_bytes(bytes: &[u8]) -> Option<TokenKind> {
    use TokenKind::*;
    match bytes.len() {
        2 => match bytes {
            b"do" => Some(Do),
            b"if" => Some(If),
            b"in" => Some(In),
            b"or" => Some(Or),
            _ => None,
        },
        3 => match bytes {
            b"and" => Some(And),
            b"end" => Some(End),
            b"for" => Some(For),
            b"nil" => Some(Nil),
            b"not" => Some(Not),
            _ => None,
        },
        4 => match bytes {
            b"else" => Some(Else),
            b"then" => Some(Then),
            b"true" => Some(True),
            _ => None,
        },
        5 => match bytes {
            b"break" => Some(Break),
            b"false" => Some(False),
            b"local" => Some(Local),
            b"until" => Some(Until),
            b"while" => Some(While),
            _ => None,
        },
        6 => match bytes {
            b"elseif" => Some(Elseif),
            b"repeat" => Some(Repeat),
            b"return" => Some(Return),
            _ => None,
        },
        8 => (bytes == b"function").then_some(Function),
        _ => None,
    }
}

pub const KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommentKind {
    Line,
    Doc,
    Block,
    DocBlock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Comment {
    pub kind: CommentKind,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LexError {
    pub span: Span,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub errors: Vec<LexError>,
}

struct Lexer<'a> {
    source: &'a [u8],
    at: usize,
    out: Lexed,
    braces: Vec<u32>,
}

pub fn lex(source: &str) -> Lexed {
    let mut lexer = Lexer {
        source: source.as_bytes(),
        at: 0,
        out: Lexed {
            tokens: Vec::with_capacity(source.len() / 5 + 1),
            comments: Vec::with_capacity(source.len() / 128),
            errors: Vec::new(),
        },
        braces: Vec::new(),
    };
    lexer.run();
    lexer.out
}

const NAME_START: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = (i as u8).is_ascii_alphabetic() || i == b'_' as usize || i >= 0x80;
        i += 1;
    }
    t
};

const NAME_CONT: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = (i as u8).is_ascii_alphanumeric() || i == b'_' as usize || i >= 0x80;
        i += 1;
    }
    t
};

#[inline(always)]
fn is_name_start(byte: u8) -> bool {
    NAME_START[byte as usize]
}

#[inline(always)]
fn is_name(byte: u8) -> bool {
    NAME_CONT[byte as usize]
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> u8 {
        self.source.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn done(&self) -> bool {
        self.at >= self.source.len()
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        self.out.tokens.push(Token {
            kind,
            span: Span::new(start as u32, self.at as u32),
        });
    }

    fn error(&mut self, start: usize, end: usize, message: impl Into<String>) {
        self.out.errors.push(LexError {
            span: Span::new(start as u32, end as u32),
            message: message.into(),
        });
    }

    fn run(&mut self) {
        loop {
            self.skip_trivia();
            if self.done() {
                break;
            }
            self.token();
        }
        let end = self.source.len();
        self.out.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(end as u32, end as u32),
        });
    }

    fn skip_trivia(&mut self) {
        let bytes = self.source;
        let len = bytes.len();
        loop {
            while self.at < len {
                let byte = bytes[self.at];
                if matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0B | 0x0C) {
                    self.at += 1;
                } else {
                    break;
                }
            }
            if self.at + 1 < len && bytes[self.at] == b'-' && bytes[self.at + 1] == b'-' {
                self.comment();
                continue;
            }
            break;
        }
    }

    fn comment(&mut self) {
        let start = self.at;
        self.at += 2;
        if let Some(level) = self.long_bracket_level() {
            let doc = level > 0;
            self.long_bracket_body(level, start, "comment");
            self.out.comments.push(Comment {
                kind: if doc {
                    CommentKind::DocBlock
                } else {
                    CommentKind::Block
                },
                span: Span::new(start as u32, self.at as u32),
            });
            return;
        }
        let doc = self.peek(0) == b'-' && self.peek(1) != b'-';
        let bytes = self.source;
        let len = bytes.len();
        while self.at < len && bytes[self.at] != b'\n' {
            self.at += 1;
        }
        self.out.comments.push(Comment {
            kind: if doc {
                CommentKind::Doc
            } else {
                CommentKind::Line
            },
            span: Span::new(start as u32, self.at as u32),
        });
    }

    fn long_bracket_level(&self) -> Option<usize> {
        if self.peek(0) != b'[' {
            return None;
        }
        let mut level = 0;
        while self.peek(1 + level) == b'=' {
            level += 1;
        }
        (self.peek(1 + level) == b'[').then_some(level)
    }

    fn long_bracket_body(&mut self, level: usize, start: usize, what: &str) {
        self.at += level + 2;
        loop {
            if self.done() {
                self.error(start, self.at, format!("unfinished long {what}"));
                return;
            }
            if self.peek(0) == b']' {
                let mut equals = 0;
                while self.peek(1 + equals) == b'=' {
                    equals += 1;
                }
                if equals == level && self.peek(1 + equals) == b']' {
                    self.at += level + 2;
                    return;
                }
            }
            self.at += 1;
        }
    }

    fn token(&mut self) {
        use TokenKind::*;
        let start = self.at;
        let byte = self.peek(0);

        if is_name_start(byte) {
            let bytes = self.source;
            let len = bytes.len();
            let mut at = self.at + 1;
            while at < len && NAME_CONT[bytes[at] as usize] {
                at += 1;
            }
            self.at = at;
            self.push(keyword_bytes(&bytes[start..at]).unwrap_or(Name), start);
            return;
        }
        if byte.is_ascii_digit() || (byte == b'.' && self.peek(1).is_ascii_digit()) {
            self.number();
            self.push(Number, start);
            return;
        }
        match byte {
            b'"' | b'\'' => {
                self.quoted(byte);
                self.push(String, start);
            }
            b'`' => {
                self.at += 1;
                self.interpolated(start, true);
            }
            b'[' => {
                if let Some(level) = self.long_bracket_level() {
                    self.long_bracket_body(level, start, "string");
                    self.push(LongString, start);
                } else {
                    self.at += 1;
                    self.push(LeftBracket, start);
                }
            }
            b'{' => {
                if let Some(depth) = self.braces.last_mut() {
                    *depth += 1;
                }
                self.at += 1;
                self.push(LeftBrace, start);
            }
            b'}' => {
                match self.braces.last_mut() {
                    Some(0) => {
                        self.braces.pop();
                        self.at += 1;
                        self.interpolated(start, false);
                        return;
                    }
                    Some(depth) => *depth -= 1,
                    None => {}
                }
                self.at += 1;
                self.push(RightBrace, start);
            }
            _ => self.symbol(start),
        }
    }

    fn symbol(&mut self, start: usize) {
        use TokenKind::*;
        let (kind, width) = match (self.peek(0), self.peek(1), self.peek(2)) {
            (b'.', b'.', b'.') => (Ellipsis, 3),
            (b'.', b'.', b'=') => (ConcatAssign, 3),
            (b'/', b'/', b'=') => (DoubleSlashAssign, 3),
            (b'.', b'.', _) => (Concat, 2),
            (b'/', b'/', _) => (DoubleSlash, 2),
            (b'=', b'=', _) => (Equal, 2),
            (b'~', b'=', _) => (NotEqual, 2),
            (b'<', b'=', _) => (LessEqual, 2),
            (b'>', b'=', _) => (GreaterEqual, 2),
            (b'+', b'=', _) => (PlusAssign, 2),
            (b'-', b'=', _) => (MinusAssign, 2),
            (b'*', b'=', _) => (StarAssign, 2),
            (b'/', b'=', _) => (SlashAssign, 2),
            (b'%', b'=', _) => (PercentAssign, 2),
            (b'^', b'=', _) => (CaretAssign, 2),
            (b':', b':', _) => (DoubleColon, 2),
            (b'-', b'>', _) => (Arrow, 2),
            (b'+', _, _) => (Plus, 1),
            (b'-', _, _) => (Minus, 1),
            (b'*', _, _) => (Star, 1),
            (b'/', _, _) => (Slash, 1),
            (b'%', _, _) => (Percent, 1),
            (b'^', _, _) => (Caret, 1),
            (b'#', _, _) => (Hash, 1),
            (b'&', _, _) => (Ampersand, 1),
            (b'|', b'>', _) => (PipeForward, 2),
            (b'|', _, _) => (Pipe, 1),
            (b'<', _, _) => (Less, 1),
            (b'>', _, _) => (Greater, 1),
            (b'=', _, _) => (Assign, 1),
            (b'(', _, _) => (LeftParen, 1),
            (b')', _, _) => (RightParen, 1),
            (b']', _, _) => (RightBracket, 1),
            (b';', _, _) => (Semicolon, 1),
            (b':', _, _) => (Colon, 1),
            (b',', _, _) => (Comma, 1),
            (b'.', _, _) => (Dot, 1),
            (b'?', _, _) => (Question, 1),
            (b'@', _, _) => (At, 1),
            _ => {
                let mut width = 1;
                while self.at + width < self.source.len()
                    && (self.source[self.at + width] & 0xC0) == 0x80
                {
                    width += 1;
                }
                self.at += width;
                let text =
                    std::string::String::from_utf8_lossy(&self.source[start..self.at]).into_owned();
                self.error(start, self.at, format!("unexpected symbol '{text}'"));
                self.push(Error, start);
                return;
            }
        };
        self.at += width;
        self.push(kind, start);
    }

    fn number(&mut self) {
        let start = self.at;
        let bytes = self.source;
        let len = bytes.len();
        let mut at = start;
        let mut dots = 0u32;
        if at + 1 < len && bytes[at] == b'0' && matches!(bytes[at + 1], b'x' | b'X' | b'b' | b'B') {
            at += 2;
            while at < len && (bytes[at].is_ascii_hexdigit() || bytes[at] == b'_') {
                at += 1;
            }
        } else {
            while at < len {
                let b = bytes[at];
                if b.is_ascii_digit() || b == b'_' {
                    at += 1;
                } else if b == b'.' {
                    dots += 1;
                    at += 1;
                } else {
                    break;
                }
            }
            if at < len && matches!(bytes[at], b'e' | b'E') {
                at += 1;
                if at < len && matches!(bytes[at], b'+' | b'-') {
                    at += 1;
                }
                while at < len && (bytes[at].is_ascii_digit() || bytes[at] == b'_') {
                    at += 1;
                }
            }
        }
        if at < len && bytes[at] == b'i' && (at + 1 >= len || !is_name(bytes[at + 1])) {
            self.at = at + 1;
            return;
        }
        if at < len && is_name(bytes[at]) {
            while at < len && is_name(bytes[at]) {
                at += 1;
            }
            self.at = at;
            self.error(start, self.at, "malformed number");
        } else {
            self.at = at;
            if dots > 1 {
                self.error(start, self.at, "malformed number");
            }
        }
    }

    fn quoted(&mut self, quote: u8) {
        let start = self.at;
        let bytes = self.source;
        let len = bytes.len();
        let mut at = start + 1;
        while at < len {
            let b = bytes[at];
            if b == quote {
                self.at = at + 1;
                return;
            }
            if b == b'\n' {
                self.at = at;
                self.error(start, self.at, "unfinished string");
                return;
            }
            if b == b'\\' {
                at += 1;
                if at < len {
                    if bytes[at] == b'z' {
                        at += 1;
                        while at < len && matches!(bytes[at], b' ' | b'\t' | b'\r' | b'\n') {
                            at += 1;
                        }
                    } else {
                        at += 1;
                    }
                }
            } else {
                at += 1;
            }
        }
        self.at = at;
        self.error(start, self.at, "unfinished string");
    }

    fn interpolated(&mut self, start: usize, opening: bool) {
        use TokenKind::*;
        loop {
            match self.peek(0) {
                _ if self.done() => {
                    self.error(start, self.at, "unfinished string");
                    self.push(if opening { InterpSimple } else { InterpEnd }, start);
                    return;
                }
                b'\n' => {
                    self.error(start, self.at, "unfinished string");
                    self.push(if opening { InterpSimple } else { InterpEnd }, start);
                    return;
                }
                b'\\' => {
                    self.at += 1;
                    if !self.done() {
                        self.at += 1;
                    }
                }
                b'`' => {
                    self.at += 1;
                    self.push(if opening { InterpSimple } else { InterpEnd }, start);
                    return;
                }
                b'{' => {
                    self.at += 1;
                    self.braces.push(0);
                    self.push(if opening { InterpBegin } else { InterpMid }, start);
                    return;
                }
                _ => self.at += 1,
            }
        }
    }
}

pub fn decode_string(raw: &str, kind: TokenKind) -> String {
    let bytes = raw.as_bytes();
    match kind {
        TokenKind::LongString => {
            let mut level = 0;
            while bytes.get(1 + level) == Some(&b'=') {
                level += 1;
            }
            let open = level + 2;
            let close = if raw.ends_with(']') { level + 2 } else { 0 };
            let mut inner = raw.get(open..raw.len().saturating_sub(close)).unwrap_or("");
            if let Some(rest) = inner.strip_prefix("\r\n") {
                inner = rest;
            } else if let Some(rest) = inner.strip_prefix('\n') {
                inner = rest;
            }
            inner.to_owned()
        }
        TokenKind::String => {
            let quote = bytes.first().copied().unwrap_or(b'"');
            let body = &raw[1.min(raw.len())..];
            let body = body.strip_suffix(quote as char).unwrap_or(body);
            unescape(body)
        }
        TokenKind::InterpSimple
        | TokenKind::InterpBegin
        | TokenKind::InterpMid
        | TokenKind::InterpEnd => {
            let body = &raw[1.min(raw.len())..];
            let body = body
                .strip_suffix('`')
                .or_else(|| body.strip_suffix('{'))
                .unwrap_or(body);
            unescape(body)
        }
        _ => raw.to_owned(),
    }
}

fn unescape(body: &str) -> String {
    if !body.as_bytes().contains(&b'\\') {
        return body.to_owned();
    }
    let mut out = String::with_capacity(body.len());
    let mut chars = body.char_indices().peekable();
    while let Some((_, character)) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        let Some((_, escaped)) = chars.next() else {
            out.push('\\');
            break;
        };
        match escaped {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'a' => out.push('\u{7}'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'v' => out.push('\u{b}'),
            '\\' | '"' | '\'' | '`' | '{' | '}' => out.push(escaped),
            '\n' => out.push('\n'),
            'z' => {
                while chars.peek().is_some_and(|(_, next)| next.is_whitespace()) {
                    chars.next();
                }
            }
            'x' => {
                let mut value = 0u32;
                for _ in 0..2 {
                    if let Some((_, digit)) = chars.peek()
                        && let Some(digit) = digit.to_digit(16)
                    {
                        value = value * 16 + digit;
                        chars.next();
                    }
                }
                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
            }
            'u' => {
                if chars.peek().is_some_and(|(_, next)| *next == '{') {
                    chars.next();
                    let mut value = 0u32;
                    for (_, digit) in chars.by_ref() {
                        if digit == '}' {
                            break;
                        }
                        value = value.saturating_mul(16) + digit.to_digit(16).unwrap_or(0);
                    }
                    out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                }
            }
            digit if digit.is_ascii_digit() => {
                let mut value = digit.to_digit(10).unwrap_or(0);
                for _ in 0..2 {
                    if let Some((_, next)) = chars.peek()
                        && let Some(next) = next.to_digit(10)
                    {
                        value = value * 10 + next;
                        chars.next();
                    }
                }
                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

pub fn parse_number(raw: &str) -> Option<f64> {
    let clean: std::borrow::Cow<'_, str> = if raw.as_bytes().contains(&b'_') {
        std::borrow::Cow::Owned(raw.chars().filter(|character| *character != '_').collect())
    } else {
        std::borrow::Cow::Borrowed(raw)
    };
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex, 16).ok().map(|value| value as f64);
    }
    if let Some(binary) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        return u64::from_str_radix(binary, 2)
            .ok()
            .map(|value| value as f64);
    }
    clean.parse::<f64>().ok()
}

pub fn parse_integer(raw: &str) -> Result<i64, &'static str> {
    let clean: String = raw
        .strip_suffix('i')
        .unwrap_or(raw)
        .chars()
        .filter(|character| *character != '_')
        .collect();
    let unsigned = |digits: &str, radix| {
        u64::from_str_radix(digits, radix)
            .map(|value| value as i64)
            .map_err(|_| "Integer overflow")
    };
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        return if hex.is_empty() {
            Err("Malformed integer")
        } else {
            unsigned(hex, 16)
        };
    }
    if let Some(binary) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        return if binary.is_empty() {
            Err("Malformed integer")
        } else {
            unsigned(binary, 2)
        };
    }
    if clean.is_empty() || !clean.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Malformed integer");
    }
    clean.parse::<i64>().map_err(|_| "Integer overflow")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<TokenKind> {
        lex(source).tokens.iter().map(|token| token.kind).collect()
    }

    #[test]
    fn operators_and_keywords() {
        use TokenKind::*;
        assert_eq!(
            kinds("local x //= a .. b ... ~= -> :: ..="),
            vec![
                Local,
                Name,
                DoubleSlashAssign,
                Name,
                Concat,
                Name,
                Ellipsis,
                NotEqual,
                Arrow,
                DoubleColon,
                ConcatAssign,
                Eof
            ]
        );
    }

    #[test]
    fn comments_are_trivia() {
        let lexed = lex("--- doc\n-- plain\n--[[ block\n ]] x --[=[ moon ]=]");
        assert_eq!(lexed.tokens.len(), 2);
        let kinds: Vec<_> = lexed.comments.iter().map(|comment| comment.kind).collect();
        assert_eq!(
            kinds,
            vec![
                CommentKind::Doc,
                CommentKind::Line,
                CommentKind::Block,
                CommentKind::DocBlock
            ]
        );
    }

    #[test]
    fn interpolation_nests() {
        use TokenKind::*;
        assert_eq!(
            kinds("`a{b}c{ {d} }e`"),
            vec![
                InterpBegin,
                Name,
                InterpMid,
                LeftBrace,
                Name,
                RightBrace,
                InterpEnd,
                Eof
            ]
        );
        assert_eq!(kinds("`plain`"), vec![InterpSimple, Eof]);
    }

    #[test]
    fn strings_decode() {
        assert_eq!(
            decode_string(r#""a\nb\x41\65\u{263A}""#, TokenKind::String),
            "a\nbAA☺"
        );
        assert_eq!(
            decode_string("[==[\nhi]]x]==]", TokenKind::LongString),
            "hi]]x"
        );
        assert_eq!(decode_string("`hi {", TokenKind::InterpBegin), "hi ");
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_number("0xFF_FF"), Some(65535.0));
        assert_eq!(parse_number("0b1010"), Some(10.0));
        assert_eq!(parse_number("1_000.5e2"), Some(100050.0));
        assert_eq!(parse_number(".5"), Some(0.5));
    }

    #[test]
    fn parser_recovers_from_invalid_input() {
        let lexed = lex("local s = \"open\nlocal t = 1 $ 2");
        assert_eq!(lexed.errors.len(), 2);
        assert!(
            lexed
                .tokens
                .iter()
                .any(|token| token.kind == TokenKind::Number)
        );
    }
}
