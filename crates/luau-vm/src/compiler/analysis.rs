use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::ast::*;
use crate::bytecode::*;

pub trait Visitor<'a> {
    fn stat(&mut self, _s: &'a Stat) -> bool {
        true
    }
    fn expr(&mut self, _e: &'a Expr) -> bool {
        true
    }
    fn function(&mut self, _f: &'a Rc<Function>) -> bool {
        true
    }
    fn block(&mut self, _b: &'a Block) -> bool {
        true
    }
}

pub fn visit_block<'a, V: Visitor<'a> + ?Sized>(v: &mut V, b: &'a Block) {
    if v.block(b) {
        for s in &b.body {
            visit_stat(v, s);
        }
    }
}

pub fn visit_function<'a, V: Visitor<'a> + ?Sized>(v: &mut V, f: &'a Rc<Function>) {
    if v.function(f) {
        visit_block(v, &f.body);
    }
}

pub fn visit_stat<'a, V: Visitor<'a> + ?Sized>(v: &mut V, s: &'a Stat) {
    if !v.stat(s) {
        return;
    }
    match &s.kind {
        StatKind::Block(b) => visit_block(v, b),
        StatKind::If {
            cond,
            then_body,
            else_body,
            ..
        } => {
            visit_expr(v, cond);
            visit_block(v, then_body);
            if let Some(e) = else_body {
                visit_stat(v, e);
            }
        }
        StatKind::While { cond, body, .. } => {
            visit_expr(v, cond);
            visit_block(v, body);
        }
        StatKind::Repeat { body, cond } => {
            visit_block(v, body);
            visit_expr(v, cond);
        }
        StatKind::Return(list) => {
            for e in list {
                visit_expr(v, e);
            }
        }
        StatKind::Expr(e) => visit_expr(v, e),
        StatKind::Local { values, .. } => {
            for e in values {
                visit_expr(v, e);
            }
        }
        StatKind::For {
            from,
            to,
            step,
            body,
            ..
        } => {
            visit_expr(v, from);
            visit_expr(v, to);
            if let Some(step) = step {
                visit_expr(v, step);
            }
            visit_block(v, body);
        }
        StatKind::ForIn { values, body, .. } => {
            for e in values {
                visit_expr(v, e);
            }
            visit_block(v, body);
        }
        StatKind::Assign { vars, values } => {
            for e in vars {
                visit_expr(v, e);
            }
            for e in values {
                visit_expr(v, e);
            }
        }
        StatKind::CompoundAssign { var, value, .. } => {
            visit_expr(v, var);
            visit_expr(v, value);
        }
        StatKind::Function { name, func } => {
            visit_expr(v, name);
            visit_function(v, func);
        }
        StatKind::LocalFunction { func, .. } => visit_function(v, func),
        StatKind::Break | StatKind::Continue | StatKind::TypeOnly { .. } => {}
    }
}

pub fn visit_expr<'a, V: Visitor<'a> + ?Sized>(v: &mut V, e: &'a Expr) {
    if !v.expr(e) {
        return;
    }
    match &e.kind {
        ExprKind::Group(i)
        | ExprKind::TypeAssertion { expr: i, .. }
        | ExprKind::Instantiate(i)
        | ExprKind::Try(i) => visit_expr(v, i),
        ExprKind::Call { func, args, .. } => {
            visit_expr(v, func);
            for a in args {
                visit_expr(v, a);
            }
        }
        ExprKind::IndexName { expr, .. } => visit_expr(v, expr),
        ExprKind::IndexExpr { expr, index } => {
            visit_expr(v, expr);
            visit_expr(v, index);
        }
        ExprKind::Function(f) => visit_function(v, f),
        ExprKind::Table(items) => {
            for it in items {
                if let Some(k) = &it.key {
                    visit_expr(v, k);
                }
                visit_expr(v, &it.value);
            }
        }
        ExprKind::Unary { expr, .. } => visit_expr(v, expr),
        ExprKind::Binary { left, right, .. } => {
            visit_expr(v, left);
            visit_expr(v, right);
        }
        ExprKind::IfElse {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            visit_expr(v, cond);
            visit_expr(v, then_expr);
            visit_expr(v, else_expr);
        }
        ExprKind::InterpString { exprs, .. } => {
            for a in exprs {
                visit_expr(v, a);
            }
        }
        _ => {}
    }
}

pub fn unwrap_group(mut e: &Expr) -> &Expr {
    loop {
        match &e.kind {
            ExprKind::Group(inner) | ExprKind::TypeAssertion { expr: inner, .. } => e = inner,
            _ => return e,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GlobalState {
    Default,
    Mutable,
    Written,
}

#[derive(Clone, Copy)]
pub enum Init<'a> {
    Expr(&'a Expr),
    Function(&'a Rc<Function>),
}

impl<'a> Init<'a> {
    pub fn as_function(self) -> Option<&'a Rc<Function>> {
        match self {
            Init::Function(f) => Some(f),
            Init::Expr(e) => match &e.kind {
                ExprKind::Function(f) => Some(f),
                _ => None,
            },
        }
    }

    pub fn as_expr(self) -> Option<&'a Expr> {
        match self {
            Init::Expr(e) => Some(e),
            Init::Function(_) => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Variable<'a> {
    pub exists: bool,
    pub init: Option<Init<'a>>,
    pub written: bool,
    pub constant: bool,
    pub last_used: Option<&'a Expr>,
    pub owner: Option<&'a Block>,
    pub non_lexical_use: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Constant {
    #[default]
    Unknown,
    Nil,
    Boolean(bool),
    Number(f64),
    Integer(i64),
    Vector([f32; 4]),
    String(Rc<[u8]>),
    Table(usize),
}

impl Constant {
    pub fn is_unknown(&self) -> bool {
        matches!(self, Constant::Unknown)
    }

    pub fn is_truthful(&self) -> bool {
        !matches!(self, Constant::Nil | Constant::Boolean(false))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TableShape {
    pub array_size: u32,
    pub hash_size: u32,
}

pub type ExprKey = *const Expr;

#[derive(Default, Clone, Copy)]
pub struct IdHasher(u64);

impl std::hash::Hasher for IdHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

pub type IdBuild = std::hash::BuildHasherDefault<IdHasher>;
pub type IdMap<K, V> = HashMap<K, V, IdBuild>;

pub struct Analysis<'a> {
    pub globals: HashMap<Name, GlobalState>,
    pub variables: Vec<Variable<'a>>,
    pub constants: IdMap<ExprKey, Constant>,
    pub locstants: IdMap<LocalId, Constant>,
    pub builtins: IdMap<ExprKey, i32>,
    pub table_constants: HashSet<LocalId, IdBuild>,
    pub table_shapes: IdMap<ExprKey, TableShape>,
    pub getfenv_used: bool,
    pub setfenv_used: bool,
    pub builtins_fold: bool,
    pub builtins_fold_library_k: bool,
    pub exported_functions: HashSet<LocalId, IdBuild>,
    pub exported_variables: Vec<LocalId>,
    pub expr_changes: Vec<(ExprKey, Constant, bool)>,
    pub local_changes: Vec<(LocalId, Constant, bool)>,
}

impl<'a> Analysis<'a> {
    pub fn new(local_count: usize, mutable_globals: &[String]) -> Analysis<'a> {
        let mut globals = HashMap::new();
        globals.insert(Rc::from("_G"), GlobalState::Mutable);
        for g in mutable_globals {
            globals.insert(Rc::from(g.as_str()), GlobalState::Mutable);
        }
        Analysis {
            globals,
            variables: vec![Variable::default(); local_count],
            constants: IdMap::default(),
            locstants: IdMap::default(),
            builtins: IdMap::default(),
            table_constants: HashSet::default(),
            table_shapes: IdMap::default(),
            getfenv_used: false,
            setfenv_used: false,
            builtins_fold: false,
            builtins_fold_library_k: false,
            exported_functions: HashSet::default(),
            exported_variables: Vec::new(),
            expr_changes: Vec::new(),
            local_changes: Vec::new(),
        }
    }

    pub fn global_state(&self, name: &str) -> GlobalState {
        self.globals
            .get(name)
            .copied()
            .unwrap_or(GlobalState::Default)
    }

    pub fn is_constant(&self, e: &Expr) -> bool {
        self.constants
            .get(&(e as ExprKey))
            .is_some_and(|c| !c.is_unknown())
    }

    pub fn constant(&self, e: &Expr) -> Constant {
        self.constants
            .get(&(e as ExprKey))
            .cloned()
            .unwrap_or(Constant::Unknown)
    }

    pub fn is_constant_true(&self, e: &Expr) -> bool {
        self.constants
            .get(&(e as ExprKey))
            .is_some_and(|c| !c.is_unknown() && c.is_truthful())
    }

    pub fn is_constant_false(&self, e: &Expr) -> bool {
        self.constants
            .get(&(e as ExprKey))
            .is_some_and(|c| !c.is_unknown() && !c.is_truthful())
    }

    pub fn always_terminates(&self, s: &Stat) -> bool {
        match &s.kind {
            StatKind::Block(b) => self.block_always_terminates(b),
            StatKind::Return(_) | StatKind::Break | StatKind::Continue => true,
            StatKind::If {
                cond,
                then_body,
                else_body,
                ..
            } => {
                if self.is_constant_true(cond) {
                    return self.block_always_terminates(then_body);
                }
                if self.is_constant_false(cond)
                    && let Some(e) = else_body
                {
                    return self.always_terminates(e);
                }
                match else_body {
                    Some(e) => self.block_always_terminates(then_body) && self.always_terminates(e),
                    None => false,
                }
            }
            _ => false,
        }
    }

    pub fn block_always_terminates(&self, b: &Block) -> bool {
        b.body.iter().any(|s| self.always_terminates(s))
    }
}

struct ValueVisitor<'a, 's> {
    a: &'s mut Analysis<'a>,

    locals: &'a [Local],
    owners: Vec<&'a Block>,
}

impl<'a> ValueVisitor<'a, '_> {
    fn var(&mut self, l: LocalId) -> &mut Variable<'a> {
        let v = &mut self.a.variables[l as usize];
        v.exists = true;
        v
    }

    fn use_local(&mut self, e: &'a Expr, local: LocalId, upvalue: bool) {
        let exported = self.locals[local as usize].is_exported;
        let v = self.var(local);
        v.last_used = Some(e);
        if upvalue || exported {
            v.non_lexical_use = true;
        }
    }

    fn assign(&mut self, var: &'a Expr) {
        match &var.kind {
            ExprKind::Local { local, upvalue } => {
                self.use_local(var, *local, *upvalue);
                self.a.variables[*local as usize].written = true;
            }
            ExprKind::Global(name) => {
                self.a.globals.insert(name.clone(), GlobalState::Written);
            }
            _ => visit_expr(self, var),
        }
    }
}

impl<'a> Visitor<'a> for ValueVisitor<'a, '_> {
    fn expr(&mut self, e: &'a Expr) -> bool {
        match &e.kind {
            ExprKind::Local { local, upvalue } => {
                self.use_local(e, *local, *upvalue);
                false
            }
            ExprKind::IfElse {
                cond,
                cond_local: Some(l),
                ..
            } => {
                self.var(*l).init = Some(Init::Expr(cond));
                true
            }
            _ => true,
        }
    }

    fn stat(&mut self, s: &'a Stat) -> bool {
        match &s.kind {
            StatKind::Local { vars, values, .. } => {
                let owner = self.owners.last().copied();
                for (i, &l) in vars.iter().enumerate() {
                    let v = self.var(l);
                    v.init = values.get(i).map(Init::Expr);
                    v.owner = owner;
                    if self.locals[l as usize].is_exported {
                        self.a.exported_variables.push(l);
                    }
                }
                true
            }
            StatKind::If {
                cond,
                cond_local: Some(l),
                ..
            } => {
                self.var(*l).init = Some(Init::Expr(cond));
                true
            }
            StatKind::While {
                cond,
                cond_local: Some(l),
                ..
            } => {
                self.var(*l).init = Some(Init::Expr(cond));
                true
            }
            StatKind::Assign { vars, values } => {
                for e in vars {
                    self.assign(e);
                }
                for e in values {
                    visit_expr(self, e);
                }
                false
            }
            StatKind::CompoundAssign { var, value, .. } => {
                self.assign(var);
                visit_expr(self, value);
                false
            }
            StatKind::LocalFunction { var, func, .. } => {
                let owner = self.owners.last().copied();
                let exported = self.locals[*var as usize].is_exported;
                let v = self.var(*var);
                v.init = Some(Init::Function(func));
                v.owner = owner;
                if exported {
                    v.non_lexical_use = true;
                    self.a.exported_functions.insert(*var);
                    self.a.exported_variables.push(*var);
                }
                true
            }
            StatKind::Function { name, func } => {
                self.assign(name);
                visit_function(self, func);
                false
            }
            _ => true,
        }
    }

    fn function(&mut self, f: &'a Rc<Function>) -> bool {
        for &arg in &f.args {
            self.var(arg).init = None;
        }
        true
    }

    fn block(&mut self, b: &'a Block) -> bool {
        self.owners.push(b);
        for s in &b.body {
            visit_stat(self, s);
        }
        self.owners.pop();
        false
    }
}

pub fn track_values<'a>(a: &mut Analysis<'a>, locals: &'a [Local], root: &'a Block) {
    let mut v = ValueVisitor {
        a,
        locals,
        owners: Vec::new(),
    };
    visit_block(&mut v, root);
}

pub fn collect_functions(root: &Block) -> Vec<&Rc<Function>> {
    struct V<'a> {
        out: Vec<&'a Rc<Function>>,
    }
    impl<'a> Visitor<'a> for V<'a> {
        fn function(&mut self, f: &'a Rc<Function>) -> bool {
            visit_block(self, &f.body);
            self.out.push(f);
            false
        }
    }
    let mut v = V { out: Vec::new() };
    visit_block(&mut v, root);
    v.out
}

pub fn track_fenv<'a>(a: &mut Analysis<'a>, root: &'a Block) {
    struct V<'x, 'a> {
        a: &'x mut Analysis<'a>,
    }
    impl<'a> Visitor<'a> for V<'_, 'a> {
        fn expr(&mut self, e: &'a Expr) -> bool {
            if let ExprKind::Global(name) = &e.kind {
                match &**name {
                    "getfenv" => self.a.getfenv_used = true,
                    "setfenv" => self.a.setfenv_used = true,
                    _ => {}
                }
                return false;
            }
            true
        }
    }
    visit_block(&mut V { a }, root);
}

#[derive(Clone, Default)]
pub struct Builtin<'n> {
    pub object: Option<&'n str>,
    pub method: Option<&'n str>,
}

impl Builtin<'_> {
    pub fn is_global(&self, name: &str) -> bool {
        self.object.is_none() && self.method == Some(name)
    }
}

pub fn get_builtin<'e>(e: &'e Expr, a: &Analysis<'e>) -> Builtin<'e> {
    match &e.kind {
        ExprKind::Local { local, .. } => {
            let v = a.variables[*local as usize];
            match v.init {
                Some(Init::Expr(init)) if !v.written => get_builtin(init, a),
                _ => Builtin::default(),
            }
        }
        ExprKind::IndexName { expr, index, .. } => {
            if let ExprKind::Local { local, .. } = &expr.kind {
                let v = a.variables[*local as usize];
                if !v.written
                    && let Some(init) = v.init
                {
                    let object = init.as_expr().and_then(|init| match &init.kind {
                        ExprKind::Global(g) => Some(g),
                        ExprKind::Binary {
                            op: BinaryOp::Or,
                            left,
                            ..
                        } => match &left.kind {
                            ExprKind::Global(g) => Some(g),
                            _ => None,
                        },
                        _ => None,
                    });
                    if let Some(object) = object {
                        return if a.global_state(object) == GlobalState::Default {
                            Builtin {
                                object: Some(object),
                                method: Some(index),
                            }
                        } else {
                            Builtin::default()
                        };
                    }
                }
            }
            if let ExprKind::Global(object) = &expr.kind
                && a.global_state(object) == GlobalState::Default
            {
                return Builtin {
                    object: Some(object),
                    method: Some(index),
                };
            }
            Builtin::default()
        }
        ExprKind::Global(name) if a.global_state(name) == GlobalState::Default => Builtin {
            object: None,
            method: Some(name),
        },
        _ => Builtin::default(),
    }
}

pub struct VectorOptions {
    pub lib: Option<String>,
    pub ctor: Option<String>,
}

pub fn builtin_function_id(b: &Builtin, vector: &VectorOptions) -> i32 {
    let method = b.method.unwrap_or("");
    let id = match b.object {
        None => match method {
            "assert" => LBF_ASSERT,
            "type" => LBF_TYPE,
            "typeof" => LBF_TYPEOF,
            "rawset" => LBF_RAWSET,
            "rawget" => LBF_RAWGET,
            "rawequal" => LBF_RAWEQUAL,
            "rawlen" => LBF_RAWLEN,
            "unpack" => LBF_TABLE_UNPACK,
            "select" => LBF_SELECT_VARARG,
            "getmetatable" => LBF_GETMETATABLE,
            "setmetatable" => LBF_SETMETATABLE,
            "tonumber" => LBF_TONUMBER,
            "tostring" => LBF_TOSTRING,
            _ => 255,
        },
        Some("math") => match method {
            "abs" => LBF_MATH_ABS,
            "acos" => LBF_MATH_ACOS,
            "asin" => LBF_MATH_ASIN,
            "atan2" => LBF_MATH_ATAN2,
            "atan" => LBF_MATH_ATAN,
            "ceil" => LBF_MATH_CEIL,
            "cosh" => LBF_MATH_COSH,
            "cos" => LBF_MATH_COS,
            "deg" => LBF_MATH_DEG,
            "exp" => LBF_MATH_EXP,
            "floor" => LBF_MATH_FLOOR,
            "fmod" => LBF_MATH_FMOD,
            "frexp" => LBF_MATH_FREXP,
            "ldexp" => LBF_MATH_LDEXP,
            "log10" => LBF_MATH_LOG10,
            "log" => LBF_MATH_LOG,
            "max" => LBF_MATH_MAX,
            "min" => LBF_MATH_MIN,
            "modf" => LBF_MATH_MODF,
            "pow" => LBF_MATH_POW,
            "rad" => LBF_MATH_RAD,
            "sinh" => LBF_MATH_SINH,
            "sin" => LBF_MATH_SIN,
            "sqrt" => LBF_MATH_SQRT,
            "tanh" => LBF_MATH_TANH,
            "tan" => LBF_MATH_TAN,
            "clamp" => LBF_MATH_CLAMP,
            "sign" => LBF_MATH_SIGN,
            "round" => LBF_MATH_ROUND,
            "lerp" => LBF_MATH_LERP,
            "isnan" => LBF_MATH_ISNAN,
            "isinf" => LBF_MATH_ISINF,
            "isfinite" => LBF_MATH_ISFINITE,
            _ => 255,
        },
        Some("bit32") => match method {
            "arshift" => LBF_BIT32_ARSHIFT,
            "band" => LBF_BIT32_BAND,
            "bnot" => LBF_BIT32_BNOT,
            "bor" => LBF_BIT32_BOR,
            "bxor" => LBF_BIT32_BXOR,
            "btest" => LBF_BIT32_BTEST,
            "extract" => LBF_BIT32_EXTRACT,
            "lrotate" => LBF_BIT32_LROTATE,
            "lshift" => LBF_BIT32_LSHIFT,
            "replace" => LBF_BIT32_REPLACE,
            "rrotate" => LBF_BIT32_RROTATE,
            "rshift" => LBF_BIT32_RSHIFT,
            "countlz" => LBF_BIT32_COUNTLZ,
            "countrz" => LBF_BIT32_COUNTRZ,
            "byteswap" => LBF_BIT32_BYTESWAP,
            _ => 255,
        },
        Some("string") => match method {
            "byte" => LBF_STRING_BYTE,
            "char" => LBF_STRING_CHAR,
            "len" => LBF_STRING_LEN,
            "sub" => LBF_STRING_SUB,
            _ => 255,
        },
        Some("table") => match method {
            "insert" => LBF_TABLE_INSERT,
            "unpack" => LBF_TABLE_UNPACK,
            "create" => LBF_TABLE_CREATE,
            "clear" => LBF_TABLE_CLEAR,
            _ => 255,
        },
        Some("buffer") => match method {
            "readi8" => LBF_BUFFER_READI8,
            "readu8" => LBF_BUFFER_READU8,
            "writei8" | "writeu8" => LBF_BUFFER_WRITEU8,
            "readi16" => LBF_BUFFER_READI16,
            "readu16" => LBF_BUFFER_READU16,
            "writei16" | "writeu16" => LBF_BUFFER_WRITEU16,
            "readi32" => LBF_BUFFER_READI32,
            "readu32" => LBF_BUFFER_READU32,
            "writei32" | "writeu32" => LBF_BUFFER_WRITEU32,
            "readf32" => LBF_BUFFER_READF32,
            "writef32" => LBF_BUFFER_WRITEF32,
            "readf64" => LBF_BUFFER_READF64,
            "writef64" => LBF_BUFFER_WRITEF64,
            "readinteger" => LBF_BUFFER_READINTEGER,
            "writeinteger" => LBF_BUFFER_WRITEINTEGER,
            _ => 255,
        },
        Some("vector") => match method {
            "create" => LBF_VECTOR,
            "magnitude" => LBF_VECTOR_MAGNITUDE,
            "normalize" => LBF_VECTOR_NORMALIZE,
            "cross" => LBF_VECTOR_CROSS,
            "dot" => LBF_VECTOR_DOT,
            "floor" => LBF_VECTOR_FLOOR,
            "ceil" => LBF_VECTOR_CEIL,
            "abs" => LBF_VECTOR_ABS,
            "sign" => LBF_VECTOR_SIGN,
            "clamp" => LBF_VECTOR_CLAMP,
            "min" => LBF_VECTOR_MIN,
            "max" => LBF_VECTOR_MAX,
            "lerp" => LBF_VECTOR_LERP,
            _ => 255,
        },
        Some("integer") => match method {
            "add" => LBF_INTEGER_ADD,
            "sub" => LBF_INTEGER_SUB,
            "mod" => LBF_INTEGER_MOD,
            "mul" => LBF_INTEGER_MUL,
            "div" => LBF_INTEGER_DIV,
            "idiv" => LBF_INTEGER_IDIV,
            "udiv" => LBF_INTEGER_UDIV,
            "rem" => LBF_INTEGER_REM,
            "urem" => LBF_INTEGER_UREM,
            "min" => LBF_INTEGER_MIN,
            "max" => LBF_INTEGER_MAX,
            "neg" => LBF_INTEGER_NEG,
            "create" => LBF_INTEGER_CREATE,
            "clamp" => LBF_INTEGER_CLAMP,
            "band" => LBF_INTEGER_BAND,
            "bor" => LBF_INTEGER_BOR,
            "bxor" => LBF_INTEGER_BXOR,
            "bnot" => LBF_INTEGER_BNOT,
            "btest" => LBF_INTEGER_BTEST,
            "bswap" => LBF_INTEGER_BSWAP,
            "lt" => LBF_INTEGER_LT,
            "le" => LBF_INTEGER_LE,
            "ult" => LBF_INTEGER_ULT,
            "ule" => LBF_INTEGER_ULE,
            "gt" => LBF_INTEGER_GT,
            "ge" => LBF_INTEGER_GE,
            "ugt" => LBF_INTEGER_UGT,
            "uge" => LBF_INTEGER_UGE,
            "lshift" => LBF_INTEGER_LSHIFT,
            "rshift" => LBF_INTEGER_RSHIFT,
            "arshift" => LBF_INTEGER_ARSHIFT,
            "lrotate" => LBF_INTEGER_LROTATE,
            "rrotate" => LBF_INTEGER_RROTATE,
            "countrz" => LBF_INTEGER_COUNTRZ,
            "countlz" => LBF_INTEGER_COUNTLZ,
            "extract" => LBF_INTEGER_EXTRACT,
            "tonumber" => LBF_INTEGER_TONUMBER,
            _ => 255,
        },
        _ => 255,
    };
    if id != 255 {
        return id as i32;
    }
    if let Some(ctor) = &vector.ctor {
        let matched = match &vector.lib {
            Some(lib) => b.object == Some(lib.as_str()) && b.method == Some(ctor.as_str()),
            None => b.is_global(ctor),
        };
        if matched {
            return LBF_VECTOR as i32;
        }
    }
    -1
}

pub fn analyze_builtins<'a>(
    a: &Analysis<'a>,
    vector: &VectorOptions,
    disabled: &[i32],
    root: &'a Block,
    out: &mut IdMap<ExprKey, i32>,
) {
    struct V<'x, 'a> {
        a: &'x Analysis<'a>,
        vector: &'x VectorOptions,
        disabled: &'x [i32],
        out: &'x mut IdMap<ExprKey, i32>,
    }
    impl<'a> Visitor<'a> for V<'_, 'a> {
        fn expr(&mut self, e: &'a Expr) -> bool {
            if let ExprKind::Call {
                func,
                args,
                is_self,
                ..
            } = &e.kind
            {
                if *is_self {
                    return true;
                }
                let builtin = get_builtin(func, self.a);
                if builtin.method.is_none() {
                    return true;
                }
                let mut bfid = builtin_function_id(&builtin, self.vector);
                if bfid >= 0 && self.disabled.contains(&bfid) {
                    bfid = -1;
                }
                if bfid == LBF_SELECT_VARARG as i32
                    && !(args.len() == 2 && matches!(args[1].kind, ExprKind::Varargs))
                {
                    bfid = -1;
                }
                if bfid >= 0 {
                    self.out.insert(e as ExprKey, bfid);
                }
            }
            true
        }
    }
    visit_block(
        &mut V {
            a,
            vector,
            disabled,
            out,
        },
        root,
    );
}

pub struct BuiltinInfo {
    pub params: i32,
    pub results: i32,
    pub none_safe: bool,
}

pub fn builtin_info(bfid: i32) -> BuiltinInfo {
    let ns = |params, results| BuiltinInfo {
        params,
        results,
        none_safe: true,
    };
    let plain = |params, results| BuiltinInfo {
        params,
        results,
        none_safe: false,
    };
    match bfid as u8 {
        LBF_NONE | LBF_ASSERT | LBF_STRING_BYTE | LBF_TABLE_UNPACK => plain(-1, -1),
        LBF_MATH_ABS | LBF_MATH_ACOS | LBF_MATH_ASIN | LBF_MATH_ATAN | LBF_MATH_CEIL
        | LBF_MATH_COSH | LBF_MATH_COS | LBF_MATH_DEG | LBF_MATH_EXP | LBF_MATH_FLOOR
        | LBF_MATH_LOG10 | LBF_MATH_RAD | LBF_MATH_SINH | LBF_MATH_SIN | LBF_MATH_SQRT
        | LBF_MATH_TANH | LBF_MATH_TAN | LBF_BIT32_BNOT | LBF_STRING_LEN | LBF_MATH_SIGN
        | LBF_MATH_ROUND | LBF_BIT32_COUNTLZ | LBF_BIT32_COUNTRZ | LBF_RAWLEN
        | LBF_BIT32_BYTESWAP | LBF_VECTOR_MAGNITUDE | LBF_VECTOR_NORMALIZE | LBF_VECTOR_FLOOR
        | LBF_VECTOR_CEIL | LBF_VECTOR_ABS | LBF_VECTOR_SIGN | LBF_MATH_ISNAN | LBF_MATH_ISINF
        | LBF_MATH_ISFINITE | LBF_INTEGER_BNOT | LBF_INTEGER_BSWAP | LBF_INTEGER_NEG
        | LBF_INTEGER_COUNTLZ | LBF_INTEGER_COUNTRZ | LBF_INTEGER_TONUMBER | LBF_INTEGER_CREATE => {
            ns(1, 1)
        }
        LBF_MATH_ATAN2
        | LBF_MATH_FMOD
        | LBF_MATH_LDEXP
        | LBF_MATH_POW
        | LBF_BIT32_ARSHIFT
        | LBF_BIT32_LROTATE
        | LBF_BIT32_LSHIFT
        | LBF_BIT32_RROTATE
        | LBF_BIT32_RSHIFT
        | LBF_BUFFER_READI8
        | LBF_BUFFER_READU8
        | LBF_BUFFER_READI16
        | LBF_BUFFER_READU16
        | LBF_BUFFER_READI32
        | LBF_BUFFER_READU32
        | LBF_BUFFER_READF32
        | LBF_BUFFER_READF64
        | LBF_BUFFER_READINTEGER
        | LBF_VECTOR_CROSS
        | LBF_VECTOR_DOT
        | LBF_INTEGER_ADD
        | LBF_INTEGER_SUB
        | LBF_INTEGER_DIV
        | LBF_INTEGER_REM
        | LBF_INTEGER_UDIV
        | LBF_INTEGER_UREM
        | LBF_INTEGER_MOD
        | LBF_INTEGER_MUL
        | LBF_INTEGER_IDIV
        | LBF_INTEGER_LT
        | LBF_INTEGER_LE
        | LBF_INTEGER_ULT
        | LBF_INTEGER_ULE
        | LBF_INTEGER_GT
        | LBF_INTEGER_GE
        | LBF_INTEGER_UGT
        | LBF_INTEGER_UGE
        | LBF_INTEGER_LSHIFT
        | LBF_INTEGER_RSHIFT
        | LBF_INTEGER_ARSHIFT
        | LBF_INTEGER_LROTATE
        | LBF_INTEGER_RROTATE => ns(2, 1),
        LBF_MATH_FREXP | LBF_MATH_MODF => ns(1, 2),
        LBF_MATH_LOG | LBF_MATH_MAX | LBF_MATH_MIN | LBF_BIT32_BAND | LBF_BIT32_BOR
        | LBF_BIT32_BXOR | LBF_BIT32_BTEST | LBF_BIT32_EXTRACT | LBF_BIT32_REPLACE
        | LBF_STRING_CHAR | LBF_STRING_SUB | LBF_TABLE_CREATE | LBF_VECTOR | LBF_TONUMBER
        | LBF_VECTOR_MIN | LBF_VECTOR_MAX | LBF_INTEGER_BAND | LBF_INTEGER_BOR
        | LBF_INTEGER_BXOR | LBF_INTEGER_BTEST | LBF_INTEGER_MIN | LBF_INTEGER_MAX
        | LBF_INTEGER_EXTRACT => plain(-1, 1),
        LBF_TYPE | LBF_TYPEOF | LBF_GETMETATABLE | LBF_TOSTRING => plain(1, 1),
        LBF_MATH_CLAMP
        | LBF_BIT32_EXTRACTK
        | LBF_VECTOR_CLAMP
        | LBF_VECTOR_LERP
        | LBF_MATH_LERP
        | LBF_INTEGER_CLAMP
        | LBF_BUFFER_WRITEU8
        | LBF_BUFFER_WRITEU16
        | LBF_BUFFER_WRITEU32
        | LBF_BUFFER_WRITEF32
        | LBF_BUFFER_WRITEF64
        | LBF_BUFFER_WRITEINTEGER => {
            if matches!(
                bfid as u8,
                LBF_BUFFER_WRITEU8
                    | LBF_BUFFER_WRITEU16
                    | LBF_BUFFER_WRITEU32
                    | LBF_BUFFER_WRITEF32
                    | LBF_BUFFER_WRITEF64
                    | LBF_BUFFER_WRITEINTEGER
            ) {
                ns(3, 0)
            } else {
                ns(3, 1)
            }
        }
        LBF_RAWSET => plain(3, 1),
        LBF_RAWGET | LBF_RAWEQUAL | LBF_SETMETATABLE => plain(2, 1),
        LBF_TABLE_INSERT => plain(-1, 0),
        LBF_TABLE_CLEAR => plain(1, 0),
        _ => plain(-1, -1),
    }
}

mod cm {

    unsafe extern "C" {
        pub fn acos(x: f64) -> f64;
        pub fn asin(x: f64) -> f64;
        pub fn atan2(y: f64, x: f64) -> f64;
        pub fn atan(x: f64) -> f64;
        pub fn cosh(x: f64) -> f64;
        pub fn cos(x: f64) -> f64;
        pub fn exp(x: f64) -> f64;
        pub fn fmod(x: f64, y: f64) -> f64;
        pub fn ldexp(x: f64, e: i32) -> f64;
        pub fn log10(x: f64) -> f64;
        pub fn log2(x: f64) -> f64;
        pub fn log(x: f64) -> f64;
        pub fn pow(x: f64, y: f64) -> f64;
        pub fn sinh(x: f64) -> f64;
        pub fn sin(x: f64) -> f64;
        pub fn tanh(x: f64) -> f64;
        pub fn tan(x: f64) -> f64;
    }
}

fn bit32_of(v: f64) -> u32 {
    (v as i64) as u32
}

fn cstr(s: &str) -> Constant {
    Constant::String(Rc::from(s.as_bytes()))
}

fn c_type(c: &Constant, typeof_: bool) -> Constant {
    match c {
        Constant::Nil => cstr("nil"),
        Constant::Boolean(_) => cstr("boolean"),
        Constant::Number(_) => cstr("number"),
        Constant::Integer(_) => cstr("integer"),
        Constant::Vector(_) => {
            if typeof_ {
                Constant::Unknown
            } else {
                cstr("vector")
            }
        }
        Constant::String(_) => cstr("string"),
        _ => Constant::Unknown,
    }
}

fn fold_builtin(bfid: i32, args: &[Constant]) -> Constant {
    use Constant as C;
    const RAD_DEG: f64 = std::f64::consts::PI / 180.0;
    let n = |i: usize| match args.get(i) {
        Some(C::Number(v)) => Some(*v),
        _ => None,
    };
    let count = args.len();
    let num1 = |f: fn(f64) -> f64| match (count, n(0)) {
        (1, Some(a)) => C::Number(f(a)),
        _ => C::Unknown,
    };
    let num2 = |f: fn(f64, f64) -> f64| match (count, n(0), n(1)) {
        (2, Some(a), Some(b)) => C::Number(f(a, b)),
        _ => C::Unknown,
    };
    let bits_fold = |f: fn(u32, u32) -> u32| -> Option<u32> {
        let mut r = bit32_of(n(0)?);
        for i in 1..count {
            r = f(r, bit32_of(n(i)?));
        }
        Some(r)
    };
    match bfid as u8 {
        LBF_MATH_ABS => num1(f64::abs),
        LBF_MATH_ACOS => num1(|x| unsafe { cm::acos(x) }),
        LBF_MATH_ASIN => num1(|x| unsafe { cm::asin(x) }),
        LBF_MATH_ATAN2 => num2(|a, b| unsafe { cm::atan2(a, b) }),
        LBF_MATH_ATAN => num1(|x| unsafe { cm::atan(x) }),
        LBF_MATH_CEIL => num1(f64::ceil),
        LBF_MATH_COSH => num1(|x| unsafe { cm::cosh(x) }),
        LBF_MATH_COS => num1(|x| unsafe { cm::cos(x) }),
        LBF_MATH_DEG => num1(|x| x / RAD_DEG),
        LBF_MATH_EXP => num1(|x| unsafe { cm::exp(x) }),
        LBF_MATH_FLOOR => num1(f64::floor),
        LBF_MATH_FMOD => num2(|a, b| unsafe { cm::fmod(a, b) }),
        LBF_MATH_LDEXP => num2(|a, b| unsafe { cm::ldexp(a, b as i32) }),
        LBF_MATH_LOG10 => num1(|x| unsafe { cm::log10(x) }),
        LBF_MATH_LOG => match (count, n(0), n(1)) {
            (1, Some(a), _) => C::Number(unsafe { cm::log(a) }),
            (2, Some(a), Some(b)) => C::Number(unsafe {
                if b == 2.0 {
                    cm::log2(a)
                } else if b == 10.0 {
                    cm::log10(a)
                } else {
                    cm::log(a) / cm::log(b)
                }
            }),
            _ => C::Unknown,
        },
        LBF_MATH_MAX | LBF_MATH_MIN if count >= 1 => {
            let is_max = bfid as u8 == LBF_MATH_MAX;
            let Some(mut r) = n(0) else { return C::Unknown };
            for i in 1..count {
                let Some(a) = n(i) else { return C::Unknown };
                r = if is_max {
                    if a > r { a } else { r }
                } else if a < r {
                    a
                } else {
                    r
                };
            }
            C::Number(r)
        }
        LBF_MATH_POW => num2(|a, b| unsafe { cm::pow(a, b) }),
        LBF_MATH_RAD => num1(|x| x * RAD_DEG),
        LBF_MATH_SINH => num1(|x| unsafe { cm::sinh(x) }),
        LBF_MATH_SIN => num1(|x| unsafe { cm::sin(x) }),
        LBF_MATH_SQRT => num1(f64::sqrt),
        LBF_MATH_TANH => num1(|x| unsafe { cm::tanh(x) }),
        LBF_MATH_TAN => num1(|x| unsafe { cm::tan(x) }),
        LBF_BIT32_ARSHIFT => match (count, n(0), n(1)) {
            (2, Some(a), Some(b)) => {
                let (u, s) = (bit32_of(a), b as i32);
                if (s as u32) < 32 {
                    C::Number(((u as i32 >> s) as u32) as f64)
                } else {
                    C::Unknown
                }
            }
            _ => C::Unknown,
        },
        LBF_BIT32_BAND if count >= 1 => {
            bits_fold(|a, b| a & b).map_or(C::Unknown, |r| C::Number(r as f64))
        }
        LBF_BIT32_BOR if count >= 1 => {
            bits_fold(|a, b| a | b).map_or(C::Unknown, |r| C::Number(r as f64))
        }
        LBF_BIT32_BXOR if count >= 1 => {
            bits_fold(|a, b| a ^ b).map_or(C::Unknown, |r| C::Number(r as f64))
        }
        LBF_BIT32_BTEST if count >= 1 => {
            bits_fold(|a, b| a & b).map_or(C::Unknown, |r| C::Boolean(r != 0))
        }
        LBF_BIT32_BNOT => match (count, n(0)) {
            (1, Some(a)) => C::Number((!bit32_of(a)) as f64),
            _ => C::Unknown,
        },
        LBF_BIT32_EXTRACT if count >= 2 => {
            let (Some(a), Some(b)) = (n(0), n(1)) else {
                return C::Unknown;
            };
            let w = if count == 2 {
                1
            } else {
                let Some(c) = n(2) else { return C::Unknown };
                c as i32
            };
            let (u, f) = (bit32_of(a), b as i32);
            if f >= 0 && w > 0 && f + w <= 32 {
                let m = !(0xfffffffeu32.wrapping_shl((w - 1) as u32));
                C::Number(((u >> f) & m) as f64)
            } else {
                C::Unknown
            }
        }
        LBF_BIT32_LROTATE => match (count, n(0), n(1)) {
            (2, Some(a), Some(b)) => {
                C::Number(bit32_of(a).rotate_left((b as i32 & 31) as u32) as f64)
            }
            _ => C::Unknown,
        },
        LBF_BIT32_LSHIFT => match (count, n(0), n(1)) {
            (2, Some(a), Some(b)) => {
                let (u, s) = (bit32_of(a), b as i32);
                if (s as u32) < 32 {
                    C::Number((u << s) as f64)
                } else {
                    C::Unknown
                }
            }
            _ => C::Unknown,
        },
        LBF_BIT32_REPLACE if count >= 3 => {
            let (Some(a), Some(b), Some(c)) = (n(0), n(1), n(2)) else {
                return C::Unknown;
            };
            let w = if count == 3 {
                1
            } else {
                let Some(d) = n(3) else { return C::Unknown };
                d as i32
            };
            let (nn, v, f) = (bit32_of(a), bit32_of(b), c as i32);
            if f >= 0 && w > 0 && f + w <= 32 {
                let m = !(0xfffffffeu32.wrapping_shl((w - 1) as u32));
                C::Number(((nn & !(m << f)) | ((v & m) << f)) as f64)
            } else {
                C::Unknown
            }
        }
        LBF_BIT32_RROTATE => match (count, n(0), n(1)) {
            (2, Some(a), Some(b)) => {
                C::Number(bit32_of(a).rotate_right((b as i32 & 31) as u32) as f64)
            }
            _ => C::Unknown,
        },
        LBF_BIT32_RSHIFT => match (count, n(0), n(1)) {
            (2, Some(a), Some(b)) => {
                let (u, s) = (bit32_of(a), b as i32);
                if (s as u32) < 32 {
                    C::Number((u >> s) as f64)
                } else {
                    C::Unknown
                }
            }
            _ => C::Unknown,
        },
        LBF_TYPE if count == 1 => c_type(&args[0], false),
        LBF_TYPEOF if count == 1 => c_type(&args[0], true),
        LBF_STRING_BYTE => match (count, args.first(), n(1)) {
            (1, Some(C::String(s)), _) if !s.is_empty() => C::Number(s[0] as f64),
            (2, Some(C::String(s)), Some(i)) => {
                let i = i as i32;
                if i > 0 && (i as usize) <= s.len() {
                    C::Number(s[i as usize - 1] as f64)
                } else {
                    C::Unknown
                }
            }
            _ => C::Unknown,
        },
        LBF_STRING_CHAR if count < 128 => {
            let mut buf = Vec::with_capacity(count);
            for i in 0..count {
                let Some(v) = n(i) else { return C::Unknown };
                let ch = v as i32;
                if (ch as u8) as i32 != ch {
                    return C::Unknown;
                }
                buf.push(ch as u8);
            }
            C::String(Rc::from(buf))
        }
        LBF_STRING_LEN => match (count, args.first()) {
            (1, Some(C::String(s))) => C::Number(s.len() as f64),
            _ => C::Unknown,
        },
        LBF_STRING_SUB if count >= 2 => {
            let (Some(C::String(s)), Some(from)) = (args.first(), n(1)) else {
                return C::Unknown;
            };
            let len = s.len() as i32;
            let mut start = from as i32;
            let mut end = if count >= 3 {
                let Some(e) = n(2) else { return C::Unknown };
                e as i32
            } else {
                len
            };
            if start < 0 {
                start += len + 1;
            }
            if end < 0 {
                end += len + 1;
            }
            if end < 1 {
                return cstr("");
            }
            start = start.max(1);
            end = end.min(len);
            if start <= end {
                C::String(Rc::from(&s[start as usize - 1..end as usize]))
            } else {
                cstr("")
            }
        }
        LBF_MATH_CLAMP => match (count, n(0), n(1), n(2)) {
            (3, Some(v), Some(min), Some(max)) if min <= max => {
                let v = if v < min { min } else { v };
                C::Number(if v > max { max } else { v })
            }
            _ => C::Unknown,
        },
        LBF_MATH_SIGN => num1(|v| {
            if v > 0.0 {
                1.0
            } else if v < 0.0 {
                -1.0
            } else {
                0.0
            }
        }),
        LBF_MATH_ROUND => num1(f64::round),
        LBF_VECTOR if count >= 2 => match (count, n(0), n(1), n(2), n(3)) {
            (2, Some(x), Some(y), _, _) => C::Vector([x as f32, y as f32, 0.0, 0.0]),
            (3, Some(x), Some(y), Some(z), _) => C::Vector([x as f32, y as f32, z as f32, 0.0]),
            (4, Some(x), Some(y), Some(z), Some(w)) => {
                C::Vector([x as f32, y as f32, z as f32, w as f32])
            }
            _ => C::Unknown,
        },
        LBF_MATH_LERP => match (count, n(0), n(1), n(2)) {
            (3, Some(a), Some(b), Some(t)) => C::Number(if t == 1.0 { b } else { a + (b - a) * t }),
            _ => C::Unknown,
        },
        LBF_MATH_ISNAN => match (count, n(0)) {
            (1, Some(x)) => C::Boolean(x.is_nan()),
            _ => C::Unknown,
        },
        LBF_MATH_ISINF => match (count, n(0)) {
            (1, Some(x)) => C::Boolean(x.is_infinite()),
            _ => C::Unknown,
        },
        LBF_MATH_ISFINITE => match (count, n(0)) {
            (1, Some(x)) => C::Boolean(x.is_finite()),
            _ => C::Unknown,
        },
        _ => C::Unknown,
    }
}

fn fold_builtin_math(index: &str) -> Constant {
    use std::f64::consts as k;
    match index {
        "pi" => Constant::Number(k::PI),
        "huge" => Constant::Number(f64::INFINITY),
        "nan" => Constant::Number(f64::NAN),
        "e" => Constant::Number(k::E),
        "phi" => Constant::Number(std::f64::consts::GOLDEN_RATIO),
        "sqrt2" => Constant::Number(k::SQRT_2),
        "tau" => Constant::Number(k::TAU),
        _ => Constant::Unknown,
    }
}

const FOLD_STRING_LIMIT: usize = 4096;

fn constants_equal(l: &Constant, r: &Constant) -> bool {
    use Constant as C;
    match (l, r) {
        (C::Nil, C::Nil) => true,
        (C::Boolean(a), C::Boolean(b)) => a == b,
        (C::Number(a), C::Number(b)) => a == b,
        (C::Integer(a), C::Integer(b)) => a == b,
        (C::Vector(a), C::Vector(b)) => a == b,
        (C::String(a), C::String(b)) => a == b,
        (C::Table(a), C::Table(b)) => a == b,
        _ => false,
    }
}

fn differ_only_in_w(l: &Constant, r: &Constant) -> bool {
    match (l, r) {
        (Constant::Vector(a), Constant::Vector(b)) => {
            a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] != b[3]
        }
        _ => false,
    }
}

fn fold_unary(op: UnaryOp, arg: &Constant) -> Constant {
    use Constant as C;
    match op {
        UnaryOp::Not => {
            if arg.is_unknown() {
                C::Unknown
            } else {
                C::Boolean(!arg.is_truthful())
            }
        }
        UnaryOp::Minus => match arg {
            C::Number(n) => C::Number(-n),
            C::Vector(v) => C::Vector([-v[0], -v[1], -v[2], -v[3]]),
            _ => C::Unknown,
        },
        UnaryOp::Len => match arg {
            C::String(s) => C::Number(s.len() as f64),
            _ => C::Unknown,
        },
    }
}

fn fold_vector_scale(op: BinaryOp, l: &Constant, r: &Constant) -> Constant {
    use Constant as C;
    fn apply(op: BinaryOp, x: f32, y: f32) -> f32 {
        match op {
            BinaryOp::Mul => x * y,
            BinaryOp::Div => x / y,
            _ => (x / y).floor(),
        }
    }
    let (a, b, had_w): ([f32; 4], [f32; 4], bool) = match (l, r) {
        (C::Vector(a), C::Vector(b)) => (*a, *b, a[3] != 0.0 || b[3] != 0.0),
        (C::Number(n), C::Vector(b)) => {
            let n = *n as f32;
            ([n; 4], *b, b[3] != 0.0)
        }
        (C::Vector(a), C::Number(n)) => {
            let n = *n as f32;
            (*a, [n; 4], a[3] != 0.0)
        }
        _ => return C::Unknown,
    };
    let w = apply(op, a[3], b[3]);
    if w == 0.0 || had_w {
        C::Vector([
            apply(op, a[0], b[0]),
            apply(op, a[1], b[1]),
            apply(op, a[2], b[2]),
            w,
        ])
    } else {
        C::Unknown
    }
}

fn fold_binary(op: BinaryOp, l: &Constant, r: &Constant) -> Constant {
    use Constant as C;
    match op {
        BinaryOp::Add | BinaryOp::Sub => match (l, r) {
            (C::Number(a), C::Number(b)) => {
                C::Number(if op == BinaryOp::Add { a + b } else { a - b })
            }
            (C::Vector(a), C::Vector(b)) => {
                let f = |x: f32, y: f32| if op == BinaryOp::Add { x + y } else { x - y };
                C::Vector([f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])])
            }
            _ => C::Unknown,
        },
        BinaryOp::Mul | BinaryOp::Div | BinaryOp::FloorDiv => match (l, r) {
            (C::Number(a), C::Number(b)) => C::Number(match op {
                BinaryOp::Mul => a * b,
                BinaryOp::Div => a / b,
                _ => (a / b).floor(),
            }),
            _ => fold_vector_scale(op, l, r),
        },
        BinaryOp::Mod => match (l, r) {
            (C::Number(a), C::Number(b)) => C::Number(a - (a / b).floor() * b),
            _ => C::Unknown,
        },
        BinaryOp::Pow => match (l, r) {
            (C::Number(a), C::Number(b)) => C::Number(unsafe { cm::pow(*a, *b) }),
            _ => C::Unknown,
        },
        BinaryOp::Concat => match (l, r) {
            (C::String(a), C::String(b)) if a.len() + b.len() <= FOLD_STRING_LIMIT => {
                let mut s = Vec::with_capacity(a.len() + b.len());
                s.extend_from_slice(a);
                s.extend_from_slice(b);
                C::String(Rc::from(s))
            }
            _ => C::Unknown,
        },
        BinaryOp::CompareNe => {
            if !l.is_unknown() && !r.is_unknown() && !differ_only_in_w(l, r) {
                C::Boolean(!constants_equal(l, r))
            } else {
                C::Unknown
            }
        }
        BinaryOp::CompareEq => {
            if !l.is_unknown() && !r.is_unknown() && !differ_only_in_w(l, r) {
                C::Boolean(constants_equal(l, r))
            } else {
                C::Unknown
            }
        }
        BinaryOp::CompareLt | BinaryOp::CompareLe | BinaryOp::CompareGt | BinaryOp::CompareGe => {
            match (l, r) {
                (C::Number(a), C::Number(b)) => C::Boolean(match op {
                    BinaryOp::CompareLt => a < b,
                    BinaryOp::CompareLe => a <= b,
                    BinaryOp::CompareGt => a > b,
                    _ => a >= b,
                }),
                _ => C::Unknown,
            }
        }
        BinaryOp::And => {
            if l.is_truthful() {
                r.clone()
            } else {
                l.clone()
            }
        }
        BinaryOp::Or => {
            if l.is_truthful() {
                l.clone()
            } else {
                r.clone()
            }
        }
    }
}

pub fn build_table_constant_map<'a>(a: &mut Analysis<'a>, root: &'a Block) {
    struct Tracker {
        escaped: HashSet<LocalId, IdBuild>,
    }
    impl Tracker {
        fn mark(&mut self, mut e: &Expr) {
            loop {
                match &e.kind {
                    ExprKind::Local { local, .. } => {
                        self.escaped.insert(*local);
                        return;
                    }
                    ExprKind::Group(i)
                    | ExprKind::TypeAssertion { expr: i, .. }
                    | ExprKind::Instantiate(i) => e = i,
                    ExprKind::IfElse {
                        then_expr,
                        else_expr,
                        ..
                    } => {
                        self.mark(then_expr);
                        e = else_expr;
                    }
                    ExprKind::Binary {
                        op: BinaryOp::And | BinaryOp::Or,
                        left,
                        right,
                    } => {
                        self.mark(left);
                        e = right;
                    }
                    _ => return,
                }
            }
        }

        fn mark_index(&mut self, e: &Expr) {
            match &e.kind {
                ExprKind::IndexName { expr, .. } | ExprKind::IndexExpr { expr, .. } => {
                    self.mark(expr)
                }
                _ => {}
            }
        }

        fn mark_binary(&mut self, l: &Expr, r: &Expr, op: BinaryOp) {
            if matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Sub
                    | BinaryOp::Mul
                    | BinaryOp::Div
                    | BinaryOp::FloorDiv
                    | BinaryOp::Mod
                    | BinaryOp::Pow
                    | BinaryOp::Concat
            ) {
                self.mark(l);
                self.mark(r);
            }
        }
    }
    impl<'a> Visitor<'a> for Tracker {
        fn expr(&mut self, e: &'a Expr) -> bool {
            match &e.kind {
                ExprKind::Call {
                    func,
                    args,
                    is_self,
                    ..
                } => {
                    for arg in args {
                        self.mark(arg);
                    }
                    if *is_self {
                        self.mark_index(func);
                    }
                }
                ExprKind::Table(items) => {
                    for it in items {
                        if let Some(k) = &it.key {
                            self.mark(k);
                        }
                        self.mark(&it.value);
                    }
                }
                ExprKind::Binary { op, left, right } => self.mark_binary(left, right, *op),
                ExprKind::IndexExpr { index, .. } => self.mark(index),
                _ => {}
            }
            true
        }

        fn stat(&mut self, s: &'a Stat) -> bool {
            match &s.kind {
                StatKind::Local { vars, values, .. } => {
                    for v in values.iter().take(vars.len()) {
                        self.mark(v);
                    }
                }
                StatKind::Assign { vars, values } => {
                    for v in values {
                        self.mark(v);
                    }
                    for v in vars {
                        self.mark_index(v);
                    }
                }
                StatKind::CompoundAssign { op, var, value } => {
                    self.mark_index(var);
                    self.mark_binary(var, value, *op);
                }
                StatKind::Function { name, .. } => self.mark_index(name),
                StatKind::ForIn { values, .. } => {
                    for v in values {
                        self.mark(v);
                    }
                }
                StatKind::Return(list) => {
                    for v in list {
                        self.mark(v);
                    }
                }
                _ => {}
            }
            true
        }
    }
    let mut t = Tracker {
        escaped: HashSet::default(),
    };
    visit_block(&mut t, root);
    for (i, v) in a.variables.iter().enumerate() {
        if !v.exists || v.written {
            continue;
        }
        let Some(init) = v.init.and_then(Init::as_expr) else {
            continue;
        };
        if !matches!(unwrap_group(init).kind, ExprKind::Table(_)) {
            continue;
        }
        if !t.escaped.contains(&(i as LocalId)) {
            a.table_constants.insert(i as LocalId);
        }
    }
}

pub enum FoldRoot<'a> {
    Block(&'a Block),
    Stat(&'a Stat),
}

struct Fold<'a, 's> {
    a: &'s mut Analysis<'a>,
    constant_tables: Vec<HashMap<Rc<[u8]>, Constant>>,
    was_empty: bool,
    table_locals: IdMap<LocalId, Constant>,
    log: bool,
}

impl<'a> Fold<'a, '_> {
    fn log_expr(&mut self, key: ExprKey) {
        if self.log {
            let old = self.a.constants.get(&key).cloned();
            let absent = old.is_none();
            self.a
                .expr_changes
                .push((key, old.unwrap_or_default(), absent));
        }
    }

    fn log_local(&mut self, key: LocalId) {
        if self.log {
            let old = self.a.locstants.get(&key).cloned();
            let absent = old.is_none();
            self.a
                .local_changes
                .push((key, old.unwrap_or_default(), absent));
        }
    }

    fn record_expr(&mut self, key: ExprKey, value: &Constant) {
        match value {
            Constant::Table(_) => {}
            Constant::Unknown => {
                if !self.was_empty && self.a.constants.contains_key(&key) {
                    self.log_expr(key);
                    self.a.constants.insert(key, Constant::Unknown);
                }
            }
            _ => {
                self.log_expr(key);
                self.a.constants.insert(key, value.clone());
            }
        }
    }

    fn record_local_constant(&mut self, key: LocalId, value: &Constant) {
        match value {
            Constant::Table(_) => {}
            Constant::Unknown => {
                if !self.was_empty && self.a.locstants.contains_key(&key) {
                    self.log_local(key);
                    self.a.locstants.insert(key, Constant::Unknown);
                }
            }
            _ => {
                self.log_local(key);
                self.a.locstants.insert(key, value.clone());
            }
        }
    }

    fn record_value(&mut self, local: LocalId, value: &Constant) {
        if self.a.variables[local as usize].written {
            return;
        }
        if let Constant::Table(_) = value {
            self.a.variables[local as usize].constant = false;
            self.table_locals.insert(local, value.clone());
        } else {
            self.a.variables[local as usize].constant = !value.is_unknown();
            self.record_local_constant(local, value);
        }
    }

    fn record_local(&mut self, local: LocalId, value: &'a Expr) {
        let arg = self.analyze(value);
        if let Constant::Table(_) = arg {
            if self.a.table_constants.contains(&local) {
                self.record_value(local, &arg);
            } else {
                self.record_value(local, &Constant::Unknown);
            }
        } else {
            self.record_value(local, &arg);
        }
    }

    fn analyze(&mut self, node: &'a Expr) -> Constant {
        use Constant as C;
        let result = match &node.kind {
            ExprKind::Group(i)
            | ExprKind::Instantiate(i)
            | ExprKind::TypeAssertion { expr: i, .. } => self.analyze(i),
            ExprKind::Try(i) => {
                self.analyze(i);
                C::Unknown
            }
            ExprKind::Nil => C::Nil,
            ExprKind::Bool(b) => C::Boolean(*b),
            ExprKind::Number(n) => C::Number(*n),
            ExprKind::Integer(l) => C::Integer(*l),
            ExprKind::String(s) => C::String(s.clone()),
            ExprKind::Local { local, .. } => {
                if let Some(c) = self.a.locstants.get(local) {
                    c.clone()
                } else {
                    self.table_locals.get(local).cloned().unwrap_or(C::Unknown)
                }
            }
            ExprKind::Global(_) | ExprKind::Varargs => C::Unknown,
            ExprKind::Call { func, args, .. } => {
                self.analyze(func);
                let bfid = if self.a.builtins_fold {
                    self.a.builtins.get(&(node as ExprKey)).copied()
                } else {
                    None
                };
                match bfid {
                    Some(id) if id != LBF_NONE as i32 => {
                        let mut values = Vec::with_capacity(args.len());
                        let mut can_fold = true;
                        for arg in args {
                            let ac = self.analyze(arg);
                            if matches!(ac, C::Unknown | C::Table(_)) {
                                can_fold = false;
                            } else {
                                values.push(ac);
                            }
                        }
                        if can_fold {
                            fold_builtin(id, &values)
                        } else {
                            C::Unknown
                        }
                    }
                    _ => {
                        for arg in args {
                            self.analyze(arg);
                        }
                        C::Unknown
                    }
                }
            }
            ExprKind::IndexName { expr, index, .. } => {
                let value = self.analyze(expr);
                match value {
                    C::Table(t) => self
                        .constant_tables
                        .get(t)
                        .and_then(|p| p.get(index.as_bytes()))
                        .cloned()
                        .unwrap_or(C::Unknown),
                    C::Vector(v) => match &**index {
                        "x" | "X" => C::Number(v[0] as f64),
                        "y" | "Y" => C::Number(v[1] as f64),
                        "z" | "Z" => C::Number(v[2] as f64),
                        _ => C::Unknown,
                    },
                    _ => {
                        if self.a.builtins_fold_library_k
                            && let ExprKind::Global(g) = &expr.kind
                            && &**g == "math"
                        {
                            fold_builtin_math(index)
                        } else {
                            C::Unknown
                        }
                    }
                }
            }
            ExprKind::IndexExpr { expr, index } => {
                let index_val = self.analyze(index);
                let table_val = self.analyze(expr);
                match (table_val, index_val) {
                    (C::Table(t), C::String(s)) if !s.is_empty() => self
                        .constant_tables
                        .get(t)
                        .and_then(|p| p.get(&*s))
                        .cloned()
                        .unwrap_or(C::Unknown),
                    _ => C::Unknown,
                }
            }
            ExprKind::Function(f) => {
                self.block(&f.body);
                C::Unknown
            }
            ExprKind::Table(items) => {
                let mut props: HashMap<Rc<[u8]>, Constant> = HashMap::new();
                for it in items {
                    let value = self.analyze(&it.value);
                    if let Some(k) = &it.key {
                        let key = self.analyze(k);
                        if let C::String(s) = key
                            && !matches!(value, C::Unknown | C::Table(_))
                            && !s.is_empty()
                        {
                            props.insert(s, value);
                        }
                    }
                }
                if props.len() == items.len() {
                    self.constant_tables.push(props);
                    C::Table(self.constant_tables.len() - 1)
                } else {
                    C::Unknown
                }
            }
            ExprKind::Unary { op, expr } => {
                let arg = self.analyze(expr);
                if arg.is_unknown() {
                    C::Unknown
                } else {
                    fold_unary(*op, &arg)
                }
            }
            ExprKind::Binary { op, left, right } => {
                let la = self.analyze(left);
                let ra = self.analyze(right);
                if la.is_unknown() {
                    C::Unknown
                } else {
                    fold_binary(*op, &la, &ra)
                }
            }
            ExprKind::IfElse {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                let c = self.analyze(cond);
                let t = self.analyze(then_expr);
                let f = self.analyze(else_expr);
                if c.is_unknown() {
                    C::Unknown
                } else if c.is_truthful() {
                    t
                } else {
                    f
                }
            }
            ExprKind::InterpString { strings, exprs } => {
                let mut parts = Vec::with_capacity(exprs.len());
                let mut only_constant = true;
                for e in exprs {
                    match self.analyze(e) {
                        C::String(s) => parts.push(s),
                        _ => only_constant = false,
                    }
                }
                if only_constant {
                    let total: usize = strings.iter().map(|s| s.len()).sum::<usize>()
                        + parts.iter().map(|s| s.len()).sum::<usize>();
                    if total > FOLD_STRING_LIMIT {
                        C::Unknown
                    } else {
                        let mut out = Vec::with_capacity(total);
                        for (i, s) in strings.iter().enumerate() {
                            out.extend_from_slice(s);
                            if let Some(p) = parts.get(i) {
                                out.extend_from_slice(p);
                            }
                        }
                        C::String(Rc::from(out))
                    }
                } else {
                    C::Unknown
                }
            }
        };
        self.record_expr(node as ExprKey, &result);
        result
    }

    fn visit(&mut self, e: &'a Expr) {
        if let ExprKind::IfElse {
            cond,
            cond_local: Some(l),
            ..
        } = &e.kind
        {
            self.record_local(*l, cond);
        }
        self.analyze(e);
    }

    fn block(&mut self, b: &'a Block) {
        for s in &b.body {
            self.stat(s);
        }
    }

    fn stat(&mut self, s: &'a Stat) {
        match &s.kind {
            StatKind::Block(b) => self.block(b),
            StatKind::If {
                cond,
                then_body,
                else_body,
                cond_local,
            } => {
                match cond_local {
                    Some(l) => self.record_local(*l, cond),
                    None => self.visit(cond),
                }
                self.block(then_body);
                if let Some(e) = else_body {
                    self.stat(e);
                }
            }
            StatKind::While { cond, body, .. } => {
                self.visit(cond);
                self.block(body);
            }
            StatKind::Repeat { body, cond } => {
                self.block(body);
                self.visit(cond);
            }
            StatKind::Return(list) => {
                for e in list {
                    self.visit(e);
                }
            }
            StatKind::Expr(e) => self.visit(e),
            StatKind::Local { vars, values, .. } => {
                for (&v, e) in vars.iter().zip(values.iter()) {
                    self.record_local(v, e);
                }
                if vars.len() > values.len() {
                    let mult = values.last().is_some_and(|e| {
                        matches!(e.kind, ExprKind::Call { .. } | ExprKind::Varargs)
                    });
                    if !mult {
                        for &v in &vars[values.len()..] {
                            self.record_value(v, &Constant::Nil);
                        }
                    }
                } else {
                    for e in &values[vars.len()..] {
                        self.analyze(e);
                    }
                }
            }
            StatKind::For {
                from,
                to,
                step,
                body,
                ..
            } => {
                self.visit(from);
                self.visit(to);
                if let Some(step) = step {
                    self.visit(step);
                }
                self.block(body);
            }
            StatKind::ForIn { values, body, .. } => {
                for e in values {
                    self.visit(e);
                }
                self.block(body);
            }
            StatKind::Assign { vars, values } => {
                for e in vars {
                    self.visit(e);
                }
                for e in values {
                    self.visit(e);
                }
            }
            StatKind::CompoundAssign { var, value, .. } => {
                self.visit(var);
                self.visit(value);
            }
            StatKind::Function { name, func } => {
                self.visit(name);
                self.block(&func.body);
            }
            StatKind::LocalFunction { func, .. } => self.block(&func.body),
            StatKind::Break | StatKind::Continue | StatKind::TypeOnly { .. } => {}
        }
    }
}

pub fn fold_constants<'a>(a: &mut Analysis<'a>, root: FoldRoot<'a>, log: bool) {
    let was_empty = a.constants.is_empty() && a.locstants.is_empty();
    let mut fold = Fold {
        a,
        constant_tables: Vec::new(),
        was_empty,
        table_locals: IdMap::default(),
        log,
    };
    match root {
        FoldRoot::Block(b) => fold.block(b),
        FoldRoot::Stat(s) => fold.stat(s),
    }
}

pub fn undo_changes(a: &mut Analysis) {
    let exprs = std::mem::take(&mut a.expr_changes);
    for (key, old, absent) in exprs.iter().rev() {
        if *absent {
            if let Some(c) = a.constants.get_mut(key) {
                *c = Constant::Unknown;
            }
        } else {
            a.constants.insert(*key, old.clone());
        }
    }
    a.expr_changes = exprs;
    let locals = std::mem::take(&mut a.local_changes);
    for (key, old, absent) in locals.iter().rev() {
        if *absent {
            if let Some(c) = a.locstants.get_mut(key) {
                *c = Constant::Unknown;
            }
        } else {
            a.locstants.insert(*key, old.clone());
        }
    }
    a.local_changes = locals;
}

pub fn predict_table_shapes<'a>(a: &mut Analysis<'a>, root: &'a Block) {
    struct V<'a> {
        shapes: IdMap<ExprKey, TableShape>,

        tables: IdMap<LocalId, ExprKey>,
        fields: HashSet<(ExprKey, &'a str)>,
        loops: IdMap<LocalId, u32>,
    }
    fn table_hint(e: &Expr) -> Option<&Expr> {
        match &e.kind {
            ExprKind::Table(_) => Some(e),
            ExprKind::Call {
                func,
                args,
                is_self: false,
                ..
            } if args.len() == 2 => match (&func.kind, &args[0].kind) {
                (ExprKind::Global(g), ExprKind::Table(_)) if &**g == "setmetatable" => {
                    Some(&args[0])
                }
                _ => None,
            },
            _ => None,
        }
    }
    impl<'a> V<'a> {
        fn assign(&mut self, var: &'a Expr) {
            match &var.kind {
                ExprKind::IndexName { expr, index, .. } => {
                    if let ExprKind::Local { local, .. } = &expr.kind
                        && let Some(&t) = self.tables.get(local)
                        && self.fields.insert((t, index))
                    {
                        self.shapes.entry(t).or_default().hash_size += 1;
                    }
                }
                ExprKind::IndexExpr { expr, index } => {
                    let ExprKind::Local { local, .. } = &expr.kind else {
                        return;
                    };
                    let Some(&t) = self.tables.get(local) else {
                        return;
                    };
                    match &index.kind {
                        ExprKind::Number(n) => {
                            let shape = self.shapes.entry(t).or_default();
                            if *n == (shape.array_size + 1) as f64 {
                                shape.array_size += 1;
                            }
                        }
                        ExprKind::Local { local: iter, .. } => {
                            if let Some(&bound) = self.loops.get(iter) {
                                let shape = self.shapes.entry(t).or_default();
                                if shape.array_size == 0 {
                                    shape.array_size = bound;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    impl<'a> Visitor<'a> for V<'a> {
        fn stat(&mut self, s: &'a Stat) -> bool {
            match &s.kind {
                StatKind::Local { vars, values, .. } => {
                    if vars.len() == 1
                        && values.len() == 1
                        && let Some(t) = table_hint(&values[0])
                        && matches!(&t.kind, ExprKind::Table(items) if items.is_empty())
                    {
                        self.tables.insert(vars[0], t as ExprKey);
                    }
                    true
                }
                StatKind::Assign { vars, values } => {
                    for v in vars {
                        self.assign(v);
                    }
                    for v in values {
                        visit_expr(self, v);
                    }
                    false
                }
                StatKind::Function { name, func } => {
                    self.assign(name);
                    visit_function(self, func);
                    false
                }
                StatKind::For {
                    var,
                    from,
                    to,
                    step,
                    ..
                } => {
                    if let (ExprKind::Number(f), ExprKind::Number(t), None) =
                        (&from.kind, &to.kind, step)
                        && *f == 1.0
                        && *t >= 1.0
                        && *t <= 16.0
                    {
                        self.loops.insert(*var, *t as u32);
                    }
                    true
                }
                _ => true,
            }
        }
    }
    let mut v = V {
        shapes: IdMap::default(),
        tables: IdMap::default(),
        fields: HashSet::new(),
        loops: IdMap::default(),
    };
    visit_block(&mut v, root);
    a.table_shapes = v.shapes;
}

fn parallel_add_sat(x: u64, y: u64) -> u64 {
    let r = x.wrapping_add(y);
    let s = r & 0x8080808080808080;

    (r ^ s) | (s - (s >> 7))
}

fn parallel_mul_sat(a: u64, b: i32) -> u64 {
    let bs = if b < 127 { b as u64 } else { 127 };
    let l = bs.wrapping_mul(a & 0x007f007f007f007f);
    let h = bs.wrapping_mul((a >> 8) & 0x007f007f007f007f);
    let ls = l.wrapping_add(0x7f807f807f807f80);
    let hs = h.wrapping_add(0x7f807f807f807f80);
    let s = (hs & 0x8000800080008000) | ((ls & 0x8000800080008000) >> 8);
    let r = ((h & 0x007f007f007f007f) << 8) | (l & 0x007f007f007f007f);
    r | (s - (s >> 7))
}

const K_LITERAL: u64 = !0;

#[derive(Clone, Copy, Default)]
struct Cost {
    model: u64,
    constant: u64,
}

impl Cost {
    fn new(cost: i32, constant: u64) -> Cost {
        Cost {
            model: if cost < 0x7f { cost as u64 } else { 0x7f },
            constant,
        }
    }

    fn of(cost: i32) -> Cost {
        Cost::new(cost, 0)
    }

    fn add(self, o: Cost) -> Cost {
        Cost {
            model: parallel_add_sat(self.model, o.model),
            constant: 0,
        }
    }

    fn mul(self, o: i32) -> Cost {
        Cost {
            model: parallel_mul_sat(self.model, o),
            constant: 0,
        }
    }

    fn fold(x: Cost, y: Cost) -> Cost {
        let newmodel = parallel_add_sat(x.model, y.model);
        let newconstant = x.constant & y.constant;
        let extra = if newconstant == K_LITERAL {
            0
        } else {
            1 | (0x0101010101010101 & newconstant)
        };
        Cost {
            model: parallel_add_sat(newmodel, extra),
            constant: newconstant,
        }
    }
}

struct CostVisitor<'x, 'a> {
    a: &'x Analysis<'a>,
    vars: IdMap<LocalId, u64>,
    result: Cost,
}

impl<'a> CostVisitor<'_, 'a> {
    fn model(&mut self, node: &'a Expr) -> Cost {
        if self.a.constants.contains_key(&(node as ExprKey)) {
            return Cost::new(0, K_LITERAL);
        }
        match &node.kind {
            ExprKind::Group(i)
            | ExprKind::TypeAssertion { expr: i, .. }
            | ExprKind::Instantiate(i) => self.model(i),
            ExprKind::Try(i) => self.model(i).add(Cost::of(4)),
            ExprKind::Nil
            | ExprKind::Bool(_)
            | ExprKind::Number(_)
            | ExprKind::String(_)
            | ExprKind::Integer(_) => Cost::new(0, K_LITERAL),
            ExprKind::Local { local, .. } => {
                Cost::new(0, self.vars.get(local).copied().unwrap_or(0))
            }
            ExprKind::Global(_) => Cost::of(1),
            ExprKind::Varargs => Cost::of(3),
            ExprKind::Call { func, args, .. } => {
                let builtin = self
                    .a
                    .builtins
                    .get(&(node as ExprKey))
                    .is_some_and(|&b| b != LBF_NONE as i32);
                let builtin_short = builtin && args.len() <= 3;
                let mut cost = Cost::of(if builtin { 2 } else { 3 });
                if !builtin {
                    cost = cost.add(self.model(func));
                }
                for arg in args {
                    let ac = self.model(arg);
                    cost = cost.add(if ac.model == 0 && !builtin_short {
                        Cost::of(1)
                    } else {
                        ac
                    });
                }
                cost
            }
            ExprKind::IndexName { expr, .. } => self.model(expr).add(Cost::of(1)),
            ExprKind::IndexExpr { expr, index } => {
                let l = self.model(expr);
                let r = self.model(index);
                l.add(r).add(Cost::of(1))
            }
            ExprKind::Function(_) => Cost::of(10),
            ExprKind::Table(items) => {
                let mut cost = Cost::of(10);
                for it in items {
                    if let Some(k) = &it.key {
                        cost = cost.add(self.model(k));
                    }
                    cost = cost.add(self.model(&it.value));
                    cost = cost.add(Cost::of(1));
                }
                cost
            }
            ExprKind::Unary { expr, .. } => {
                let e = self.model(expr);
                Cost::fold(e, Cost::new(0, K_LITERAL))
            }
            ExprKind::Binary { left, right, .. } => {
                let l = self.model(left);
                let r = self.model(right);
                Cost::fold(l, r)
            }
            ExprKind::IfElse {
                cond,
                then_expr,
                else_expr,
                cond_local,
            } => {
                let c = self.model(cond);
                if let Some(l) = cond_local
                    && c.constant != 0
                {
                    self.vars.insert(*l, c.constant);
                }
                let t = self.model(then_expr);
                let f = self.model(else_expr);
                c.add(t).add(f).add(Cost::of(2))
            }
            ExprKind::InterpString { exprs, .. } => {
                let mut cost = Cost::of(3);
                for e in exprs {
                    cost = cost.add(self.model(e));
                }
                cost
            }
        }
    }

    fn assign(&mut self, e: &Expr) {
        if let ExprKind::Local { local, .. } = &e.kind
            && let Some(i) = self.vars.get_mut(local)
        {
            *i = 0;
        }
    }

    fn looped(&mut self, body: &'a Block, iter: Cost, factor: i32) {
        let before = self.result;
        self.result = Cost::default();
        visit_block(self, body);
        self.result = before.add(self.result.add(iter).mul(factor));
    }

    fn number(&self, e: &Expr) -> Option<f64> {
        match self.a.constants.get(&(e as ExprKey)) {
            Some(Constant::Number(n)) => Some(*n),
            _ => None,
        }
    }
}

impl<'a> Visitor<'a> for CostVisitor<'_, 'a> {
    fn expr(&mut self, e: &'a Expr) -> bool {
        let c = self.model(e);
        self.result = self.result.add(c);
        false
    }

    fn function(&mut self, _f: &'a Rc<Function>) -> bool {
        self.result = self.result.add(Cost::of(10));
        false
    }

    fn block(&mut self, b: &'a Block) -> bool {
        for s in &b.body {
            visit_stat(self, s);
            if self.a.always_terminates(s) {
                break;
            }
        }
        false
    }

    fn stat(&mut self, s: &'a Stat) -> bool {
        match &s.kind {
            StatKind::For {
                from,
                to,
                step,
                body,
                ..
            } => {
                let f = self.model(from);
                self.result = self.result.add(f);
                let t = self.model(to);
                self.result = self.result.add(t);
                if let Some(step) = step {
                    let c = self.model(step);
                    self.result = self.result.add(c);
                }
                let mut trip = -1;
                if let (Some(a), Some(b)) = (self.number(from), self.number(to)) {
                    let stepv = match step {
                        Some(st) => self.number(st),
                        None => Some(1.0),
                    };
                    if let Some(st) = stepv {
                        trip = get_trip_count(a, b, st);
                    }
                }
                self.looped(body, Cost::of(1), if trip < 0 { 3 } else { trip });
                false
            }
            StatKind::ForIn { values, body, .. } => {
                for v in values {
                    let c = self.model(v);
                    self.result = self.result.add(c);
                }
                self.looped(body, Cost::of(1), 3);
                false
            }
            StatKind::While {
                cond,
                body,
                cond_local,
            } => {
                let c = self.model(cond);
                if let Some(l) = cond_local
                    && c.constant != 0
                {
                    self.vars.insert(*l, c.constant);
                }
                self.looped(body, c, 3);
                false
            }
            StatKind::Repeat { body, cond } => {
                let c = self.model(cond);
                self.looped(body, c, 3);
                false
            }
            StatKind::If {
                cond,
                then_body,
                else_body,
                cond_local,
            } => {
                if let Some(l) = cond_local {
                    let arg = self.model(cond);
                    if arg.constant != 0 {
                        self.vars.insert(*l, arg.constant);
                    }
                }
                if self.a.is_constant_false(cond) {
                    if let Some(e) = else_body {
                        visit_stat(self, e);
                    }
                    return false;
                }
                if self.a.is_constant_true(cond) {
                    visit_block(self, then_body);
                    return false;
                }
                let extra = 1 + i32::from(
                    else_body
                        .as_ref()
                        .is_some_and(|e| !matches!(e.kind, StatKind::If { .. })),
                );
                self.result = self.result.add(Cost::of(extra));
                true
            }
            StatKind::Local { vars, values, .. } => {
                for (i, v) in values.iter().enumerate() {
                    let arg = self.model(v);
                    if arg.constant != 0
                        && let Some(&l) = vars.get(i)
                    {
                        self.vars.insert(l, arg.constant);
                    }
                    self.result = self.result.add(arg);
                }
                false
            }
            StatKind::Assign { vars, values } => {
                for v in vars {
                    self.assign(v);
                }
                for i in 0..vars.len().max(values.len()) {
                    let mut ac = Cost::default();
                    if let Some(v) = vars.get(i) {
                        let c = self.model(v);
                        ac = ac.add(c);
                    }
                    if let Some(v) = values.get(i) {
                        let c = self.model(v);
                        ac = ac.add(c);
                    }
                    self.result = self
                        .result
                        .add(if ac.model == 0 { Cost::of(1) } else { ac });
                }
                false
            }
            StatKind::CompoundAssign { var, .. } => {
                self.assign(var);
                let extra = if matches!(var.kind, ExprKind::Local { .. }) {
                    1
                } else {
                    2
                };
                self.result = self.result.add(Cost::of(extra));
                true
            }
            StatKind::Break | StatKind::Continue => {
                self.result = self.result.add(Cost::of(1));
                false
            }
            _ => true,
        }
    }
}

pub fn model_cost<'a>(a: &Analysis<'a>, root: &'a Block, vars: &[LocalId]) -> u64 {
    let mut v = CostVisitor {
        a,
        vars: IdMap::default(),
        result: Cost::default(),
    };
    for (i, &l) in vars.iter().take(7).enumerate() {
        v.vars.insert(l, 0xffu64 << (i * 8 + 8));
    }
    visit_block(&mut v, root);
    v.result.model
}

pub fn compute_cost(model: u64, vars_const: &[bool]) -> i32 {
    let mut cost = (model & 0x7f) as i32;
    if cost == 0x7f {
        return cost;
    }
    for (i, &c) in vars_const.iter().take(7).enumerate() {
        if c {
            cost -= ((model >> (i * 8 + 8)) & 0x7f) as i32;
        }
    }
    cost
}

pub fn get_trip_count(from: f64, to: f64, step: f64) -> i32 {
    let int_of = |v: f64| {
        if (-32767.0..=32767.0).contains(&v) && (v as i32) as f64 == v {
            Some(v as i32)
        } else {
            None
        }
    };
    let (Some(fromi), Some(toi), Some(stepi)) = (int_of(from), int_of(to), int_of(step)) else {
        return -1;
    };
    if stepi == 0 {
        return -1;
    }
    if (stepi < 0 && toi > fromi) || (stepi > 0 && toi < fromi) {
        return 0;
    }
    (toi - fromi) / stepi + 1
}

pub fn contains_try(block: &Block) -> bool {
    struct Find(bool);
    impl<'a> Visitor<'a> for Find {
        fn expr(&mut self, e: &'a Expr) -> bool {
            if matches!(e.kind, ExprKind::Try(_)) {
                self.0 = true;
            }
            !self.0
        }
    }
    let mut find = Find(false);
    visit_block(&mut find, block);
    find.0
}
