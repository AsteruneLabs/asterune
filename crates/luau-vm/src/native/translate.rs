use std::collections::HashMap;
use std::mem::offset_of;

use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::immediates::Ieee32;
use cranelift_codegen::ir::types::{F32, F32X4, F64, F64X2, I8, I16, I32, I64, I64X2};
use cranelift_codegen::ir::{
    AbiParam, AliasRegionData, Block, BlockArg, Endianness, InstBuilder, JumpTableData,
    MemFlagsData, SigRef, Signature, StackSlotData, StackSlotKind, Type, UserFuncName, Value as V,
};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};

use super::{NativeProto, helpers};
use crate::bytecode::*;
use crate::gc::{FIXED_BIT, OLD_BIT, TOUCHED_BIT};
use crate::object::*;
use crate::state::*;
use crate::value::{
    T_BOOLEAN, T_BUFFER, T_FUNCTION, T_LIGHTUSERDATA, T_NIL, T_NUMBER, T_STRING, T_TABLE, T_UPVAL,
    T_USERDATA, T_VECTOR, Tag, Value,
};

const VSIZE: i32 = size_of::<Value>() as i32;
const V_PAYLOAD: i32 = offset_of!(Value, v) as i32;
const V_META: i32 = offset_of!(Value, extra) as i32;
const V_TAG: i32 = offset_of!(Value, tt) as i32;
const NODE_LOG2: i64 = size_of::<LuaNode>().trailing_zeros() as i64;

fn little() -> MemFlagsData {
    MemFlagsData::new().with_endianness(Endianness::Little)
}

fn flags() -> MemFlagsData {
    MemFlagsData::trusted()
}

#[derive(Clone, Copy, PartialEq)]
enum Payload {
    Unknown,
    F(V),
    I(V),
    U(V),
    Int(V, u8),
    V(V),
}

#[derive(Clone, Copy, PartialEq)]
enum Meta {
    Unknown,
    Tag(Tag),
    Whole(V),
    Iter,
}

#[derive(Clone, Copy)]
struct Reg {
    payload: Payload,
    meta: Meta,
    payload_dirty: bool,
    whole_dirty: bool,
    mem_tag: Option<Tag>,
    touched: u32,
    intrinsic: Option<Intrinsic>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Intrinsic {
    Random,
    Yield,
    TableFreeze,
    TableIsFrozen,
    TableFind,
}

#[derive(Clone, Copy)]
struct TemplateTable {
    node: *const LuaNode,
    lsizenode: u8,
    nodemask8: u8,
    lastfree: i32,
    tmcache: u8,
    has_mm_key: u8,
}

struct InlinedCallee {
    uid: u64,
    numparams: u8,
    maxstacksize: u8,
    code: Vec<u32>,
    k: Vec<Value>,
}

/// Returns a snapshot of `q` if it is a small, pure, straight-line 1-result leaf
/// safe to inline behind a `Proto.uid` guard without partial side effects.
unsafe fn snapshot_leaf(caller: *mut Proto, q: *mut Proto) -> Option<InlinedCallee> {
    unsafe {
        if q == caller
            || (*q).is_vararg != 0
            || (*q).nups != 0
            || !(*q).debuginsn.is_empty()
            || (*q).native_failed
            || (*q).maxstacksize > 16
        {
            return None;
        }
        let code = &(*q).code;
        if code.is_empty() || code.len() > 12 {
            return None;
        }
        let mut i = 0;
        while i < code.len() {
            let insn = code[i];
            let op = insn_op(insn);
            let len = op_length(op);
            if i + len > code.len() {
                return None;
            }
            if i + len == code.len() {
                if op != LOP_RETURN || insn_b(insn) != 2 {
                    return None;
                }
                break;
            }
            let ok = match op {
                LOP_NOP | LOP_LOADNIL | LOP_LOADN | LOP_MOVE | LOP_MINUS | LOP_NOT | LOP_ADD
                | LOP_SUB | LOP_MUL | LOP_DIV | LOP_MOD | LOP_IDIV | LOP_ADDK | LOP_SUBK
                | LOP_MULK | LOP_DIVK | LOP_MODK | LOP_IDIVK | LOP_SUBRK | LOP_DIVRK
                | LOP_GETTABLEN => true,
                LOP_LOADB => insn_c(insn) == 0,
                LOP_LOADK => matches!(
                    (*q).k.get(insn_d(insn) as usize).map(|v| v.tt),
                    Some(T_NUMBER | T_BOOLEAN | T_NIL | T_STRING)
                ),
                LOP_GETTABLEKS => (*q)
                    .k
                    .get(code[i + 1] as usize)
                    .is_some_and(|v| v.tt == T_STRING),
                _ => false,
            };
            if !ok {
                return None;
            }
            i += len;
        }
        Some(InlinedCallee {
            uid: (*q).uid,
            numparams: (*q).numparams,
            maxstacksize: (*q).maxstacksize,
            code: code.clone(),
            k: (*q).k.clone(),
        })
    }
}

const EMPTY: Reg = Reg {
    payload: Payload::Unknown,
    meta: Meta::Unknown,
    payload_dirty: false,
    whole_dirty: false,
    mem_tag: None,
    touched: 0,
    intrinsic: None,
};

const MAX_PROMOTED: usize = 12;

pub const LOOP_BITS: u8 = 33;

const MAX_INT_BITS: u8 = 52;

const MAX_CARRIED: usize = 20;

const MAX_DIRTY: usize = 16;

const SAFEPOINT_BATCH_BITS: u32 = 8;

struct Analysis {
    leader: Vec<bool>,
    entry: Vec<bool>,
    preds: Vec<u16>,
    captured: [bool; 256],
    live: Vec<Bits>,
    promoted: Vec<Vec<u32>>,
    numbers: Vec<Bits>,
    tables: Vec<Bits>,
    int_loops: HashMap<usize, i64>,
    ints: Vec<Bits>,
    speculated: Vec<Bits>,
    iters: Vec<Bits>,
    down_limits: Bits,
    counts: Bits,
    multret_args: Vec<Option<u32>>,
}

pub const SITE_NUMBERS: u8 = 0;
pub const SITE_VECTORS: u8 = 1;
pub const SITE_VECTOR_NUMBER: u8 = 2;
pub const SITE_NUMBER_VECTOR: u8 = 3;
pub const SITE_GENERIC: u8 = 4;
pub const SITE_REJOIN: u8 = 5;

const ITER_WHOLE: i64 = ((T_LIGHTUSERDATA as i64) << 32) | crate::value::LU_TAG_ITERATOR as i64;

fn exact_pow2_recip(c: f64) -> Option<f64> {
    if c.is_finite()
        && c.abs() >= 1e-300
        && c.abs() <= 1e300
        && (c.to_bits() & 0x000f_ffff_ffff_ffff) == 0
    {
        Some(1.0 / c)
    } else {
        None
    }
}

fn speculates(site: u8) -> bool {
    site == SITE_NUMBERS || site == SITE_REJOIN
}

fn is_bit32(bfid: u8) -> bool {
    matches!(
        bfid,
        LBF_BIT32_BAND
            | LBF_BIT32_BOR
            | LBF_BIT32_BXOR
            | LBF_BIT32_BTEST
            | LBF_BIT32_LSHIFT
            | LBF_BIT32_RSHIFT
            | LBF_BIT32_ARSHIFT
            | LBF_BIT32_LROTATE
            | LBF_BIT32_RROTATE
            | LBF_BIT32_BNOT
            | LBF_BIT32_COUNTLZ
            | LBF_BIT32_COUNTRZ
            | LBF_BIT32_EXTRACTK
    )
}

fn buffer_read(bfid: u8) -> Option<(Type, bool)> {
    Some(match bfid {
        LBF_BUFFER_READI8 => (I8, true),
        LBF_BUFFER_READU8 => (I8, false),
        LBF_BUFFER_READI16 => (I16, true),
        LBF_BUFFER_READU16 => (I16, false),
        LBF_BUFFER_READI32 => (I32, true),
        LBF_BUFFER_READU32 => (I32, false),
        LBF_BUFFER_READF32 => (F32, false),
        LBF_BUFFER_READF64 => (F64, false),
        _ => return None,
    })
}

fn buffer_write(bfid: u8) -> Option<Type> {
    Some(match bfid {
        LBF_BUFFER_WRITEU8 => I8,
        LBF_BUFFER_WRITEU16 => I16,
        LBF_BUFFER_WRITEU32 => I32,
        LBF_BUFFER_WRITEF32 => F32,
        LBF_BUFFER_WRITEF64 => F64,
        _ => return None,
    })
}

fn math_function1(bfid: u8) -> Option<extern "C" fn(f64) -> f64> {
    Some(match bfid {
        LBF_MATH_ACOS => helpers::math_acos,
        LBF_MATH_ASIN => helpers::math_asin,
        LBF_MATH_ATAN => helpers::math_atan,
        LBF_MATH_COS => helpers::math_cos,
        LBF_MATH_COSH => helpers::math_cosh,
        LBF_MATH_EXP => helpers::math_exp,
        LBF_MATH_LOG => helpers::math_log,
        LBF_MATH_LOG10 => helpers::math_log10,
        LBF_MATH_ROUND => helpers::math_round,
        LBF_MATH_SIN => helpers::math_sin,
        LBF_MATH_SINH => helpers::math_sinh,
        LBF_MATH_TAN => helpers::math_tan,
        LBF_MATH_TANH => helpers::math_tanh,
        _ => return None,
    })
}

fn math_function2(bfid: u8) -> Option<extern "C" fn(f64, f64) -> f64> {
    Some(match bfid {
        LBF_MATH_ATAN2 => helpers::math_atan2,
        LBF_MATH_FMOD => helpers::math_fmod,
        LBF_MATH_POW => helpers::pow,
        _ => return None,
    })
}

fn any_args(bfid: u8) -> bool {
    matches!(
        bfid,
        LBF_ASSERT
            | LBF_TYPE
            | LBF_TOSTRING
            | LBF_STRING_LEN
            | LBF_STRING_BYTE
            | LBF_VECTOR_DOT
            | LBF_VECTOR_MAGNITUDE
            | LBF_SELECT_VARARG
    )
}

fn packed_char_count(op: u8, bfid: usize, call: u32) -> Option<u32> {
    if bfid != LBF_STRING_CHAR as usize || insn_c(call) > 2 {
        return None;
    }
    let count = match op {
        LOP_FASTCALL if insn_b(call) > 0 => insn_b(call) - 1,
        LOP_FASTCALL1 => 1,
        LOP_FASTCALL2 | LOP_FASTCALL2K => 2,
        LOP_FASTCALL3 => 3,
        _ => return None,
    };
    (count < 8).then_some(count)
}

fn inline_builtin(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    pc: usize,
) -> bool {
    let insn = code[pc];
    let op = insn_op(insn);
    let bfid = insn_a(insn) as u8;
    if sites.get(pc).is_some_and(|&site| site != SITE_NUMBERS) {
        return false;
    }
    let two = matches!(
        bfid,
        LBF_MATH_MIN
            | LBF_MATH_MAX
            | LBF_BIT32_BAND
            | LBF_BIT32_BOR
            | LBF_BIT32_BXOR
            | LBF_BIT32_BTEST
            | LBF_BIT32_LSHIFT
            | LBF_BIT32_RSHIFT
            | LBF_BIT32_ARSHIFT
            | LBF_BIT32_LROTATE
            | LBF_BIT32_RROTATE
            | LBF_VECTOR
    );
    let call_at = pc + insn_c(insn) as usize + 1;
    if call_at >= code.len() || insn_op(code[call_at]) != LOP_CALL {
        return false;
    }
    let call = code[call_at];
    if op == LOP_FASTCALL2K && bfid == LBF_VECTOR_DOT {
        return k[code[pc + 1] as usize].tt == T_VECTOR && matches!(insn_c(call), 0..=2);
    }
    let matched = match op {
        LOP_FASTCALL => {
            (insn_b(call) >= 2 || multret.get(pc).copied().flatten().is_some())
                && matches!(
                    bfid,
                    LBF_BIT32_BAND | LBF_BIT32_BOR | LBF_BIT32_BXOR | LBF_MATH_MIN | LBF_MATH_MAX
                )
        }
        LOP_FASTCALL1 => {
            math_function1(bfid).is_some()
                || matches!(
                    bfid,
                    LBF_ASSERT
                        | LBF_TYPE
                        | LBF_TOSTRING
                        | LBF_STRING_LEN
                        | LBF_STRING_BYTE
                        | LBF_SELECT_VARARG
                        | LBF_MATH_DEG
                        | LBF_MATH_RAD
                        | LBF_VECTOR_MAGNITUDE
                        | LBF_MATH_SQRT
                        | LBF_MATH_ABS
                        | LBF_MATH_FLOOR
                        | LBF_MATH_CEIL
                        | LBF_MATH_SIGN
                        | LBF_BIT32_BNOT
                        | LBF_BIT32_COUNTLZ
                        | LBF_BIT32_COUNTRZ
                )
        }
        LOP_FASTCALL2 => {
            two || bfid == LBF_VECTOR_DOT
                || bfid == LBF_STRING_BYTE
                || bfid == LBF_ASSERT
                || math_function2(bfid).is_some()
                || buffer_read(bfid).is_some()
        }
        LOP_FASTCALL2K => {
            bfid == LBF_ASSERT
                || (two
                    || bfid == LBF_BIT32_EXTRACTK
                    || bfid == LBF_STRING_BYTE
                    || math_function2(bfid).is_some()
                    || buffer_read(bfid).is_some())
                    && k[code[pc + 1] as usize].tt == T_NUMBER
        }
        LOP_FASTCALL3 => {
            matches!(
                bfid,
                LBF_BIT32_BAND | LBF_BIT32_BOR | LBF_BIT32_BXOR | LBF_VECTOR | LBF_MATH_CLAMP
            ) || buffer_write(bfid).is_some()
        }
        _ => false,
    };
    let results_ok = if bfid == LBF_ASSERT {
        insn_c(call) == 1
    } else if bfid == LBF_SELECT_VARARG || buffer_write(bfid).is_some() {
        matches!(insn_c(call), 1 | 2)
    } else {
        matches!(insn_c(call), 0..=2)
    };
    if !matched || !results_ok {
        return false;
    }
    // the fallback has to be straight-line for skipping it to be sound
    let mut at = pc + op_length(op);
    while at < call_at {
        let inner = insn_op(code[at]);
        if !matches!(
            inner,
            LOP_MOVE
                | LOP_GETIMPORT
                | LOP_LOADK
                | LOP_LOADN
                | LOP_GETGLOBAL
                | LOP_GETTABLEKS
                | LOP_GETUPVAL
                | LOP_GETVARARGS
                | LOP_NOP
        ) {
            return false;
        }
        at += op_length(inner);
    }
    true
}

fn compute_multret_args(code: &[u32], k: &[Value], sites: &[u8]) -> Vec<Option<u32>> {
    let n = code.len();
    let mut targets = vec![false; n + 1];
    let mut pc = 0;
    while pc < n {
        let insn = code[pc];
        let op = insn_op(insn);
        let len = op_length(op);
        let next = pc + len;
        match op {
            LOP_LOADB if insn_c(insn) != 0 => {
                let to = pc + 1 + insn_c(insn) as usize;
                if to <= n {
                    targets[to] = true;
                }
            }
            LOP_JUMP | LOP_JUMPBACK | LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
                let to = (pc as i64 + 1 + insn_d(insn) as i64) as usize;
                if to <= n {
                    targets[to] = true;
                }
            }
            LOP_JUMPX => {
                let to = (pc as i64 + 1 + insn_e(insn) as i64) as usize;
                if to <= n {
                    targets[to] = true;
                }
            }
            LOP_JUMPIF | LOP_JUMPIFNOT | LOP_JUMPIFEQ | LOP_JUMPIFLE | LOP_JUMPIFLT
            | LOP_JUMPIFNOTEQ | LOP_JUMPIFNOTLE | LOP_JUMPIFNOTLT | LOP_JUMPXEQKNIL
            | LOP_JUMPXEQKB | LOP_JUMPXEQKN | LOP_JUMPXEQKS | LOP_FORNPREP | LOP_FORNLOOP
            | LOP_FORGLOOP => {
                let to = (pc as i64 + 1 + insn_d(insn) as i64) as usize;
                if to <= n {
                    targets[to] = true;
                }
            }
            LOP_CMPPROTO => {
                let to = (next as i64 + insn_d(insn) as i64) as usize;
                if to <= n {
                    targets[to] = true;
                }
            }
            _ => {}
        }
        pc = next;
    }

    let mut multret = vec![None; n];
    let mut prev_end: Option<u32> = None;
    let mut pc = 0;
    while pc < n {
        if targets[pc] {
            prev_end = None;
        }
        let insn = code[pc];
        let op = insn_op(insn);
        if matches!(
            op,
            LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3
        ) {
            let call_at = pc + insn_c(insn) as usize + 1;
            if op == LOP_FASTCALL
                && call_at < n
                && insn_op(code[call_at]) == LOP_CALL
                && insn_b(code[call_at]) == 0
                && let Some(end) = prev_end
            {
                let ra = insn_a(code[call_at]);
                if end > ra + 1 {
                    multret[pc] = Some(end - (ra + 1));
                }
            }
            if inline_builtin(code, k, sites, &multret, pc) {
                let call = code[call_at];
                prev_end = (insn_c(call) == 0).then_some(insn_a(call) + 1);
                pc = call_at + 1;
                continue;
            }
            multret[pc] = None;
            prev_end = None;
        } else {
            prev_end = None;
        }
        pc += op_length(op);
    }
    multret
}

fn analyze(code: &[u32], k: &[Value], sites: &[u8], not_held: &[NotHeld]) -> Analysis {
    let n = code.len();
    let multret_args = compute_multret_args(code, k, sites);
    let mut a = Analysis {
        leader: vec![false; n + 1],
        entry: vec![false; n + 1],
        preds: vec![0; n + 1],
        captured: [false; 256],
        live: liveness(code, k, sites, &multret_args),
        promoted: Vec::new(),
        numbers: Vec::new(),
        tables: Vec::new(),
        int_loops: HashMap::new(),
        ints: Vec::new(),
        speculated: Vec::new(),
        iters: Vec::new(),
        down_limits: Bits::NONE,
        counts: Bits::NONE,
        multret_args,
    };
    a.leader[0] = true;
    a.entry[0] = true;
    a.preds[0] = 2;
    let mut fallthrough = Vec::new();
    let mut pc = 0;
    while pc < n {
        let insn = code[pc];
        let op = insn_op(insn);
        let len = op_length(op);
        let next = pc + len;
        let site = sites.get(pc).copied().unwrap_or(SITE_NUMBERS);
        let edge = |a: &mut Analysis, to: usize| {
            a.leader[to] = true;
            a.preds[to] += 1;
            if to <= pc {
                a.entry[to] = true;
            }
        };
        match op {
            LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3 => {
                if inline_builtin(code, k, sites, &a.multret_args, pc) {
                    let after = pc + insn_c(insn) as usize + 2;
                    fallthrough.push(after);
                    pc = after;
                    continue;
                }
                edge(&mut a, next);
                edge(&mut a, pc + insn_c(insn) as usize + 2);
            }
            LOP_FORNPREP if site == SITE_GENERIC => {
                a.leader[next] = true;
            }
            LOP_LOADB if insn_c(insn) != 0 => {
                edge(&mut a, pc + 1 + insn_c(insn) as usize);
                a.leader[next] = true;
            }
            LOP_JUMP | LOP_JUMPBACK => {
                edge(&mut a, (pc as i64 + 1 + insn_d(insn) as i64) as usize);
                a.leader[next] = true;
            }
            LOP_JUMPX => {
                edge(&mut a, (pc as i64 + 1 + insn_e(insn) as i64) as usize);
                a.leader[next] = true;
            }
            LOP_JUMPIF | LOP_JUMPIFNOT | LOP_JUMPIFEQ | LOP_JUMPIFLE | LOP_JUMPIFLT
            | LOP_JUMPIFNOTEQ | LOP_JUMPIFNOTLE | LOP_JUMPIFNOTLT | LOP_JUMPXEQKNIL
            | LOP_JUMPXEQKB | LOP_JUMPXEQKN | LOP_JUMPXEQKS | LOP_FORNPREP | LOP_FORNLOOP
            | LOP_FORGLOOP => {
                let target = (pc as i64 + 1 + insn_d(insn) as i64) as usize;
                edge(&mut a, target);
                edge(&mut a, next);
            }
            LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
                edge(&mut a, (pc as i64 + 1 + insn_d(insn) as i64) as usize);
                a.leader[next] = true;
            }
            LOP_CMPPROTO => {
                edge(&mut a, (next as i64 + insn_d(insn) as i64) as usize);
                edge(&mut a, next);
            }
            LOP_RETURN => {
                a.leader[next] = true;
            }
            LOP_CALL => {
                a.leader[next] = true;
                a.entry[next] = true;
                fallthrough.push(next);
            }
            LOP_CAPTURE => {
                if insn_a(insn) == LCT_REF {
                    a.captured[insn_b(insn) as usize] = true;
                }
                fallthrough.push(next);
            }
            _ if !translated(op) => {
                a.leader[next] = true;
            }
            _ => fallthrough.push(next),
        }
        pc = next;
    }
    for to in fallthrough {
        if a.leader[to] {
            a.preds[to] += 1;
        }
    }
    let mut reads_of = [0u32; 256];
    let mut pc = 0;
    while pc < n {
        let (reads, _) = reads_writes(code, k, sites, &a.multret_args, pc);
        if reads != Bits::ALL {
            for r in 0..256u32 {
                if reads.has(r) {
                    reads_of[r as usize] += 1;
                }
            }
        }
        pc += op_length(insn_op(code[pc]));
    }
    a.int_loops = integer_loops(code, k, sites, &a.multret_args);
    let captured = a.captured;
    a.int_loops.retain(|&pc, _| {
        let r = insn_a(code[pc]) as usize;
        !captured[r] && !captured[r + 1] && !captured[r + 2]
    });
    for (&pc, &step) in &a.int_loops {
        a.counts.add(insn_a(code[pc]) + 2);
        if step < 0 {
            a.down_limits.add(insn_a(code[pc]));
        }
    }
    let mut allowed: Vec<Option<Bits>> = vec![None; n + 1];
    let (wanted_numbers, wanted_tables) =
        wanted_in_loops(code, k, sites, &a.multret_args, &a.entry, &a.live, not_held);
    let wanted_iters = wanted_positions(code);
    for round in 0..5 {
        let numbers = known(
            code,
            k,
            sites,
            &a.multret_args,
            &a.captured,
            &allowed,
            not_held,
            0,
            &wanted_numbers,
            number_transfer,
        );
        let tables = known(
            code,
            k,
            sites,
            &a.multret_args,
            &a.captured,
            &allowed,
            not_held,
            1,
            &wanted_tables,
            table_transfer,
        );
        let iters = known(
            code,
            k,
            sites,
            &a.multret_args,
            &a.captured,
            &allowed,
            not_held,
            3,
            &wanted_iters,
            iter_transfer,
        );
        a.promoted = (0..=n)
            .map(|pc| {
                if pc < n && a.leader[pc] && (a.entry[pc] || a.preds[pc] > 1) && pc != 0 {
                    let mut promoted: Vec<u32> = (0..256)
                        .filter(|&r| {
                            (numbers[pc].has(r) || tables[pc].has(r) || iters[pc].has(r))
                                && a.live[pc].has(r)
                                && !a.captured[r as usize]
                        })
                        .collect();
                    if promoted.len() > MAX_PROMOTED {
                        promoted.sort_by_key(|&r| std::cmp::Reverse(reads_of[r as usize]));
                        promoted.truncate(MAX_PROMOTED);
                        promoted.sort_unstable();
                    }
                    promoted
                } else {
                    Vec::new()
                }
            })
            .collect();
        let mut settled = true;
        for pc in 0..n {
            if !a.entry[pc] || pc == 0 {
                continue;
            }
            let mut checked = Bits::NONE;
            for &r in &a.promoted[pc] {
                checked.add(r);
            }
            let unchecked = (0..256u32).any(|r| {
                (numbers[pc].has(r) || tables[pc].has(r) || iters[pc].has(r))
                    && a.live[pc].has(r)
                    && !checked.has(r)
            });
            if unchecked {
                allowed[pc] = Some(checked);
                settled = false;
            }
        }
        a.numbers = numbers;
        a.tables = tables;
        a.iters = iters;
        if settled {
            break;
        }
        if round == 3 {
            for pc in 0..n {
                if a.entry[pc] {
                    allowed[pc] = Some(Bits::NONE);
                }
            }
        }
    }
    let checked: Vec<Option<Bits>> = (0..=n)
        .map(|pc| {
            (pc < n && a.entry[pc]).then(|| {
                let mut bits = Bits::NONE;
                for &r in &a.promoted[pc] {
                    bits.add(r);
                }
                bits
            })
        })
        .collect();
    a.ints = integer_registers(code, k, sites, &a.multret_args, &a.int_loops, &checked);
    let wanted = wanted_as_index(code, sites);
    if wanted != Bits::NONE {
        let all = whole_registers(
            code,
            k,
            sites,
            &a.multret_args,
            &a.int_loops,
            &checked,
            wanted,
            &wanted_numbers,
            not_held,
        );
        a.speculated = all
            .iter()
            .zip(&a.ints)
            .map(|(all, loops)| {
                let mut only = *all;
                for i in 0..4 {
                    only.0[i] &= !loops.0[i];
                }
                only
            })
            .collect();
        a.ints = all;
    } else {
        a.speculated = vec![Bits::NONE; n + 1];
    }
    a
}

fn whole_constant(value: &Value) -> Option<i64> {
    let n = value.n();
    (value.tt == T_NUMBER
        && n.fract() == 0.0
        && n.abs() < 1e9
        && (n != 0.0 || n.is_sign_positive()))
    .then_some(n as i64)
}

fn power_of_two(value: &Value) -> Option<u32> {
    let c = whole_constant(value)?;
    (c > 0 && (c as u64).is_power_of_two() && c < (1 << 24)).then(|| c.trailing_zeros())
}

fn small_factor(value: &Value) -> Option<i64> {
    whole_constant(value).filter(|&c| c > 0 && c < (1 << 15))
}

fn wanted_as_index(code: &[u32], sites: &[u8]) -> Bits {
    let mut wanted = Bits::NONE;
    let mut starts = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        let op = insn_op(code[pc]);
        if matches!(op, LOP_GETTABLE | LOP_SETTABLE)
            && sites.get(pc).is_none_or(|&site| speculates(site))
        {
            wanted.add(insn_c(code[pc]));
        }
        starts.push(pc);
        pc += op_length(op);
    }
    if wanted == Bits::NONE {
        return wanted;
    }
    let mut changed = true;
    while changed {
        changed = false;
        for &pc in &starts {
            let insn = code[pc];
            if !wanted.has(insn_a(insn)) {
                continue;
            }
            let from: &[u32] = match insn_op(insn) {
                LOP_MOVE | LOP_ADDK | LOP_SUBK | LOP_MULK | LOP_MODK | LOP_IDIVK => &[insn_b(insn)],
                LOP_SUBRK => &[insn_c(insn)],
                LOP_ADD | LOP_SUB => &[insn_b(insn), insn_c(insn)],
                _ => &[],
            };
            for &r in from {
                if !wanted.has(r) {
                    wanted.add(r);
                    changed = true;
                }
            }
        }
    }
    wanted
}

fn whole_result(code: &[u32], k: &[Value], sites: &[u8], pc: usize, known: &Bits) -> Option<u32> {
    let insn = code[pc];
    if sites.get(pc).is_some_and(|&site| site != SITE_NUMBERS) {
        return None;
    }
    let (a, b, c) = (insn_a(insn), insn_b(insn), insn_c(insn));
    let constant = |index: u32| k.get(index as usize);
    let holds = match insn_op(insn) {
        LOP_LENGTH | LOP_LOADN => true,
        LOP_LOADK => constant(insn_d(insn) as u32).is_some_and(|v| whole_constant(v).is_some()),
        LOP_ADD | LOP_SUB => known.has(b) && known.has(c),
        LOP_ADDK | LOP_SUBK => {
            known.has(b) && constant(c).is_some_and(|v| whole_constant(v).is_some())
        }
        LOP_SUBRK => known.has(c) && constant(b).is_some_and(|v| whole_constant(v).is_some()),
        LOP_MULK => known.has(b) && constant(c).is_some_and(|v| small_factor(v).is_some()),
        LOP_MODK | LOP_IDIVK => {
            known.has(b) && constant(c).is_some_and(|v| power_of_two(v).is_some())
        }
        _ => false,
    };
    holds.then_some(a)
}

fn whole_registers(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    loops: &HashMap<usize, i64>,
    entry_limits: &[Option<Bits>],
    wanted: Bits,
    wanted_numbers: &[Bits],
    not_held: &[NotHeld],
) -> Vec<Bits> {
    let n = code.len();
    let mut starts = Vec::with_capacity(n);
    let mut pc = 0;
    while pc < n {
        starts.push(pc);
        pc += op_length(insn_op(code[pc]));
    }
    let mut state = vec![Bits::ALL; n + 1];
    state[0] = Bits::NONE;
    let limit_at = |pc: usize| -> Bits {
        let mut limit = entry_limits.get(pc).copied().flatten().unwrap_or(Bits::ALL);
        if let Some(seen) = not_held.get(pc) {
            for i in 0..4 {
                limit.0[i] &= !seen[2].0[i];
            }
        }
        limit
    };
    for pc in 0..=n {
        let limit = limit_at(pc);
        for i in 0..4 {
            state[pc].0[i] &= limit.0[i];
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for &pc in &starts {
            let insn = code[pc];
            let op = insn_op(insn);
            let a = insn_a(insn);
            let mut out = state[pc];
            match op {
                LOP_FORNPREP | LOP_FORNLOOP if loops.contains_key(&pc) => {
                    out.add(a);
                    out.add(a + 2);
                }
                LOP_MOVE => {
                    let is = out.has(insn_b(insn));
                    set_known(&mut out, a, is);
                }
                LOP_FORGLOOP | LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
                    out.remove_from(a)
                }
                LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3
                    if !inline_builtin(code, k, sites, multret, pc) =>
                {
                    out.remove_from(insn_a(code[pc + insn_c(insn) as usize + 1]));
                }
                _ => {
                    let result = whole_result(code, k, sites, pc, &out);
                    let (reads, writes) = reads_writes(code, k, sites, multret, pc);
                    if reads == Bits::ALL {
                        out = Bits::NONE;
                    } else {
                        for i in 0..4 {
                            out.0[i] &= !writes.0[i];
                        }
                    }
                    if let Some(r) = result
                        && wanted.has(r)
                    {
                        out.add(r);
                    }
                }
            }
            for s in successors(code, k, sites, multret, pc)
                .into_iter()
                .flatten()
            {
                if s <= n {
                    let mut met = state[s];
                    let limit = limit_at(s);
                    for i in 0..4 {
                        let arriving = if s > pc {
                            out.0[i] | (wanted_numbers[s].0[i] & wanted.0[i])
                        } else {
                            out.0[i]
                        };
                        met.0[i] &= arriving & limit.0[i];
                    }
                    if met != state[s] {
                        state[s] = met;
                        changed = true;
                    }
                }
            }
        }
    }
    state
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Bits([u64; 4]);

pub type NotHeld = [Bits; 4];

impl Bits {
    const NONE: Bits = Bits([0; 4]);
    const ALL: Bits = Bits([u64::MAX; 4]);

    pub fn has(&self, r: u32) -> bool {
        self.0[r as usize / 64] & (1 << (r % 64)) != 0
    }
    pub fn add(&mut self, r: u32) {
        self.0[r as usize / 64] |= 1 << (r % 64);
    }
    fn remove(&mut self, r: u32) {
        self.0[r as usize / 64] &= !(1 << (r % 64));
    }
    fn add_range(&mut self, from: u32, count: u32) {
        for r in from..(from + count).min(256) {
            self.add(r);
        }
    }
    fn remove_from(&mut self, from: u32) {
        for r in from..256 {
            self.remove(r);
        }
    }
    fn add_from(&mut self, from: u32) {
        self.add_range(from, 256 - from.min(256));
    }
    fn union(&mut self, other: &Bits) {
        for i in 0..4 {
            self.0[i] |= other.0[i];
        }
    }
}

fn successors(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    pc: usize,
) -> [Option<usize>; 2] {
    let insn = code[pc];
    let op = insn_op(insn);
    let next = pc + op_length(op);
    let target = (pc as i64 + 1 + insn_d(insn) as i64) as usize;
    match op {
        LOP_RETURN => [None, None],
        LOP_JUMP | LOP_JUMPBACK | LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
            [Some(target), None]
        }
        LOP_JUMPX => [Some((pc as i64 + 1 + insn_e(insn) as i64) as usize), None],
        LOP_JUMPIF | LOP_JUMPIFNOT | LOP_JUMPIFEQ | LOP_JUMPIFLE | LOP_JUMPIFLT
        | LOP_JUMPIFNOTEQ | LOP_JUMPIFNOTLE | LOP_JUMPIFNOTLT | LOP_JUMPXEQKNIL | LOP_JUMPXEQKB
        | LOP_JUMPXEQKN | LOP_JUMPXEQKS | LOP_FORNPREP | LOP_FORNLOOP | LOP_FORGLOOP => {
            [Some(target), Some(next)]
        }
        LOP_LOADB if insn_c(insn) != 0 => [Some(pc + 1 + insn_c(insn) as usize), None],
        LOP_CMPPROTO => [
            Some((next as i64 + insn_d(insn) as i64) as usize),
            Some(next),
        ],
        LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3 => {
            let after = pc + insn_c(insn) as usize + 2;
            if inline_builtin(code, k, sites, multret, pc) {
                [Some(after), None]
            } else {
                [Some(next), Some(after)]
            }
        }
        _ => [Some(next), None],
    }
}

fn reads_writes(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    pc: usize,
) -> (Bits, Bits) {
    let insn = code[pc];
    let op = insn_op(insn);
    let (a, b, c) = (insn_a(insn), insn_b(insn), insn_c(insn));
    let aux = code.get(pc + 1).copied().unwrap_or(0);
    let (mut reads, mut writes) = (Bits::NONE, Bits::NONE);
    match op {
        LOP_NOP | LOP_JUMP | LOP_JUMPBACK | LOP_JUMPX | LOP_COVERAGE | LOP_FASTPCALL
        | LOP_CLOSEUPVALS | LOP_PREPVARARGS => {}
        LOP_GETVARARGS if b == 0 => writes.add_from(a),
        LOP_GETVARARGS => writes.add_range(a, b - 1),
        LOP_LOADNIL | LOP_LOADB | LOP_LOADN | LOP_LOADK | LOP_LOADKX | LOP_GETIMPORT
        | LOP_GETGLOBAL | LOP_GETUPVAL | LOP_NEWTABLE | LOP_DUPTABLE | LOP_DUPCLOSURE
        | LOP_NEWCLOSURE => writes.add(a),
        LOP_MOVE | LOP_NOT | LOP_MINUS | LOP_LENGTH | LOP_GETTABLEKS | LOP_GETTABLEN | LOP_ADDK
        | LOP_SUBK | LOP_MULK | LOP_DIVK | LOP_MODK | LOP_POWK | LOP_IDIVK | LOP_ANDK | LOP_ORK => {
            reads.add(b);
            writes.add(a);
        }
        LOP_SUBRK | LOP_DIVRK => {
            reads.add(c);
            writes.add(a);
        }
        LOP_ADD | LOP_SUB | LOP_MUL | LOP_DIV | LOP_MOD | LOP_POW | LOP_IDIV | LOP_AND | LOP_OR
        | LOP_GETTABLE => {
            reads.add(b);
            reads.add(c);
            writes.add(a);
        }
        LOP_SETTABLE => {
            reads.add(a);
            reads.add(b);
            reads.add(c);
        }
        LOP_SETTABLEKS | LOP_SETTABLEN => {
            reads.add(a);
            reads.add(b);
        }
        LOP_SETUPVAL | LOP_SETGLOBAL | LOP_JUMPIF | LOP_JUMPIFNOT | LOP_JUMPXEQKNIL
        | LOP_JUMPXEQKB | LOP_JUMPXEQKN | LOP_JUMPXEQKS | LOP_CMPPROTO => reads.add(a),
        LOP_JUMPIFEQ | LOP_JUMPIFLE | LOP_JUMPIFLT | LOP_JUMPIFNOTEQ | LOP_JUMPIFNOTLE
        | LOP_JUMPIFNOTLT => {
            reads.add(a);
            reads.add(aux);
        }
        LOP_CAPTURE => {
            if a != LCT_UPVAL {
                reads.add(b);
            }
        }
        LOP_NAMECALL => {
            reads.add(b);
            writes.add(a);
            writes.add(a + 1);
        }
        LOP_CONCAT => {
            reads.add_range(b, c + 1 - b);
            writes.add(a);
        }
        LOP_FORNPREP => reads.add_range(a, 3),
        LOP_FORNLOOP => reads.add_range(a, 3),
        LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => reads.add_range(a, 3),
        LOP_FORGLOOP => reads.add_range(a, 3),
        LOP_CALL => {
            writes.add_from(a);
            if b == 0 {
                reads.add_from(a);
            } else {
                reads.add_range(a, b);
            }
        }
        LOP_RETURN => {
            if b == 0 {
                reads.add_from(a);
            } else {
                reads.add_range(a, b - 1);
            }
        }
        LOP_FASTCALL if !inline_builtin(code, k, sites, multret, pc) => reads = Bits::ALL,
        LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3 => {
            if op == LOP_FASTCALL {
                let call = code[pc + c as usize + 1];
                let count = if insn_b(call) == 0 {
                    multret[pc].unwrap()
                } else {
                    insn_b(call) - 1
                };
                reads.add_range(insn_a(call) + 1, count);
            } else {
                reads.add(b);
            }
            if op == LOP_FASTCALL2 {
                reads.add(aux);
            } else if op == LOP_FASTCALL3 {
                reads.add(aux & 0xff);
                reads.add((aux >> 8) & 0xff);
            }
            if inline_builtin(code, k, sites, multret, pc) {
                let call_at = pc + c as usize + 1;
                let mut at = pc + op_length(op);
                while at < call_at {
                    let (inner, _) = reads_writes(code, k, sites, multret, at);
                    reads.union(&inner);
                    at += op_length(insn_op(code[at]));
                }
                writes.add(insn_a(code[call_at]));
            }
        }
        _ => reads = Bits::ALL,
    }
    (reads, writes)
}

fn liveness(code: &[u32], k: &[Value], sites: &[u8], multret: &[Option<u32>]) -> Vec<Bits> {
    let n = code.len();
    let mut starts = Vec::with_capacity(n);
    let mut pc = 0;
    while pc < n {
        starts.push(pc);
        pc += op_length(insn_op(code[pc]));
    }
    let flow: Vec<_> = starts
        .iter()
        .map(|&pc| {
            (
                pc,
                successors(code, k, sites, multret, pc),
                reads_writes(code, k, sites, multret, pc),
            )
        })
        .collect();
    let mut live = vec![Bits::NONE; n + 1];
    let mut changed = true;
    while changed {
        changed = false;
        for &(pc, succs, (reads, writes)) in flow.iter().rev() {
            let mut out = Bits::NONE;
            for s in succs.into_iter().flatten() {
                if s <= n {
                    out.union(&live[s]);
                }
            }
            for i in 0..4 {
                out.0[i] &= !writes.0[i];
            }
            out.union(&reads);
            if out != live[pc] {
                live[pc] = out;
                changed = true;
            }
        }
    }
    live
}

fn wanted_in_loops(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    entry: &[bool],
    live: &[Bits],
    not_held: &[NotHeld],
) -> (Vec<Bits>, Vec<Bits>) {
    let n = code.len();
    let mut starts = Vec::with_capacity(n);
    let mut pc = 0;
    let mut headers = vec![false; n + 1];
    while pc < n {
        starts.push(pc);
        for s in successors(code, k, sites, multret, pc)
            .into_iter()
            .flatten()
        {
            if s <= pc && s < n && entry[s] {
                headers[s] = true;
            }
        }
        pc += op_length(insn_op(code[pc]));
    }
    let uses = |pc: usize, transfer: Transfer, reads: &Bits| {
        let mut after = Bits::NONE;
        transfer(code, k, sites, multret, pc, &mut after);
        for i in 0..4 {
            after.0[i] &= reads.0[i];
        }
        after
    };
    let flow: Vec<_> = starts
        .iter()
        .map(|&pc| {
            let (reads, writes) = reads_writes(code, k, sites, multret, pc);
            (
                pc,
                successors(code, k, sites, multret, pc),
                writes,
                uses(pc, number_transfer, &reads),
                uses(pc, table_transfer, &reads),
            )
        })
        .collect();
    let mut numbers = vec![Bits::NONE; n + 1];
    let mut tables = vec![Bits::NONE; n + 1];
    let mut changed = true;
    while changed {
        changed = false;
        for &(pc, succs, writes, used_numbers, used_tables) in flow.iter().rev() {
            for (state, used) in [(&mut numbers, used_numbers), (&mut tables, used_tables)] {
                let mut out = Bits::NONE;
                for s in succs.into_iter().flatten() {
                    if s <= n {
                        out.union(&state[s]);
                    }
                }
                for i in 0..4 {
                    out.0[i] &= !writes.0[i];
                }
                out.union(&used);
                if out != state[pc] {
                    state[pc] = out;
                    changed = true;
                }
            }
        }
    }
    for pc in 0..=n {
        let header = pc < n && headers[pc];
        let seen = not_held.get(pc).copied().unwrap_or_default();
        for i in 0..4 {
            let live = if header { live[pc].0[i] } else { 0 };
            numbers[pc].0[i] &= live & !seen[0].0[i];
            tables[pc].0[i] &= live & !numbers[pc].0[i] & !seen[1].0[i];
        }
    }
    (numbers, tables)
}

type Transfer = fn(&[u32], &[Value], &[u8], &[Option<u32>], usize, &mut Bits);

fn known(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    captured: &[bool; 256],
    allowed: &[Option<Bits>],
    not_held: &[NotHeld],
    kind: usize,
    wanted: &[Bits],
    transfer: Transfer,
) -> Vec<Bits> {
    let n = code.len();
    let mut starts = Vec::with_capacity(n);
    let mut pc = 0;
    while pc < n {
        starts.push(pc);
        pc += op_length(insn_op(code[pc]));
    }
    let mut state = vec![Bits::ALL; n + 1];
    state[0] = Bits::NONE;
    for (pc, limit) in allowed.iter().enumerate() {
        if let Some(limit) = limit {
            state[pc] = *limit;
        }
        if let Some(seen) = not_held.get(pc) {
            for i in 0..4 {
                state[pc].0[i] &= !seen[kind].0[i];
            }
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for &pc in &starts {
            let mut out = state[pc];
            transfer(code, k, sites, multret, pc, &mut out);
            for r in 0..256 {
                if captured[r] {
                    out.remove(r as u32);
                }
            }
            for s in successors(code, k, sites, multret, pc)
                .into_iter()
                .flatten()
            {
                if s > n {
                    continue;
                }
                let mut met = state[s];
                for i in 0..4 {
                    let arriving = if s > pc || insn_op(code[pc]) == LOP_FORGLOOP {
                        out.0[i] | wanted[s].0[i]
                    } else {
                        out.0[i]
                    };
                    met.0[i] &= arriving;
                    if let Some(limit) = allowed.get(s).copied().flatten() {
                        met.0[i] &= limit.0[i];
                    }
                    if let Some(seen) = not_held.get(s) {
                        met.0[i] &= !seen[kind].0[i];
                    }
                }
                if met != state[s] {
                    state[s] = met;
                    changed = true;
                }
            }
        }
    }
    state
}

fn wanted_positions(code: &[u32]) -> Vec<Bits> {
    let mut wanted = vec![Bits::NONE; code.len() + 1];
    let mut pc = 0;
    while pc < code.len() {
        let insn = code[pc];
        let op = insn_op(insn);
        if op == LOP_FORGLOOP && code[pc + 1] & 0xff <= 2 {
            let body = (pc as i64 + 1 + insn_d(insn) as i64) as usize;
            let position = insn_a(insn) + 2;
            wanted[pc].add(position);
            wanted[body].add(position);
        }
        pc += op_length(op);
    }
    wanted
}

fn iter_transfer(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    pc: usize,
    known: &mut Bits,
) {
    let insn = code[pc];
    let op = insn_op(insn);
    let a = insn_a(insn);
    match op {
        LOP_FORGLOOP => {
            let inline = code[pc + 1] & 0xff <= 2;
            known.remove_from(a + 2);
            if inline {
                known.add(a + 2);
            }
        }
        LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => known.remove_from(a),
        LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3
            if !inline_builtin(code, k, sites, multret, pc) =>
        {
            known.remove_from(insn_a(code[pc + insn_c(insn) as usize + 1]));
        }
        _ => {
            let (reads, writes) = reads_writes(code, k, sites, multret, pc);
            if reads == Bits::ALL {
                *known = Bits::NONE;
            } else {
                for i in 0..4 {
                    known.0[i] &= !writes.0[i];
                }
            }
        }
    }
}

fn table_transfer(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    pc: usize,
    known: &mut Bits,
) {
    let insn = code[pc];
    let op = insn_op(insn);
    let (a, b, c) = (insn_a(insn), insn_b(insn), insn_c(insn));
    let speculated = sites.get(pc).is_none_or(|&site| speculates(site));
    match op {
        LOP_NEWTABLE | LOP_DUPTABLE => known.add(a),
        LOP_LENGTH if sites.get(pc).is_none_or(|&site| site == SITE_NUMBERS) => {
            known.remove(a);
            known.add(b);
        }
        LOP_MOVE => {
            let is = known.has(b);
            set_known(known, a, is);
        }
        LOP_GETTABLE | LOP_GETTABLEKS | LOP_GETTABLEN if speculated => {
            known.add(b);
            known.remove(a);
        }
        LOP_SETTABLE | LOP_SETTABLEKS | LOP_SETTABLEN if speculated => known.add(b),
        LOP_NAMECALL if speculated => {
            known.add(b);
            known.remove(a);
            known.add(a + 1);
        }
        LOP_FORGLOOP | LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
            known.remove_from(a)
        }
        LOP_CONCAT => {
            known.remove(a);
            for r in b..=c {
                known.remove(r);
            }
        }
        LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3
            if !inline_builtin(code, k, sites, multret, pc) =>
        {
            known.remove_from(insn_a(code[pc + c as usize + 1]));
        }
        _ => {
            let (reads, writes) = reads_writes(code, k, sites, multret, pc);
            if reads == Bits::ALL {
                *known = Bits::NONE;
            } else {
                for i in 0..4 {
                    known.0[i] &= !writes.0[i];
                }
            }
        }
    }
}

fn number_transfer(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    pc: usize,
    known: &mut Bits,
) {
    let insn = code[pc];
    let op = insn_op(insn);
    let (a, b, c) = (insn_a(insn), insn_b(insn), insn_c(insn));
    let aux = code.get(pc + 1).copied().unwrap_or(0);
    let numbers = sites.get(pc).is_none_or(|&site| site == SITE_NUMBERS);
    match op {
        LOP_NOP | LOP_JUMP | LOP_JUMPBACK | LOP_JUMPX | LOP_COVERAGE | LOP_FASTPCALL
        | LOP_CAPTURE | LOP_CLOSEUPVALS | LOP_JUMPIF | LOP_JUMPIFNOT | LOP_JUMPXEQKNIL
        | LOP_JUMPXEQKB | LOP_JUMPXEQKN | LOP_JUMPXEQKS | LOP_SETGLOBAL | LOP_SETUPVAL
        | LOP_SETTABLE | LOP_SETTABLEKS | LOP_SETTABLEN | LOP_SETLIST | LOP_CMPPROTO
        | LOP_JUMPIFEQ | LOP_JUMPIFNOTEQ => {}
        LOP_LOADN => known.add(a),
        LOP_LOADK => set_known(
            known,
            a,
            unsafe { k.get_unchecked(insn_d(insn) as usize).tt } == T_NUMBER,
        ),
        LOP_LOADKX => set_known(
            known,
            a,
            unsafe { k.get_unchecked(aux as usize).tt } == T_NUMBER,
        ),
        LOP_MOVE => {
            let is = known.has(b);
            set_known(known, a, is);
        }
        LOP_LOADNIL | LOP_LOADB | LOP_GETIMPORT | LOP_GETGLOBAL | LOP_GETUPVAL | LOP_NEWTABLE
        | LOP_DUPTABLE | LOP_DUPCLOSURE | LOP_NEWCLOSURE | LOP_NOT | LOP_GETTABLEKS
        | LOP_GETTABLEN | LOP_GETTABLE | LOP_AND | LOP_OR | LOP_ANDK | LOP_ORK | LOP_CONCAT => {
            known.remove(a)
        }
        LOP_LENGTH => set_known(known, a, numbers),
        LOP_NAMECALL => {
            known.remove(a);
            known.remove(a + 1);
        }
        LOP_ADD | LOP_SUB | LOP_MUL | LOP_DIV | LOP_MOD | LOP_POW | LOP_IDIV if numbers => {
            known.add(b);
            known.add(c);
            known.add(a);
        }
        LOP_ADDK | LOP_SUBK | LOP_MULK | LOP_DIVK | LOP_MODK | LOP_POWK | LOP_IDIVK | LOP_MINUS
            if numbers =>
        {
            known.add(b);
            known.add(a);
        }
        LOP_SUBRK | LOP_DIVRK if numbers => {
            known.add(c);
            known.add(a);
        }
        LOP_ADD | LOP_SUB | LOP_MUL | LOP_DIV | LOP_MOD | LOP_POW | LOP_IDIV | LOP_ADDK
        | LOP_SUBK | LOP_MULK | LOP_DIVK | LOP_MODK | LOP_POWK | LOP_IDIVK | LOP_MINUS
        | LOP_SUBRK | LOP_DIVRK => known.remove(a),
        LOP_JUMPIFLE | LOP_JUMPIFLT | LOP_JUMPIFNOTLE | LOP_JUMPIFNOTLT if numbers => {
            known.add(a);
            known.add(aux);
        }
        LOP_JUMPIFLE | LOP_JUMPIFLT | LOP_JUMPIFNOTLE | LOP_JUMPIFNOTLT => {}
        LOP_FORNPREP | LOP_FORNLOOP if numbers => {
            known.add(a);
            known.add(a + 1);
            known.add(a + 2);
        }
        LOP_FORGLOOP | LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
            known.remove_from(a);
        }
        LOP_CALL => known.remove_from(a),
        LOP_RETURN => {}
        LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3
            if inline_builtin(code, k, sites, multret, pc) =>
        {
            let bfid = a as u8;
            let call = code[pc + c as usize + 1];
            let result = insn_a(call);
            if op == LOP_FASTCALL {
                let count = if insn_b(call) == 0 {
                    multret[pc].unwrap()
                } else {
                    insn_b(call) - 1
                };
                for r in result + 1..result + 1 + count {
                    known.add(r);
                }
            } else if buffer_write(bfid).is_some() {
                known.add(aux & 0xff);
                known.add((aux >> 8) & 0xff);
            } else if buffer_read(bfid).is_some() {
                if op == LOP_FASTCALL2 {
                    known.add(aux);
                }
                known.add(result);
            } else if !any_args(bfid) {
                known.add(b);
                if op == LOP_FASTCALL2 {
                    known.add(aux);
                } else if op == LOP_FASTCALL3 {
                    known.add(aux & 0xff);
                    known.add((aux >> 8) & 0xff);
                }
            }
            let makes_number = !matches!(
                bfid,
                LBF_VECTOR
                    | LBF_BIT32_BTEST
                    | LBF_ASSERT
                    | LBF_TYPE
                    | LBF_TOSTRING
                    | LBF_SELECT_VARARG
            ) && buffer_write(bfid).is_none();
            set_known(known, result, makes_number);
        }
        LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3 | LOP_FASTCALL => {
            let call = code[pc + c as usize + 1];
            known.remove_from(insn_a(call));
        }
        _ => *known = Bits::NONE,
    }
}

fn set_known(known: &mut Bits, r: u32, is: bool) {
    if is {
        known.add(r);
    } else {
        known.remove(r);
    }
}

fn integer_loops(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
) -> HashMap<usize, i64> {
    let mut loops = HashMap::new();
    let mut starts = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        let op = insn_op(code[pc]);
        if op == LOP_FORNPREP && sites.get(pc).is_none_or(|&site| site == SITE_NUMBERS) {
            let insn = code[pc];
            let step_reg = insn_a(insn) + 1;
            let mut step = None;
            for &at in starts.iter().rev().take(32) {
                let earlier: u32 = code[at];
                let writes_step = reads_writes(code, k, sites, multret, at).1.has(step_reg);
                match insn_op(earlier) {
                    LOP_LOADN if insn_a(earlier) == step_reg => {
                        step = Some(insn_d(earlier) as f64);
                        break;
                    }
                    LOP_LOADK if insn_a(earlier) == step_reg => {
                        let value = k[insn_d(earlier) as usize];
                        if value.tt == T_NUMBER {
                            step = Some(value.n());
                        }
                        break;
                    }
                    _ if writes_step || is_jump(insn_op(earlier)) => break,
                    _ => {}
                }
            }
            if let Some(step) = step
                && step != 0.0
                && step.fract() == 0.0
                && step.abs() < 1e9
            {
                let loop_end = (pc as i64 + 1 + insn_d(insn) as i64) as usize;
                let fornloop = loop_end
                    .checked_sub(1)
                    .filter(|&at| at < code.len() && insn_op(code[at]) == LOP_FORNLOOP);
                if let Some(fornloop) = fornloop
                    && sites.get(fornloop).is_none_or(|&site| site == SITE_NUMBERS)
                {
                    loops.insert(pc, step as i64);
                    loops.insert(fornloop, step as i64);
                }
            }
        }
        starts.push(pc);
        pc += op_length(op);
    }
    loops
}

fn is_jump(op: u8) -> bool {
    matches!(
        op,
        LOP_JUMP
            | LOP_JUMPBACK
            | LOP_JUMPX
            | LOP_JUMPIF
            | LOP_JUMPIFNOT
            | LOP_JUMPIFEQ
            | LOP_JUMPIFLE
            | LOP_JUMPIFLT
            | LOP_JUMPIFNOTEQ
            | LOP_JUMPIFNOTLE
            | LOP_JUMPIFNOTLT
            | LOP_JUMPXEQKNIL
            | LOP_JUMPXEQKB
            | LOP_JUMPXEQKN
            | LOP_JUMPXEQKS
            | LOP_FORNPREP
            | LOP_FORNLOOP
            | LOP_FORGPREP
            | LOP_FORGPREP_INEXT
            | LOP_FORGPREP_NEXT
            | LOP_FORGLOOP
            | LOP_LOADB
            | LOP_CMPPROTO
            | LOP_RETURN
    )
}

fn integer_registers(
    code: &[u32],
    k: &[Value],
    sites: &[u8],
    multret: &[Option<u32>],
    loops: &HashMap<usize, i64>,
    entry_limits: &[Option<Bits>],
) -> Vec<Bits> {
    let n = code.len();
    let mut starts = Vec::with_capacity(n);
    let mut pc = 0;
    while pc < n {
        starts.push(pc);
        pc += op_length(insn_op(code[pc]));
    }
    let mut state = vec![Bits::ALL; n + 1];
    state[0] = Bits::NONE;
    for (pc, limit) in entry_limits.iter().enumerate() {
        if let Some(limit) = limit {
            state[pc] = *limit;
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for &pc in &starts {
            let insn = code[pc];
            let op = insn_op(insn);
            let a = insn_a(insn);
            let mut out = state[pc];
            match op {
                LOP_FORNPREP | LOP_FORNLOOP if loops.contains_key(&pc) => {
                    out.add(a);
                    out.add(a + 2);
                }
                LOP_MOVE => {
                    let is = out.has(insn_b(insn));
                    set_known(&mut out, a, is);
                }
                LOP_FORGLOOP | LOP_FORGPREP | LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
                    out.remove_from(a)
                }
                LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3
                    if !inline_builtin(code, k, sites, multret, pc) =>
                {
                    out.remove_from(insn_a(code[pc + insn_c(insn) as usize + 1]));
                }
                _ => {
                    let (reads, writes) = reads_writes(code, k, sites, multret, pc);
                    if reads == Bits::ALL {
                        out = Bits::NONE;
                    } else {
                        for i in 0..4 {
                            out.0[i] &= !writes.0[i];
                        }
                    }
                }
            }
            for s in successors(code, k, sites, multret, pc)
                .into_iter()
                .flatten()
            {
                if s <= n {
                    let mut met = state[s];
                    for i in 0..4 {
                        met.0[i] &= out.0[i];
                        if let Some(limit) = entry_limits.get(s).copied().flatten() {
                            met.0[i] &= limit.0[i];
                        }
                    }
                    if met != state[s] {
                        state[s] = met;
                        changed = true;
                    }
                }
            }
        }
    }
    state
}

fn translated(op: u8) -> bool {
    matches!(
        op,
        LOP_NOP
            | LOP_LOADNIL
            | LOP_LOADB
            | LOP_LOADN
            | LOP_LOADK
            | LOP_LOADKX
            | LOP_MOVE
            | LOP_GETGLOBAL
            | LOP_SETGLOBAL
            | LOP_GETUPVAL
            | LOP_SETUPVAL
            | LOP_CLOSEUPVALS
            | LOP_GETIMPORT
            | LOP_GETTABLE
            | LOP_SETTABLE
            | LOP_GETTABLEKS
            | LOP_SETTABLEKS
            | LOP_GETTABLEN
            | LOP_SETTABLEN
            | LOP_NEWCLOSURE
            | LOP_DUPCLOSURE
            | LOP_NAMECALL
            | LOP_ADD
            | LOP_SUB
            | LOP_MUL
            | LOP_DIV
            | LOP_MOD
            | LOP_POW
            | LOP_IDIV
            | LOP_ADDK
            | LOP_SUBK
            | LOP_MULK
            | LOP_DIVK
            | LOP_MODK
            | LOP_POWK
            | LOP_IDIVK
            | LOP_SUBRK
            | LOP_DIVRK
            | LOP_AND
            | LOP_OR
            | LOP_ANDK
            | LOP_ORK
            | LOP_CONCAT
            | LOP_NOT
            | LOP_MINUS
            | LOP_LENGTH
            | LOP_NEWTABLE
            | LOP_DUPTABLE
            | LOP_SETLIST
            | LOP_GETVARARGS
            | LOP_PREPVARARGS
            | LOP_COVERAGE
            | LOP_FASTPCALL
    )
}

pub struct Source {
    pub code: Vec<u32>,
    pub code_at: *const u32,
    pub k: Vec<Value>,
    intrinsics: HashMap<u64, Intrinsic>,
    pub k_at: *const Value,
    pub sites: Vec<u8>,
    pub not_held: Vec<NotHeld>,
    pub maxstacksize: u8,
    pub numparams: u8,
    pub id: u32,
    pub proto: *mut Proto,
    pub g: *mut Global,
    pub index_name: (u64, u32),
    pub children: Vec<(*mut Proto, u8, u8)>,
    pub upvalues_by_ref: Vec<bool>,
    type_names: [u64; crate::value::T_COUNT],
    string_keys: Vec<(u32, u8)>,
    templates: Vec<Option<TemplateTable>>,
    inlined_callees: HashMap<usize, InlinedCallee>,
}

// The pointers are only embedded in the generated code, never followed here:
// the worker compiles while the state runs on, collects, or closes, so what
// it needs from the heap is copied in `of`.
unsafe impl Send for Source {}

impl Source {
    pub unsafe fn of(p: *mut Proto, g: *mut Global) -> Source {
        unsafe {
            let children = &(*p).p;
            Source {
                upvalues_by_ref: (*p).native_by_ref.clone(),
                code: (*p).code.clone(),
                code_at: (*p).code.as_ptr(),
                k: (*p).k.clone(),
                intrinsics: (*p)
                    .k
                    .iter()
                    .filter_map(|v| {
                        if v.tt != T_FUNCTION || (*v.cl()).is_c == 0 {
                            return None;
                        }
                        let f = (*(*v.cl()).native()).f?;
                        if std::ptr::fn_addr_eq(f, crate::stdlib::math::random as CFunction) {
                            Some((v.v, Intrinsic::Random))
                        } else if std::ptr::fn_addr_eq(
                            f,
                            crate::stdlib::coroutine::yield_ as CFunction,
                        ) {
                            Some((v.v, Intrinsic::Yield))
                        } else if std::ptr::fn_addr_eq(
                            f,
                            crate::stdlib::table::tfreeze as CFunction,
                        ) {
                            Some((v.v, Intrinsic::TableFreeze))
                        } else if std::ptr::fn_addr_eq(
                            f,
                            crate::stdlib::table::tisfrozen as CFunction,
                        ) {
                            Some((v.v, Intrinsic::TableIsFrozen))
                        } else if std::ptr::fn_addr_eq(f, crate::stdlib::table::tfind as CFunction)
                        {
                            Some((v.v, Intrinsic::TableFind))
                        } else {
                            None
                        }
                    })
                    .collect(),
                k_at: (*p).k.as_ptr(),
                sites: (*p).native_sites.clone(),
                not_held: (*p).native_not_held.clone(),
                maxstacksize: (*p).maxstacksize,
                numparams: (*p).numparams,
                id: (*p).bytecodeid as u32,
                proto: p,
                g,
                type_names: (*g).ttname.map(|name| name as u64),
                string_keys: (*p)
                    .k
                    .iter()
                    .map(|v| {
                        if v.tt == T_STRING {
                            ((*v.ts()).hash, (*v.ts()).byte0())
                        } else {
                            (0, 0)
                        }
                    })
                    .collect(),
                templates: (*p)
                    .k
                    .iter()
                    .map(|v| {
                        if v.tt != T_TABLE {
                            return None;
                        }
                        let t = v.h();
                        if (*t).sizearray != 0
                            || !(*t).metatable.is_null()
                            || (*t).node == crate::table::dummynode()
                        {
                            return None;
                        }
                        Some(TemplateTable {
                            node: (*t).node,
                            lsizenode: (*t).lsizenode,
                            nodemask8: (*t).nodemask8,
                            lastfree: (*t).lastfree,
                            tmcache: (*t).tmcache,
                            has_mm_key: (*t).has_mm_key,
                        })
                    })
                    .collect(),
                inlined_callees: (*p)
                    .native_callees
                    .iter()
                    .enumerate()
                    .filter_map(|(pc, &uid)| {
                        if uid == 0 || uid == u64::MAX {
                            return None;
                        }
                        let &q = (*g).live_protos.get(&uid)?;
                        Some((pc, snapshot_leaf(p, q)?))
                    })
                    .collect(),
                index_name: {
                    let name = (*g).tmname[crate::tm::TM_INDEX as usize];
                    (name as u64, (*name).hash)
                },
                children: children
                    .iter()
                    .map(|&child| (child, (*child).nups, (*child).maxstacksize))
                    .collect(),
            }
        }
    }
}

pub struct Translator {
    isa: OwnedTargetIsa,
    context: cranelift_codegen::Context,
    builder: FunctionBuilderContext,
}

impl Translator {
    pub fn available() -> bool {
        #[cfg(target_arch = "x86_64")]
        {
            std::is_x86_feature_detected!("sse4.1")
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            true
        }
    }

    pub fn new() -> Self {
        let mut shared = settings::builder();
        let verifier = if std::env::var_os("LUAU_NATIVE_VERIFY").is_some() {
            "true"
        } else {
            "false"
        };
        for (name, value) in [
            ("opt_level", "speed"),
            ("is_pic", "false"),
            ("enable_verifier", verifier),
            ("preserve_frame_pointers", "true"),
        ] {
            shared.set(name, value).expect("cranelift setting");
        }
        let isa = cranelift_native::builder()
            .expect("native isa")
            .finish(settings::Flags::new(shared))
            .expect("native isa");
        Translator {
            isa,
            context: cranelift_codegen::Context::new(),
            builder: FunctionBuilderContext::new(),
        }
    }

    pub fn compile_bridge(&mut self) -> Option<Vec<u8>> {
        let call_conv = self.isa.default_call_conv();
        self.context.clear();
        let func = &mut self.context.func;
        func.signature = Signature::new(call_conv);
        func.signature.params.push(AbiParam::new(I64));
        func.signature
            .params
            .extend(entry_signature(call_conv).params);
        func.signature.returns.push(AbiParam::new(I32));
        let mut b = FunctionBuilder::new(func, &mut self.builder);
        let block = b.create_block();
        b.append_block_params_for_function_params(block);
        b.switch_to_block(block);
        b.seal_block(block);
        let params = b.block_params(block).to_vec();
        let sig = b.import_signature(entry_signature(COMPILED_CONV));
        let l = params[1];
        let (enter, again, resume, leave) = (
            b.create_block(),
            b.create_block(),
            b.create_block(),
            b.create_block(),
        );
        for _ in 0..4 {
            b.append_block_param(enter, I64);
        }
        b.append_block_param(enter, I32);
        let args: Vec<BlockArg> = [params[0], params[2], params[3]]
            .into_iter()
            .chain([params[4]])
            .map(BlockArg::Value)
            .collect();
        let first_start = args[3];
        b.ins().jump(
            enter,
            &[args[0], BlockArg::Value(l), args[1], args[2], first_start],
        );
        b.switch_to_block(enter);
        let entered = b.block_params(enter).to_vec();
        let call = b.ins().call_indirect(
            sig,
            entered[0],
            &[entered[1], entered[2], entered[3], entered[4]],
        );
        let code = b.inst_results(call)[0];
        let returned = b
            .ins()
            .icmp_imm_s(IntCC::Equal, code, helpers::EXIT_RETURN as i64);
        b.append_block_param(leave, I32);
        b.ins()
            .brif(returned, again, &[], leave, &[BlockArg::Value(code)]);
        b.seal_block(again);
        b.switch_to_block(again);
        let mem = MemFlagsData::trusted();
        let ci = b.ins().load(I64, mem, l, offset_of!(State, ci) as i32);
        let p = b.ins().load(I64, mem, ci, offset_of!(CallInfo, p) as i32);
        let is_lua = b.ins().icmp_imm_s(IntCC::NotEqual, p, 0);
        let check = b.create_block();
        b.ins()
            .brif(is_lua, check, &[], leave, &[BlockArg::Value(code)]);
        b.seal_block(check);
        b.switch_to_block(check);
        let native = b.ins().load(I64, mem, p, offset_of!(Proto, native) as i32);
        b.ins()
            .brif(native, resume, &[], leave, &[BlockArg::Value(code)]);
        b.seal_block(resume);
        b.switch_to_block(resume);
        let saved = b
            .ins()
            .load(I64, mem, ci, offset_of!(CallInfo, savedpc) as i32);
        let start = b
            .ins()
            .load(I64, mem, native, offset_of!(NativeProto, code_start) as i32);
        let table = b.ins().load(
            I64,
            mem,
            native,
            offset_of!(NativeProto, resume_table) as i32,
        );
        let bytes = b.ins().isub(saved, start);
        let at = b.ins().iadd(table, bytes);
        let index = b.ins().load(I32, mem, at, 0);
        let has_entry = b.create_block();
        b.ins()
            .brif(index, has_entry, &[], leave, &[BlockArg::Value(code)]);
        b.seal_block(has_entry);
        b.switch_to_block(has_entry);
        let nest = b
            .ins()
            .load(I64, mem, l, offset_of!(State, native_nest) as i32);
        let limit = b.ins().iadd(ci, nest);
        let end = b.ins().load(I64, mem, l, offset_of!(State, end_ci) as i32);
        let limit = b.ins().umin(limit, end);
        b.ins()
            .store(mem, limit, l, offset_of!(State, native_ci_limit) as i32);
        let base = b.ins().load(I64, mem, l, offset_of!(State, base) as i32);
        let func = b
            .ins()
            .load(I64, mem, ci, offset_of!(CallInfo, func) as i32);
        let cl = b.ins().load(I64, mem, func, V_PAYLOAD);
        let entry = b
            .ins()
            .load(I64, mem, native, offset_of!(NativeProto, entry) as i32);
        let start = b.ins().iadd_imm_s(index, -1);
        b.ins().jump(
            enter,
            &[
                BlockArg::Value(entry),
                BlockArg::Value(l),
                BlockArg::Value(base),
                BlockArg::Value(cl),
                BlockArg::Value(start),
            ],
        );
        b.seal_block(enter);
        b.seal_block(leave);
        b.switch_to_block(leave);
        let code = b.block_params(leave)[0];
        b.ins().return_(&[code]);
        b.finalize(self.isa.frontend_config());
        let compiled = self
            .context
            .compile(&*self.isa, &mut Default::default())
            .ok()?;
        Some(compiled.code_buffer().to_vec())
    }

    pub fn compile(&mut self, src: &Source) -> Option<(Vec<u8>, Box<[u32]>)> {
        let code: &[u32] = &src.code;
        let analysis = analyze(code, &src.k, &src.sites, &src.not_held);
        let call_conv = self.isa.default_call_conv();
        self.context.clear();
        let func = &mut self.context.func;
        func.name = UserFuncName::user(0, src.id);
        func.signature = entry_signature(COMPILED_CONV);
        let mut b = FunctionBuilder::new(func, &mut self.builder);
        let base_var = b.declare_var(I64);
        let entry_block = b.create_block();
        b.append_block_params_for_function_params(entry_block);
        let ret_block = b.create_block();
        b.append_block_param(ret_block, I32);
        let mut blocks = vec![None; code.len() + 1];
        for (pc, leader) in analysis.leader.iter().enumerate() {
            if *leader && pc < code.len() {
                let block = b.create_block();
                for &r in &analysis.promoted[pc] {
                    let unboxed = if analysis.ints[pc].has(r)
                        || analysis.tables[pc].has(r)
                        || analysis.iters[pc].has(r)
                    {
                        I64
                    } else {
                        F64
                    };
                    b.append_block_param(block, unboxed);
                }
                blocks[pc] = Some(block);
            }
        }
        let mut resume = vec![0u32; code.len() + 1];
        let entries: Vec<usize> = (0..code.len()).filter(|&pc| analysis.entry[pc]).collect();
        for (index, &pc) in entries.iter().enumerate() {
            resume[pc] = index as u32 + 1;
        }
        let mut sigs = Sigs::new(&mut b, call_conv);
        sigs.entry = Some(b.import_signature(entry_signature(COMPILED_CONV)));
        let mut region = |user_id: u32, description: &'static str| {
            let region = b.func.dfg.alias_regions.insert(AliasRegionData {
                user_id,
                description: description.into(),
            });
            MemFlagsData::trusted().with_alias_region(Some(region))
        };
        let (stack, meta, data, frames, bounds, interrupts) = (
            region(1, "lua stack"),
            region(2, "object headers"),
            region(3, "table values"),
            region(4, "call frames"),
            region(5, "array boundaries"),
            region(6, "interrupt countdown"),
        );
        let (l, base, cl, start) = {
            b.switch_to_block(entry_block);
            let params = b.block_params(entry_block);
            (params[0], params[1], params[2], params[3])
        };
        b.def_var(base_var, base);
        let first = blocks[0]?;
        let stubs: Vec<Block> = entries
            .iter()
            .map(|&pc| {
                if analysis.promoted[pc].is_empty() {
                    blocks[pc].unwrap()
                } else {
                    b.create_block()
                }
            })
            .collect();
        if entries.len() == 1 {
            b.ins().jump(first, &[]);
        } else {
            let default = b.func.dfg.block_call(first, &[]);
            let table: Vec<_> = stubs
                .iter()
                .map(|&stub| b.func.dfg.block_call(stub, &[]))
                .collect();
            let jt = b.create_jump_table(JumpTableData::new(default, &table));
            let resuming = b.create_block();
            b.ins().brif(start, resuming, &[], first, &[]);
            b.seal_block(resuming);
            b.switch_to_block(resuming);
            b.ins().br_table(start, jt);
        }
        for (i, &pc) in entries.iter().enumerate() {
            let promoted = &analysis.promoted[pc];
            if promoted.is_empty() {
                continue;
            }
            b.switch_to_block(stubs[i]);
            let exit_step = b.create_block();
            b.set_cold_block(exit_step);
            let mut args = Vec::with_capacity(promoted.len());
            for &r in promoted {
                if analysis.iters[pc].has(r) {
                    let whole = b.ins().load(I64, stack, base, r as i32 * VSIZE + V_META);
                    let expected = b.ins().iconst(I64, ITER_WHOLE);
                    let ok = b.ins().icmp(IntCC::Equal, whole, expected);
                    let next = b.create_block();
                    b.ins().brif(ok, next, &[], exit_step, &[]);
                    b.seal_block(next);
                    b.switch_to_block(next);
                    let position = b.ins().load(I64, stack, base, r as i32 * VSIZE + V_PAYLOAD);
                    args.push(BlockArg::Value(position));
                    continue;
                }
                let is_table = analysis.tables[pc].has(r);
                let wanted = if is_table { T_TABLE } else { T_NUMBER };
                let tag = b.ins().load(I32, stack, base, r as i32 * VSIZE + V_TAG);
                let ok = b.ins().icmp_imm_s(IntCC::Equal, tag, wanted as i64);
                let next = b.create_block();
                b.ins().brif(ok, next, &[], exit_step, &[]);
                b.seal_block(next);
                b.switch_to_block(next);
                if is_table {
                    let h = b.ins().load(I64, stack, base, r as i32 * VSIZE + V_PAYLOAD);
                    args.push(BlockArg::Value(h));
                    continue;
                }
                let n = b.ins().load(F64, stack, base, r as i32 * VSIZE + V_PAYLOAD);
                if analysis.speculated[pc].has(r) {
                    let int = b.ins().fcvt_to_sint_sat(I64, n);
                    let back = b.ins().fcvt_from_sint(F64, int);
                    let back = b.ins().bitcast(I64, MemFlagsData::new(), back);
                    let bits = b.ins().bitcast(I64, MemFlagsData::new(), n);
                    let same = b.ins().icmp(IntCC::Equal, back, bits);
                    let next = b.create_block();
                    b.ins().brif(same, next, &[], exit_step, &[]);
                    b.seal_block(next);
                    b.switch_to_block(next);
                    let shifted = b.ins().iadd_imm_s(int, 1i64 << LOOP_BITS);
                    let fits = b.ins().icmp_imm_u(
                        IntCC::UnsignedLessThan,
                        shifted,
                        1i64 << (LOOP_BITS + 1),
                    );
                    let next = b.create_block();
                    b.ins().brif(fits, next, &[], exit_step, &[]);
                    b.seal_block(next);
                    b.switch_to_block(next);
                    args.push(BlockArg::Value(int));
                    continue;
                }
                args.push(BlockArg::Value(if analysis.ints[pc].has(r) {
                    let whole = b.ins().floor(n);
                    if analysis.counts.has(r) || analysis.down_limits.has(r) {
                        let int = b.ins().fcvt_to_sint_sat(I64, whole);
                        let back = b.ins().fcvt_from_sint(F64, int);
                        let back = b.ins().bitcast(I64, MemFlagsData::new(), back);
                        let bits = b.ins().bitcast(I64, MemFlagsData::new(), n);
                        let same = b.ins().icmp(IntCC::Equal, back, bits);
                        let next = b.create_block();
                        b.ins().brif(same, next, &[], exit_step, &[]);
                        b.seal_block(next);
                        b.switch_to_block(next);
                    }
                    b.ins().fcvt_to_sint_sat(I64, whole)
                } else {
                    n
                }));
            }
            b.ins().jump(blocks[pc].unwrap(), &args);
            b.seal_block(exit_step);
            b.switch_to_block(exit_step);
            let code = b.ins().iconst(I32, helpers::EXIT_ENTRY as i64);
            b.ins().jump(ret_block, &[BlockArg::Value(code)]);
        }
        let mut tr = Emit {
            b,
            l,
            cl,
            base_var,
            g: src.g,
            src,
            code,
            k: src.k.as_ptr(),
            regs: vec![EMPTY; 256],
            analysis: &analysis,
            blocks,
            inherit: HashMap::new(),
            paired_math: HashMap::new(),
            clock: 0,
            pc: 0,
            ret_block,
            sigs,
            stack,
            meta,
            data,
            frames,
            bounds,
            interrupts,
        };
        tr.translate();
        tr.b.switch_to_block(ret_block);
        let exit_code = tr.b.block_params(ret_block)[0];
        tr.b.ins().return_(&[exit_code]);
        tr.b.seal_all_blocks();
        let config = self.isa.frontend_config();
        tr.b.finalize(config);

        let dump = std::env::var_os("LUAU_NATIVE_DUMP").is_some();
        if dump {
            let mut at = 0;
            while at < code.len() {
                let insn = code[at];
                eprintln!(
                    "bytecode {}:{at} op {} a {} b {} c {} d {} {}{}preds {} unboxed {:?}",
                    src.id,
                    insn_op(insn),
                    insn_a(insn),
                    insn_b(insn),
                    insn_c(insn),
                    insn_d(insn),
                    if analysis.leader[at] { "leader " } else { "" },
                    if analysis.entry[at] { "entry " } else { "" },
                    analysis.preds[at],
                    analysis.promoted[at]
                );
                at += op_length(insn_op(insn));
            }
        }
        self.context.set_disasm(dump);
        let compiled = match self.context.compile(&*self.isa, &mut Default::default()) {
            Ok(compiled) => compiled,
            Err(error) => {
                if std::env::var_os("LUAU_NATIVE_VERIFY").is_some() {
                    eprintln!("native: {:?}\n{}", error.inner, error.func.display());
                }
                return None;
            }
        };
        if !compiled.buffer.relocs().is_empty() {
            return None;
        }
        if dump {
            eprintln!(
                "native: function {}\n{}",
                src.id,
                compiled.vcode.as_deref().unwrap_or("")
            );
        }
        Some((compiled.code_buffer().to_vec(), resume.into_boxed_slice()))
    }
}

const COMPILED_CONV: CallConv = if cfg!(target_arch = "x86_64") {
    CallConv::Winch
} else {
    CallConv::Tail
};

fn entry_signature(call_conv: CallConv) -> Signature {
    let mut sig = Signature::new(call_conv);
    sig.params.extend([
        AbiParam::new(I64),
        AbiParam::new(I64),
        AbiParam::new(I64),
        AbiParam::new(I32),
    ]);
    sig.returns.push(AbiParam::new(I32));
    sig
}

struct Sigs {
    helper: SigRef,
    barrier: SigRef,
    pow: SigRef,
    math1: SigRef,
    math_pair: SigRef,
    builtin: SigRef,
    string_char: SigRef,
    table_len: SigRef,
    table_find: SigRef,
    table_find_value: SigRef,
    concat2: SigRef,
    entry: Option<SigRef>,
}

impl Sigs {
    fn new(b: &mut FunctionBuilder, call_conv: CallConv) -> Self {
        let mut helper = Signature::new(call_conv);
        helper
            .params
            .extend([AbiParam::new(I64), AbiParam::new(I32)]);
        helper.returns.push(AbiParam::new(I32));
        let mut barrier = Signature::new(call_conv);
        barrier
            .params
            .extend([AbiParam::new(I64), AbiParam::new(I64), AbiParam::new(I64)]);
        let mut pow = Signature::new(call_conv);
        pow.params.extend([AbiParam::new(F64), AbiParam::new(F64)]);
        pow.returns.push(AbiParam::new(F64));
        let mut math1 = Signature::new(call_conv);
        math1.params.push(AbiParam::new(F64));
        math1.returns.push(AbiParam::new(F64));
        let mut math_pair = Signature::new(call_conv);
        math_pair
            .params
            .extend([AbiParam::new(F64), AbiParam::new(I64)]);
        let mut builtin = Signature::new(call_conv);
        builtin.params.extend([
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I32),
            AbiParam::new(I64),
            AbiParam::new(I32),
        ]);
        builtin.returns.push(AbiParam::new(I32));
        let mut string_char = Signature::new(call_conv);
        string_char.params.extend([
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I32),
        ]);
        string_char.returns.push(AbiParam::new(I32));
        let mut table_len = Signature::new(call_conv);
        table_len.params.push(AbiParam::new(I64));
        table_len.returns.push(AbiParam::new(F64));
        let mut table_find = Signature::new(call_conv);
        table_find
            .params
            .extend([AbiParam::new(I64), AbiParam::new(I64), AbiParam::new(I64)]);
        table_find.returns.push(AbiParam::new(I64));
        let mut table_find_value = Signature::new(call_conv);
        table_find_value.params.extend([
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I32),
            AbiParam::new(I64),
            AbiParam::new(I64),
        ]);
        table_find_value.returns.push(AbiParam::new(I32));
        let mut concat2 = Signature::new(call_conv);
        concat2.params.extend([
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I64),
            AbiParam::new(I64),
        ]);
        concat2.returns.push(AbiParam::new(I64));
        Sigs {
            helper: b.import_signature(helper),
            barrier: b.import_signature(barrier),
            pow: b.import_signature(pow),
            math1: b.import_signature(math1),
            math_pair: b.import_signature(math_pair),
            builtin: b.import_signature(builtin),
            string_char: b.import_signature(string_char),
            table_len: b.import_signature(table_len),
            table_find: b.import_signature(table_find),
            table_find_value: b.import_signature(table_find_value),
            concat2: b.import_signature(concat2),
            entry: None,
        }
    }
}

type Helper = unsafe extern "C" fn(*mut State, u32) -> u32;

struct Emit<'a> {
    b: FunctionBuilder<'a>,
    l: V,
    cl: V,
    base_var: Variable,
    g: *mut Global,
    src: &'a Source,
    code: &'a [u32],
    k: *const Value,
    regs: Vec<Reg>,
    analysis: &'a Analysis,
    blocks: Vec<Option<Block>>,
    inherit: HashMap<usize, Vec<Reg>>,
    paired_math: HashMap<usize, V>,
    clock: u32,
    pc: usize,
    ret_block: Block,
    sigs: Sigs,
    stack: MemFlagsData,
    meta: MemFlagsData,
    data: MemFlagsData,
    frames: MemFlagsData,
    bounds: MemFlagsData,
    interrupts: MemFlagsData,
}

impl Emit<'_> {
    fn base(&mut self) -> V {
        self.b.use_var(self.base_var)
    }

    fn off(r: u32) -> i32 {
        r as i32 * VSIZE
    }

    fn iconst(&mut self, v: i64) -> V {
        self.b.ins().iconst(I64, v)
    }

    fn load_tag_at(&mut self, ptr: V, off: i32) -> V {
        self.b.ins().load(I32, self.stack, ptr, off + V_TAG)
    }

    fn is_captured(&self, r: u32) -> bool {
        self.analysis.captured[r as usize]
    }

    fn reg(&self, r: u32) -> Reg {
        if self.is_captured(r) {
            EMPTY
        } else {
            self.regs[r as usize]
        }
    }

    fn set_reg(&mut self, r: u32, reg: Reg) {
        if !self.is_captured(r) {
            self.regs[r as usize] = reg;
        }
    }

    fn store_payload(&mut self, payload: Payload, ptr: V, off: i32, mem: MemFlagsData) {
        match payload {
            Payload::Unknown => {}
            Payload::F(v) | Payload::I(v) => {
                self.b.ins().store(mem, v, ptr, off + V_PAYLOAD);
            }
            Payload::U(v) => {
                let n = self.b.ins().fcvt_from_uint(F64, v);
                self.b.ins().store(mem, n, ptr, off + V_PAYLOAD);
            }
            Payload::Int(v, _) => {
                let n = self.b.ins().fcvt_from_sint(F64, v);
                self.b.ins().store(mem, n, ptr, off + V_PAYLOAD);
            }
            // One store for the lanes and the tag: reading the whole value back
            // from two stores would stall the CPU's store forwarding.
            Payload::V(v) => {
                let tag = self.b.ins().f32const(Ieee32::with_bits(T_VECTOR));
                let v = self.b.ins().insertlane(v, tag, 3);
                self.b.ins().store(mem, v, ptr, off);
            }
        }
    }

    fn store_meta(&mut self, meta: Meta, ptr: V, off: i32, mem: MemFlagsData) {
        match meta {
            Meta::Unknown => {}
            // The whole word even though `extra` means nothing here: a value is
            // read back as one word, which can't be forwarded from half of one,
            // and that stall costs more than everything else about the access.
            Meta::Tag(tag) => {
                let whole = self.iconst((tag as i64) << 32);
                self.b.ins().store(mem, whole, ptr, off + V_META);
            }
            Meta::Whole(v) => {
                self.b.ins().store(mem, v, ptr, off + V_META);
            }
            Meta::Iter => {
                let whole = self.iconst(ITER_WHOLE);
                self.b.ins().store(mem, whole, ptr, off + V_META);
            }
        }
    }

    fn write_back(&mut self, r: u32, reg: Reg, base: V) {
        let off = Self::off(r);
        let stack = self.stack;
        if reg.payload_dirty {
            self.store_payload(reg.payload, base, off, stack);
        }
        match reg.meta {
            Meta::Tag(_) if matches!(reg.payload, Payload::V(_)) && reg.payload_dirty => {}
            Meta::Tag(tag) if reg.mem_tag != Some(tag) => {
                self.store_meta(reg.meta, base, off, stack)
            }
            Meta::Whole(_) | Meta::Iter if reg.whole_dirty => {
                self.store_meta(reg.meta, base, off, stack)
            }
            _ => {}
        }
    }

    fn write_back_live(&mut self, pc: usize) {
        let base = self.base();
        let live = self.analysis.live[pc];
        for r in 0..self.src.maxstacksize as u32 {
            let reg = self.regs[r as usize];
            if live.has(r) {
                self.write_back(r, reg, base);
            } else {
                self.drop_register(r, reg, base);
            }
        }
    }

    fn drop_register(&mut self, r: u32, reg: Reg, base: V) {
        let written = reg.payload_dirty
            || reg.whole_dirty
            || matches!(reg.meta, Meta::Tag(tag) if reg.mem_tag != Some(tag));
        if written && reg.mem_tag.is_none_or(|tag| tag >= T_STRING) {
            let stack = self.stack;
            self.store_meta(Meta::Tag(T_NIL), base, Self::off(r), stack);
        }
    }

    fn forget_dirty_tags(&mut self) {
        for reg in self.regs.iter_mut() {
            let clean = match reg.meta {
                Meta::Tag(tag) => reg.mem_tag == Some(tag),
                Meta::Whole(_) => !reg.whole_dirty,
                _ => true,
            };
            if !clean {
                reg.mem_tag = None;
            }
        }
    }

    fn flush(&mut self, pc: usize) {
        self.flush_set(self.analysis.live[pc]);
    }

    fn flush_set(&mut self, live: Bits) {
        self.flush_except(live, Bits::NONE);
    }

    fn flush_except(&mut self, live: Bits, kept: Bits) {
        let base = self.base();
        for r in 0..self.src.maxstacksize as u32 {
            if kept.has(r) {
                continue;
            }
            let reg = self.regs[r as usize];
            if !live.has(r) {
                self.drop_register(r, reg, base);
                self.regs[r as usize] = EMPTY;
                continue;
            }
            self.write_back(r, reg, base);
            let reg = &mut self.regs[r as usize];
            reg.payload_dirty = false;
            reg.whole_dirty = false;
            reg.mem_tag = match reg.meta {
                Meta::Tag(tag) => Some(tag),
                _ => None,
            };
        }
    }

    fn forget_all(&mut self) {
        self.regs.fill(EMPTY);
    }

    fn reload_base(&mut self) {
        let base = self
            .b
            .ins()
            .load(I64, self.frames, self.l, offset_of!(State, base) as i32);
        self.b.def_var(self.base_var, base);
    }

    fn set_savedpc(&mut self, pc: usize) {
        let ci = self
            .b
            .ins()
            .load(I64, self.frames, self.l, offset_of!(State, ci) as i32);
        let at = self.code_address(pc);
        self.b
            .ins()
            .store(self.frames, at, ci, offset_of!(CallInfo, savedpc) as i32);
    }

    fn code_address(&mut self, pc: usize) -> V {
        self.iconst(self.src.code_at as i64 + pc as i64 * 4)
    }

    fn guard(&mut self, ok: V, pc: usize) {
        let cold = self.b.create_block();
        let cont = self.b.create_block();
        self.b.ins().brif(ok, cont, &[], cold, &[]);
        self.b.seal_block(cold);
        self.b.seal_block(cont);
        self.b.set_cold_block(cold);
        self.b.switch_to_block(cold);
        self.side_exit(pc);
        self.b.switch_to_block(cont);
    }

    fn side_exit(&mut self, pc: usize) {
        self.write_back_live(pc);

        self.set_savedpc(pc);
        let code = self.b.ins().iconst(I32, helpers::EXIT_STEP as i64);
        self.b.ins().jump(self.ret_block, &[BlockArg::Value(code)]);
    }

    fn call_helper(&mut self, f: Helper, pc: usize) -> V {
        let callee = self.iconst(f as usize as i64);
        let pc = self.b.ins().iconst(I32, pc as i64);
        let call = self
            .b
            .ins()
            .call_indirect(self.sigs.helper, callee, &[self.l, pc]);
        self.b.inst_results(call)[0]
    }

    fn exit_with(&mut self, code: V) {
        self.b.ins().jump(self.ret_block, &[BlockArg::Value(code)]);
    }

    fn check(&mut self, code: V) {
        let cont = self.b.create_block();
        let exit = self.b.create_block();
        if self.in_cold_block() {
            self.b.set_cold_block(cont);
        }
        self.b.set_cold_block(exit);
        self.b.ins().brif(code, exit, &[], cont, &[]);
        self.b.seal_block(exit);
        self.b.switch_to_block(exit);
        self.exit_with(code);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
    }

    fn in_cold_block(&self) -> bool {
        self.b
            .current_block()
            .is_some_and(|block| self.b.func.layout.is_cold(block))
    }

    fn step(&mut self, pc: usize) {
        self.helper_op(helpers::step, pc);
    }

    fn helper_op(&mut self, f: Helper, pc: usize) {
        self.flush(pc);
        let code = self.call_helper(f, pc);
        self.check(code);
        self.reload_base();
        self.forget_all();
    }

    fn helper_writes(&mut self, f: Helper, pc: usize, written: &[u32]) {
        self.flush(pc);
        let code = self.call_helper(f, pc);
        self.check(code);
        self.reload_base();
        for &r in written {
            self.regs[r as usize] = EMPTY;
        }
    }

    fn step_and_leave(&mut self, pc: usize) {
        self.flush(pc);
        let code = self.call_helper(helpers::step, pc);
        self.check(code);
        let frame = self.b.ins().iconst(I32, helpers::EXIT_FRAME as i64);
        self.b.ins().jump(self.ret_block, &[BlockArg::Value(frame)]);
    }

    fn site(&self, pc: usize) -> u8 {
        self.src.sites.get(pc).copied().unwrap_or(SITE_NUMBERS)
    }

    fn tag_of(&mut self, meta: Meta) -> V {
        match meta {
            Meta::Tag(tag) => self.b.ins().iconst(I32, tag as i64),
            Meta::Whole(whole) => {
                let tag = self.b.ins().rotr_imm_s(whole, 32);
                self.b.ins().ireduce(I32, tag)
            }
            Meta::Iter => self.b.ins().iconst(I32, T_LIGHTUSERDATA as i64),
            Meta::Unknown => unreachable!("tag of an unread register"),
        }
    }

    fn read(&mut self, r: u32) -> (Payload, Meta) {
        let mut reg = self.reg(r);

        reg.touched = self.clock;
        let base = self.base();
        let off = Self::off(r);
        if reg.meta == Meta::Unknown {
            reg.meta = Meta::Whole(self.b.ins().load(I64, self.stack, base, off + V_META));
            reg.whole_dirty = false;
        }
        if reg.payload == Payload::Unknown && reg.meta != Meta::Tag(T_NIL) {
            reg.payload = if reg.meta == Meta::Tag(T_NUMBER) {
                Payload::F(self.b.ins().load(F64, self.stack, base, off + V_PAYLOAD))
            } else if reg.meta == Meta::Tag(T_VECTOR) {
                Payload::V(self.load_vector(base, off))
            } else {
                Payload::I(self.b.ins().load(I64, self.stack, base, off + V_PAYLOAD))
            };
            reg.payload_dirty = false;
        }
        self.set_reg(r, reg);
        (reg.payload, reg.meta)
    }

    fn payload_i(&mut self, payload: Payload) -> V {
        match payload {
            Payload::I(v) => v,
            Payload::F(v) => self.b.ins().bitcast(I64, MemFlagsData::new(), v),
            Payload::U(v) => {
                let n = self.b.ins().fcvt_from_uint(F64, v);
                self.b.ins().bitcast(I64, MemFlagsData::new(), n)
            }
            Payload::Int(v, _) => {
                let n = self.b.ins().fcvt_from_sint(F64, v);
                self.b.ins().bitcast(I64, MemFlagsData::new(), n)
            }
            Payload::V(v) => {
                let lanes = self.b.ins().bitcast(I64X2, little(), v);
                self.b.ins().extractlane(lanes, 0)
            }
            Payload::Unknown => self.iconst(0),
        }
    }

    fn payload_f(&mut self, payload: Payload) -> V {
        match payload {
            Payload::F(v) => v,
            Payload::I(v) => self.b.ins().bitcast(F64, MemFlagsData::new(), v),
            Payload::U(v) => self.b.ins().fcvt_from_uint(F64, v),
            Payload::Int(v, _) => self.b.ins().fcvt_from_sint(F64, v),
            Payload::V(_) | Payload::Unknown => self.b.ins().f64const(0.0),
        }
    }

    fn expect_tag(&mut self, r: u32, tag: Tag, pc: usize) {
        let reg = self.reg(r);
        match reg.meta {
            Meta::Tag(known) if known == tag => {}
            Meta::Tag(_) | Meta::Iter => {
                let never = self.b.ins().iconst(I8, 0);
                self.guard(never, pc);
            }
            Meta::Whole(_) => {
                let actual = self.tag_of(reg.meta);
                let ok = self.b.ins().icmp_imm_s(IntCC::Equal, actual, tag as i64);
                self.guard(ok, pc);
                let mut reg = reg;
                reg.meta = Meta::Tag(tag);
                reg.mem_tag = if reg.whole_dirty { None } else { Some(tag) };
                reg.whole_dirty = false;
                self.set_reg(r, reg);
            }
            Meta::Unknown => {
                let base = self.base();
                let actual = self.load_tag_at(base, Self::off(r));
                let ok = self.b.ins().icmp_imm_s(IntCC::Equal, actual, tag as i64);
                self.guard(ok, pc);
                let mut reg = reg;
                reg.meta = Meta::Tag(tag);
                reg.mem_tag = Some(tag);
                self.set_reg(r, reg);
            }
        }
    }

    fn number(&mut self, r: u32, pc: usize) -> V {
        self.expect_tag(r, T_NUMBER, pc);
        let mut reg = self.reg(r);
        reg.touched = self.clock;
        if reg.meta == Meta::Unknown {
            reg.meta = Meta::Tag(T_NUMBER);
        }
        let v = match reg.payload {
            Payload::F(v) => v,
            Payload::I(v) => self.b.ins().bitcast(F64, MemFlagsData::new(), v),
            Payload::U(v) => self.b.ins().fcvt_from_uint(F64, v),
            Payload::Int(v, _) => self.b.ins().fcvt_from_sint(F64, v),
            Payload::V(_) => self.b.ins().f64const(0.0),
            Payload::Unknown => {
                let base = self.base();
                let v = self
                    .b
                    .ins()
                    .load(F64, self.stack, base, Self::off(r) + V_PAYLOAD);
                reg.payload = Payload::F(v);
                reg.payload_dirty = false;
                v
            }
        };
        self.set_reg(r, reg);
        v
    }

    fn knumber(&mut self, index: u32) -> V {
        let n = unsafe { (*self.k.add(index as usize)).n() };
        self.b.ins().f64const(n)
    }

    fn write(&mut self, r: u32, payload: Payload, meta: Meta) {
        if self.is_captured(r) {
            let base = self.base();
            let off = Self::off(r);
            let stack = self.stack;
            self.store_value(payload, meta, base, off, stack);
        } else {
            self.limit_dirty();
            let old = self.regs[r as usize];
            self.regs[r as usize] = Reg {
                payload,
                meta,
                payload_dirty: payload != Payload::Unknown,
                whole_dirty: matches!(meta, Meta::Whole(_) | Meta::Iter),
                mem_tag: if matches!(payload, Payload::V(_)) {
                    None
                } else {
                    old.mem_tag
                },

                touched: self.clock,
                intrinsic: None,
            };
        }
    }

    fn limit_dirty(&mut self) {
        let is_dirty = |reg: &Reg| reg.payload_dirty || reg.whole_dirty;
        let dirty = self.regs.iter().filter(|reg| is_dirty(reg)).count();
        if dirty < MAX_DIRTY {
            return;
        }
        let oldest = (0..self.src.maxstacksize as usize)
            .filter(|&r| is_dirty(&self.regs[r]))
            .min_by_key(|&r| self.regs[r].touched);
        if let Some(r) = oldest {
            let base = self.base();
            let reg = self.regs[r];
            self.write_back(r as u32, reg, base);
            let reg = &mut self.regs[r];
            reg.payload_dirty = false;
            reg.whole_dirty = false;
            reg.mem_tag = match reg.meta {
                Meta::Tag(tag) => Some(tag),
                _ => None,
            };
        }
    }

    fn write_number(&mut self, r: u32, v: V) {
        self.write(r, Payload::F(v), Meta::Tag(T_NUMBER));
    }

    fn write_constant(&mut self, r: u32, value: Value) {
        match value.tt {
            T_NIL => self.write(r, Payload::Unknown, Meta::Tag(T_NIL)),
            T_NUMBER => {
                let v = self.b.ins().f64const(value.n());
                self.write_number(r, v);
            }
            T_VECTOR | T_LIGHTUSERDATA => {
                let payload = self.iconst(value.v as i64);
                let whole = self.iconst(((value.tt as i64) << 32) | value.extra as i64);
                self.write(r, Payload::I(payload), Meta::Whole(whole));
            }
            tag => {
                let payload = self.iconst(value.v as i64);
                self.write(r, Payload::I(payload), Meta::Tag(tag));
            }
        }
        if value.tt == T_FUNCTION && !self.is_captured(r) {
            self.regs[r as usize].intrinsic = self.src.intrinsics.get(&value.v).copied();
        }
    }

    fn write_loaded(&mut self, r: u32, payload: V, whole: V) {
        self.write(r, Payload::I(payload), Meta::Whole(whole));
    }

    fn block(&self, pc: usize) -> Block {
        self.blocks[pc].expect("jump to a leader")
    }

    fn inherits(&self, pc: usize, from: usize) -> bool {
        pc > from && self.analysis.preds[pc] == 1 && !self.analysis.entry[pc]
    }

    fn prepare_branch(&mut self, from: usize, targets: &[usize]) {
        if targets.iter().any(|&t| !self.inherits(t, from)) {
            let (mut in_memory, mut kept) = (Bits::NONE, Bits::NONE);
            for &t in targets {
                if self.inherits(t, from) {
                    kept.union(&self.analysis.live[t]);
                    continue;
                }
                let mut needs = self.analysis.live[t];
                for &r in &self.analysis.promoted[t] {
                    needs.remove(r);
                    kept.add(r);
                }
                in_memory.union(&needs);
            }
            for i in 0..4 {
                kept.0[i] &= !in_memory.0[i];
            }
            self.flush_except(in_memory, kept);
        }
        for &t in targets {
            if self.inherits(t, from) {
                self.inherit.insert(t, self.regs.clone());
            }
        }
    }

    fn jump(&mut self, from: usize, to: usize) {
        self.prepare_branch(from, &[to]);
        let block = self.block(to);
        let args = self.edge_args(to);
        self.b.ins().jump(block, &args);
    }

    fn branch(&mut self, cond: V, from: usize, taken: usize, not_taken: usize) {
        self.prepare_branch(from, &[taken, not_taken]);
        let checked = [taken, not_taken].iter().any(|&to| {
            self.analysis.promoted[to]
                .iter()
                .any(|&r| self.unproven(r, to) || self.speculation_unchecked(r, to))
        });
        if checked {
            let (t, f) = (self.b.create_block(), self.b.create_block());
            self.b.ins().brif(cond, t, &[], f, &[]);
            for (block, to) in [(t, taken), (f, not_taken)] {
                self.b.seal_block(block);
                self.b.switch_to_block(block);
                let args = self.edge_args(to);
                let target = self.block(to);
                self.b.ins().jump(target, &args);
            }
            return;
        }
        let (t, f) = (self.block(taken), self.block(not_taken));
        let (ta, fa) = (self.edge_args(taken), self.edge_args(not_taken));
        self.b.ins().brif(cond, t, &ta, f, &fa);
    }

    fn as_int(&mut self, payload: Payload, r: u32) -> V {
        if let Payload::Int(v, _) = payload {
            return v;
        }
        let n = match payload {
            Payload::Unknown | Payload::V(_) => {
                let base = self.base();
                self.b
                    .ins()
                    .load(F64, self.stack, base, Self::off(r) + V_PAYLOAD)
            }
            other => self.payload_f(other),
        };
        let whole = if self.analysis.down_limits.has(r) {
            self.b.ins().ceil(n)
        } else {
            self.b.ins().floor(n)
        };
        self.b.ins().fcvt_to_sint_sat(I64, whole)
    }

    fn unproven(&self, r: u32, to: usize) -> bool {
        if self.analysis.iters[to].has(r) {
            return self.reg(r).meta != Meta::Iter;
        }
        let is_table = self.analysis.tables[to].has(r);
        let wanted = if is_table { T_TABLE } else { T_NUMBER };
        if self.reg(r).meta == Meta::Tag(wanted) {
            return false;
        }
        let at = self.pc;
        let mut out = if is_table {
            self.analysis.tables[at]
        } else {
            self.analysis.numbers[at]
        };
        let transfer: Transfer = if is_table {
            table_transfer
        } else {
            number_transfer
        };
        transfer(
            self.code,
            &self.src.k,
            &self.src.sites,
            &self.analysis.multret_args,
            at,
            &mut out,
        );
        !out.has(r)
    }

    fn speculation_unchecked(&self, r: u32, to: usize) -> bool {
        self.analysis.speculated[to].has(r)
            && !matches!(self.reg(r).payload, Payload::Int(_, bits) if bits <= LOOP_BITS)
    }

    fn entry_exit(&mut self, to: usize) {
        self.write_back_live(to);
        self.set_savedpc(to);
        let code = self.b.ins().iconst(I32, helpers::EXIT_ENTRY as i64);
        self.b.ins().jump(self.ret_block, &[BlockArg::Value(code)]);
    }

    fn edge_args(&mut self, to: usize) -> Vec<BlockArg> {
        let promoted = self.analysis.promoted[to].clone();
        let unproven: Vec<u32> = promoted
            .iter()
            .copied()
            .filter(|&r| self.unproven(r, to))
            .collect();
        let mut positions: HashMap<u32, V> = HashMap::new();
        for r in unproven {
            if self.analysis.iters[to].has(r) {
                let reg = self.reg(r);
                let base = self.base();
                let whole = match reg.meta {
                    Meta::Whole(whole) => whole,
                    Meta::Tag(tag) => self.iconst((tag as i64) << 32),
                    _ => self
                        .b
                        .ins()
                        .load(I64, self.stack, base, Self::off(r) + V_META),
                };
                let expected = self.iconst(ITER_WHOLE);
                let ok = self.b.ins().icmp(IntCC::Equal, whole, expected);
                let (cold, cont) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(ok, cont, &[], cold, &[]);
                self.b.seal_block(cold);
                self.b.seal_block(cont);
                self.b.set_cold_block(cold);
                self.b.switch_to_block(cold);
                self.entry_exit(to);
                self.b.switch_to_block(cont);
                let position = match reg.payload {
                    Payload::I(v) => v,
                    _ => self
                        .b
                        .ins()
                        .load(I64, self.stack, base, Self::off(r) + V_PAYLOAD),
                };
                positions.insert(r, position);
                continue;
            }
            let wanted = if self.analysis.tables[to].has(r) {
                T_TABLE
            } else {
                T_NUMBER
            };
            let meta = self.reg(r).meta;
            let tag = match meta {
                Meta::Unknown => {
                    let base = self.base();
                    self.load_tag_at(base, Self::off(r))
                }
                _ => self.tag_of(meta),
            };
            let ok = self.b.ins().icmp_imm_s(IntCC::Equal, tag, wanted as i64);
            let cold = self.b.create_block();
            let cont = self.b.create_block();
            self.b.ins().brif(ok, cont, &[], cold, &[]);
            self.b.seal_block(cold);
            self.b.seal_block(cont);
            self.b.set_cold_block(cold);
            self.b.switch_to_block(cold);
            self.entry_exit(to);
            self.b.switch_to_block(cont);
        }
        let mut whole: HashMap<u32, V> = HashMap::new();
        for &r in &promoted {
            if !self.speculation_unchecked(r, to) {
                continue;
            }
            let v = match self.reg(r).payload {
                Payload::Int(v, _) => v,
                payload => {
                    let n = match payload {
                        Payload::Unknown | Payload::V(_) => {
                            let base = self.base();
                            self.b
                                .ins()
                                .load(F64, self.stack, base, Self::off(r) + V_PAYLOAD)
                        }
                        other => self.payload_f(other),
                    };
                    let int = self.b.ins().fcvt_to_sint_sat(I64, n);
                    let back = self.b.ins().fcvt_from_sint(F64, int);
                    let back = self.b.ins().bitcast(I64, MemFlagsData::new(), back);
                    let bits = self.b.ins().bitcast(I64, MemFlagsData::new(), n);
                    let same = self.b.ins().icmp(IntCC::Equal, back, bits);
                    let (cold, cont) = (self.b.create_block(), self.b.create_block());
                    self.b.ins().brif(same, cont, &[], cold, &[]);
                    self.b.seal_block(cold);
                    self.b.seal_block(cont);
                    self.b.set_cold_block(cold);
                    self.b.switch_to_block(cold);
                    self.entry_exit(to);
                    self.b.switch_to_block(cont);
                    int
                }
            };
            let shifted = self.b.ins().iadd_imm_s(v, 1i64 << LOOP_BITS);
            let fits =
                self.b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedLessThan, shifted, 1i64 << (LOOP_BITS + 1));
            let (cold, cont) = (self.b.create_block(), self.b.create_block());
            self.b.ins().brif(fits, cont, &[], cold, &[]);
            self.b.seal_block(cold);
            self.b.seal_block(cont);
            self.b.set_cold_block(cold);
            self.b.switch_to_block(cold);
            self.entry_exit(to);
            self.b.switch_to_block(cont);
            whole.insert(r, v);
        }
        promoted
            .into_iter()
            .map(|r| {
                let payload = self.reg(r).payload;
                if let Some(&v) = whole.get(&r) {
                    return BlockArg::Value(v);
                }
                if self.analysis.iters[to].has(r) {
                    return BlockArg::Value(match positions.get(&r) {
                        Some(&v) => v,
                        None => self.payload_i(payload),
                    });
                }
                if self.analysis.tables[to].has(r) {
                    return BlockArg::Value(match payload {
                        Payload::I(v) => v,
                        _ => {
                            let base = self.base();
                            self.b
                                .ins()
                                .load(I64, self.stack, base, Self::off(r) + V_PAYLOAD)
                        }
                    });
                }
                if self.analysis.ints[to].has(r) {
                    return BlockArg::Value(self.as_int(payload, r));
                }
                let v = match payload {
                    Payload::Unknown | Payload::V(_) => {
                        let base = self.base();
                        self.b
                            .ins()
                            .load(F64, self.stack, base, Self::off(r) + V_PAYLOAD)
                    }
                    other => self.payload_f(other),
                };
                BlockArg::Value(v)
            })
            .collect()
    }

    fn safepoint(&mut self, pc: usize) {
        let slow = self.b.create_block();
        let charge = self.b.ins().iconst(I32, 1);
        self.count_safepoint(slow, charge);
        self.safepoint_exit(slow, pc, charge);
    }

    fn safepoint_exit(&mut self, slow: Block, pc: usize, charge: V) {
        let cont = self.b.create_block();
        self.b.ins().jump(cont, &[]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        let code = self.call_helper(helpers::safepoint, pc);
        self.check(code);
        let counter =
            self.iconst(unsafe { std::ptr::addr_of!((*self.g).interrupt_countdown) } as i64);
        let left = self.b.ins().load(I32, self.interrupts, counter, 0);
        let most = self.b.ins().iconst(I32, i64::from(i32::MAX));
        let room = self.b.ins().isub(most, charge);
        let left = self.b.ins().smin(left, room);
        let left = self.b.ins().iadd(left, charge);
        self.b.ins().store(self.interrupts, left, counter, 0);
        self.set_savedpc(pc);
        let frame = self.b.ins().iconst(I32, helpers::EXIT_FRAME as i64);
        self.b.ins().jump(self.ret_block, &[BlockArg::Value(frame)]);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
    }

    fn counted_safepoint(&mut self, pc: usize, count: V, step: i64) {
        const BATCH: i64 = 1 << SAFEPOINT_BATCH_BITS;
        let (slow, cont) = (self.b.create_block(), self.b.create_block());
        // Remove the step's factors of two. Its remaining odd increment visits
        // every residue modulo BATCH, regardless of the starting value. Masking
        // by BATCH*step-1 could miss every check (e.g. 1, 3, 5 with step 2).
        let normalized = self
            .b
            .ins()
            .ushr_imm_s(count, step.unsigned_abs().trailing_zeros() as i64);
        let low = self.b.ins().ireduce(I32, normalized);
        let bits = self.b.ins().band_imm_s(low, BATCH - 1);
        let due = self.b.create_block();
        self.b.set_cold_block(due);
        self.b.ins().brif(bits, cont, &[], due, &[]);
        self.b.seal_block(due);
        self.b.switch_to_block(due);
        let charge = self.b.ins().iconst(I32, BATCH);
        self.count_safepoint(slow, charge);
        self.b.ins().jump(cont, &[]);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
        self.safepoint_exit(slow, pc, charge);
    }

    fn translate(&mut self) {
        let mut pc = 0;
        let mut in_block = false;
        while pc < self.code.len() {
            if self.analysis.leader[pc] {
                let block = self.block(pc);
                if in_block {
                    self.jump(pc.wrapping_sub(1), pc);
                }
                self.b.switch_to_block(block);
                in_block = true;
                match self.inherit.remove(&pc) {
                    Some(state) => self.regs = state,
                    None => {
                        self.forget_all();
                        let params = self.b.block_params(block).to_vec();
                        for (i, &r) in self.analysis.promoted[pc].iter().enumerate() {
                            if self.analysis.iters[pc].has(r) {
                                self.regs[r as usize] = Reg {
                                    payload: Payload::I(params[i]),
                                    meta: Meta::Iter,
                                    payload_dirty: true,
                                    whole_dirty: true,
                                    mem_tag: None,
                                    touched: 0,
                                    intrinsic: None,
                                };
                                continue;
                            }
                            let is_table = self.analysis.tables[pc].has(r);
                            self.regs[r as usize] = Reg {
                                payload: if is_table {
                                    Payload::I(params[i])
                                } else if self.analysis.ints[pc].has(r) {
                                    Payload::Int(params[i], LOOP_BITS)
                                } else {
                                    Payload::F(params[i])
                                },
                                meta: Meta::Tag(if is_table { T_TABLE } else { T_NUMBER }),
                                payload_dirty: true,
                                whole_dirty: false,
                                mem_tag: None,
                                touched: 0,
                                intrinsic: None,
                            };
                        }
                    }
                }
            }
            let insn = self.code[pc];
            self.clock += 1;
            let op = insn_op(insn);
            if !in_block {
                pc += op_length(op);
                continue;
            }
            let next = pc + op_length(op);
            self.pc = pc;
            match self.instruction(pc, insn, op, next) {
                Next::Fall => pc = next,
                Next::At(to) => pc = to,
                Next::Ended => {
                    in_block = false;
                    pc = next;
                }
            }
        }
        if in_block {
            let code = self.b.ins().iconst(I32, helpers::EXIT_FRAME as i64);
            self.b.ins().jump(self.ret_block, &[BlockArg::Value(code)]);
        }
        for pc in 0..self.code.len() {
            if self.analysis.leader[pc] && !self.was_emitted(pc) {
                let block = self.block(pc);
                self.b.switch_to_block(block);
                let code = self.b.ins().iconst(I32, helpers::EXIT_FRAME as i64);
                self.b.ins().jump(self.ret_block, &[BlockArg::Value(code)]);
            }
        }
    }

    fn was_emitted(&self, pc: usize) -> bool {
        self.b
            .func
            .layout
            .is_block_inserted(self.blocks[pc].unwrap())
    }

    fn instruction(&mut self, pc: usize, insn: u32, op: u8, next: usize) -> Next {
        let (a, b, c) = (insn_a(insn), insn_b(insn), insn_c(insn));
        let d = insn_d(insn);
        let aux = self.code.get(pc + 1).copied().unwrap_or(0);
        let target = (pc as i64 + 1 + d as i64) as usize;
        match op {
            LOP_NOP | LOP_CAPTURE => {}
            LOP_LOADNIL => self.write(a, Payload::Unknown, Meta::Tag(T_NIL)),
            LOP_LOADB => {
                let v = self.iconst(b as i64);
                self.write(a, Payload::I(v), Meta::Tag(T_BOOLEAN));
                if c != 0 {
                    self.jump(pc, pc + 1 + c as usize);
                    return Next::Ended;
                }
            }
            LOP_LOADN => {
                if self.analysis.ints[next].has(a) {
                    let v = self.iconst(d as i64);
                    self.write(a, Payload::Int(v, 16), Meta::Tag(T_NUMBER));
                } else {
                    let v = self.b.ins().f64const(d as f64);
                    self.write_number(a, v);
                }
            }
            LOP_LOADK => {
                let value = unsafe { *self.k.add(d as usize) };
                match whole_constant(&value) {
                    Some(n) if self.analysis.ints[next].has(a) => {
                        let v = self.iconst(n);
                        self.write(a, Payload::Int(v, 30), Meta::Tag(T_NUMBER));
                    }
                    _ => self.write_constant(a, value),
                }
            }
            LOP_LOADKX => {
                let value = unsafe { *self.k.add(aux as usize) };
                self.write_constant(a, value);
            }
            LOP_MOVE => {
                let (payload, meta) = self.read(b);
                let intrinsic = self.reg(b).intrinsic;
                self.write(a, payload, meta);
                if !self.is_captured(a) {
                    self.regs[a as usize].intrinsic = intrinsic;
                }
            }
            LOP_GETIMPORT => {
                let value = unsafe { *self.k.add(d as usize) };
                if value.tt == T_NIL || self.site(pc) == SITE_GENERIC {
                    self.step(pc);
                } else {
                    self.guard_safeenv(pc);
                    self.write_constant(a, value);
                }
            }
            LOP_GETUPVAL => self.getupval(a, b),
            LOP_SETUPVAL => self.setupval(a, b),
            LOP_GETTABLEKS => self.gettableks(pc, a, b, aux),
            LOP_SETTABLEKS => self.settableks(pc, a, b, aux),
            LOP_GETTABLE => self.gettable(pc, a, b, c),
            LOP_SETTABLE => self.settable(pc, a, b, c),
            LOP_GETTABLEN => self.gettablen(pc, a, b, c),
            LOP_SETTABLEN => self.settablen(pc, a, b, c),
            LOP_ADD | LOP_SUB | LOP_MUL | LOP_DIV | LOP_MOD | LOP_POW | LOP_IDIV => {
                match self.site(pc) {
                    SITE_NUMBERS => {
                        self.expect_tag(b, T_NUMBER, pc);
                        self.expect_tag(c, T_NUMBER, pc);
                        if let (LOP_ADD | LOP_SUB, Payload::Int(x, xb), Payload::Int(y, yb)) =
                            (op, self.reg(b).payload, self.reg(c).payload)
                        {
                            let bits = xb.max(yb) + 1;
                            if bits <= MAX_INT_BITS {
                                let r = if op == LOP_ADD {
                                    self.b.ins().iadd(x, y)
                                } else {
                                    self.b.ins().isub(x, y)
                                };
                                self.write(a, Payload::Int(r, bits), Meta::Tag(T_NUMBER));
                                return Next::Fall;
                            }
                        }
                        let x = self.number(b, pc);
                        let y = self.number(c, pc);
                        let r = self.arith(op, x, y);
                        self.write_number(a, r);
                    }
                    SITE_VECTORS => {
                        let x = self.vector(b, pc);
                        let y = self.vector(c, pc);
                        self.vector_arith(op, a, x, y);
                    }
                    SITE_VECTOR_NUMBER => {
                        let x = self.vector(b, pc);
                        let y = self.number(c, pc);
                        let y = self.splat(y);
                        self.vector_arith(op, a, x, y);
                    }
                    SITE_NUMBER_VECTOR => {
                        let x = self.number(b, pc);
                        let x = self.splat(x);
                        let y = self.vector(c, pc);
                        self.vector_arith(op, a, x, y);
                    }
                    _ => self.helper_writes(helpers::arith, pc, &[a]),
                }
            }
            LOP_ADDK | LOP_SUBK | LOP_MULK | LOP_DIVK | LOP_MODK | LOP_POWK | LOP_IDIVK => {
                match self.site(pc) {
                    SITE_NUMBERS => {
                        self.expect_tag(b, T_NUMBER, pc);
                        let constant = unsafe { *self.k.add(c as usize) };
                        if let Payload::Int(x, bits) = self.reg(b).payload
                            && let Some((r, bits)) = self.whole_arith(op, x, bits, &constant)
                        {
                            self.write(a, Payload::Int(r, bits), Meta::Tag(T_NUMBER));
                            return Next::Fall;
                        }
                        let x = self.number(b, pc);
                        let r = if op == LOP_POWK {
                            self.powk(x, c)
                        } else {
                            self.arith_constant(op, x, constant.n())
                        };
                        self.write_number(a, r);
                    }
                    SITE_VECTOR_NUMBER => {
                        let x = self.vector(b, pc);
                        let y = self.knumber(c);
                        let y = self.splat(y);
                        self.vector_arith(op, a, x, y);
                    }
                    _ => self.helper_writes(helpers::arith, pc, &[a]),
                }
            }
            LOP_SUBRK | LOP_DIVRK => match self.site(pc) {
                SITE_NUMBERS => {
                    if op == LOP_SUBRK {
                        self.expect_tag(c, T_NUMBER, pc);
                        if let Payload::Int(y, bits) = self.reg(c).payload
                            && bits < MAX_INT_BITS
                            && let Some(k) = whole_constant(unsafe { &*self.k.add(b as usize) })
                        {
                            let x = self.iconst(k);
                            let r = self.b.ins().isub(x, y);
                            self.write(a, Payload::Int(r, bits.max(30) + 1), Meta::Tag(T_NUMBER));
                            return Next::Fall;
                        }
                    }
                    let x = self.knumber(b);
                    let y = self.number(c, pc);
                    let r = if op == LOP_SUBRK {
                        self.b.ins().fsub(x, y)
                    } else {
                        self.b.ins().fdiv(x, y)
                    };
                    self.write_number(a, r);
                }
                SITE_NUMBER_VECTOR => {
                    let x = self.knumber(b);
                    let x = self.splat(x);
                    let y = self.vector(c, pc);
                    self.vector_arith(op, a, x, y);
                }
                _ => self.helper_writes(helpers::arith, pc, &[a]),
            },
            LOP_MINUS => match self.site(pc) {
                SITE_NUMBERS => {
                    let x = self.number(b, pc);
                    let r = self.b.ins().fneg(x);
                    self.write_number(a, r);
                }
                SITE_VECTORS => {
                    let x = self.vector(b, pc);
                    let r = self.b.ins().fneg(x);
                    self.write(a, Payload::V(r), Meta::Tag(T_VECTOR));
                }
                _ => self.step(pc),
            },
            LOP_AND | LOP_OR => {
                let (pc_, mc) = self.read(c);
                self.and_or(op == LOP_AND, a, b, pc_, mc);
            }
            LOP_ANDK | LOP_ORK => {
                let value = unsafe { *self.k.add(c as usize) };
                let (pk, mk) = self.constant(value);
                self.and_or(op == LOP_ANDK, a, b, pk, mk);
            }
            LOP_LENGTH => self.length(pc, a, b),
            LOP_GETGLOBAL => self.getglobal(pc, a, aux),
            LOP_NOT => {
                let falsy = self.is_false(b);
                let v = self.b.ins().uextend(I64, falsy);
                self.write(a, Payload::I(v), Meta::Tag(T_BOOLEAN));
            }
            LOP_JUMP => {
                self.jump(pc, target);
                return Next::Ended;
            }
            LOP_JUMPBACK => {
                self.safepoint(pc);
                self.jump(pc, target);
                return Next::Ended;
            }
            LOP_JUMPX => {
                let to = (pc as i64 + 1 + insn_e(insn) as i64) as usize;
                self.safepoint(pc);
                self.jump(pc, to);
                return Next::Ended;
            }
            LOP_JUMPIF | LOP_JUMPIFNOT if matches!(self.read(a).1, Meta::Whole(_)) => {
                let (when_true, when_false) = if op == LOP_JUMPIF {
                    (target, next)
                } else {
                    (next, target)
                };
                self.branch_truthy(pc, a, when_true, when_false);
                return Next::Ended;
            }
            LOP_JUMPIF | LOP_JUMPIFNOT => {
                let falsy = self.is_false(a);
                let (when_false, when_true) = if op == LOP_JUMPIF {
                    (next, target)
                } else {
                    (target, next)
                };
                self.branch(falsy, pc, when_false, when_true);
                return Next::Ended;
            }
            LOP_FORNPREP if self.site(pc) == SITE_GENERIC => {
                self.step_and_leave(pc);
                return Next::Ended;
            }
            LOP_JUMPIFLE | LOP_JUMPIFNOTLE | LOP_JUMPIFLT | LOP_JUMPIFNOTLT
                if self.site(pc) == SITE_GENERIC =>
            {
                let (when_true, when_false) = if op == LOP_JUMPIFLE || op == LOP_JUMPIFLT {
                    (target, next)
                } else {
                    (next, target)
                };
                let or_equal = op == LOP_JUMPIFLE || op == LOP_JUMPIFNOTLE;
                self.compare_any(pc, a, aux, or_equal, when_true, when_false);
                return Next::Ended;
            }
            LOP_JUMPIFLE | LOP_JUMPIFNOTLE | LOP_JUMPIFLT | LOP_JUMPIFNOTLT => {
                self.expect_tag(a, T_NUMBER, pc);
                self.expect_tag(aux, T_NUMBER, pc);
                let le = op == LOP_JUMPIFLE || op == LOP_JUMPIFNOTLE;
                let cond = if let (Payload::Int(x, _), Payload::Int(y, _)) =
                    (self.reg(a).payload, self.reg(aux).payload)
                {
                    self.b.ins().icmp(
                        if le {
                            IntCC::SignedLessThanOrEqual
                        } else {
                            IntCC::SignedLessThan
                        },
                        x,
                        y,
                    )
                } else {
                    let x = self.number(a, pc);
                    let y = self.number(aux, pc);
                    self.b.ins().fcmp(
                        if le {
                            FloatCC::LessThanOrEqual
                        } else {
                            FloatCC::LessThan
                        },
                        x,
                        y,
                    )
                };
                let (when_true, when_false) = if op == LOP_JUMPIFLE || op == LOP_JUMPIFLT {
                    (target, next)
                } else {
                    (next, target)
                };
                self.branch(cond, pc, when_true, when_false);
                return Next::Ended;
            }
            LOP_JUMPIFEQ | LOP_JUMPIFNOTEQ => {
                let (when_eq, when_ne) = if op == LOP_JUMPIFEQ {
                    (target, next)
                } else {
                    (next, target)
                };
                self.jumpifeq(pc, a, aux, when_eq, when_ne);
                return Next::Ended;
            }
            LOP_JUMPXEQKNIL => {
                let meta = self.read(a).1;
                let tag = self.tag_of(meta);
                let hit = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_NIL as i64);
                self.branch_flag(hit, aux, pc, target, next);
                return Next::Ended;
            }
            LOP_JUMPXEQKB => {
                let (payload, meta) = self.read(a);
                let v = self.payload_i(payload);
                let low = self.b.ins().ireduce(I32, v);
                let tag = self.tag_of(meta);
                let wanted = self.b.ins().iconst(I32, (aux & 1) as i64);
                let same = self.b.ins().icmp(IntCC::Equal, low, wanted);
                self.branch_tagged(tag, T_BOOLEAN, same, aux, pc, target, next);
                return Next::Ended;
            }
            LOP_JUMPXEQKN => {
                let (payload, meta) = self.read(a);
                let x = self.payload_f(payload);
                let tag = self.tag_of(meta);
                let y = self.knumber(aux & 0xff_ffff);
                let same = self.b.ins().fcmp(FloatCC::Equal, x, y);
                self.branch_tagged(tag, T_NUMBER, same, aux, pc, target, next);
                return Next::Ended;
            }
            LOP_JUMPXEQKS => {
                let (payload, meta) = self.read(a);
                let v = self.payload_i(payload);
                let tag = self.tag_of(meta);
                let wanted = unsafe { (*self.k.add((aux & 0xff_ffff) as usize)).v };
                let same = self.b.ins().icmp_imm_s(IntCC::Equal, v, wanted as i64);
                self.branch_tagged(tag, T_STRING, same, aux, pc, target, next);
                return Next::Ended;
            }
            LOP_FORNPREP if self.analysis.int_loops.contains_key(&pc) => {
                let step = self.analysis.int_loops[&pc];
                let limit = self.number(a, pc);
                self.number(a + 1, pc);
                let start = self.number(a + 2, pc);
                let (int, whole) = match self.reg(a + 2).payload {
                    Payload::Int(v, _) => (Some(v), None),
                    _ => (None, Some(self.to_i32(start))),
                };
                if let Some(whole) = whole {
                    let back = self.b.ins().fcvt_from_sint(F64, whole);
                    let back = self.b.ins().bitcast(I64, MemFlagsData::new(), back);
                    let bits = self.b.ins().bitcast(I64, MemFlagsData::new(), start);
                    let exact = self.b.ins().icmp(IntCC::Equal, back, bits);
                    self.guard(exact, pc);
                }
                let count = int.unwrap_or_else(|| self.b.ins().sextend(I64, whole.unwrap()));
                let ordered = self.b.ins().fcmp(FloatCC::Equal, limit, limit);
                self.guard(ordered, pc);
                let rounded = if step > 0 {
                    self.b.ins().floor(limit)
                } else {
                    self.b.ins().ceil(limit)
                };
                let end = self.b.ins().fcvt_to_sint_sat(I64, rounded);
                let mut reg = self.reg(a);
                reg.payload = Payload::Int(end, LOOP_BITS);
                reg.payload_dirty = true;
                self.set_reg(a, reg);
                let mut reg = self.reg(a + 2);
                reg.payload = Payload::Int(count, LOOP_BITS);
                reg.payload_dirty = true;
                self.set_reg(a + 2, reg);
                let cc = if step > 0 {
                    IntCC::SignedLessThanOrEqual
                } else {
                    IntCC::SignedGreaterThanOrEqual
                };
                let run = self.b.ins().icmp(cc, count, end);
                self.branch(run, pc, next, target);
                return Next::Ended;
            }
            LOP_FORNLOOP if self.analysis.int_loops.contains_key(&pc) => {
                let step = self.analysis.int_loops[&pc];
                for r in [a, a + 2] {
                    let mut reg = self.reg(r);
                    if reg.meta == Meta::Unknown {
                        reg.meta = Meta::Tag(T_NUMBER);
                        reg.mem_tag = Some(T_NUMBER);
                        self.set_reg(r, reg);
                    }
                    if r == a + 2 && !matches!(reg.payload, Payload::Int(..)) {
                        let n = self.number(r, pc);
                        let whole = self.to_i32(n);
                        let back = self.b.ins().fcvt_from_sint(F64, whole);
                        let back = self.b.ins().bitcast(I64, MemFlagsData::new(), back);
                        let bits = self.b.ins().bitcast(I64, MemFlagsData::new(), n);
                        let same = self.b.ins().icmp(IntCC::Equal, back, bits);
                        self.guard(same, pc);
                        reg = self.reg(r);
                    }
                    let v = self.as_int(reg.payload, r);
                    reg.payload = Payload::Int(v, LOOP_BITS);
                    self.set_reg(r, reg);
                }
                let count = self.as_int(self.reg(a + 2).payload, a + 2);
                self.counted_safepoint(pc, count, step);
                let end = self.as_int(self.reg(a).payload, a);
                let count = self.as_int(self.reg(a + 2).payload, a + 2);
                let count = self.b.ins().iadd_imm_s(count, step);
                self.write(a + 2, Payload::Int(count, LOOP_BITS), Meta::Tag(T_NUMBER));
                let cc = if step > 0 {
                    IntCC::SignedLessThanOrEqual
                } else {
                    IntCC::SignedGreaterThanOrEqual
                };
                let more = self.b.ins().icmp(cc, count, end);
                self.branch(more, pc, target, next);
                return Next::Ended;
            }
            LOP_FORNPREP => {
                let limit = self.number(a, pc);
                let step = self.number(a + 1, pc);
                let idx = self.number(a + 2, pc);
                let run = self.loop_test(limit, step, idx);
                self.branch(run, pc, next, target);
                return Next::Ended;
            }
            LOP_FORNLOOP => {
                for r in a..a + 3 {
                    let mut reg = self.reg(r);
                    if reg.meta == Meta::Unknown {
                        reg.meta = Meta::Tag(T_NUMBER);
                        reg.mem_tag = Some(T_NUMBER);
                        self.set_reg(r, reg);
                    }
                }
                for r in a..a + 3 {
                    self.number(r, pc);
                }
                self.safepoint(pc);
                let (limit, step, idx) = (
                    self.number(a, pc),
                    self.number(a + 1, pc),
                    self.number(a + 2, pc),
                );
                let idx = self.b.ins().fadd(idx, step);
                self.write_number(a + 2, idx);
                let more = self.loop_test(limit, step, idx);
                self.branch(more, pc, target, next);
                return Next::Ended;
            }
            LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
                self.forgprep_table(pc, op, a, target);
                return Next::Ended;
            }
            LOP_FORGPREP => {
                self.helper_op(helpers::forgprep, pc);
                self.jump(pc, target);
                return Next::Ended;
            }
            LOP_FORGLOOP => {
                let cached = (aux & 0xff <= 2).then(|| self.forgloop_table(pc, a, target, next));
                if let Some((slow, cached)) = cached {
                    self.b.seal_block(slow);
                    self.b.switch_to_block(slow);
                    self.regs = cached;
                }
                self.safepoint(pc);
                self.flush(pc);
                self.forget_all();
                let code = self.call_helper(helpers::forgloop, pc);
                self.after_alternate(code, pc, target, next);
                return Next::Ended;
            }
            LOP_FASTCALL | LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3 => {
                let after = pc + c as usize + 2;
                if inline_builtin(
                    self.code,
                    &self.src.k,
                    &self.src.sites,
                    &self.analysis.multret_args,
                    pc,
                ) {
                    self.inline_call(pc, op, a, b, aux, after);
                    return Next::At(after);
                }
                self.builtin(pc, op, a as usize, b, aux, after, next);
                return Next::Ended;
            }
            LOP_CALL => {
                if self.reg(a).intrinsic == Some(Intrinsic::Yield)
                    && b != 0
                    && self.site(pc) != SITE_GENERIC
                {
                    self.inline_yield(pc, a, b, c);
                    return Next::Ended;
                }
                if !self.intrinsic_call(pc, a, b, c) && !self.try_inline_leaf(pc, a, b, c) {
                    self.call(pc, a, b, c);
                    self.forget_all();
                }
            }
            LOP_RETURN => {
                self.ret(pc, a, b);
                return Next::Ended;
            }
            LOP_NAMECALL => self.namecall(pc, a, b, aux),
            LOP_NEWCLOSURE => self.newclosure(pc, a, d as usize),
            LOP_NEWTABLE => self.newtable(pc, a, b, aux),
            LOP_DUPTABLE => self.duptable(pc, a, d as usize),
            LOP_CONCAT => {
                if c == b + 1
                    && (a == b || !self.analysis.live[pc + 1].has(b))
                    && (a == c || !self.analysis.live[pc + 1].has(c))
                {
                    self.concat2(pc, a, b, c);
                } else {
                    self.helper_op(helpers::concat, pc);
                }
            }
            LOP_SETLIST => self.setlist(pc, a, b, c, aux),
            LOP_GETVARARGS => self.helper_op(helpers::getvarargs, pc),
            LOP_PREPVARARGS => self.prepvarargs(pc, a),
            LOP_CLOSEUPVALS => self.helper_op(helpers::closeupvals, pc),
            LOP_FASTPCALL => {}
            LOP_SETGLOBAL | LOP_DUPCLOSURE | LOP_COVERAGE => self.step(pc),
            _ => {
                self.step_and_leave(pc);
                return Next::Ended;
            }
        }
        Next::Fall
    }

    fn whole_arith(&mut self, op: u8, x: V, bits: u8, constant: &Value) -> Option<(V, u8)> {
        match op {
            LOP_ADDK | LOP_SUBK => {
                let n = constant.n();
                if n.fract() != 0.0 || n.abs() >= 1e9 {
                    return None;
                }
                let by = if op == LOP_ADDK {
                    n as i64
                } else {
                    -(n as i64)
                };
                let constant_bits = by.unsigned_abs().bit_width() as u8;
                let wider = bits.max(constant_bits) + 1;
                (wider <= MAX_INT_BITS).then(|| (self.b.ins().iadd_imm_s(x, by), wider))
            }
            LOP_MULK => small_factor(constant).and_then(|factor| {
                let wider = bits + 16;
                (wider <= MAX_INT_BITS).then(|| (self.b.ins().imul_imm_s(x, factor), wider))
            }),
            LOP_MODK => power_of_two(constant).map(|shift| {
                let mask = (1i64 << shift) - 1;
                (self.b.ins().band_imm_s(x, mask), shift as u8 + 1)
            }),
            LOP_IDIVK => {
                power_of_two(constant).map(|shift| (self.b.ins().sshr_imm_s(x, shift as i64), bits))
            }
            _ => None,
        }
    }

    fn arith_constant(&mut self, op: u8, x: V, constant: f64) -> V {
        let y = self.b.ins().f64const(constant);
        if !matches!(op, LOP_DIVK | LOP_IDIVK | LOP_MODK) {
            return self.arith(op, x, y);
        }
        let Some(inverse) = exact_pow2_recip(constant) else {
            return self.arith(op, x, y);
        };
        let inverse = self.b.ins().f64const(inverse);
        let quotient = self.b.ins().fmul(x, inverse);
        if op == LOP_DIVK {
            return quotient;
        }
        let floored = self.b.ins().floor(quotient);
        if op == LOP_IDIVK {
            return floored;
        }
        let whole = self.b.ins().fmul(floored, y);
        self.b.ins().fsub(x, whole)
    }

    fn concat2(&mut self, pc: usize, a: u32, b: u32, c: u32) {
        let (ap, am) = self.read(b);
        let (bp, bm) = self.read(c);
        let ap_i = self.payload_i(ap);
        let aw = self.whole_of(ap, am);
        let bp_i = self.payload_i(bp);
        let bw = self.whole_of(bp, bm);
        let callee = self.iconst(helpers::concat2 as *const () as usize as i64);
        let call =
            self.b
                .ins()
                .call_indirect(self.sigs.concat2, callee, &[self.l, ap_i, aw, bp_i, bw]);
        let ts = self.b.inst_results(call)[0];
        let slow = self.b.create_block();
        let merge = self.merge_block(2, pc);
        self.or_slow(ts, slow);
        let str_whole = self.iconst((T_STRING as i64) << 32);
        self.jump_merge(&merge, &[ts, str_whole]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helpers::concat, pc);
        self.check(code);
        self.reload_base();
        let base = self.base();
        let payload = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_PAYLOAD);
        let whole = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_META);
        self.reload_into_merge(&merge, &[payload, whole]);
        let results = self.enter_merge(merge, pc);
        self.write_loaded(a, results[0], results[1]);
    }

    fn forgprep_table(&mut self, pc: usize, op: u8, a: u32, target: usize) {
        let (table, table_meta) = self.read(a + 1);
        let (start, start_meta) = self.read(a + 2);
        let cached = self.regs.clone();
        let slow = self.b.create_block();
        self.b.set_cold_block(slow);
        let env = self
            .b
            .ins()
            .load(I64, self.meta, self.cl, offset_of!(Closure, env) as i32);
        let safe = self
            .b
            .ins()
            .load(I8, self.meta, env, offset_of!(Table, safeenv) as i32);
        self.or_slow(safe, slow);
        let tag = self.tag_of(table_meta);
        let is_table = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_TABLE as i64);
        self.or_slow(is_table, slow);
        let start_tag = self.tag_of(start_meta);
        if op == LOP_FORGPREP_NEXT {
            let is_nil = self
                .b
                .ins()
                .icmp_imm_s(IntCC::Equal, start_tag, T_NIL as i64);
            self.or_slow(is_nil, slow);
        } else {
            let is_number = self
                .b
                .ins()
                .icmp_imm_s(IntCC::Equal, start_tag, T_NUMBER as i64);
            self.or_slow(is_number, slow);
            let value = self.payload_i(start);
            let zero = self.b.ins().icmp_imm_s(IntCC::Equal, value, 0);
            self.or_slow(zero, slow);
        }
        let _ = table;
        self.write(a, Payload::Unknown, Meta::Tag(T_NIL));
        let position = self.iconst(0);
        self.write(a + 2, Payload::I(position), Meta::Iter);
        self.jump(pc, target);
        self.regs = cached;
        self.b.seal_block(slow);
        self.b.switch_to_block(slow);
        self.helper_op(helpers::forgprep, pc);
        self.jump(pc, target);
    }

    fn forgloop_table(
        &mut self,
        pc: usize,
        a: u32,
        body: usize,
        after: usize,
    ) -> (Block, Vec<Reg>) {
        let (_, func_meta) = self.read(a);
        let (table_payload, table_meta) = self.read(a + 1);
        let func_tag = self.tag_of(func_meta);
        let table_tag = self.tag_of(table_meta);
        let (index_payload, _) = self.read(a + 2);
        let index = self.payload_i(index_payload);
        let index = self.b.ins().ireduce(I32, index);
        let cached = self.regs.clone();
        let slow = self.b.create_block();
        let finished = self.b.create_block();
        let ipairs = (self.code[pc + 1] as i32) < 0;
        const BATCH: i64 = 1 << SAFEPOINT_BATCH_BITS;
        let (due, counted, interrupt) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.set_cold_block(due);
        let within_batch = self.b.ins().band_imm_s(index, BATCH - 1);
        self.b.ins().brif(within_batch, counted, &[], due, &[]);
        self.b.seal_block(due);
        self.b.switch_to_block(due);
        let one = self.b.ins().iconst(I32, 1);
        let batch = self.b.ins().iconst(I32, BATCH);
        let charge = self.b.ins().select(index, batch, one);
        self.count_safepoint(interrupt, charge);
        self.b.ins().jump(counted, &[]);
        self.b.seal_block(counted);
        self.b.switch_to_block(counted);
        self.safepoint_exit(interrupt, pc, charge);
        if func_meta != Meta::Tag(T_NIL) {
            let is_nil = self
                .b
                .ins()
                .icmp_imm_s(IntCC::Equal, func_tag, T_NIL as i64);
            self.or_slow(is_nil, slow);
        }
        if table_meta != Meta::Tag(T_TABLE) {
            let is_table = self
                .b
                .ins()
                .icmp_imm_s(IntCC::Equal, table_tag, T_TABLE as i64);
            self.or_slow(is_table, slow);
        }
        let h = self.payload_i(table_payload);
        let (in_range, array) = self.in_array(h, index);
        let in_array = self.b.create_block();
        let in_hash = self.b.create_block();
        self.b.ins().brif(in_range, in_array, &[], in_hash, &[]);
        self.b.seal_block(in_array);
        self.b.seal_block(in_hash);
        let hit = self.b.create_block();
        self.b.append_block_param(hit, I64);
        self.b.append_block_param(hit, I64);
        self.b.append_block_param(hit, I64);
        self.b.append_block_param(hit, I64);
        self.b.append_block_param(hit, I32);
        self.b.switch_to_block(in_array);
        let slot = self.array_address(array, index);
        let whole = self.b.ins().load(I64, self.data, slot, V_META);
        let tag = self.tag_of(Meta::Whole(whole));
        let present = self.b.ins().icmp_imm_s(IntCC::NotEqual, tag, T_NIL as i64);
        let empty = if ipairs { finished } else { slow };
        self.or_slow(present, empty);
        let payload = self.b.ins().load(I64, self.data, slot, V_PAYLOAD);
        let next_index = self.b.ins().iadd_imm_s(index, 1);
        let number = if self.analysis.live[body].has(a + 3) {
            let number = self.b.ins().fcvt_from_uint(F64, next_index);
            self.b.ins().bitcast(I64, MemFlagsData::new(), number)
        } else {
            self.iconst(0)
        };
        let number_whole = self.iconst((T_NUMBER as i64) << 32);
        self.b.ins().jump(
            hit,
            &[
                BlockArg::Value(number),
                BlockArg::Value(number_whole),
                BlockArg::Value(payload),
                BlockArg::Value(whole),
                BlockArg::Value(next_index),
            ],
        );
        self.b.switch_to_block(in_hash);
        if ipairs {
            self.b.ins().jump(finished, &[]);
        } else {
            let size = self
                .b
                .ins()
                .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
            let at = self.b.ins().isub(index, size);
            let log2 = self
                .b
                .ins()
                .load(I8, self.meta, h, offset_of!(Table, lsizenode) as i32);
            let log2 = self.b.ins().uextend(I32, log2);
            let one = self.b.ins().iconst(I32, 1);
            let sizenode = self.b.ins().ishl(one, log2);
            let inside = self.b.ins().icmp(IntCC::UnsignedLessThan, at, sizenode);
            self.or_slow(inside, finished);
            let nodes = self
                .b
                .ins()
                .load(I64, self.meta, h, offset_of!(Table, node) as i32);
            let wide = self.b.ins().uextend(I64, at);
            let offset = self.b.ins().ishl_imm_s(wide, NODE_LOG2);
            let n = self.b.ins().iadd(nodes, offset);
            let val = offset_of!(LuaNode, val) as i32;
            let whole = self.b.ins().load(I64, self.data, n, val + V_META);
            let tag = self.b.ins().ushr_imm_s(whole, 32);
            let tag = self.b.ins().ireduce(I32, tag);
            let present = self.b.ins().icmp_imm_s(IntCC::NotEqual, tag, T_NIL as i64);
            self.or_slow(present, slow);
            let payload = self.b.ins().load(I64, self.data, n, val + V_PAYLOAD);
            let key = offset_of!(LuaNode, key) as i32;
            let key_payload =
                self.b
                    .ins()
                    .load(I64, self.meta, n, key + offset_of!(TKey, v) as i32);
            let key_extra =
                self.b
                    .ins()
                    .load(I32, self.meta, n, key + offset_of!(TKey, extra) as i32);
            let key_link =
                self.b
                    .ins()
                    .load(I32, self.meta, n, key + offset_of!(TKey, tt_next) as i32);
            let key_tag = self.b.ins().band_imm_s(key_link, 0xf);
            let key_tag = self.b.ins().uextend(I64, key_tag);
            let key_tag = self.b.ins().ishl_imm_s(key_tag, 32);
            let key_extra = self.b.ins().uextend(I64, key_extra);
            let key_whole = self.b.ins().bor(key_tag, key_extra);
            let next_index = self.b.ins().iadd_imm_s(index, 1);
            self.b.ins().jump(
                hit,
                &[
                    BlockArg::Value(key_payload),
                    BlockArg::Value(key_whole),
                    BlockArg::Value(payload),
                    BlockArg::Value(whole),
                    BlockArg::Value(next_index),
                ],
            );
        }
        self.b.seal_block(hit);
        self.b.switch_to_block(hit);
        let params = self.b.block_params(hit).to_vec();
        let wide = self.b.ins().uextend(I64, params[4]);
        self.write(a + 2, Payload::I(wide), Meta::Iter);
        self.write_loaded(a + 3, params[0], params[1]);
        self.write_loaded(a + 4, params[2], params[3]);
        self.jump(pc, body);
        self.regs = cached.clone();
        self.b.seal_block(finished);
        self.b.switch_to_block(finished);
        self.flush_set(self.analysis.live[after]);
        let target = self.block(after);
        let args = self.edge_args(after);
        self.b.ins().jump(target, &args);
        (slow, cached)
    }

    fn or_slow(&mut self, ok: V, slow: Block) {
        let cont = self.b.create_block();
        self.b.ins().brif(ok, cont, &[], slow, &[]);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
    }

    fn count_safepoint(&mut self, slow: Block, charge: V) {
        let count =
            self.iconst(unsafe { std::ptr::addr_of!((*self.g).interrupt_countdown) } as i64);
        let left = self.b.ins().load(I32, self.interrupts, count, 0);
        let left = self.b.ins().isub(left, charge);
        self.b.ins().store(self.interrupts, left, count, 0);
        let ok = self
            .b
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, left, 0);
        self.or_slow(ok, slow);
    }

    fn stack_room(&mut self) -> V {
        let ci = self
            .b
            .ins()
            .load(I64, self.frames, self.l, offset_of!(State, ci) as i32);
        let limit = self.b.ins().load(
            I64,
            self.frames,
            self.l,
            offset_of!(State, native_ci_limit) as i32,
        );
        self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, ci, limit)
    }

    fn call_nested(&mut self, entry: V, base: V, cl: V, cont: Block) {
        let zero = self.b.ins().iconst(I32, 0);
        let sig = self.sigs.entry.unwrap();
        let call = self
            .b
            .ins()
            .call_indirect(sig, entry, &[self.l, base, cl, zero]);
        let code = self.b.inst_results(call)[0];
        let returned = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, code, helpers::EXIT_RETURN as i64);
        let back = self.b.create_block();
        self.b.ins().brif(
            returned,
            back,
            &[],
            self.ret_block,
            &[BlockArg::Value(code)],
        );
        self.b.seal_block(back);
        self.b.switch_to_block(back);
        let proto = self.iconst(self.src.proto as i64);
        let native = self
            .b
            .ins()
            .load(I64, self.meta, proto, offset_of!(Proto, native) as i32);
        let frame = self.b.ins().iconst(I32, helpers::EXIT_FRAME as i64);
        self.b
            .ins()
            .brif(native, cont, &[], self.ret_block, &[BlockArg::Value(frame)]);
    }

    fn inline_yield(&mut self, pc: usize, a: u32, b: u32, c: u32) {
        let frame = self.frames;
        let calls = self
            .b
            .ins()
            .load(I16, frame, self.l, offset_of!(State, n_ccalls) as i32);
        let base_calls =
            self.b
                .ins()
                .load(I16, frame, self.l, offset_of!(State, base_ccalls) as i32);
        let yieldable = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, calls, base_calls);
        self.guard(yieldable, pc);
        let ci = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, ci) as i32);
        let end = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, end_ci) as i32);
        let room = self.b.ins().icmp(IntCC::UnsignedLessThan, ci, end);
        self.guard(room, pc);
        let (payload, _) = self.read(a);
        let cl = self.payload_i(payload);
        let size = self
            .b
            .ins()
            .load(I8, self.meta, cl, offset_of!(Closure, stacksize) as i32);
        let size = self.b.ins().uextend(I64, size);
        let bytes = self.b.ins().ishl_imm_s(size, VSIZE.trailing_zeros() as i64);
        let base = self.base();
        let func = self.b.ins().iadd_imm_s(base, Self::off(a) as i64);
        let new_base = self.b.ins().iadd_imm_s(func, VSIZE as i64);
        let top = self.b.ins().iadd_imm_s(func, b as i64 * VSIZE as i64);
        let frame_top = self.b.ins().iadd(top, bytes);
        let last = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, stack_last) as i32);
        let fits = self.b.ins().icmp(IntCC::UnsignedLessThan, frame_top, last);
        self.guard(fits, pc);
        self.flush(pc);
        self.set_savedpc(pc + 1);
        let new_ci = self.b.ins().iadd_imm_s(ci, size_of::<CallInfo>() as i64);
        let zero = self.iconst(0);
        self.b
            .ins()
            .store(frame, func, new_ci, offset_of!(CallInfo, func) as i32);
        self.b
            .ins()
            .store(frame, zero, new_ci, offset_of!(CallInfo, p) as i32);
        self.b
            .ins()
            .store(frame, new_base, new_ci, offset_of!(CallInfo, base) as i32);
        self.b
            .ins()
            .store(frame, frame_top, new_ci, offset_of!(CallInfo, top) as i32);
        self.b
            .ins()
            .store(frame, zero, new_ci, offset_of!(CallInfo, savedpc) as i32);
        let zero32 = self.b.ins().iconst(I32, 0);
        let wanted = self.b.ins().iconst(I32, c as i64 - 1);
        self.b
            .ins()
            .store(frame, zero32, new_ci, offset_of!(CallInfo, flags) as i32);
        self.b
            .ins()
            .store(frame, wanted, new_ci, offset_of!(CallInfo, nresults) as i32);
        self.b
            .ins()
            .store(frame, zero32, new_ci, offset_of!(CallInfo, errfunc) as i32);
        self.b
            .ins()
            .store(frame, new_ci, self.l, offset_of!(State, ci) as i32);
        self.b
            .ins()
            .store(frame, new_base, self.l, offset_of!(State, base) as i32);
        self.b
            .ins()
            .store(frame, top, self.l, offset_of!(State, top) as i32);
        let status = self.b.ins().iconst(I8, LUA_YIELD as i64);
        self.b
            .ins()
            .store(frame, status, self.l, offset_of!(State, status) as i32);
        let done = self.b.ins().iconst(I32, helpers::EXIT_DONE as i64);
        self.exit_with(done);
    }

    fn random_u32(&mut self) -> V {
        let state = self.iconst(unsafe { std::ptr::addr_of!((*self.g).rngstate) } as i64);
        let old = self.b.ins().load(I64, flags(), state, 0);
        let next = self
            .b
            .ins()
            .imul_imm_s(old, crate::stdlib::math::PCG32_MULTIPLIER as i64);
        let next = self
            .b
            .ins()
            .iadd_imm_s(next, crate::stdlib::math::PCG32_INC as i64);
        self.b.ins().store(flags(), next, state, 0);
        let shifted = self.b.ins().ushr_imm_s(old, 18);
        let xored = self.b.ins().bxor(shifted, old);
        let shifted = self.b.ins().ushr_imm_s(xored, 27);
        let bits = self.b.ins().ireduce(I32, shifted);
        let rotate = self.b.ins().ushr_imm_s(old, 59);
        let rotate = self.b.ins().ireduce(I32, rotate);
        self.b.ins().rotr(bits, rotate)
    }

    fn intrinsic_call(&mut self, pc: usize, a: u32, b: u32, c: u32) -> bool {
        if self.site(pc) == SITE_GENERIC {
            return false;
        }
        match self.reg(a).intrinsic {
            Some(Intrinsic::TableFreeze) if b == 2 && matches!(c, 1 | 2) => {
                let h = self.table(a + 1, pc);
                let ro = self
                    .b
                    .ins()
                    .load(I8, self.meta, h, offset_of!(Table, readonly) as i32);
                let writable = self.b.ins().icmp_imm_s(IntCC::Equal, ro, 0);
                self.guard(writable, pc);
                let bare = self.no_metatable(h);
                self.guard(bare, pc);
                let has_mm =
                    self.b
                        .ins()
                        .load(I8, self.meta, h, offset_of!(Table, has_mm_key) as i32);
                let no_mm = self.b.ins().icmp_imm_s(IntCC::Equal, has_mm, 0);
                self.guard(no_mm, pc);
                let one = self.b.ins().iconst(I8, 1);
                let no_tm = self
                    .b
                    .ins()
                    .iconst(I8, ((1u32 << (crate::tm::TM_EQ as u32 + 1)) - 1) as i64);
                self.b
                    .ins()
                    .store(self.meta, one, h, offset_of!(Table, readonly) as i32);
                self.b
                    .ins()
                    .store(self.meta, no_tm, h, offset_of!(Table, tmcache) as i32);
                if c == 2 {
                    self.write(a, Payload::I(h), Meta::Tag(T_TABLE));
                }
                return true;
            }
            Some(Intrinsic::TableIsFrozen) if b == 2 && c == 2 => {
                let h = self.table(a + 1, pc);
                let ro = self
                    .b
                    .ins()
                    .load(I8, self.meta, h, offset_of!(Table, readonly) as i32);
                let frozen = self.b.ins().icmp_imm_s(IntCC::NotEqual, ro, 0);
                let v = self.b.ins().uextend(I64, frozen);
                self.write(a, Payload::I(v), Meta::Tag(T_BOOLEAN));
                return true;
            }
            Some(Intrinsic::TableFind) if matches!(b, 3 | 4) && matches!(c, 1 | 2) => {
                let h = self.table(a + 1, pc);
                let start = if b == 3 {
                    self.b.ins().iconst(I32, 1)
                } else {
                    match self.offset_operand(a + 3, pc) {
                        Ok(wide) => {
                            let valid =
                                self.b
                                    .ins()
                                    .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, wide, 1);
                            let fits = self.b.ins().icmp_imm_s(
                                IntCC::SignedLessThanOrEqual,
                                wide,
                                i32::MAX as i64,
                            );
                            let ok = self.b.ins().band(valid, fits);
                            self.guard(ok, pc);
                            self.b.ins().ireduce(I32, wide)
                        }
                        Err(n) => {
                            let whole = self.to_i32(n);
                            let back = self.b.ins().fcvt_from_sint(F64, whole);
                            let exact = self.b.ins().fcmp(FloatCC::Equal, n, back);
                            let valid =
                                self.b
                                    .ins()
                                    .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, whole, 1);
                            let ok = self.b.ins().band(exact, valid);
                            self.guard(ok, pc);
                            whole
                        }
                    }
                };
                let (np, nm) = self.read(a + 2);
                let payload = self.payload_i(np);
                let whole = self.whole_of(np, nm);
                let callee = self.iconst(helpers::table_find_value as *const () as usize as i64);
                let call = self.b.ins().call_indirect(
                    self.sigs.table_find_value,
                    callee,
                    &[self.l, h, start, payload, whole],
                );
                let pos = self.b.inst_results(call)[0];
                let ok = self
                    .b
                    .ins()
                    .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, pos, 0);
                self.guard(ok, pc);
                if c == 2 {
                    let found = self.b.ins().icmp_imm_s(IntCC::NotEqual, pos, 0);
                    let num = self.b.ins().fcvt_from_sint(F64, pos);
                    let num_bits = self.b.ins().bitcast(I64, MemFlagsData::new(), num);
                    let zero = self.iconst(0);
                    let num_meta = self.iconst((T_NUMBER as i64) << 32);
                    let res_p = self.b.ins().select(found, num_bits, zero);
                    let res_w = self.b.ins().select(found, num_meta, zero);
                    self.write_loaded(a, res_p, res_w);
                }
                return true;
            }
            Some(Intrinsic::Random) if (1..=3).contains(&b) && c == 2 => {}
            _ => return false,
        }
        if b == 1 {
            let low = self.random_u32();
            let high = self.random_u32();
            let low = self.b.ins().uextend(I64, low);
            let high = self.b.ins().uextend(I64, high);
            let high = self.b.ins().ishl_imm_s(high, 32);
            let bits = self.b.ins().bor(low, high);
            let n = self.b.ins().fcvt_from_uint(F64, bits);
            let scale = self.b.ins().f64const(2f64.powi(-64));
            let n = self.b.ins().fmul(n, scale);
            self.write_number(a, n);
        } else {
            let mut bounds = Vec::new();
            for r in a + 1..a + b {
                let n = self.number(r, pc);
                let whole = self.to_i32(n);
                let back = self.b.ins().fcvt_from_sint(F64, whole);
                let exact = self.b.ins().fcmp(FloatCC::Equal, n, back);
                self.guard(exact, pc);
                bounds.push(self.b.ins().sextend(I64, whole));
            }
            let low = if b == 2 { self.iconst(1) } else { bounds[0] };
            let high = bounds[(b - 2) as usize];
            let valid = self.b.ins().icmp(IntCC::SignedLessThanOrEqual, low, high);
            self.guard(valid, pc);
            let span = self.b.ins().isub(high, low);
            let span = self.b.ins().iadd_imm_s(span, 1);
            let valid = self
                .b
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThan, span, 1i64 << 32);
            self.guard(valid, pc);
            let random = self.random_u32();
            let random = self.b.ins().uextend(I64, random);
            let product = self.b.ins().imul(span, random);
            let offset = self.b.ins().ushr_imm_s(product, 32);
            let result = self.b.ins().iadd(low, offset);
            self.write(a, Payload::Int(result, 32), Meta::Tag(T_NUMBER));
        }
        true
    }

    fn try_inline_leaf(&mut self, pc: usize, a: u32, b: u32, c: u32) -> bool {
        if self.site(pc) == SITE_GENERIC || !matches!(c, 0..=2) {
            return false;
        }
        let Some(callee) = self.src.inlined_callees.get(&pc) else {
            return false;
        };
        let nargs = if b != 0 {
            b - 1
        } else {
            let nargs = callee.numparams as u32;
            let base = self.base();
            let expected = self
                .b
                .ins()
                .iadd_imm_s(base, Self::off(a + 1 + nargs) as i64);
            let top = self
                .b
                .ins()
                .load(I64, self.frames, self.l, offset_of!(State, top) as i32);
            let as_guessed = self.b.ins().icmp(IntCC::Equal, top, expected);
            self.guard(as_guessed, pc);
            nargs
        };
        let (cp, cm) = self.read(a);
        match cm {
            Meta::Tag(T_FUNCTION) => {}
            Meta::Tag(_) => return false,
            _ => {
                let tag = self.tag_of(cm);
                let is_fn = self
                    .b
                    .ins()
                    .icmp_imm_s(IntCC::Equal, tag, T_FUNCTION as i64);
                self.guard(is_fn, pc);
            }
        }
        let cl = self.payload_i(cp);
        let is_c = self
            .b
            .ins()
            .load(I8, self.meta, cl, offset_of!(Closure, is_c) as i32);
        let is_lua = self.b.ins().icmp_imm_s(IntCC::Equal, is_c, 0);
        self.guard(is_lua, pc);
        let p = self
            .b
            .ins()
            .load(I64, self.meta, cl, offset_of!(Closure, p) as i32);
        let uid = self
            .b
            .ins()
            .load(I64, self.meta, p, offset_of!(Proto, uid) as i32);
        let same = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, uid, callee.uid as i64);
        self.guard(same, pc);
        let failed = self
            .b
            .ins()
            .load(I8, self.meta, p, offset_of!(Proto, native_failed) as i32);
        let ok = self.b.ins().icmp_imm_s(IntCC::Equal, failed, 0);
        self.guard(ok, pc);

        let mut vregs = [EMPTY; 16];
        for r in 0..callee.maxstacksize as usize {
            vregs[r].meta = Meta::Tag(T_NIL);
        }
        let passed = (callee.numparams as u32).min(nargs);
        for i in 0..passed {
            let (vp, vm) = self.read(a + 1 + i);
            vregs[i as usize] = Reg {
                payload: vp,
                meta: vm,
                ..EMPTY
            };
        }

        let expect_tag = |this: &mut Self, r: &Reg, want: Tag| match r.meta {
            Meta::Tag(t) if t == want => {}
            Meta::Tag(_) => {
                let never = this.b.ins().iconst(I8, 0);
                this.guard(never, pc);
            }
            _ => {
                let tag = this.tag_of(r.meta);
                let ok = this.b.ins().icmp_imm_s(IntCC::Equal, tag, want as i64);
                this.guard(ok, pc);
            }
        };

        let mut ipc = 0usize;
        let mut ret_reg = EMPTY;
        while ipc < callee.code.len() {
            let insn = callee.code[ipc];
            let op = insn_op(insn);
            let ra = insn_a(insn) as usize;
            let rb = insn_b(insn) as usize;
            let rc = insn_c(insn) as usize;
            let rd = insn_d(insn);
            let len = op_length(op);
            let aux = if len == 2 { callee.code[ipc + 1] } else { 0 };
            ipc += len;

            match op {
                LOP_NOP => {}
                LOP_LOADNIL => {
                    vregs[ra] = Reg {
                        meta: Meta::Tag(T_NIL),
                        ..EMPTY
                    };
                }
                LOP_LOADB => {
                    vregs[ra] = Reg {
                        payload: Payload::I(self.iconst((rb != 0) as i64)),
                        meta: Meta::Tag(T_BOOLEAN),
                        ..EMPTY
                    };
                }
                LOP_LOADN => {
                    vregs[ra] = Reg {
                        payload: Payload::Int(self.iconst(rd as i64), 16),
                        meta: Meta::Tag(T_NUMBER),
                        ..EMPTY
                    };
                }
                LOP_LOADK => {
                    let val = callee.k[rd as usize];
                    let (p, m) = match val.tt {
                        T_NIL => (Payload::Unknown, Meta::Tag(T_NIL)),
                        T_NUMBER => {
                            let n = val.n();
                            if let Some(i) = whole_constant(&val) {
                                (Payload::Int(self.iconst(i), 30), Meta::Tag(T_NUMBER))
                            } else {
                                (Payload::F(self.b.ins().f64const(n)), Meta::Tag(T_NUMBER))
                            }
                        }
                        tag => (Payload::I(self.iconst(val.v as i64)), Meta::Tag(tag)),
                    };
                    vregs[ra] = Reg {
                        payload: p,
                        meta: m,
                        ..EMPTY
                    };
                }
                LOP_MOVE => {
                    vregs[ra] = vregs[rb];
                }
                LOP_MINUS => {
                    let r = vregs[rb];
                    expect_tag(self, &r, T_NUMBER);
                    let x = self.payload_f(r.payload);
                    let neg = self.b.ins().fneg(x);
                    vregs[ra] = Reg {
                        payload: Payload::F(neg),
                        meta: Meta::Tag(T_NUMBER),
                        ..EMPTY
                    };
                }
                LOP_NOT => {
                    let r = vregs[rb];
                    let falsy = match r.meta {
                        Meta::Tag(T_NIL) => self.b.ins().iconst(I8, 1),
                        Meta::Tag(T_BOOLEAN) => {
                            let v = self.payload_i(r.payload);
                            let low = self.b.ins().ireduce(I32, v);
                            self.b.ins().icmp_imm_s(IntCC::Equal, low, 0)
                        }
                        Meta::Tag(_) => self.b.ins().iconst(I8, 0),
                        _ => {
                            let tag = self.tag_of(r.meta);
                            let is_nil = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_NIL as i64);
                            let is_bool =
                                self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_BOOLEAN as i64);
                            let v = self.payload_i(r.payload);
                            let low = self.b.ins().ireduce(I32, v);
                            let zero = self.b.ins().icmp_imm_s(IntCC::Equal, low, 0);
                            let bf = self.b.ins().band(is_bool, zero);
                            self.b.ins().bor(is_nil, bf)
                        }
                    };
                    let v = self.b.ins().uextend(I64, falsy);
                    vregs[ra] = Reg {
                        payload: Payload::I(v),
                        meta: Meta::Tag(T_BOOLEAN),
                        ..EMPTY
                    };
                }
                LOP_ADD | LOP_SUB | LOP_MUL | LOP_DIV | LOP_MOD | LOP_IDIV => {
                    let (lb, lc) = (vregs[rb], vregs[rc]);
                    expect_tag(self, &lb, T_NUMBER);
                    expect_tag(self, &lc, T_NUMBER);
                    if let (LOP_ADD | LOP_SUB, Payload::Int(x, xb), Payload::Int(y, yb)) =
                        (op, lb.payload, lc.payload)
                        && xb.max(yb) < MAX_INT_BITS
                    {
                        let res = if op == LOP_ADD {
                            self.b.ins().iadd(x, y)
                        } else {
                            self.b.ins().isub(x, y)
                        };
                        vregs[ra] = Reg {
                            payload: Payload::Int(res, xb.max(yb) + 1),
                            meta: Meta::Tag(T_NUMBER),
                            ..EMPTY
                        };
                    } else {
                        let x = self.payload_f(lb.payload);
                        let y = self.payload_f(lc.payload);
                        let res = self.arith(op, x, y);
                        vregs[ra] = Reg {
                            payload: Payload::F(res),
                            meta: Meta::Tag(T_NUMBER),
                            ..EMPTY
                        };
                    }
                }
                LOP_ADDK | LOP_SUBK | LOP_MULK | LOP_DIVK | LOP_MODK | LOP_IDIVK => {
                    let lb = vregs[rb];
                    expect_tag(self, &lb, T_NUMBER);
                    let constant = callee.k[rc];
                    let whole = match lb.payload {
                        Payload::Int(x, bits) => self.whole_arith(op, x, bits, &constant),
                        _ => None,
                    };
                    let payload = match whole {
                        Some((r, bits)) => Payload::Int(r, bits),
                        None => {
                            let x = self.payload_f(lb.payload);
                            Payload::F(self.arith_constant(op, x, constant.n()))
                        }
                    };
                    vregs[ra] = Reg {
                        payload,
                        meta: Meta::Tag(T_NUMBER),
                        ..EMPTY
                    };
                }
                LOP_SUBRK | LOP_DIVRK => {
                    let lc = vregs[rc];
                    expect_tag(self, &lc, T_NUMBER);
                    let x = self.b.ins().f64const(callee.k[rb].n());
                    let y = self.payload_f(lc.payload);
                    let res = if op == LOP_SUBRK {
                        self.b.ins().fsub(x, y)
                    } else {
                        self.b.ins().fdiv(x, y)
                    };
                    vregs[ra] = Reg {
                        payload: Payload::F(res),
                        meta: Meta::Tag(T_NUMBER),
                        ..EMPTY
                    };
                }
                LOP_GETTABLEKS => {
                    let lb = vregs[rb];
                    expect_tag(self, &lb, T_TABLE);
                    let h = self.payload_i(lb.payload);
                    let kv = callee.k[aux as usize].v as i64;
                    let nodes =
                        self.b
                            .ins()
                            .load(I64, self.meta, h, offset_of!(Table, node) as i32);
                    let node = if rc == 0 {
                        nodes
                    } else {
                        let mask = self.b.ins().load(
                            I8,
                            self.meta,
                            h,
                            offset_of!(Table, nodemask8) as i32,
                        );
                        let mask = self.b.ins().uextend(I64, mask);
                        let slot = self.b.ins().band_imm_s(mask, rc as i64);
                        let off = self.b.ins().ishl_imm_s(slot, NODE_LOG2);
                        self.b.ins().iadd(nodes, off)
                    };
                    let key_off = offset_of!(LuaNode, key) as i32;
                    let key_v = self.b.ins().load(
                        I64,
                        self.meta,
                        node,
                        key_off + offset_of!(TKey, v) as i32,
                    );
                    let key_ok = self.b.ins().icmp_imm_s(IntCC::Equal, key_v, kv);
                    self.guard(key_ok, pc);
                    let link = self.b.ins().load(
                        I32,
                        self.meta,
                        node,
                        key_off + offset_of!(TKey, tt_next) as i32,
                    );
                    let key_tt = self.b.ins().band_imm_s(link, 0xf);
                    let is_str = self
                        .b
                        .ins()
                        .icmp_imm_s(IntCC::Equal, key_tt, T_STRING as i64);
                    self.guard(is_str, pc);
                    let val_off = offset_of!(LuaNode, val) as i32;
                    let whole = self.b.ins().load(I64, self.data, node, val_off + V_META);
                    let tag = self.tag_of(Meta::Whole(whole));
                    self.guard(tag, pc);
                    let payload = self.b.ins().load(I64, self.data, node, val_off + V_PAYLOAD);
                    vregs[ra] = Reg {
                        payload: Payload::I(payload),
                        meta: Meta::Whole(whole),
                        ..EMPTY
                    };
                }
                LOP_GETTABLEN => {
                    let lb = vregs[rb];
                    expect_tag(self, &lb, T_TABLE);
                    let h = self.payload_i(lb.payload);
                    let bare = self.no_metatable(h);
                    self.guard(bare, pc);
                    let size =
                        self.b
                            .ins()
                            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
                    let in_bounds =
                        self.b
                            .ins()
                            .icmp_imm_u(IntCC::UnsignedGreaterThan, size, rc as i64);
                    self.guard(in_bounds, pc);
                    let array =
                        self.b
                            .ins()
                            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
                    let off = rc as i32 * VSIZE;
                    let payload = self.b.ins().load(I64, self.data, array, off + V_PAYLOAD);
                    let whole = self.b.ins().load(I64, self.data, array, off + V_META);
                    vregs[ra] = Reg {
                        payload: Payload::I(payload),
                        meta: Meta::Whole(whole),
                        ..EMPTY
                    };
                }
                LOP_RETURN => {
                    ret_reg = vregs[ra];
                }
                _ => unreachable!("unexpected op in snapshot_leaf"),
            }
        }

        if c != 1 {
            self.write(a, ret_reg.payload, ret_reg.meta);
        }
        if c == 0 {
            let base = self.base();
            let reg = self.regs[a as usize];
            self.write_back(a, reg, base);
            let reg = &mut self.regs[a as usize];
            reg.payload_dirty = false;
            reg.whole_dirty = false;
            if let Meta::Tag(tag) = reg.meta {
                reg.mem_tag = Some(tag);
            }
            let top = self.b.ins().iadd_imm_s(base, Self::off(a + 1) as i64);
            self.b
                .ins()
                .store(self.frames, top, self.l, offset_of!(State, top) as i32);
        } else if b == 0 {
            let ci = self
                .b
                .ins()
                .load(I64, self.frames, self.l, offset_of!(State, ci) as i32);
            let ci_top = self
                .b
                .ins()
                .load(I64, self.frames, ci, offset_of!(CallInfo, top) as i32);
            self.b
                .ins()
                .store(self.frames, ci_top, self.l, offset_of!(State, top) as i32);
        }
        true
    }

    fn call(&mut self, pc: usize, a: u32, b: u32, c: u32) {
        let (payload, meta) = self.read(a);
        self.flush(pc);
        let slow = self.b.create_block();
        let cont = self.b.create_block();
        let cl = self.payload_i(payload);
        match meta {
            Meta::Tag(T_FUNCTION) => {}
            _ => {
                let tag = self.tag_of(meta);
                let is_function = self
                    .b
                    .ins()
                    .icmp_imm_s(IntCC::Equal, tag, T_FUNCTION as i64);
                self.or_slow(is_function, slow);
            }
        }
        let meta_mem = self.meta;
        let is_c = self
            .b
            .ins()
            .load(I8, meta_mem, cl, offset_of!(Closure, is_c) as i32);
        let is_lua = self.b.ins().icmp_imm_s(IntCC::Equal, is_c, 0);
        self.or_slow(is_lua, slow);
        let p = self
            .b
            .ins()
            .load(I64, meta_mem, cl, offset_of!(Closure, p) as i32);
        let native = self
            .b
            .ins()
            .load(I64, meta_mem, p, offset_of!(Proto, native) as i32);
        let compiled = self.b.ins().icmp_imm_s(IntCC::NotEqual, native, 0);
        self.or_slow(compiled, slow);
        let base = self.base();
        let func = self.b.ins().iadd_imm_s(base, Self::off(a) as i64);
        let frame = self.frames;
        let numparams = self
            .b
            .ins()
            .load(I8, meta_mem, p, offset_of!(Proto, numparams) as i32);
        let (argtop, enough) = if b != 0 {
            let argtop = self.b.ins().iadd_imm_s(func, b as i64 * VSIZE as i64);
            let enough =
                self.b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, numparams, b as i64 - 1);
            (argtop, enough)
        } else {
            let argtop = self
                .b
                .ins()
                .load(I64, frame, self.l, offset_of!(State, top) as i32);
            let bytes = self.b.ins().isub(argtop, func);
            let count = self
                .b
                .ins()
                .ushr_imm_s(bytes, VSIZE.trailing_zeros() as i64);
            let count = self.b.ins().iadd_imm_s(count, -1);
            let wanted = self.b.ins().uextend(I64, numparams);
            let enough = self
                .b
                .ins()
                .icmp(IntCC::UnsignedLessThanOrEqual, wanted, count);
            (argtop, enough)
        };
        let is_vararg = self
            .b
            .ins()
            .load(I8, meta_mem, p, offset_of!(Proto, is_vararg) as i32);
        let (short, plenty) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(short);
        self.b.ins().brif(enough, plenty, &[], short, &[]);
        self.b.seal_block(short);
        self.b.switch_to_block(short);
        self.b.ins().brif(is_vararg, slow, &[], plenty, &[]);
        self.b.seal_block(plenty);
        self.b.switch_to_block(plenty);
        let ci = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, ci) as i32);
        let limit = self.b.ins().load(
            I64,
            frame,
            self.l,
            offset_of!(State, native_ci_limit) as i32,
        );
        let room = self.b.ins().icmp(IntCC::NotEqual, ci, limit);
        self.or_slow(room, slow);
        let stacksize = self
            .b
            .ins()
            .load(I8, meta_mem, cl, offset_of!(Closure, stacksize) as i32);
        let stacksize = self.b.ins().uextend(I64, stacksize);
        let bytes = self
            .b
            .ins()
            .ishl_imm_s(stacksize, VSIZE.trailing_zeros() as i64);
        let new_top = self.b.ins().iadd(argtop, bytes);
        let stack_last =
            self.b
                .ins()
                .load(I64, frame, self.l, offset_of!(State, stack_last) as i32);
        let fits = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThan, new_top, stack_last);
        self.or_slow(fits, slow);
        let new_base = self.b.ins().iadd_imm_s(func, VSIZE as i64);
        let (clear, clearing, committed) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(clearing, I64);
        self.b.set_cold_block(clear);
        self.b.set_cold_block(clearing);
        self.b.ins().brif(enough, committed, &[], clear, &[]);
        self.b.seal_block(clear);
        self.b.switch_to_block(clear);
        let wanted = self.b.ins().uextend(I64, numparams);
        let bytes = self
            .b
            .ins()
            .ishl_imm_s(wanted, VSIZE.trailing_zeros() as i64);
        let args_end = self.b.ins().iadd(new_base, bytes);
        self.b.ins().jump(clearing, &[BlockArg::Value(argtop)]);
        self.b.switch_to_block(clearing);
        let at = self.b.block_params(clearing)[0];
        let stack = self.stack;
        self.store_meta(Meta::Tag(T_NIL), at, 0, stack);
        let next = self.b.ins().iadd_imm_s(at, VSIZE as i64);
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, next, args_end);
        self.b
            .ins()
            .brif(more, clearing, &[BlockArg::Value(next)], committed, &[]);
        self.b.seal_block(clearing);
        self.b.seal_block(committed);
        self.b.switch_to_block(committed);
        let resume = self.code_address(pc + 1);
        self.b
            .ins()
            .store(frame, resume, ci, offset_of!(CallInfo, savedpc) as i32);
        let new_ci = self.b.ins().iadd_imm_s(ci, size_of::<CallInfo>() as i64);
        const {
            assert!(offset_of!(CallInfo, flags) == offset_of!(CallInfo, nresults) + 4);
        }
        let nresults_and_flags = self.iconst(((c as i64 - 1) as u32) as i64);
        self.b
            .ins()
            .store(frame, func, new_ci, offset_of!(CallInfo, func) as i32);
        self.b
            .ins()
            .store(frame, p, new_ci, offset_of!(CallInfo, p) as i32);
        self.b
            .ins()
            .store(frame, new_base, new_ci, offset_of!(CallInfo, base) as i32);
        self.b
            .ins()
            .store(frame, new_top, new_ci, offset_of!(CallInfo, top) as i32);
        self.b.ins().store(
            frame,
            nresults_and_flags,
            new_ci,
            offset_of!(CallInfo, nresults) as i32,
        );
        self.b
            .ins()
            .store(frame, new_ci, self.l, offset_of!(State, ci) as i32);
        self.b
            .ins()
            .store(frame, new_base, self.l, offset_of!(State, base) as i32);
        let l_top = self.b.ins().select(is_vararg, argtop, new_top);
        self.b
            .ins()
            .store(frame, l_top, self.l, offset_of!(State, top) as i32);
        let entry = self
            .b
            .ins()
            .load(I64, meta_mem, native, offset_of!(NativeProto, entry) as i32);
        self.call_nested(entry, new_base, cl, cont);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        let code = self.call_helper(helpers::call, pc);
        let pushed = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, code, helpers::EXIT_FRAME as i64);
        let not_done = self.b.create_block();
        self.b.ins().brif(code, not_done, &[], cont, &[]);
        self.b.seal_block(not_done);
        self.b.switch_to_block(not_done);
        let enter = self.b.create_block();
        self.b
            .ins()
            .brif(pushed, enter, &[], self.ret_block, &[BlockArg::Value(code)]);
        self.b.seal_block(enter);
        self.b.switch_to_block(enter);
        let ci = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, ci) as i32);
        let p = self
            .b
            .ins()
            .load(I64, frame, ci, offset_of!(CallInfo, p) as i32);
        let native = self
            .b
            .ins()
            .load(I64, meta_mem, p, offset_of!(Proto, native) as i32);
        let has_code = self.b.create_block();
        self.b.ins().brif(
            native,
            has_code,
            &[],
            self.ret_block,
            &[BlockArg::Value(code)],
        );
        self.b.seal_block(has_code);
        self.b.switch_to_block(has_code);
        let nest = self.stack_room();
        let nesting = self.b.create_block();
        self.b
            .ins()
            .brif(nest, nesting, &[], self.ret_block, &[BlockArg::Value(code)]);
        self.b.seal_block(nesting);
        self.b.switch_to_block(nesting);
        let new_base = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, base) as i32);
        let func = self
            .b
            .ins()
            .load(I64, frame, ci, offset_of!(CallInfo, func) as i32);
        let cl = self.b.ins().load(I64, self.stack, func, V_PAYLOAD);
        let entry = self
            .b
            .ins()
            .load(I64, meta_mem, native, offset_of!(NativeProto, entry) as i32);
        self.call_nested(entry, new_base, cl, cont);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
        self.reload_base();
    }

    fn alloc_object(&mut self, size: usize, tt: Tag, slow: Block) -> V {
        let class = size.div_ceil(crate::gc::POOL_GRANULE).max(1);
        let charged = (class * crate::gc::POOL_GRANULE) as i64;
        let gc_at = unsafe { std::ptr::addr_of_mut!((*self.g).gc) };
        let free_at =
            self.iconst(unsafe { std::ptr::addr_of_mut!((*gc_at).pools.free[class]) } as i64);
        let total_at = self.iconst(unsafe { std::ptr::addr_of_mut!((*gc_at).totalbytes) } as i64);
        let threshold_at =
            self.iconst(unsafe { std::ptr::addr_of_mut!((*gc_at).threshold) } as i64);
        let young_at = self.iconst(unsafe { std::ptr::addr_of_mut!((*gc_at).young) } as i64);
        let white_at = self.iconst(unsafe { std::ptr::addr_of_mut!((*gc_at).currentwhite) } as i64);
        let heap = flags();
        let object = self.b.ins().load(I64, heap, free_at, 0);
        self.or_slow(object, slow);
        let total = self.b.ins().load(I64, heap, total_at, 0);
        let total = self.b.ins().iadd_imm_s(total, charged);
        let threshold = self.b.ins().load(I64, heap, threshold_at, 0);
        let room = self.b.ins().icmp(IntCC::UnsignedLessThan, total, threshold);
        self.or_slow(room, slow);
        let next_free = self.b.ins().load(I64, heap, object, 0);
        self.b.ins().store(heap, next_free, free_at, 0);
        self.b.ins().store(heap, total, total_at, 0);
        let young = self.b.ins().load(I64, heap, young_at, 0);
        self.b
            .ins()
            .store(heap, young, object, offset_of!(GcHeader, next) as i32);
        self.b.ins().store(heap, object, young_at, 0);
        let white = self.b.ins().load(I8, heap, white_at, 0);
        let tag = self.b.ins().iconst(I8, tt as i64);
        let zero = self.b.ins().iconst(I8, 0);
        self.b
            .ins()
            .store(heap, tag, object, offset_of!(GcHeader, tt) as i32);
        self.b
            .ins()
            .store(heap, white, object, offset_of!(GcHeader, marked) as i32);
        self.b
            .ins()
            .store(heap, zero, object, offset_of!(GcHeader, memcat) as i32);
        object
    }

    fn newtable(&mut self, pc: usize, a: u32, b: u32, aux: u32) {
        let heap = flags();
        let (total, inline_class, narray, lsize) = if b == 0 && aux == 0 {
            (size_of::<Table>(), 0u8, 0i32, None)
        } else if b == 0 && aux > 0 {
            let total = Table::INLINE_OFFSET + aux as usize * size_of::<Value>();
            if total > crate::gc::POOL_LIMIT {
                self.helper_writes(helpers::newtable, pc, &[a]);
                self.note_new_table(a);
                return;
            }
            (
                total,
                (total / crate::gc::POOL_GRANULE) as u8,
                aux as i32,
                None,
            )
        } else if aux == 0 && b > 0 && b <= 5 {
            let lsize = (b - 1) as u8;
            let size = 1usize << lsize;
            let total = Table::INLINE_OFFSET + size * size_of::<LuaNode>();
            if total > crate::gc::POOL_LIMIT {
                self.helper_writes(helpers::newtable, pc, &[a]);
                self.note_new_table(a);
                return;
            }
            (
                total,
                (total / crate::gc::POOL_GRANULE) as u8,
                0i32,
                Some((lsize, size)),
            )
        } else {
            self.helper_writes(helpers::newtable, pc, &[a]);
            self.note_new_table(a);
            return;
        };
        let slow = self.b.create_block();
        let merge = self.merge_block(1, pc);
        let object = self.alloc_object(total, T_TABLE, slow);
        let null = self.iconst(0);
        let zero32 = self.b.ins().iconst(I32, 0);
        let zero8 = self.b.ins().iconst(I8, 0);
        let all = self.b.ins().iconst(I8, 0xff);
        let inline_cls = self.b.ins().iconst(I8, inline_class as i64);
        let (array_ptr, node_ptr, sizearray, lastfree, lsizenode, nodemask8, zero_chunks) =
            if let Some((ls, size)) = lsize {
                let nodes = self.b.ins().iadd_imm_s(object, Table::INLINE_OFFSET as i64);
                let lf = self.b.ins().iconst(I32, size as i64);
                let ls_v = self.b.ins().iconst(I8, ls as i64);
                let nm_v = self.b.ins().iconst(I8, ((1i32 << ls) - 1) as u8 as i64);
                (null, nodes, zero32, lf, ls_v, nm_v, size * 2)
            } else if narray > 0 {
                let arr = self.b.ins().iadd_imm_s(object, Table::INLINE_OFFSET as i64);
                let node = self.iconst(crate::table::dummynode() as i64);
                let sa = self.b.ins().iconst(I32, narray as i64);
                (arr, node, sa, zero32, zero8, zero8, narray as usize)
            } else {
                let node = self.iconst(crate::table::dummynode() as i64);
                (null, node, zero32, zero32, zero8, zero8, 0usize)
            };
        for (value, off) in [
            (null, offset_of!(Table, metatable)),
            (array_ptr, offset_of!(Table, array)),
            (node_ptr, offset_of!(Table, node)),
            (sizearray, offset_of!(Table, sizearray)),
            (lastfree, offset_of!(Table, lastfree)),
            (all, offset_of!(Table, tmcache)),
            (lsizenode, offset_of!(Table, lsizenode)),
            (zero8, offset_of!(Table, readonly)),
            (zero8, offset_of!(Table, safeenv)),
            (nodemask8, offset_of!(Table, nodemask8)),
            (inline_cls, offset_of!(Table, inline_class)),
            (zero8, offset_of!(Table, has_mm_key)),
        ] {
            self.b.ins().store(heap, value, object, off as i32);
        }
        if zero_chunks > 0 {
            let zero_const = self.b.func.dfg.constants.insert(vec![0u8; 16].into());
            let zvec = self.b.ins().vconst(I64X2, zero_const);
            if zero_chunks <= 8 {
                for i in 0..zero_chunks {
                    self.b
                        .ins()
                        .store(heap, zvec, object, (Table::INLINE_OFFSET + i * 16) as i32);
                }
            } else {
                let start = self.b.ins().iadd_imm_s(object, Table::INLINE_OFFSET as i64);
                let end = self
                    .b
                    .ins()
                    .iadd_imm_s(object, (Table::INLINE_OFFSET + zero_chunks * 16) as i64);
                let loop_bb = self.b.create_block();
                let done_bb = self.b.create_block();
                self.b.append_block_param(loop_bb, I64);
                self.b.ins().jump(loop_bb, &[BlockArg::Value(start)]);
                self.b.switch_to_block(loop_bb);
                let p = self.b.block_params(loop_bb)[0];
                self.b.ins().store(heap, zvec, p, 0);
                let next_p = self.b.ins().iadd_imm_s(p, 16);
                let more = self.b.ins().icmp(IntCC::UnsignedLessThan, next_p, end);
                self.b
                    .ins()
                    .brif(more, loop_bb, &[BlockArg::Value(next_p)], done_bb, &[]);
                self.b.seal_block(loop_bb);
                self.b.seal_block(done_bb);
                self.b.switch_to_block(done_bb);
            }
        }
        self.jump_merge(&merge, &[object]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helpers::newtable, pc);
        self.check(code);
        self.reload_base();
        let base = self.base();
        let made = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_PAYLOAD);
        self.reload_into_merge(&merge, &[made]);
        let results = self.enter_merge(merge, pc);
        self.write(a, Payload::I(results[0]), Meta::Tag(T_TABLE));
    }

    fn duptable(&mut self, pc: usize, a: u32, template_idx: usize) {
        let Some(info) = self.src.templates.get(template_idx).copied().flatten() else {
            self.helper_writes(helpers::duptable, pc, &[a]);
            self.note_new_table(a);
            return;
        };
        let size = 1usize << info.lsizenode;
        let total = Table::INLINE_OFFSET + size * size_of::<LuaNode>();
        if total > crate::gc::POOL_LIMIT {
            self.helper_writes(helpers::duptable, pc, &[a]);
            self.note_new_table(a);
            return;
        }
        let slow = self.b.create_block();
        let merge = self.merge_block(1, pc);
        let object = self.alloc_object(total, T_TABLE, slow);
        let heap = flags();
        let null = self.iconst(0);
        let zero32 = self.b.ins().iconst(I32, 0);
        let zero8 = self.b.ins().iconst(I8, 0);
        let nodes = self.b.ins().iadd_imm_s(object, Table::INLINE_OFFSET as i64);
        let lastfree = self.b.ins().iconst(I32, info.lastfree as i64);
        let tmcache = self.b.ins().iconst(I8, info.tmcache as i64);
        let lsizenode = self.b.ins().iconst(I8, info.lsizenode as i64);
        let nodemask8 = self.b.ins().iconst(I8, info.nodemask8 as i64);
        let inline_cls = self
            .b
            .ins()
            .iconst(I8, (total / crate::gc::POOL_GRANULE) as i64);
        let has_mm = self.b.ins().iconst(I8, info.has_mm_key as i64);
        for (value, off) in [
            (null, offset_of!(Table, metatable)),
            (null, offset_of!(Table, array)),
            (nodes, offset_of!(Table, node)),
            (zero32, offset_of!(Table, sizearray)),
            (lastfree, offset_of!(Table, lastfree)),
            (tmcache, offset_of!(Table, tmcache)),
            (lsizenode, offset_of!(Table, lsizenode)),
            (zero8, offset_of!(Table, readonly)),
            (zero8, offset_of!(Table, safeenv)),
            (nodemask8, offset_of!(Table, nodemask8)),
            (inline_cls, offset_of!(Table, inline_class)),
            (has_mm, offset_of!(Table, has_mm_key)),
        ] {
            self.b.ins().store(heap, value, object, off as i32);
        }
        let src = self.iconst(info.node as usize as i64);
        let chunks = size * 2;
        if chunks <= 16 {
            for i in 0..chunks {
                let off = (i * 16) as i32;
                let v = self.b.ins().load(I64X2, self.meta, src, off);
                self.b
                    .ins()
                    .store(heap, v, object, Table::INLINE_OFFSET as i32 + off);
            }
        } else {
            let bytes = (chunks * 16) as i64;
            let loop_bb = self.b.create_block();
            let done_bb = self.b.create_block();
            self.b.append_block_param(loop_bb, I64);
            let zero = self.iconst(0);
            self.b.ins().jump(loop_bb, &[BlockArg::Value(zero)]);
            self.b.switch_to_block(loop_bb);
            let off = self.b.block_params(loop_bb)[0];
            let s = self.b.ins().iadd(src, off);
            let d = self.b.ins().iadd(nodes, off);
            let v0 = self.b.ins().load(I64X2, self.meta, s, 0);
            let v1 = self.b.ins().load(I64X2, self.meta, s, 16);
            self.b.ins().store(heap, v0, d, 0);
            self.b.ins().store(heap, v1, d, 16);
            let next_off = self.b.ins().iadd_imm_s(off, 32);
            let more = self
                .b
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThan, next_off, bytes);
            self.b
                .ins()
                .brif(more, loop_bb, &[BlockArg::Value(next_off)], done_bb, &[]);
            self.b.seal_block(loop_bb);
            self.b.seal_block(done_bb);
            self.b.switch_to_block(done_bb);
        }
        self.jump_merge(&merge, &[object]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helpers::duptable, pc);
        self.check(code);
        self.reload_base();
        let base = self.base();
        let made = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_PAYLOAD);
        self.reload_into_merge(&merge, &[made]);
        let results = self.enter_merge(merge, pc);
        self.write(a, Payload::I(results[0]), Meta::Tag(T_TABLE));
    }

    fn newclosure(&mut self, pc: usize, a: u32, child: usize) {
        let (proto, nups, stacksize) = self.src.children[child];
        let size = Closure::size(nups as usize, false);
        let by_ref = (0..nups as usize).any(|i| insn_a(self.code[pc + 1 + i]) == LCT_REF);
        if by_ref || size > crate::gc::POOL_LIMIT {
            self.helper_op(helpers::newclosure, pc);
            return;
        }
        let captures: Vec<Option<(Payload, Meta)>> = (0..nups as usize)
            .map(|i| {
                let capture = self.code[pc + 1 + i];
                (insn_a(capture) == LCT_VAL && insn_b(capture) != a)
                    .then(|| self.read(insn_b(capture)))
            })
            .collect();
        let slow = self.b.create_block();
        let merge = self.merge_block(1, pc);
        let object = self.alloc_object(size, T_FUNCTION, slow);
        let heap = flags();
        let zero = self.b.ins().iconst(I8, 0);
        self.b
            .ins()
            .store(heap, zero, object, offset_of!(Closure, is_c) as i32);
        let count = self.b.ins().iconst(I8, nups as i64);
        self.b
            .ins()
            .store(heap, count, object, offset_of!(Closure, nupvalues) as i32);
        let frame = self.b.ins().iconst(I8, stacksize as i64);
        self.b
            .ins()
            .store(heap, frame, object, offset_of!(Closure, stacksize) as i32);
        self.b
            .ins()
            .store(heap, zero, object, offset_of!(Closure, preload) as i32);
        let env = self
            .b
            .ins()
            .load(I64, self.meta, self.cl, offset_of!(Closure, env) as i32);
        self.b
            .ins()
            .store(heap, env, object, offset_of!(Closure, env) as i32);
        let function = self.iconst(proto as i64);
        self.b
            .ins()
            .store(heap, function, object, offset_of!(Closure, p) as i32);
        let upvalues = size_of::<Closure>() as i32;
        for (i, capture) in captures.iter().enumerate() {
            let off = upvalues + i as i32 * VSIZE;
            match *capture {
                Some((payload, meta)) => self.store_value(payload, meta, object, off, heap),
                None if insn_a(self.code[pc + 1 + i]) == LCT_VAL => {
                    self.store_value(Payload::I(object), Meta::Tag(T_FUNCTION), object, off, heap);
                }
                None => {
                    let index = insn_b(self.code[pc + 1 + i]);
                    let at = upvalues + index as i32 * VSIZE;
                    let payload = self.b.ins().load(I64, self.meta, self.cl, at + V_PAYLOAD);
                    let whole = self.b.ins().load(I64, self.meta, self.cl, at + V_META);
                    self.b.ins().store(heap, payload, object, off + V_PAYLOAD);
                    self.b.ins().store(heap, whole, object, off + V_META);
                }
            }
        }
        self.jump_merge(&merge, &[object]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helpers::newclosure, pc);
        self.check(code);
        self.reload_base();
        let base = self.base();
        let made = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_PAYLOAD);
        self.reload_into_merge(&merge, &[made]);
        let results = self.enter_merge(merge, pc);
        self.write(a, Payload::I(results[0]), Meta::Tag(T_FUNCTION));
    }

    fn setlist(&mut self, pc: usize, a: u32, b: u32, c: u32, aux: u32) {
        if c == 0 || self.site(pc) != SITE_NUMBERS {
            self.helper_op(helpers::setlist, pc);
            return;
        }
        let count = c - 1;
        let h = self.table(a, pc);
        let values: Vec<_> = (0..count).map(|i| self.read(b + i)).collect();
        let size = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
        let last = aux as i64 + count as i64 - 1;
        let room = self
            .b
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, size, last);
        self.guard(room, pc);
        let array = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
        let data = self.data;
        for (i, &(payload, meta)) in values.iter().enumerate() {
            let off = (aux as i32 + i as i32 - 1) * VSIZE;
            self.store_value(payload, meta, array, off, data);
        }
        let marked = self
            .b
            .ins()
            .load(I8, self.meta, h, offset_of!(GcHeader, marked) as i32);
        let age = self
            .b
            .ins()
            .band_imm_s(marked, (OLD_BIT | TOUCHED_BIT) as i64);
        let old = self.b.ins().icmp_imm_s(IntCC::Equal, age, OLD_BIT as i64);
        let (cold, cont) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(old, cold, &[], cont, &[]);
        self.b.seal_block(cold);
        self.b.set_cold_block(cold);
        self.b.switch_to_block(cold);
        let callee = self.iconst(helpers::remember as *const () as usize as i64);
        let nothing = self.iconst(0);
        self.b
            .ins()
            .call_indirect(self.sigs.barrier, callee, &[self.l, h, nothing]);
        self.leave_at(pc + 2);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
    }

    fn prepvarargs(&mut self, pc: usize, numparams: u32) {
        self.flush(pc);
        let frame = self.frames;
        let (slow, cont) = (self.b.create_block(), self.b.create_block());
        let fixed = self.base();
        let new_base = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, top) as i32);
        let new_top = self
            .b
            .ins()
            .iadd_imm_s(new_base, self.src.maxstacksize as i64 * VSIZE as i64);
        let needed = self
            .b
            .ins()
            .iadd_imm_s(new_top, numparams as i64 * VSIZE as i64);
        let stack_last =
            self.b
                .ins()
                .load(I64, frame, self.l, offset_of!(State, stack_last) as i32);
        let fits = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThan, needed, stack_last);
        self.or_slow(fits, slow);
        let stack = self.stack;
        for i in 0..numparams as i32 {
            let payload = self.b.ins().load(I64, stack, fixed, i * VSIZE + V_PAYLOAD);
            let whole = self.b.ins().load(I64, stack, fixed, i * VSIZE + V_META);
            self.b
                .ins()
                .store(stack, payload, new_base, i * VSIZE + V_PAYLOAD);
            self.b
                .ins()
                .store(stack, whole, new_base, i * VSIZE + V_META);
            self.store_meta(Meta::Tag(T_NIL), fixed, i * VSIZE, stack);
        }
        let ci = self
            .b
            .ins()
            .load(I64, frame, self.l, offset_of!(State, ci) as i32);
        self.b
            .ins()
            .store(frame, new_base, ci, offset_of!(CallInfo, base) as i32);
        self.b
            .ins()
            .store(frame, new_top, ci, offset_of!(CallInfo, top) as i32);
        self.b
            .ins()
            .store(frame, new_base, self.l, offset_of!(State, base) as i32);
        self.b
            .ins()
            .store(frame, new_top, self.l, offset_of!(State, top) as i32);
        self.b.def_var(self.base_var, new_base);
        self.b.ins().jump(cont, &[]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        let code = self.call_helper(helpers::prepvarargs, pc);
        self.check(code);
        self.reload_base();
        self.b.ins().jump(cont, &[]);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
        self.forget_all();
    }

    fn ret(&mut self, pc: usize, a: u32, b: u32) {
        let slow = self.b.create_block();
        if b == 0 || b <= 4 {
            let frame = self.frames;
            let (count, values) = if b == 0 {
                let base = self.base();
                let from = self.b.ins().iadd_imm_s(base, Self::off(a) as i64);
                let top = self
                    .b
                    .ins()
                    .load(I64, frame, self.l, offset_of!(State, top) as i32);
                let bytes = self.b.ins().isub(top, from);
                let one = self.b.ins().icmp_imm_s(IntCC::Equal, bytes, VSIZE as i64);
                self.or_slow(one, slow);
                let payload = self.b.ins().load(I64, self.stack, from, V_PAYLOAD);
                let whole = self.b.ins().load(I64, self.stack, from, V_META);
                (1, vec![(Payload::I(payload), Meta::Whole(whole))])
            } else {
                let count = b as i64 - 1;
                let values: Vec<_> = (0..count as u32).map(|i| self.read(a + i)).collect();
                (count, values)
            };
            let ci = self
                .b
                .ins()
                .load(I64, frame, self.l, offset_of!(State, ci) as i32);
            let res = self
                .b
                .ins()
                .load(I64, frame, ci, offset_of!(CallInfo, func) as i32);
            let cip = self.b.ins().iadd_imm_s(ci, -(size_of::<CallInfo>() as i64));
            let caller_top = self
                .b
                .ins()
                .load(I64, frame, cip, offset_of!(CallInfo, top) as i32);
            const {
                assert!(offset_of!(CallInfo, flags) == offset_of!(CallInfo, nresults) + 4);
            }
            let nf = self
                .b
                .ins()
                .load(I64, frame, ci, offset_of!(CallInfo, nresults) as i32);
            let fast_exact = self
                .b
                .ins()
                .icmp_imm_s(IntCC::Equal, nf, (count as u32) as i64);
            let fast_ret = self.b.create_block();
            let general = self.b.create_block();
            self.b.set_cold_block(general);
            self.b.ins().brif(fast_exact, fast_ret, &[], general, &[]);
            self.b.seal_block(fast_ret);
            self.b.seal_block(general);
            self.b.switch_to_block(fast_ret);
            let stack = self.stack;
            for (i, &(payload, meta)) in values.iter().enumerate() {
                self.store_value(payload, meta, res, i as i32 * VSIZE, stack);
            }
            let caller_base = self
                .b
                .ins()
                .load(I64, frame, cip, offset_of!(CallInfo, base) as i32);
            self.b
                .ins()
                .store(frame, cip, self.l, offset_of!(State, ci) as i32);
            self.b
                .ins()
                .store(frame, caller_base, self.l, offset_of!(State, base) as i32);
            self.b
                .ins()
                .store(frame, caller_top, self.l, offset_of!(State, top) as i32);
            let exit_ret = self.b.ins().iconst(I32, helpers::EXIT_RETURN as i64);
            self.b
                .ins()
                .jump(self.ret_block, &[BlockArg::Value(exit_ret)]);

            self.b.switch_to_block(general);
            let ci_flags = self.b.ins().ushr_imm_s(nf, 32);
            let ci_flags = self.b.ins().ireduce(I32, ci_flags);
            let other = self.b.ins().band_imm_s(ci_flags, !(CALLINFO_RETURN as i64));
            let plain = self.b.ins().icmp_imm_s(IntCC::Equal, other, 0);
            self.or_slow(plain, slow);
            let wanted = self.b.ins().ireduce(I32, nf);
            let (pop, copy) = (self.b.create_block(), self.b.create_block());
            self.b.append_block_param(pop, I64);
            self.b.append_block_param(copy, I64);
            let exact = self.b.ins().icmp_imm_s(IntCC::Equal, wanted, count);
            let other = self.b.create_block();
            self.b
                .ins()
                .brif(exact, copy, &[BlockArg::Value(caller_top)], other, &[]);
            self.b.seal_block(other);
            self.b.switch_to_block(other);
            let after = self.b.ins().iadd_imm_s(res, count * VSIZE as i64);
            let all = self
                .b
                .ins()
                .icmp_imm_s(IntCC::Equal, wanted, LUA_MULTRET as i64);
            let none = self.b.create_block();
            self.b
                .ins()
                .brif(all, copy, &[BlockArg::Value(after)], none, &[]);
            self.b.seal_block(copy);
            self.b.seal_block(none);
            self.b.switch_to_block(none);
            let ignored = self.b.ins().icmp_imm_s(IntCC::Equal, wanted, 0);
            let keep_top = self.b.create_block();
            self.b.ins().brif(ignored, keep_top, &[], slow, &[]);
            self.b.seal_block(keep_top);
            self.b.switch_to_block(keep_top);
            self.b.ins().jump(pop, &[BlockArg::Value(caller_top)]);
            self.b.switch_to_block(copy);
            let top = self.b.block_params(copy)[0];
            let stack = self.stack;
            for (i, &(payload, meta)) in values.iter().enumerate() {
                self.store_value(payload, meta, res, i as i32 * VSIZE, stack);
            }
            self.b.ins().jump(pop, &[BlockArg::Value(top)]);
            self.b.seal_block(pop);
            self.b.switch_to_block(pop);
            let top = self.b.block_params(pop)[0];
            let caller_base = self
                .b
                .ins()
                .load(I64, frame, cip, offset_of!(CallInfo, base) as i32);
            self.b
                .ins()
                .store(frame, cip, self.l, offset_of!(State, ci) as i32);
            self.b
                .ins()
                .store(frame, caller_base, self.l, offset_of!(State, base) as i32);
            self.b
                .ins()
                .store(frame, top, self.l, offset_of!(State, top) as i32);
            let code = self.b.ins().iconst(I32, helpers::EXIT_RETURN as i64);
            let done = self.b.ins().iconst(I32, helpers::EXIT_DONE as i64);
            let code = self.b.ins().select(ci_flags, done, code);
            self.b.ins().jump(self.ret_block, &[BlockArg::Value(code)]);
        } else {
            self.b.ins().jump(slow, &[]);
        }
        self.b.seal_block(slow);
        self.b.switch_to_block(slow);
        self.flush(pc);
        let code = self.call_helper(helpers::ret, pc);
        self.exit_with(code);
    }

    fn after_alternate(&mut self, code: V, pc: usize, on_continue: usize, on_alternate: usize) {
        self.reload_base();
        self.forget_all();
        let (cont, alt) = (self.block(on_continue), self.block(on_alternate));
        let more = self.b.create_block();
        let go_on = self.b.create_block();
        self.b.ins().brif(code, more, &[], go_on, &[]);
        self.b.seal_block(go_on);
        self.b.seal_block(more);
        self.b.switch_to_block(go_on);
        let args = self.edge_args(on_continue);
        self.b.ins().jump(cont, &args);
        self.b.switch_to_block(more);
        let is_alt = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, code, helpers::ALTERNATE as i64);
        let exit = self.b.create_block();
        let go_alt = self.b.create_block();
        self.b.ins().brif(is_alt, go_alt, &[], exit, &[]);
        self.b.seal_block(go_alt);
        self.b.switch_to_block(go_alt);
        let args = self.edge_args(on_alternate);
        self.b.ins().jump(alt, &args);
        self.b.seal_block(exit);
        self.b.switch_to_block(exit);
        self.exit_with(code);
        let _ = pc;
    }

    fn builtin(
        &mut self,
        pc: usize,
        op: u8,
        bfid: usize,
        arg: u32,
        aux: u32,
        after: usize,
        fallback: usize,
    ) {
        let call = self.code[pc + insn_c(self.code[pc]) as usize + 1];
        let mut args = Bits::NONE;
        match op {
            LOP_FASTCALL if insn_b(call) == 0 => args = Bits::ALL,
            LOP_FASTCALL => args.add_range(insn_a(call) + 1, insn_b(call) - 1),
            _ => {
                args.add(arg);
                if op == LOP_FASTCALL2 {
                    args.add(aux);
                } else if op == LOP_FASTCALL3 {
                    args.add(aux & 0xff);
                    args.add((aux >> 8) & 0xff);
                }
            }
        }
        if self.site(pc) == SITE_NUMBERS && packed_char_count(op, bfid, call).is_some() {
            args = Bits::NONE;
        }
        let live = self.analysis.live[pc];
        let base = self.base();
        for r in 0..self.src.maxstacksize as u32 {
            let reg = self.regs[r as usize];
            if !live.has(r) {
                self.drop_register(r, reg, base);
                self.regs[r as usize] = EMPTY;
            } else if !args.has(r) && reg.meta == Meta::Tag(T_NUMBER) {
            } else {
                self.write_back(r, reg, base);
                let reg = &mut self.regs[r as usize];
                reg.payload_dirty = false;
                reg.whole_dirty = false;
                reg.mem_tag = match reg.meta {
                    Meta::Tag(tag) => Some(tag),
                    _ => None,
                };
            }
        }
        let code = self.fastcall(pc, op, bfid, arg, aux);
        self.reload_base();
        let cached = self.regs.clone();
        let (done, other) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(code, other, &[], done, &[]);
        self.b.seal_block(done);
        self.b.seal_block(other);
        self.b.switch_to_block(done);
        for r in insn_a(call)..self.src.maxstacksize as u32 {
            self.regs[r as usize] = EMPTY;
        }
        self.jump(pc, after);
        self.b.switch_to_block(other);
        self.regs = cached;
        let is_fallback = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, code, helpers::ALTERNATE as i64);
        let run_fallback = self.b.create_block();
        let failed = self.b.create_block();
        self.b.set_cold_block(failed);
        self.b
            .ins()
            .brif(is_fallback, run_fallback, &[], failed, &[]);
        self.b.seal_block(run_fallback);
        self.b.seal_block(failed);
        self.b.switch_to_block(failed);
        self.exit_with(code);
        self.b.switch_to_block(run_fallback);
        self.jump(pc, fallback);
    }

    fn fastcall(&mut self, pc: usize, op: u8, bfid: usize, arg: u32, aux: u32) -> V {
        let call = self.code[pc + insn_c(self.code[pc]) as usize + 1];
        let Some(direct) =
            crate::builtins::DIRECT[bfid].filter(|_| op != LOP_FASTCALL || insn_b(call) != 0)
        else {
            return self.call_helper(helpers::fastcall, pc);
        };
        let base = self.base();
        let (first, second, count) = match op {
            LOP_FASTCALL => (insn_a(call) + 1, Some(insn_a(call) + 2), insn_b(call) - 1),
            LOP_FASTCALL1 => (arg, None, 1),
            LOP_FASTCALL2 => (arg, Some(aux), 2),
            LOP_FASTCALL3 => (arg, None, 3),
            _ => (arg, None, 2),
        };
        let char_count =
            packed_char_count(op, bfid, call).filter(|_| self.site(pc) == SITE_NUMBERS);
        let res = self
            .b
            .ins()
            .iadd_imm_s(base, Self::off(insn_a(call)) as i64);
        let arg0 = self.b.ins().iadd_imm_s(base, Self::off(first) as i64);
        let args = match (op, second) {
            (LOP_FASTCALL2K, _) => self.iconst(unsafe { self.src.k_at.add(aux as usize) } as i64),
            (LOP_FASTCALL3, _) if char_count.is_none() => {
                let top =
                    self.b
                        .ins()
                        .load(I64, self.frames, self.l, offset_of!(State, top) as i32);
                let stack = self.stack;
                for (i, r) in [aux & 0xff, (aux >> 8) & 0xff].into_iter().enumerate() {
                    let (payload, meta) = self.read(r);
                    self.store_value(payload, meta, top, i as i32 * VSIZE, stack);
                }
                top
            }
            (_, Some(r)) => self.b.ins().iadd_imm_s(base, Self::off(r) as i64),
            _ => self.iconst(0),
        };
        self.set_savedpc(pc + op_length(op));
        let append = bfid == LBF_TABLE_INSERT as usize && op == LOP_FASTCALL2 && insn_c(call) == 1;
        if append {
            self.read(arg);
            self.read(aux);
        }
        let unguarded_regs = char_count.map(|_| self.regs.clone());
        let safe = {
            let env = self
                .b
                .ins()
                .load(I64, self.meta, self.cl, offset_of!(Closure, env) as i32);
            self.b
                .ins()
                .load(I8, self.meta, env, offset_of!(Table, safeenv) as i32)
        };
        let done = self.b.create_block();
        self.b.append_block_param(done, I32);
        let run = self.b.create_block();
        let alternate = self.b.ins().iconst(I32, helpers::ALTERNATE as i64);
        self.b
            .ins()
            .brif(safe, run, &[], done, &[BlockArg::Value(alternate)]);
        self.b.seal_block(run);
        self.b.switch_to_block(run);
        if append {
            self.append_in_line(arg, aux, done);
        }
        let nresults = insn_c(call) as i64 - 1;
        let result = if let Some(count) = char_count {
            let mut packed = self.iconst(0);
            for i in 0..count {
                let byte = if op == LOP_FASTCALL2K && i == 1 {
                    let v = unsafe { *self.k.add(aux as usize) };
                    if v.tt == T_NUMBER && (0..=255).contains(&(v.n() as i32)) {
                        self.iconst(v.n() as i32 as i64)
                    } else {
                        let never = self.b.ins().iconst(I8, 0);
                        self.guard(never, pc);
                        self.iconst(0)
                    }
                } else {
                    let r = match (op, i) {
                        (LOP_FASTCALL, _) => first + i,
                        (_, 0) => arg,
                        (LOP_FASTCALL3, 1) => aux & 0xff,
                        (LOP_FASTCALL3, _) => (aux >> 8) & 0xff,
                        _ => aux,
                    };
                    self.expect_tag(r, T_NUMBER, pc);
                    let byte = match self.reg(r).payload {
                        Payload::U(v) => self.b.ins().uextend(I64, v),
                        Payload::Int(v, _) => v,
                        _ => {
                            let n = self.number(r, pc);
                            let v = self.to_i32(n);
                            self.b.ins().uextend(I64, v)
                        }
                    };
                    let valid = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, byte, 256);
                    self.guard(valid, pc);
                    byte
                };
                let shifted = self.b.ins().ishl_imm_s(byte, (i * 8) as i64);
                packed = self.b.ins().bor(packed, shifted);
            }
            let callee = self.iconst(helpers::string_char as *const () as usize as i64);
            let len = self.b.ins().iconst(I32, count as i64);
            self.b
                .ins()
                .call_indirect(self.sigs.string_char, callee, &[self.l, res, packed, len])
        } else {
            let callee = self.iconst(direct as usize as i64);
            let wanted = self.b.ins().iconst(I32, nresults);
            let nparams = self.b.ins().iconst(I32, count as i64);
            self.b.ins().call_indirect(
                self.sigs.builtin,
                callee,
                &[self.l, res, arg0, wanted, args, nparams],
            )
        };
        let n = self.b.inst_results(result)[0];
        let (ran, other) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(other);
        let failed = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, n, 0);
        self.b.ins().brif(failed, other, &[], ran, &[]);
        self.b.seal_block(ran);
        self.b.seal_block(other);
        self.b.switch_to_block(other);
        let fallback = self.b.ins().icmp_imm_s(IntCC::Equal, n, -1);
        let alternate = self.b.ins().iconst(I32, helpers::ALTERNATE as i64);
        let status = self.b.ins().band_imm_s(n, 0xff);
        let error = self.b.ins().bor_imm_s(status, helpers::EXIT_ERROR as i64);
        let code = self.b.ins().select(fallback, alternate, error);
        self.b.ins().jump(done, &[BlockArg::Value(code)]);
        self.b.switch_to_block(ran);
        if nresults == LUA_MULTRET as i64 {
            let count = self.b.ins().uextend(I64, n);
            let bytes = self
                .b
                .ins()
                .ishl_imm_s(count, VSIZE.trailing_zeros() as i64);
            let top = self.b.ins().iadd(res, bytes);
            self.b
                .ins()
                .store(self.frames, top, self.l, offset_of!(State, top) as i32);
        }
        // compiled code can only allocate through a call: this is where it collects
        let gc_at = unsafe { std::ptr::addr_of_mut!((*self.g).gc) };
        let total_at = self.iconst(unsafe { std::ptr::addr_of_mut!((*gc_at).totalbytes) } as i64);
        let threshold_at =
            self.iconst(unsafe { std::ptr::addr_of_mut!((*gc_at).threshold) } as i64);
        let total = self.b.ins().load(I64, flags(), total_at, 0);
        let threshold = self.b.ins().load(I64, flags(), threshold_at, 0);
        let due = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, total, threshold);
        let (collect, finished) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(collect);
        self.b.ins().brif(due, collect, &[], finished, &[]);
        self.b.seal_block(collect);
        self.b.switch_to_block(collect);
        let callee = self.iconst(helpers::collect as *const () as usize as i64);
        let zero = self.b.ins().iconst(I32, 0);
        let call_gc = self
            .b
            .ins()
            .call_indirect(self.sigs.helper, callee, &[self.l, zero]);
        let code = self.b.inst_results(call_gc)[0];
        self.b.ins().jump(done, &[BlockArg::Value(code)]);
        self.b.seal_block(finished);
        self.b.switch_to_block(finished);
        let code = self.b.ins().iconst(I32, helpers::CONTINUE as i64);
        self.b.ins().jump(done, &[BlockArg::Value(code)]);
        self.b.seal_block(done);
        self.b.switch_to_block(done);
        if let Some(regs) = unguarded_regs {
            self.regs = regs;
        }
        self.b.block_params(done)[0]
    }

    fn append_in_line(&mut self, t: u32, v: u32, done: Block) {
        let (table, table_meta) = self.read(t);
        let (value, value_meta) = self.read(v);
        let general = self.b.create_block();
        self.b.set_cold_block(general);
        if table_meta != Meta::Tag(T_TABLE) {
            let tag = self.tag_of(table_meta);
            let ok = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_TABLE as i64);
            self.or_slow(ok, general);
        }
        let h = self.payload_i(table);
        let writable = self.writable(h);
        self.or_slow(writable, general);
        let hint = self
            .b
            .ins()
            .load(I32, self.bounds, h, offset_of!(Table, lastfree) as i32);
        let known = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, hint, 0);
        self.or_slow(known, general);
        let end = self.b.ins().ineg(hint);
        let size = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
        let after = self.b.ins().iadd_imm_s(end, 1);
        let room = self.b.ins().icmp(IntCC::SignedLessThan, after, size);
        self.or_slow(room, general);
        let array = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
        let wide_end = self.b.ins().sextend(I64, end);
        let offset = self
            .b
            .ins()
            .ishl_imm_s(wide_end, VSIZE.trailing_zeros() as i64);
        let slot = self.b.ins().iadd(array, offset);
        let data = self.data;
        let wide_size = self.b.ins().uextend(I64, size);
        let bytes = self
            .b
            .ins()
            .ishl_imm_s(wide_size, VSIZE.trailing_zeros() as i64);
        let last = self.b.ins().iadd(array, bytes);
        let before = self.b.ins().load(I32, data, slot, V_TAG - VSIZE);
        let full = self
            .b
            .ins()
            .icmp_imm_s(IntCC::NotEqual, before, T_NIL as i64);
        self.or_slow(full, general);
        for (from, off) in [(slot, V_TAG), (slot, V_TAG + VSIZE), (last, V_TAG - VSIZE)] {
            let tag = self.b.ins().load(I32, data, from, off);
            let empty = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_NIL as i64);
            self.or_slow(empty, general);
        }
        self.store_value(value, value_meta, slot, 0, data);
        self.barrier(h, slot, value, value_meta);
        let moved = self.b.ins().ineg(after);
        self.b
            .ins()
            .store(self.bounds, moved, h, offset_of!(Table, lastfree) as i32);
        let code = self.b.ins().iconst(I32, helpers::CONTINUE as i64);
        self.b.ins().jump(done, &[BlockArg::Value(code)]);
        self.b.seal_block(general);
        self.b.switch_to_block(general);
    }

    fn compare_any(
        &mut self,
        pc: usize,
        a: u32,
        b: u32,
        or_equal: bool,
        when_true: usize,
        when_false: usize,
    ) {
        let (pa, ma) = self.read(a);
        let (pb, mb) = self.read(b);
        let (ta, tb) = (self.tag_of(ma), self.tag_of(mb));
        let slow = self.b.create_block();
        let merge = self.merge_block(1, pc);
        let is_number = self.b.ins().icmp_imm_s(IntCC::Equal, ta, T_NUMBER as i64);
        let (numbers, other) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(is_number, numbers, &[], other, &[]);
        self.b.seal_block(numbers);
        self.b.seal_block(other);
        self.b.switch_to_block(numbers);
        let both = self.b.ins().icmp_imm_s(IntCC::Equal, tb, T_NUMBER as i64);
        self.or_slow(both, slow);
        let (x, y) = (self.payload_f(pa), self.payload_f(pb));
        let cc = if or_equal {
            FloatCC::LessThanOrEqual
        } else {
            FloatCC::LessThan
        };
        let less = self.b.ins().fcmp(cc, x, y);
        let less = self.b.ins().uextend(I64, less);
        self.jump_merge(&merge, &[less]);
        self.b.switch_to_block(other);
        let is_string = self.b.ins().icmp_imm_s(IntCC::Equal, ta, T_STRING as i64);
        self.or_slow(is_string, slow);
        let both = self.b.ins().icmp_imm_s(IntCC::Equal, tb, T_STRING as i64);
        self.or_slow(both, slow);
        let (x, y) = (self.payload_i(pa), self.payload_i(pb));
        let callee = self.iconst(helpers::string_less as *const () as usize as i64);
        let flag = self.iconst(or_equal as i64);
        let call = self
            .b
            .ins()
            .call_indirect(self.sigs.table_find, callee, &[x, y, flag]);
        let less = self.b.inst_results(call)[0];
        self.jump_merge(&merge, &[less]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helpers::compare, pc);
        let finished = self
            .b
            .ins()
            .icmp_imm_s(IntCC::UnsignedLessThanOrEqual, code, 0);
        let alternate = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, code, helpers::ALTERNATE as i64);
        let answered = self.b.ins().bor(finished, alternate);
        let (go_on, leave) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(go_on);
        self.b.set_cold_block(leave);
        self.b.ins().brif(answered, go_on, &[], leave, &[]);
        self.b.seal_block(leave);
        self.b.switch_to_block(leave);
        self.exit_with(code);
        self.b.seal_block(go_on);
        self.b.switch_to_block(go_on);
        self.reload_base();
        let less = self.b.ins().uextend(I64, finished);
        self.reload_into_merge(&merge, &[less]);
        let results = self.enter_merge(merge, pc);
        let cond = self.b.ins().icmp_imm_s(IntCC::NotEqual, results[0], 0);
        self.branch(cond, pc, when_true, when_false);
    }

    fn branch_truthy(&mut self, pc: usize, r: u32, when_true: usize, when_false: usize) {
        let (payload, meta) = self.read(r);
        let tag = self.tag_of(meta);
        let v = self.payload_i(payload);
        let low = self.b.ins().ireduce(I32, v);
        self.prepare_branch(pc, &[when_true, when_false]);
        let (truthy, falsy) = (self.b.create_block(), self.b.create_block());
        let (maybe, boolean) = (self.b.create_block(), self.b.create_block());
        let settled = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedGreaterThan, tag, T_BOOLEAN as i64);
        self.b.ins().brif(settled, truthy, &[], maybe, &[]);
        self.b.seal_block(maybe);
        self.b.switch_to_block(maybe);
        let is_bool = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_BOOLEAN as i64);
        self.b.ins().brif(is_bool, boolean, &[], falsy, &[]);
        self.b.seal_block(boolean);
        self.b.switch_to_block(boolean);
        self.b.ins().brif(low, truthy, &[], falsy, &[]);
        for (block, to) in [(truthy, when_true), (falsy, when_false)] {
            self.b.seal_block(block);
            self.b.switch_to_block(block);
            let args = self.edge_args(to);
            let target = self.block(to);
            self.b.ins().jump(target, &args);
        }
    }

    fn branch_flag(&mut self, hit: V, aux: u32, pc: usize, target: usize, next: usize) {
        let (when_hit, when_miss) = if aux >> 31 != 0 {
            (next, target)
        } else {
            (target, next)
        };
        self.branch(hit, pc, when_hit, when_miss);
    }

    #[allow(clippy::too_many_arguments)]
    fn branch_tagged(
        &mut self,
        tag: V,
        wanted: Tag,
        same: V,
        aux: u32,
        pc: usize,
        target: usize,
        next: usize,
    ) {
        let (when_hit, when_miss) = if aux >> 31 != 0 {
            (next, target)
        } else {
            (target, next)
        };
        self.prepare_branch(pc, &[when_hit, when_miss]);
        let (hit, miss, compare) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        let is_tag = self.b.ins().icmp_imm_s(IntCC::Equal, tag, wanted as i64);
        self.b.ins().brif(is_tag, compare, &[], miss, &[]);
        self.b.seal_block(compare);
        self.b.switch_to_block(compare);
        self.b.ins().brif(same, hit, &[], miss, &[]);
        for (block, to) in [(hit, when_hit), (miss, when_miss)] {
            self.b.seal_block(block);
            self.b.switch_to_block(block);
            let args = self.edge_args(to);
            let target = self.block(to);
            self.b.ins().jump(target, &args);
        }
    }

    fn arith(&mut self, op: u8, x: V, y: V) -> V {
        match op {
            LOP_ADD | LOP_ADDK => self.b.ins().fadd(x, y),
            LOP_SUB | LOP_SUBK => self.b.ins().fsub(x, y),
            LOP_MUL | LOP_MULK => self.b.ins().fmul(x, y),
            LOP_DIV | LOP_DIVK => self.b.ins().fdiv(x, y),
            LOP_IDIV | LOP_IDIVK => {
                let q = self.b.ins().fdiv(x, y);
                self.b.ins().floor(q)
            }
            LOP_MOD | LOP_MODK => {
                let q = self.b.ins().fdiv(x, y);
                let f = self.b.ins().floor(q);
                let m = self.b.ins().fmul(f, y);
                self.b.ins().fsub(x, m)
            }
            _ => {
                let callee = self.iconst(helpers::pow as *const () as usize as i64);
                let call = self.b.ins().call_indirect(self.sigs.pow, callee, &[x, y]);
                self.b.inst_results(call)[0]
            }
        }
    }

    fn loop_test(&mut self, limit: V, step: V, idx: V) -> V {
        let zero = self.b.ins().f64const(0.0);
        let positive = self.b.ins().fcmp(FloatCC::GreaterThan, step, zero);
        let up = self.b.ins().fcmp(FloatCC::LessThanOrEqual, idx, limit);
        let down = self.b.ins().fcmp(FloatCC::LessThanOrEqual, limit, idx);
        self.b.ins().select(positive, up, down)
    }

    fn is_false(&mut self, r: u32) -> V {
        let (payload, meta) = self.read(r);
        match meta {
            Meta::Tag(T_NIL) => self.b.ins().iconst(I8, 1),
            Meta::Tag(T_BOOLEAN) => {
                let v = self.payload_i(payload);
                let low = self.b.ins().ireduce(I32, v);
                self.b.ins().icmp_imm_s(IntCC::Equal, low, 0)
            }
            Meta::Tag(_) => self.b.ins().iconst(I8, 0),
            _ => {
                let tag = self.tag_of(meta);
                let is_nil = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_NIL as i64);
                let is_bool = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_BOOLEAN as i64);
                let v = self.payload_i(payload);
                let low = self.b.ins().ireduce(I32, v);
                let zero = self.b.ins().icmp_imm_s(IntCC::Equal, low, 0);
                let bool_false = self.b.ins().band(is_bool, zero);
                self.b.ins().bor(is_nil, bool_false)
            }
        }
    }

    fn jumpifeq(&mut self, pc: usize, a: u32, b: u32, when_eq: usize, when_ne: usize) {
        let (pa, ma) = self.read(a);
        let (pb, mb) = self.read(b);
        if ma == Meta::Tag(T_NUMBER) && mb == Meta::Tag(T_NUMBER) {
            let (x, y) = (self.payload_f(pa), self.payload_f(pb));
            let eq = self.b.ins().fcmp(FloatCC::Equal, x, y);
            self.branch(eq, pc, when_eq, when_ne);
            return;
        }
        let (ta, tb) = (self.tag_of(ma), self.tag_of(mb));
        let (xi, yi) = (self.payload_i(pa), self.payload_i(pb));
        self.forget_dirty_tags();
        self.prepare_branch(pc, &[when_eq, when_ne]);
        let (eq_block, ne_block) = (self.b.create_block(), self.b.create_block());
        let same_tag = self.b.create_block();
        let same = self.b.ins().icmp(IntCC::Equal, ta, tb);
        self.b.ins().brif(same, same_tag, &[], ne_block, &[]);
        self.b.seal_block(same_tag);
        self.b.switch_to_block(same_tag);
        let not_number = self.b.create_block();
        let number = self.b.create_block();
        let is_number = self.b.ins().icmp_imm_s(IntCC::Equal, ta, T_NUMBER as i64);
        self.b.ins().brif(is_number, number, &[], not_number, &[]);
        self.b.seal_block(number);
        self.b.seal_block(not_number);
        self.b.switch_to_block(number);
        let x = self.b.ins().bitcast(F64, MemFlagsData::new(), xi);
        let y = self.b.ins().bitcast(F64, MemFlagsData::new(), yi);
        let eq = self.b.ins().fcmp(FloatCC::Equal, x, y);
        self.b.ins().brif(eq, eq_block, &[], ne_block, &[]);
        self.b.switch_to_block(not_number);
        let is_nil = self.b.ins().icmp_imm_s(IntCC::Equal, ta, T_NIL as i64);
        let by_value = self.b.create_block();
        self.b.ins().brif(is_nil, eq_block, &[], by_value, &[]);
        self.b.seal_block(by_value);
        self.b.switch_to_block(by_value);
        let is_vec = self.b.ins().icmp_imm_s(IntCC::Equal, ta, T_VECTOR as i64);
        let is_lud = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, ta, T_LIGHTUSERDATA as i64);
        let is_table = self.b.ins().icmp_imm_s(IntCC::Equal, ta, T_TABLE as i64);
        let is_udata = self.b.ins().icmp_imm_s(IntCC::Equal, ta, T_USERDATA as i64);
        let slow = self.b.ins().bor(is_vec, is_lud);
        let slow = self.b.ins().bor(slow, is_table);
        let slow = self.b.ins().bor(slow, is_udata);
        let simple = self.b.create_block();
        let cold = self.b.create_block();
        self.b.ins().brif(slow, cold, &[], simple, &[]);
        self.b.seal_block(simple);
        self.b.switch_to_block(simple);
        let same_bits = self.b.ins().icmp(IntCC::Equal, xi, yi);
        self.b.ins().brif(same_bits, eq_block, &[], ne_block, &[]);
        self.b.seal_block(cold);
        self.b.set_cold_block(cold);
        self.b.switch_to_block(cold);
        self.write_back_live(pc);
        let (base, stack) = (self.base(), self.stack);
        self.store_value(pa, ma, base, Self::off(a), stack);
        self.store_value(pb, mb, base, Self::off(b), stack);
        let code = self.call_helper(helpers::equal, pc);
        self.reload_base();
        let more = self.b.create_block();
        self.b.ins().brif(code, more, &[], eq_block, &[]);
        self.b.seal_block(more);
        self.b.switch_to_block(more);
        let is_alt = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, code, helpers::ALTERNATE as i64);
        let exit = self.b.create_block();
        self.b.ins().brif(is_alt, ne_block, &[], exit, &[]);
        self.b.seal_block(exit);
        self.b.switch_to_block(exit);
        self.exit_with(code);
        for (block, to) in [(eq_block, when_eq), (ne_block, when_ne)] {
            self.b.seal_block(block);
            self.b.switch_to_block(block);
            let args = self.edge_args(to);
            let target = self.block(to);
            self.b.ins().jump(target, &args);
        }
    }

    fn guard_safeenv(&mut self, pc: usize) {
        let env = self
            .b
            .ins()
            .load(I64, self.meta, self.cl, offset_of!(Closure, env) as i32);
        let safe = self
            .b
            .ins()
            .load(I8, self.meta, env, offset_of!(Table, safeenv) as i32);
        let ok = self.b.ins().icmp_imm_s(IntCC::NotEqual, safe, 0);
        self.guard(ok, pc);
    }

    fn inline_call(&mut self, pc: usize, op: u8, bfid: u32, arg: u32, aux: u32, after: usize) {
        self.inline_call_body(pc, op, bfid, arg, aux, after);
        let call = self.code[after - 1];
        let ra = insn_a(call);
        let c = insn_c(call);
        if c == 0 {
            let base = self.base();
            let reg = self.regs[ra as usize];
            self.write_back(ra, reg, base);
            let reg = &mut self.regs[ra as usize];
            reg.payload_dirty = false;
            reg.whole_dirty = false;
            if let Meta::Tag(tag) = reg.meta {
                reg.mem_tag = Some(tag);
            }
            let top = self.b.ins().iadd_imm_s(base, Self::off(ra + 1) as i64);
            self.b
                .ins()
                .store(self.frames, top, self.l, offset_of!(State, top) as i32);
        } else if op == LOP_FASTCALL && insn_b(call) == 0 {
            let ci = self
                .b
                .ins()
                .load(I64, self.frames, self.l, offset_of!(State, ci) as i32);
            let ci_top = self
                .b
                .ins()
                .load(I64, self.frames, ci, offset_of!(CallInfo, top) as i32);
            self.b
                .ins()
                .store(self.frames, ci_top, self.l, offset_of!(State, top) as i32);
        }
    }

    fn inline_call_body(&mut self, pc: usize, op: u8, bfid: u32, arg: u32, aux: u32, after: usize) {
        self.guard_safeenv(pc);
        let call = self.code[after - 1];
        let ra = insn_a(call);
        let bfid = bfid as u8;
        if op == LOP_FASTCALL {
            let count = if insn_b(call) == 0 {
                self.analysis.multret_args[pc].unwrap()
            } else {
                insn_b(call) - 1
            };
            self.inline_fold(pc, bfid, ra, count);
            return;
        }
        match bfid {
            LBF_ASSERT => {
                let failed = self.is_false(arg);
                let holds = self.b.ins().icmp_imm_s(IntCC::Equal, failed, 0);
                self.guard(holds, pc);
                return;
            }
            LBF_TYPE => {
                let (_, meta) = self.read(arg);
                let names = unsafe { std::ptr::addr_of!((*self.g).ttname) } as i64;
                let name = if let Meta::Tag(tag) = meta {
                    self.iconst(self.src.type_names[tag as usize] as i64)
                } else {
                    let tag = self.tag_of(meta);
                    let tag = self.b.ins().uextend(I64, tag);
                    let offset = self.b.ins().ishl_imm_s(tag, 3);
                    let at = self.b.ins().iadd_imm_s(offset, names);
                    self.b.ins().load(I64, self.meta, at, 0)
                };
                self.write(ra, Payload::I(name), Meta::Tag(T_STRING));
                return;
            }
            LBF_TOSTRING => {
                self.expect_tag(arg, T_NUMBER, pc);
                let idx = match self.reg(arg).payload {
                    Payload::Int(v, _) => {
                        let in_range = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, v, 256);
                        self.guard(in_range, pc);
                        v
                    }
                    _ => {
                        let n = self.number(arg, pc);
                        let int = self.to_i32(n);
                        let back = self.b.ins().fcvt_from_sint(F64, int);
                        let back_bits = self.b.ins().bitcast(I64, MemFlagsData::new(), back);
                        let n_bits = self.b.ins().bitcast(I64, MemFlagsData::new(), n);
                        let exact = self.b.ins().icmp(IntCC::Equal, back_bits, n_bits);
                        let in_range = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, int, 256);
                        let ok = self.b.ins().band(exact, in_range);
                        self.guard(ok, pc);
                        self.b.ins().uextend(I64, int)
                    }
                };
                let table = self.iconst(unsafe { std::ptr::addr_of!((*self.g).small_ints) } as i64);
                let offset = self.b.ins().ishl_imm_s(idx, 3);
                let slot = self.b.ins().iadd(table, offset);
                let s = self.b.ins().load(I64, flags(), slot, 0);
                let cached = self.b.ins().icmp_imm_s(IntCC::NotEqual, s, 0);
                self.guard(cached, pc);
                self.write(ra, Payload::I(s), Meta::Tag(T_STRING));
                return;
            }
            LBF_SELECT_VARARG => {
                self.inline_select(pc, arg, ra);
                return;
            }
            LBF_STRING_LEN => {
                let s = self.string(arg, pc);
                let len = self
                    .b
                    .ins()
                    .load(I32, self.meta, s, offset_of!(LString, len) as i32);
                self.write(ra, Payload::U(len), Meta::Tag(T_NUMBER));
                return;
            }
            LBF_STRING_BYTE => {
                let s = self.string(arg, pc);
                let index = match op {
                    LOP_FASTCALL1 => self.b.ins().iconst(I32, 1),
                    LOP_FASTCALL2K => self.exact_int(None, Some(aux), pc),
                    _ => self.exact_int(Some(aux), None, pc),
                };
                let at = self.b.ins().iadd_imm_s(index, -1);
                let len = self
                    .b
                    .ins()
                    .load(I32, self.meta, s, offset_of!(LString, len) as i32);
                let inside = self.b.ins().icmp(IntCC::UnsignedLessThan, at, len);
                self.guard(inside, pc);
                let wide = self.b.ins().uextend(I64, at);
                let address = self.b.ins().iadd(s, wide);
                let byte = self
                    .b
                    .ins()
                    .load(I8, self.meta, address, size_of::<LString>() as i32);
                let byte = self.b.ins().uextend(I32, byte);
                self.write(ra, Payload::U(byte), Meta::Tag(T_NUMBER));
                return;
            }
            _ => {}
        }
        if let Some((ty, signed)) = buffer_read(bfid) {
            let offset = if op == LOP_FASTCALL2K {
                let n = self.knumber(aux);
                Err(n)
            } else {
                self.offset_operand(aux, pc)
            };
            let at = self.buffer_address(arg, offset, ty.bytes() as i64, pc);
            let mem = MemFlagsData::new().with_notrap();
            let v = self.b.ins().load(ty, mem, at, 0);
            if ty == F64 {
                self.write_number(ra, v);
            } else if ty == F32 {
                let r = self.b.ins().fpromote(F64, v);
                self.write_number(ra, r);
            } else {
                let wide = if ty == I64 {
                    v
                } else if signed {
                    self.b.ins().sextend(I64, v)
                } else {
                    self.b.ins().uextend(I64, v)
                };
                let bits = match ty {
                    I8 => 8,
                    I16 => 16,
                    I32 => 32,
                    _ => 33,
                };
                self.write(ra, Payload::Int(wide, bits), Meta::Tag(T_NUMBER));
            }
            return;
        }
        if let Some(ty) = buffer_write(bfid) {
            let (r1, r2) = (aux & 0xff, (aux >> 8) & 0xff);
            let offset = self.offset_operand(r1, pc);
            self.expect_tag(r2, T_NUMBER, pc);
            let whole = match self.reg(r2).payload {
                Payload::Int(v, _) if ty != F64 && ty != F32 => Some((v, false)),
                Payload::U(v) if ty != F64 && ty != F32 => Some((v, true)),
                _ => None,
            };
            let value = match whole {
                Some(_) => None,
                None => Some(self.number(r2, pc)),
            };
            let at = self.buffer_address(arg, offset, ty.bytes() as i64, pc);
            let mem = MemFlagsData::new().with_notrap();
            let v = if let Some((v, is_u32)) = whole {
                if is_u32 && ty == I32 {
                    v
                } else {
                    self.b.ins().ireduce(ty, v)
                }
            } else if ty == F64 {
                value.unwrap()
            } else if ty == F32 {
                self.b.ins().fdemote(F32, value.unwrap())
            } else {
                let x = value.unwrap();
                let u = self.to_u32_fast_signed(x);
                if ty == I32 {
                    u
                } else {
                    self.b.ins().ireduce(ty, u)
                }
            };
            self.b.ins().store(mem, v, at, 0);
            return;
        }
        if bfid == LBF_VECTOR {
            let x = self.number(arg, pc);
            let (y, z) = match op {
                LOP_FASTCALL2 => (self.number(aux, pc), self.b.ins().f64const(0.0)),
                LOP_FASTCALL2K => (self.knumber(aux), self.b.ins().f64const(0.0)),
                _ => (
                    self.number(aux & 0xff, pc),
                    self.number((aux >> 8) & 0xff, pc),
                ),
            };
            let (x, y, z) = (
                self.b.ins().fdemote(F32, x),
                self.b.ins().fdemote(F32, y),
                self.b.ins().fdemote(F32, z),
            );
            let v = self.b.ins().scalar_to_vector(F32X4, x);
            let v = self.b.ins().insertlane(v, y, 1);
            let v = self.b.ins().insertlane(v, z, 2);
            self.write(ra, Payload::V(v), Meta::Tag(T_VECTOR));
            return;
        }
        if bfid == LBF_VECTOR_DOT || bfid == LBF_VECTOR_MAGNITUDE {
            let x = self.vector(arg, pc);
            let y = if bfid != LBF_VECTOR_DOT {
                x
            } else if op == LOP_FASTCALL2K {
                let value = unsafe { *self.k.add(aux as usize) };
                let (lanes, z) = (value.v, value.extra);
                let bytes: Vec<u8> = lanes
                    .to_le_bytes()
                    .into_iter()
                    .chain(z.to_le_bytes())
                    .chain([0; 4])
                    .collect();
                let constant = self.b.func.dfg.constants.insert(bytes.into());
                self.b.ins().vconst(F32X4, constant)
            } else {
                self.vector(aux, pc)
            };
            let product = self.b.ins().fmul(x, y);
            let (p0, p1, p2) = (
                self.b.ins().extractlane(product, 0),
                self.b.ins().extractlane(product, 1),
                self.b.ins().extractlane(product, 2),
            );
            let sum = self.b.ins().fadd(p0, p1);
            let sum = self.b.ins().fadd(sum, p2);
            let r = if bfid == LBF_VECTOR_DOT {
                sum
            } else {
                self.b.ins().sqrt(sum)
            };
            let r = self.b.ins().fpromote(F64, r);
            self.write_number(ra, r);
            return;
        }
        if is_bit32(bfid) {
            self.inline_bit32(pc, op, bfid, arg, aux, ra);
            return;
        }
        let x = self.number(arg, pc);
        let second = match op {
            LOP_FASTCALL2 => Some(self.number(aux, pc)),
            LOP_FASTCALL2K => Some(self.knumber(aux)),
            LOP_FASTCALL3 => Some(self.number(aux & 0xff, pc)),
            _ => None,
        };
        let third = if op == LOP_FASTCALL3 {
            Some(self.number((aux >> 8) & 0xff, pc))
        } else {
            None
        };
        if let Some(f) = math_function1(bfid) {
            if let Some(r) = self.paired_math.remove(&pc) {
                self.write_number(ra, r);
                return;
            }
            if matches!(bfid, LBF_MATH_SIN | LBF_MATH_COS)
                && let Some(other) = self.trig_pair(after, arg, ra, bfid)
            {
                let slot = self.b.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    16,
                    3,
                ));
                let out = self.b.ins().stack_addr(I64, slot, 0);
                let callee = self.iconst(helpers::math_sincos as *const () as usize as i64);
                self.b
                    .ins()
                    .call_indirect(self.sigs.math_pair, callee, &[x, out]);
                let sin = self.b.ins().load(F64, flags(), out, 0);
                let cos = self.b.ins().load(F64, flags(), out, 8);
                let (first, second) = if bfid == LBF_MATH_SIN {
                    (sin, cos)
                } else {
                    (cos, sin)
                };
                self.paired_math.insert(other, second);
                self.write_number(ra, first);
                return;
            }
            let callee = self.iconst(f as usize as i64);
            let call = self.b.ins().call_indirect(self.sigs.math1, callee, &[x]);
            let r = self.b.inst_results(call)[0];
            self.write_number(ra, r);
            return;
        }
        if let Some(f) = math_function2(bfid) {
            let callee = self.iconst(f as usize as i64);
            let y = second.unwrap();
            let call = self.b.ins().call_indirect(self.sigs.pow, callee, &[x, y]);
            let r = self.b.inst_results(call)[0];
            self.write_number(ra, r);
            return;
        }
        let r = match bfid {
            LBF_MATH_RAD => {
                let by = self.b.ins().f64const(std::f64::consts::PI / 180.0);
                self.b.ins().fmul(x, by)
            }
            LBF_MATH_DEG => {
                let by = self.b.ins().f64const(std::f64::consts::PI / 180.0);
                self.b.ins().fdiv(x, by)
            }
            LBF_MATH_SQRT => self.b.ins().sqrt(x),
            LBF_MATH_ABS => self.b.ins().fabs(x),
            LBF_MATH_FLOOR => self.b.ins().floor(x),
            LBF_MATH_CEIL => self.b.ins().ceil(x),
            LBF_MATH_SIGN => {
                let (zero, one, minus) = (
                    self.b.ins().f64const(0.0),
                    self.b.ins().f64const(1.0),
                    self.b.ins().f64const(-1.0),
                );
                let neg = self.b.ins().fcmp(FloatCC::LessThan, x, zero);
                let r = self.b.ins().select(neg, minus, zero);
                let pos = self.b.ins().fcmp(FloatCC::GreaterThan, x, zero);
                self.b.ins().select(pos, one, r)
            }
            LBF_MATH_MIN | LBF_MATH_MAX => {
                let y = second.unwrap();
                let cc = if bfid == LBF_MATH_MIN {
                    FloatCC::LessThan
                } else {
                    FloatCC::GreaterThan
                };
                let c = self.b.ins().fcmp(cc, y, x);
                self.b.ins().select(c, y, x)
            }
            LBF_MATH_CLAMP => {
                let (lo, hi) = (second.unwrap(), third.unwrap());
                let ordered = self.b.ins().fcmp(FloatCC::LessThanOrEqual, lo, hi);
                self.guard(ordered, pc);
                let under = self.b.ins().fcmp(FloatCC::LessThan, x, lo);
                let r = self.b.ins().select(under, lo, x);
                let over = self.b.ins().fcmp(FloatCC::GreaterThan, r, hi);
                self.b.ins().select(over, hi, r)
            }
            _ => unreachable!("not an inline builtin"),
        };
        self.write_number(ra, r);
    }

    fn trig_pair(&self, mut pc: usize, arg: u32, result: u32, first: u8) -> Option<usize> {
        if result == arg || self.is_captured(arg) {
            return None;
        }
        for _ in 0..8 {
            if pc >= self.code.len() || self.analysis.leader[pc] {
                return None;
            }
            let insn = self.code[pc];
            let op = insn_op(insn);
            let opposite = if first == LBF_MATH_SIN {
                LBF_MATH_COS
            } else {
                LBF_MATH_SIN
            };
            if op == LOP_FASTCALL1
                && insn_a(insn) == opposite as u32
                && insn_b(insn) == arg
                && inline_builtin(
                    self.code,
                    &self.src.k,
                    &self.src.sites,
                    &self.analysis.multret_args,
                    pc,
                )
            {
                return Some(pc);
            }
            if !matches!(
                op,
                LOP_MOVE | LOP_LOADN | LOP_LOADK | LOP_LOADNIL | LOP_LOADB | LOP_NOP
            ) || op == LOP_LOADB && insn_c(insn) != 0
                || reads_writes(
                    self.code,
                    &self.src.k,
                    &self.src.sites,
                    &self.analysis.multret_args,
                    pc,
                )
                .1
                .has(arg)
            {
                return None;
            }
            pc += op_length(op);
        }
        None
    }

    fn note_new_table(&mut self, r: u32) {
        let mut reg = EMPTY;
        reg.meta = Meta::Tag(T_TABLE);
        reg.mem_tag = Some(T_TABLE);
        self.set_reg(r, reg);
    }

    fn table(&mut self, r: u32, pc: usize) -> V {
        self.expect_tag(r, T_TABLE, pc);
        let (payload, _) = self.read(r);
        self.payload_i(payload)
    }

    fn index(&mut self, r: u32, pc: usize) -> V {
        self.expect_tag(r, T_NUMBER, pc);
        let reg = self.reg(r);
        let whole = match reg.payload {
            Payload::Int(v, _) => v,
            Payload::U(v) => self.b.ins().uextend(I64, v),
            _ => {
                let n = self.number(r, pc);
                let int = self.to_i32(n);
                let back = self.b.ins().fcvt_from_sint(F64, int);
                let back = self.b.ins().bitcast(I64, MemFlagsData::new(), back);
                let bits = self.b.ins().bitcast(I64, MemFlagsData::new(), n);
                let exact = self.b.ins().icmp(IntCC::Equal, back, bits);
                self.guard(exact, pc);
                let wide = self.b.ins().sextend(I64, int);
                if !self.is_captured(r) {
                    let mut reg = self.reg(r);
                    reg.payload = Payload::Int(wide, 32);
                    self.set_reg(r, reg);
                }
                wide
            }
        };
        self.b.ins().iadd_imm_s(whole, -1)
    }

    fn string(&mut self, r: u32, pc: usize) -> V {
        self.expect_tag(r, T_STRING, pc);
        let (payload, _) = self.read(r);
        self.payload_i(payload)
    }

    fn exact_int(&mut self, r: Option<u32>, k: Option<u32>, pc: usize) -> V {
        if let Some(k) = k {
            let n = unsafe { (*self.k.add(k as usize)).n() };
            if n.fract() == 0.0 && n.abs() < 1e9 {
                return self.b.ins().iconst(I32, n as i64);
            }
            let never = self.b.ins().iconst(I8, 0);
            self.guard(never, pc);
            return self.b.ins().iconst(I32, 0);
        }
        let r = r.unwrap();
        self.expect_tag(r, T_NUMBER, pc);
        match self.reg(r).payload {
            Payload::U(v) => return v,
            Payload::Int(v, _) => return self.b.ins().ireduce(I32, v),
            _ => {}
        }
        let n = self.number(r, pc);
        let int = self.to_i32(n);
        let back = self.b.ins().fcvt_from_sint(F64, int);
        let exact = self.b.ins().fcmp(FloatCC::Equal, back, n);
        self.guard(exact, pc);
        int
    }

    fn inline_select(&mut self, pc: usize, arg: u32, ra: u32) {
        let base = self.base();
        let ci = self
            .b
            .ins()
            .load(I64, self.frames, self.l, offset_of!(State, ci) as i32);
        let func = self
            .b
            .ins()
            .load(I64, self.frames, ci, offset_of!(CallInfo, func) as i32);
        let bytes = self.b.ins().isub(base, func);
        let slots = self
            .b
            .ins()
            .ushr_imm_s(bytes, VSIZE.trailing_zeros() as i64);
        let count = self
            .b
            .ins()
            .iadd_imm_s(slots, -(self.src.numparams as i64) - 1);
        let (_, meta) = self.read(arg);
        if meta == Meta::Tag(T_STRING) {
            let s = self.string(arg, pc);
            let first = self
                .b
                .ins()
                .load(I8, self.meta, s, size_of::<LString>() as i32);
            let is_count = self.b.ins().icmp_imm_s(IntCC::Equal, first, b'#' as i64);
            self.guard(is_count, pc);
            self.write(ra, Payload::Int(count, 32), Meta::Tag(T_NUMBER));
            return;
        }
        let index = self.index(arg, pc);
        let inside = self.b.ins().icmp(IntCC::UnsignedLessThan, index, count);
        self.guard(inside, pc);
        let from_end = self.b.ins().isub(count, index);
        let offset = self
            .b
            .ins()
            .ishl_imm_s(from_end, VSIZE.trailing_zeros() as i64);
        let at = self.b.ins().isub(base, offset);
        let payload = self.b.ins().load(I64, self.stack, at, V_PAYLOAD);
        let whole = self.b.ins().load(I64, self.stack, at, V_META);
        self.write_loaded(ra, payload, whole);
    }

    fn inline_fold(&mut self, pc: usize, bfid: u8, ra: u32, count: u32) {
        let args = ra + 1..ra + 1 + count;
        if matches!(bfid, LBF_MATH_MIN | LBF_MATH_MAX) {
            let cc = if bfid == LBF_MATH_MIN {
                FloatCC::LessThan
            } else {
                FloatCC::GreaterThan
            };
            let mut r = None;
            for arg in args {
                let y = self.number(arg, pc);
                r = Some(match r {
                    None => y,
                    Some(x) => {
                        let c = self.b.ins().fcmp(cc, y, x);
                        self.b.ins().select(c, y, x)
                    }
                });
            }
            self.write_number(ra, r.unwrap());
            return;
        }
        let mut r = None;
        for arg in args {
            let y = self.bit_arg(arg, pc);
            r = Some(match (r, bfid) {
                (None, _) => y,
                (Some(x), LBF_BIT32_BOR) => self.b.ins().bor(x, y),
                (Some(x), LBF_BIT32_BXOR) => self.b.ins().bxor(x, y),
                (Some(x), _) => self.b.ins().band(x, y),
            });
        }
        self.write(ra, Payload::U(r.unwrap()), Meta::Tag(T_NUMBER));
    }

    fn bit_arg(&mut self, r: u32, pc: usize) -> V {
        self.expect_tag(r, T_NUMBER, pc);
        match self.reg(r).payload {
            Payload::U(v) => return v,
            Payload::Int(v, _) => return self.b.ins().ireduce(I32, v),
            _ => {}
        }
        let x = self.number(r, pc);
        self.to_u32(x)
    }

    fn inline_bit32(&mut self, pc: usize, op: u8, bfid: u8, arg: u32, aux: u32, ra: u32) {
        let u = self.bit_arg(arg, pc);
        let constant = (op == LOP_FASTCALL2K).then(|| unsafe { (*self.k.add(aux as usize)).n() });
        let r = match bfid {
            LBF_BIT32_BNOT => self.b.ins().bnot(u),
            LBF_BIT32_COUNTLZ => self.b.ins().clz(u),
            LBF_BIT32_COUNTRZ => self.b.ins().ctz(u),
            LBF_BIT32_EXTRACTK => {
                let fw = constant.unwrap() as i32;
                let (f, w1) = (fw & 31, fw >> 5);
                let mask = !(0xffff_fffeu32.wrapping_shl(w1 as u32));
                let shifted = self.b.ins().ushr_imm_s(u, f as i64);
                self.b.ins().band_imm_s(shifted, mask as i32 as i64)
            }
            LBF_BIT32_BAND | LBF_BIT32_BOR | LBF_BIT32_BXOR | LBF_BIT32_BTEST => {
                let second = match constant {
                    Some(n) => self.b.ins().iconst(I32, (n as i64) as u32 as i64),
                    None if op == LOP_FASTCALL3 => self.bit_arg(aux & 0xff, pc),
                    None => self.bit_arg(aux, pc),
                };
                let third = (op == LOP_FASTCALL3).then(|| self.bit_arg((aux >> 8) & 0xff, pc));
                let mut r = u;
                for v in [Some(second), third].into_iter().flatten() {
                    r = match bfid {
                        LBF_BIT32_BOR => self.b.ins().bor(r, v),
                        LBF_BIT32_BXOR => self.b.ins().bxor(r, v),
                        _ => self.b.ins().band(r, v),
                    };
                }
                if bfid == LBF_BIT32_BTEST {
                    let bit = self.b.ins().icmp_imm_s(IntCC::NotEqual, r, 0);
                    let v = self.b.ins().uextend(I64, bit);
                    self.write(ra, Payload::I(v), Meta::Tag(T_BOOLEAN));
                    return;
                }
                r
            }
            _ => {
                let by = match constant {
                    Some(n) if (0.0..32.0).contains(&n) => self.b.ins().iconst(I32, n as i64),
                    Some(_) => {
                        let never = self.b.ins().iconst(I8, 0);
                        self.guard(never, pc);
                        self.b.ins().iconst(I32, 0)
                    }
                    None => {
                        let n = self.number(aux, pc);
                        let by = self.b.ins().fcvt_to_sint_sat(I32, n);
                        let ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, by, 32);
                        self.guard(ok, pc);
                        by
                    }
                };
                match bfid {
                    LBF_BIT32_LSHIFT => self.b.ins().ishl(u, by),
                    LBF_BIT32_RSHIFT => self.b.ins().ushr(u, by),
                    LBF_BIT32_ARSHIFT => self.b.ins().sshr(u, by),
                    LBF_BIT32_LROTATE => self.b.ins().rotl(u, by),
                    _ => self.b.ins().rotr(u, by),
                }
            }
        };
        self.write(ra, Payload::U(r), Meta::Tag(T_NUMBER));
    }

    fn to_i32(&mut self, x: V) -> V {
        #[cfg(target_arch = "x86_64")]
        {
            let lanes = self.b.ins().scalar_to_vector(F64X2, x);
            let wide = self.b.ins().x86_cvtt2dq(I64X2, lanes);
            let zero = self.b.func.dfg.constants.insert(vec![0u8; 16].into());
            let zero = self.b.ins().vconst(I64X2, zero);
            let ints = self.b.ins().snarrow(wide, zero);
            let lanes = self.b.ins().bitcast(F32X4, little(), ints);
            let low = self.b.ins().extractlane(lanes, 0);
            self.b.ins().bitcast(I32, MemFlagsData::new(), low)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            self.b.ins().fcvt_to_sint_sat(I32, x)
        }
    }

    fn to_u32(&mut self, x: V) -> V {
        let wide = self.b.ins().fcvt_to_sint_sat(I64, x);
        self.b.ins().ireduce(I32, wide)
    }

    fn to_u32_fast_signed(&mut self, x: V) -> V {
        #[cfg(target_arch = "x86_64")]
        {
            let i = self.to_i32(x);
            let in_range = self.b.ins().icmp_imm_s(IntCC::NotEqual, i, i32::MIN as i64);
            let slow = self.b.create_block();
            let done = self.b.create_block();
            self.b.append_block_param(done, I32);
            self.b.set_cold_block(slow);
            self.b
                .ins()
                .brif(in_range, done, &[BlockArg::Value(i)], slow, &[]);
            self.b.seal_block(slow);
            self.b.switch_to_block(slow);
            let fallback = self.to_u32(x);
            self.b.ins().jump(done, &[BlockArg::Value(fallback)]);
            self.b.seal_block(done);
            self.b.switch_to_block(done);
            self.b.block_params(done)[0]
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            self.to_u32(x)
        }
    }

    fn offset_operand(&mut self, r: u32, pc: usize) -> Result<V, V> {
        self.expect_tag(r, T_NUMBER, pc);
        match self.reg(r).payload {
            Payload::Int(v, _) => Ok(v),
            _ => Err(self.number(r, pc)),
        }
    }

    fn buffer_address(&mut self, buffer: u32, offset: Result<V, V>, size: i64, pc: usize) -> V {
        self.expect_tag(buffer, T_BUFFER, pc);
        let reg = self.reg(buffer);
        let mut reg = reg;
        let h = match reg.payload {
            Payload::I(v) => v,
            _ => {
                let base = self.base();
                let v = self
                    .b
                    .ins()
                    .load(I64, self.stack, base, Self::off(buffer) + V_PAYLOAD);
                reg.payload = Payload::I(v);
                reg.payload_dirty = false;
                if reg.meta == Meta::Unknown {
                    reg.meta = Meta::Tag(T_BUFFER);
                }
                self.set_reg(buffer, reg);
                v
            }
        };
        let len = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Buffer, len) as i32);
        let len = self.b.ins().uextend(I64, len);
        let wide = match offset {
            Ok(wide) => {
                if size == 1 {
                    let ok = self.b.ins().icmp(IntCC::UnsignedLessThan, wide, len);
                    self.guard(ok, pc);
                } else {
                    let max_off = self.b.ins().iadd_imm_s(len, -size);
                    let rem = self.b.ins().isub(max_off, wide);
                    let combined = self.b.ins().bor(wide, rem);
                    let ok = self
                        .b
                        .ins()
                        .icmp_imm_s(IntCC::SignedGreaterThanOrEqual, combined, 0);
                    self.guard(ok, pc);
                }
                wide
            }
            Err(offset) => {
                let int = self.to_i32(offset);
                let back = self.b.ins().fcvt_from_sint(F64, int);
                let exact = self.b.ins().fcmp(FloatCC::Equal, back, offset);
                let wide = self.b.ins().uextend(I64, int);
                let end = self.b.ins().iadd_imm_s(wide, size);
                let in_bounds = self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, end, len);
                let ok = self.b.ins().band(exact, in_bounds);
                self.guard(ok, pc);
                wide
            }
        };
        let at = self.b.ins().iadd(h, wide);
        self.b.ins().iadd_imm_s(at, size_of::<Buffer>() as i64)
    }

    fn powk(&mut self, x: V, kc: u32) -> V {
        let c = unsafe { (*self.k.add(kc as usize)).n() };
        if c == 2.0 {
            self.b.ins().fmul(x, x)
        } else if c == 0.5 {
            self.b.ins().sqrt(x)
        } else if c == 3.0 {
            let square = self.b.ins().fmul(x, x);
            self.b.ins().fmul(square, x)
        } else {
            let y = self.b.ins().f64const(c);
            self.arith(LOP_POW, x, y)
        }
    }

    fn vector(&mut self, r: u32, pc: usize) -> V {
        let mut reg = self.reg(r);
        if reg.meta == Meta::Tag(T_VECTOR) {
            if let Payload::V(v) = reg.payload {
                return v;
            }
            let base = self.base();
            let v = self.load_vector(base, Self::off(r));
            reg.payload = Payload::V(v);
            reg.payload_dirty = false;
            self.set_reg(r, reg);
            return v;
        }
        match reg.meta {
            Meta::Whole(whole) => {
                let actual = self.tag_of(reg.meta);
                let ok = self
                    .b
                    .ins()
                    .icmp_imm_s(IntCC::Equal, actual, T_VECTOR as i64);
                self.guard(ok, pc);
                let payload = self.payload_i(reg.payload);
                let lanes = self.b.ins().scalar_to_vector(I64X2, payload);
                let lanes = self.b.ins().insertlane(lanes, whole, 1);
                let v = self.b.ins().bitcast(F32X4, little(), lanes);
                let v = self.clear_tag_lane(v);
                let dirty = reg.payload_dirty || reg.whole_dirty;
                reg.payload_dirty = dirty;
                reg.whole_dirty = false;
                reg.payload = Payload::V(v);
                reg.meta = Meta::Tag(T_VECTOR);
                reg.mem_tag = (!dirty).then_some(T_VECTOR);
                self.set_reg(r, reg);
                v
            }
            Meta::Tag(_) | Meta::Iter => {
                let never = self.b.ins().iconst(I8, 0);
                self.guard(never, pc);
                let zero = self.never_value();
                self.b.ins().splat(F32X4, zero)
            }
            Meta::Unknown => {
                let base = self.base();
                let actual = self.load_tag_at(base, Self::off(r));
                let ok = self
                    .b
                    .ins()
                    .icmp_imm_s(IntCC::Equal, actual, T_VECTOR as i64);
                self.guard(ok, pc);
                let v = self.load_vector(base, Self::off(r));
                reg.payload = Payload::V(v);
                reg.payload_dirty = false;
                reg.meta = Meta::Tag(T_VECTOR);
                reg.mem_tag = Some(T_VECTOR);
                self.set_reg(r, reg);
                v
            }
        }
    }

    /// A vector from memory, in pieces. As one wide load it would stall on a
    /// value just written as two words, and pick up the tag in its fourth lane,
    /// which as a float is a denormal: arithmetic on it takes a microcode assist.
    /// The conversion leaves the upper lanes zero, so z is all that's left to add.
    fn load_vector(&mut self, ptr: V, off: i32) -> V {
        let xy = self.b.ins().load(F64, self.stack, ptr, off);
        let z = self.b.ins().load(F32, self.stack, ptr, off + 8);
        let lanes = self.b.ins().scalar_to_vector(F64X2, xy);
        let v = self.b.ins().bitcast(F32X4, little(), lanes);
        self.b.ins().insertlane(v, z, 2)
    }

    fn clear_tag_lane(&mut self, v: V) -> V {
        let zero = self.b.ins().f32const(Ieee32::with_bits(0));
        self.b.ins().insertlane(v, zero, 3)
    }

    fn never_value(&mut self) -> V {
        self.b.ins().f32const(0.0)
    }

    fn splat(&mut self, n: V) -> V {
        let n = self.b.ins().fdemote(F32, n);
        self.b.ins().splat(F32X4, n)
    }

    fn vector_arith(&mut self, op: u8, a: u32, x: V, y: V) {
        let r = match op {
            LOP_ADD | LOP_ADDK => self.b.ins().fadd(x, y),
            LOP_SUB | LOP_SUBK | LOP_SUBRK => self.b.ins().fsub(x, y),
            LOP_MUL | LOP_MULK => self.b.ins().fmul(x, y),
            _ => self.b.ins().fdiv(x, y),
        };
        self.write(a, Payload::V(r), Meta::Tag(T_VECTOR));
    }

    fn constant(&mut self, value: Value) -> (Payload, Meta) {
        match value.tt {
            T_NIL => (Payload::Unknown, Meta::Tag(T_NIL)),
            T_NUMBER => (
                Payload::F(self.b.ins().f64const(value.n())),
                Meta::Tag(T_NUMBER),
            ),
            T_VECTOR | T_LIGHTUSERDATA => {
                let payload = self.iconst(value.v as i64);
                let whole = self.iconst(((value.tt as i64) << 32) | value.extra as i64);
                (Payload::I(payload), Meta::Whole(whole))
            }
            tag => (Payload::I(self.iconst(value.v as i64)), Meta::Tag(tag)),
        }
    }

    fn whole_of(&mut self, payload: Payload, meta: Meta) -> V {
        match (payload, meta) {
            (Payload::V(v), _) => {
                let lanes = self.b.ins().bitcast(I64X2, little(), v);
                let high = self.b.ins().extractlane(lanes, 1);
                let z = self.b.ins().ireduce(I32, high);
                let z = self.b.ins().uextend(I64, z);
                self.b.ins().bor_imm_s(z, (T_VECTOR as i64) << 32)
            }
            (_, Meta::Whole(whole)) => whole,
            (_, Meta::Iter) => self.iconst(ITER_WHOLE),

            (_, Meta::Tag(tag)) => self.iconst((tag as i64) << 32),
            _ => unreachable!("whole of an unread register"),
        }
    }

    fn and_or(&mut self, is_and: bool, a: u32, b: u32, pc: Payload, mc: Meta) {
        let (pb, mb) = self.read(b);
        let falsy = self.is_false(b);
        let (xp, xw) = (self.payload_i(pb), self.whole_of(pb, mb));
        let (yp, yw) = (self.payload_i(pc), self.whole_of(pc, mc));
        let (on_falsy_p, on_falsy_w, on_truthy_p, on_truthy_w) = if is_and {
            (xp, xw, yp, yw)
        } else {
            (yp, yw, xp, xw)
        };
        let p = self.b.ins().select(falsy, on_falsy_p, on_truthy_p);
        let w = self.b.ins().select(falsy, on_falsy_w, on_truthy_w);
        self.write_loaded(a, p, w);
    }

    fn main_node(&mut self, h: V, hash: u32) -> V {
        let log2 = self
            .b
            .ins()
            .load(I8, self.meta, h, offset_of!(Table, lsizenode) as i32);
        let log2 = self.b.ins().uextend(I64, log2);
        let one = self.iconst(1);
        let size = self.b.ins().ishl(one, log2);
        let mask = self.b.ins().iadd_imm_s(size, -1);
        let hash = self.iconst(hash as i64);
        let slot = self.b.ins().band(hash, mask);
        let offset = self.b.ins().ishl_imm_s(slot, NODE_LOG2);
        let nodes = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, node) as i32);
        self.b.ins().iadd(nodes, offset)
    }

    fn namecall(&mut self, pc: usize, a: u32, b: u32, aux: u32) {
        if self.site(pc) != SITE_NUMBERS {
            self.helper_writes(helpers::namecall, pc, &[a, a + 1]);
            return;
        }
        let (kv, key_hash) = self.string_key(aux);
        let h = self.table(b, pc);
        let (self_payload, self_meta) = self.read(b);
        let self_value = self.payload_i(self_payload);
        let self_whole = self.whole_of(self_payload, self_meta);
        let slow = self.b.create_block();
        let merge = self.merge_block(4, pc);
        let key_off = offset_of!(LuaNode, key) as i32;
        let own = self.main_node(h, key_hash);
        let own_key = self
            .b
            .ins()
            .load(I64, self.meta, own, key_off + offset_of!(TKey, v) as i32);
        let is_own = self.b.ins().icmp_imm_s(IntCC::Equal, own_key, kv);
        let (own_block, other) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(is_own, own_block, &[], other, &[]);
        self.b.seal_block(own_block);
        self.b.seal_block(other);
        self.b.switch_to_block(own_block);
        let link = self.b.ins().load(
            I32,
            self.meta,
            own,
            key_off + offset_of!(TKey, tt_next) as i32,
        );
        let tt = self.b.ins().band_imm_s(link, 0xf);
        let is_string = self.b.ins().icmp_imm_s(IntCC::Equal, tt, T_STRING as i64);
        self.or_slow(is_string, slow);
        let val = offset_of!(LuaNode, val) as i32;
        let whole = self.b.ins().load(I64, self.data, own, val + V_META);
        let tag = self.tag_of(Meta::Whole(whole));
        self.or_slow(tag, slow);
        let payload = self.b.ins().load(I64, self.data, own, val + V_PAYLOAD);
        self.jump_merge(&merge, &[payload, whole, self_value, self_whole]);
        self.b.switch_to_block(other);
        let own_link = self.b.ins().load(
            I32,
            self.meta,
            own,
            key_off + offset_of!(TKey, tt_next) as i32,
        );
        let next = self.b.ins().sshr_imm_s(own_link, 4);
        let ends = self.b.ins().icmp_imm_s(IntCC::Equal, next, 0);
        self.or_slow(ends, slow);
        let (payload, whole) = self.inherited(h, aux, pc, slow);
        self.jump_merge(&merge, &[payload, whole, self_value, self_whole]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helpers::namecall, pc);
        self.check(code);
        self.reload_base();
        let base = self.base();
        let payload = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_PAYLOAD);
        let whole = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_META);
        let self_value = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a + 1) + V_PAYLOAD);
        let self_whole = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a + 1) + V_META);
        self.reload_into_merge(&merge, &[payload, whole, self_value, self_whole]);
        let results = self.enter_merge(merge, pc);
        self.write(a + 1, Payload::I(results[2]), Meta::Tag(T_TABLE));
        self.write_loaded(a, results[0], results[1]);
    }

    fn string_key(&self, index: u32) -> (i64, u32) {
        let key = unsafe { *self.k.add(index as usize) };
        (key.v as i64, self.src.string_keys[index as usize].0)
    }

    fn not_own_key(&mut self, h: V, kv: i64, key_hash: u32, slow: Block) {
        let key_off = offset_of!(LuaNode, key) as i32;
        let own = self.main_node(h, key_hash);
        let own_key = self
            .b
            .ins()
            .load(I64, self.meta, own, key_off + offset_of!(TKey, v) as i32);
        let other = self.b.ins().icmp_imm_s(IntCC::NotEqual, own_key, kv);
        self.or_slow(other, slow);
        let own_link = self.b.ins().load(
            I32,
            self.meta,
            own,
            key_off + offset_of!(TKey, tt_next) as i32,
        );
        let next = self.b.ins().sshr_imm_s(own_link, 4);
        let ends = self.b.ins().icmp_imm_s(IntCC::Equal, next, 0);
        self.or_slow(ends, slow);
    }

    fn inherited(&mut self, h: V, aux: u32, pc: usize, slow: Block) -> (V, V) {
        let key_off = offset_of!(LuaNode, key) as i32;
        let (index_name, index_hash) = self.src.index_name;
        let mt = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, metatable) as i32);
        let has_mt = self.b.ins().icmp_imm_s(IntCC::NotEqual, mt, 0);
        self.or_slow(has_mt, slow);
        let tm = self.main_node(mt, index_hash);
        let tm_key = self
            .b
            .ins()
            .load(I64, self.meta, tm, key_off + offset_of!(TKey, v) as i32);
        let is_index = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, tm_key, index_name as i64);
        self.or_slow(is_index, slow);
        let tm_tag = self
            .b
            .ins()
            .load(I32, self.data, tm, offset_of!(LuaNode, val) as i32 + V_TAG);
        let is_table = self
            .b
            .ins()
            .icmp_imm_s(IntCC::Equal, tm_tag, T_TABLE as i64);
        self.or_slow(is_table, slow);
        let class = self.b.ins().load(
            I64,
            self.data,
            tm,
            offset_of!(LuaNode, val) as i32 + V_PAYLOAD,
        );
        let n = self.hinted_node(class, pc, false);
        let whole = self.expect_node(n, aux, slow);
        let payload = self.b.ins().load(
            I64,
            self.data,
            n,
            offset_of!(LuaNode, val) as i32 + V_PAYLOAD,
        );
        (payload, whole)
    }

    fn array_length(&mut self, pc: usize, a: u32, b: u32) {
        let h = self.table(b, pc);
        let slow = self.b.create_block();
        let bare = self.no_metatable(h);
        self.or_slow(bare, slow);
        let hint = self
            .b
            .ins()
            .load(I32, self.bounds, h, offset_of!(Table, lastfree) as i32);
        let known = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, hint, 0);
        self.or_slow(known, slow);
        let size = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
        self.or_slow(size, slow);
        let array = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
        let log2 = VSIZE.trailing_zeros() as i64;
        let data = self.data;
        let wide_size = self.b.ins().uextend(I64, size);
        let bytes = self.b.ins().ishl_imm_s(wide_size, log2);
        let end_of_array = self.b.ins().iadd(array, bytes);
        let last = self.b.ins().load(I32, data, end_of_array, V_TAG - VSIZE);
        let done = self.b.create_block();
        self.b.append_block_param(done, I32);
        let not_full = self.b.create_block();
        self.b
            .ins()
            .brif(last, done, &[BlockArg::Value(size)], not_full, &[]);
        self.b.seal_block(not_full);
        self.b.switch_to_block(not_full);
        let end = self.b.ins().ineg(hint);
        let inside = self.b.ins().icmp(IntCC::SignedLessThan, end, size);
        self.or_slow(inside, slow);
        let wide_end = self.b.ins().sextend(I64, end);
        let offset = self.b.ins().ishl_imm_s(wide_end, log2);
        let slot = self.b.ins().iadd(array, offset);
        let before = self.b.ins().load(I32, data, slot, V_TAG - VSIZE);
        self.or_slow(before, slow);
        let here = self.b.ins().load(I32, data, slot, V_TAG);
        let moved = self.b.create_block();
        self.b
            .ins()
            .brif(here, moved, &[], done, &[BlockArg::Value(end)]);
        self.b.seal_block(moved);
        self.b.switch_to_block(moved);
        let after = self.b.ins().iadd_imm_s(end, 1);
        let room = self.b.ins().icmp(IntCC::SignedLessThan, after, size);
        self.or_slow(room, slow);
        let next = self.b.ins().load(I32, data, slot, V_TAG + VSIZE);
        let empty = self.b.ins().icmp_imm_s(IntCC::Equal, next, T_NIL as i64);
        self.or_slow(empty, slow);
        let hint = self.b.ins().ineg(after);
        self.b
            .ins()
            .store(self.bounds, hint, h, offset_of!(Table, lastfree) as i32);
        self.b.ins().jump(done, &[BlockArg::Value(after)]);
        self.b.seal_block(done);
        self.b.switch_to_block(done);
        let n = self.b.block_params(done)[0];
        self.finish_exit(slow, pc);
        let wide = self.b.ins().sextend(I64, n);
        self.write(a, Payload::Int(wide, 31), Meta::Tag(T_NUMBER));
    }

    fn length(&mut self, pc: usize, a: u32, b: u32) {
        if self.site(pc) == SITE_NUMBERS {
            self.array_length(pc, a, b);
            return;
        }
        let (payload, meta) = self.read(b);
        let h = self.payload_i(payload);
        let slow = self.b.create_block();
        let merge = self.merge_block(2, pc);
        let tag = self.tag_of(meta);
        let is_table = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_TABLE as i64);
        let table = self.b.create_block();
        let not_table = self.b.create_block();
        self.b.ins().brif(is_table, table, &[], not_table, &[]);
        self.b.seal_block(table);
        self.b.seal_block(not_table);
        self.b.switch_to_block(not_table);
        let is_string = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_STRING as i64);
        let string = self.b.create_block();
        self.b.ins().brif(is_string, string, &[], slow, &[]);
        self.b.seal_block(string);
        self.b.switch_to_block(string);
        let len = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(LString, len) as i32);
        let n = self.b.ins().fcvt_from_uint(F64, len);
        let n = self.b.ins().bitcast(I64, MemFlagsData::new(), n);
        let number = self.iconst((T_NUMBER as i64) << 32);
        self.jump_merge(&merge, &[n, number]);
        self.b.switch_to_block(table);
        let bare = self.no_metatable(h);
        let plain = self.b.create_block();
        self.b.ins().brif(bare, plain, &[], slow, &[]);
        self.b.seal_block(plain);
        self.b.switch_to_block(plain);
        let callee = self.iconst(helpers::table_len as *const () as usize as i64);
        let call = self
            .b
            .ins()
            .call_indirect(self.sigs.table_len, callee, &[h]);
        let n = self.b.inst_results(call)[0];
        let n = self.b.ins().bitcast(I64, MemFlagsData::new(), n);
        let number = self.iconst((T_NUMBER as i64) << 32);
        self.jump_merge(&merge, &[n, number]);
        self.rejoin_read(a, merge, slow, pc, helpers::step);
    }

    fn getglobal(&mut self, pc: usize, a: u32, aux: u32) {
        let slow = self.b.create_block();
        let merge = self.merge_block(2, pc);
        let h = self
            .b
            .ins()
            .load(I64, self.meta, self.cl, offset_of!(Closure, env) as i32);
        let n = self.hinted_node(h, pc, false);
        let inherited = self.b.create_block();
        let whole = self.expect_node(n, aux, inherited);
        let payload = self.b.ins().load(
            I64,
            self.data,
            n,
            offset_of!(LuaNode, val) as i32 + V_PAYLOAD,
        );
        self.jump_merge(&merge, &[payload, whole]);
        self.b.seal_block(inherited);
        self.b.switch_to_block(inherited);
        let (kv, key_hash) = self.string_key(aux);
        self.not_own_key(h, kv, key_hash, slow);
        let (payload, whole) = self.inherited(h, aux, pc, slow);
        self.jump_merge(&merge, &[payload, whole]);
        self.rejoin_read(a, merge, slow, pc, helpers::getglobal);
    }

    fn upvalue_slot(&mut self, index: u32) -> i32 {
        (size_of::<Closure>() + index as usize * size_of::<Value>()) as i32
    }

    fn getupval(&mut self, a: u32, b: u32) {
        let pc = self.pc;
        if self.site(pc) == SITE_NUMBERS
            && let Some(&by_ref) = self.src.upvalues_by_ref.get(b as usize)
        {
            self.getupval_known(pc, a, b, by_ref);
            return;
        }
        let slot = self.upvalue_slot(b);
        let tag = self.load_tag_at(self.cl, slot);
        let is_ref = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_UPVAL as i64);
        let deref = self.b.create_block();
        let done = self.b.create_block();
        self.b.append_block_param(done, I64);
        let direct = self.b.ins().iadd_imm_s(self.cl, slot as i64);
        self.b
            .ins()
            .brif(is_ref, deref, &[], done, &[BlockArg::Value(direct)]);
        self.b.seal_block(deref);
        self.b.switch_to_block(deref);
        let uv = self.b.ins().load(I64, self.meta, self.cl, slot + V_PAYLOAD);
        let target = self
            .b
            .ins()
            .load(I64, self.meta, uv, offset_of!(UpVal, v) as i32);
        self.b.ins().jump(done, &[BlockArg::Value(target)]);
        self.b.seal_block(done);
        self.b.switch_to_block(done);
        let ptr = self.b.block_params(done)[0];
        let payload = self.b.ins().load(I64, self.stack, ptr, V_PAYLOAD);
        let whole = self.b.ins().load(I64, self.stack, ptr, V_META);
        self.write_loaded(a, payload, whole);
    }

    fn getupval_known(&mut self, pc: usize, a: u32, b: u32, by_ref: bool) {
        let slot = self.upvalue_slot(b);
        let want = self.first_use(pc + 1, a);
        let slow = self.b.create_block();
        if by_ref {
            let tag = self.load_tag_at(self.cl, slot);
            let is_ref = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_UPVAL as i64);
            self.or_slow(is_ref, slow);
            let uv = self.b.ins().load(I64, self.meta, self.cl, slot + V_PAYLOAD);
            let target = self
                .b
                .ins()
                .load(I64, self.meta, uv, offset_of!(UpVal, v) as i32);
            let stack = self.stack;
            if let Some((payload, meta)) = self.load_as(want, target, 0, stack, slow) {
                self.finish_exit(slow, pc);
                self.write(a, payload, meta);
                return;
            }
            let payload = self.b.ins().load(I64, self.stack, target, V_PAYLOAD);
            let whole = self.b.ins().load(I64, self.stack, target, V_META);
            self.finish_exit(slow, pc);
            self.write_loaded(a, payload, whole);
            return;
        }
        let fixed = MemFlagsData::trusted().with_readonly(true);
        let cl = self.cl;
        if let Some((payload, meta)) = self.load_as(want, cl, slot, fixed, slow) {
            self.finish_exit(slow, pc);
            self.write(a, payload, meta);
            return;
        }
        let payload = self.b.ins().load(I64, fixed, cl, slot + V_PAYLOAD);
        let whole = self.b.ins().load(I64, fixed, cl, slot + V_META);
        let tag = self.tag_of(Meta::Whole(whole));
        let value = self
            .b
            .ins()
            .icmp_imm_s(IntCC::NotEqual, tag, T_UPVAL as i64);
        self.or_slow(value, slow);
        self.finish_exit(slow, pc);
        self.write_loaded(a, payload, whole);
    }

    fn setupval(&mut self, a: u32, b: u32) {
        let slot = self.upvalue_slot(b);
        let uv = self.b.ins().load(I64, self.meta, self.cl, slot + V_PAYLOAD);
        let target = self
            .b
            .ins()
            .load(I64, self.meta, uv, offset_of!(UpVal, v) as i32);
        let (payload, meta) = self.read(a);
        let stack = self.stack;
        self.store_value(payload, meta, target, 0, stack);
        self.barrier_leaving(uv, target, payload, meta, self.pc + 1);
    }

    fn store_value(&mut self, payload: Payload, meta: Meta, ptr: V, off: i32, mem: MemFlagsData) {
        self.store_payload(payload, ptr, off, mem);
        if !matches!(payload, Payload::V(_)) {
            self.store_meta(meta, ptr, off, mem);
        }
    }

    fn barrier(&mut self, object: V, slot: V, payload: Payload, meta: Meta) {
        if let Meta::Tag(tag) = meta
            && tag < T_STRING
        {
            return;
        }
        let tag = self.tag_of(meta);
        let collectable =
            self.b
                .ins()
                .icmp_imm_s(IntCC::UnsignedGreaterThanOrEqual, tag, T_STRING as i64);
        let marked = self
            .b
            .ins()
            .load(I8, self.meta, object, offset_of!(GcHeader, marked) as i32);
        let age = self
            .b
            .ins()
            .band_imm_s(marked, (OLD_BIT | TOUCHED_BIT) as i64);
        let old = self.b.ins().icmp_imm_s(IntCC::Equal, age, OLD_BIT as i64);
        let due = self.b.ins().band(collectable, old);
        let cold = self.b.create_block();
        let cont = self.b.create_block();
        self.b.ins().brif(due, cold, &[], cont, &[]);
        self.b.seal_block(cold);
        self.b.set_cold_block(cold);
        self.b.switch_to_block(cold);
        let value = self.payload_i(payload);
        let value_marked =
            self.b
                .ins()
                .load(I8, self.meta, value, offset_of!(GcHeader, marked) as i32);
        let settled = self
            .b
            .ins()
            .band_imm_s(value_marked, (OLD_BIT | FIXED_BIT) as i64);
        let call = self.b.create_block();
        self.b.set_cold_block(call);
        self.b.ins().brif(settled, cont, &[], call, &[]);
        self.b.seal_block(call);
        self.b.switch_to_block(call);
        let callee = self.iconst(helpers::barrier as *const () as usize as i64);
        self.b
            .ins()
            .call_indirect(self.sigs.barrier, callee, &[self.l, object, slot]);
        self.b.ins().jump(cont, &[]);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
    }

    fn barrier_leaving(&mut self, object: V, slot: V, payload: Payload, meta: Meta, next: usize) {
        if let Meta::Tag(tag) = meta
            && tag < T_STRING
        {
            return;
        }
        let tag = self.tag_of(meta);
        let collectable =
            self.b
                .ins()
                .icmp_imm_s(IntCC::UnsignedGreaterThanOrEqual, tag, T_STRING as i64);
        let marked = self
            .b
            .ins()
            .load(I8, self.meta, object, offset_of!(GcHeader, marked) as i32);
        let age = self
            .b
            .ins()
            .band_imm_s(marked, (OLD_BIT | TOUCHED_BIT) as i64);
        let old = self.b.ins().icmp_imm_s(IntCC::Equal, age, OLD_BIT as i64);
        let due = self.b.ins().band(collectable, old);
        let (cold, cont, call) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.ins().brif(due, cold, &[], cont, &[]);
        self.b.seal_block(cold);
        self.b.set_cold_block(cold);
        self.b.switch_to_block(cold);
        let value = self.payload_i(payload);
        let value_marked =
            self.b
                .ins()
                .load(I8, self.meta, value, offset_of!(GcHeader, marked) as i32);
        let settled = self
            .b
            .ins()
            .band_imm_s(value_marked, (OLD_BIT | FIXED_BIT) as i64);
        self.b.set_cold_block(call);
        self.b.ins().brif(settled, cont, &[], call, &[]);
        self.b.seal_block(call);
        self.b.switch_to_block(call);
        let callee = self.iconst(helpers::barrier as *const () as usize as i64);
        self.b
            .ins()
            .call_indirect(self.sigs.barrier, callee, &[self.l, object, slot]);
        self.leave_at(next);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
    }

    fn leave_at(&mut self, to: usize) {
        self.write_back_live(to);
        self.set_savedpc(to);
        let frame = self.b.ins().iconst(I32, helpers::EXIT_FRAME as i64);
        self.b.ins().jump(self.ret_block, &[BlockArg::Value(frame)]);
    }

    fn finish_exit(&mut self, slow: Block, pc: usize) {
        let cont = self.b.create_block();
        self.b.ins().jump(cont, &[]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.side_exit(pc);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
    }

    fn hinted_node(&mut self, h: V, pc: usize, baked: bool) -> V {
        let nodes = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, node) as i32);
        let mask = self
            .b
            .ins()
            .load(I8, self.meta, h, offset_of!(Table, nodemask8) as i32);
        let slot = if baked {
            let hint = insn_c(self.code[pc]);
            if hint == 0 {
                return nodes;
            }
            self.b.ins().band_imm_s(mask, hint as i64)
        } else {
            let hint_at = self.code_address(pc);
            let hint = self.b.ins().load(I8, self.meta, hint_at, 3);
            self.b.ins().band(mask, hint)
        };
        let slot = self.b.ins().uextend(I64, slot);
        let offset = self.b.ins().ishl_imm_s(slot, NODE_LOG2);
        self.b.ins().iadd(nodes, offset)
    }

    fn expect_node(&mut self, n: V, kv: u32, slow: Block) -> V {
        self.expect_key(n, kv, slow);
        let whole = self
            .b
            .ins()
            .load(I64, self.data, n, offset_of!(LuaNode, val) as i32 + V_META);
        let tag = self.tag_of(Meta::Whole(whole));
        let present = self.b.ins().icmp_imm_s(IntCC::NotEqual, tag, T_NIL as i64);

        self.or_slow(present, slow);
        whole
    }

    fn expect_key(&mut self, n: V, kv: u32, slow: Block) {
        let key_off = offset_of!(LuaNode, key) as i32;
        let key = self
            .b
            .ins()
            .load(I64, self.meta, n, key_off + offset_of!(TKey, v) as i32);
        let wanted = unsafe { (*self.k.add(kv as usize)).v } as i64;
        let same = self.b.ins().icmp_imm_s(IntCC::Equal, key, wanted);
        self.or_slow(same, slow);
        let tt = self.b.ins().load(
            I32,
            self.meta,
            n,
            key_off + offset_of!(TKey, tt_next) as i32,
        );
        let tt = self.b.ins().band_imm_s(tt, 0xf);
        let is_string = self.b.ins().icmp_imm_s(IntCC::Equal, tt, T_STRING as i64);
        self.or_slow(is_string, slow);
    }

    fn merge_block(&mut self, results: usize, pc: usize) -> Merge {
        let block = self.b.create_block();
        for _ in 0..results {
            self.b.append_block_param(block, I64);
        }
        let live = self.analysis.live[pc];
        let mut held: Vec<u32> = (0..self.src.maxstacksize as u32)
            .filter(|&r| {
                live.has(r)
                    && (self.regs[r as usize].payload != Payload::Unknown
                        || matches!(self.regs[r as usize].meta, Meta::Whole(_)))
            })
            .collect();
        if held.len() > MAX_CARRIED {
            held.sort_by_key(|&r| std::cmp::Reverse(self.regs[r as usize].touched));
            let base = self.base();
            for &r in &held[MAX_CARRIED..] {
                let reg = self.regs[r as usize];
                self.write_back(r, reg, base);
                let reg = &mut self.regs[r as usize];
                reg.payload = Payload::Unknown;
                reg.payload_dirty = false;
                reg.whole_dirty = false;
                match reg.meta {
                    Meta::Tag(tag) => reg.mem_tag = Some(tag),
                    _ => {
                        reg.meta = Meta::Unknown;
                        reg.mem_tag = None;
                    }
                }
            }
            held.truncate(MAX_CARRIED);
            held.sort_unstable();
        }
        let mut carried = Vec::new();
        for r in held {
            let reg = self.regs[r as usize];
            match reg.payload {
                Payload::F(v) | Payload::I(v) | Payload::V(v) => {
                    let ty = self.b.func.dfg.value_type(v);
                    self.b.append_block_param(block, ty);
                    carried.push((r, Carried::Payload(ty), v));
                }
                Payload::U(v) => {
                    self.b.append_block_param(block, I32);
                    carried.push((r, Carried::Uint, v));
                }
                Payload::Int(v, bits) => {
                    self.b.append_block_param(block, I64);
                    carried.push((r, Carried::Int(bits), v));
                }
                Payload::Unknown => {}
            }
            if let Meta::Whole(v) = reg.meta {
                self.b.append_block_param(block, I64);
                carried.push((r, Carried::Whole, v));
            }
        }
        Merge {
            block,
            results,
            carried,
        }
    }

    fn jump_merge(&mut self, merge: &Merge, results: &[V]) {
        let mut args: Vec<BlockArg> = results.iter().map(|&v| BlockArg::Value(v)).collect();
        args.extend(merge.carried.iter().map(|&(_, _, v)| BlockArg::Value(v)));
        self.b.ins().jump(merge.block, &args);
    }

    fn reload_into_merge(&mut self, merge: &Merge, results: &[V]) {
        let base = self.base();
        let mut args: Vec<BlockArg> = results.iter().map(|&v| BlockArg::Value(v)).collect();
        for &(r, kind, _) in &merge.carried {
            let v = match kind {
                Carried::Payload(F32X4) => self.load_vector(base, Self::off(r)),
                Carried::Payload(ty) => {
                    self.b
                        .ins()
                        .load(ty, self.stack, base, Self::off(r) + V_PAYLOAD)
                }
                Carried::Uint => {
                    let n = self
                        .b
                        .ins()
                        .load(F64, self.stack, base, Self::off(r) + V_PAYLOAD);
                    self.to_u32(n)
                }
                Carried::Int(_) => {
                    let n = self
                        .b
                        .ins()
                        .load(F64, self.stack, base, Self::off(r) + V_PAYLOAD);
                    self.b.ins().fcvt_to_sint_sat(I64, n)
                }
                Carried::Whole => self
                    .b
                    .ins()
                    .load(I64, self.stack, base, Self::off(r) + V_META),
            };
            args.push(BlockArg::Value(v));
        }
        self.b.ins().jump(merge.block, &args);
    }

    fn enter_merge(&mut self, merge: Merge, pc: usize) -> Vec<V> {
        self.b.seal_block(merge.block);
        self.b.switch_to_block(merge.block);
        let params = self.b.block_params(merge.block).to_vec();
        for (i, &(r, kind, _)) in merge.carried.iter().enumerate() {
            let v = params[merge.results + i];
            let reg = &mut self.regs[r as usize];
            match kind {
                Carried::Payload(_) => {
                    reg.payload = match reg.payload {
                        Payload::F(_) => Payload::F(v),
                        Payload::I(_) => Payload::I(v),
                        _ => Payload::V(v),
                    }
                }
                Carried::Uint => reg.payload = Payload::U(v),
                Carried::Int(bits) => reg.payload = Payload::Int(v, bits),
                Carried::Whole => reg.meta = Meta::Whole(v),
            }
        }
        let live = self.analysis.live[pc];
        for r in 0..self.src.maxstacksize as u32 {
            if !live.has(r) {
                self.regs[r as usize] = EMPTY;
            }
        }
        params[..merge.results].to_vec()
    }

    fn rejoin_read(&mut self, a: u32, merge: Merge, slow: Block, pc: usize, helper: Helper) {
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helper, pc);
        self.check(code);
        self.reload_base();
        let base = self.base();
        let payload = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_PAYLOAD);
        let whole = self
            .b
            .ins()
            .load(I64, self.stack, base, Self::off(a) + V_META);
        self.reload_into_merge(&merge, &[payload, whole]);
        let results = self.enter_merge(merge, pc);
        self.write_loaded(a, results[0], results[1]);
    }

    fn gettableks(&mut self, pc: usize, a: u32, b: u32, aux: u32) {
        match self.site(pc) {
            SITE_NUMBERS => {
                let h = self.table(b, pc);
                let want = self.first_use(pc + 2, a);
                let slow = self.b.create_block();
                let n = self.hinted_node(h, pc, true);
                let val = offset_of!(LuaNode, val) as i32;
                if want != FirstUse::Other {
                    self.expect_key(n, aux, slow);
                    let data = self.data;
                    let (payload, meta) = self.load_as(want, n, val, data, slow).unwrap();
                    self.finish_exit(slow, pc);
                    self.write(a, payload, meta);
                    return;
                }
                let whole = self.expect_node(n, aux, slow);
                let payload = self.b.ins().load(I64, self.data, n, val + V_PAYLOAD);
                self.finish_exit(slow, pc);
                self.write_loaded(a, payload, whole);
                return;
            }
            SITE_REJOIN => {}
            SITE_VECTORS => {
                let lane = (self.src.string_keys[aux as usize].1 | b' ').wrapping_sub(b'x');
                let v = self.vector(b, pc);
                let component = self.b.ins().extractlane(v, lane);
                let n = self.b.ins().fpromote(F64, component);
                self.write_number(a, n);
                return;
            }
            _ => {
                self.helper_writes(helpers::gettableks, pc, &[a]);
                return;
            }
        }
        let h = self.table(b, pc);
        let slow = self.b.create_block();
        let merge = self.merge_block(2, pc);
        let n = self.hinted_node(h, pc, false);
        let inherited = self.b.create_block();
        let whole = self.expect_node(n, aux, inherited);
        let payload = self.b.ins().load(
            I64,
            self.data,
            n,
            offset_of!(LuaNode, val) as i32 + V_PAYLOAD,
        );
        self.jump_merge(&merge, &[payload, whole]);
        self.b.seal_block(inherited);
        self.b.switch_to_block(inherited);
        let (kv, key_hash) = self.string_key(aux);
        self.not_own_key(h, kv, key_hash, slow);
        let (payload, whole) = self.inherited(h, aux, pc, slow);
        self.jump_merge(&merge, &[payload, whole]);
        self.rejoin_read(a, merge, slow, pc, helpers::gettableks);
    }

    fn rejoin_write(&mut self, merge: Merge, slow: Block, pc: usize, helper: Helper) {
        self.jump_merge(&merge, &[]);
        self.b.seal_block(slow);
        self.b.set_cold_block(slow);
        self.b.switch_to_block(slow);
        self.write_back_live(pc);
        self.forget_dirty_tags();
        let code = self.call_helper(helper, pc);
        self.check(code);
        self.reload_base();
        self.reload_into_merge(&merge, &[]);
        self.enter_merge(merge, pc);
    }

    fn writable(&mut self, h: V) -> V {
        let readonly = self
            .b
            .ins()
            .load(I8, self.meta, h, offset_of!(Table, readonly) as i32);
        self.b.ins().icmp_imm_s(IntCC::Equal, readonly, 0)
    }

    fn settableks(&mut self, pc: usize, a: u32, b: u32, aux: u32) {
        if self.site(pc) == SITE_NUMBERS {
            let h = self.table(b, pc);
            let (payload, meta) = self.read(a);
            let slow = self.b.create_block();
            let n = self.hinted_node(h, pc, true);
            self.expect_node(n, aux, slow);
            let writable = self.writable(h);
            self.or_slow(writable, slow);
            let data = self.data;
            self.store_value(payload, meta, n, offset_of!(LuaNode, val) as i32, data);
            self.barrier_leaving(h, n, payload, meta, pc + 2);
            self.finish_exit(slow, pc);
            return;
        }
        if self.site(pc) != SITE_REJOIN {
            self.helper_writes(helpers::settableks, pc, &[]);
            return;
        }
        let h = self.table(b, pc);
        let (payload, meta) = self.read(a);
        let slow = self.b.create_block();
        let merge = self.merge_block(0, pc);
        let n = self.hinted_node(h, pc, false);
        self.expect_node(n, aux, slow);
        let writable = self.writable(h);
        self.or_slow(writable, slow);
        let data = self.data;
        self.store_value(payload, meta, n, offset_of!(LuaNode, val) as i32, data);
        self.barrier(h, n, payload, meta);
        self.rejoin_write(merge, slow, pc, helpers::settableks);
    }

    fn array_slot(&mut self, h: V, index: V, slow: Block) -> V {
        let size = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
        let size = self.b.ins().uextend(I64, size);
        let in_range = self.b.ins().icmp(IntCC::UnsignedLessThan, index, size);
        self.or_slow(in_range, slow);
        let bare = self.no_metatable(h);
        self.or_slow(bare, slow);
        let array = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
        let offset = self
            .b
            .ins()
            .ishl_imm_s(index, VSIZE.trailing_zeros() as i64);
        self.b.ins().iadd(array, offset)
    }

    fn in_array(&mut self, h: V, zero_based: V) -> (V, V) {
        let size = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
        let in_range = self.b.ins().icmp(IntCC::UnsignedLessThan, zero_based, size);
        let array = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
        (in_range, array)
    }

    fn array_address(&mut self, array: V, zero_based: V) -> V {
        let index = self.b.ins().uextend(I64, zero_based);
        let offset = self
            .b
            .ins()
            .ishl_imm_s(index, VSIZE.trailing_zeros() as i64);
        self.b.ins().iadd(array, offset)
    }

    fn no_metatable(&mut self, h: V) -> V {
        let mt = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, metatable) as i32);
        self.b.ins().icmp_imm_s(IntCC::Equal, mt, 0)
    }

    fn read_slot_checked(&mut self, h: V, slot: V, merge: &Merge, slow: Block) {
        let payload = self.b.ins().load(I64, self.data, slot, V_PAYLOAD);
        let whole = self.b.ins().load(I64, self.data, slot, V_META);
        let tag = self.tag_of(Meta::Whole(whole));
        let (empty, found) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(tag, found, &[], empty, &[]);
        self.b.seal_block(found);
        self.b.seal_block(empty);
        self.b.switch_to_block(empty);
        let bare = self.no_metatable(h);
        self.or_slow(bare, slow);
        self.jump_merge(merge, &[payload, whole]);
        self.b.switch_to_block(found);
        self.jump_merge(merge, &[payload, whole]);
    }

    fn first_use(&self, from: usize, r: u32) -> FirstUse {
        let mut pc = from;
        for _ in 0..16 {
            if pc >= self.code.len() || self.analysis.leader[pc] {
                return FirstUse::Other;
            }
            let insn = self.code[pc];
            let op = insn_op(insn);
            let (a, b, c) = (insn_a(insn), insn_b(insn), insn_c(insn));
            let aux = self.code.get(pc + 1).copied().unwrap_or(0);
            let plain = self.site(pc) == SITE_NUMBERS;
            let table_site = speculates(self.site(pc));
            match op {
                LOP_ADD | LOP_SUB | LOP_MUL | LOP_DIV | LOP_MOD | LOP_POW | LOP_IDIV
                    if b == r || c == r =>
                {
                    return if plain {
                        FirstUse::Number
                    } else {
                        FirstUse::Other
                    };
                }
                LOP_ADDK | LOP_SUBK | LOP_MULK | LOP_DIVK | LOP_MODK | LOP_POWK | LOP_IDIVK
                | LOP_MINUS
                    if b == r =>
                {
                    return if plain {
                        FirstUse::Number
                    } else {
                        FirstUse::Other
                    };
                }
                LOP_SUBRK | LOP_DIVRK if c == r => {
                    return if plain {
                        FirstUse::Number
                    } else {
                        FirstUse::Other
                    };
                }
                LOP_GETTABLE | LOP_SETTABLE if c == r && b != r => {
                    return if table_site {
                        FirstUse::Number
                    } else {
                        FirstUse::Other
                    };
                }
                LOP_GETTABLE | LOP_GETTABLEKS | LOP_GETTABLEN if b == r => {
                    return if table_site {
                        FirstUse::Table
                    } else {
                        FirstUse::Other
                    };
                }
                LOP_SETTABLE | LOP_SETTABLEKS | LOP_SETTABLEN if b == r && a != r => {
                    return if table_site {
                        FirstUse::Table
                    } else {
                        FirstUse::Other
                    };
                }
                LOP_CALL if a == r => return FirstUse::Function,
                LOP_JUMP | LOP_JUMPBACK | LOP_JUMPX | LOP_RETURN => return FirstUse::Other,
                LOP_JUMPIFLE | LOP_JUMPIFLT | LOP_JUMPIFNOTLE | LOP_JUMPIFNOTLT
                    if a == r || aux == r =>
                {
                    return if plain {
                        FirstUse::Number
                    } else {
                        FirstUse::Other
                    };
                }
                _ => {}
            }
            let (reads, writes) = reads_writes(
                self.code,
                &self.src.k,
                &self.src.sites,
                &self.analysis.multret_args,
                pc,
            );
            if reads.has(r) || writes.has(r) || is_jump(op) || op == LOP_CALL || !translated(op) {
                return FirstUse::Other;
            }
            pc += op_length(op);
        }
        FirstUse::Other
    }

    fn load_as(
        &mut self,
        want: FirstUse,
        slot: V,
        offset: i32,
        mem: MemFlagsData,
        slow: Block,
    ) -> Option<(Payload, Meta)> {
        let tag = match want {
            FirstUse::Other => return None,
            FirstUse::Number => T_NUMBER,
            FirstUse::Table => T_TABLE,
            FirstUse::Function => T_FUNCTION,
        };
        let actual = self.b.ins().load(I32, mem, slot, offset + V_TAG);
        let ok = self.b.ins().icmp_imm_s(IntCC::Equal, actual, tag as i64);
        self.or_slow(ok, slow);
        Some(if tag == T_NUMBER {
            (
                Payload::F(self.b.ins().load(F64, mem, slot, offset + V_PAYLOAD)),
                Meta::Tag(tag),
            )
        } else {
            (
                Payload::I(self.b.ins().load(I64, mem, slot, offset + V_PAYLOAD)),
                Meta::Tag(tag),
            )
        })
    }

    fn table_and_key(&mut self, b: u32, c: u32) -> ((Payload, Meta), Payload, Meta) {
        let table = self.read(b);
        let (key, key_meta) = self.read(c);
        (table, key, key_meta)
    }

    fn checked_table(&mut self, (table, meta): (Payload, Meta), slow: Block) -> V {
        if meta != Meta::Tag(T_TABLE) {
            let tag = self.tag_of(meta);
            let ok = self.b.ins().icmp_imm_s(IntCC::Equal, tag, T_TABLE as i64);
            self.or_slow(ok, slow);
        }
        self.payload_i(table)
    }

    fn find_slot(&mut self, h: V, key: Payload, key_meta: Meta) -> V {
        let payload = self.payload_i(key);
        let whole = self.whole_of(key, key_meta);
        let callee = self.iconst(helpers::table_find as *const () as usize as i64);
        let call = self
            .b
            .ins()
            .call_indirect(self.sigs.table_find, callee, &[h, payload, whole]);
        self.b.inst_results(call)[0]
    }

    fn found_slot_into(&mut self, h: V, key: Payload, key_meta: Meta, merge: &Merge, slow: Block) {
        let slot = self.find_slot(h, key, key_meta);
        self.read_slot_checked(h, slot, merge, slow);
    }

    fn store_found(
        &mut self,
        h: V,
        key: Payload,
        key_meta: Meta,
        payload: Payload,
        meta: Meta,
        slow: Block,
    ) {
        let slot = self.find_slot(h, key, key_meta);
        let old = self.b.ins().load(I32, self.data, slot, V_TAG);
        self.or_slow(old, slow);
        self.store_array(h, slot, payload, meta, slow);
    }

    fn read_slot_guarded(&mut self, h: V, slot: V, slow: Block) -> (V, V) {
        let payload = self.b.ins().load(I64, self.data, slot, V_PAYLOAD);
        let whole = self.b.ins().load(I64, self.data, slot, V_META);
        let tag = self.tag_of(Meta::Whole(whole));
        let (empty, found) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(empty);
        self.b.ins().brif(tag, found, &[], empty, &[]);
        self.b.seal_block(empty);
        self.b.switch_to_block(empty);
        let bare = self.no_metatable(h);
        self.b.ins().brif(bare, found, &[], slow, &[]);
        self.b.seal_block(found);
        self.b.switch_to_block(found);
        (payload, whole)
    }

    fn gettable(&mut self, pc: usize, a: u32, b: u32, c: u32) {
        if self.site(pc) == SITE_NUMBERS {
            let h = self.table(b, pc);
            let index = self.index(c, pc);
            let slow = self.b.create_block();
            let size = self
                .b
                .ins()
                .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
            let size = self.b.ins().uextend(I64, size);
            let in_range = self.b.ins().icmp(IntCC::UnsignedLessThan, index, size);
            self.or_slow(in_range, slow);
            let array = self
                .b
                .ins()
                .load(I64, self.meta, h, offset_of!(Table, array) as i32);
            let offset = self
                .b
                .ins()
                .ishl_imm_s(index, VSIZE.trailing_zeros() as i64);
            let slot = self.b.ins().iadd(array, offset);
            let want = self.first_use(pc + 1, a);
            let data = self.data;
            if let Some((payload, meta)) = self.load_as(want, slot, 0, data, slow) {
                self.finish_exit(slow, pc);
                self.write(a, payload, meta);
                return;
            }
            let (payload, whole) = self.read_slot_guarded(h, slot, slow);
            self.finish_exit(slow, pc);
            self.write_loaded(a, payload, whole);
            return;
        }
        if self.site(pc) != SITE_REJOIN {
            let (h, key, key_meta) = self.table_and_key(b, c);
            let slow = self.b.create_block();
            let merge = self.merge_block(2, pc);
            let h = self.checked_table(h, slow);
            self.found_slot_into(h, key, key_meta, &merge, slow);
            self.rejoin_read(a, merge, slow, pc, helpers::gettable);
            return;
        }
        let h = self.table(b, pc);
        let index = self.index(c, pc);
        let (key, _) = self.read(c);
        let slow = self.b.create_block();
        let merge = self.merge_block(2, pc);
        let size = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
        let size = self.b.ins().uextend(I64, size);
        let in_range = self.b.ins().icmp(IntCC::UnsignedLessThan, index, size);
        let (hit, miss) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(in_range, hit, &[], miss, &[]);
        self.b.seal_block(hit);
        self.b.seal_block(miss);
        self.b.switch_to_block(hit);
        let array = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
        let offset = self
            .b
            .ins()
            .ishl_imm_s(index, VSIZE.trailing_zeros() as i64);
        let slot = self.b.ins().iadd(array, offset);
        self.read_slot_checked(h, slot, &merge, slow);
        self.b.switch_to_block(miss);
        self.found_slot_into(h, key, Meta::Tag(T_NUMBER), &merge, slow);
        self.rejoin_read(a, merge, slow, pc, helpers::gettable);
    }

    fn settable(&mut self, pc: usize, a: u32, b: u32, c: u32) {
        if self.site(pc) == SITE_NUMBERS {
            let h = self.table(b, pc);
            let index = self.index(c, pc);
            let (payload, meta) = self.read(a);
            let slow = self.b.create_block();
            let slot = self.array_slot(h, index, slow);
            let writable = self.writable(h);
            self.or_slow(writable, slow);
            let data = self.data;
            self.store_value(payload, meta, slot, 0, data);
            self.barrier_leaving(h, slot, payload, meta, pc + 1);
            self.finish_exit(slow, pc);
            return;
        }
        if self.site(pc) != SITE_REJOIN {
            let (h, key, key_meta) = self.table_and_key(b, c);
            let (payload, meta) = self.read(a);
            let slow = self.b.create_block();
            let merge = self.merge_block(0, pc);
            let h = self.checked_table(h, slow);
            self.store_found(h, key, key_meta, payload, meta, slow);
            self.rejoin_write(merge, slow, pc, helpers::settable);
            return;
        }
        let h = self.table(b, pc);
        let index = self.index(c, pc);
        let (key, _) = self.read(c);
        let (payload, meta) = self.read(a);
        let slow = self.b.create_block();
        let merge = self.merge_block(0, pc);
        let size = self
            .b
            .ins()
            .load(I32, self.meta, h, offset_of!(Table, sizearray) as i32);
        let size = self.b.ins().uextend(I64, size);
        let in_range = self.b.ins().icmp(IntCC::UnsignedLessThan, index, size);
        let (hit, miss) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(in_range, hit, &[], miss, &[]);
        self.b.seal_block(hit);
        self.b.seal_block(miss);
        self.b.switch_to_block(hit);
        let bare = self.no_metatable(h);
        self.or_slow(bare, slow);
        let array = self
            .b
            .ins()
            .load(I64, self.meta, h, offset_of!(Table, array) as i32);
        let offset = self
            .b
            .ins()
            .ishl_imm_s(index, VSIZE.trailing_zeros() as i64);
        let slot = self.b.ins().iadd(array, offset);
        self.store_array(h, slot, payload, meta, slow);
        self.jump_merge(&merge, &[]);
        self.b.switch_to_block(miss);
        self.store_found(h, key, Meta::Tag(T_NUMBER), payload, meta, slow);
        self.rejoin_write(merge, slow, pc, helpers::settable);
    }

    fn store_array(&mut self, h: V, slot: V, payload: Payload, meta: Meta, slow: Block) {
        let writable = self.writable(h);
        let cont = self.b.create_block();
        self.b.ins().brif(writable, cont, &[], slow, &[]);
        self.b.seal_block(cont);
        self.b.switch_to_block(cont);
        let data = self.data;
        self.store_value(payload, meta, slot, 0, data);
        self.barrier(h, slot, payload, meta);
    }

    fn fixed_slot(&mut self, h: V, index: u32, slow: Block) -> V {
        let zero_based = self.b.ins().iconst(I32, index as i64);
        let (in_range, array) = self.in_array(h, zero_based);
        self.or_slow(in_range, slow);
        let bare = self.no_metatable(h);
        self.or_slow(bare, slow);
        self.b.ins().iadd_imm_s(array, index as i64 * VSIZE as i64)
    }

    fn gettablen(&mut self, pc: usize, a: u32, b: u32, c: u32) {
        if self.site(pc) == SITE_NUMBERS {
            let h = self.table(b, pc);
            let slow = self.b.create_block();
            let zero_based = self.b.ins().iconst(I32, c as i64);
            let (in_range, array) = self.in_array(h, zero_based);
            self.or_slow(in_range, slow);
            let slot = self.b.ins().iadd_imm_s(array, c as i64 * VSIZE as i64);
            let want = self.first_use(pc + 1, a);
            let data = self.data;
            if let Some((payload, meta)) = self.load_as(want, slot, 0, data, slow) {
                self.finish_exit(slow, pc);
                self.write(a, payload, meta);
                return;
            }
            let (payload, whole) = self.read_slot_guarded(h, slot, slow);
            self.finish_exit(slow, pc);
            self.write_loaded(a, payload, whole);
            return;
        }
        if self.site(pc) != SITE_REJOIN {
            self.helper_writes(helpers::gettablen, pc, &[a]);
            return;
        }
        let h = self.table(b, pc);
        let slow = self.b.create_block();
        let merge = self.merge_block(2, pc);
        let zero_based = self.b.ins().iconst(I32, c as i64);
        let (in_range, array) = self.in_array(h, zero_based);
        self.or_slow(in_range, slow);
        let slot = self.b.ins().iadd_imm_s(array, c as i64 * VSIZE as i64);
        self.read_slot_checked(h, slot, &merge, slow);
        self.rejoin_read(a, merge, slow, pc, helpers::gettablen);
    }

    fn settablen(&mut self, pc: usize, a: u32, b: u32, c: u32) {
        if self.site(pc) == SITE_NUMBERS {
            let h = self.table(b, pc);
            let (payload, meta) = self.read(a);
            let slow = self.b.create_block();
            let slot = self.fixed_slot(h, c, slow);
            let writable = self.writable(h);
            self.or_slow(writable, slow);
            let data = self.data;
            self.store_value(payload, meta, slot, 0, data);
            self.barrier_leaving(h, slot, payload, meta, pc + 1);
            self.finish_exit(slow, pc);
            return;
        }
        if self.site(pc) != SITE_REJOIN {
            self.helper_writes(helpers::settablen, pc, &[]);
            return;
        }
        let h = self.table(b, pc);
        let (payload, meta) = self.read(a);
        let slow = self.b.create_block();
        let merge = self.merge_block(0, pc);
        let slot = self.fixed_slot(h, c, slow);
        self.store_array(h, slot, payload, meta, slow);
        self.rejoin_write(merge, slow, pc, helpers::settablen);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum FirstUse {
    Number,
    Table,
    Function,
    Other,
}

struct Merge {
    block: Block,
    results: usize,
    carried: Vec<(u32, Carried, V)>,
}

#[derive(Clone, Copy)]
enum Carried {
    Payload(Type),
    Uint,
    Int(u8),
    Whole,
}

enum Next {
    Fall,
    At(usize),
    Ended,
}
