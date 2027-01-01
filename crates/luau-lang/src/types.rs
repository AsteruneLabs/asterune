use std::collections::BTreeMap;
use std::sync::Arc;

use crate::text::Span;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct TypeId(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Default)]
pub struct DocId(pub u32);

impl DocId {
    pub const BUILTIN: DocId = DocId(u32::MAX);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct Location {
    pub doc: DocId,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct ClassId(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct GenericId(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Any,
    Unknown,
    Never,
    Error,
    Nil,
    Boolean,
    Number,
    String,
    Thread,
    Buffer,
    Integer,
    Vector,
    BooleanLiteral(bool),
    StringLiteral(String),
    Function(Arc<FunctionType>),
    Table(Arc<TableType>),
    Class(ClassId),
    Instance(NodeId),
    Union(Arc<[TypeId]>),
    Intersection(Arc<[TypeId]>),
    Generic(GenericId, String),
    Pending,
    Opaque(Arc<OpaqueType>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpaqueType {
    pub name: String,
    pub def: Location,
    pub underlying: TypeId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: Option<String>,
    pub ty: TypeId,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tail {
    Variadic(TypeId),
    Generic(GenericId, String),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Pack {
    pub head: Vec<TypeId>,
    pub tail: Option<Tail>,
}

impl Pack {
    pub fn one(ty: TypeId) -> Self {
        Self {
            head: vec![ty],
            tail: None,
        }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn many(head: Vec<TypeId>) -> Self {
        Self { head, tail: None }
    }

    pub fn at(&self, index: usize, store: &mut TypeStore) -> TypeId {
        if let Some(ty) = self.head.get(index) {
            return *ty;
        }
        let _ = store;
        match &self.tail {
            Some(Tail::Variadic(ty)) => *ty,
            Some(Tail::Generic(..)) => ANY,
            None => NIL,
        }
    }

    pub fn first(&self) -> TypeId {
        match (self.head.first(), &self.tail) {
            (Some(ty), _) => *ty,
            (None, Some(Tail::Variadic(ty))) => *ty,
            (None, Some(Tail::Generic(..))) => ANY,
            (None, None) => NIL,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Magic {
    Require,
    GetService,
    FindService,
    InstanceNew,
    IsA,
    FindFirstChild,
    WaitForChild,
    FindFirstChildOfClass,
    FindFirstChildWhichIsA,
    FindFirstAncestor,
    FindFirstAncestorOfClass,
    FindFirstAncestorWhichIsA,
    GetChildren,
    GetDescendants,
    Clone,
    SetMetatable,
    GetMetatable,
    Assert,
    Typeof,
    Type,
    Select,
    Pairs,
    IPairs,
    Next,
    Unpack,
    TableInsert,
    TableFreeze,
    TableClone,
    ComponentDefine,
    GetComponent,
    AddComponent,
    ComponentSpec,
    ObjectNew,
    ObjectRecipe,
}

impl Magic {
    pub fn from_name(name: &str) -> Option<Self> {
        use Magic::*;
        Some(match name {
            "require" => Require,
            "GetService" => GetService,
            "FindService" => FindService,
            "InstanceNew" => InstanceNew,
            "IsA" => IsA,
            "FindFirstChild" => FindFirstChild,
            "WaitForChild" => WaitForChild,
            "FindFirstChildOfClass" => FindFirstChildOfClass,
            "FindFirstChildWhichIsA" => FindFirstChildWhichIsA,
            "FindFirstAncestor" => FindFirstAncestor,
            "FindFirstAncestorOfClass" => FindFirstAncestorOfClass,
            "FindFirstAncestorWhichIsA" => FindFirstAncestorWhichIsA,
            "GetChildren" => GetChildren,
            "GetDescendants" => GetDescendants,
            "Clone" => Clone,
            "setmetatable" => SetMetatable,
            "getmetatable" => GetMetatable,
            "assert" => Assert,
            "typeof" => Typeof,
            "type" => Type,
            "select" => Select,
            "pairs" => Pairs,
            "ipairs" => IPairs,
            "next" => Next,
            "unpack" => Unpack,
            "TableInsert" => TableInsert,
            "TableFreeze" => TableFreeze,
            "TableClone" => TableClone,
            "ComponentDefine" => ComponentDefine,
            "GetComponent" => GetComponent,
            "AddComponent" => AddComponent,
            "ComponentSpec" => ComponentSpec,
            "ObjectNew" => ObjectNew,
            "ObjectRecipe" => ObjectRecipe,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct BodyRef(pub u32);

#[derive(Clone, Debug, PartialEq, Default)]
pub struct FunctionType {
    pub generics: Vec<(GenericId, String)>,
    pub generic_packs: Vec<(GenericId, String)>,
    pub params: Vec<Param>,
    pub vararg: Option<TypeId>,
    pub vararg_pack: Option<(GenericId, String)>,
    pub returns: Pack,
    pub method: bool,
    pub body: Option<BodyRef>,
    pub magic: Option<Magic>,
    pub def: Option<Location>,
    pub doc: Option<Arc<str>>,
    pub annotated_returns: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub ty: TypeId,
    pub def: Option<Location>,
    pub read_only: bool,
    pub deprecated: bool,
    pub doc: Option<Arc<str>>,
}

impl Prop {
    pub fn new(ty: TypeId, def: Option<Location>) -> Self {
        Self {
            ty,
            def,
            read_only: false,
            deprecated: false,
            doc: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TableType {
    pub props: BTreeMap<String, Prop>,
    pub indexer: Option<(TypeId, TypeId)>,
    pub metatable: Option<TypeId>,
    pub def: Option<Location>,
    pub unsealed: bool,
    pub instance: Option<TypeId>,
    pub frozen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassKind {
    Instance,
    DataType,
    EnumType,
    EnumItem,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemberKind {
    Property,
    Method,
    Event,
    Callback,
    Function,
    Constant,
}

impl MemberKind {
    pub fn name(self) -> &'static str {
        match self {
            MemberKind::Property => "property",
            MemberKind::Method => "method",
            MemberKind::Event => "event",
            MemberKind::Callback => "callback",
            MemberKind::Function => "function",
            MemberKind::Constant => "constant",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub ty: TypeId,
    pub kind: MemberKind,
    pub read_only: bool,
    pub deprecated: bool,
    pub security: Option<String>,
    pub thread_safety: Option<String>,
    pub category: Option<String>,
    pub default: Option<String>,
    pub doc: Option<Arc<str>>,
    pub def: Option<Location>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassDef {
    pub name: String,
    pub superclass: Option<ClassId>,
    pub members: BTreeMap<String, Member>,
    pub indexer: Option<(TypeId, TypeId)>,
    pub kind: ClassKind,
    pub creatable: bool,
    pub service: bool,
    pub doc: Option<Arc<str>>,
    pub def: Option<Location>,
    pub enum_name: Option<String>,
}

#[derive(Debug, Default)]
pub struct BaseTypes {
    pub types: Vec<Type>,
    pub names: BTreeMap<u32, String>,
}

#[derive(Clone, Debug)]
pub struct TypeStore {
    base: Arc<BaseTypes>,
    local: Vec<Type>,
    local_names: BTreeMap<u32, String>,
}

pub const ANY: TypeId = TypeId(0);
pub const UNKNOWN: TypeId = TypeId(1);
pub const NEVER: TypeId = TypeId(2);
pub const ERROR: TypeId = TypeId(3);
pub const NIL: TypeId = TypeId(4);
pub const BOOLEAN: TypeId = TypeId(5);
pub const NUMBER: TypeId = TypeId(6);
pub const STRING: TypeId = TypeId(7);
pub const THREAD: TypeId = TypeId(8);
pub const BUFFER: TypeId = TypeId(9);
pub const VECTOR: TypeId = TypeId(10);
pub const TRUE: TypeId = TypeId(11);
pub const FALSE: TypeId = TypeId(12);
pub const INTEGER: TypeId = TypeId(13);

impl TypeStore {
    pub fn new() -> Self {
        let mut store = Self {
            base: Arc::new(BaseTypes::default()),
            local: Vec::new(),
            local_names: BTreeMap::new(),
        };
        for ty in [
            Type::Any,
            Type::Unknown,
            Type::Never,
            Type::Error,
            Type::Nil,
            Type::Boolean,
            Type::Number,
            Type::String,
            Type::Thread,
            Type::Buffer,
            Type::Vector,
            Type::BooleanLiteral(true),
            Type::BooleanLiteral(false),
            Type::Integer,
        ] {
            store.add(ty);
        }
        store
    }

    pub fn freeze(self) -> Arc<BaseTypes> {
        let mut types = self.base.types.clone();
        types.extend(self.local);
        let mut names = self.base.names.clone();
        names.extend(self.local_names);
        Arc::new(BaseTypes { types, names })
    }

    pub fn over(base: Arc<BaseTypes>) -> Self {
        Self {
            base,
            local: Vec::new(),
            local_names: BTreeMap::new(),
        }
    }

    pub(crate) fn over_with_capacity(base: Arc<BaseTypes>, capacity: usize) -> Self {
        Self {
            base,
            local: Vec::with_capacity(capacity),
            local_names: BTreeMap::new(),
        }
    }

    pub fn base(&self) -> &Arc<BaseTypes> {
        &self.base
    }

    #[inline]
    fn base_len(&self) -> u32 {
        self.base.types.len() as u32
    }

    #[inline]
    pub fn is_local(&self, id: TypeId) -> bool {
        id.0 >= self.base_len()
    }

    pub fn len(&self) -> usize {
        self.base.types.len() + self.local.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn get(&self, id: TypeId) -> &Type {
        let base = self.base_len();
        if id.0 < base {
            &self.base.types[id.0 as usize]
        } else {
            self.local
                .get((id.0 - base) as usize)
                .unwrap_or(&Type::Error)
        }
    }

    #[inline]
    pub fn get_mut(&mut self, id: TypeId) -> Option<&mut Type> {
        let base = self.base_len();
        if id.0 < base {
            return None;
        }
        self.local.get_mut((id.0 - base) as usize)
    }

    #[inline]
    pub fn add(&mut self, ty: Type) -> TypeId {
        let id = TypeId(self.base_len() + self.local.len() as u32);
        self.local.push(ty);
        id
    }

    pub fn set(&mut self, id: TypeId, ty: Type) {
        if let Some(slot) = self.get_mut(id) {
            *slot = ty;
        }
    }

    pub fn name_of(&self, id: TypeId) -> Option<&str> {
        self.local_names
            .get(&id.0)
            .or_else(|| self.base.names.get(&id.0))
            .map(String::as_str)
    }

    pub fn set_name(&mut self, id: TypeId, name: impl Into<String>) {
        let name = name.into();
        if self.name_of(id).is_none() {
            self.local_names.insert(id.0, name);
        }
    }

    pub fn string_literal(&mut self, text: &str) -> TypeId {
        self.add(Type::StringLiteral(text.to_owned()))
    }

    pub fn function(&mut self, function: FunctionType) -> TypeId {
        self.add(Type::Function(Arc::new(function)))
    }

    pub fn table(&mut self, table: TableType) -> TypeId {
        self.add(Type::Table(Arc::new(table)))
    }

    #[inline]
    pub fn table_ref(&self, id: TypeId) -> Option<&TableType> {
        match self.get(id) {
            Type::Table(table) => Some(table.as_ref()),
            _ => None,
        }
    }

    #[inline]
    pub fn table_arc(&self, id: TypeId) -> Option<Arc<TableType>> {
        match self.get(id) {
            Type::Table(table) => Some(Arc::clone(table)),
            _ => None,
        }
    }

    #[inline]
    pub fn table_mut(&mut self, id: TypeId) -> Option<&mut TableType> {
        match self.get_mut(id) {
            Some(Type::Table(table)) => Some(Arc::make_mut(table)),
            _ => None,
        }
    }

    #[inline]
    pub fn function_ref(&self, id: TypeId) -> Option<&FunctionType> {
        match self.get(id) {
            Type::Function(function) => Some(function.as_ref()),
            _ => None,
        }
    }

    #[inline]
    pub fn function_arc(&self, id: TypeId) -> Option<Arc<FunctionType>> {
        match self.get(id) {
            Type::Function(function) => Some(Arc::clone(function)),
            _ => None,
        }
    }

    #[inline]
    pub fn function_mut(&mut self, id: TypeId) -> Option<&mut FunctionType> {
        match self.get_mut(id) {
            Some(Type::Function(function)) => Some(Arc::make_mut(function)),
            _ => None,
        }
    }

    #[inline]
    pub fn make_optional(&mut self, ty: TypeId) -> TypeId {
        match self.get(ty) {
            Type::Any | Type::Unknown | Type::Error | Type::Nil => ty,
            Type::Never => NIL,
            Type::Union(_) => {
                if self.admits_nil(ty) {
                    ty
                } else {
                    self.union(vec![ty, NIL])
                }
            }
            _ => self.add(Type::Union(Arc::from([ty, NIL]))),
        }
    }

    #[inline]
    pub fn admits_nil(&self, ty: TypeId) -> bool {
        match self.get(ty) {
            Type::Any | Type::Unknown | Type::Error | Type::Nil => true,
            Type::Union(types) => types.iter().any(|inner| self.admits_nil(*inner)),
            _ => false,
        }
    }

    pub fn union(&mut self, types: Vec<TypeId>) -> TypeId {
        if types.is_empty() {
            return NEVER;
        }
        if types.len() == 1 {
            let only = types[0];
            match self.get(only) {
                Type::Error => return ANY,
                Type::Union(_) => {}
                _ => return only,
            }
        }
        let mut flat: Vec<TypeId> = Vec::with_capacity(types.len());
        for ty in types {
            self.flatten_into(ty, &mut flat, true);
        }
        if flat
            .iter()
            .any(|ty| matches!(self.get(*ty), Type::Any | Type::Error))
        {
            return ANY;
        }
        if flat.iter().any(|ty| matches!(self.get(*ty), Type::Unknown)) {
            return UNKNOWN;
        }
        flat.retain(|ty| !matches!(self.get(*ty), Type::Never));
        let mut has_true = false;
        let mut has_false = false;
        let mut has_bool = false;
        let mut has_string = false;
        for &ty in &flat {
            if ty == TRUE {
                has_true = true;
            } else if ty == FALSE {
                has_false = true;
            } else if ty == BOOLEAN {
                has_bool = true;
            } else if ty == STRING {
                has_string = true;
            }
        }
        if has_true && has_false {
            flat.retain(|ty| *ty != TRUE && *ty != FALSE);
            if !has_bool {
                flat.push(BOOLEAN);
            }
        } else if has_bool && (has_true || has_false) {
            flat.retain(|ty| *ty != TRUE && *ty != FALSE);
        }
        if has_string {
            flat.retain(|ty| !matches!(self.get(*ty), Type::StringLiteral(_)));
        }
        let mut unique_len = 0usize;
        for i in 0..flat.len() {
            let ty = flat[i];
            let dup = flat[..unique_len].iter().any(|&seen| self.same(seen, ty));
            if !dup {
                flat[unique_len] = ty;
                unique_len += 1;
            }
        }
        flat.truncate(unique_len);
        if flat.len() > 1 {
            flat.sort_by_key(|ty| *ty == NIL);
        }
        match flat.len() {
            0 => NEVER,
            1 => flat[0],
            _ => self.add(Type::Union(Arc::from(flat))),
        }
    }

    pub fn intersection(&mut self, types: Vec<TypeId>) -> TypeId {
        if types.is_empty() {
            return UNKNOWN;
        }
        if types.len() == 1 && !matches!(self.get(types[0]), Type::Intersection(_)) {
            return types[0];
        }
        let mut flat: Vec<TypeId> = Vec::with_capacity(types.len());
        for ty in types {
            self.flatten_into(ty, &mut flat, false);
        }
        flat.dedup();
        match flat.len() {
            0 => UNKNOWN,
            1 => flat[0],
            _ => self.add(Type::Intersection(Arc::from(flat))),
        }
    }

    fn flatten_into(&self, ty: TypeId, out: &mut Vec<TypeId>, union: bool) {
        match (self.get(ty), union) {
            (Type::Union(types), true) | (Type::Intersection(types), false) => {
                for &inner in types.iter() {
                    self.flatten_into(inner, out, union);
                }
            }
            _ => out.push(ty),
        }
    }

    pub fn same(&self, a: TypeId, b: TypeId) -> bool {
        if a == b {
            return true;
        }
        match (self.get(a), self.get(b)) {
            (Type::StringLiteral(x), Type::StringLiteral(y)) => x == y,
            (Type::BooleanLiteral(x), Type::BooleanLiteral(y)) => x == y,
            (Type::Class(x), Type::Class(y)) => x == y,
            (Type::Instance(x), Type::Instance(y)) => x == y,
            (Type::Generic(x, _), Type::Generic(y, _)) => x == y,
            (Type::Opaque(x), Type::Opaque(y)) => x.def == y.def,
            (x, y) => {
                std::mem::discriminant(x) == std::mem::discriminant(y)
                    && matches!(
                        x,
                        Type::Any
                            | Type::Unknown
                            | Type::Never
                            | Type::Error
                            | Type::Nil
                            | Type::Boolean
                            | Type::Number
                            | Type::String
                            | Type::Thread
                            | Type::Buffer
                            | Type::Integer
                            | Type::Vector
                    )
            }
        }
    }

    pub fn without_nil(&mut self, ty: TypeId, falsy: bool) -> TypeId {
        match self.get(ty) {
            Type::Nil => NEVER,
            Type::BooleanLiteral(false) if falsy => NEVER,
            Type::Boolean if falsy => TRUE,
            Type::Union(types) => {
                let types = Arc::clone(types);
                let kept: Vec<TypeId> = types
                    .iter()
                    .copied()
                    .map(|inner| self.without_nil(inner, falsy))
                    .filter(|inner| *inner != NEVER)
                    .collect();
                self.union(kept)
            }
            _ => ty,
        }
    }

    pub fn widen(&mut self, ty: TypeId) -> TypeId {
        match self.get(ty) {
            Type::StringLiteral(_) => STRING,
            Type::BooleanLiteral(_) => BOOLEAN,
            Type::Union(types) => {
                let types = Arc::clone(types);
                let widened: Vec<TypeId> = types
                    .iter()
                    .copied()
                    .map(|inner| self.widen(inner))
                    .collect();
                self.union(widened)
            }
            _ => ty,
        }
    }
}

impl Default for TypeStore {
    fn default() -> Self {
        Self::new()
    }
}
