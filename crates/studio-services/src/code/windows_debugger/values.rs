use std::fmt::Write as _;
use std::rc::Rc;

const MOST_ITEMS: usize = 100;
const MOST_TEXT: usize = 4096;
const MOST_DEPTH: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Ty {
    Pdb { module: u64, id: u32 },
    Prim(Prim),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Prim {
    Bool,
    Char,
    Int(u8),
    Uint(u8),
    Float(u8),
    Unit,
}

impl Prim {
    pub fn size(self) -> u64 {
        match self {
            Prim::Bool => 1,
            Prim::Char => 4,
            Prim::Int(size) | Prim::Uint(size) | Prim::Float(size) => u64::from(size),
            Prim::Unit => 0,
        }
    }

    fn rust_name(self) -> String {
        match self {
            Prim::Bool => "bool".into(),
            Prim::Char => "char".into(),
            Prim::Int(size) => format!("i{}", u32::from(size) * 8),
            Prim::Uint(size) => format!("u{}", u32::from(size) * 8),
            Prim::Float(size) => format!("f{}", u32::from(size) * 8),
            Prim::Unit => "()".into(),
        }
    }

    pub fn named(name: &str) -> Option<Prim> {
        Some(match name {
            "bool" => Prim::Bool,
            "char" => Prim::Char,
            "i8" => Prim::Int(1),
            "i16" => Prim::Int(2),
            "i32" => Prim::Int(4),
            "i64" | "isize" => Prim::Int(8),
            "i128" => Prim::Int(16),
            "u8" => Prim::Uint(1),
            "u16" => Prim::Uint(2),
            "u32" => Prim::Uint(4),
            "u64" | "usize" => Prim::Uint(8),
            "u128" => Prim::Uint(16),
            "f32" => Prim::Float(4),
            "f64" => Prim::Float(8),
            "tuple$<>" | "()" => Prim::Unit,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Field {
    pub name: String,
    pub offset: Option<u64>,
    pub ty: Ty,
    pub constant: Option<i128>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Prim(Prim),
    Pointer {
        to: Ty,
        function: bool,
    },
    Struct {
        name: String,
        size: u64,
        fields: Vec<Field>,
    },
    Enum {
        name: String,
        prim: Prim,
        values: Vec<(String, i128)>,
    },
    Array {
        element: Ty,
        count: u64,
    },
    Function,
    Opaque(String),
}

pub(super) trait Memory {
    fn read(&self, address: u64, length: usize) -> Option<Vec<u8>>;
    fn kind(&self, ty: Ty) -> Rc<Kind>;
    fn type_named(&self, near: Ty, name: &str) -> Option<Ty>;
    fn symbol(&self, address: u64) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Int(i128),
    Float(f64),
    Bool(bool),
    Char(char),
    Text(String),
    Place { address: u64, ty: Ty },
}

pub(super) fn size_of(memory: &dyn Memory, ty: Ty) -> u64 {
    match &*memory.kind(ty) {
        Kind::Prim(prim) => prim.size(),
        Kind::Pointer { .. } | Kind::Function => 8,
        Kind::Struct { size, .. } => *size,
        Kind::Enum { prim, .. } => prim.size(),
        Kind::Array { element, count } => size_of(memory, *element) * count,
        Kind::Opaque(_) => 0,
    }
}

fn read_uint(memory: &dyn Memory, address: u64, size: u64) -> Option<u128> {
    let bytes = memory.read(address, size as usize)?;
    let mut wide = [0u8; 16];
    wide[..bytes.len().min(16)].copy_from_slice(&bytes[..bytes.len().min(16)]);
    Some(u128::from_le_bytes(wide))
}

pub(super) fn read_u64(memory: &dyn Memory, address: u64) -> Option<u64> {
    read_uint(memory, address, 8).map(|value| value as u64)
}

pub(super) fn prim_value(prim: Prim, bits: u128) -> Value {
    match prim {
        Prim::Bool => Value::Bool(bits & 0xff != 0),
        Prim::Char => {
            Value::Char(char::from_u32(bits as u32).unwrap_or(char::REPLACEMENT_CHARACTER))
        }
        Prim::Int(size) => {
            let shift = 128 - u32::from(size) * 8;
            Value::Int(((bits << shift) as i128) >> shift)
        }
        Prim::Uint(16) => Value::Int(bits as i128),
        Prim::Uint(size) => Value::Int((bits & ((1u128 << (u32::from(size) * 8)) - 1)) as i128),
        Prim::Float(4) => Value::Float(f64::from(f32::from_bits(bits as u32))),
        Prim::Float(_) => Value::Float(f64::from_bits(bits as u64)),
        Prim::Unit => Value::Int(0),
    }
}

pub(super) fn load(memory: &dyn Memory, value: &Value) -> Result<Value, String> {
    let Value::Place { address, ty } = value else {
        return Ok(value.clone());
    };
    let unreadable = || format!("cannot read the game's memory at {address:#x}");
    Ok(match &*memory.kind(*ty) {
        Kind::Prim(prim) => prim_value(
            *prim,
            read_uint(memory, *address, prim.size()).ok_or_else(unreadable)?,
        ),
        Kind::Enum { prim, .. } => prim_value(
            *prim,
            read_uint(memory, *address, prim.size()).ok_or_else(unreadable)?,
        ),
        Kind::Pointer { to, function } => {
            let pointer = read_u64(memory, *address).ok_or_else(unreadable)?;
            let pointee = (!function && pointer != 0).then(|| memory.kind(*to));
            match pointee.as_deref() {
                Some(Kind::Struct { name, fields, .. }) => {
                    match text(memory, pointer, name, fields) {
                        Some(text) => Value::Text(text),
                        None => Value::Int(i128::from(pointer)),
                    }
                }
                _ => Value::Int(i128::from(pointer)),
            }
        }
        Kind::Struct { name, fields, .. } => match text(memory, *address, name, fields) {
            Some(text) => Value::Text(text),
            None => value.clone(),
        },
        _ => value.clone(),
    })
}

fn field<'a>(fields: &'a [Field], name: &str) -> Option<&'a Field> {
    fields
        .iter()
        .find(|field| field.name == name && field.offset.is_some())
}

fn member(memory: &dyn Memory, address: u64, fields: &[Field], path: &[&str]) -> Option<(u64, Ty)> {
    let (first, rest) = path.split_first()?;
    let found = field(fields, first)?;
    let at = address + found.offset?;
    if rest.is_empty() {
        return Some((at, found.ty));
    }
    match &*memory.kind(found.ty) {
        Kind::Struct { fields, .. } => member(memory, at, fields, rest),
        _ => None,
    }
}

fn first_pointer(memory: &dyn Memory, address: u64, ty: Ty, depth: usize) -> Option<u64> {
    match &*memory.kind(ty) {
        Kind::Pointer { .. } => read_u64(memory, address),
        Kind::Struct { fields, .. } if depth < 8 => fields
            .iter()
            .filter(|field| field.offset.is_some())
            .find_map(|field| first_pointer(memory, address + field.offset?, field.ty, depth + 1)),
        _ => None,
    }
}

fn text(memory: &dyn Memory, address: u64, name: &str, fields: &[Field]) -> Option<String> {
    let (data, length) = if name == "alloc::string::String" {
        let (vec, vec_ty) = member(memory, address, fields, &["vec"])?;
        let Kind::Struct {
            fields: vec_fields, ..
        } = &*memory.kind(vec_ty)
        else {
            return None;
        };
        let (buf, buf_ty) = member(memory, vec, vec_fields, &["buf"])?;
        let (len, _) = member(memory, vec, vec_fields, &["len"])?;
        (
            first_pointer(memory, buf, buf_ty, 0)?,
            read_u64(memory, len)?,
        )
    } else if matches!(
        name,
        "ref$<str$>" | "ref_mut$<str$>" | "ptr_const$<str$>" | "ptr_mut$<str$>"
    ) {
        let (data, _) = member(memory, address, fields, &["data_ptr"])?;
        let (length, _) = member(memory, address, fields, &["length"])?;
        (read_u64(memory, data)?, read_u64(memory, length)?)
    } else {
        return None;
    };
    if length == 0 {
        return Some(String::new());
    }
    let shown = (length as usize).min(MOST_TEXT);
    let bytes = memory.read(data, shown)?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if shown < length as usize {
        text.push('…');
    }
    Some(text)
}

pub(super) fn elements(memory: &dyn Memory, address: u64, ty: Ty) -> Option<(u64, Ty, u64)> {
    match &*memory.kind(ty) {
        Kind::Array { element, count } => Some((address, *element, *count)),
        Kind::Struct { name, fields, .. } => {
            if name.starts_with("ref$<slice2$<") || name.starts_with("ref_mut$<slice2$<") {
                let (data, data_ty) = member(memory, address, fields, &["data_ptr"])?;
                let (length, _) = member(memory, address, fields, &["length"])?;
                let Kind::Pointer { to, .. } = &*memory.kind(data_ty) else {
                    return None;
                };
                Some((read_u64(memory, data)?, *to, read_u64(memory, length)?))
            } else if name.starts_with("alloc::vec::Vec<") {
                let element_name = generic_arguments(name).into_iter().next()?;
                let element = Prim::named(&element_name)
                    .map(Ty::Prim)
                    .or_else(|| memory.type_named(ty, &element_name))?;
                let (buf, buf_ty) = member(memory, address, fields, &["buf"])?;
                let (len, _) = member(memory, address, fields, &["len"])?;
                Some((
                    first_pointer(memory, buf, buf_ty, 0)?,
                    element,
                    read_u64(memory, len)?,
                ))
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(super) fn generic_arguments(name: &str) -> Vec<String> {
    let Some(open) = name.find('<') else {
        return Vec::new();
    };
    let mut depth = 0;
    let mut arguments = Vec::new();
    let mut current = String::new();
    for c in name[open + 1..].chars() {
        match c {
            '<' => {
                depth += 1;
                current.push(c);
            }
            '>' if depth == 0 => break,
            '>' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => arguments.push(std::mem::take(&mut current).trim().to_owned()),
            c => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        arguments.push(current.trim().to_owned());
    }
    arguments
}

fn split_generic(name: &str) -> (&str, Option<Vec<String>>) {
    match name.find('<') {
        Some(open) => (&name[..open], Some(generic_arguments(name))),
        None => (name, None),
    }
}

pub(super) fn rust_type_name(name: &str) -> String {
    let name = name.trim();
    let (base, arguments) = split_generic(name);
    let Some(mut arguments) = arguments else {
        return match base {
            "str$" => "str".into(),
            other => Prim::named(other).map_or_else(|| other.to_owned(), Prim::rust_name),
        };
    };
    let mut rust: Vec<String> = arguments
        .iter()
        .map(|argument| rust_type_name(argument))
        .collect();
    match base {
        "ref$" => format!("&{}", rust.join(", ")),
        "ref_mut$" => format!("&mut {}", rust.join(", ")),
        "ptr_const$" => format!("*const {}", rust.join(", ")),
        "ptr_mut$" => format!("*mut {}", rust.join(", ")),
        "slice2$" => format!("[{}]", rust.join(", ")),
        "array$" if rust.len() == 2 => format!("[{}; {}]", rust[0], rust[1]),
        "tuple$" if rust.len() == 1 => format!("({},)", rust[0]),
        "tuple$" => format!("({})", rust.join(", ")),
        "enum2$" | "enum$" => rust.join(", "),
        "dyn$" => format!("dyn {}", rust.join(" + ")),
        _ => {
            if arguments
                .last()
                .is_some_and(|last| last == "alloc::alloc::Global")
            {
                arguments.pop();
                rust.pop();
            }
            if rust.is_empty() {
                base.to_owned()
            } else {
                format!("{base}<{}>", rust.join(", "))
            }
        }
    }
}

pub(super) fn type_name(memory: &dyn Memory, ty: Ty) -> String {
    match &*memory.kind(ty) {
        Kind::Prim(prim) => prim.rust_name(),
        Kind::Pointer {
            to,
            function: false,
        } => format!("&{}", type_name(memory, *to)),
        Kind::Pointer { function: true, .. } | Kind::Function => "fn".into(),
        Kind::Struct { name, .. } | Kind::Enum { name, .. } | Kind::Opaque(name) => {
            rust_type_name(name)
        }
        Kind::Array { element, count } => format!("[{}; {count}]", type_name(memory, *element)),
    }
}

fn short_name(name: &str) -> String {
    let rust = rust_type_name(name);
    let (base, _) = split_generic(&rust);
    let short = base.rsplit("::").next().unwrap_or(base);
    format!("{short}{}", &rust[base.len()..])
}

fn variant(memory: &dyn Memory, address: u64, fields: &[Field]) -> Option<(String, Ty)> {
    let variants: Vec<&Field> = fields
        .iter()
        .filter(|field| field.name.starts_with("variant") && field.offset.is_some())
        .collect();
    let tag = match field(fields, "tag") {
        Some(tag) => {
            let size = size_of(memory, tag.ty);
            let value = read_uint(memory, address + tag.offset?, size)?;
            Some((value, size))
        }
        None => None,
    };
    let mut fallback = None;
    let mut chosen = None;
    for candidate in variants {
        let Kind::Struct { fields: inner, .. } = &*memory.kind(candidate.ty) else {
            continue;
        };
        let constant = |name: &str| {
            inner
                .iter()
                .find(|field| field.name == name)
                .and_then(|field| field.constant)
        };
        let value = inner.iter().find(|field| field.name == "value")?;
        let (exact, begin, end) = (
            constant("DISCR_EXACT"),
            constant("DISCR_BEGIN"),
            constant("DISCR_END"),
        );
        let Some((tag, size)) = tag else {
            chosen = Some(value.ty);
            break;
        };
        let mask = if size >= 16 {
            u128::MAX
        } else {
            (1u128 << (size * 8)) - 1
        };
        let wrap = |constant: i128| (constant as u128) & mask;
        let matches = match (exact, begin, end) {
            (Some(exact), _, _) => wrap(exact) == tag,
            (None, Some(begin), Some(end)) => {
                let (begin, end) = (wrap(begin), wrap(end));
                if begin <= end {
                    (begin..=end).contains(&tag)
                } else {
                    tag >= begin || tag <= end
                }
            }
            _ => {
                fallback = Some(value.ty);
                false
            }
        };
        if matches {
            chosen = Some(value.ty);
            break;
        }
    }
    let ty = chosen.or(fallback)?;
    let name = match &*memory.kind(ty) {
        Kind::Struct { name, .. } => name.rsplit("::").next().unwrap_or(name).to_owned(),
        _ => return None,
    };
    Some((name, ty))
}

fn is_enum(name: &str) -> bool {
    name.starts_with("enum2$<") && name.ends_with('>')
}

pub(super) fn fields_of(memory: &dyn Memory, address: u64, ty: Ty) -> Option<Vec<(String, Value)>> {
    let kind = memory.kind(ty);
    let Kind::Struct { name, fields, .. } = &*kind else {
        return None;
    };
    if is_enum(name) {
        let (_, variant_ty) = variant(memory, address, fields)?;
        return fields_of(memory, address, variant_ty);
    }
    Some(
        fields
            .iter()
            .filter_map(|field| {
                Some((
                    field.name.clone(),
                    Value::Place {
                        address: address + field.offset?,
                        ty: field.ty,
                    },
                ))
            })
            .collect(),
    )
}

fn field_label(name: &str) -> &str {
    name.strip_prefix("__")
        .filter(|rest| rest.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or(name)
}

fn show_scalar(value: &Value) -> String {
    match value {
        Value::Int(value) => value.to_string(),
        Value::Float(value) => format!("{value:?}"),
        Value::Bool(value) => value.to_string(),
        Value::Char(value) => format!("{value:?}"),
        Value::Text(text) => format!("{text:?}"),
        Value::Place { address, .. } => format!("{address:#x}"),
    }
}

pub(super) fn display(memory: &dyn Memory, value: &Value) -> String {
    let mut out = String::new();
    show(memory, value, 0, &mut out);
    out
}

fn show(memory: &dyn Memory, value: &Value, depth: usize, out: &mut String) {
    let Value::Place { address, ty } = *value else {
        out.push_str(&show_scalar(value));
        return;
    };
    let unreadable = |out: &mut String| {
        let _ = write!(out, "<unreadable at {address:#x}>");
    };
    let kind = memory.kind(ty);
    match &*kind {
        Kind::Prim(Prim::Float(4)) => match read_uint(memory, address, 4) {
            Some(bits) => {
                let _ = write!(out, "{:?}", f32::from_bits(bits as u32));
            }
            None => unreadable(out),
        },
        Kind::Prim(_) | Kind::Pointer { .. } => match load(memory, value) {
            Ok(Value::Int(pointer)) if matches!(&*kind, Kind::Pointer { .. }) => {
                show_pointer(memory, pointer as u64, &kind, depth, out);
            }
            Ok(loaded) => out.push_str(&show_scalar(&loaded)),
            Err(_) => unreadable(out),
        },
        Kind::Enum { name, prim, values } => match read_uint(memory, address, prim.size()) {
            Some(bits) => {
                let Value::Int(number) = prim_value(*prim, bits) else {
                    unreachable!()
                };
                match values.iter().find(|(_, value)| *value == number) {
                    Some((variant, _)) => out.push_str(variant),
                    None => {
                        let _ = write!(out, "{}({number})", short_name(name));
                    }
                }
            }
            None => unreadable(out),
        },
        Kind::Array { .. } => show_list(memory, address, ty, depth, out),
        Kind::Struct { name, fields, .. } => {
            if let Some(text) = text(memory, address, name, fields) {
                let _ = write!(out, "{text:?}");
            } else if elements(memory, address, ty).is_some() {
                show_list(memory, address, ty, depth, out);
            } else if is_enum(name) {
                match variant(memory, address, fields) {
                    Some((variant, variant_ty)) => {
                        show_fields(memory, address, variant_ty, &variant, depth, out);
                    }
                    None => unreadable(out),
                }
            } else if name.starts_with("tuple$<") {
                show_fields(memory, address, ty, "", depth, out);
            } else {
                show_fields(memory, address, ty, &short_name(name), depth, out);
            }
        }
        Kind::Function => out.push_str(
            &memory
                .symbol(address)
                .unwrap_or_else(|| format!("{address:#x}")),
        ),
        Kind::Opaque(name) => {
            let _ = write!(out, "{} @ {address:#x}", rust_type_name(name));
        }
    }
}

fn show_pointer(memory: &dyn Memory, pointer: u64, kind: &Kind, depth: usize, out: &mut String) {
    let Kind::Pointer { to, function } = kind else {
        return;
    };
    if pointer == 0 {
        out.push_str("null");
        return;
    }
    if *function {
        let _ = write!(out, "{pointer:#x}");
        if let Some(name) = memory.symbol(pointer) {
            let _ = write!(out, " <{name}>");
        }
        return;
    }
    let shows = depth < MOST_DEPTH
        && !matches!(
            &*memory.kind(*to),
            Kind::Prim(Prim::Unit) | Kind::Opaque(_) | Kind::Function
        )
        && memory.read(pointer, 1).is_some();
    if shows {
        out.push('&');
        show(
            memory,
            &Value::Place {
                address: pointer,
                ty: *to,
            },
            depth + 1,
            out,
        );
    } else {
        let _ = write!(out, "{pointer:#x}");
    }
}

fn show_list(memory: &dyn Memory, address: u64, ty: Ty, depth: usize, out: &mut String) {
    let Some((start, element, count)) = elements(memory, address, ty) else {
        return;
    };
    if depth >= MOST_DEPTH {
        let _ = write!(out, "[…; {count}]");
        return;
    }
    let stride = size_of(memory, element);
    out.push('[');
    for index in 0..count.min(MOST_ITEMS as u64) {
        if index > 0 {
            out.push_str(", ");
        }
        show(
            memory,
            &Value::Place {
                address: start + index * stride,
                ty: element,
            },
            depth + 1,
            out,
        );
    }
    if count > MOST_ITEMS as u64 {
        let _ = write!(out, ", … {} more", count - MOST_ITEMS as u64);
    }
    out.push(']');
}

fn show_fields(
    memory: &dyn Memory,
    address: u64,
    ty: Ty,
    name: &str,
    depth: usize,
    out: &mut String,
) {
    let kind = memory.kind(ty);
    let Kind::Struct { fields, .. } = &*kind else {
        return;
    };
    let members: Vec<&Field> = fields
        .iter()
        .filter(|field| field.offset.is_some() && size_of(memory, field.ty) > 0)
        .collect();
    out.push_str(name);
    let tuple = members
        .iter()
        .all(|field| field_label(&field.name) != field.name);
    if members.is_empty() {
        if name.is_empty() {
            out.push_str("()");
        }
        return;
    }
    if depth >= MOST_DEPTH {
        out.push_str(if tuple { "(…)" } else { " { … }" });
        return;
    }
    out.push_str(if tuple { "(" } else { " { " });
    for (index, field) in members.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        if !tuple {
            let _ = write!(out, "{}: ", field.name);
        }
        let place = Value::Place {
            address: address + field.offset.unwrap_or(0),
            ty: field.ty,
        };
        show(memory, &place, depth + 1, out);
    }
    if tuple && members.len() == 1 && name.is_empty() {
        out.push(',');
    }
    out.push_str(if tuple { ")" } else { " }" });
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use super::*;

    #[derive(Default)]
    pub struct FakeMemory {
        pub kinds: HashMap<u32, Kind>,
        pub bytes: RefCell<HashMap<u64, u8>>,
    }

    impl FakeMemory {
        pub fn ty(&mut self, id: u32, kind: Kind) -> Ty {
            self.kinds.insert(id, kind);
            Ty::Pdb { module: 1, id }
        }

        pub fn write(&self, address: u64, bytes: &[u8]) {
            let mut memory = self.bytes.borrow_mut();
            for (offset, byte) in bytes.iter().enumerate() {
                memory.insert(address + offset as u64, *byte);
            }
        }
    }

    impl Memory for FakeMemory {
        fn read(&self, address: u64, length: usize) -> Option<Vec<u8>> {
            let memory = self.bytes.borrow();
            (0..length as u64)
                .map(|offset| memory.get(&(address + offset)).copied())
                .collect()
        }

        fn kind(&self, ty: Ty) -> Rc<Kind> {
            Rc::new(match ty {
                Ty::Prim(prim) => Kind::Prim(prim),
                Ty::Pdb { id, .. } => self
                    .kinds
                    .get(&id)
                    .cloned()
                    .unwrap_or(Kind::Opaque("?".into())),
            })
        }

        fn type_named(&self, _near: Ty, name: &str) -> Option<Ty> {
            self.kinds.iter().find_map(|(id, kind)| match kind {
                Kind::Struct { name: found, .. } if found == name => {
                    Some(Ty::Pdb { module: 1, id: *id })
                }
                _ => None,
            })
        }

        fn symbol(&self, _address: u64) -> Option<String> {
            None
        }
    }

    fn member(name: &str, offset: u64, ty: Ty) -> Field {
        Field {
            name: name.into(),
            offset: Some(offset),
            ty,
            constant: None,
        }
    }

    fn constant(name: &str, value: i128) -> Field {
        Field {
            name: name.into(),
            offset: None,
            ty: Ty::Prim(Prim::Uint(8)),
            constant: Some(value),
        }
    }

    const U8: Ty = Ty::Prim(Prim::Uint(1));
    const U32: Ty = Ty::Prim(Prim::Uint(4));
    const U64: Ty = Ty::Prim(Prim::Uint(8));

    pub fn string_type(memory: &mut FakeMemory) -> Ty {
        let pointer = memory.ty(
            10,
            Kind::Pointer {
                to: U8,
                function: false,
            },
        );
        let non_null = memory.ty(
            11,
            Kind::Struct {
                name: "core::ptr::non_null::NonNull<u8>".into(),
                size: 8,
                fields: vec![member("pointer", 0, pointer)],
            },
        );
        let inner = memory.ty(
            12,
            Kind::Struct {
                name: "alloc::raw_vec::RawVecInner<alloc::alloc::Global>".into(),
                size: 16,
                fields: vec![member("ptr", 8, non_null), member("cap", 0, U64)],
            },
        );
        let raw = memory.ty(
            13,
            Kind::Struct {
                name: "alloc::raw_vec::RawVec<u8,alloc::alloc::Global>".into(),
                size: 16,
                fields: vec![member("inner", 0, inner)],
            },
        );
        let vec = memory.ty(
            14,
            Kind::Struct {
                name: "alloc::vec::Vec<u8,alloc::alloc::Global>".into(),
                size: 24,
                fields: vec![member("buf", 0, raw), member("len", 16, U64)],
            },
        );
        memory.ty(
            15,
            Kind::Struct {
                name: "alloc::string::String".into(),
                size: 24,
                fields: vec![member("vec", 0, vec)],
            },
        )
    }

    #[test]
    fn string_shows_text() {
        let mut memory = FakeMemory::default();
        let string = string_type(&mut memory);
        memory.write(0x100, &3u64.to_le_bytes());
        memory.write(0x108, &0x200u64.to_le_bytes());
        memory.write(0x110, &3u64.to_le_bytes());
        memory.write(0x200, b"orb");
        let place = Value::Place {
            address: 0x100,
            ty: string,
        };
        assert_eq!(display(&memory, &place), "\"orb\"");
        assert_eq!(load(&memory, &place).unwrap(), Value::Text("orb".into()));
    }

    #[test]
    fn vec_shows_elements_by_generic_type() {
        let mut memory = FakeMemory::default();
        let pointer = memory.ty(
            20,
            Kind::Pointer {
                to: U8,
                function: false,
            },
        );
        let raw = memory.ty(
            21,
            Kind::Struct {
                name: "alloc::raw_vec::RawVec<u32,alloc::alloc::Global>".into(),
                size: 16,
                fields: vec![member("ptr", 8, pointer), member("cap", 0, U64)],
            },
        );
        let vec = memory.ty(
            22,
            Kind::Struct {
                name: "alloc::vec::Vec<u32,alloc::alloc::Global>".into(),
                size: 24,
                fields: vec![member("buf", 0, raw), member("len", 16, U64)],
            },
        );
        memory.write(0x100, &[0; 8]);
        memory.write(0x108, &0x300u64.to_le_bytes());
        memory.write(0x110, &3u64.to_le_bytes());
        for (index, value) in [7u32, 8, 9].iter().enumerate() {
            memory.write(0x300 + index as u64 * 4, &value.to_le_bytes());
        }
        assert_eq!(
            display(
                &memory,
                &Value::Place {
                    address: 0x100,
                    ty: vec
                }
            ),
            "[7, 8, 9]"
        );
        assert_eq!(type_name(&memory, vec), "alloc::vec::Vec<u32>");
    }

    #[test]
    fn enum_tag_selects_displayed_variant() {
        let mut memory = FakeMemory::default();
        let none = memory.ty(
            30,
            Kind::Struct {
                name: "enum2$<core::option::Option<u32> >::None".into(),
                size: 8,
                fields: vec![],
            },
        );
        let some = memory.ty(
            31,
            Kind::Struct {
                name: "enum2$<core::option::Option<u32> >::Some".into(),
                size: 8,
                fields: vec![member("__0", 4, U32)],
            },
        );
        let variant0 = memory.ty(
            32,
            Kind::Struct {
                name: "Variant0".into(),
                size: 8,
                fields: vec![member("value", 0, none), constant("DISCR_EXACT", 0)],
            },
        );
        let variant1 = memory.ty(
            33,
            Kind::Struct {
                name: "Variant1".into(),
                size: 8,
                fields: vec![member("value", 0, some), constant("DISCR_EXACT", 1)],
            },
        );
        let option = memory.ty(
            34,
            Kind::Struct {
                name: "enum2$<core::option::Option<u32> >".into(),
                size: 8,
                fields: vec![
                    member("variant0", 0, variant0),
                    member("variant1", 0, variant1),
                    member("tag", 0, U32),
                ],
            },
        );
        memory.write(0x100, &1u32.to_le_bytes());
        memory.write(0x104, &5u32.to_le_bytes());
        memory.write(0x200, &0u32.to_le_bytes());
        memory.write(0x204, &5u32.to_le_bytes());
        assert_eq!(
            display(
                &memory,
                &Value::Place {
                    address: 0x100,
                    ty: option
                }
            ),
            "Some(5)"
        );
        assert_eq!(
            display(
                &memory,
                &Value::Place {
                    address: 0x200,
                    ty: option
                }
            ),
            "None"
        );
        assert_eq!(type_name(&memory, option), "core::option::Option<u32>");
        let fields = fields_of(&memory, 0x100, option).expect("the variant's fields");
        let fields: Vec<(String, String)> = fields
            .iter()
            .map(|(name, value)| (name.clone(), display(&memory, value)))
            .collect();
        assert_eq!(fields, [("__0".to_owned(), "5".to_owned())]);
    }

    #[test]
    fn niche_enum_matches_discriminant_range() {
        let mut memory = FakeMemory::default();
        let target = memory.ty(40, Kind::Prim(Prim::Uint(2)));
        let pointer = memory.ty(
            41,
            Kind::Pointer {
                to: target,
                function: false,
            },
        );
        let none = memory.ty(
            42,
            Kind::Struct {
                name: "enum2$<Option<ref$<u16> > >::None".into(),
                size: 8,
                fields: vec![],
            },
        );
        let some = memory.ty(
            43,
            Kind::Struct {
                name: "enum2$<Option<ref$<u16> > >::Some".into(),
                size: 8,
                fields: vec![member("__0", 0, pointer)],
            },
        );
        let variant0 = memory.ty(
            44,
            Kind::Struct {
                name: "Variant0".into(),
                size: 8,
                fields: vec![member("value", 0, none), constant("DISCR_EXACT", 0)],
            },
        );
        let variant1 = memory.ty(
            45,
            Kind::Struct {
                name: "Variant1".into(),
                size: 8,
                fields: vec![
                    member("value", 0, some),
                    constant("DISCR_BEGIN", 1),
                    constant("DISCR_END", -1),
                ],
            },
        );
        let option = memory.ty(
            46,
            Kind::Struct {
                name: "enum2$<Option<ref$<u16> > >".into(),
                size: 8,
                fields: vec![
                    member("variant0", 0, variant0),
                    member("variant1", 0, variant1),
                    member("tag", 0, U64),
                ],
            },
        );
        memory.write(0x100, &0x400u64.to_le_bytes());
        memory.write(0x400, &9u16.to_le_bytes());
        memory.write(0x200, &0u64.to_le_bytes());
        assert_eq!(
            display(
                &memory,
                &Value::Place {
                    address: 0x100,
                    ty: option
                }
            ),
            "Some(&9)"
        );
        assert_eq!(
            display(
                &memory,
                &Value::Place {
                    address: 0x200,
                    ty: option
                }
            ),
            "None"
        );
    }

    #[test]
    fn structs_and_tuples_show_fields() {
        let mut memory = FakeMemory::default();
        let float = Ty::Prim(Prim::Float(8));
        let point = memory.ty(
            50,
            Kind::Struct {
                name: "game::Point".into(),
                size: 16,
                fields: vec![
                    member("x", 8, Ty::Prim(Prim::Int(4))),
                    member("y", 0, float),
                ],
            },
        );
        let pair = memory.ty(
            51,
            Kind::Struct {
                name: "tuple$<u8,bool>".into(),
                size: 2,
                fields: vec![member("__0", 0, U8), member("__1", 1, Ty::Prim(Prim::Bool))],
            },
        );
        memory.write(0x100, &2.5f64.to_le_bytes());
        memory.write(0x108, &(-4i32).to_le_bytes());
        memory.write(0x200, &[7, 1]);
        assert_eq!(
            display(
                &memory,
                &Value::Place {
                    address: 0x100,
                    ty: point
                }
            ),
            "Point { x: -4, y: 2.5 }"
        );
        assert_eq!(
            display(
                &memory,
                &Value::Place {
                    address: 0x200,
                    ty: pair
                }
            ),
            "(7, true)"
        );
        assert_eq!(type_name(&memory, pair), "(u8, bool)");
    }

    #[test]
    fn pdb_type_names_read_as_rust() {
        assert_eq!(rust_type_name("ref$<str$>"), "&str");
        assert_eq!(rust_type_name("ref_mut$<slice2$<i32> >"), "&mut [i32]");
        assert_eq!(rust_type_name("tuple$<>"), "()");
        assert_eq!(rust_type_name("tuple$<u8,char,bool>"), "(u8, char, bool)");
        assert_eq!(
            rust_type_name("enum2$<core::result::Result<u32,alloc::string::String> >"),
            "core::result::Result<u32, alloc::string::String>"
        );
        assert_eq!(rust_type_name("array$<u8,4>"), "[u8; 4]");
        assert_eq!(generic_arguments("a::B<c::D<e,f>,g>"), ["c::D<e,f>", "g"]);
    }
}
