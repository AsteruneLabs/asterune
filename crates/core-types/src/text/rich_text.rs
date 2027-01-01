use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichMark {
    pub color: [f32; 3],
    pub transparency: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RichStyle {
    pub color: Option<[f32; 3]>,
    pub transparency: Option<f32>,
    pub weight: Option<u32>,
    pub italic: Option<bool>,
    pub mono: Option<bool>,
    pub underline: bool,
    pub strikethrough: bool,
    pub mark: Option<RichMark>,
    pub link: Option<u16>,
    pub image: Option<u16>,
}

pub const IMAGE: char = '\u{FFFC}';

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RichLength {
    Px(f32),
    Em(f32),
}

impl RichLength {
    pub fn at(self, font_size: f32) -> f32 {
        match self {
            RichLength::Px(px) => px,
            RichLength::Em(em) => em * font_size,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichImage {
    pub src: String,
    pub width: RichLength,
    pub height: RichLength,
    pub rect: Option<[f32; 4]>,
    pub color: [f32; 3],
    pub transparency: f32,
    pub alt: String,
}

impl RichImage {
    pub fn size(&self, font_size: f32) -> [f32; 2] {
        [self.width.at(font_size), self.height.at(font_size)]
    }
}

impl RichStyle {
    pub fn decorated(&self) -> bool {
        self.underline || self.strikethrough || self.mark.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichRun {
    pub range: Range<usize>,
    pub style: RichStyle,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichText {
    pub content: String,
    pub runs: Vec<RichRun>,
    pub links: Vec<String>,
    pub images: Vec<RichImage>,
}

impl RichText {
    pub fn run_at(&self, index: usize) -> Option<&RichRun> {
        let at = self
            .runs
            .partition_point(|run| run.range.end <= index)
            .min(self.runs.len().saturating_sub(1));
        self.runs.get(at)
    }

    pub fn link_at(&self, index: usize) -> Option<u16> {
        self.runs
            .iter()
            .find(|run| run.range.contains(&index))
            .and_then(|run| run.style.link)
    }

    pub fn image_at(&self, index: usize) -> Option<&RichImage> {
        let image = self.run_at(index)?.style.image?;
        self.images.get(usize::from(image) - 1)
    }

    pub fn plain(&self) -> std::borrow::Cow<'_, str> {
        self.plain_until(self.content.len())
    }

    pub fn plain_between(&self, start: usize, end: usize) -> String {
        let head = self.plain_until(start.min(end)).len();
        self.plain_until(end)
            .get(head..)
            .unwrap_or_default()
            .to_owned()
    }

    pub fn plain_until(&self, end: usize) -> std::borrow::Cow<'_, str> {
        let end = end.min(self.content.len());
        if self.images.is_empty() {
            return std::borrow::Cow::Borrowed(&self.content[..end]);
        }
        let mut out = String::with_capacity(end);
        for (index, character) in self.content[..end].char_indices() {
            match self.image_at(index).filter(|_| character == IMAGE) {
                Some(image) => out.push_str(&image.alt),
                None => out.push(character),
            }
        }
        std::borrow::Cow::Owned(out)
    }

    pub fn changes_faces(&self) -> bool {
        self.runs.iter().any(|run| {
            run.style.weight.is_some() || run.style.italic.is_some() || run.style.mono.is_some()
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RichTextError {
    pub at: usize,
    pub message: String,
}

impl std::fmt::Display for RichTextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "rich text at byte {}: {}", self.at, self.message)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tag {
    Bold,
    Italic,
    Underline,
    Strike,
    Font,
    Mark,
    Uppercase,
    Stroke,
    SmallCaps,
    Link,
}

impl Tag {
    fn named(name: &str) -> Option<Tag> {
        Some(match name.to_ascii_lowercase().as_str() {
            "b" => Tag::Bold,
            "i" => Tag::Italic,
            "u" => Tag::Underline,
            "s" => Tag::Strike,
            "font" => Tag::Font,
            "mark" => Tag::Mark,
            "uppercase" | "uc" => Tag::Uppercase,
            "stroke" => Tag::Stroke,
            "smallcaps" | "sc" => Tag::SmallCaps,
            "a" => Tag::Link,
            _ => return None,
        })
    }
}

struct Frame {
    tag: Tag,
    style: RichStyle,
    uppercase: bool,
}

pub fn parse(markup: &str) -> Result<RichText, RichTextError> {
    let mut out = Builder {
        text: RichText {
            content: String::with_capacity(markup.len()),
            runs: Vec::new(),
            links: Vec::new(),
            images: Vec::new(),
        },
    };
    let mut stack: Vec<Frame> = Vec::new();
    let base = Frame {
        tag: Tag::Stroke,
        style: RichStyle::default(),
        uppercase: false,
    };
    let bytes = markup.as_bytes();
    let mut at = 0usize;
    let mut plain = 0usize;
    while at < bytes.len() {
        match bytes[at] {
            b'<' => {
                let Some(tag) = scan_tag(markup, at)? else {
                    at += 1;
                    continue;
                };
                let top = stack.last().unwrap_or(&base);
                out.push(&markup[plain..at], top.style, top.uppercase);
                match tag.kind {
                    TagKind::Comment => {}
                    TagKind::Break => {
                        let top = stack.last().unwrap_or(&base);
                        out.push("\n", top.style, false);
                    }
                    TagKind::Image => {
                        let image = image(tag.attributes, at)?;
                        if out.text.images.len() >= usize::from(u16::MAX) {
                            return Err(RichTextError {
                                at,
                                message: "too many images".to_owned(),
                            });
                        }
                        out.text.images.push(image);
                        let top = stack.last().unwrap_or(&base);
                        let style = RichStyle {
                            image: Some(out.text.images.len() as u16),
                            ..top.style
                        };
                        let mut encoded = [0u8; 4];
                        out.push(IMAGE.encode_utf8(&mut encoded), style, false);
                    }
                    TagKind::Open(name) => {
                        let parent = stack.last().unwrap_or(&base);
                        let frame = open(name, tag.attributes, parent, at, &mut out.text.links)?;
                        stack.push(frame);
                    }
                    TagKind::Close(name) => {
                        let expected = Tag::named(name).ok_or_else(|| RichTextError {
                            at,
                            message: format!("unknown tag </{name}>"),
                        })?;
                        match stack.pop() {
                            Some(frame) if frame.tag == expected => {}
                            Some(_) | None => {
                                return Err(RichTextError {
                                    at,
                                    message: format!("</{name}> does not close an open <{name}>"),
                                });
                            }
                        }
                    }
                }
                at = tag.end;
                plain = at;
            }
            b'&' => {
                let Some((character, end)) = scan_entity(markup, at) else {
                    at += 1;
                    continue;
                };
                let top = stack.last().unwrap_or(&base);
                out.push(&markup[plain..at], top.style, top.uppercase);
                let mut encoded = [0u8; 4];
                out.push(
                    character.encode_utf8(&mut encoded),
                    top.style,
                    top.uppercase,
                );
                at = end;
                plain = at;
            }
            _ => at += 1,
        }
    }
    let top = stack.last().unwrap_or(&base);
    out.push(&markup[plain..], top.style, top.uppercase);
    Ok(out.text)
}

struct Builder {
    text: RichText,
}

impl Builder {
    fn push(&mut self, text: &str, style: RichStyle, uppercase: bool) {
        if text.is_empty() {
            return;
        }
        let start = self.text.content.len();
        if uppercase {
            self.text
                .content
                .extend(text.chars().flat_map(char::to_uppercase));
        } else {
            self.text.content.push_str(text);
        }
        let end = self.text.content.len();
        match self.text.runs.last_mut() {
            Some(last) if last.style == style && last.range.end == start => last.range.end = end,
            _ => self.text.runs.push(RichRun {
                range: start..end,
                style,
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TagKind<'a> {
    Open(&'a str),
    Close(&'a str),
    Break,
    Image,
    Comment,
}

struct ScannedTag<'a> {
    kind: TagKind<'a>,
    attributes: &'a str,
    end: usize,
}

fn scan_tag(markup: &str, at: usize) -> Result<Option<ScannedTag<'_>>, RichTextError> {
    let rest = &markup[at + 1..];
    if let Some(comment) = rest.strip_prefix("!--") {
        let Some(close) = comment.find("-->") else {
            return Err(RichTextError {
                at,
                message: "unterminated comment".into(),
            });
        };
        return Ok(Some(ScannedTag {
            kind: TagKind::Comment,
            attributes: "",
            end: at + 4 + close + 3,
        }));
    }
    let closing = rest.starts_with('/');
    let name_start = if closing { 1 } else { 0 };
    let first = rest[name_start..].chars().next();
    if !first.is_some_and(|character| character.is_ascii_alphabetic()) {
        return Ok(None);
    }
    let Some(close) = find_tag_end(rest) else {
        return Err(RichTextError {
            at,
            message: "a tag that never closes".into(),
        });
    };
    let inner = &rest[name_start..close];
    let self_closing = inner.ends_with('/');
    let inner = inner.trim_end_matches('/').trim_end();
    let name_end = inner
        .find(|character: char| character.is_whitespace())
        .unwrap_or(inner.len());
    let name = &inner[..name_end];
    let attributes = inner[name_end..].trim();
    let end = at + 1 + close + 1;
    if name.eq_ignore_ascii_case("br") {
        if closing {
            return Err(RichTextError {
                at,
                message: "</br> is not a tag".into(),
            });
        }
        return Ok(Some(ScannedTag {
            kind: TagKind::Break,
            attributes: "",
            end,
        }));
    }
    if name.eq_ignore_ascii_case("img") {
        if closing {
            return Err(RichTextError {
                at,
                message: "</img> is not a tag".into(),
            });
        }
        return Ok(Some(ScannedTag {
            kind: TagKind::Image,
            attributes,
            end,
        }));
    }
    if closing {
        if !attributes.is_empty() {
            return Err(RichTextError {
                at,
                message: format!("</{name}> takes no attributes"),
            });
        }
        return Ok(Some(ScannedTag {
            kind: TagKind::Close(name),
            attributes: "",
            end,
        }));
    }
    if self_closing {
        return Err(RichTextError {
            at,
            message: format!("<{name}/> closes itself and styles nothing"),
        });
    }
    Ok(Some(ScannedTag {
        kind: TagKind::Open(name),
        attributes,
        end,
    }))
}

fn find_tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, character) in rest.char_indices() {
        match (quote, character) {
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if character == open => quote = None,
            (None, '>') => return Some(index),
            (None, '<') => return None,
            _ => {}
        }
    }
    None
}

fn open(
    name: &str,
    attributes: &str,
    parent: &Frame,
    at: usize,
    links: &mut Vec<String>,
) -> Result<Frame, RichTextError> {
    let tag = Tag::named(name).ok_or_else(|| RichTextError {
        at,
        message: format!("unknown tag <{name}>"),
    })?;
    let mut style = parent.style;
    let mut uppercase = parent.uppercase;
    let attributes = parse_attributes(attributes, at)?;
    let refuse_attributes = |tag: &str| -> Result<(), RichTextError> {
        match attributes.first() {
            Some((key, _)) => Err(RichTextError {
                at,
                message: format!("<{tag}> takes no attribute {key:?}"),
            }),
            None => Ok(()),
        }
    };
    match tag {
        Tag::Bold => {
            refuse_attributes(name)?;
            style.weight = Some(700);
        }
        Tag::Italic => {
            refuse_attributes(name)?;
            style.italic = Some(true);
        }
        Tag::Underline => {
            refuse_attributes(name)?;
            style.underline = true;
        }
        Tag::Strike => {
            refuse_attributes(name)?;
            style.strikethrough = true;
        }
        Tag::Uppercase => {
            refuse_attributes(name)?;
            uppercase = true;
        }
        Tag::Stroke | Tag::SmallCaps => {}
        Tag::Link => {
            let mut href = None;
            for (key, value) in &attributes {
                match key.to_ascii_lowercase().as_str() {
                    "href" => href = Some(decode_entities(value)),
                    other => {
                        return Err(RichTextError {
                            at,
                            message: format!("<a> has no attribute {other:?}"),
                        });
                    }
                }
            }
            let href = href.ok_or_else(|| RichTextError {
                at,
                message: "<a> needs an href".to_owned(),
            })?;
            if links.len() >= usize::from(u16::MAX) {
                return Err(RichTextError {
                    at,
                    message: "too many links".to_owned(),
                });
            }
            links.push(href);
            style.link = Some(links.len() as u16);
        }
        Tag::Font => {
            for (key, value) in &attributes {
                match key.to_ascii_lowercase().as_str() {
                    "color" => style.color = Some(parse_color(value, at)?),
                    "transparency" => style.transparency = Some(parse_unit(value, at)?),
                    "weight" => style.weight = Some(parse_weight(value, at)?),
                    "face" | "family" => {
                        let family = value.trim();
                        style.mono = Some(
                            family.eq_ignore_ascii_case("mono")
                                || family.eq_ignore_ascii_case("code")
                                || family.eq_ignore_ascii_case("monospace"),
                        );
                    }
                    "size" => {
                        value.trim().parse::<f32>().map_err(|_| RichTextError {
                            at,
                            message: format!("size={value:?} is not a number"),
                        })?;
                    }
                    other => {
                        return Err(RichTextError {
                            at,
                            message: format!("<font> has no attribute {other:?}"),
                        });
                    }
                }
            }
        }
        Tag::Mark => {
            let mut mark = RichMark {
                color: [1.0, 0.85, 0.3],
                transparency: 0.0,
            };
            for (key, value) in &attributes {
                match key.to_ascii_lowercase().as_str() {
                    "color" => mark.color = parse_color(value, at)?,
                    "transparency" => mark.transparency = parse_unit(value, at)?,
                    other => {
                        return Err(RichTextError {
                            at,
                            message: format!("<mark> has no attribute {other:?}"),
                        });
                    }
                }
            }
            style.mark = Some(mark);
        }
    }
    Ok(Frame {
        tag,
        style,
        uppercase,
    })
}

fn image(attributes: &str, at: usize) -> Result<RichImage, RichTextError> {
    let mut src = None;
    let mut width = None;
    let mut height = None;
    let mut image = RichImage {
        src: String::new(),
        width: RichLength::Em(1.0),
        height: RichLength::Em(1.0),
        rect: None,
        color: [1.0; 3],
        transparency: 0.0,
        alt: String::new(),
    };
    for (key, value) in parse_attributes(attributes, at)? {
        match key.to_ascii_lowercase().as_str() {
            "src" => src = Some(decode_entities(value)),
            "width" => width = Some(parse_length(value, at)?),
            "height" => height = Some(parse_length(value, at)?),
            "rect" => image.rect = Some(parse_rect(value, at)?),
            "color" => image.color = parse_color(value, at)?,
            "transparency" => image.transparency = parse_unit(value, at)?,
            "alt" => image.alt = decode_entities(value),
            other => {
                return Err(RichTextError {
                    at,
                    message: format!("<img> has no attribute {other:?}"),
                });
            }
        }
    }
    image.src = src
        .filter(|src| !src.trim().is_empty())
        .ok_or_else(|| RichTextError {
            at,
            message: "<img> needs a src".to_owned(),
        })?;
    match (width, height) {
        (Some(width), Some(height)) => (image.width, image.height) = (width, height),
        (Some(side), None) | (None, Some(side)) => (image.width, image.height) = (side, side),
        (None, None) => {}
    }
    Ok(image)
}

fn parse_length(value: &str, at: usize) -> Result<RichLength, RichTextError> {
    let value = value.trim();
    let refuse = || RichTextError {
        at,
        message: format!("{value:?} is not a length (16, 16px or 1.5em)"),
    };
    let (number, length): (&str, fn(f32) -> RichLength) = match value.strip_suffix("em") {
        Some(number) => (number, RichLength::Em),
        None => (value.strip_suffix("px").unwrap_or(value), RichLength::Px),
    };
    number
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite() && *number >= 0.0)
        .map(length)
        .ok_or_else(refuse)
}

fn parse_rect(value: &str, at: usize) -> Result<[f32; 4], RichTextError> {
    let numbers: Vec<f32> = value
        .split(',')
        .map(|number| {
            number
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|number| number.is_finite())
        })
        .collect::<Option<_>>()
        .filter(|numbers: &Vec<f32>| numbers.len() == 4 && numbers[2] > 0.0 && numbers[3] > 0.0)
        .ok_or_else(|| RichTextError {
            at,
            message: format!("rect={value:?} is not x,y,width,height"),
        })?;
    Ok([numbers[0], numbers[1], numbers[2], numbers[3]])
}

fn parse_attributes(text: &str, at: usize) -> Result<Vec<(&str, &str)>, RichTextError> {
    let mut attributes = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let Some(equals) = rest.find('=') else {
            return Err(RichTextError {
                at,
                message: format!("attribute {rest:?} has no value"),
            });
        };
        let key = rest[..equals].trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
        {
            return Err(RichTextError {
                at,
                message: format!("{key:?} is not an attribute name"),
            });
        }
        let after = rest[equals + 1..].trim_start();
        let quote = after
            .chars()
            .next()
            .filter(|quote| *quote == '"' || *quote == '\'');
        let Some(quote) = quote else {
            return Err(RichTextError {
                at,
                message: format!("the value of {key} is not quoted"),
            });
        };
        let Some(close) = after[1..].find(quote) else {
            return Err(RichTextError {
                at,
                message: format!("the value of {key} is not closed"),
            });
        };
        attributes.push((key, &after[1..1 + close]));
        rest = after[close + 2..].trim_start();
    }
    Ok(attributes)
}

fn parse_color(value: &str, at: usize) -> Result<[f32; 3], RichTextError> {
    let value = value.trim();
    let refuse = || RichTextError {
        at,
        message: format!("{value:?} is not a colour"),
    };
    if let Some(hex) = value.strip_prefix('#') {
        let digits: Vec<u8> = hex
            .chars()
            .map(|character| character.to_digit(16).map(|digit| digit as u8))
            .collect::<Option<_>>()
            .ok_or_else(refuse)?;
        let channels = match digits.len() {
            3 => [digits[0] * 17, digits[1] * 17, digits[2] * 17],
            6 => [
                digits[0] * 16 + digits[1],
                digits[2] * 16 + digits[3],
                digits[4] * 16 + digits[5],
            ],
            _ => return Err(refuse()),
        };
        return Ok(channels.map(|channel| f32::from(channel) / 255.0));
    }
    let inner = value
        .strip_prefix("rgb(")
        .or_else(|| value.strip_prefix("RGB("))
        .and_then(|rest| rest.strip_suffix(')'))
        .ok_or_else(refuse)?;
    let channels: Vec<f32> = inner
        .split(',')
        .map(|channel| channel.trim().parse::<f32>().ok())
        .collect::<Option<_>>()
        .ok_or_else(refuse)?;
    if channels.len() != 3 {
        return Err(refuse());
    }
    Ok([
        channels[0].clamp(0.0, 255.0) / 255.0,
        channels[1].clamp(0.0, 255.0) / 255.0,
        channels[2].clamp(0.0, 255.0) / 255.0,
    ])
}

fn parse_unit(value: &str, at: usize) -> Result<f32, RichTextError> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite())
        .map(|number| number.clamp(0.0, 1.0))
        .ok_or_else(|| RichTextError {
            at,
            message: format!("{value:?} is not a number from 0 to 1"),
        })
}

fn parse_weight(value: &str, at: usize) -> Result<u32, RichTextError> {
    let value = value.trim();
    if let Ok(number) = value.parse::<u32>() {
        return Ok(number.clamp(100, 900));
    }
    Ok(match value.to_ascii_lowercase().as_str() {
        "thin" => 100,
        "extralight" | "ultralight" => 200,
        "light" => 300,
        "regular" | "normal" => 400,
        "medium" => 500,
        "semibold" | "demibold" => 600,
        "bold" => 700,
        "extrabold" | "ultrabold" => 800,
        "heavy" | "black" => 900,
        _ => {
            return Err(RichTextError {
                at,
                message: format!("{value:?} is not a weight"),
            });
        }
    })
}

fn scan_entity(markup: &str, at: usize) -> Option<(char, usize)> {
    let rest = &markup[at + 1..];
    let semicolon = rest.bytes().take(12).position(|byte| byte == b';')?;
    let name = &rest[..semicolon];
    let character = match name {
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "amp" => '&',
        "nbsp" => '\u{a0}',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse::<u32>().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some((character, at + 1 + semicolon + 1))
}

fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut at = 0;
    while let Some(offset) = value[at..].find('&') {
        let amp = at + offset;
        out.push_str(&value[at..amp]);
        match scan_entity(value, amp) {
            Some((character, end)) => {
                out.push(character);
                at = end;
            }
            None => {
                out.push('&');
                at = amp + 1;
            }
        }
    }
    out.push_str(&value[at..]);
    out
}

pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '&' => escaped.push_str("&amp;"),
            '"' => escaped.push_str("&quot;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

const CACHE_LIMIT: usize = 1024;

struct ParseCache {
    entries: rustc_hash::FxHashMap<Arc<str>, (Option<Arc<RichText>>, u64)>,
    clock: u64,
}

thread_local! {
    static CACHE: std::cell::RefCell<ParseCache> = std::cell::RefCell::new(ParseCache {
        entries: Default::default(),
        clock: 0,
    });
}

pub fn parse_cached(markup: &str) -> Option<Arc<RichText>> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.clock += 1;
        let clock = cache.clock;
        if let Some((parsed, used)) = cache.entries.get_mut(markup) {
            *used = clock;
            return parsed.clone();
        }
        let parsed = parse(markup).ok().map(Arc::new);
        if cache.entries.len() >= CACHE_LIMIT {
            let mut uses: Vec<u64> = cache.entries.values().map(|(_, used)| *used).collect();
            let middle = uses.len() / 2;
            let (_, cutoff, _) = uses.select_nth_unstable(middle);
            let cutoff = *cutoff;
            cache.entries.retain(|_, (_, used)| *used > cutoff);
        }
        cache
            .entries
            .insert(Arc::from(markup), (parsed.clone(), clock));
        parsed
    })
}

#[cfg(test)]
mod tests;
