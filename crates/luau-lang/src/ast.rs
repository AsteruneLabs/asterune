use crate::text::Span;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct ExprId(pub u32);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct DeclId(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

impl Name {
    pub fn missing(at: u32) -> Self {
        Self {
            text: String::new(),
            span: Span::empty(at),
        }
    }

    pub fn is_missing(&self) -> bool {
        self.text.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    pub block: Block,
    pub expr_count: u32,
    pub decl_count: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub stats: Vec<Stat>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    pub name: Name,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub id: DeclId,
    pub name: Name,
    pub annotation: Option<TypeExpr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub span: Span,
    pub kind: StatKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StatKind {
    Local {
        bindings: Vec<Binding>,
        values: Vec<Expr>,
    },
    LocalFunction {
        attributes: Vec<Attribute>,
        binding: Binding,
        body: FunctionBody,
    },
    Function {
        attributes: Vec<Attribute>,
        path: Vec<Name>,
        method: Option<Name>,
        target: Expr,
        body: FunctionBody,
    },
    Assign {
        targets: Vec<Expr>,
        values: Vec<Expr>,
    },
    CompoundAssign {
        target: Expr,
        op: BinaryOp,
        value: Expr,
    },
    Call(Expr),
    Do(Block),
    While {
        condition: Expr,
        body: Block,
    },
    Repeat {
        body: Block,
        condition: Expr,
    },
    If {
        clauses: Vec<(Expr, Block)>,
        otherwise: Option<Block>,
    },
    NumericFor {
        binding: Binding,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        body: Block,
    },
    GenericFor {
        bindings: Vec<Binding>,
        values: Vec<Expr>,
        body: Block,
    },
    Return(Vec<Expr>),
    Break,
    Continue,
    TypeAlias {
        export: bool,
        name: Name,
        decl: DeclId,
        generics: Vec<GenericDecl>,
        packs: Vec<GenericDecl>,
        value: TypeExpr,
        opaque: bool,
    },
    TypeFunction {
        export: bool,
        name: Name,
        decl: DeclId,
        body: FunctionBody,
    },
    DeclareGlobal {
        name: Name,
        value: TypeExpr,
    },
    DeclareFunction {
        name: Name,
        generics: Vec<GenericDecl>,
        packs: Vec<GenericDecl>,
        params: Vec<FunctionTypeParam>,
        vararg: Option<Box<TypeExpr>>,
        vararg_pack: Option<Name>,
        returns: TypePack,
    },
    DeclareClass {
        name: Name,
        superclass: Option<Name>,
        members: Vec<ClassMember>,
        indexer: Option<(TypeExpr, TypeExpr)>,
    },
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassMember {
    pub name: Name,
    pub value: TypeExpr,
    pub method: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GenericDecl {
    pub id: DeclId,
    pub name: Name,
    pub default: Option<TypeExpr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionBody {
    pub span: Span,
    pub generics: Vec<GenericDecl>,
    pub packs: Vec<GenericDecl>,
    pub self_param: Option<Binding>,
    pub params: Vec<Binding>,
    pub vararg: Option<(Span, Option<TypeExpr>)>,
    pub returns: Option<TypePack>,
    pub body: Block,
    pub params_span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub id: ExprId,
    pub span: Span,
    pub kind: ExprKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Nil,
    True,
    False,
    Number(f64),
    Integer(i64),
    String(String),
    Interpolated {
        parts: Vec<String>,
        exprs: Vec<Expr>,
    },
    Vararg,
    Name(Name),
    Member {
        object: Box<Expr>,
        name: Name,
    },
    Index {
        object: Box<Expr>,
        key: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        method: Option<Name>,
        args: Vec<Expr>,
        args_span: Span,
        closed: bool,
    },
    Function(Box<FunctionBody>),
    Try(Box<Expr>),
    Instantiate {
        expr: Box<Expr>,
        args: Vec<TypeArg>,
    },
    Table(Vec<TableField>),
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Paren(Box<Expr>),
    Assertion {
        expr: Box<Expr>,
        annotation: TypeExpr,
    },
    IfElse {
        binding: Option<Binding>,
        condition: Box<Expr>,
        then: Box<Expr>,
        elseifs: Vec<(Expr, Expr)>,
        otherwise: Box<Expr>,
    },
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TableField {
    Positional(Expr),
    Named { name: Name, value: Expr },
    Keyed { key: Expr, value: Expr },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum UnaryOp {
    Negate,
    Not,
    Length,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    Concat,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}

impl BinaryOp {
    pub fn symbol(self) -> &'static str {
        use BinaryOp::*;
        match self {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            FloorDiv => "//",
            Mod => "%",
            Pow => "^",
            Concat => "..",
            Equal => "==",
            NotEqual => "~=",
            Less => "<",
            LessEqual => "<=",
            Greater => ">",
            GreaterEqual => ">=",
            And => "and",
            Or => "or",
        }
    }

    pub fn is_comparison(self) -> bool {
        use BinaryOp::*;
        matches!(
            self,
            Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeExpr {
    pub span: Span,
    pub kind: TypeExprKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeExprKind {
    Reference {
        prefix: Option<Name>,
        name: Name,
        args: Vec<TypeArg>,
    },
    Typeof(Box<Expr>),
    Function {
        generics: Vec<GenericDecl>,
        packs: Vec<GenericDecl>,
        params: Vec<FunctionTypeParam>,
        vararg: Option<Box<TypeExpr>>,
        vararg_pack: Option<Name>,
        returns: TypePack,
    },
    Table {
        props: Vec<TableTypeProp>,
        indexer: Option<Box<(TypeExpr, TypeExpr)>>,
    },
    Union(Vec<TypeExpr>),
    Intersection(Vec<TypeExpr>),
    Optional(Box<TypeExpr>),
    StringSingleton(String),
    BooleanSingleton(bool),
    Nil,
    Paren(Box<TypeExpr>),
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionTypeParam {
    pub name: Option<Name>,
    pub value: TypeExpr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableTypeProp {
    pub name: Name,
    pub value: TypeExpr,
    pub access: Access,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    ReadWrite,
    Read,
    Write,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeArg {
    Type(TypeExpr),
    Pack(TypePack),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypePack {
    pub span: Span,
    pub types: Vec<TypeExpr>,
    pub tail: Option<PackTail>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PackTail {
    Variadic(Box<TypeExpr>),
    Generic(Name),
}

pub trait Visitor {
    fn expr(&mut self, _expr: &Expr) -> bool {
        true
    }
    fn stat(&mut self, _stat: &Stat) -> bool {
        true
    }
    fn type_expr(&mut self, _ty: &TypeExpr) -> bool {
        true
    }
    fn function(&mut self, _body: &FunctionBody) -> bool {
        true
    }
    fn binding(&mut self, _binding: &Binding) {}
}

pub fn walk_block(visitor: &mut impl Visitor, block: &Block) {
    for stat in &block.stats {
        walk_stat(visitor, stat);
    }
}

pub fn walk_stat(visitor: &mut impl Visitor, stat: &Stat) {
    if !visitor.stat(stat) {
        return;
    }
    match &stat.kind {
        StatKind::Local { bindings, values } => {
            for binding in bindings {
                walk_binding(visitor, binding);
            }
            for value in values {
                walk_expr(visitor, value);
            }
        }
        StatKind::LocalFunction { binding, body, .. } => {
            walk_binding(visitor, binding);
            walk_function(visitor, body);
        }
        StatKind::Function { target, body, .. } => {
            walk_expr(visitor, target);
            walk_function(visitor, body);
        }
        StatKind::Assign { targets, values } => {
            for target in targets {
                walk_expr(visitor, target);
            }
            for value in values {
                walk_expr(visitor, value);
            }
        }
        StatKind::CompoundAssign { target, value, .. } => {
            walk_expr(visitor, target);
            walk_expr(visitor, value);
        }
        StatKind::Call(expr) => walk_expr(visitor, expr),
        StatKind::Do(block) => walk_block(visitor, block),
        StatKind::While { condition, body } => {
            walk_expr(visitor, condition);
            walk_block(visitor, body);
        }
        StatKind::Repeat { body, condition } => {
            walk_block(visitor, body);
            walk_expr(visitor, condition);
        }
        StatKind::If { clauses, otherwise } => {
            for (condition, body) in clauses {
                walk_expr(visitor, condition);
                walk_block(visitor, body);
            }
            if let Some(block) = otherwise {
                walk_block(visitor, block);
            }
        }
        StatKind::NumericFor {
            binding,
            start,
            end,
            step,
            body,
        } => {
            walk_binding(visitor, binding);
            walk_expr(visitor, start);
            walk_expr(visitor, end);
            if let Some(step) = step {
                walk_expr(visitor, step);
            }
            walk_block(visitor, body);
        }
        StatKind::GenericFor {
            bindings,
            values,
            body,
        } => {
            for binding in bindings {
                walk_binding(visitor, binding);
            }
            for value in values {
                walk_expr(visitor, value);
            }
            walk_block(visitor, body);
        }
        StatKind::Return(values) => {
            for value in values {
                walk_expr(visitor, value);
            }
        }
        StatKind::TypeAlias {
            generics, value, ..
        } => {
            for generic in generics {
                if let Some(default) = &generic.default {
                    walk_type(visitor, default);
                }
            }
            walk_type(visitor, value);
        }
        StatKind::TypeFunction { body, .. } => walk_function(visitor, body),
        StatKind::DeclareGlobal { value, .. } => walk_type(visitor, value),
        StatKind::DeclareFunction {
            params,
            vararg,
            returns,
            ..
        } => {
            for param in params {
                walk_type(visitor, &param.value);
            }
            if let Some(vararg) = vararg {
                walk_type(visitor, vararg);
            }
            walk_pack(visitor, returns);
        }
        StatKind::DeclareClass {
            members, indexer, ..
        } => {
            for member in members {
                walk_type(visitor, &member.value);
            }
            if let Some((key, value)) = indexer {
                walk_type(visitor, key);
                walk_type(visitor, value);
            }
        }
        StatKind::Break | StatKind::Continue | StatKind::Error => {}
    }
}

fn walk_binding(visitor: &mut impl Visitor, binding: &Binding) {
    visitor.binding(binding);
    if let Some(annotation) = &binding.annotation {
        walk_type(visitor, annotation);
    }
}

pub fn walk_function(visitor: &mut impl Visitor, body: &FunctionBody) {
    if !visitor.function(body) {
        return;
    }
    for generic in body.generics.iter().chain(&body.packs) {
        if let Some(default) = &generic.default {
            walk_type(visitor, default);
        }
    }
    if let Some(binding) = &body.self_param {
        walk_binding(visitor, binding);
    }
    for param in &body.params {
        walk_binding(visitor, param);
    }
    if let Some((_, Some(annotation))) = &body.vararg {
        walk_type(visitor, annotation);
    }
    if let Some(returns) = &body.returns {
        walk_pack(visitor, returns);
    }
    walk_block(visitor, &body.body);
}

pub fn walk_expr(visitor: &mut impl Visitor, expr: &Expr) {
    if !visitor.expr(expr) {
        return;
    }
    match &expr.kind {
        ExprKind::Interpolated { exprs, .. } => {
            for inner in exprs {
                walk_expr(visitor, inner);
            }
        }
        ExprKind::Member { object, .. } => walk_expr(visitor, object),
        ExprKind::Index { object, key } => {
            walk_expr(visitor, object);
            walk_expr(visitor, key);
        }
        ExprKind::Try(inner) => walk_expr(visitor, inner),
        ExprKind::Instantiate { expr, args } => {
            walk_expr(visitor, expr);
            for arg in args {
                match arg {
                    TypeArg::Type(inner) => walk_type(visitor, inner),
                    TypeArg::Pack(pack) => walk_pack(visitor, pack),
                }
            }
        }
        ExprKind::Call { callee, args, .. } => {
            walk_expr(visitor, callee);
            for arg in args {
                walk_expr(visitor, arg);
            }
        }
        ExprKind::Function(body) => walk_function(visitor, body),
        ExprKind::Table(fields) => {
            for field in fields {
                match field {
                    TableField::Positional(value) => walk_expr(visitor, value),
                    TableField::Named { value, .. } => walk_expr(visitor, value),
                    TableField::Keyed { key, value } => {
                        walk_expr(visitor, key);
                        walk_expr(visitor, value);
                    }
                }
            }
        }
        ExprKind::Unary { operand, .. } => walk_expr(visitor, operand),
        ExprKind::Binary { left, right, .. } => {
            walk_expr(visitor, left);
            walk_expr(visitor, right);
        }
        ExprKind::Paren(inner) => walk_expr(visitor, inner),
        ExprKind::Assertion { expr, annotation } => {
            walk_expr(visitor, expr);
            walk_type(visitor, annotation);
        }
        ExprKind::IfElse {
            binding,
            condition,
            then,
            elseifs,
            otherwise,
        } => {
            walk_expr(visitor, condition);
            if let Some(binding) = binding {
                walk_binding(visitor, binding);
            }
            walk_expr(visitor, then);
            for (condition, value) in elseifs {
                walk_expr(visitor, condition);
                walk_expr(visitor, value);
            }
            walk_expr(visitor, otherwise);
        }
        ExprKind::Nil
        | ExprKind::True
        | ExprKind::False
        | ExprKind::Number(_)
        | ExprKind::Integer(_)
        | ExprKind::String(_)
        | ExprKind::Vararg
        | ExprKind::Name(_)
        | ExprKind::Error => {}
    }
}

pub fn walk_type(visitor: &mut impl Visitor, ty: &TypeExpr) {
    if !visitor.type_expr(ty) {
        return;
    }
    match &ty.kind {
        TypeExprKind::Reference { args, .. } => {
            for arg in args {
                match arg {
                    TypeArg::Type(inner) => walk_type(visitor, inner),
                    TypeArg::Pack(pack) => walk_pack(visitor, pack),
                }
            }
        }
        TypeExprKind::Typeof(expr) => walk_expr(visitor, expr),
        TypeExprKind::Function {
            params,
            vararg,
            returns,
            ..
        } => {
            for param in params {
                walk_type(visitor, &param.value);
            }
            if let Some(vararg) = vararg {
                walk_type(visitor, vararg);
            }
            walk_pack(visitor, returns);
        }
        TypeExprKind::Table { props, indexer } => {
            for prop in props {
                walk_type(visitor, &prop.value);
            }
            if let Some(indexer) = indexer {
                walk_type(visitor, &indexer.0);
                walk_type(visitor, &indexer.1);
            }
        }
        TypeExprKind::Union(types) | TypeExprKind::Intersection(types) => {
            for inner in types {
                walk_type(visitor, inner);
            }
        }
        TypeExprKind::Optional(inner) | TypeExprKind::Paren(inner) => walk_type(visitor, inner),
        TypeExprKind::StringSingleton(_)
        | TypeExprKind::BooleanSingleton(_)
        | TypeExprKind::Nil
        | TypeExprKind::Error => {}
    }
}

pub fn walk_pack(visitor: &mut impl Visitor, pack: &TypePack) {
    for inner in &pack.types {
        walk_type(visitor, inner);
    }
    if let Some(PackTail::Variadic(inner)) = &pack.tail {
        walk_type(visitor, inner);
    }
}
