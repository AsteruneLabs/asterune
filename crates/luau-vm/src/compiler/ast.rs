use std::rc::Rc;

use super::lexer::Location;

pub type Name = Rc<str>;
pub type LocalId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TypeHint {
    #[default]
    Any,
    Nil,
    Boolean,
    Number,
    String,
    Table,
    Function,
    Thread,
    Userdata,
    Vector,
    Buffer,
    Integer,
}

#[derive(Clone, Debug)]
pub struct Local {
    pub name: Name,
    pub location: Location,
    pub shadow: Option<LocalId>,
    pub function_depth: u32,
    pub loop_depth: u32,
    pub is_const: bool,
    pub is_exported: bool,
    pub hint: TypeHint,
    pub optional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Minus,
    Len,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    Concat,
    CompareNe,
    CompareEq,
    CompareLt,
    CompareLe,
    CompareGt,
    CompareGe,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableItemKind {
    List,
    Record,
    General,
}

#[derive(Clone, Debug)]
pub struct TableItem {
    pub kind: TableItemKind,
    pub key: Option<Expr>,
    pub value: Expr,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FunctionAttrs {
    pub native: bool,
    pub checked: bool,
    pub deprecated: bool,
    pub debugnoinline: bool,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub location: Location,
    pub attrs: FunctionAttrs,
    pub self_local: Option<LocalId>,
    pub args: Vec<LocalId>,
    pub vararg: bool,
    pub body: Block,
    pub function_depth: u32,
    pub debugname: Option<Name>,
    pub return_hint: TypeHint,
    pub id: u32,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub location: Location,
    pub kind: ExprKind,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Group(Box<Expr>),
    Nil,
    Bool(bool),
    Number(f64),
    Integer(i64),
    String(Rc<[u8]>),
    Local {
        local: LocalId,
        upvalue: bool,
    },
    Global(Name),
    Varargs,
    Call {
        func: Box<Expr>,
        args: Vec<Expr>,
        is_self: bool,
        arg_location: Location,
    },
    IndexName {
        expr: Box<Expr>,
        index: Name,
        index_location: Location,
        op: u8,
    },
    IndexExpr {
        expr: Box<Expr>,
        index: Box<Expr>,
    },
    Function(Rc<Function>),
    Table(Vec<TableItem>),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    TypeAssertion {
        expr: Box<Expr>,
        hint: TypeHint,
    },
    IfElse {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
        cond_local: Option<LocalId>,
    },
    InterpString {
        strings: Vec<Rc<[u8]>>,
        exprs: Vec<Expr>,
    },
    Instantiate(Box<Expr>),
    Try(Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Block {
    pub location: Location,
    pub body: Vec<Stat>,
}

#[derive(Clone, Debug)]
pub struct Stat {
    pub location: Location,
    pub kind: StatKind,
}

#[derive(Clone, Debug)]
pub enum StatKind {
    Block(Block),
    If {
        cond: Expr,
        then_body: Block,
        else_body: Option<Box<Stat>>,
        cond_local: Option<LocalId>,
    },
    While {
        cond: Expr,
        body: Block,
        cond_local: Option<LocalId>,
    },
    Repeat {
        body: Block,
        cond: Expr,
    },
    Break,
    Continue,
    Return(Vec<Expr>),
    Expr(Expr),
    Local {
        vars: Vec<LocalId>,
        values: Vec<Expr>,
        is_const: bool,
        is_exported: bool,
    },
    For {
        var: LocalId,
        from: Expr,
        to: Expr,
        step: Option<Expr>,
        body: Block,
    },
    ForIn {
        vars: Vec<LocalId>,
        values: Vec<Expr>,
        body: Block,
    },
    Assign {
        vars: Vec<Expr>,
        values: Vec<Expr>,
    },
    CompoundAssign {
        op: BinaryOp,
        var: Expr,
        value: Expr,
    },
    Function {
        name: Expr,
        func: Rc<Function>,
    },
    LocalFunction {
        var: LocalId,
        func: Rc<Function>,
        is_const: bool,
    },
    TypeOnly {
        exported: bool,
    },
}

pub struct Chunk {
    pub main: Rc<Function>,
    pub locals: Vec<Local>,
    pub has_exports: bool,
    pub lines: u32,
    pub native_module: bool,
    pub optimize_hot_comment: Option<u8>,
}
