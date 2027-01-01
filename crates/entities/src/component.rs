use std::any::TypeId;
use std::fmt;
use std::marker::PhantomData;

use glam::{Mat4, Quat, Vec2, Vec3};
use rustc_hash::FxHashMap;

use crate::Entity;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(pub u32);

impl ComponentId {
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldKind {
    F32,
    I32,
    U32,
    Bool,
    Enum,
    Vec2,
    Vec3,
    Quat,
    Color,
    Entity,
    U16,
    U8,
    Raw { size: u16, align: u16 },
}

impl FieldKind {
    pub const fn size(self) -> usize {
        match self {
            FieldKind::F32 | FieldKind::I32 | FieldKind::U32 | FieldKind::Enum => 4,
            FieldKind::Bool | FieldKind::U8 => 1,
            FieldKind::U16 => 2,
            FieldKind::Vec2 | FieldKind::Entity => 8,
            FieldKind::Vec3 | FieldKind::Color => 12,
            FieldKind::Quat => std::mem::size_of::<Quat>(),
            FieldKind::Raw { size, .. } => size as usize,
        }
    }

    pub const fn align(self) -> usize {
        match self {
            FieldKind::F32 | FieldKind::I32 | FieldKind::U32 | FieldKind::Enum => 4,
            FieldKind::Bool | FieldKind::U8 => 1,
            FieldKind::U16 => 2,
            FieldKind::Vec2 | FieldKind::Entity | FieldKind::Vec3 | FieldKind::Color => 4,
            FieldKind::Quat => std::mem::align_of::<Quat>(),
            FieldKind::Raw { align, .. } => align as usize,
        }
    }

    pub const fn for_scripts(self) -> bool {
        !matches!(self, FieldKind::Raw { .. } | FieldKind::U16 | FieldKind::U8)
    }

    pub const fn name(self) -> &'static str {
        match self {
            FieldKind::F32 => "f32",
            FieldKind::I32 => "i32",
            FieldKind::U32 => "u32",
            FieldKind::Bool => "bool",
            FieldKind::Enum => "enum",
            FieldKind::Vec2 => "Vector2",
            FieldKind::Vec3 => "Vector3",
            FieldKind::Quat => "Quaternion",
            FieldKind::Color => "Color",
            FieldKind::Entity => "Entity",
            FieldKind::U16 => "u16",
            FieldKind::U8 => "u8",
            FieldKind::Raw { .. } => "raw",
        }
    }

    pub(crate) const fn code(self) -> u8 {
        match self {
            FieldKind::F32 => 1,
            FieldKind::I32 => 2,
            FieldKind::U32 => 3,
            FieldKind::Bool => 4,
            FieldKind::Enum => 5,
            FieldKind::Vec2 => 6,
            FieldKind::Vec3 => 7,
            FieldKind::Quat => 8,
            FieldKind::Color => 9,
            FieldKind::Entity => 10,
            FieldKind::U16 => 11,
            FieldKind::U8 => 12,
            FieldKind::Raw { .. } => 13,
        }
    }

    pub(crate) fn from_code(code: u8, size: u16, align: u16) -> Option<FieldKind> {
        Some(match code {
            1 => FieldKind::F32,
            2 => FieldKind::I32,
            3 => FieldKind::U32,
            4 => FieldKind::Bool,
            5 => FieldKind::Enum,
            6 => FieldKind::Vec2,
            7 => FieldKind::Vec3,
            8 => FieldKind::Quat,
            9 => FieldKind::Color,
            10 => FieldKind::Entity,
            11 => FieldKind::U16,
            12 => FieldKind::U8,
            13 => FieldKind::Raw { size, align },
            _ => return None,
        })
    }
}

/// A Rust type a field can hold.
///
/// # Safety
///
/// The type is plain data: `Copy`, no references, no padding that matters,
/// and its size and alignment are `KIND.size()` and `KIND.align()`. Every
/// bit pattern the world stores for it was written as a value of the type.
pub unsafe trait FieldType: Copy + Send + Sync + 'static {
    const KIND: FieldKind;
}

macro_rules! field_types {
    ($($ty:ty => $kind:expr),* $(,)?) => {
        $(
            // SAFETY: plain data whose size and alignment `FieldKind` states.
            unsafe impl FieldType for $ty {
                const KIND: FieldKind = $kind;
            }
        )*
    };
}

field_types! {
    f32 => FieldKind::F32,
    i32 => FieldKind::I32,
    u32 => FieldKind::U32,
    bool => FieldKind::Bool,
    u16 => FieldKind::U16,
    u8 => FieldKind::U8,
    Vec2 => FieldKind::Vec2,
    Vec3 => FieldKind::Vec3,
    Quat => FieldKind::Quat,
    Entity => FieldKind::Entity,
    Color => FieldKind::Color,
    EnumValue => FieldKind::Enum,
    Mat4 => FieldKind::Raw { size: 64, align: std::mem::align_of::<Mat4>() as u16 },
    [f32; 4] => FieldKind::Raw { size: 16, align: 4 },
}

const _: () = {
    assert!(std::mem::size_of::<Quat>() == FieldKind::Quat.size());
    assert!(std::mem::size_of::<Vec3>() == 12 && std::mem::align_of::<Vec3>() == 4);
    assert!(std::mem::size_of::<Entity>() == 8 && std::mem::align_of::<Entity>() == 4);
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Color {
    pub const WHITE: Color = Color::new(1.0, 1.0, 1.0);

    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Color { r, g, b }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct EnumValue(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub struct FieldInfo {
    pub name: String,
    pub kind: FieldKind,
    pub offset: usize,
    pub variants: Vec<String>,
}

impl FieldInfo {
    pub fn new(name: &str, kind: FieldKind, offset: usize) -> Self {
        FieldInfo {
            name: name.to_owned(),
            kind,
            offset,
            variants: Vec::new(),
        }
    }

    pub fn with_variants(mut self, variants: &[&str]) -> Self {
        self.variants = variants.iter().map(|v| (*v).to_owned()).collect();
        self
    }
}

#[derive(Clone, Debug)]
pub struct ComponentInfo {
    pub id: ComponentId,
    pub name: String,
    pub fields: Vec<FieldInfo>,
    pub size: usize,
    pub align: usize,
    pub type_id: Option<TypeId>,
    pub schema_hash: u64,
}

impl ComponentInfo {
    pub fn is_tag(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }

    pub fn field_index_of_key(&self, rust: &str) -> Option<usize> {
        self.fields.iter().position(|f| names_field(&f.name, rust))
    }
}

fn names_field(name: &str, rust: &str) -> bool {
    let mut expected = name.chars();
    let mut upper = true;
    for c in rust.chars() {
        if c == '_' {
            upper = true;
            continue;
        }
        let mut want = if upper {
            c.to_uppercase().next()
        } else {
            Some(c)
        };
        upper = false;
        if expected.next() != want.take() {
            return false;
        }
    }
    expected.next().is_none()
}

pub fn field_name(rust: &str) -> String {
    let mut name = String::with_capacity(rust.len());
    let mut upper = true;
    for c in rust.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            name.extend(c.to_uppercase());
            upper = false;
        } else {
            name.push(c);
        }
    }
    name
}

pub trait Component: Copy + Send + Sync + 'static {
    const NAME: &'static str;

    fn fields() -> Vec<FieldInfo>;

    /// Writes the value into row `row` of its columns: field `i`'s column
    /// starts at `base + offsets[i]`.
    ///
    /// # Safety
    ///
    /// `offsets` holds one offset per field, in field order, each to a column
    /// of that field's type with room for `row`.
    unsafe fn write_columns(&self, base: *mut u8, offsets: &[u32], row: usize);

    /// # Safety
    ///
    /// As for `write_columns`, and the row was written.
    unsafe fn read_columns(base: *const u8, offsets: &[u32], row: usize) -> Self;
}

pub struct FieldKey<C, T> {
    pub name: &'static str,
    _marker: PhantomData<fn() -> (C, T)>,
}

impl<C, T> FieldKey<C, T> {
    pub const fn new(name: &'static str) -> Self {
        FieldKey {
            name,
            _marker: PhantomData,
        }
    }
}

impl<C, T> Clone for FieldKey<C, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<C, T> Copy for FieldKey<C, T> {}

pub struct Field<T> {
    pub component: ComponentId,
    pub index: u16,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Field<T> {
    pub(crate) const fn new(component: ComponentId, index: u16) -> Self {
        Field {
            component,
            index,
            _marker: PhantomData,
        }
    }
}

impl<T> Clone for Field<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Field<T> {}

impl<T> fmt::Debug for Field<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Field({}.{})", self.component.0, self.index)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SchemaError {
    DuplicateName(String),
    DuplicateField {
        component: String,
        field: String,
    },
    NotForScripts {
        component: String,
        field: String,
        kind: &'static str,
    },
    TooManyFields {
        component: String,
    },
    UnknownComponent(String),
    UnknownField {
        component: String,
        field: String,
    },
    WrongFieldType {
        component: String,
        field: String,
        expected: &'static str,
        found: &'static str,
    },
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SchemaError::DuplicateName(name) => {
                write!(f, "a component named {name} already exists")
            }
            SchemaError::DuplicateField { component, field } => {
                write!(f, "{component} has two fields named {field}")
            }
            SchemaError::NotForScripts {
                component,
                field,
                kind,
            } => write!(
                f,
                "{component}.{field} is a {kind}: entity components take only f32, i32, u32, bool, enum, \
                 Vector2, Vector3, Quaternion, Color and Entity fields"
            ),
            SchemaError::TooManyFields { component } => {
                write!(
                    f,
                    "{component} has more fields than an entity component may"
                )
            }
            SchemaError::UnknownComponent(name) => write!(f, "no entity component is named {name}"),
            SchemaError::UnknownField { component, field } => {
                write!(f, "{component} has no field {field}")
            }
            SchemaError::WrongFieldType {
                component,
                field,
                expected,
                found,
            } => write!(f, "{component}.{field} is a {found}, not a {expected}"),
        }
    }
}

impl std::error::Error for SchemaError {}

pub const MAX_FIELDS: usize = 32;

#[derive(Default)]
pub struct Registry {
    infos: Vec<ComponentInfo>,
    by_type: FxHashMap<TypeId, ComponentId>,
    by_name: FxHashMap<String, ComponentId>,
}

impl Registry {
    pub fn len(&self) -> usize {
        self.infos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.infos.is_empty()
    }

    pub fn info(&self, id: ComponentId) -> &ComponentInfo {
        &self.infos[id.index()]
    }

    pub fn infos(&self) -> &[ComponentInfo] {
        &self.infos
    }

    pub fn id_of<C: Component>(&self) -> Option<ComponentId> {
        self.by_type.get(&TypeId::of::<C>()).copied()
    }

    pub fn by_name(&self, name: &str) -> Option<ComponentId> {
        self.by_name.get(name).copied()
    }

    /// Registers `C`, or returns its id if it is registered already.
    ///
    /// # Panics
    ///
    /// If another component has `C`'s name, or `C` has too many fields.
    pub fn register<C: Component>(&mut self) -> ComponentId {
        if let Some(id) = self.id_of::<C>() {
            return id;
        }
        let fields = C::fields();
        let id = self
            .insert(
                C::NAME,
                fields,
                std::mem::size_of::<C>(),
                std::mem::align_of::<C>(),
                Some(TypeId::of::<C>()),
            )
            .unwrap_or_else(|error| panic!("{error}"));
        self.by_type.insert(TypeId::of::<C>(), id);
        id
    }

    pub fn register_dynamic(
        &mut self,
        name: &str,
        fields: &[(String, FieldKind, Vec<String>)],
    ) -> Result<ComponentId, SchemaError> {
        let mut offset = 0usize;
        let mut align = 1usize;
        let mut infos = Vec::with_capacity(fields.len());
        for (field, kind, variants) in fields {
            if !kind.for_scripts() {
                return Err(SchemaError::NotForScripts {
                    component: name.to_owned(),
                    field: field.clone(),
                    kind: kind.name(),
                });
            }
            offset = offset.next_multiple_of(kind.align());
            align = align.max(kind.align());
            let mut info = FieldInfo::new(field, *kind, offset);
            info.variants = variants.clone();
            infos.push(info);
            offset += kind.size();
        }
        let size = offset.next_multiple_of(align);
        self.insert(name, infos, size, align, None)
    }

    fn insert(
        &mut self,
        name: &str,
        fields: Vec<FieldInfo>,
        size: usize,
        align: usize,
        type_id: Option<TypeId>,
    ) -> Result<ComponentId, SchemaError> {
        if self.by_name.contains_key(name) {
            return Err(SchemaError::DuplicateName(name.to_owned()));
        }
        if fields.len() > MAX_FIELDS {
            return Err(SchemaError::TooManyFields {
                component: name.to_owned(),
            });
        }
        for (i, field) in fields.iter().enumerate() {
            if fields[..i].iter().any(|f| f.name == field.name) {
                return Err(SchemaError::DuplicateField {
                    component: name.to_owned(),
                    field: field.name.clone(),
                });
            }
        }
        let id = ComponentId(u32::try_from(self.infos.len()).expect("fewer than 2^32 components"));
        let schema_hash = schema_hash(name, &fields);
        self.infos.push(ComponentInfo {
            id,
            name: name.to_owned(),
            fields,
            size,
            align,
            type_id,
            schema_hash,
        });
        self.by_name.insert(name.to_owned(), id);
        Ok(id)
    }

    pub fn field<C: Component, T: FieldType>(&mut self, key: FieldKey<C, T>) -> Field<T> {
        let id = self.register::<C>();
        let info = self.info(id);
        let index = info
            .field_index_of_key(key.name)
            .unwrap_or_else(|| panic!("{} has no field {}", C::NAME, key.name));
        assert_eq!(
            info.fields[index].kind,
            T::KIND,
            "{}.{} changed type",
            C::NAME,
            key.name
        );
        Field::new(id, index as u16)
    }

    pub fn field_by_index<T: FieldType>(
        &self,
        component: ComponentId,
        index: usize,
    ) -> Result<Field<T>, SchemaError> {
        let info = self.info(component);
        let field = info
            .fields
            .get(index)
            .ok_or_else(|| SchemaError::UnknownField {
                component: info.name.clone(),
                field: index.to_string(),
            })?;
        if field.kind != T::KIND {
            return Err(SchemaError::WrongFieldType {
                component: info.name.clone(),
                field: field.name.clone(),
                expected: T::KIND.name(),
                found: field.kind.name(),
            });
        }
        Ok(Field::new(component, index as u16))
    }
}

pub(crate) fn schema_hash(name: &str, fields: &[FieldInfo]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(name.as_bytes());
    for field in fields {
        eat(&[0xff]);
        eat(field.name.as_bytes());
        eat(&[field.kind.code(), field.kind.size() as u8]);
        for variant in &field.variants {
            eat(&[0xfe]);
            eat(variant.as_bytes());
        }
    }
    hash
}

#[macro_export]
macro_rules! component {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $( $(#[$fmeta:meta])* $fvis:vis $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        $vis struct $name {
            $( $(#[$fmeta])* $fvis $field: $ty ),*
        }

        impl $crate::Component for $name {
            const NAME: &'static str = stringify!($name);

            fn fields() -> ::std::vec::Vec<$crate::FieldInfo> {
                ::std::vec![$(
                    $crate::FieldInfo::new(
                        &$crate::field_name(stringify!($field)),
                        <$ty as $crate::FieldType>::KIND,
                        ::core::mem::offset_of!($name, $field),
                    )
                ),*]
            }

            #[inline(always)]
            #[allow(unused_assignments, unused_mut, unused_variables)]
            unsafe fn write_columns(&self, base: *mut u8, offsets: &[u32], row: usize) {
                let mut column = 0usize;
                $(
                    // SAFETY: the caller passes one column per field, in order.
                    unsafe {
                        (base.add(*offsets.get_unchecked(column) as usize) as *mut $ty).add(row).write(self.$field)
                    };
                    column += 1;
                )*
            }

            #[inline(always)]
            #[allow(unused_assignments, unused_mut, unused_variables)]
            unsafe fn read_columns(base: *const u8, offsets: &[u32], row: usize) -> Self {
                let mut column = 0usize;
                $(
                    // SAFETY: as for `write_columns`.
                    let $field = unsafe {
                        (base.add(*offsets.get_unchecked(column) as usize) as *const $ty).add(row).read()
                    };
                    column += 1;
                )*
                $name { $($field),* }
            }
        }

        #[allow(non_upper_case_globals, dead_code)]
        impl $name {
            $(
                pub const $field: $crate::FieldKey<$name, $ty> = $crate::FieldKey::new(stringify!($field));
            )*
        }
    };
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident;
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        $vis struct $name;

        impl $crate::Component for $name {
            const NAME: &'static str = stringify!($name);

            fn fields() -> ::std::vec::Vec<$crate::FieldInfo> {
                ::std::vec::Vec::new()
            }

            #[inline(always)]
            unsafe fn write_columns(&self, _: *mut u8, _: &[u32], _: usize) {}

            #[inline(always)]
            unsafe fn read_columns(_: *const u8, _: &[u32], _: usize) -> Self {
                $name
            }
        }
    };
}
