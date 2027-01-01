use std::collections::BTreeMap;

use crate::{Color, Handle, Instance, Transform, Value, Vector3};

const NIL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const NUMBER: u8 = 3;
const STRING: u8 = 4;
const BUFFER: u8 = 5;
const ARRAY: u8 = 6;
const MAP: u8 = 7;
const VECTOR: u8 = 8;
const TRANSFORM: u8 = 9;
const COLOR: u8 = 10;
const INSTANCE: u8 = 11;
const HANDLE: u8 = 12;

pub const MAX_DEPTH: usize = 64;

pub fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

fn length(count: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(&u32::try_from(count).unwrap_or(u32::MAX).to_le_bytes());
}

fn bytes(data: &[u8], out: &mut Vec<u8>) {
    length(data.len(), out);
    out.extend_from_slice(data);
}

fn floats(values: &[f32], out: &mut Vec<u8>) {
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Nil => out.push(NIL),
        Value::Bool(false) => out.push(FALSE),
        Value::Bool(true) => out.push(TRUE),
        Value::Number(number) => {
            out.push(NUMBER);
            out.extend_from_slice(&number.to_le_bytes());
        }
        Value::String(text) => {
            out.push(STRING);
            bytes(text, out);
        }
        Value::Buffer(data) => {
            out.push(BUFFER);
            bytes(data, out);
        }
        Value::Array(items) => {
            out.push(ARRAY);
            length(items.len(), out);
            for item in items {
                write(item, out);
            }
        }
        Value::Map(entries) => {
            out.push(MAP);
            length(entries.len(), out);
            for (key, item) in entries {
                bytes(key.as_bytes(), out);
                write(item, out);
            }
        }
        Value::Vector(vector) => {
            out.push(VECTOR);
            floats(&vector.to_array(), out);
        }
        Value::Transform(frame) => {
            out.push(TRANSFORM);
            floats(&frame.position.to_array(), out);
            floats(&frame.rotation, out);
        }
        Value::Color(color) => {
            out.push(COLOR);
            floats(&[color.r, color.g, color.b], out);
        }
        Value::Instance(instance) => {
            out.push(INSTANCE);
            out.extend_from_slice(&instance.0.to_le_bytes());
        }
        Value::Handle(handle) => {
            out.push(HANDLE);
            out.extend_from_slice(&handle.0.to_le_bytes());
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8], String> {
        let end = self
            .at
            .checked_add(count)
            .filter(|end| *end <= self.data.len());
        let end = end.ok_or_else(|| "the value's bytes end early".to_owned())?;
        let taken = &self.data[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn length(&mut self) -> Result<usize, String> {
        let raw = self.take(4)?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N], String> {
        let raw = self.take(4 * N)?;
        Ok(std::array::from_fn(|index| {
            f32::from_le_bytes(
                raw[4 * index..4 * index + 4]
                    .try_into()
                    .expect("four bytes"),
            )
        }))
    }

    fn word(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("eight bytes"),
        ))
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err(format!("tables nest deeper than {MAX_DEPTH}"));
        }
        let tag = self.take(1)?[0];
        Ok(match tag {
            NIL => Value::Nil,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            NUMBER => {
                let raw = self.take(8)?;
                Value::Number(f64::from_le_bytes(raw.try_into().expect("eight bytes")))
            }
            STRING => {
                let count = self.length()?;
                Value::String(self.take(count)?.to_vec())
            }
            BUFFER => {
                let count = self.length()?;
                Value::Buffer(self.take(count)?.to_vec())
            }
            ARRAY => {
                let count = self.length()?;
                let mut items = Vec::with_capacity(count.min(self.data.len() - self.at));
                for _ in 0..count {
                    items.push(self.value(depth + 1)?);
                }
                Value::Array(items)
            }
            MAP => {
                let count = self.length()?;
                let mut entries = BTreeMap::new();
                for _ in 0..count {
                    let size = self.length()?;
                    let key = String::from_utf8(self.take(size)?.to_vec())
                        .map_err(|_| "a table key is not UTF-8".to_owned())?;
                    entries.insert(key, self.value(depth + 1)?);
                }
                Value::Map(entries)
            }
            VECTOR => Value::Vector(Vector3::from_array(self.floats()?)),
            TRANSFORM => {
                let position = Vector3::from_array(self.floats()?);
                Value::Transform(Transform {
                    position,
                    rotation: self.floats()?,
                })
            }
            COLOR => {
                let [r, g, b] = self.floats()?;
                Value::Color(Color { r, g, b })
            }
            INSTANCE => Value::Instance(Instance(self.word()?)),
            HANDLE => Value::Handle(Handle(self.word()?)),
            other => return Err(format!("unknown value tag {other}")),
        })
    }
}

pub fn decode(data: &[u8]) -> Result<Value, String> {
    let mut reader = Reader { data, at: 0 };
    let value = reader.value(0)?;
    if reader.at != data.len() {
        return Err("bytes left over after the value".into());
    }
    Ok(value)
}
