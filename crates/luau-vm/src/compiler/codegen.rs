use std::rc::Rc;

use super::CompileOptions;
use super::analysis::*;
use super::ast::*;
use super::builder::{Builder, JumpOverflow};
use super::lexer::{Location, Position};
use crate::bytecode::*;

const INVALID_REG: u8 = 255;
const MAX_REGISTERS: u32 = 255;
const MAX_UPVALUES: usize = 200;
const MAX_LOCALS: usize = 200;
const MAX_INSTRUCTIONS: usize = 1 << 30;
const NO_ALLOC_PC: u32 = u32::MAX;

const INLINE_THRESHOLD: i32 = 25;
const INLINE_THRESHOLD_MAX_BOOST: i32 = 300;
const INLINE_DEPTH: usize = 5;
const UNROLL_THRESHOLD: i32 = 25;
const UNROLL_THRESHOLD_MAX_BOOST: i32 = 300;

const CONSTANT_LIMIT: &str = "Exceeded constant limit; simplify the code to compile";
const JUMP_LIMIT: &str = "Exceeded jump distance limit; simplify the code to compile";

pub struct CompileError {
    pub location: Location,
    pub message: String,
}

type CResult<T> = Result<T, CompileError>;

fn raise<T>(location: Location, message: impl Into<String>) -> CResult<T> {
    Err(CompileError {
        location,
        message: message.into(),
    })
}

#[derive(Clone, Copy, Default)]
struct LocalState {
    reg: u8,
    allocated: bool,
    captured: bool,
    reused: bool,
    debugpc: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ReturnKind {
    #[default]
    None,
    Expression,
    Parameter,
    Local,
    Unknown,
}

#[derive(Default)]
struct FunctionInfo {
    id: u32,
    upvals: Vec<LocalId>,
    cost_model: u64,
    stack_size: u32,
    can_inline: bool,
    returns_one: bool,
    return_kind: ReturnKind,
    return_local: Option<LocalId>,
    return_local_captured: bool,
}

#[derive(Clone, Copy)]
enum LoopJumpKind {
    Break,
    Continue,
}

struct Loop<'a> {
    local_offset: usize,
    local_offset_continue: usize,
    continue_used: Option<&'a Stat>,
}

struct InlineFrame<'a> {
    func: &'a Rc<Function>,
    local_offset: usize,
    target: u8,
    target_count: u8,
    result_local: Option<LocalId>,
    return_jumps: Vec<usize>,
}

struct InlineArg<'a> {
    local: LocalId,
    reg: u8,
    value: Constant,
    allocpc: u32,
    init: Option<Init<'a>>,
}

#[derive(Clone, Copy)]
struct FreeLocal {
    reg: u8,
    local: LocalState,
    ast_local: LocalId,
    is_argument: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LValueKind {
    Local,
    Upvalue,
    Global,
    IndexName,
    IndexNumber,
    IndexExpr,
}

#[derive(Clone)]
struct LValue {
    kind: LValueKind,
    reg: u8,
    upval: u8,
    index: u8,
    number: u8,
    name: Rc<[u8]>,
    location: Location,
}

impl LValue {
    fn new(kind: LValueKind, location: Location) -> LValue {
        LValue {
            kind,
            reg: 0,
            upval: 0,
            index: 0,
            number: 0,
            name: Rc::from(&b""[..]),
            location,
        }
    }
}

struct Assignment {
    lvalue: LValue,
    conflict_reg: u8,
    value_reg: u8,
}

struct Exports {
    local: LocalId,
    exported_table_cid: i32,
    has_exports: bool,
    has_type_exports: bool,
    has_module_return: bool,
}

impl Exports {
    fn is_empty(&self, a: &Analysis) -> bool {
        !self.has_exports && a.exported_functions.is_empty() && a.exported_variables.is_empty()
    }
}

pub struct Compiler<'a> {
    bc: Builder,
    opt: u8,
    debug_level: u8,
    coverage_level: u8,
    pub a: Analysis<'a>,
    ast_locals: &'a [Local],
    export_name: Name,
    vector: VectorOptions,
    disabled_builtins: Vec<i32>,

    functions: IdMap<u32, FunctionInfo>,
    locals: Vec<LocalState>,

    reg_top: u32,
    stack_size: u32,
    arg_count: usize,
    has_loops: bool,
    current_function: Option<&'a Function>,
    block_depth: usize,

    local_stack: Vec<LocalId>,
    reg_captured: [bool; 256],
    active_locals: usize,

    upvals: Vec<LocalId>,
    loop_jumps: Vec<(LoopJumpKind, usize)>,
    loops: Vec<Loop<'a>>,
    inline_frames: Vec<InlineFrame<'a>>,

    local_uses: [i32; 256],
    free_local_regs: Vec<FreeLocal>,
    exports: Exports,
}

fn hash8(s: &[u8]) -> u8 {
    crate::string::hash(s) as u8
}

fn encode_hash_size(size: u32) -> u8 {
    if size == 0 {
        return 0;
    }
    let mut log2 = 0;
    while (1u32 << log2) < size {
        log2 += 1;
    }
    (log2 + 1) as u8
}

fn arith_op(op: BinaryOp, k: bool) -> u8 {
    match op {
        BinaryOp::Add => {
            if k {
                LOP_ADDK
            } else {
                LOP_ADD
            }
        }
        BinaryOp::Sub => {
            if k {
                LOP_SUBK
            } else {
                LOP_SUB
            }
        }
        BinaryOp::Mul => {
            if k {
                LOP_MULK
            } else {
                LOP_MUL
            }
        }
        BinaryOp::Div => {
            if k {
                LOP_DIVK
            } else {
                LOP_DIV
            }
        }
        BinaryOp::FloorDiv => {
            if k {
                LOP_IDIVK
            } else {
                LOP_IDIV
            }
        }
        BinaryOp::Mod => {
            if k {
                LOP_MODK
            } else {
                LOP_MOD
            }
        }
        BinaryOp::Pow => {
            if k {
                LOP_POWK
            } else {
                LOP_POW
            }
        }
        _ => unreachable!(),
    }
}

fn jump_compare_op(op: BinaryOp, not: bool) -> u8 {
    match op {
        BinaryOp::CompareNe => {
            if not {
                LOP_JUMPIFEQ
            } else {
                LOP_JUMPIFNOTEQ
            }
        }
        BinaryOp::CompareEq => {
            if not {
                LOP_JUMPIFNOTEQ
            } else {
                LOP_JUMPIFEQ
            }
        }
        BinaryOp::CompareLt | BinaryOp::CompareGt => {
            if not {
                LOP_JUMPIFNOTLT
            } else {
                LOP_JUMPIFLT
            }
        }
        BinaryOp::CompareLe | BinaryOp::CompareGe => {
            if not {
                LOP_JUMPIFNOTLE
            } else {
                LOP_JUMPIFLE
            }
        }
        _ => unreachable!(),
    }
}

fn escape_and_append(out: &mut Vec<u8>, s: &[u8]) {
    for &c in s {
        out.push(c);
        if c == b'%' {
            out.push(b'%');
        }
    }
}

fn unroll_concats(args: &mut Vec<&Expr>) {
    loop {
        let last = *args.last().unwrap();
        let ExprKind::Binary {
            op: BinaryOp::Concat,
            left,
            right,
        } = &last.kind
        else {
            break;
        };
        *args.last_mut().unwrap() = left;
        args.push(right);
    }
}

fn is_stat_break(b: &Block) -> bool {
    b.body.len() == 1 && matches!(b.body[0].kind, StatKind::Break)
}

fn extract_continue(b: &Block) -> Option<&Stat> {
    if b.body.len() == 1 && matches!(b.body[0].kind, StatKind::Continue) {
        Some(&b.body[0])
    } else {
        None
    }
}

fn past(position: Position, end: Position) -> bool {
    position.line > end.line || (position.line == end.line && position.column > end.column)
}

struct RegisterUse<'x> {
    locals: &'x [LocalState],
    reg: u8,
    used: bool,
}

impl<'a> Visitor<'a> for RegisterUse<'_> {
    fn expr(&mut self, e: &'a Expr) -> bool {
        if let ExprKind::Local { local, .. } = &e.kind {
            let l = self.locals[*local as usize];
            if l.allocated && l.reg == self.reg {
                self.used = true;
            }
            return !self.used;
        }
        true
    }
}

impl<'a> Compiler<'a> {
    fn new(chunk: &'a Chunk, options: &CompileOptions) -> Compiler<'a> {
        let export_local = chunk.locals.len() as LocalId;
        Compiler {
            bc: Builder::new(options.debug_level),
            opt: options.optimization_level,
            debug_level: options.debug_level,
            coverage_level: options.coverage_level,
            a: Analysis::new(chunk.locals.len() + 1, &options.mutable_globals),
            ast_locals: &chunk.locals,
            export_name: Rc::from("__EXP"),
            vector: VectorOptions {
                lib: options.vector_lib.clone(),
                ctor: options.vector_ctor.clone(),
            },
            disabled_builtins: Vec::new(),
            functions: IdMap::default(),
            locals: vec![LocalState::default(); chunk.locals.len() + 1],
            reg_top: 0,
            stack_size: 0,
            arg_count: 0,
            has_loops: false,
            current_function: None,
            block_depth: 0,
            local_stack: Vec::with_capacity(16),
            reg_captured: [false; 256],
            active_locals: 0,
            upvals: Vec::with_capacity(16),
            loop_jumps: Vec::new(),
            loops: Vec::new(),
            inline_frames: Vec::new(),
            local_uses: [0; 256],
            free_local_regs: Vec::new(),
            exports: Exports {
                local: export_local,
                exported_table_cid: -1,
                has_exports: false,
                has_type_exports: false,
                has_module_return: false,
            },
        }
    }

    fn local_name(&self, l: LocalId) -> &Name {
        if l == self.exports.local {
            &self.export_name
        } else {
            &self.ast_locals[l as usize].name
        }
    }

    fn local_location(&self, l: LocalId) -> Location {
        if l == self.exports.local {
            Location::default()
        } else {
            self.ast_locals[l as usize].location
        }
    }

    fn is_exported(&self, l: LocalId) -> bool {
        l != self.exports.local && self.ast_locals[l as usize].is_exported
    }

    fn cur_fn(&self) -> &'a Function {
        self.current_function.unwrap()
    }

    fn check_constant(&self, cid: i32, location: Location) -> CResult<i32> {
        if cid < 0 {
            raise(location, CONSTANT_LIMIT)
        } else {
            Ok(cid)
        }
    }

    fn get_local_reg(&self, local: LocalId) -> i32 {
        let l = self.locals[local as usize];
        if l.allocated { l.reg as i32 } else { -1 }
    }

    fn get_upval(&mut self, local: LocalId) -> CResult<u8> {
        if let Some(uid) = self.upvals.iter().position(|&u| u == local) {
            return Ok(uid as u8);
        }
        if self.upvals.len() >= MAX_UPVALUES {
            return raise(
                self.local_location(local),
                format!(
                    "Out of upvalue registers when trying to allocate {}: exceeded limit {}",
                    self.local_name(local),
                    MAX_UPVALUES
                ),
            );
        }
        let v = self.a.variables[local as usize];
        if v.exists && v.written {
            let l = &mut self.locals[local as usize];
            l.captured = true;
            if l.allocated {
                self.reg_captured[l.reg as usize] = true;
            }
        }
        self.upvals.push(local);
        Ok((self.upvals.len() - 1) as u8)
    }

    fn at_top_level(&self) -> bool {
        self.current_function.is_some_and(|f| f.function_depth == 0)
            && self.block_depth == 0
            && self.loops.is_empty()
    }

    fn check_exported_local(&self, local: LocalId, location: Location) -> CResult<()> {
        if self.is_exported(local) && !self.at_top_level() {
            return raise(
                location,
                "'export' may only be applied to top-level statements",
            );
        }
        Ok(())
    }

    fn ensure_export_table(&mut self, location: Location) -> CResult<()> {
        self.exports.has_exports = true;
        if self.locals[self.exports.local as usize].allocated {
            return Ok(());
        }
        let reg = self.alloc_reg(location, 1)?;
        if self.exports.exported_table_cid != -1 && self.exports.exported_table_cid < 32768 {
            self.bc
                .emit_ad(LOP_DUPTABLE, reg, self.exports.exported_table_cid as i16);
        } else {
            self.bc.emit_abc(LOP_NEWTABLE, reg, encode_hash_size(0), 0);
            self.bc.emit_aux(0);
        }
        self.push_local(self.exports.local, reg, NO_ALLOC_PC)
    }

    fn get_export_table_reg(&mut self, location: Location) -> CResult<u8> {
        let reg = self.get_local_reg(self.exports.local);
        if reg >= 0 {
            return Ok(reg as u8);
        }
        let upval = self.get_upval(self.exports.local)?;
        let reg = self.alloc_reg(location, 1)?;
        self.bc.emit_abc(LOP_GETUPVAL, reg, upval, 0);
        Ok(reg)
    }

    fn build_export_table_shape(&mut self) -> CResult<()> {
        if self.a.exported_variables.len() >= 32 {
            return Ok(());
        }
        let mut shape = Vec::new();
        let vars = self.a.exported_variables.clone();
        for local in vars {
            let name = self.local_name(local).clone();
            let key = self.bc.add_constant_string(name.as_bytes());
            if key < 0 {
                return Ok(());
            }
            let mut value = -1;
            let variable = self.a.variables[local as usize];
            if variable.constant && !variable.written {
                let cid = match variable.init.and_then(Init::as_expr) {
                    Some(init) => self.get_constant_index(init)?,
                    None => -1,
                };
                if cid < 0 {
                    return Ok(());
                }
                value = cid;
            }
            shape.push((key as u32, value));
        }
        if !shape.is_empty() {
            self.exports.exported_table_cid = self.bc.add_constant_table(shape);
        }
        Ok(())
    }

    fn emit_load_k(&mut self, target: u8, cid: i32) {
        if cid < 32768 {
            self.bc.emit_ad(LOP_LOADK, target, cid as i16);
        } else {
            self.bc.emit_ad(LOP_LOADKX, target, 0);
            self.bc.emit_aux(cid as u32);
        }
    }

    fn try_index_constant_table(&self, expr: &'a Expr, index: &str) -> Option<&'a Expr> {
        let ExprKind::Local { local, .. } = &unwrap_group(expr).kind else {
            return None;
        };
        let lv = self.a.variables[*local as usize];
        if !lv.exists || lv.written {
            return None;
        }
        let init = lv.init?;
        if !self.a.table_constants.contains(local) {
            return None;
        }
        let ExprKind::Table(items) = &unwrap_group(init.as_expr()?).kind else {
            return None;
        };
        let mut found = None;
        for item in items {
            if matches!(item.kind, TableItemKind::Record | TableItemKind::General) {
                match self
                    .a
                    .constants
                    .get(&(item.key.as_ref().unwrap() as ExprKey))
                {
                    None => found = None,
                    Some(Constant::String(s)) if !s.is_empty() && &**s == index.as_bytes() => {
                        found = Some(&item.value);
                    }
                    _ => {}
                }
            }
        }
        found
    }

    fn get_function_expr(&self, node: &'a Expr) -> Option<&'a Rc<Function>> {
        match &node.kind {
            ExprKind::Local { local, .. } => {
                let lv = self.a.variables[*local as usize];
                if !lv.exists || lv.written {
                    return None;
                }
                match lv.init? {
                    Init::Function(f) => Some(f),
                    Init::Expr(e) => self.get_function_expr(e),
                }
            }
            ExprKind::IndexName { expr, index, .. } => {
                let value = self.try_index_constant_table(expr, index)?;
                self.get_function_expr(value)
            }
            ExprKind::Group(i)
            | ExprKind::TypeAssertion { expr: i, .. }
            | ExprKind::Instantiate(i) => self.get_function_expr(i),
            ExprKind::Function(f) => Some(f),
            _ => None,
        }
    }

    fn compile_export_table(&mut self) -> CResult<()> {
        let func = self.cur_fn();
        let loc = func.location;
        let table_reg;
        if !self.exports.is_empty(&self.a) {
            self.ensure_export_table(loc)?;
            table_reg = self.get_local_reg(self.exports.local) as u8;
            let mut exported: Vec<LocalId> = self.a.exported_functions.iter().copied().collect();
            exported.sort_unstable();
            for local in exported {
                let name = self.local_name(local).clone();
                let cid = self.bc.add_constant_string(name.as_bytes());
                self.check_constant(cid, self.local_location(local))?;
                let func_reg = self.get_local_reg(local) as u8;
                self.bc
                    .emit_abc(LOP_SETTABLEKS, func_reg, table_reg, hash8(name.as_bytes()));
                self.bc.emit_aux(cid as u32);
            }
        } else {
            table_reg = self.alloc_reg(loc, 1)?;
            self.bc
                .emit_abc(LOP_NEWTABLE, table_reg, encode_hash_size(0), 0);
            self.bc.emit_aux(0);
        }
        let freeze_reg = self.alloc_reg(loc, 2)?;
        let freeze_cid = self.bc.add_constant_string(b"freeze");
        self.check_constant(freeze_cid, loc)?;
        let table_cid = self.bc.add_constant_string(b"table");
        self.check_constant(table_cid, loc)?;
        let mut fallback = true;
        if table_cid < 1024 && freeze_cid < 1024 {
            let iid = Builder::import_id(&[table_cid, freeze_cid]);
            let cid = self.bc.add_import(iid);
            if (0..32768).contains(&cid) {
                self.bc.emit_ad(LOP_GETIMPORT, freeze_reg, cid as i16);
                self.bc.emit_aux(iid);
                fallback = false;
            }
        }
        if fallback {
            self.bc
                .emit_abc(LOP_GETGLOBAL, freeze_reg, 0, hash8(b"table"));
            self.bc.emit_aux(table_cid as u32);
            self.bc
                .emit_abc(LOP_GETTABLEKS, freeze_reg, freeze_reg, hash8(b"freeze"));
            self.bc.emit_aux(freeze_cid as u32);
        }
        self.bc.emit_abc(LOP_MOVE, freeze_reg + 1, table_reg, 0);
        self.bc.emit_abc(LOP_CALL, freeze_reg, 2, 2);
        self.close_locals(0);
        self.bc.emit_abc(LOP_RETURN, freeze_reg, 2, 0);
        Ok(())
    }

    fn compile_function(&mut self, func: &'a Function, protoflags: &mut u8) -> CResult<u32> {
        self.current_function = Some(func);
        let rs = self.reg_top;
        let has_self = func.self_local.is_some();
        let nparams = has_self as usize + func.args.len();
        let fid = self.bc.begin_function(nparams as u8, func.vararg);
        if self.at_top_level() {
            self.build_export_table_shape()?;
        }
        self.set_debug_line(func.location);
        if func.vararg {
            self.bc.emit_abc(LOP_PREPVARARGS, nparams as u8, 0, 0);
        }
        let args = self.alloc_reg(func.location, nparams as u32)?;
        if let Some(s) = func.self_local {
            self.push_local(s, args, NO_ALLOC_PC)?;
        }
        for (i, &arg) in func.args.iter().enumerate() {
            self.push_local(arg, args + has_self as u8 + i as u8, NO_ALLOC_PC)?;
        }
        self.arg_count = self.local_stack.len();

        let mut terminates_early = false;
        for stat in &func.body.body {
            self.pop_stat_locals(&func.body, stat, 0);
            self.compile_stat(stat)?;
            if self.a.always_terminates(stat) {
                terminates_early = true;
                break;
            }
        }

        self.set_debug_line_end(func.body.location);
        let top = self.at_top_level();
        if !self.exports.is_empty(&self.a) && top {
            self.compile_export_table()?;
        } else if self.exports.has_type_exports && !self.exports.has_module_return && top {
            self.compile_export_table()?;
        } else if !terminates_early {
            self.close_locals(0);
            self.bc.emit_abc(LOP_RETURN, 0, 1, 0);
        }

        if self.opt >= 1 && self.debug_level >= 2 {
            self.gather_const_upvals(func)?;
        }

        self.bc
            .set_function_line_defined(func.location.begin.line + 1);
        if self.debug_level >= 1
            && let Some(name) = &func.debugname
        {
            self.bc.set_function_name(name.as_bytes());
        }
        if self.debug_level >= 2 {
            for i in 0..self.upvals.len() {
                let name = self.local_name(self.upvals[i]).clone();
                self.bc.push_debug_upval(name.as_bytes());
            }
        }
        if self.opt >= 1 {
            self.bc.fold_jumps();
        }
        if let Err(JumpOverflow) = self.bc.expand_jumps() {
            return raise(func.location, JUMP_LIMIT);
        }
        self.pop_locals(0);
        if self.bc.instruction_count() > MAX_INSTRUCTIONS {
            return raise(
                func.location,
                "Exceeded function instruction limit; split the function into parts to compile",
            );
        }
        if func.function_depth == 0 && !self.has_loops {
            *protoflags |= LPF_NATIVE_COLD;
        }
        if func.attrs.native {
            *protoflags |= LPF_NATIVE_FUNCTION;
        }
        if !self.exports.is_empty(&self.a) && func.function_depth == 0 {
            *protoflags |= LPF_USES_EXPORT;
        }
        if self.exports.has_type_exports
            && !self.exports.has_module_return
            && func.function_depth == 0
        {
            *protoflags |= LPF_USES_EXPORT;
        }
        self.bc
            .end_function(self.stack_size as u8, self.upvals.len() as u8, *protoflags);

        let mut info = FunctionInfo {
            id: fid,
            upvals: self.upvals.clone(),
            ..Default::default()
        };
        if self.opt >= 2
            && !func.vararg
            && func.self_local.is_none()
            && !self.a.getfenv_used
            && !self.a.setfenv_used
        {
            info.can_inline =
                !func.attrs.debugnoinline && !super::analysis::contains_try(&func.body);
            info.stack_size = self.stack_size;
            info.cost_model = model_cost(&self.a, &func.body, &func.args);
            if self.a.block_always_terminates(&func.body) {
                self.analyze_returns(func, &mut info);
            }
        }
        self.functions.insert(func.id, info);

        self.upvals.clear();
        self.stack_size = 0;
        self.free_local_regs.clear();
        self.arg_count = 0;
        self.has_loops = false;
        self.current_function = None;
        self.reg_top = rs;
        Ok(fid)
    }

    fn gather_const_upvals(&mut self, func: &'a Function) -> CResult<()> {
        struct V<'x, 'a> {
            a: &'x Analysis<'a>,
            upvals: Vec<LocalId>,
        }
        impl<'a> Visitor<'a> for V<'_, 'a> {
            fn expr(&mut self, e: &'a Expr) -> bool {
                if let ExprKind::Local { local, upvalue } = &e.kind {
                    if *upvalue && self.a.is_constant(e) {
                        self.upvals.push(*local);
                    }
                    return false;
                }
                true
            }
            fn function(&mut self, _f: &'a Rc<Function>) -> bool {
                false
            }
        }
        let mut v = V {
            a: &self.a,
            upvals: Vec::new(),
        };
        visit_block(&mut v, &func.body);
        for local in v.upvals {
            self.get_upval(local)?;
        }
        Ok(())
    }

    fn analyze_returns(&self, func: &'a Function, info: &mut FunctionInfo) {
        fn collect<'x>(b: &'x Block, out: &mut Vec<&'x [Expr]>) {
            for s in &b.body {
                collect_stat(s, out);
            }
        }
        fn collect_stat<'x>(s: &'x Stat, out: &mut Vec<&'x [Expr]>) {
            match &s.kind {
                StatKind::Block(b) => collect(b, out),
                StatKind::If {
                    then_body,
                    else_body,
                    ..
                } => {
                    collect(then_body, out);
                    if let Some(e) = else_body {
                        collect_stat(e, out);
                    }
                }
                StatKind::While { body, .. }
                | StatKind::Repeat { body, .. }
                | StatKind::For { body, .. }
                | StatKind::ForIn { body, .. } => collect(body, out),
                StatKind::Return(list) => out.push(list),
                _ => {}
            }
        }
        let mut returns = Vec::new();
        collect(&func.body, &mut returns);
        let mut returns_one = true;
        let mut kind = ReturnKind::None;
        let mut return_local = None;
        for list in returns {
            if list.len() == 1 && !self.is_expr_mult_ret(&list[0]) {
                if let ExprKind::Local { local, upvalue } = &unwrap_group(&list[0]).kind {
                    let mut k = if func.args.contains(local) {
                        ReturnKind::Parameter
                    } else {
                        ReturnKind::Local
                    };
                    let mut l = Some(*local);
                    if *upvalue {
                        k = ReturnKind::Expression;
                        l = None;
                    }
                    if kind == ReturnKind::None {
                        kind = k;
                        return_local = l;
                    } else if kind != k || return_local != l {
                        kind = ReturnKind::Unknown;
                        return_local = None;
                    }
                } else if kind == ReturnKind::None {
                    kind = ReturnKind::Expression;
                } else if kind != ReturnKind::Expression {
                    kind = ReturnKind::Unknown;
                    return_local = None;
                }
            } else {
                returns_one = false;
                kind = ReturnKind::Unknown;
                return_local = None;
            }
        }
        info.returns_one = returns_one;
        info.return_kind = kind;
        info.return_local = return_local;
        if let Some(l) = return_local
            && self.locals[l as usize].captured
        {
            info.return_local_captured = true;
        }
    }

    fn is_expr_mult_ret(&self, node: &'a Expr) -> bool {
        let ExprKind::Call { func, .. } = &node.kind else {
            return matches!(node.kind, ExprKind::Varargs);
        };
        if self.opt <= 1 {
            return true;
        }
        if self.a.is_constant(node) {
            return false;
        }
        if let Some(&bfid) = self.a.builtins.get(&(node as ExprKey))
            && bfid != LBF_NONE as i32
        {
            return builtin_info(bfid).results != 1;
        }
        if let Some(f) = self.get_function_expr(func)
            && let Some(fi) = self.functions.get(&f.id)
            && fi.returns_one
        {
            return false;
        }
        true
    }

    fn compile_expr_temp_mult_ret(&mut self, node: &'a Expr, target: u8) -> CResult<bool> {
        match &node.kind {
            ExprKind::Call { .. } => {
                if self.opt >= 2 && !self.is_expr_mult_ret(node) {
                    self.compile_expr_temp(node, target)?;
                    return Ok(false);
                }
                let rs = self.reg_top;
                self.reg_top = target as u32;
                self.compile_expr_call(node, target, 0, true, true)?;
                self.reg_top = rs;
                Ok(true)
            }
            ExprKind::Varargs => {
                let rs = self.reg_top;
                self.reg_top = target as u32;
                self.compile_expr_varargs(node, target, 0, true);
                self.reg_top = rs;
                Ok(true)
            }
            _ => {
                self.compile_expr_temp(node, target)?;
                Ok(false)
            }
        }
    }

    fn compile_expr_temp_top(&mut self, node: &'a Expr, target: u8) -> CResult<()> {
        let rs = self.reg_top;
        self.reg_top = target as u32 + 1;
        self.compile_expr_temp(node, target)?;
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_varargs(
        &mut self,
        node: &'a Expr,
        target: u8,
        target_count: u8,
        mult_ret: bool,
    ) {
        self.set_debug_line(node.location);
        self.bc.emit_abc(
            LOP_GETVARARGS,
            target,
            if mult_ret { 0 } else { target_count + 1 },
            0,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_expr_select_vararg(
        &mut self,
        node: &'a Expr,
        func: &'a Expr,
        args: &'a [Expr],
        target: u8,
        target_count: u8,
        target_top: bool,
        mult_ret: bool,
        regs: u8,
    ) -> CResult<()> {
        let arg = &args[0];
        let reg = self.get_expr_local_reg(arg);
        let argreg = if reg >= 0 {
            reg as u8
        } else {
            let argreg = regs + 1;
            self.compile_expr_temp_top(arg, argreg)?;
            argreg
        };
        let fastcall = self.bc.label();
        self.bc
            .emit_abc(LOP_FASTCALL1, LBF_SELECT_VARARG, argreg, 0);
        self.compile_expr_temp(func, regs)?;
        if argreg != regs + 1 {
            self.bc.emit_abc(LOP_MOVE, regs + 1, argreg, 0);
        }
        self.bc.emit_abc(LOP_GETVARARGS, regs + 2, 0, 0);
        let call = self.bc.label();
        if self.bc.patch_skip_c(fastcall, call).is_err() {
            return raise(func.location, JUMP_LIMIT);
        }
        self.bc.emit_abc(
            LOP_CALL,
            regs,
            0,
            if mult_ret { 0 } else { target_count + 1 },
        );
        if !target_top {
            for i in 0..target_count {
                self.bc.emit_abc(LOP_MOVE, target + i, regs + i, 0);
            }
        }
        let _ = node;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_expr_fastcall_n(
        &mut self,
        node: &'a Expr,
        func: &'a Expr,
        args_list: &'a [Expr],
        target: u8,
        target_count: u8,
        target_top: bool,
        mult_ret: bool,
        regs: u8,
        bfid: i32,
        bf_k: i32,
    ) -> CResult<()> {
        let opc = if args_list.len() == 1 {
            LOP_FASTCALL1
        } else if bf_k >= 0 || (args_list.len() == 2 && self.a.is_constant(&args_list[1])) {
            LOP_FASTCALL2K
        } else if args_list.len() == 2 {
            LOP_FASTCALL2
        } else {
            LOP_FASTCALL3
        };
        let mut args = [0u32; 3];
        for (i, arg) in args_list.iter().enumerate() {
            if i > 0 && opc == LOP_FASTCALL2K {
                let cid = self.get_constant_index(arg)?;
                if cid < 0 {
                    return raise(node.location, CONSTANT_LIMIT);
                }
                args[i] = cid as u32;
            } else {
                let reg = self.get_expr_local_reg(arg);
                if reg >= 0 {
                    args[i] = reg as u32;
                } else {
                    let slot = regs + 1 + i as u8;
                    let rs = self.reg_top;
                    self.reg_top = slot as u32 + 1;
                    args[i] = self.compile_expr_auto_temp(arg, slot, INVALID_REG)? as u32;
                    self.reg_top = rs;
                }
            }
        }
        let fastcall = self.bc.label();
        self.bc.emit_abc(opc, bfid as u8, args[0] as u8, 0);
        if opc == LOP_FASTCALL3 {
            self.bc.emit_aux(args[1] | (args[2] << 8));
        } else if opc != LOP_FASTCALL1 {
            self.bc
                .emit_aux(if bf_k >= 0 { bf_k as u32 } else { args[1] });
        }
        for i in 0..args_list.len() {
            let slot = regs + 1 + i as u8;
            if i > 0 && opc == LOP_FASTCALL2K {
                self.emit_load_k(slot, args[i] as i32);
            } else if args[i] != slot as u32 {
                self.bc.emit_abc(LOP_MOVE, slot, args[i] as u8, 0);
            }
        }
        self.compile_expr_temp(func, regs)?;
        let call = self.bc.label();
        if self.bc.patch_skip_c(fastcall, call).is_err() {
            return raise(func.location, JUMP_LIMIT);
        }
        self.bc.emit_abc(
            LOP_CALL,
            regs,
            args_list.len() as u8 + 1,
            if mult_ret { 0 } else { target_count + 1 },
        );
        if !target_top {
            for i in 0..target_count {
                self.bc.emit_abc(LOP_MOVE, target + i, regs + i, 0);
            }
        }
        Ok(())
    }

    fn try_compile_inlined_call(
        &mut self,
        node: &'a Expr,

        func_expr: &'a Expr,
        args: &'a [Expr],
        func: &'a Rc<Function>,
        target: u8,
        target_count: u8,
        mult_ret: bool,
    ) -> CResult<bool> {
        let fi = self.functions.get(&func.id).unwrap();
        let (fi_stack, fi_cost) = (fi.stack_size, fi.cost_model);
        if self.reg_top > 128 || fi_stack > 32 {
            return Ok(false);
        }
        if self.inline_frames.len() >= INLINE_DEPTH {
            return Ok(false);
        }
        if self.inline_frames.iter().any(|f| Rc::ptr_eq(f.func, func)) {
            return Ok(false);
        }
        if mult_ret {
            return Ok(false);
        }
        let mut varc = [false; 8];
        let mut has_constant = false;
        for i in 0..func.args.len().min(args.len()).min(8) {
            if self.a.is_constant(&args[i]) {
                varc[i] = true;
                has_constant = true;
            }
        }
        if !args.is_empty() && !self.is_expr_mult_ret(&args[args.len() - 1]) {
            for v in varc
                .iter_mut()
                .take(func.args.len().min(8))
                .skip(args.len())
            {
                *v = true;
                has_constant = true;
            }
        }
        let call_cost = if has_constant {
            self.cost_model_inlined_call(args, func)
        } else {
            fi_cost
        };
        let inlined = compute_cost(call_cost, &varc[..func.args.len().min(8)]);
        let baseline = compute_cost(fi_cost, &[]) + 3;
        let profit = if inlined == 0 {
            INLINE_THRESHOLD_MAX_BOOST
        } else {
            INLINE_THRESHOLD_MAX_BOOST.min(100 * baseline / inlined)
        };
        let threshold = INLINE_THRESHOLD * profit / 100;
        let is_iife = matches!(unwrap_group(func_expr).kind, ExprKind::Function(_));
        if inlined > threshold && !is_iife {
            return Ok(false);
        }
        self.compile_inlined_call(node, args, func, target, target_count)?;
        Ok(true)
    }

    fn cost_model_inlined_call(&mut self, args: &'a [Expr], func: &'a Rc<Function>) -> u64 {
        for (i, &var) in func.args.iter().enumerate() {
            let arg = args.get(i);
            if i + 1 == args.len()
                && func.args.len() > args.len()
                && self.is_expr_mult_ret(arg.unwrap())
            {
                break;
            }
            if self.a.variables[var as usize].written {
                continue;
            }
            match arg {
                None => {
                    self.a.locstants.insert(var, Constant::Nil);
                }
                Some(arg) => {
                    let c = self.a.constant(arg);
                    if !c.is_unknown() {
                        self.a.locstants.insert(var, c);
                    }
                }
            }
        }
        self.a.expr_changes.clear();
        self.a.local_changes.clear();
        fold_constants(&mut self.a, FoldRoot::Block(&func.body), true);
        let cost = model_cost(&self.a, &func.body, &func.args);
        for &arg in &func.args {
            if let Some(c) = self.a.locstants.get_mut(&arg) {
                *c = Constant::Unknown;
            }
        }
        undo_changes(&mut self.a);
        cost
    }

    fn is_register_used_in_call_arguments(
        &self,
        args: &'a [Expr],
        arg: Option<&'a Expr>,
        start: usize,
        reg: u8,
    ) -> bool {
        let mut visitor = RegisterUse {
            locals: &self.locals,
            reg,
            used: false,
        };
        if let Some(a) = arg
            && self.get_expr_local_reg(a) != reg as i32
            && let Some(e) = args.get(start)
        {
            visit_expr(&mut visitor, e);
        }
        let mut i = start + 1;
        while i < args.len() && !visitor.used {
            visit_expr(&mut visitor, &args[i]);
            i += 1;
        }
        visitor.used
    }

    fn compile_inlined_call(
        &mut self,
        node: &'a Expr,
        call_args: &'a [Expr],
        func: &'a Rc<Function>,
        target: u8,
        target_count: u8,
    ) -> CResult<()> {
        let fi = self.functions.get(&func.id).unwrap();
        let (fi_return_kind, fi_return_local, fi_captured) =
            (fi.return_kind, fi.return_local, fi.return_local_captured);
        let no_target_elision =
            fi_captured || target_count == 0 || self.reg_captured[target as usize];

        let rs = self.reg_top;
        let old_locals = self.local_stack.len();
        let mut args: Vec<InlineArg<'a>> = Vec::with_capacity(func.args.len());

        for i in 0..func.args.len() {
            let var = func.args[i];
            let arg = call_args.get(i);
            let can_use_parameter_target = fi_return_kind == ReturnKind::Parameter
                && fi_return_local == Some(var)
                && !no_target_elision;

            if i + 1 == call_args.len()
                && func.args.len() > call_args.len()
                && self.is_expr_mult_ret(arg.unwrap())
            {
                let arg = arg.unwrap();
                let tail = (func.args.len() - call_args.len()) as u32 + 1;
                let reg = self.alloc_reg(arg.location, tail)?;
                let allocpc = self.bc.debug_pc();
                match &arg.kind {
                    ExprKind::Call { .. } => {
                        self.compile_expr_call(arg, reg, tail as u8, true, false)?
                    }
                    ExprKind::Varargs => self.compile_expr_varargs(arg, reg, tail as u8, false),
                    _ => unreachable!(),
                }
                for j in i..func.args.len() {
                    args.push(InlineArg {
                        local: func.args[j],
                        reg: reg + (j - i) as u8,
                        value: Constant::Unknown,
                        allocpc,
                        init: None,
                    });
                }
                break;
            } else if self.a.variables[var as usize].exists
                && self.a.variables[var as usize].written
            {
                if can_use_parameter_target
                    && !self.is_register_used_in_call_arguments(call_args, arg, i, target)
                {
                    match arg {
                        Some(arg) => self.compile_expr_temp(arg, target)?,
                        None => self.bc.emit_abc(LOP_LOADNIL, target, 0, 0),
                    }
                    args.push(InlineArg {
                        local: var,
                        reg: target,
                        value: Constant::Unknown,
                        allocpc: NO_ALLOC_PC,
                        init: None,
                    });
                } else {
                    let loc = arg.map_or(node.location, |a| a.location);
                    let reg = self.alloc_reg(loc, 1)?;
                    let allocpc = self.bc.debug_pc();
                    match arg {
                        Some(arg) => self.compile_expr_temp(arg, reg)?,
                        None => self.bc.emit_abc(LOP_LOADNIL, reg, 0, 0),
                    }
                    args.push(InlineArg {
                        local: var,
                        reg,
                        value: Constant::Unknown,
                        allocpc,
                        init: None,
                    });
                }
            } else if let Some(arg) = arg {
                let cv = self.a.constant(arg);
                if !cv.is_unknown() {
                    args.push(InlineArg {
                        local: var,
                        reg: INVALID_REG,
                        value: cv,
                        allocpc: NO_ALLOC_PC,
                        init: None,
                    });
                } else {
                    let le = match &unwrap_group(arg).kind {
                        ExprKind::Local { local, .. } => Some(*local),
                        _ => None,
                    };
                    let lv = le.map(|l| self.a.variables[l as usize]);
                    let reg = le.map_or(-1, |l| self.get_local_reg(l));
                    if reg >= 0 && lv.is_none_or(|v| !v.exists || !v.written) {
                        args.push(InlineArg {
                            local: var,
                            reg: reg as u8,
                            value: Constant::Unknown,
                            allocpc: NO_ALLOC_PC,
                            init: lv.and_then(|v| v.init),
                        });
                    } else if can_use_parameter_target
                        && !self.is_register_used_in_call_arguments(call_args, Some(arg), i, target)
                    {
                        self.compile_expr_temp(arg, target)?;
                        args.push(InlineArg {
                            local: var,
                            reg: target,
                            value: Constant::Unknown,
                            allocpc: NO_ALLOC_PC,
                            init: None,
                        });
                    } else {
                        let temp = self.alloc_reg(arg.location, 1)?;
                        let allocpc = self.bc.debug_pc();
                        let temp = self.compile_expr_auto_temp(arg, temp, target)?;
                        args.push(InlineArg {
                            local: var,
                            reg: temp,
                            value: Constant::Unknown,
                            allocpc,
                            init: Some(Init::Expr(arg)),
                        });
                    }
                }
            } else {
                args.push(InlineArg {
                    local: var,
                    reg: INVALID_REG,
                    value: Constant::Nil,
                    allocpc: NO_ALLOC_PC,
                    init: None,
                });
            }
        }

        for extra in call_args.iter().skip(func.args.len()) {
            self.compile_expr_side(extra)?;
        }

        for arg in args {
            if arg.value.is_unknown() {
                self.push_local(arg.local, arg.reg, arg.allocpc)?;
                if arg.init.is_some() && self.a.variables[arg.local as usize].exists {
                    self.a.variables[arg.local as usize].init = arg.init;
                }
            } else {
                self.a.locstants.insert(arg.local, arg.value);
            }
        }

        let result_local = if fi_return_kind == ReturnKind::Local && !no_target_elision {
            fi_return_local
        } else {
            None
        };
        self.inline_frames.push(InlineFrame {
            func,
            local_offset: old_locals,
            target,
            target_count,
            result_local,
            return_jumps: Vec::new(),
        });

        let mut inline_builtins = IdMap::default();
        analyze_builtins(
            &self.a,
            &self.vector,
            &self.disabled_builtins,
            &func.body,
            &mut inline_builtins,
        );
        let mut builtins_backup: Vec<(ExprKey, i32)> = Vec::new();
        for (call, bfid) in inline_builtins {
            let old = self
                .a
                .builtins
                .get(&call)
                .copied()
                .unwrap_or(LBF_NONE as i32);
            if bfid != old {
                builtins_backup.push((call, old));
                self.a.builtins.insert(call, bfid);
            }
        }

        self.a.expr_changes.clear();
        self.a.local_changes.clear();
        fold_constants(&mut self.a, FoldRoot::Block(&func.body), true);

        let mut terminates_early = false;
        for stat in &func.body.body {
            self.pop_stat_locals(&func.body, stat, old_locals);
            self.compile_stat(stat)?;
            if self.a.always_terminates(stat) {
                terminates_early = true;
                let label = self.bc.label();
                let frame = self.inline_frames.last_mut().unwrap();
                if frame.return_jumps.last().is_some_and(|&j| j == label - 1) {
                    frame.return_jumps.pop();
                    self.bc.undo_emit();
                }
                break;
            }
        }

        if !terminates_early {
            for i in 0..target_count {
                self.bc.emit_abc(LOP_LOADNIL, target + i, 0, 0);
            }
            self.close_locals(old_locals);
        }
        self.pop_locals(old_locals);

        let return_label = self.bc.label();
        let frame = self.inline_frames.pop().unwrap();
        for j in frame.return_jumps {
            self.patch_jump(node.location, j, return_label)?;
        }

        for &local in &func.args {
            if let Some(c) = self.a.locstants.get_mut(&local) {
                *c = Constant::Unknown;
            }
            self.a.variables[local as usize].init = None;
        }
        for (call, bfid) in builtins_backup {
            self.a.builtins.insert(call, bfid);
        }
        undo_changes(&mut self.a);
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_call(
        &mut self,
        node: &'a Expr,
        target: u8,
        target_count: u8,
        target_top: bool,
        mult_ret: bool,
    ) -> CResult<()> {
        let ExprKind::Call {
            func,
            args,
            is_self,
            ..
        } = &node.kind
        else {
            unreachable!()
        };
        let func: &'a Expr = func;
        let args: &'a [Expr] = args;
        let is_self = *is_self;

        self.set_debug_line(node.location);

        if self.opt >= 2
            && !is_self
            && let Some(f) = self.get_function_expr(func)
            && self.functions.get(&f.id).is_some_and(|fi| fi.can_inline)
            && self.try_compile_inlined_call(node, func, args, f, target, target_count, mult_ret)?
        {
            return Ok(());
        }

        let rs = self.reg_top;
        let result = self.compile_expr_call_body(
            node,
            func,
            args,
            is_self,
            target,
            target_count,
            target_top,
            mult_ret,
        );
        self.reg_top = rs;
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_expr_call_body(
        &mut self,
        node: &'a Expr,
        func: &'a Expr,
        args: &'a [Expr],
        is_self: bool,
        target: u8,
        target_count: u8,
        target_top: bool,
        mult_ret: bool,
    ) -> CResult<()> {
        let reg_count = (1 + is_self as u32 + args.len() as u32).max(target_count as u32);

        let regs = if target_top {
            self.alloc_reg(node.location, reg_count - target_count as u32)?
                .wrapping_sub(target_count)
        } else {
            self.alloc_reg(node.location, reg_count)?
        };

        let mut selfreg = 0u8;
        let mut bfid = -1;
        if self.opt >= 1
            && !is_self
            && let Some(&id) = self.a.builtins.get(&(node as ExprKey))
            && id != LBF_NONE as i32
        {
            bfid = id;
        }

        if bfid == LBF_SELECT_VARARG as i32 {
            if !mult_ret && target_count == 1 {
                return self.compile_expr_select_vararg(
                    node,
                    func,
                    args,
                    target,
                    target_count,
                    target_top,
                    mult_ret,
                    regs,
                );
            }
            bfid = -1;
        }

        if bfid == LBF_BIT32_EXTRACT as i32
            && args.len() == 3
            && self.a.is_constant(&args[1])
            && self.a.is_constant(&args[2])
        {
            let fc = self.a.constant(&args[1]);
            let wc = self.a.constant(&args[2]);
            let fi = if let Constant::Number(n) = fc {
                n as i32
            } else {
                -1
            };
            let wi = if let Constant::Number(n) = wc {
                n as i32
            } else {
                -1
            };
            if fi >= 0 && wi > 0 && fi + wi <= 32 {
                let fwp = fi | ((wi - 1) << 5);
                let cid = self.bc.add_constant_number(fwp as f64);
                self.check_constant(cid, node.location)?;
                return self.compile_expr_fastcall_n(
                    node,
                    func,
                    args,
                    target,
                    target_count,
                    target_top,
                    mult_ret,
                    regs,
                    LBF_BIT32_EXTRACTK as i32,
                    cid,
                );
            }
        }

        let mut max_fastcall_args = 2;
        if bfid >= 0 && args.len() == 3 && args.iter().any(|a| self.get_expr_local_reg(a) >= 0) {
            max_fastcall_args = 3;
        }

        if bfid >= 0 && !args.is_empty() && args.len() <= max_fastcall_args {
            if !self.is_expr_mult_ret(&args[args.len() - 1]) {
                return self.compile_expr_fastcall_n(
                    node,
                    func,
                    args,
                    target,
                    target_count,
                    target_top,
                    mult_ret,
                    regs,
                    bfid,
                    -1,
                );
            } else if self.opt >= 2 {
                let info = builtin_info(bfid);
                if args.len() as i32 == info.params && info.none_safe {
                    return self.compile_expr_fastcall_n(
                        node,
                        func,
                        args,
                        target,
                        target_count,
                        target_top,
                        mult_ret,
                        regs,
                        bfid,
                        -1,
                    );
                }
            }
        }

        let mut fast_pcall = -1;
        if self.opt >= 1
            && !is_self
            && let ExprKind::Global(g) = &func.kind
            && self.can_import(g)
        {
            if &**g == "pcall" && !args.is_empty() {
                fast_pcall = 0;
            } else if &**g == "xpcall" && args.len() >= 2 {
                fast_pcall = 1;
            }
        }

        if is_self {
            let ExprKind::IndexName { expr: object, .. } = &func.kind else {
                unreachable!()
            };
            let reg = self.get_expr_local_reg(object);
            if reg >= 0 {
                selfreg = reg as u8;
            } else {
                selfreg = regs;
                self.compile_expr_temp_top(object, selfreg)?;
            }
        } else if bfid < 0 && fast_pcall < 0 {
            self.compile_expr_temp_top(func, regs)?;
        }

        let mut mult_call = false;
        for (i, arg) in args.iter().enumerate() {
            let slot = regs + 1 + is_self as u8 + i as u8;
            if i + 1 == args.len() {
                mult_call = self.compile_expr_temp_mult_ret(arg, slot)?;
            } else {
                self.compile_expr_temp_top(arg, slot)?;
            }
        }

        self.set_debug_line_end(func.location);

        if is_self {
            let ExprKind::IndexName {
                index,
                index_location,
                ..
            } = &func.kind
            else {
                unreachable!()
            };
            self.set_debug_line(*index_location);
            let cid = self.bc.add_constant_string(index.as_bytes());
            self.check_constant(cid, func.location)?;
            self.bc
                .emit_abc(LOP_NAMECALL, regs, selfreg, hash8(index.as_bytes()));
            self.bc.emit_aux(cid as u32);
        } else if bfid >= 0 || fast_pcall >= 0 {
            let fastcall = self.bc.label();
            if fast_pcall >= 0 {
                let explicit = args.len() as u8 - mult_call as u8;
                self.bc
                    .emit_abc(LOP_FASTPCALL, fast_pcall as u8, explicit, 0);
            } else {
                self.bc.emit_abc(LOP_FASTCALL, bfid as u8, 0, 0);
            }
            self.compile_expr_temp(func, regs)?;
            let call = self.bc.label();
            if self.bc.patch_skip_c(fastcall, call).is_err() {
                return raise(func.location, JUMP_LIMIT);
            }
        }

        self.bc.emit_abc(
            LOP_CALL,
            regs,
            if mult_call {
                0
            } else {
                is_self as u8 + args.len() as u8 + 1
            },
            if mult_ret { 0 } else { target_count + 1 },
        );

        if !target_top {
            for i in 0..target_count {
                self.bc.emit_abc(LOP_MOVE, target + i, regs + i, 0);
            }
        }
        Ok(())
    }

    fn should_share_closure(&self, func: &'a Rc<Function>) -> bool {
        let Some(f) = self.functions.get(&func.id) else {
            return false;
        };
        for &uv in &f.upvals {
            let ul = self.a.variables[uv as usize];
            if !ul.exists || ul.written {
                return false;
            }
            let local = &self.ast_locals[uv as usize];
            if local.function_depth != 0 || local.loop_depth != 0 {
                let Some(uf) = ul.init.and_then(Init::as_function) else {
                    return false;
                };
                if !Rc::ptr_eq(uf, func) && !self.should_share_closure(uf) {
                    return false;
                }
            }
        }
        true
    }

    fn compile_expr_function(&mut self, func: &'a Rc<Function>, target: u8) -> CResult<()> {
        let rs = self.reg_top;
        let (id, upvals) = {
            let f = self.functions.get(&func.id).unwrap();
            (f.id, f.upvals.clone())
        };
        let pid = self.bc.add_child_function(id);
        if pid < 0 {
            return raise(
                func.location,
                "Exceeded closure limit; simplify the code to compile",
            );
        }
        let mut captures: Vec<(u8, u8)> = Vec::with_capacity(upvals.len());
        for uv in upvals {
            let reg = self.get_local_reg(uv);
            if reg >= 0 {
                let ul = self.a.variables[uv as usize];
                let immutable = !ul.exists || !ul.written;
                captures.push((if immutable { LCT_VAL } else { LCT_REF } as u8, reg as u8));
            } else {
                let uc = self.a.locstants.get(&uv).cloned().unwrap_or_default();
                if !uc.is_unknown() {
                    let reg = self.alloc_reg(func.location, 1)?;
                    self.compile_expr_constant(func.location, &uc, reg)?;
                    captures.push((LCT_VAL as u8, reg));
                } else {
                    let uid = self.get_upval(uv)?;
                    captures.push((LCT_UPVAL as u8, uid));
                }
            }
        }

        let mut shared = -1;
        if self.opt >= 1 && self.should_share_closure(func) && !self.a.setfenv_used {
            let cid = self.bc.add_constant_closure(id);
            if (0..32768).contains(&cid) {
                shared = cid;
            }
        }
        if shared >= 0 {
            self.bc.emit_ad(LOP_DUPCLOSURE, target, shared as i16);
        } else {
            self.bc.emit_ad(LOP_NEWCLOSURE, target, pid as i16);
        }
        for (ty, data) in captures {
            self.bc.emit_abc(LOP_CAPTURE, ty, data, 0);
        }
        self.reg_top = rs;
        Ok(())
    }

    fn compile_compare_jump(
        &mut self,
        node: &'a Expr,
        op: BinaryOp,
        left: &'a Expr,
        right: &'a Expr,
        not: bool,
    ) -> CResult<usize> {
        let rs = self.reg_top;
        let is_eq = matches!(op, BinaryOp::CompareEq | BinaryOp::CompareNe);
        let (mut left, mut right) = (left, right);

        let mut operand_constant = self.a.is_constant(right);
        if is_eq && !operand_constant {
            operand_constant = self.a.is_constant(left);
            if operand_constant {
                std::mem::swap(&mut left, &mut right);
            }
        }
        if operand_constant
            && matches!(
                self.a.constant(right),
                Constant::Vector(_) | Constant::Integer(_)
            )
        {
            operand_constant = false;
        }

        let rl = self.compile_expr_auto(left)?;
        let label;
        if is_eq && operand_constant {
            let cv = self.a.constant(right);
            let flip: u32 = if (op == BinaryOp::CompareEq) == not {
                0x8000_0000
            } else {
                0
            };
            let (opc, cid) = match cv {
                Constant::Nil => (LOP_JUMPXEQKNIL, 0),
                Constant::Boolean(b) => (LOP_JUMPXEQKB, b as i32),
                Constant::Number(_) => (LOP_JUMPXEQKN, self.get_constant_index(right)?),
                Constant::String(_) => (LOP_JUMPXEQKS, self.get_constant_index(right)?),
                _ => unreachable!(),
            };
            self.check_constant(cid, node.location)?;
            label = self.bc.label();
            self.bc.emit_ad(opc, rl, 0);
            self.bc.emit_aux(cid as u32 | flip);
        } else {
            let opc = jump_compare_op(op, not);
            let rr = self.compile_expr_auto(right)?;
            label = self.bc.label();
            if matches!(op, BinaryOp::CompareGt | BinaryOp::CompareGe) {
                self.bc.emit_ad(opc, rr, 0);
                self.bc.emit_aux(rl as u32);
            } else {
                self.bc.emit_ad(opc, rl, 0);
                self.bc.emit_aux(rr as u32);
            }
        }
        self.reg_top = rs;
        Ok(label)
    }

    fn get_constant_number(&mut self, node: &Expr) -> CResult<i32> {
        if let Some(Constant::Number(n)) = self.a.constants.get(&(node as ExprKey)) {
            let n = *n;
            let cid = self.bc.add_constant_number(n);
            return self.check_constant(cid, node.location);
        }
        Ok(-1)
    }

    fn get_constant_index(&mut self, node: &Expr) -> CResult<i32> {
        let Some(c) = self.a.constants.get(&(node as ExprKey)) else {
            return Ok(-1);
        };
        let cid = match c {
            Constant::Unknown | Constant::Table(_) => return Ok(-1),
            Constant::Nil => self.bc.add_constant_nil(),
            Constant::Boolean(b) => {
                let b = *b;
                self.bc.add_constant_boolean(b)
            }
            Constant::Number(n) => {
                let n = *n;
                self.bc.add_constant_number(n)
            }
            Constant::Integer(l) => {
                let l = *l;
                self.bc.add_constant_integer(l)
            }
            Constant::Vector(v) => {
                let v = *v;
                self.bc.add_constant_vector(v)
            }
            Constant::String(s) => {
                let s = s.clone();
                self.bc.add_constant_string(&s)
            }
        };
        self.check_constant(cid, node.location)
    }

    fn compile_condition_value(
        &mut self,
        node: &'a Expr,
        target: Option<u8>,
        skip: &mut Vec<usize>,
        only_truth: bool,
    ) -> CResult<()> {
        if let Some(cv) = self.a.constants.get(&(node as ExprKey))
            && !cv.is_unknown()
        {
            if cv.is_truthful() == only_truth {
                if let Some(t) = target {
                    self.compile_expr_temp(node, t)?;
                }
                skip.push(self.bc.label());
                self.bc.emit_ad(LOP_JUMP, 0, 0);
            }
            return Ok(());
        }

        match &node.kind {
            ExprKind::Binary {
                op: op @ (BinaryOp::And | BinaryOp::Or),
                left,
                right,
            } => {
                if only_truth == (*op == BinaryOp::And) {
                    let mut else_jump = Vec::new();
                    self.compile_condition_value(left, None, &mut else_jump, !only_truth)?;
                    self.compile_condition_value(right, target, skip, only_truth)?;
                    let else_label = self.bc.label();
                    self.patch_jumps(node.location, &else_jump, else_label)?;
                } else {
                    self.compile_condition_value(left, target, skip, only_truth)?;
                    self.compile_condition_value(right, target, skip, only_truth)?;
                }
                return Ok(());
            }
            ExprKind::Binary {
                op:
                    op @ (BinaryOp::CompareNe
                    | BinaryOp::CompareEq
                    | BinaryOp::CompareLt
                    | BinaryOp::CompareLe
                    | BinaryOp::CompareGt
                    | BinaryOp::CompareGe),
                left,
                right,
            } => {
                if let Some(t) = target {
                    self.bc.emit_abc(LOP_LOADB, t, only_truth as u8, 0);
                }
                let jump = self.compile_compare_jump(node, *op, left, right, !only_truth)?;
                skip.push(jump);
                return Ok(());
            }
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } if target.is_none() => {
                return self.compile_condition_value(expr, target, skip, !only_truth);
            }
            ExprKind::Group(e) => return self.compile_condition_value(e, target, skip, only_truth),
            _ => {}
        }

        let rs = self.reg_top;
        let reg = match target {
            Some(t) => {
                self.compile_expr_temp(node, t)?;
                t
            }
            None => self.compile_expr_auto(node)?,
        };
        skip.push(self.bc.label());
        self.bc.emit_ad(
            if only_truth {
                LOP_JUMPIF
            } else {
                LOP_JUMPIFNOT
            },
            reg,
            0,
        );
        self.reg_top = rs;
        Ok(())
    }

    fn is_condition_fast(&self, node: &Expr) -> bool {
        if self.a.is_constant(node) {
            return true;
        }
        match &node.kind {
            ExprKind::Binary {
                op:
                    BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::CompareNe
                    | BinaryOp::CompareEq
                    | BinaryOp::CompareLt
                    | BinaryOp::CompareLe
                    | BinaryOp::CompareGt
                    | BinaryOp::CompareGe,
                ..
            } => true,
            ExprKind::Group(e) => self.is_condition_fast(e),
            _ => false,
        }
    }

    fn compile_expr_and_or(
        &mut self,
        node: &'a Expr,
        op: BinaryOp,
        left: &'a Expr,
        right: &'a Expr,
        target: u8,
        target_temp: bool,
    ) -> CResult<()> {
        let and = op == BinaryOp::And;
        let rs = self.reg_top;

        let cl = self.a.constant(left);
        if !cl.is_unknown() {
            let r = self.compile_expr(
                if and == cl.is_truthful() { right } else { left },
                target,
                target_temp,
            );
            self.reg_top = rs;
            return r;
        }

        if !self.is_condition_fast(left) {
            let reg = self.get_expr_local_reg(right);
            if reg >= 0 {
                let lr = self.compile_expr_auto(left)?;
                self.bc
                    .emit_abc(if and { LOP_AND } else { LOP_OR }, target, lr, reg as u8);
                self.reg_top = rs;
                return Ok(());
            }
            let cid = self.get_constant_index(right)?;
            if (0..=255).contains(&cid) {
                let lr = self.compile_expr_auto(left)?;
                self.bc
                    .emit_abc(if and { LOP_ANDK } else { LOP_ORK }, target, lr, cid as u8);
                self.reg_top = rs;
                return Ok(());
            }
        }

        let reg = if target_temp {
            target
        } else {
            self.alloc_reg(node.location, 1)?
        };
        let mut skip = Vec::new();
        self.compile_condition_value(left, Some(reg), &mut skip, !and)?;
        self.compile_expr_temp(right, reg)?;
        let move_label = self.bc.label();
        self.patch_jumps(node.location, &skip, move_label)?;
        if target != reg {
            self.bc.emit_abc(LOP_MOVE, target, reg, 0);
        }
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_unary(
        &mut self,
        node: &'a Expr,
        op: UnaryOp,
        expr: &'a Expr,
        target: u8,
    ) -> CResult<()> {
        let rs = self.reg_top;
        if op == UnaryOp::Minus
            && let ExprKind::Integer(l) = &expr.kind
        {
            let cid = self.bc.add_constant_integer(l.wrapping_neg());
            self.check_constant(cid, node.location)?;
            self.emit_load_k(target, cid);
            return Ok(());
        }
        let re = self.compile_expr_auto(expr)?;
        let opc = match op {
            UnaryOp::Not => LOP_NOT,
            UnaryOp::Minus => LOP_MINUS,
            UnaryOp::Len => LOP_LENGTH,
        };
        self.bc.emit_abc(opc, target, re, 0);
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_binary(
        &mut self,
        node: &'a Expr,
        op: BinaryOp,
        left: &'a Expr,
        right: &'a Expr,
        target: u8,
        target_temp: bool,
    ) -> CResult<()> {
        let rs = self.reg_top;
        match op {
            BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::FloorDiv
            | BinaryOp::Mod
            | BinaryOp::Pow => {
                let rc = self.get_constant_number(right)?;
                if (0..=255).contains(&rc) {
                    let rl = self.compile_expr_auto(left)?;
                    self.bc.emit_abc(arith_op(op, true), target, rl, rc as u8);
                } else {
                    if matches!(op, BinaryOp::Sub | BinaryOp::Div) {
                        let lc = self.get_constant_number(left)?;
                        if (0..=255).contains(&lc) {
                            let rr = self.compile_expr_auto(right)?;
                            let opc = if op == BinaryOp::Sub {
                                LOP_SUBRK
                            } else {
                                LOP_DIVRK
                            };
                            self.bc.emit_abc(opc, target, lc as u8, rr);
                            self.reg_top = rs;
                            return Ok(());
                        }
                    }
                    let rl = self.compile_expr_auto(left)?;
                    let rr = self.compile_expr_auto(right)?;
                    self.bc.emit_abc(arith_op(op, false), target, rl, rr);
                }
            }
            BinaryOp::Concat => {
                let mut args = vec![left, right];
                unroll_concats(&mut args);
                let regs = self.alloc_reg(node.location, args.len() as u32)?;
                for (i, a) in args.iter().enumerate() {
                    self.compile_expr_temp_top(a, regs + i as u8)?;
                }
                self.bc
                    .emit_abc(LOP_CONCAT, target, regs, regs + args.len() as u8 - 1);
            }
            BinaryOp::CompareNe
            | BinaryOp::CompareEq
            | BinaryOp::CompareLt
            | BinaryOp::CompareLe
            | BinaryOp::CompareGt
            | BinaryOp::CompareGe => {
                let jump = self.compile_compare_jump(node, op, left, right, false)?;
                self.bc.emit_abc(LOP_LOADB, target, 0, 1);
                let then_label = self.bc.label();
                self.bc.emit_abc(LOP_LOADB, target, 1, 0);
                self.patch_jump(node.location, jump, then_label)?;
            }
            BinaryOp::And | BinaryOp::Or => {
                self.compile_expr_and_or(node, op, left, right, target, target_temp)?
            }
        }
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_if_else_and_or(
        &mut self,
        and: bool,
        creg: u8,
        other: &'a Expr,
        target: u8,
    ) -> CResult<()> {
        let cid = self.get_constant_index(other)?;
        if (0..=255).contains(&cid) {
            self.bc.emit_abc(
                if and { LOP_ANDK } else { LOP_ORK },
                target,
                creg,
                cid as u8,
            );
        } else {
            let rs = self.reg_top;
            let oreg = self.compile_expr_auto(other)?;
            self.bc
                .emit_abc(if and { LOP_AND } else { LOP_OR }, target, creg, oreg);
            self.reg_top = rs;
        }
        Ok(())
    }

    fn compile_expr_if_else(
        &mut self,
        node: &'a Expr,
        target: u8,
        target_temp: bool,
    ) -> CResult<()> {
        let ExprKind::IfElse {
            cond,
            then_expr,
            else_expr,
            cond_local,
        } = &node.kind
        else {
            unreachable!()
        };
        if let Some(local) = cond_local {
            let skip_else = self.a.is_constant_true(cond);
            let old_locals = self.local_stack.len();
            let mut else_jump = 0;
            let rs = self.reg_top;
            let reg = self.alloc_reg(node.location, 1)?;
            let allocpc = self.bc.debug_pc();
            self.compile_expr_temp(cond, reg)?;
            self.push_local(*local, reg, allocpc)?;
            if !skip_else {
                else_jump = self.bc.label();
                self.bc.emit_ad(LOP_JUMPIFNOT, reg, 0);
            }
            self.compile_expr(then_expr, target, target_temp)?;
            self.close_locals(old_locals);
            self.pop_locals(old_locals);
            self.reg_top = rs;
            if skip_else {
                return Ok(());
            }
            let then_label = self.bc.label();
            self.bc.emit_ad(LOP_JUMP, 0, 0);
            let else_label = self.bc.label();
            self.compile_expr(else_expr, target, target_temp)?;
            let end_label = self.bc.label();
            self.patch_jump(node.location, else_jump, else_label)?;
            self.patch_jump(node.location, then_label, end_label)?;
            return Ok(());
        }

        if self.a.is_constant(cond) {
            let pick = if self.a.is_constant_true(cond) {
                then_expr
            } else {
                else_expr
            };
            return self.compile_expr(pick, target, target_temp);
        }

        let creg = self.get_expr_local_reg(cond);
        if creg >= 0 {
            if creg == self.get_expr_local_reg(then_expr)
                && (self.get_expr_local_reg(else_expr) >= 0 || self.a.is_constant(else_expr))
            {
                return self.compile_expr_if_else_and_or(false, creg as u8, else_expr, target);
            } else if creg == self.get_expr_local_reg(else_expr)
                && (self.get_expr_local_reg(then_expr) >= 0 || self.a.is_constant(then_expr))
            {
                return self.compile_expr_if_else_and_or(true, creg as u8, then_expr, target);
            }
        }

        let mut else_jump = Vec::new();
        self.compile_condition_value(cond, None, &mut else_jump, false)?;
        self.compile_expr(then_expr, target, target_temp)?;
        let then_label = self.bc.label();
        self.bc.emit_ad(LOP_JUMP, 0, 0);
        let else_label = self.bc.label();
        self.compile_expr(else_expr, target, target_temp)?;
        let end_label = self.bc.label();
        self.patch_jumps(node.location, &else_jump, else_label)?;
        self.patch_jump(node.location, then_label, end_label)
    }

    fn compile_expr_interp_string(
        &mut self,
        node: &'a Expr,
        strings: &'a [Rc<[u8]>],
        exprs: &'a [Expr],
        target: u8,
        target_temp: bool,
    ) -> CResult<()> {
        let mut format = Vec::new();
        let mut skipped_sub = 0;
        for (idx, s) in strings.iter().enumerate() {
            escape_and_append(&mut format, s);
            if let Some(e) = exprs.get(idx) {
                if let Constant::String(c) = self.a.constant(e) {
                    escape_and_append(&mut format, &c);
                    skipped_sub += 1;
                } else {
                    format.extend_from_slice(b"%*");
                }
            }
        }
        let format_index = self.bc.add_constant_string(&format);
        self.check_constant(format_index, node.location)?;

        let rs = self.reg_top;
        let reg_count = 2 + exprs.len() as u32 - skipped_sub;
        let target_top = target_temp && target as u32 == self.reg_top.wrapping_sub(1);
        let base = if target_top {
            self.alloc_reg(node.location, reg_count - 1)?
                .wrapping_sub(1)
        } else {
            self.alloc_reg(node.location, reg_count)?
        };
        self.emit_load_k(base, format_index);
        let mut skipped = 0;
        for (index, sub) in exprs.iter().enumerate() {
            if let Constant::String(_) = self.a.constant(sub) {
                skipped += 1;
            } else {
                self.compile_expr_temp_top(sub, base + 2 + index as u8 - skipped)?;
            }
        }
        let method = self.bc.add_constant_string(b"format");
        self.check_constant(method, node.location)?;
        self.bc.emit_abc(LOP_NAMECALL, base, base, hash8(b"format"));
        self.bc.emit_aux(method as u32);
        self.bc.emit_abc(
            LOP_CALL,
            base,
            (exprs.len() as u32 + 2 - skipped_sub) as u8,
            2,
        );
        if target != base {
            self.bc.emit_abc(LOP_MOVE, target, base, 0);
        }
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_table(
        &mut self,
        node: &'a Expr,
        items: &'a [TableItem],
        target: u8,
        target_temp: bool,
    ) -> CResult<()> {
        if items.is_empty() {
            let shape = self
                .a
                .table_shapes
                .get(&(node as ExprKey))
                .copied()
                .unwrap_or_default();
            self.bc
                .emit_abc(LOP_NEWTABLE, target, encode_hash_size(shape.hash_size), 0);
            self.bc.emit_aux(shape.array_size);
            return Ok(());
        }

        let mut array_size = 0u32;
        let mut hash_size = 0u32;
        let mut record_size = 0u32;

        let mut index_size = 0u32;
        for item in items {
            array_size += (item.kind == TableItemKind::List) as u32;
            hash_size += (item.kind != TableItemKind::List) as u32;
            record_size += (item.kind == TableItemKind::Record) as u32;
        }

        if array_size == 0 && hash_size > 0 {
            for item in items {
                let c = self
                    .a
                    .constants
                    .get(&(item.key.as_ref().unwrap() as ExprKey));
                if let Some(Constant::Number(n)) = c
                    && *n == (index_size + 1) as f64
                {
                    index_size += 1;
                }
            }
            if hash_size == record_size + index_size {
                hash_size = record_size;
            } else {
                index_size = 0;
            }
        }

        let encoded_hash = encode_hash_size(hash_size);
        let rs = self.reg_top;
        let reg = if target_temp {
            target
        } else {
            self.alloc_reg(node.location, 1)?
        };

        let mut last_key_val: Vec<(i32, i32)> = Vec::new();
        if array_size == 0
            && index_size == 0
            && hash_size == record_size
            && (1..=32).contains(&record_size)
        {
            for item in items {
                let ExprKind::String(key) = &item.key.as_ref().unwrap().kind else {
                    unreachable!()
                };
                let key_cid = self.bc.add_constant_string(key);
                self.check_constant(key_cid, item.key.as_ref().unwrap().location)?;
                let value_cid = self.get_constant_index(&item.value)?;
                match last_key_val.iter_mut().find(|e| e.0 == key_cid) {
                    Some(e) => {
                        if e.1 != -1 {
                            e.1 = value_cid;
                        }
                    }
                    None => last_key_val.push((key_cid, value_cid)),
                }
            }
            let shape: Vec<(u32, i32)> = last_key_val.iter().map(|&(k, v)| (k as u32, v)).collect();
            let tid = self.bc.add_constant_table(shape);
            self.check_constant(tid, node.location)?;
            if tid < 32768 {
                self.bc.emit_ad(LOP_DUPTABLE, reg, tid as i16);
            } else {
                last_key_val.clear();
                self.bc.emit_abc(LOP_NEWTABLE, reg, encoded_hash, 0);
                self.bc.emit_aux(0);
            }
        } else {
            let trailing_varargs = items.last().is_some_and(|l| {
                l.kind == TableItemKind::List && matches!(l.value.kind, ExprKind::Varargs)
            });
            let array_allocation = array_size - trailing_varargs as u32 + index_size;
            self.bc.emit_abc(LOP_NEWTABLE, reg, encoded_hash, 0);
            self.bc.emit_aux(array_allocation);
        }

        let chunk_size = array_size.min(16);
        let chunk_reg = self.alloc_reg(node.location, chunk_size)?;
        let mut chunk_current = 0u32;
        let mut array_index = 1u32;
        let mut mult_ret = false;

        for (i, item) in items.iter().enumerate() {
            let key = item.key.as_ref();
            let value = &item.value;

            if !last_key_val.is_empty()
                && let Some(k) = key
                && let ExprKind::String(s) = &k.kind
            {
                let key_cid = self.bc.add_constant_string(s);
                if last_key_val
                    .iter()
                    .find(|e| e.0 == key_cid)
                    .is_some_and(|e| e.1 >= 0)
                {
                    continue;
                }
            }

            self.set_debug_line(value.location);
            if self.coverage_level >= 2 {
                self.bc.emit_abc(LOP_COVERAGE, 0, 0, 0);
            }

            if chunk_current > 0 && (key.is_some() || chunk_current == chunk_size) {
                self.bc
                    .emit_abc(LOP_SETLIST, reg, chunk_reg, chunk_current as u8 + 1);
                self.bc.emit_aux(array_index);
                array_index += chunk_current;
                chunk_current = 0;
            }

            if let Some(k) = key {
                let rsi = self.reg_top;
                let lv = self.compile_lvalue_index(reg, k)?;
                let rv = self.compile_expr_auto(value)?;
                self.compile_assign(&lv, rv);
                self.reg_top = rsi;
            } else {
                let temp = chunk_reg + chunk_current as u8;
                if i + 1 == items.len() {
                    mult_ret = self.compile_expr_temp_mult_ret(value, temp)?;
                } else {
                    self.compile_expr_temp_top(value, temp)?;
                }
                chunk_current += 1;
            }
        }

        if chunk_current > 0 {
            self.bc.emit_abc(
                LOP_SETLIST,
                reg,
                chunk_reg,
                if mult_ret { 0 } else { chunk_current as u8 + 1 },
            );
            self.bc.emit_aux(array_index);
        }
        if target != reg {
            self.bc.emit_abc(LOP_MOVE, target, reg, 0);
        }
        self.reg_top = rs;
        Ok(())
    }

    fn can_import(&self, name: &str) -> bool {
        self.opt >= 1 && self.a.global_state(name) != GlobalState::Written
    }

    fn can_import_chain(&self, name: &str) -> bool {
        self.opt >= 1 && self.a.global_state(name) == GlobalState::Default
    }

    fn compile_expr_index_name(
        &mut self,
        node: &'a Expr,
        expr: &'a Expr,
        index: &'a Name,
        index_location: Location,
        target: u8,
        target_temp: bool,
    ) -> CResult<()> {
        self.set_debug_line(node.location);

        let (import_root, import1, import2): (Option<&'a Name>, &'a str, Option<&'a str>) =
            match &expr.kind {
                ExprKind::IndexName {
                    expr: inner,
                    index: first,
                    ..
                } => match &inner.kind {
                    ExprKind::Global(g) => (Some(g), first, Some(index)),
                    _ => (None, first, Some(index)),
                },
                ExprKind::Global(g) => (Some(g), index, None),
                _ => (None, index, None),
            };
        if let Some(root) = import_root
            && self.can_import_chain(root)
        {
            let id0 = self.bc.add_constant_string(root.as_bytes());
            let id1 = self.bc.add_constant_string(import1.as_bytes());
            let id2 = match import2 {
                Some(i) => self.bc.add_constant_string(i.as_bytes()),
                None => -1,
            };
            if id0 < 0 || id1 < 0 || (import2.is_some() && id2 < 0) {
                return raise(node.location, CONSTANT_LIMIT);
            }
            if id0 < 1024 && id1 < 1024 && id2 < 1024 {
                let iid = if import2.is_some() {
                    Builder::import_id(&[id0, id1, id2])
                } else {
                    Builder::import_id(&[id0, id1])
                };
                let cid = self.bc.add_import(iid);
                if (0..32768).contains(&cid) {
                    self.bc.emit_ad(LOP_GETIMPORT, target, cid as i16);
                    self.bc.emit_aux(iid);
                    return Ok(());
                }
            }
        }

        let rs = self.reg_top;
        let local = self.get_expr_local_reg(expr);
        let reg = if local >= 0 {
            local as u8
        } else if target_temp {
            self.compile_expr_auto_temp(expr, target, INVALID_REG)?
        } else {
            self.compile_expr_auto(expr)?
        };
        self.set_debug_line(index_location);
        let cid = self.bc.add_constant_string(index.as_bytes());
        self.check_constant(cid, node.location)?;
        self.bc
            .emit_abc(LOP_GETTABLEKS, target, reg, hash8(index.as_bytes()));
        self.bc.emit_aux(cid as u32);
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_try(&mut self, node: &'a Expr, inner: &'a Expr, target: u8) -> CResult<()> {
        let rs = self.reg_top;
        let result = self.compile_expr_auto(inner)?;
        let ok = self.alloc_reg(node.location, 1)?;
        self.set_debug_line(node.location);
        let ok_key = self.bc.add_constant_string(b"ok");
        self.check_constant(ok_key, node.location)?;
        self.bc.emit_abc(LOP_GETTABLEKS, ok, result, hash8(b"ok"));
        self.bc.emit_aux(ok_key as u32);
        let skip = self.bc.label();
        self.bc.emit_ad(LOP_JUMPIF, ok, 0);
        self.close_locals(0);
        self.bc.emit_abc(LOP_RETURN, result, 2, 0);
        let after = self.bc.label();
        self.patch_jump(node.location, skip, after)?;
        let value_key = self.bc.add_constant_string(b"value");
        self.check_constant(value_key, node.location)?;
        self.bc
            .emit_abc(LOP_GETTABLEKS, target, result, hash8(b"value"));
        self.bc.emit_aux(value_key as u32);
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_index_expr(
        &mut self,
        node: &'a Expr,
        expr: &'a Expr,
        index: &'a Expr,
        target: u8,
    ) -> CResult<()> {
        let rs = self.reg_top;
        let cv = self.a.constant(index);
        match cv {
            Constant::Number(n) if (1.0..=256.0).contains(&n) && (n as i32) as f64 == n => {
                let i = (n as i32 - 1) as u8;
                let rt = self.compile_expr_auto(expr)?;
                self.set_debug_line(index.location);
                self.bc.emit_abc(LOP_GETTABLEN, target, rt, i);
            }
            Constant::String(s) => {
                let cid = self.bc.add_constant_string(&s);
                self.check_constant(cid, node.location)?;
                let rt = self.compile_expr_auto(expr)?;
                self.set_debug_line(index.location);
                self.bc.emit_abc(LOP_GETTABLEKS, target, rt, hash8(&s));
                self.bc.emit_aux(cid as u32);
            }
            _ => {
                let rt = self.compile_expr_auto(expr)?;
                let ri = self.compile_expr_auto(index)?;
                self.bc.emit_abc(LOP_GETTABLE, target, rt, ri);
            }
        }
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_global(&mut self, node: &'a Expr, name: &'a Name, target: u8) -> CResult<()> {
        if self.can_import(name) {
            let id0 = self.bc.add_constant_string(name.as_bytes());
            self.check_constant(id0, node.location)?;
            if id0 < 1024 {
                let iid = Builder::import_id(&[id0]);
                let cid = self.bc.add_import(iid);
                if (0..32768).contains(&cid) {
                    self.bc.emit_ad(LOP_GETIMPORT, target, cid as i16);
                    self.bc.emit_aux(iid);
                    return Ok(());
                }
            }
        }
        let cid = self.bc.add_constant_string(name.as_bytes());
        self.check_constant(cid, node.location)?;
        self.bc
            .emit_abc(LOP_GETGLOBAL, target, 0, hash8(name.as_bytes()));
        self.bc.emit_aux(cid as u32);
        Ok(())
    }

    fn compile_expr_constant(
        &mut self,
        location: Location,
        cv: &Constant,
        target: u8,
    ) -> CResult<()> {
        match cv {
            Constant::Nil => self.bc.emit_abc(LOP_LOADNIL, target, 0, 0),
            Constant::Boolean(b) => self.bc.emit_abc(LOP_LOADB, target, *b as u8, 0),
            Constant::Number(d) => {
                let d = *d;
                if d >= i16::MIN as f64
                    && d <= i16::MAX as f64
                    && (d as i16) as f64 == d
                    && !(d == 0.0 && d.is_sign_negative())
                {
                    self.bc.emit_ad(LOP_LOADN, target, d as i16);
                } else {
                    let cid = self.bc.add_constant_number(d);
                    self.check_constant(cid, location)?;
                    self.emit_load_k(target, cid);
                }
            }
            Constant::Integer(l) => {
                let cid = self.bc.add_constant_integer(*l);
                self.check_constant(cid, location)?;
                self.emit_load_k(target, cid);
            }
            Constant::Vector(v) => {
                let cid = self.bc.add_constant_vector(*v);
                self.check_constant(cid, location)?;
                self.emit_load_k(target, cid);
            }
            Constant::String(s) => {
                let cid = self.bc.add_constant_string(s);
                self.check_constant(cid, location)?;
                self.emit_load_k(target, cid);
            }
            Constant::Unknown | Constant::Table(_) => unreachable!(),
        }
        Ok(())
    }

    fn compile_expr(&mut self, node: &'a Expr, target: u8, target_temp: bool) -> CResult<()> {
        self.set_debug_line(node.location);
        if self.coverage_level >= 2 {
            self.bc.emit_abc(LOP_COVERAGE, 0, 0, 0);
        }

        if let Some(cv) = self.a.constants.get(&(node as ExprKey))
            && !cv.is_unknown()
        {
            let cv = cv.clone();
            return self.compile_expr_constant(node.location, &cv, target);
        }

        match &node.kind {
            ExprKind::Group(e)
            | ExprKind::TypeAssertion { expr: e, .. }
            | ExprKind::Instantiate(e) => self.compile_expr(e, target, target_temp),
            ExprKind::Try(inner) => self.compile_expr_try(node, inner, target),
            ExprKind::Nil => {
                self.bc.emit_abc(LOP_LOADNIL, target, 0, 0);
                Ok(())
            }
            ExprKind::Bool(b) => {
                self.bc.emit_abc(LOP_LOADB, target, *b as u8, 0);
                Ok(())
            }
            ExprKind::Number(n) => {
                let cid = self.bc.add_constant_number(*n);
                self.check_constant(cid, node.location)?;

                self.emit_load_k(target, cid);
                Ok(())
            }
            ExprKind::Integer(l) => {
                let cid = self.bc.add_constant_integer(*l);
                self.check_constant(cid, node.location)?;
                self.emit_load_k(target, cid);
                Ok(())
            }
            ExprKind::String(s) => {
                let cid = self.bc.add_constant_string(s);
                self.check_constant(cid, node.location)?;
                self.emit_load_k(target, cid);
                Ok(())
            }
            ExprKind::Local { local, .. } => {
                let local = *local;
                if self.is_exported(local) && !self.a.exported_functions.contains(&local) {
                    let name = self.local_name(local).clone();
                    let cid = self.bc.add_constant_string(name.as_bytes());
                    self.check_constant(cid, node.location)?;
                    let table_reg = self.get_local_reg(self.exports.local);
                    if table_reg >= 0 {
                        self.bc.emit_abc(
                            LOP_GETTABLEKS,
                            target,
                            table_reg as u8,
                            hash8(name.as_bytes()),
                        );
                        self.bc.emit_aux(cid as u32);
                    } else {
                        let upval = self.get_upval(self.exports.local)?;
                        self.bc.emit_abc(LOP_GETUPVAL, target, upval, 0);
                        self.bc
                            .emit_abc(LOP_GETTABLEKS, target, target, hash8(name.as_bytes()));
                        self.bc.emit_aux(cid as u32);
                    }
                } else {
                    let reg = self.get_local_reg(local);
                    if reg >= 0 {
                        if self.opt == 0 || target as i32 != reg {
                            self.bc.emit_abc(LOP_MOVE, target, reg as u8, 0);
                        }
                    } else {
                        let uid = self.get_upval(local)?;
                        self.bc.emit_abc(LOP_GETUPVAL, target, uid, 0);
                    }
                }
                Ok(())
            }
            ExprKind::Global(name) => self.compile_expr_global(node, name, target),
            ExprKind::Varargs => {
                self.compile_expr_varargs(node, target, 1, false);
                Ok(())
            }
            ExprKind::Call { .. } => {
                if target_temp && target as u32 == self.reg_top.wrapping_sub(1) {
                    self.compile_expr_call(node, target, 1, true, false)
                } else {
                    self.compile_expr_call(node, target, 1, false, false)
                }
            }
            ExprKind::IndexName {
                expr,
                index,
                index_location,
                ..
            } => self.compile_expr_index_name(
                node,
                expr,
                index,
                *index_location,
                target,
                target_temp,
            ),
            ExprKind::IndexExpr { expr, index } => {
                self.compile_expr_index_expr(node, expr, index, target)
            }
            ExprKind::Function(f) => self.compile_expr_function(f, target),
            ExprKind::Table(items) => self.compile_expr_table(node, items, target, target_temp),
            ExprKind::Unary { op, expr } => self.compile_expr_unary(node, *op, expr, target),
            ExprKind::Binary { op, left, right } => {
                self.compile_expr_binary(node, *op, left, right, target, target_temp)
            }
            ExprKind::IfElse { .. } => self.compile_expr_if_else(node, target, target_temp),
            ExprKind::InterpString { strings, exprs } => {
                self.compile_expr_interp_string(node, strings, exprs, target, target_temp)
            }
        }
    }

    fn compile_expr_temp(&mut self, node: &'a Expr, target: u8) -> CResult<()> {
        self.compile_expr(node, target, true)
    }

    fn compile_expr_auto_temp(&mut self, node: &'a Expr, target: u8, forbidden: u8) -> CResult<u8> {
        if self.opt == 0 {
            self.compile_expr_temp(node, target)?;
            return Ok(target);
        }
        let marker = self.bc.label();
        self.compile_expr_temp(node, target)?;
        if self.bc.label() == marker + 1 {
            let insn = self.bc.last_instruction();
            if insn_op(insn) == LOP_MOVE && insn_a(insn) == target as u32 {
                let src = insn_b(insn) as u8;
                if !self.reg_captured[src as usize] && src != forbidden {
                    self.bc.undo_emit();
                    return Ok(src);
                }
            }
        }
        Ok(target)
    }

    fn compile_expr_auto(&mut self, node: &'a Expr) -> CResult<u8> {
        let reg = self.get_expr_local_reg(node);
        if reg >= 0 {
            return Ok(reg as u8);
        }
        let reg = self.alloc_reg(node.location, 1)?;
        self.compile_expr_auto_temp(node, reg, INVALID_REG)
    }

    fn compile_expr_side(&mut self, node: &'a Expr) -> CResult<()> {
        if matches!(
            node.kind,
            ExprKind::Local { .. }
                | ExprKind::Global(_)
                | ExprKind::Varargs
                | ExprKind::Function(_)
        ) || self.a.is_constant(node)
        {
            return Ok(());
        }
        let rs = self.reg_top;
        self.compile_expr_auto(node)?;
        self.reg_top = rs;
        Ok(())
    }

    fn compile_expr_temp_n(
        &mut self,
        node: &'a Expr,
        target: u8,
        target_count: u8,
        target_top: bool,
    ) -> CResult<()> {
        if target_count == 255 {
            return raise(
                node.location,
                "Exceeded result count limit; simplify the code to compile",
            );
        }
        match &node.kind {
            ExprKind::Call { .. } => {
                self.compile_expr_call(node, target, target_count, target_top, false)
            }
            ExprKind::Varargs => {
                self.compile_expr_varargs(node, target, target_count, false);
                Ok(())
            }
            _ => {
                self.compile_expr_temp(node, target)?;
                for i in 1..target_count {
                    self.bc.emit_abc(LOP_LOADNIL, target + i, 0, 0);
                }
                Ok(())
            }
        }
    }

    fn compile_expr_list_temp(
        &mut self,
        list: &'a [Expr],
        target: u8,
        target_count: u8,
        target_top: bool,
    ) -> CResult<()> {
        let count = target_count as usize;
        if list.len() == count {
            for (i, e) in list.iter().enumerate() {
                self.compile_expr_temp(e, target + i as u8)?;
            }
        } else if list.len() > count {
            for (i, e) in list.iter().take(count).enumerate() {
                self.compile_expr_temp(e, target + i as u8)?;
            }
            for e in &list[count..] {
                self.compile_expr_side(e)?;
            }
        } else if !list.is_empty() {
            for (i, e) in list[..list.len() - 1].iter().enumerate() {
                self.compile_expr_temp(e, target + i as u8)?;
            }
            let last = list.len() - 1;
            self.compile_expr_temp_n(
                &list[last],
                target + last as u8,
                target_count - last as u8,
                target_top,
            )?;
        } else {
            for i in 0..target_count {
                self.bc.emit_abc(LOP_LOADNIL, target + i, 0, 0);
            }
        }
        Ok(())
    }

    fn compile_lvalue_index(&mut self, reg: u8, index: &'a Expr) -> CResult<LValue> {
        let cv = self.a.constant(index);
        match cv {
            Constant::Number(n) if (1.0..=256.0).contains(&n) && (n as i32) as f64 == n => {
                let mut r = LValue::new(LValueKind::IndexNumber, index.location);
                r.reg = reg;
                r.number = (n as i32 - 1) as u8;
                Ok(r)
            }
            Constant::String(s) => {
                let mut r = LValue::new(LValueKind::IndexName, index.location);
                r.reg = reg;
                r.name = s;
                Ok(r)
            }
            _ => {
                let mut r = LValue::new(LValueKind::IndexExpr, index.location);
                r.reg = reg;
                r.index = self.compile_expr_auto(index)?;
                Ok(r)
            }
        }
    }

    fn compile_lvalue(&mut self, node: &'a Expr) -> CResult<LValue> {
        self.set_debug_line(node.location);
        match &node.kind {
            ExprKind::Local { local, .. } => {
                let local = *local;
                if self.is_exported(local) && !self.a.exported_functions.contains(&local) {
                    let table_reg = self.get_export_table_reg(node.location)?;
                    let mut r = LValue::new(LValueKind::IndexName, node.location);

                    r.reg = table_reg;
                    r.name = Rc::from(self.local_name(local).as_bytes());
                    return Ok(r);
                }
                let reg = self.get_local_reg(local);
                if reg >= 0 {
                    let mut r = LValue::new(LValueKind::Local, node.location);
                    r.reg = reg as u8;
                    Ok(r)
                } else {
                    let mut r = LValue::new(LValueKind::Upvalue, node.location);
                    r.upval = self.get_upval(local)?;
                    Ok(r)
                }
            }
            ExprKind::Global(name) => {
                let mut r = LValue::new(LValueKind::Global, node.location);
                r.name = Rc::from(name.as_bytes());
                Ok(r)
            }
            ExprKind::IndexName { expr, index, .. } => {
                let mut r = LValue::new(LValueKind::IndexName, node.location);
                r.reg = self.compile_expr_auto(expr)?;
                r.name = Rc::from(index.as_bytes());
                Ok(r)
            }
            ExprKind::IndexExpr { expr, index } => {
                let reg = self.compile_expr_auto(expr)?;
                self.compile_lvalue_index(reg, index)
            }
            ExprKind::Group(e)
            | ExprKind::TypeAssertion { expr: e, .. }
            | ExprKind::Instantiate(e) => self.compile_lvalue(e),
            _ => raise(node.location, "Unknown assignment expression"),
        }
    }

    fn compile_lvalue_use(&mut self, lv: &LValue, reg: u8, set: bool) -> CResult<()> {
        self.set_debug_line(lv.location);
        match lv.kind {
            LValueKind::Local => {
                if set {
                    self.bc.emit_abc(LOP_MOVE, lv.reg, reg, 0);
                } else {
                    self.bc.emit_abc(LOP_MOVE, reg, lv.reg, 0);
                }
            }
            LValueKind::Upvalue => self.bc.emit_abc(
                if set { LOP_SETUPVAL } else { LOP_GETUPVAL },
                reg,
                lv.upval,
                0,
            ),
            LValueKind::Global => {
                let cid = self.bc.add_constant_string(&lv.name);
                self.check_constant(cid, lv.location)?;
                self.bc.emit_abc(
                    if set { LOP_SETGLOBAL } else { LOP_GETGLOBAL },
                    reg,
                    0,
                    hash8(&lv.name),
                );
                self.bc.emit_aux(cid as u32);
            }
            LValueKind::IndexName => {
                let cid = self.bc.add_constant_string(&lv.name);
                self.check_constant(cid, lv.location)?;
                self.bc.emit_abc(
                    if set { LOP_SETTABLEKS } else { LOP_GETTABLEKS },
                    reg,
                    lv.reg,
                    hash8(&lv.name),
                );
                self.bc.emit_aux(cid as u32);
            }
            LValueKind::IndexNumber => self.bc.emit_abc(
                if set { LOP_SETTABLEN } else { LOP_GETTABLEN },
                reg,
                lv.reg,
                lv.number,
            ),
            LValueKind::IndexExpr => self.bc.emit_abc(
                if set { LOP_SETTABLE } else { LOP_GETTABLE },
                reg,
                lv.reg,
                lv.index,
            ),
        }
        Ok(())
    }

    fn compile_assign(&mut self, lv: &LValue, source: u8) {
        let _ = self.compile_lvalue_use(lv, source, true);
    }

    fn get_expr_local_reg(&self, node: &Expr) -> i32 {
        if let ExprKind::Local { local, .. } = &unwrap_group(node).kind {
            self.get_local_reg(*local)
        } else {
            -1
        }
    }

    fn compile_block_stat(&mut self, b: &'a Block) -> CResult<()> {
        self.set_debug_line(b.location);
        let rs = self.reg_top;
        let old_locals = self.local_stack.len();
        self.block_depth += 1;
        let mut terminates_early = false;
        for stat in &b.body {
            self.pop_stat_locals(b, stat, 0);
            self.compile_stat(stat)?;
            if self.a.always_terminates(stat) {
                terminates_early = true;
                break;
            }
        }
        self.block_depth -= 1;
        if !terminates_early {
            self.close_locals(old_locals);
        }
        self.pop_locals(old_locals);
        self.reg_top = rs;
        Ok(())
    }

    fn compile_stat_if_local(
        &mut self,
        stat: &'a Stat,
        cond: &'a Expr,
        then_body: &'a Block,
        else_body: Option<&'a Stat>,
        local: LocalId,
    ) -> CResult<()> {
        let then_terminates = self.a.block_always_terminates(then_body);

        let skip_else = self.a.is_constant_true(cond);
        let old_locals = self.local_stack.len();
        let mut else_jump = 0;
        {
            let rs = self.reg_top;
            let reg = self.alloc_reg(stat.location, 1)?;
            let allocpc = self.bc.debug_pc();
            self.compile_expr_temp(cond, reg)?;
            self.push_local(local, reg, allocpc)?;
            if !skip_else {
                else_jump = self.bc.label();
                self.bc.emit_ad(LOP_JUMPIFNOT, reg, 0);
            }
            self.compile_block_stat(then_body)?;
            if !then_terminates {
                self.close_locals(old_locals);
            }
            self.pop_locals(old_locals);
            self.reg_top = rs;
        }
        if skip_else {
            return Ok(());
        }
        if let Some(else_body) = else_body {
            if then_terminates {
                let else_label = self.bc.label();
                self.compile_stat(else_body)?;
                self.patch_jump(stat.location, else_jump, else_label)?;
            } else {
                let then_label = self.bc.label();
                self.bc.emit_ad(LOP_JUMP, 0, 0);
                let else_label = self.bc.label();
                self.compile_stat(else_body)?;
                let end_label = self.bc.label();
                self.patch_jump(stat.location, else_jump, else_label)?;
                self.patch_jump(stat.location, then_label, end_label)?;
            }
        } else {
            let end_label = self.bc.label();
            self.patch_jump(stat.location, else_jump, end_label)?;
        }
        Ok(())
    }

    fn compile_stat_if(&mut self, stat: &'a Stat) -> CResult<()> {
        let StatKind::If {
            cond,
            then_body,
            else_body,
            cond_local,
        } = &stat.kind
        else {
            unreachable!()
        };
        let else_body: Option<&'a Stat> = else_body.as_deref();

        if self.a.is_constant_false(cond) {
            if let Some(e) = else_body {
                self.compile_stat(e)?;
            }
            return Ok(());
        }
        if let ExprKind::Binary {
            op: BinaryOp::And,
            left,
            right,
        } = &cond.kind
            && self.a.is_constant_false(right)
        {
            self.compile_expr_side(left)?;
            if let Some(e) = else_body {
                self.compile_stat(e)?;
            }
            return Ok(());
        }
        if let Some(local) = cond_local {
            return self.compile_stat_if_local(stat, cond, then_body, else_body, *local);
        }

        if else_body.is_none()
            && is_stat_break(then_body)
            && !self.are_locals_captured(self.loops.last().unwrap().local_offset)
        {
            let mut else_jump = Vec::new();
            self.compile_condition_value(cond, None, &mut else_jump, true)?;
            for j in else_jump {
                self.loop_jumps.push((LoopJumpKind::Break, j));
            }
            return Ok(());
        }

        let continue_stat = extract_continue(then_body);
        if else_body.is_none()
            && continue_stat.is_some()
            && !self.are_locals_captured(self.loops.last().unwrap().local_offset_continue)
        {
            let l = self.loops.last_mut().unwrap();
            if l.continue_used.is_none() {
                l.continue_used = continue_stat;
            }
            let mut else_jump = Vec::new();
            self.compile_condition_value(cond, None, &mut else_jump, true)?;
            for j in else_jump {
                self.loop_jumps.push((LoopJumpKind::Continue, j));
            }
            return Ok(());
        }

        let mut else_jump = Vec::new();
        self.compile_condition_value(cond, None, &mut else_jump, false)?;
        self.compile_block_stat(then_body)?;

        if let Some(e) = else_body
            && !else_jump.is_empty()
        {
            if self.a.block_always_terminates(then_body) {
                let else_label = self.bc.label();
                self.compile_stat(e)?;
                self.patch_jumps(stat.location, &else_jump, else_label)?;
            } else {
                let then_label = self.bc.label();
                self.bc.emit_ad(LOP_JUMP, 0, 0);
                let else_label = self.bc.label();
                self.compile_stat(e)?;
                let end_label = self.bc.label();
                self.patch_jumps(stat.location, &else_jump, else_label)?;
                self.patch_jump(stat.location, then_label, end_label)?;
            }
        } else {
            let end_label = self.bc.label();
            self.patch_jumps(stat.location, &else_jump, end_label)?;
        }
        Ok(())
    }

    fn compile_stat_while(
        &mut self,
        stat: &'a Stat,
        cond: &'a Expr,
        body: &'a Block,
    ) -> CResult<()> {
        if self.a.is_constant_false(cond) {
            return Ok(());
        }
        let old_jumps = self.loop_jumps.len();
        let old_locals = self.local_stack.len();
        self.loops.push(Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: None,
        });
        self.has_loops = true;
        let loop_label = self.bc.label();
        let mut else_jump = Vec::new();
        self.compile_condition_value(cond, None, &mut else_jump, false)?;
        self.compile_block_stat(body)?;
        let cont_label = self.bc.label();
        let back_label = self.bc.label();
        self.set_debug_line(cond.location);
        // JUMPBACK is interruptible: every loop needs one interruptible instruction
        self.bc.emit_ad(LOP_JUMPBACK, 0, 0);
        let end_label = self.bc.label();
        self.patch_jump(stat.location, back_label, loop_label)?;
        self.patch_jumps(stat.location, &else_jump, end_label)?;
        self.patch_loop_jumps(stat.location, old_jumps, end_label, cont_label)?;
        self.loop_jumps.truncate(old_jumps);
        self.loops.pop();
        Ok(())
    }

    fn compile_stat_repeat(
        &mut self,
        stat: &'a Stat,
        body: &'a Block,
        cond: &'a Expr,
    ) -> CResult<()> {
        let old_jumps = self.loop_jumps.len();
        let old_locals = self.local_stack.len();
        self.loops.push(Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: None,
        });
        self.has_loops = true;
        let loop_label = self.bc.label();

        let rs = self.reg_top;
        let mut continue_validated = false;
        let mut condition_locals = 0;
        for (i, s) in body.body.iter().enumerate() {
            self.pop_stat_locals(body, s, old_locals);
            self.compile_stat(s)?;
            // continue must not close upvalues defined directly in the loop body before it:
            // the until expression it jumps to may capture them
            let stack_len = self.local_stack.len();
            let l = self.loops.last_mut().unwrap();
            if l.continue_used.is_none() {
                l.local_offset_continue = stack_len;
            }
            // locals after the first continue must not be read by the until condition
            if let Some(cont) = l.continue_used
                && !continue_validated
            {
                self.validate_continue_until(cont, cond, body, i + 1)?;
                continue_validated = true;
                condition_locals = self.local_stack.len();
            }
        }
        if continue_validated {
            self.set_debug_line_end(body.body[body.body.len() - 1].location);
            self.close_locals(condition_locals);
            self.pop_locals(condition_locals);
        }

        let cont_label = self.bc.label();
        let end_label;
        self.set_debug_line(cond.location);
        if self.a.is_constant_true(cond) {
            self.close_locals(old_locals);
            end_label = self.bc.label();
        } else {
            let mut skip = Vec::new();
            self.compile_condition_value(cond, None, &mut skip, true)?;
            self.close_locals(old_locals);
            let back_label = self.bc.label();
            self.bc.emit_ad(LOP_JUMPBACK, 0, 0);
            let skip_label = self.bc.label();
            self.close_locals(old_locals);
            end_label = self.bc.label();
            self.patch_jump(stat.location, back_label, loop_label)?;
            self.patch_jumps(stat.location, &skip, skip_label)?;
        }
        self.pop_locals(old_locals);
        self.patch_loop_jumps(stat.location, old_jumps, end_label, cont_label)?;
        self.loop_jumps.truncate(old_jumps);
        self.loops.pop();
        self.reg_top = rs;
        Ok(())
    }

    fn compile_inline_return(&mut self, stat: &'a Stat, list: &'a [Expr]) -> CResult<()> {
        self.set_debug_line(stat.location);
        let frame = self.inline_frames.last().unwrap();
        let (target, count, offset) = (frame.target, frame.target_count, frame.local_offset);
        self.compile_expr_list_temp(list, target, count, false)?;
        self.close_locals(offset);
        let jump = self.bc.label();
        self.bc.emit_ad(LOP_JUMP, 0, 0);
        self.inline_frames
            .last_mut()
            .unwrap()
            .return_jumps
            .push(jump);
        Ok(())
    }

    fn compile_stat_return(&mut self, stat: &'a Stat, list: &'a [Expr]) -> CResult<()> {
        if list.len() >= 255 {
            return raise(
                stat.location,
                "Exceeded return count limit; simplify the code to compile",
            );
        }
        if self.cur_fn().function_depth == 0 && self.inline_frames.is_empty() {
            self.exports.has_module_return = true;
        }
        let rs = self.reg_top;
        let mut temp = 0u8;
        let mut consecutive = false;
        let mut mult_ret = false;

        let reg = if list.is_empty() {
            -1
        } else {
            self.get_expr_local_reg(&list[0])
        };
        if reg >= 0 {
            temp = reg as u8;
            consecutive = list
                .iter()
                .enumerate()
                .skip(1)
                .all(|(i, e)| self.get_expr_local_reg(e) == temp as i32 + i as i32);
        }

        if !consecutive && list.len() > 1 && list.iter().all(|e| self.get_expr_local_reg(e) != -1) {
            let base = self.get_expr_local_reg(&list[0]) as u8;
            let mut prefix = 1;
            while prefix < list.len()
                && self.get_expr_local_reg(&list[prefix]) == base as i32 + prefix as i32
            {
                prefix += 1;
            }
            if base as u32 + prefix as u32 == self.reg_top {
                self.alloc_reg(stat.location, (list.len() - prefix) as u32)?;
                for (i, e) in list.iter().enumerate().skip(prefix) {
                    let src = self.get_expr_local_reg(e) as u8;
                    self.bc.emit_abc(LOP_MOVE, base + i as u8, src, 0);
                }
                temp = base;
                consecutive = true;
            }
        }

        if !consecutive && list.len() == 1 && !self.is_expr_mult_ret(&list[0]) {
            temp = self.alloc_reg(stat.location, 1)?;
            temp = self.compile_expr_auto_temp(&list[0], temp, INVALID_REG)?;
        } else if !consecutive && !list.is_empty() {
            temp = self.alloc_reg(stat.location, list.len() as u32)?;
            for (i, e) in list.iter().enumerate() {
                if i + 1 == list.len() {
                    mult_ret = self.compile_expr_temp_mult_ret(e, temp + i as u8)?;
                } else {
                    self.compile_expr_temp_top(e, temp + i as u8)?;
                }
            }
        }
        self.close_locals(0);
        self.bc.emit_abc(
            LOP_RETURN,
            temp,
            if mult_ret { 0 } else { list.len() as u8 + 1 },
            0,
        );
        self.reg_top = rs;
        Ok(())
    }

    fn are_locals_redundant(&self, vars: &[LocalId], values: &[Expr]) -> bool {
        if values.len() > vars.len() {
            return false;
        }
        vars.iter().all(|&l| {
            let v = self.a.variables[l as usize];
            if !v.exists || !v.constant {
                return false;
            }
            !(self.is_exported(l) && self.exports.exported_table_cid == -1)
        })
    }

    fn compile_stat_local(
        &mut self,
        stat: &'a Stat,
        vars: &'a [LocalId],
        values: &'a [Expr],
    ) -> CResult<()> {
        if self.opt >= 1 && self.debug_level <= 1 && self.are_locals_redundant(vars, values) {
            return Ok(());
        }

        if self.opt >= 1 && vars.len() == 1 && values.len() == 1 {
            if let ExprKind::Local { local: re, .. } = &unwrap_group(&values[0]).kind {
                let lv = self.a.variables[vars[0] as usize];
                let rv = self.a.variables[*re as usize];
                let reg = self.get_local_reg(*re);
                if reg >= 0
                    && !lv.written
                    && !rv.written
                    && !self.is_exported(vars[0])
                    && !self.is_exported(*re)
                {
                    return self.push_local(vars[0], reg as u8, NO_ALLOC_PC);
                }
            }

            if let Some(frame) = self.inline_frames.last()
                && frame.result_local == Some(vars[0])
            {
                let target = frame.target;
                self.compile_expr_temp(&values[0], target)?;
                return self.push_local(vars[0], target, NO_ALLOC_PC);
            }

            if let Some(target) = self.try_reuse_local_reg(vars[0]) {
                let allocpc = self.bc.debug_pc();
                self.compile_expr_temp(&values[0], target)?;
                return self.push_local(vars[0], target, allocpc);
            }
        }

        let regs = self.alloc_reg(stat.location, vars.len() as u32)?;
        let allocpc = self.bc.debug_pc();
        self.compile_expr_list_temp(values, regs, vars.len() as u8, true)?;
        for (i, &local) in vars.iter().enumerate() {
            let v = self.a.variables[local as usize];
            if self.is_exported(local) && (!v.constant || self.exports.exported_table_cid == -1) {
                self.ensure_export_table(stat.location)?;
                let name = self.local_name(local).clone();
                let cid = self.bc.add_constant_string(name.as_bytes());
                self.check_constant(cid, self.local_location(local))?;
                let table_reg = self.get_export_table_reg(stat.location)?;
                self.bc.emit_abc(
                    LOP_SETTABLEKS,
                    regs + i as u8,
                    table_reg,
                    hash8(name.as_bytes()),
                );
                self.bc.emit_aux(cid as u32);
            } else {
                self.push_local(local, regs + i as u8, allocpc)?;
            }
        }
        Ok(())
    }

    fn try_compile_unrolled_for(
        &mut self,
        stat: &'a Stat,
        var: LocalId,
        from: &'a Expr,
        to: &'a Expr,
        step: Option<&'a Expr>,
        body: &'a Block,
    ) -> CResult<bool> {
        let fromc = self.a.constant(from);
        let toc = self.a.constant(to);
        let stepc = match step {
            Some(s) => self.a.constant(s),
            None => Constant::Number(1.0),
        };
        let (Constant::Number(fromv), Constant::Number(tov), Constant::Number(stepv)) =
            (fromc, toc, stepc)
        else {
            return Ok(false);
        };
        let trip = get_trip_count(fromv, tov, stepv);
        if trip < 0 {
            return Ok(false);
        }
        if trip == 0 {
            return Ok(true);
        }
        if trip > UNROLL_THRESHOLD {
            return Ok(false);
        }
        if self.a.variables[var as usize].written {
            return Ok(false);
        }
        let cost = model_cost(&self.a, body, &[var]);
        let unrolled = compute_cost(cost, &[true]) * trip;
        let baseline = (compute_cost(cost, &[]) + 1) * trip;
        let profit = if unrolled == 0 {
            UNROLL_THRESHOLD_MAX_BOOST
        } else {
            UNROLL_THRESHOLD_MAX_BOOST.min(100 * baseline / unrolled)
        };
        let threshold = UNROLL_THRESHOLD * profit / 100;
        if unrolled > threshold {
            return Ok(false);
        }
        self.compile_unrolled_for(stat, var, body, trip, fromv, stepv)?;
        Ok(true)
    }

    fn compile_unrolled_for(
        &mut self,
        stat: &'a Stat,
        var: LocalId,
        body: &'a Block,
        trip: i32,
        from: f64,
        step: f64,
    ) -> CResult<()> {
        let old_locals = self.local_stack.len();
        let old_jumps = self.loop_jumps.len();
        self.loops.push(Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: None,
        });
        self.a.expr_changes.clear();
        self.a.local_changes.clear();
        for iv in 0..trip {
            self.a
                .locstants
                .insert(var, Constant::Number(from + iv as f64 * step));
            fold_constants(&mut self.a, FoldRoot::Stat(stat), iv == 0);
            let iter_jumps = self.loop_jumps.len();
            self.compile_block_stat(body)?;
            let cont_label = self.bc.label();
            for i in iter_jumps..self.loop_jumps.len() {
                if let (LoopJumpKind::Continue, label) = self.loop_jumps[i] {
                    self.patch_jump(stat.location, label, cont_label)?;
                }
            }
        }
        let end_label = self.bc.label();
        for i in old_jumps..self.loop_jumps.len() {
            if let (LoopJumpKind::Break, label) = self.loop_jumps[i] {
                self.patch_jump(stat.location, label, end_label)?;
            }
        }
        self.loop_jumps.truncate(old_jumps);
        self.loops.pop();
        self.a.locstants.insert(var, Constant::Unknown);
        undo_changes(&mut self.a);
        Ok(())
    }

    fn compile_stat_for(&mut self, stat: &'a Stat) -> CResult<()> {
        let StatKind::For {
            var,
            from,
            to,
            step,
            body,
        } = &stat.kind
        else {
            unreachable!()
        };
        let var = *var;
        let step: Option<&'a Expr> = step.as_ref();
        let rs = self.reg_top;

        if self.opt >= 2
            && self.a.is_constant(to)
            && self.a.is_constant(from)
            && step.is_none_or(|s| self.a.is_constant(s))
            && self.try_compile_unrolled_for(stat, var, from, to, step, body)?
        {
            self.reg_top = rs;
            return Ok(());
        }

        let old_locals = self.local_stack.len();
        let old_jumps = self.loop_jumps.len();
        self.loops.push(Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: None,
        });
        self.has_loops = true;

        let regs = self.alloc_reg(stat.location, 3)?;

        // a written index must not interfere with the internal one: copy it each iteration
        let mut varreg = regs + 2;
        let varreg_allocpc = self.bc.debug_pc();
        if self.a.variables[var as usize].written {
            varreg = self.alloc_reg(stat.location, 1)?;
        }

        self.compile_expr_temp(from, regs + 2)?;
        self.compile_expr_temp(to, regs)?;
        match step {
            Some(s) => self.compile_expr_temp(s, regs + 1)?,
            None => self.bc.emit_abc(LOP_LOADN, regs + 1, 1, 0),
        }

        let for_label = self.bc.label();
        self.bc.emit_ad(LOP_FORNPREP, regs, 0);
        let loop_label = self.bc.label();
        if varreg != regs + 2 {
            self.bc.emit_abc(LOP_MOVE, varreg, regs + 2, 0);
        }
        self.push_local(var, varreg, varreg_allocpc)?;
        self.compile_block_stat(body)?;
        self.close_locals(old_locals);
        self.pop_locals(old_locals);
        self.set_debug_line(stat.location);
        let cont_label = self.bc.label();
        let back_label = self.bc.label();
        self.bc.emit_ad(LOP_FORNLOOP, regs, 0);
        let end_label = self.bc.label();
        self.patch_jump(stat.location, for_label, end_label)?;
        self.patch_jump(stat.location, back_label, loop_label)?;
        self.patch_loop_jumps(stat.location, old_jumps, end_label, cont_label)?;
        self.loop_jumps.truncate(old_jumps);
        self.loops.pop();
        self.reg_top = rs;
        Ok(())
    }

    fn compile_stat_for_in(&mut self, stat: &'a Stat) -> CResult<()> {
        let StatKind::ForIn { vars, values, body } = &stat.kind else {
            unreachable!()
        };
        let rs = self.reg_top;
        let old_locals = self.local_stack.len();
        let old_jumps = self.loop_jumps.len();
        self.loops.push(Loop {
            local_offset: old_locals,
            local_offset_continue: old_locals,
            continue_used: None,
        });
        self.has_loops = true;

        let regs = self.alloc_reg(stat.location, 3)?;
        self.compile_expr_list_temp(values, regs, 3, true)?;

        let var_regs = self.alloc_reg(stat.location, (vars.len() as u32).max(2))?;
        let vars_allocpc = self.bc.debug_pc();

        let mut skip_op = LOP_FORGPREP;
        if self.opt >= 1 && vars.len() <= 2 {
            if values.len() == 1
                && let ExprKind::Call { func, .. } = &values[0].kind
            {
                let builtin = get_builtin(func, &self.a);
                if builtin.is_global("ipairs") {
                    skip_op = LOP_FORGPREP_INEXT;
                } else if builtin.is_global("pairs") {
                    skip_op = LOP_FORGPREP_NEXT;
                }
            } else if values.len() == 2 && !self.a.getfenv_used && !self.a.setfenv_used {
                let builtin = get_builtin(&values[0], &self.a);
                if builtin.is_global("next") {
                    skip_op = LOP_FORGPREP_NEXT;
                }
            }
        }

        let skip_label = self.bc.label();
        self.bc.emit_ad(skip_op, regs, 0);
        let loop_label = self.bc.label();
        for (i, &v) in vars.iter().enumerate() {
            self.push_local(v, var_regs + i as u8, vars_allocpc)?;
        }
        self.compile_block_stat(body)?;
        self.close_locals(old_locals);
        self.pop_locals(old_locals);
        self.set_debug_line(stat.location);
        let cont_label = self.bc.label();
        let back_label = self.bc.label();
        self.bc.emit_ad(LOP_FORGLOOP, regs, 0);
        self.bc.emit_aux(
            if skip_op == LOP_FORGPREP_INEXT {
                0x8000_0000
            } else {
                0
            } | vars.len() as u32,
        );
        let end_label = self.bc.label();
        self.patch_jump(stat.location, skip_label, back_label)?;
        self.patch_jump(stat.location, back_label, loop_label)?;
        self.patch_loop_jumps(stat.location, old_jumps, end_label, cont_label)?;
        self.loop_jumps.truncate(old_jumps);
        self.loops.pop();
        self.reg_top = rs;
        Ok(())
    }

    fn resolve_assign_conflicts(
        &mut self,
        location: Location,
        vars: &mut [Assignment],
        values: &'a [Expr],
    ) -> CResult<()> {
        struct V<'x> {
            locals: &'x [LocalState],
            conflict: [bool; 256],
            assigned: [bool; 256],
        }
        impl<'a> Visitor<'a> for V<'_> {
            fn expr(&mut self, e: &'a Expr) -> bool {
                if let ExprKind::Local { local, .. } = &e.kind {
                    let l = self.locals[*local as usize];
                    if l.allocated && self.assigned[l.reg as usize] {
                        self.conflict[l.reg as usize] = true;
                    }
                }
                true
            }
        }
        let mut v = V {
            locals: &self.locals,
            conflict: [false; 256],
            assigned: [false; 256],
        };
        for (i, var) in vars.iter().enumerate() {
            if var.lvalue.kind == LValueKind::Local {
                if let Some(e) = values.get(i) {
                    visit_expr(&mut v, e);
                }
                v.assigned[var.lvalue.reg as usize] = true;
            }
        }
        for (i, var) in vars.iter().enumerate() {
            if var.lvalue.kind != LValueKind::Local
                && let Some(e) = values.get(i)
            {
                visit_expr(&mut v, e);
            }
        }
        for e in values.iter().skip(vars.len()) {
            visit_expr(&mut v, e);
        }
        for var in vars.iter() {
            let li = &var.lvalue;
            if matches!(
                li.kind,
                LValueKind::IndexName | LValueKind::IndexNumber | LValueKind::IndexExpr
            ) && v.assigned[li.reg as usize]
            {
                v.conflict[li.reg as usize] = true;
            }
            if li.kind == LValueKind::IndexExpr && v.assigned[li.index as usize] {
                v.conflict[li.index as usize] = true;
            }
        }
        let conflict = v.conflict;
        for var in vars.iter_mut() {
            if var.lvalue.kind == LValueKind::Local && conflict[var.lvalue.reg as usize] {
                var.conflict_reg = self.alloc_reg(location, 1)?;
            }
        }
        Ok(())
    }

    fn compile_stat_assign(
        &mut self,
        stat: &'a Stat,
        vars: &'a [Expr],
        values: &'a [Expr],
    ) -> CResult<()> {
        let rs = self.reg_top;

        if vars.len() == 1 && values.len() == 1 {
            let var = self.compile_lvalue(&vars[0])?;
            if var.kind == LValueKind::Local {
                self.compile_expr(&values[0], var.reg, false)?;
            } else {
                let reg = self.compile_expr_auto(&values[0])?;
                self.set_debug_line(vars[0].location);
                self.compile_lvalue_use(&var, reg, true)?;
            }
            self.reg_top = rs;
            return Ok(());
        }

        let mut assignments = Vec::with_capacity(vars.len());
        for v in vars {
            let lvalue = self.compile_lvalue(v)?;
            assignments.push(Assignment {
                lvalue,
                conflict_reg: INVALID_REG,
                value_reg: INVALID_REG,
            });
        }
        self.resolve_assign_conflicts(stat.location, &mut assignments, values)?;

        for i in 0..vars.len().min(values.len()) {
            let value = &values[i];
            if i + 1 == values.len() && vars.len() > values.len() {
                let rest = (vars.len() - values.len() + 1) as u32;
                let temp = self.alloc_reg(stat.location, rest)?;
                self.compile_expr_temp_n(value, temp, rest as u8, true)?;
                for j in i..vars.len() {
                    assignments[j].value_reg = temp + (j - i) as u8;
                }
            } else if assignments[i].lvalue.kind == LValueKind::Local {
                let reg = if assignments[i].conflict_reg == INVALID_REG {
                    assignments[i].lvalue.reg
                } else {
                    assignments[i].conflict_reg
                };
                assignments[i].value_reg = reg;
                self.compile_expr(value, reg, false)?;
            } else {
                assignments[i].value_reg = self.compile_expr_auto(value)?;
            }
        }
        for e in values.iter().skip(vars.len()) {
            self.compile_expr_side(e)?;
        }
        for a in &assignments {
            if a.lvalue.kind != LValueKind::Local {
                self.set_debug_line(a.lvalue.location);
                self.compile_lvalue_use(&a.lvalue, a.value_reg, true)?;
            }
        }
        for a in &assignments {
            if a.lvalue.kind == LValueKind::Local && a.value_reg != a.lvalue.reg {
                self.bc.emit_abc(LOP_MOVE, a.lvalue.reg, a.value_reg, 0);
            }
        }
        self.reg_top = rs;
        Ok(())
    }

    fn compile_stat_compound_assign(
        &mut self,
        stat: &'a Stat,
        op: BinaryOp,
        var_expr: &'a Expr,
        value: &'a Expr,
    ) -> CResult<()> {
        let rs = self.reg_top;
        let var = self.compile_lvalue(var_expr)?;
        let target = if var.kind == LValueKind::Local {
            var.reg
        } else {
            self.alloc_reg(stat.location, 1)?
        };
        match op {
            BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::FloorDiv
            | BinaryOp::Mod
            | BinaryOp::Pow => {
                if var.kind != LValueKind::Local {
                    self.compile_lvalue_use(&var, target, false)?;
                }
                let rc = self.get_constant_number(value)?;
                if (0..=255).contains(&rc) {
                    self.bc
                        .emit_abc(arith_op(op, true), target, target, rc as u8);
                } else {
                    let rr = self.compile_expr_auto(value)?;
                    self.bc.emit_abc(arith_op(op, false), target, target, rr);
                }
            }
            BinaryOp::Concat => {
                let mut args = vec![value];
                unroll_concats(&mut args);
                let regs = self.alloc_reg(stat.location, 1 + args.len() as u32)?;
                self.compile_lvalue_use(&var, regs, false)?;
                for (i, a) in args.iter().enumerate() {
                    self.compile_expr_temp_top(a, regs + 1 + i as u8)?;
                }
                self.bc
                    .emit_abc(LOP_CONCAT, target, regs, regs + args.len() as u8);
            }
            _ => unreachable!(),
        }
        if var.kind != LValueKind::Local {
            self.compile_lvalue_use(&var, target, true)?;
        }
        self.reg_top = rs;
        Ok(())
    }

    fn compile_stat_function(
        &mut self,
        stat: &'a Stat,
        name: &'a Expr,
        func: &'a Rc<Function>,
    ) -> CResult<()> {
        let reg = self.get_expr_local_reg(name);
        if reg >= 0 {
            self.set_debug_line(func.location);
            return self.compile_expr_function(func, reg as u8);
        }
        let rs = self.reg_top;
        let reg = self.alloc_reg(stat.location, 1)?;
        self.set_debug_line(func.location);
        self.compile_expr_function(func, reg)?;
        let var = self.compile_lvalue(name)?;
        self.compile_lvalue_use(&var, reg, true)?;
        self.reg_top = rs;
        Ok(())
    }

    fn compile_stat(&mut self, node: &'a Stat) -> CResult<()> {
        self.set_debug_line(node.location);
        if self.coverage_level >= 1
            && !matches!(node.kind, StatKind::Block(_) | StatKind::TypeOnly { .. })
        {
            self.bc.emit_abc(LOP_COVERAGE, 0, 0, 0);
        }
        match &node.kind {
            StatKind::Block(b) => self.compile_block_stat(b),
            StatKind::If { .. } => self.compile_stat_if(node),
            StatKind::While { cond, body, .. } => self.compile_stat_while(node, cond, body),
            StatKind::Repeat { body, cond } => self.compile_stat_repeat(node, body, cond),
            StatKind::Break => {
                self.close_locals(self.loops.last().unwrap().local_offset);
                let label = self.bc.label();
                self.bc.emit_ad(LOP_JUMP, 0, 0);
                self.loop_jumps.push((LoopJumpKind::Break, label));
                Ok(())
            }
            StatKind::Continue => {
                let l = self.loops.last_mut().unwrap();
                if l.continue_used.is_none() {
                    l.continue_used = Some(node);
                }
                let offset = l.local_offset_continue;
                self.close_locals(offset);
                let label = self.bc.label();
                self.bc.emit_ad(LOP_JUMP, 0, 0);
                self.loop_jumps.push((LoopJumpKind::Continue, label));
                Ok(())
            }
            StatKind::Return(list) => {
                if self.opt >= 2 && !self.inline_frames.is_empty() {
                    self.compile_inline_return(node, list)
                } else {
                    self.compile_stat_return(node, list)
                }
            }
            StatKind::Expr(e) => {
                if let ExprKind::Call { .. } = &e.kind {
                    let target = self.reg_top as u8;
                    self.compile_expr_call(e, target, 0, false, false)
                } else {
                    self.compile_expr_side(e)
                }
            }
            StatKind::Local { vars, values, .. } => {
                for &local in vars {
                    self.check_exported_local(local, node.location)?;
                }
                self.compile_stat_local(node, vars, values)
            }
            StatKind::For { .. } => self.compile_stat_for(node),
            StatKind::ForIn { .. } => self.compile_stat_for_in(node),
            StatKind::Assign { vars, values } => self.compile_stat_assign(node, vars, values),
            StatKind::CompoundAssign { op, var, value } => {
                self.compile_stat_compound_assign(node, *op, var, value)
            }
            StatKind::Function { name, func } => self.compile_stat_function(node, name, func),
            StatKind::LocalFunction { var, func, .. } => {
                let reg = match self.try_reuse_local_reg(*var) {
                    Some(r) => r,
                    None => self.alloc_reg(node.location, 1)?,
                };
                self.push_local(*var, reg, NO_ALLOC_PC)?;
                self.compile_expr_function(func, reg)?;
                self.locals[*var as usize].debugpc = self.bc.debug_pc();
                Ok(())
            }
            StatKind::TypeOnly { exported } => {
                if *exported && self.at_top_level() {
                    self.exports.has_type_exports = true;
                }
                Ok(())
            }
        }
    }

    fn validate_continue_until(
        &self,
        cont: &'a Stat,
        cond: &'a Expr,
        body: &'a Block,
        start: usize,
    ) -> CResult<()> {
        struct V<'x, 'a> {
            c: &'x Compiler<'a>,
            locals: Vec<LocalId>,
            undef: Option<LocalId>,
        }
        impl V<'_, '_> {
            fn check(&mut self, l: LocalId) {
                if self.undef.is_none() && self.locals.contains(&l) {
                    self.undef = Some(l);
                }
            }
        }
        impl<'a> Visitor<'a> for V<'_, 'a> {
            fn expr(&mut self, e: &'a Expr) -> bool {
                if let ExprKind::Local { local, upvalue } = &e.kind {
                    if !*upvalue {
                        self.check(*local);
                    }
                    return false;
                }
                true
            }
            fn function(&mut self, f: &'a Rc<Function>) -> bool {
                if let Some(info) = self.c.functions.get(&f.id) {
                    for &uv in &info.upvals {
                        if self.c.ast_locals[uv as usize].function_depth + 1 == f.function_depth {
                            self.check(uv);
                        }
                    }
                }
                false
            }
        }
        let mut v = V {
            c: self,
            locals: Vec::new(),
            undef: None,
        };
        for s in &body.body[start..] {
            match &s.kind {
                StatKind::Local { vars, .. } => v.locals.extend_from_slice(vars),
                StatKind::LocalFunction { var, .. } => v.locals.push(*var),
                _ => {}
            }
        }
        visit_expr(&mut v, cond);
        if let Some(undef) = v.undef {
            return raise(
                cond.location,
                format!(
                    "Local {} used in the repeat..until condition is undefined because continue statement on line {} jumps over it",
                    self.local_name(undef),
                    cont.location.begin.line + 1
                ),
            );
        }
        Ok(())
    }

    fn push_local(&mut self, local: LocalId, reg: u8, _allocpc: u32) -> CResult<()> {
        if self.active_locals >= MAX_LOCALS {
            return raise(
                self.local_location(local),
                format!(
                    "Out of local registers when trying to allocate {}: exceeded limit {}",
                    self.local_name(local),
                    MAX_LOCALS
                ),
            );
        }
        self.local_stack.push(local);
        self.active_locals += 1;
        let pc = self.bc.debug_pc();
        let l = &mut self.locals[local as usize];
        l.reg = reg;
        l.allocated = true;
        l.debugpc = pc;
        self.reg_captured[reg as usize] = l.captured;
        self.local_uses[reg as usize] += 1;
        Ok(())
    }

    fn are_locals_captured(&self, start: usize) -> bool {
        self.local_stack[start..]
            .iter()
            .any(|&l| self.locals[l as usize].captured)
    }

    fn close_locals(&mut self, start: usize) {
        let mut captured = false;
        let mut capture_reg = 255u8;
        for &local in &self.local_stack[start..] {
            let l = self.locals[local as usize];
            if l.captured {
                captured = true;
                capture_reg = capture_reg.min(l.reg);
            }
        }
        if captured {
            self.bc.emit_abc(LOP_CLOSEUPVALS, capture_reg, 0, 0);
        }
    }

    fn record_local_debug_info(&mut self, ast_local: LocalId, l: LocalState, endpc: u32) {
        if self.debug_level >= 2 {
            let name = self.local_name(ast_local).clone();
            self.bc
                .push_debug_local(name.as_bytes(), l.reg, l.debugpc, endpc);
        }
    }

    fn release_local(&mut self, local: LocalId) -> bool {
        let l = &mut self.locals[local as usize];
        l.allocated = false;
        let reg = l.reg as usize;
        self.active_locals -= 1;
        self.reg_captured[reg] = false;
        self.local_uses[reg] -= 1;
        self.local_uses[reg] == 0
    }

    fn pop_locals(&mut self, start: usize) {
        for i in start..self.local_stack.len() {
            let local = self.local_stack[i];
            let l = self.locals[local as usize];
            if l.reused {
                if let Ok(pos) = self.free_local_regs.binary_search_by_key(&l.reg, |f| f.reg) {
                    let free = self.free_local_regs.remove(pos);
                    let pc = self.bc.debug_pc();
                    self.record_local_debug_info(free.ast_local, free.local, pc);
                }
                let s = &mut self.locals[local as usize];
                s.allocated = false;
                s.reused = false;
            } else if l.allocated {
                self.release_local(local);
                let pc = self.bc.debug_pc();
                self.record_local_debug_info(local, l, pc);
            }
        }
        self.local_stack.truncate(start);
    }

    fn pop_stat_locals(&mut self, owner: &'a Block, before: &'a Stat, start: usize) {
        if self.opt == 0 {
            return;
        }
        for i in start..self.local_stack.len() {
            let local = self.local_stack[i];
            let l = self.locals[local as usize];
            if !l.allocated || l.reused || l.captured {
                continue;
            }
            let var = self.a.variables[local as usize];
            if !var.exists {
                continue;
            }
            if !var.owner.is_some_and(|o| std::ptr::eq(o, owner)) || var.non_lexical_use {
                continue;
            }
            let start_pos = before.location.begin;
            let dead = match var.last_used {
                None => true,
                Some(e) => past(start_pos, e.location.end),
            };
            if dead {
                if self.release_local(local) {
                    let free = FreeLocal {
                        reg: l.reg,
                        local: l,
                        ast_local: local,
                        is_argument: i < self.arg_count,
                    };
                    let at = self.free_local_regs.partition_point(|f| f.reg < l.reg);
                    self.free_local_regs.insert(at, free);
                    self.locals[local as usize].reused = true;
                } else {
                    let pc = self.bc.debug_pc();
                    self.record_local_debug_info(local, l, pc);
                }
            }
        }
    }

    fn try_reuse_local_reg(&mut self, local: LocalId) -> Option<u8> {
        if self.is_exported(local) || self.free_local_regs.is_empty() {
            return None;
        }
        let v = self.a.variables[local as usize];
        if !v.exists || self.locals[local as usize].captured {
            return None;
        }
        let free = self.free_local_regs.pop().unwrap();
        let _ = free.is_argument;
        let pc = self.bc.debug_pc();
        self.record_local_debug_info(free.ast_local, free.local, pc);
        Some(free.reg)
    }

    fn patch_jump(&mut self, location: Location, label: usize, target: usize) -> CResult<()> {
        if self.bc.patch_jump_d(label, target).is_err() {
            return raise(location, JUMP_LIMIT);
        }
        Ok(())
    }

    fn patch_jumps(&mut self, location: Location, labels: &[usize], target: usize) -> CResult<()> {
        for &l in labels {
            self.patch_jump(location, l, target)?;
        }
        Ok(())
    }

    fn patch_loop_jumps(
        &mut self,
        location: Location,
        old_jumps: usize,
        end_label: usize,
        cont_label: usize,
    ) -> CResult<()> {
        for i in old_jumps..self.loop_jumps.len() {
            let (kind, label) = self.loop_jumps[i];
            let target = match kind {
                LoopJumpKind::Break => end_label,
                LoopJumpKind::Continue => cont_label,
            };
            self.patch_jump(location, label, target)?;
        }
        Ok(())
    }

    fn alloc_reg(&mut self, location: Location, count: u32) -> CResult<u8> {
        let top = self.reg_top;
        if top + count > MAX_REGISTERS {
            return raise(
                location,
                format!(
                    "Out of registers when trying to allocate {count} registers: exceeded limit {MAX_REGISTERS}"
                ),
            );
        }
        self.reg_top += count;
        self.stack_size = self.stack_size.max(self.reg_top);
        Ok(top as u8)
    }

    fn set_debug_line(&mut self, location: Location) {
        if self.debug_level >= 1 {
            self.bc.set_line(location.begin.line + 1);
        }
    }

    fn set_debug_line_end(&mut self, location: Location) {
        if self.debug_level >= 1 {
            self.bc.set_line(location.end.line + 1);
        }
    }
}

pub fn compile_chunk(chunk: &Chunk, options: &CompileOptions) -> CResult<Vec<u8>> {
    let mut options = options.clone();
    let mut main_flags = 0u8;
    if let Some(level) = chunk.optimize_hot_comment {
        options.optimization_level = level.min(2);
    }
    if chunk.native_module {
        main_flags |= LPF_NATIVE_MODULE;
        options.optimization_level = 2;
    }

    let root = &chunk.main.body;
    let functions = collect_functions(root);
    if functions.iter().any(|f| f.attrs.native) {
        options.optimization_level = 2;
    }

    let mut c = Compiler::new(chunk, &options);
    track_values(&mut c.a, &chunk.locals, root);
    for d in &options.disabled_builtins {
        let (object, method) = match d.split_once('.') {
            Some((o, m)) => (Some(o), m),
            None => (None, d.as_str()),
        };
        let id = builtin_function_id(
            &Builtin {
                object,
                method: Some(method),
            },
            &c.vector,
        );
        if id >= 0 {
            c.disabled_builtins.push(id);
        }
    }

    if options.optimization_level >= 1 {
        track_fenv(&mut c.a, root);
    }
    if options.optimization_level >= 2 && !c.a.getfenv_used && !c.a.setfenv_used {
        c.a.builtins_fold = true;
        c.a.builtins_fold_library_k = c.a.global_state("math") == GlobalState::Default;
    }
    if options.optimization_level >= 1 {
        let mut builtins = IdMap::default();
        analyze_builtins(&c.a, &c.vector, &c.disabled_builtins, root, &mut builtins);
        c.a.builtins = builtins;
        build_table_constant_map(&mut c.a, root);
        fold_constants(&mut c.a, FoldRoot::Block(root), false);
        predict_table_shapes(&mut c.a, root);
    }

    for f in functions {
        let mut flags = 0u8;
        c.compile_function(f, &mut flags)?;
        if flags & LPF_NATIVE_FUNCTION != 0 && main_flags & LPF_NATIVE_MODULE == 0 {
            main_flags |= LPF_NATIVE_FUNCTION;
        }
    }
    let main_id = c.compile_function(&chunk.main, &mut main_flags)?;
    c.bc.set_main(main_id);
    Ok(c.bc.serialize())
}
