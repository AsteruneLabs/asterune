use std::borrow::Cow;
use std::io::Read;

use anyhow::{Context, Result, bail, ensure};

const BINARY_MAGIC: &[u8] = b"Kaydara FBX Binary  \0";
const MAX_DEPTH: usize = 256;
const MAX_ARRAY_BYTES: usize = 512 * 1024 * 1024;

pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(BINARY_MAGIC)
}

pub(crate) fn is_ascii(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(2048)];
    std::str::from_utf8(head)
        .map(|text| text.contains("FBXHeaderExtension") || text.contains("; FBX"))
        .unwrap_or(false)
}

#[derive(Debug)]
pub(crate) struct Node<'a> {
    pub name: Cow<'a, str>,
    pub props: Vec<Prop<'a>>,
    pub children: Vec<Node<'a>>,
}

#[derive(Debug)]
pub(crate) enum Prop<'a> {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Cow<'a, str>),
    Raw(Cow<'a, [u8]>),
    Array(Array<'a>),
}

#[derive(Debug)]
pub(crate) enum Array<'a> {
    Packed {
        kind: u8,
        count: usize,
        deflated: bool,
        data: &'a [u8],
    },
    Numbers(Vec<f64>),
}

impl<'a> Node<'a> {
    pub fn child(&self, name: &str) -> Option<&Node<'a>> {
        self.children.iter().find(|child| child.name == name)
    }

    pub fn children_named<'s, 'n>(
        &'s self,
        name: &'n str,
    ) -> impl Iterator<Item = &'s Node<'a>> + use<'s, 'n, 'a> {
        self.children.iter().filter(move |child| child.name == name)
    }

    pub fn prop(&self, index: usize) -> Option<&Prop<'a>> {
        self.props.get(index)
    }

    pub fn value(&self, name: &str) -> Option<&Prop<'a>> {
        self.child(name)?.props.first()
    }

    pub fn array_f64(&self, name: &str) -> Result<Vec<f64>> {
        match self.value(name) {
            Some(prop) => prop.f64s(),
            None => Ok(Vec::new()),
        }
    }

    pub fn array_i64(&self, name: &str) -> Result<Vec<i64>> {
        match self.value(name) {
            Some(prop) => prop.i64s(),
            None => Ok(Vec::new()),
        }
    }
}

impl Prop<'_> {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => Some(*value as f64),
            Self::Bool(value) => Some(f64::from(u8::from(*value))),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Float(value) => Some(*value as i64),
            Self::Bool(value) => Some(i64::from(*value)),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Raw(value) => Some(value),
            _ => None,
        }
    }

    pub fn f64s(&self) -> Result<Vec<f64>> {
        match self {
            Self::Array(Array::Numbers(values)) => Ok(values.clone()),
            Self::Array(Array::Packed {
                kind,
                count,
                deflated,
                data,
            }) => {
                let bytes = unpack(*count, element_size(*kind)?, *deflated, data)?;
                Ok(match kind {
                    b'd' => bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|b| f64::from_le_bytes(*b))
                        .collect(),
                    b'f' => bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f64::from(f32::from_le_bytes(*b)))
                        .collect(),
                    b'i' => bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f64::from(i32::from_le_bytes(*b)))
                        .collect(),
                    b'l' => bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|b| i64::from_le_bytes(*b) as f64)
                        .collect(),
                    _ => bytes.iter().map(|b| f64::from(*b)).collect(),
                })
            }
            other => other.as_f64().map(|value| vec![value]).ok_or_else(|| {
                anyhow::anyhow!("an FBX array was expected and something else was found")
            }),
        }
    }

    pub fn i64s(&self) -> Result<Vec<i64>> {
        match self {
            Self::Array(Array::Numbers(values)) => Ok(values.iter().map(|v| *v as i64).collect()),
            Self::Array(Array::Packed {
                kind,
                count,
                deflated,
                data,
            }) => {
                let bytes = unpack(*count, element_size(*kind)?, *deflated, data)?;
                Ok(match kind {
                    b'i' => bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| i64::from(i32::from_le_bytes(*b)))
                        .collect(),
                    b'l' => bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|b| i64::from_le_bytes(*b))
                        .collect(),
                    b'd' => bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|b| f64::from_le_bytes(*b) as i64)
                        .collect(),
                    b'f' => bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b) as i64)
                        .collect(),
                    _ => bytes.iter().map(|b| i64::from(*b)).collect(),
                })
            }
            other => other.as_i64().map(|value| vec![value]).ok_or_else(|| {
                anyhow::anyhow!("an FBX array was expected and something else was found")
            }),
        }
    }
}

fn element_size(kind: u8) -> Result<usize> {
    Ok(match kind {
        b'd' | b'l' => 8,
        b'f' | b'i' => 4,
        b'b' | b'c' => 1,
        other => bail!("FBX array element type {:?} is unknown", other as char),
    })
}

fn unpack<'a>(count: usize, size: usize, deflated: bool, data: &'a [u8]) -> Result<Cow<'a, [u8]>> {
    let length = count
        .checked_mul(size)
        .context("an FBX array is too long")?;
    ensure!(length <= MAX_ARRAY_BYTES, "an FBX array is too long");
    let bytes = if deflated {
        let mut out = Vec::with_capacity(length.min(1024 * 1024));
        flate2::read::ZlibDecoder::new(data)
            .take(length as u64 + 1)
            .read_to_end(&mut out)
            .context("an FBX array did not inflate")?;
        Cow::Owned(out)
    } else {
        Cow::Borrowed(data)
    };
    ensure!(
        bytes.len() == length,
        "an FBX array's byte length disagrees with its element count"
    );
    Ok(match bytes {
        Cow::Borrowed(bytes) => Cow::Borrowed(&bytes[..length]),
        Cow::Owned(mut bytes) => {
            bytes.truncate(length);
            Cow::Owned(bytes)
        }
    })
}

pub(crate) fn parse_binary(bytes: &[u8]) -> Result<(u32, Vec<Node<'_>>)> {
    ensure!(
        is_binary(bytes) && bytes.len() >= 27,
        "this is not a binary FBX file"
    );
    let version = u32::from_le_bytes(bytes[23..27].try_into().expect("four bytes"));
    ensure!(
        (7000..10000).contains(&version),
        "FBX version {version} is not supported; re-export as FBX 2011 (7.1) or later"
    );
    let mut reader = Binary {
        bytes,
        wide: version >= 7500,
    };
    let mut at = 27;
    let mut nodes = Vec::new();
    while at < bytes.len() {
        match reader.node(at, 0, bytes.len())? {
            Some((node, next)) => {
                nodes.push(node);
                at = next;
            }
            None => break,
        }
    }
    Ok((version, nodes))
}

struct Binary<'a> {
    bytes: &'a [u8],
    wide: bool,
}

impl<'a> Binary<'a> {
    fn take(&self, at: usize, length: usize) -> Result<&'a [u8]> {
        self.bytes
            .get(at..at.checked_add(length).context("an FBX record overflows")?)
            .context("the FBX file ends inside a record")
    }

    fn u32(&self, at: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(at, 4)?.try_into().expect("four"),
        ))
    }

    fn u64(&self, at: usize) -> Result<u64> {
        Ok(u64::from_le_bytes(
            self.take(at, 8)?.try_into().expect("eight"),
        ))
    }

    fn node(&mut self, at: usize, depth: usize, limit: usize) -> Result<Option<(Node<'a>, usize)>> {
        ensure!(depth <= MAX_DEPTH, "the FBX node tree is too deep");
        let (end, count, header) = if self.wide {
            (self.u64(at)? as usize, self.u64(at + 8)? as usize, 24)
        } else {
            (self.u32(at)? as usize, self.u32(at + 4)? as usize, 12)
        };
        let name_length = *self.take(at + header, 1)?.first().expect("one") as usize;
        if end == 0 {
            return Ok(None);
        }
        ensure!(
            end > at && end <= limit,
            "an FBX record points outside the file"
        );
        let name = std::str::from_utf8(self.take(at + header + 1, name_length)?).unwrap_or("?");
        let mut cursor = at + header + 1 + name_length;
        let mut props = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            let kind = *self.take(cursor, 1)?.first().expect("one");
            cursor += 1;
            let prop = match kind {
                b'C' => {
                    cursor += 1;
                    Prop::Bool(self.take(cursor - 1, 1)?[0] != 0)
                }
                b'Y' => {
                    let value = i16::from_le_bytes(self.take(cursor, 2)?.try_into().expect("2"));
                    cursor += 2;
                    Prop::Int(i64::from(value))
                }
                b'I' => {
                    let value = i32::from_le_bytes(self.take(cursor, 4)?.try_into().expect("4"));
                    cursor += 4;
                    Prop::Int(i64::from(value))
                }
                b'L' => {
                    let value = i64::from_le_bytes(self.take(cursor, 8)?.try_into().expect("8"));
                    cursor += 8;
                    Prop::Int(value)
                }
                b'F' => {
                    let value = f32::from_le_bytes(self.take(cursor, 4)?.try_into().expect("4"));
                    cursor += 4;
                    Prop::Float(f64::from(value))
                }
                b'D' => {
                    let value = f64::from_le_bytes(self.take(cursor, 8)?.try_into().expect("8"));
                    cursor += 8;
                    Prop::Float(value)
                }
                b'f' | b'd' | b'i' | b'l' | b'b' | b'c' => {
                    let count = self.u32(cursor)? as usize;
                    let encoding = self.u32(cursor + 4)?;
                    ensure!(encoding <= 1, "an FBX array uses an unknown encoding");
                    let length = self.u32(cursor + 8)? as usize;
                    let data = self.take(cursor + 12, length)?;
                    cursor += 12 + length;
                    Prop::Array(Array::Packed {
                        kind: if kind == b'c' { b'b' } else { kind },
                        count,
                        deflated: encoding == 1,
                        data,
                    })
                }
                b'S' | b'R' => {
                    let length = self.u32(cursor)? as usize;
                    let data = self.take(cursor + 4, length)?;
                    cursor += 4 + length;
                    if kind == b'S' {
                        Prop::Str(String::from_utf8_lossy(data))
                    } else {
                        Prop::Raw(Cow::Borrowed(data))
                    }
                }
                other => bail!("FBX property type {:?} is unknown", other as char),
            };
            ensure!(
                cursor <= end,
                "an FBX property's data extends beyond its record"
            );
            props.push(prop);
        }
        let mut children = Vec::new();
        while cursor < end {
            match self.node(cursor, depth + 1, end)? {
                Some((child, next)) => {
                    children.push(child);
                    cursor = next;
                }
                None => break,
            }
        }
        Ok(Some((
            Node {
                name: Cow::Borrowed(name),
                props,
                children,
            },
            end,
        )))
    }
}

pub(crate) fn parse_ascii(text: &str) -> Result<Vec<Node<'_>>> {
    let mut lexer = Lexer { text, at: 0 };
    let mut nodes = Vec::new();
    while let Some(node) = lexer.node(0)? {
        nodes.push(node);
    }
    Ok(nodes)
}

struct Lexer<'a> {
    text: &'a str,
    at: usize,
}

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Key(&'a str),
    Text(&'a str),
    Number(&'a str),
    Word(&'a str),
    Comma,
    Open,
    Close,
    Star,
    UnterminatedText,
}

impl<'a> Lexer<'a> {
    fn skip_space(&mut self) {
        let bytes = self.text.as_bytes();
        while self.at < bytes.len() {
            match bytes[self.at] {
                b' ' | b'\t' | b'\r' | b'\n' => self.at += 1,
                b';' => {
                    while self.at < bytes.len() && bytes[self.at] != b'\n' {
                        self.at += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn peek(&mut self) -> Option<Token<'a>> {
        let saved = self.at;
        let token = self.next();
        self.at = saved;
        token
    }

    fn next(&mut self) -> Option<Token<'a>> {
        self.skip_space();
        let bytes = self.text.as_bytes();
        let start = self.at;
        let first = *bytes.get(start)?;
        self.at += 1;
        Some(match first {
            b',' => Token::Comma,
            b'{' => Token::Open,
            b'}' => Token::Close,
            b'*' => Token::Star,
            b'"' => {
                while self.at < bytes.len() && bytes[self.at] != b'"' {
                    self.at += 1;
                }
                if self.at == bytes.len() {
                    Token::UnterminatedText
                } else {
                    self.at += 1;
                    Token::Text(&self.text[start + 1..self.at - 1])
                }
            }
            b'-' | b'+' | b'.' | b'0'..=b'9' => {
                while self.at < bytes.len()
                    && matches!(
                        bytes[self.at],
                        b'0'..=b'9' | b'.' | b'e' | b'E' | b'-' | b'+'
                    )
                {
                    self.at += 1;
                }
                Token::Number(&self.text[start..self.at])
            }
            _ => {
                self.at = start + self.text[start..].chars().next()?.len_utf8();
                while self.at < bytes.len()
                    && (bytes[self.at].is_ascii_alphanumeric()
                        || matches!(bytes[self.at], b'_' | b'|' | b'-'))
                {
                    self.at += 1;
                }
                if bytes.get(self.at) == Some(&b':') {
                    self.at += 1;
                    Token::Key(&self.text[start..self.at - 1])
                } else {
                    Token::Word(&self.text[start..self.at])
                }
            }
        })
    }

    fn node(&mut self, depth: usize) -> Result<Option<Node<'a>>> {
        ensure!(depth <= MAX_DEPTH, "the FBX node tree is too deep");
        let name = match self.next() {
            None if depth == 0 => return Ok(None),
            Some(Token::Close) if depth > 0 => return Ok(None),
            Some(Token::Key(name)) => name,
            other => bail!("the ASCII FBX has {other:?} where a record name belongs"),
        };
        let mut props = Vec::new();
        let mut children = Vec::new();
        loop {
            match self.peek() {
                Some(Token::Text(text)) => {
                    self.next();
                    props.push(Prop::Str(Cow::Borrowed(text)));
                }
                Some(Token::Number(number)) => {
                    self.next();
                    props.push(number_prop(number)?);
                }
                Some(Token::Word(word)) => {
                    self.next();
                    props.push(match word {
                        "T" | "Y" => Prop::Bool(true),
                        "F" | "N" => Prop::Bool(false),
                        other => Prop::Str(Cow::Borrowed(other)),
                    });
                }
                Some(Token::Star) => {
                    self.next();
                    let Some(Token::Number(count)) = self.next() else {
                        bail!("an ASCII FBX array has no element count");
                    };
                    let count = count.parse::<usize>().context("invalid FBX array count")?;
                    ensure!(count <= MAX_ARRAY_BYTES / 8, "an FBX array is too long");
                    ensure!(
                        self.next() == Some(Token::Open),
                        "an ASCII FBX array has no body"
                    );
                    ensure!(
                        self.next() == Some(Token::Key("a")),
                        "an ASCII FBX array has no data"
                    );
                    let mut values = Vec::new();
                    loop {
                        match self.next() {
                            Some(Token::Number(number)) => {
                                ensure!(
                                    values.len() < count,
                                    "an ASCII FBX array has too many elements"
                                );
                                values.push(
                                    number.parse::<f64>().context("invalid FBX array number")?,
                                );
                            }
                            Some(Token::Comma) => {}
                            Some(Token::Close) => break,
                            other => bail!(
                                "an ASCII FBX array has invalid or incomplete data: {other:?}"
                            ),
                        }
                    }
                    ensure!(
                        values.len() == count,
                        "an ASCII FBX array's element count disagrees with its data"
                    );
                    props.push(Prop::Array(Array::Numbers(values)));
                }
                Some(Token::Comma) => {
                    self.next();
                }
                Some(Token::Open) => {
                    self.next();
                    while let Some(child) = self.node(depth + 1)? {
                        children.push(child);
                    }
                    break;
                }
                Some(Token::UnterminatedText) => bail!("an ASCII FBX string is not terminated"),
                _ => break,
            }
        }
        Ok(Some(Node {
            name: Cow::Borrowed(name),
            props,
            children,
        }))
    }
}

fn number_prop(number: &str) -> Result<Prop<'static>> {
    if !number.contains(['.', 'e', 'E'])
        && let Ok(value) = number.parse::<i64>()
    {
        return Ok(Prop::Int(value));
    }
    Ok(Prop::Float(
        number.parse::<f64>().context("invalid FBX number")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_rejects_truncation_and_invalid_numbers_and_preserves_strings() {
        for text in [
            "Objects: {",
            "}",
            "N: { Values: *2 { a: 1 } }",
            "N: { Values: *1 { a: 1,2 } }",
            "N: { Values: *1 { a: 1",
            "N: 1e+",
            "N: \"unfinished",
            "N: *1 { a: 1e+ }",
        ] {
            assert!(parse_ascii(text).is_err(), "accepted {text}");
        }
        let nodes = parse_ascii(r#"FileName: "textures/asset::diffuse.png""#).unwrap();
        assert_eq!(
            nodes[0].prop(0).and_then(Prop::as_str),
            Some("textures/asset::diffuse.png")
        );
    }

    #[test]
    fn malformed_arrays_and_excessive_nesting_are_errors() {
        use std::io::Write;
        let mut compressed =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        compressed.write_all(&[1; 1024]).unwrap();
        let compressed = compressed.finish().unwrap();
        assert!(unpack(1, 1, true, &compressed).is_err());
        assert!(unpack(usize::MAX, 8, false, &[]).is_err());
        let nested = format!(
            "{}{}",
            "N: { ".repeat(MAX_DEPTH + 2),
            "}".repeat(MAX_DEPTH + 2)
        );
        assert!(parse_ascii(&nested).is_err());
        assert!(parse_ascii("Objects: { 🐈 }").is_err());
    }

    #[test]
    fn ascii_records_nest_and_hold_arrays() {
        let text = "; FBX 7.4.0 project file\nObjects:  {\n\tGeometry: 1, \"Geometry::Cube\", \"Mesh\" {\n\t\tVertices: *6 {\n\t\t\ta: 0,0,0,1,0,0\n\t\t} \n\t\tGeometryVersion: 124\n\t}\n}\n";
        let nodes = parse_ascii(text).expect("parses");
        let geometry = nodes[0].child("Geometry").expect("geometry");
        assert_eq!(geometry.props[0].as_i64(), Some(1));
        assert_eq!(geometry.props[1].as_str(), Some("Geometry::Cube"));
        assert_eq!(
            geometry.array_f64("Vertices").expect("array"),
            [0., 0., 0., 1., 0., 0.]
        );
        assert_eq!(
            geometry.value("GeometryVersion").and_then(Prop::as_i64),
            Some(124)
        );
    }
}
