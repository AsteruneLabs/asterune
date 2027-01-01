use serde::{Deserialize, Serialize};

use crate::{InstanceId, PlayerId};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ReplicaTarget {
    Instance(InstanceId),
    Player(PlayerId),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum ComponentValue {
    Bool(bool),
    Int(i64),
    Number(f64),
    String(String),
    Enum(String),
    Vector2([f32; 2]),
    Vector3([f32; 3]),
    Color([f32; 3]),
    UDim2 {
        x: (f32, i32),
        y: (f32, i32),
    },
    Transform {
        position: [f32; 3],
        rotation: [f32; 4],
    },
    Ref(Option<ReplicaTarget>),
    Nil,
    List(Vec<ComponentValue>),
    Map(Vec<(ComponentValue, ComponentValue)>),
    Struct(Vec<(String, ComponentValue)>),
    Buffer(Vec<u8>),
    Edits(Vec<CollectionEdit>),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum CollectionEdit {
    Set(ComponentValue, ComponentValue),
    Remove(ComponentValue),
    Truncate(u32),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ComponentDeclaration {
    pub index: u16,
    pub name: String,
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ComponentChange {
    pub target: ReplicaTarget,
    pub component: u16,
    pub added: bool,
    pub mask: u64,
    pub values: Vec<ComponentValue>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComponentRemoval {
    pub target: ReplicaTarget,
    pub component: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TagsChange {
    pub target: ReplicaTarget,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AttributesChange {
    pub target: ReplicaTarget,
    pub attributes: Vec<(String, Option<String>)>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct InstanceShape {
    pub id: InstanceId,
    pub class: String,
    pub name: String,
    pub parent: InstanceId,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct ReplicaUpdate {
    pub declared: Vec<ComponentDeclaration>,
    pub instances: Vec<InstanceShape>,
    pub parents: Vec<(InstanceId, InstanceId)>,
    pub destroyed: Vec<InstanceId>,
    #[serde(with = "packed")]
    pub changed: Vec<ComponentChange>,
    pub removed: Vec<ComponentRemoval>,
    pub tags: Vec<TagsChange>,
    pub attributes: Vec<AttributesChange>,
}

impl ReplicaUpdate {
    pub fn is_empty(&self) -> bool {
        self.declared.is_empty()
            && self.instances.is_empty()
            && self.parents.is_empty()
            && self.destroyed.is_empty()
            && self.changed.is_empty()
            && self.removed.is_empty()
            && self.tags.is_empty()
            && self.attributes.is_empty()
    }
}

pub mod packed {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{CollectionEdit, ComponentChange, ComponentValue, ReplicaTarget};

    const MAX_CHANGES: usize = 1 << 20;
    const MAX_STRING: usize = 1 << 20;
    const MAX_ITEMS: usize = 1 << 16;
    const MAX_DEPTH: usize = 8;

    pub fn serialize<S: Serializer>(
        changes: &[ComponentChange],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        encode(changes).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<ComponentChange>, D::Error> {
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        decode(&bytes).map_err(serde::de::Error::custom)
    }

    fn varint(out: &mut Vec<u8>, mut value: u64) {
        while value >= 0x80 {
            out.push((value as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }

    fn zigzag(value: i64) -> u64 {
        ((value << 1) ^ (value >> 63)) as u64
    }

    fn unzigzag(value: u64) -> i64 {
        ((value >> 1) as i64) ^ -((value & 1) as i64)
    }

    fn floats(out: &mut Vec<u8>, values: &[f32]) {
        for value in values {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }

    pub fn encode(changes: &[ComponentChange]) -> Vec<u8> {
        let mut out = Vec::with_capacity(changes.len() * 12);
        varint(&mut out, changes.len() as u64);
        let mut index = 0;
        let mut last_id: i64 = 0;
        while index < changes.len() {
            let head = &changes[index];
            let run = changes[index..]
                .iter()
                .take_while(|change| {
                    change.component == head.component
                        && change.added == head.added
                        && change.mask == head.mask
                })
                .count();
            varint(&mut out, run as u64);
            varint(&mut out, u64::from(head.component));
            out.push(u8::from(head.added));
            varint(&mut out, head.mask);
            for change in &changes[index..index + run] {
                match change.target {
                    ReplicaTarget::Instance(id) => {
                        out.push(0);
                        varint(&mut out, zigzag((id as i64).wrapping_sub(last_id)));
                        last_id = id as i64;
                    }
                    ReplicaTarget::Player(player) => {
                        out.push(1);
                        varint(&mut out, zigzag(player));
                    }
                }
                varint(&mut out, change.values.len() as u64);
                for value in &change.values {
                    value_bytes(&mut out, value);
                }
            }
            index += run;
        }
        out
    }

    fn value_bytes(out: &mut Vec<u8>, value: &ComponentValue) {
        match value {
            ComponentValue::Bool(value) => out.extend_from_slice(&[0, u8::from(*value)]),
            ComponentValue::Int(value) => {
                out.push(1);
                varint(out, zigzag(*value));
            }
            ComponentValue::Number(value) => {
                out.push(2);
                out.extend_from_slice(&value.to_le_bytes());
            }
            ComponentValue::String(text) | ComponentValue::Enum(text) => {
                out.push(if matches!(value, ComponentValue::String(_)) {
                    3
                } else {
                    4
                });
                varint(out, text.len() as u64);
                out.extend_from_slice(text.as_bytes());
            }
            ComponentValue::Vector2(value) => {
                out.push(5);
                floats(out, value);
            }
            ComponentValue::Vector3(value) => {
                out.push(6);
                floats(out, value);
            }
            ComponentValue::Color(value) => {
                out.push(7);
                floats(out, value);
            }
            ComponentValue::UDim2 { x, y } => {
                out.push(8);
                out.extend_from_slice(&x.0.to_le_bytes());
                out.extend_from_slice(&x.1.to_le_bytes());
                out.extend_from_slice(&y.0.to_le_bytes());
                out.extend_from_slice(&y.1.to_le_bytes());
            }
            ComponentValue::Transform { position, rotation } => {
                out.push(9);
                floats(out, position);
                floats(out, rotation);
            }
            ComponentValue::Ref(None) => out.push(10),
            ComponentValue::Ref(Some(ReplicaTarget::Instance(id))) => {
                out.push(11);
                varint(out, *id);
            }
            ComponentValue::Ref(Some(ReplicaTarget::Player(player))) => {
                out.push(12);
                varint(out, zigzag(*player));
            }
            ComponentValue::Nil => out.push(14),
            ComponentValue::List(items) => {
                out.push(15);
                varint(out, items.len() as u64);
                for item in items {
                    value_bytes(out, item);
                }
            }
            ComponentValue::Map(entries) => {
                out.push(16);
                varint(out, entries.len() as u64);
                for (key, item) in entries {
                    value_bytes(out, key);
                    value_bytes(out, item);
                }
            }
            ComponentValue::Struct(fields) => {
                out.push(17);
                varint(out, fields.len() as u64);
                for (name, item) in fields {
                    varint(out, name.len() as u64);
                    out.extend_from_slice(name.as_bytes());
                    value_bytes(out, item);
                }
            }
            ComponentValue::Buffer(bytes) => {
                out.push(18);
                varint(out, bytes.len() as u64);
                out.extend_from_slice(bytes);
            }
            ComponentValue::Edits(edits) => {
                out.push(19);
                varint(out, edits.len() as u64);
                for edit in edits {
                    match edit {
                        CollectionEdit::Set(key, item) => {
                            out.push(0);
                            value_bytes(out, key);
                            value_bytes(out, item);
                        }
                        CollectionEdit::Remove(key) => {
                            out.push(1);
                            value_bytes(out, key);
                        }
                        CollectionEdit::Truncate(length) => {
                            out.push(2);
                            varint(out, u64::from(*length));
                        }
                    }
                }
            }
        }
    }

    struct Reader<'a> {
        bytes: &'a [u8],
        at: usize,
    }

    impl Reader<'_> {
        fn byte(&mut self) -> Result<u8, String> {
            let byte = *self.bytes.get(self.at).ok_or("packed changes end early")?;
            self.at += 1;
            Ok(byte)
        }

        fn take(&mut self, count: usize) -> Result<&[u8], String> {
            let end = self
                .at
                .checked_add(count)
                .filter(|end| *end <= self.bytes.len());
            let end = end.ok_or("packed changes end early")?;
            let slice = &self.bytes[self.at..end];
            self.at = end;
            Ok(slice)
        }

        fn varint(&mut self) -> Result<u64, String> {
            let mut value = 0u64;
            for shift in (0..64).step_by(7) {
                let byte = self.byte()?;
                value |= u64::from(byte & 0x7f) << shift;
                if byte & 0x80 == 0 {
                    return Ok(value);
                }
            }
            Err("a packed varint is too long".into())
        }

        fn f32s<const N: usize>(&mut self) -> Result<[f32; N], String> {
            let mut out = [0.0; N];
            for value in &mut out {
                *value = f32::from_le_bytes(self.take(4)?.try_into().expect("four bytes"));
            }
            Ok(out)
        }

        fn i32(&mut self) -> Result<i32, String> {
            Ok(i32::from_le_bytes(
                self.take(4)?.try_into().expect("four bytes"),
            ))
        }

        fn text(&mut self) -> Result<String, String> {
            let length = self.varint()? as usize;
            if length > MAX_STRING {
                return Err("a packed string is too long".into());
            }
            String::from_utf8(self.take(length)?.to_vec())
                .map_err(|_| "a packed string is not UTF-8".into())
        }

        fn count(&mut self) -> Result<usize, String> {
            let count = self.varint()? as usize;
            if count > MAX_ITEMS {
                return Err("a packed collection is too large".into());
            }
            Ok(count)
        }

        fn value(&mut self) -> Result<ComponentValue, String> {
            self.value_at(0)
        }

        fn value_at(&mut self, depth: usize) -> Result<ComponentValue, String> {
            if depth > MAX_DEPTH {
                return Err("a packed collection nests too deep".into());
            }
            Ok(match self.byte()? {
                0 => ComponentValue::Bool(self.byte()? != 0),
                1 => ComponentValue::Int(unzigzag(self.varint()?)),
                2 => ComponentValue::Number(f64::from_le_bytes(
                    self.take(8)?.try_into().expect("eight bytes"),
                )),
                3 => ComponentValue::String(self.text()?),
                4 => ComponentValue::Enum(self.text()?),
                5 => ComponentValue::Vector2(self.f32s()?),
                6 => ComponentValue::Vector3(self.f32s()?),
                7 => ComponentValue::Color(self.f32s()?),
                8 => {
                    let [xs] = self.f32s::<1>()?;
                    let xo = self.i32()?;
                    let [ys] = self.f32s::<1>()?;
                    let yo = self.i32()?;
                    ComponentValue::UDim2 {
                        x: (xs, xo),
                        y: (ys, yo),
                    }
                }
                9 => ComponentValue::Transform {
                    position: self.f32s()?,
                    rotation: self.f32s()?,
                },
                10 => ComponentValue::Ref(None),
                11 => ComponentValue::Ref(Some(ReplicaTarget::Instance(self.varint()?))),
                12 => ComponentValue::Ref(Some(ReplicaTarget::Player(unzigzag(self.varint()?)))),
                14 => ComponentValue::Nil,
                15 => {
                    let count = self.count()?;
                    ComponentValue::List(
                        (0..count)
                            .map(|_| self.value_at(depth + 1))
                            .collect::<Result<_, _>>()?,
                    )
                }
                16 => {
                    let count = self.count()?;
                    let mut entries = Vec::with_capacity(count.min(4096));
                    for _ in 0..count {
                        let key = self.value_at(depth + 1)?;
                        entries.push((key, self.value_at(depth + 1)?));
                    }
                    ComponentValue::Map(entries)
                }
                17 => {
                    let count = self.count()?;
                    let mut fields = Vec::with_capacity(count.min(64));
                    for _ in 0..count {
                        let name = self.text()?;
                        fields.push((name, self.value_at(depth + 1)?));
                    }
                    ComponentValue::Struct(fields)
                }
                18 => {
                    let length = self.varint()? as usize;
                    if length > MAX_STRING {
                        return Err("a packed buffer is too long".into());
                    }
                    ComponentValue::Buffer(self.take(length)?.to_vec())
                }
                19 => {
                    let count = self.count()?;
                    let mut edits = Vec::with_capacity(count.min(4096));
                    for _ in 0..count {
                        edits.push(match self.byte()? {
                            0 => {
                                let key = self.value_at(depth + 1)?;
                                CollectionEdit::Set(key, self.value_at(depth + 1)?)
                            }
                            1 => CollectionEdit::Remove(self.value_at(depth + 1)?),
                            2 => CollectionEdit::Truncate(
                                u32::try_from(self.varint()?)
                                    .map_err(|_| "a packed length is too large")?,
                            ),
                            other => return Err(format!("unknown packed edit {other}")),
                        });
                    }
                    ComponentValue::Edits(edits)
                }
                other => return Err(format!("unknown packed value type {other}")),
            })
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Vec<ComponentChange>, String> {
        let mut reader = Reader { bytes, at: 0 };
        let count = reader.varint()? as usize;
        if count > MAX_CHANGES {
            return Err("too many packed changes".into());
        }
        let mut changes = Vec::with_capacity(count.min(4096));
        let mut last_id: i64 = 0;
        while changes.len() < count {
            let run = reader.varint()? as usize;
            if run == 0 || changes.len() + run > count {
                return Err("a packed run does not fit its count".into());
            }
            let component =
                u16::try_from(reader.varint()?).map_err(|_| "component index out of range")?;
            let added = reader.byte()? != 0;
            let mask = reader.varint()?;
            for _ in 0..run {
                let target = match reader.byte()? {
                    0 => {
                        last_id = last_id.wrapping_add(unzigzag(reader.varint()?));
                        ReplicaTarget::Instance(last_id as u64)
                    }
                    1 => ReplicaTarget::Player(unzigzag(reader.varint()?)),
                    other => return Err(format!("unknown packed target {other}")),
                };
                let values = reader.varint()? as usize;
                if values > 64 {
                    return Err("a packed change has more than 64 values".into());
                }
                let values = (0..values)
                    .map(|_| reader.value())
                    .collect::<Result<_, _>>()?;
                changes.push(ComponentChange {
                    target,
                    component,
                    added,
                    mask,
                    values,
                });
            }
        }
        if reader.at != bytes.len() {
            return Err("packed changes have trailing bytes".into());
        }
        Ok(changes)
    }
}
