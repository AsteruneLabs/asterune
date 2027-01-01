use crate::VResult;
use crate::builtins;
use crate::bytecode::*;
use crate::func;
use crate::ldo;
use crate::object::*;
use crate::state::*;
use crate::tm::*;
use crate::value::*;
use crate::vm;
use crate::{Status, gc, table};

pub const CONTINUE: u32 = 0;
pub const EXIT_FRAME: u32 = 1;
pub const EXIT_DONE: u32 = 2;
pub const ALTERNATE: u32 = 3;
pub const EXIT_STEP: u32 = 4;
pub const EXIT_ENTRY: u32 = 5;
pub const EXIT_RETURN: u32 = 6;
pub const EXIT_ERROR: u32 = 0x100;
const EXIT_PANIC: u32 = 0x200;

/// Byte validation and packing were emitted by the native caller. This uses
/// the ordinary builtin result protocol and leaves GC to the caller/fallback.
pub unsafe extern "C" fn string_char(l: *mut State, res: *mut Value, bytes: u64, len: u32) -> i32 {
    unsafe {
        if gc::needs_gc(l) {
            return -1;
        }
        let bytes = bytes.to_le_bytes();
        match crate::string::new_lstr(l, &bytes[..len as usize]) {
            Ok(s) => {
                *res = Value::string(s);
                1
            }
            Err(status) => builtins::DIRECT_ERROR | status as i32,
        }
    }
}

thread_local! {
    static PANIC: std::cell::Cell<Option<Box<dyn std::any::Any + Send>>> = const { std::cell::Cell::new(None) };
}

pub fn error_status(code: u32) -> Status {
    if code == EXIT_PANIC {
        std::panic::resume_unwind(PANIC.take().expect("native helper panicked"));
    }
    match (code & 0xff) as u8 {
        3 => Status::Syntax,
        4 => Status::Mem,
        5 => Status::ErrErr,
        _ => Status::Run,
    }
}

#[inline(always)]
fn guard(l: *mut State, f: impl FnOnce() -> VResult<u32>) -> u32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> VResult<u32> {
        let code = f()?;
        unsafe {
            if code != EXIT_DONE && gc::needs_gc(l) {
                std::hint::cold_path();
                gc::step(l, true);
            }
        }
        Ok(code)
    })) {
        Ok(Ok(code)) => code,
        Ok(Err(status)) => EXIT_ERROR | status as u32,
        Err(payload) => match payload.downcast::<ldo::LuaThrow>() {
            Ok(thrown) => EXIT_ERROR | thrown.0 as u32,
            Err(payload) => {
                PANIC.set(Some(payload));
                EXIT_PANIC
            }
        },
    }
}

#[inline(always)]
unsafe fn patch_slot(code: *const u32, slot: i32) {
    unsafe {
        let p = code as *mut u32;
        *p = ((slot as u8 as u32) << 24) | (0x00ff_ffff & *p);
    }
}

#[inline(always)]
unsafe fn set_pc(l: *mut State, pc: u32) {
    unsafe {
        let ci = (*l).ci;
        (*ci).savedpc = (*(*ci).p).code.as_ptr().add(pc as usize);
    }
}

pub unsafe extern "C" fn step(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc);
        Ok(if vm::step(l)? { EXIT_DONE } else { CONTINUE })
    })
}

pub unsafe extern "C" fn safepoint(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        if vm::interrupt_at(l, pc)? {
            return Ok(EXIT_DONE);
        }
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn call(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe { vm::native_call(l, pc) })
}

pub unsafe extern "C" fn ret(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe { vm::native_return(l, pc) })
}

pub unsafe extern "C" fn fastcall(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        let ci = (*l).ci;
        let code = (*(*ci).p).code.as_ptr().add(pc as usize);
        let insn = *code;
        let op = insn_op(insn);
        set_pc(l, pc + op_length(op) as u32);
        let cl = curr_func(l);
        let base = (*l).base;
        let bfid = insn_a(insn) as usize;
        let call = *code.add(insn_c(insn) as usize + 1);
        let ra = base.add(insn_a(call) as usize);
        let nresults = insn_c(call) as i32 - 1;
        if (*(*cl).env).safeenv == 0 {
            return Ok(ALTERNATE);
        }
        let Some(f) = builtins::FASTCALLS[bfid] else {
            return Ok(ALTERNATE);
        };
        let k = (*(*ci).p).k.as_ptr();
        let aux = if op == LOP_FASTCALL || op == LOP_FASTCALL1 {
            0
        } else {
            *code.add(1)
        };
        let arg1 = base.add(insn_b(insn) as usize);
        let (arg1, args, nparams) = match op {
            LOP_FASTCALL => {
                let nparams = insn_b(call) as i32 - 1;
                let nparams = if nparams == LUA_MULTRET {
                    (*l).top.offset_from(ra) as i32 - 1
                } else {
                    nparams
                };
                (ra.add(1), ra.add(2), nparams)
            }
            LOP_FASTCALL1 => (arg1, std::ptr::null_mut(), 1),
            LOP_FASTCALL2 => (arg1, base.add(aux as usize), 2),
            LOP_FASTCALL2K => (arg1, k.add(aux as usize) as *mut Value, 2),
            _ => {
                let top = (*l).top;
                *top = *base.add((aux & 0xff) as usize);
                *top.add(1) = *base.add(((aux >> 8) & 0xff) as usize);
                (arg1, top, 3)
            }
        };
        let n = f(l, ra, arg1, nresults, args, nparams)?;
        if n < 0 {
            return Ok(ALTERNATE);
        }
        if nresults == LUA_MULTRET {
            (*l).top = ra.add(n as usize);
        } else if op == LOP_FASTCALL {
            (*l).top = (*(*l).ci).top;
        }
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn collect(l: *mut State, _pc: u32) -> u32 {
    guard(l, || Ok(CONTINUE))
}

pub unsafe extern "C" fn forgloop(l: *mut State, pc: u32) -> u32 {
    unsafe {
        let ci = (*l).ci;
        let code = (*(*ci).p).code.as_ptr().add(pc as usize);
        let insn = *code;
        let aux = *code.add(1);
        let ra = (*l).base.add(insn_a(insn) as usize);
        if (*ra).is_nil() && (*ra.add(1)).tt == T_TABLE {
            let h = (*ra.add(1)).h();
            let mut index = (*ra.add(2)).v as u32;
            let sizearray = (*h).sizearray as u32;
            if (aux as i32) > 2 {
                for i in 2..aux as usize {
                    *ra.add(3 + i) = Value::NIL;
                }
            }
            if (aux as i32) < 0
                && (index >= sizearray || (*(*h).array.add(index as usize)).is_nil())
            {
                return ALTERNATE;
            }
            while index < sizearray {
                let e = (*h).array.add(index as usize);
                if !(*e).is_nil() {
                    *ra.add(2) = Value::light((index + 1) as usize as *mut _, LU_TAG_ITERATOR);
                    *ra.add(3) = Value::number((index + 1) as f64);
                    *ra.add(4) = *e;
                    return CONTINUE;
                }
                index += 1;
            }
            let sizenode = (*h).sizenode() as u32;
            while index.wrapping_sub(sizearray) < sizenode {
                let n = (*h).node.add((index - sizearray) as usize);
                if !(*n).val.is_nil() {
                    *ra.add(2) = Value::light((index + 1) as usize as *mut _, LU_TAG_ITERATOR);
                    *ra.add(3) = (*n).key.value();
                    *ra.add(4) = (*n).val;
                    return CONTINUE;
                }
                index += 1;
            }
            return ALTERNATE;
        }
    }
    guard(l, || unsafe {
        set_pc(l, pc);
        if vm::step(l)? {
            return Ok(EXIT_DONE);
        }
        let ci = (*l).ci;
        let now = (*ci).savedpc.offset_from((*(*ci).p).code.as_ptr()) as u32;
        Ok(if now == pc + 2 { ALTERNATE } else { CONTINUE })
    })
}

pub unsafe extern "C" fn equal(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let ci = (*l).ci;
        let code = (*(*ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let (ra, rb) = (
            base.add(insn_a(*code) as usize),
            base.add(*code.add(1) as usize),
        );
        let eq = match (*ra).tt {
            T_TABLE | T_USERDATA => vm::equalval(l, ra, rb)?,
            _ => (*ra).raw_equal(&*rb),
        };
        Ok(if eq { CONTINUE } else { ALTERNATE })
    })
}

pub unsafe extern "C" fn compare(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let code = (*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let (ra, rb) = (
            base.add(insn_a(*code) as usize),
            base.add(*code.add(1) as usize),
        );
        let le = matches!(insn_op(*code), LOP_JUMPIFLE | LOP_JUMPIFNOTLE);
        let result = if le {
            vm::lessequal(l, ra, rb)?
        } else {
            vm::lessthan(l, ra, rb)?
        };
        Ok(if result { CONTINUE } else { ALTERNATE })
    })
}

pub unsafe extern "C" fn string_less(a: *const LString, b: *const LString, or_equal: u64) -> u64 {
    unsafe {
        let order = vm::strcmp(a, b);
        (if or_equal != 0 {
            order.is_le()
        } else {
            order.is_lt()
        }) as u64
    }
}

pub unsafe extern "C" fn barrier(l: *mut State, o: *mut GcHeader, v: *const Value) {
    unsafe { gc::barrier(l, o, v) }
}

pub unsafe extern "C" fn remember(l: *mut State, o: *mut Table, _unused: *const Value) {
    unsafe { gc::barrier_fast(l, o) }
}

pub extern "C" fn pow(a: f64, b: f64) -> f64 {
    a.powf(b)
}

pub extern "C" fn math_atan2(a: f64, b: f64) -> f64 {
    a.atan2(b)
}

pub extern "C" fn math_fmod(a: f64, b: f64) -> f64 {
    a % b
}

pub unsafe extern "C" fn math_sincos(x: f64, out: *mut f64) {
    let (sin, cos) = x.sin_cos();
    unsafe {
        out.write(sin);
        out.add(1).write(cos);
    }
}

macro_rules! math_functions {
    ($($name:ident = $f:expr;)*) => {
        $(pub extern "C" fn $name(x: f64) -> f64 {
            let f: fn(f64) -> f64 = $f;
            f(x)
        })*
    };
}

math_functions! {
    math_acos = f64::acos;
    math_asin = f64::asin;
    math_atan = f64::atan;
    math_cos = f64::cos;
    math_cosh = f64::cosh;
    math_exp = f64::exp;
    math_log = f64::ln;
    math_log10 = f64::log10;
    math_round = f64::round;
    math_sin = f64::sin;
    math_sinh = f64::sinh;
    math_tan = f64::tan;
    math_tanh = f64::tanh;
}

pub unsafe extern "C" fn gettableks(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc);
        let ci = (*l).ci;
        let code = (*(*ci).p).code.as_ptr().add(pc as usize);
        let rb = (*l).base.add(insn_b(*code) as usize);
        if (*rb).tt == T_TABLE && (*(*rb).h()).metatable.is_null() {
            let h = (*rb).h();
            let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
            let res = table::getstr(h, (*key).ts());
            if res != table::nilobject() {
                let p = code as *mut u32;
                *p = ((table::gval2slot(h, res) as u8 as u32) << 24) | (0x00ff_ffff & *p);
            }
            *(*l).base.add(insn_a(*code) as usize) = *res;
            return Ok(CONTINUE);
        }
        if (*rb).tt == T_TABLE {
            let h = (*rb).h();
            let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
            set_pc(l, pc + 2);
            (*l).cachedslot = (insn_c(*code) & (*h).nodemask8 as u32) as i32;
            vm::gettable_str(l, rb, key, (*l).base.add(insn_a(*code) as usize))?;
            let p = code as *mut u32;
            *p = (((*l).cachedslot as u8 as u32) << 24) | (0x00ff_ffff & *p);
            return Ok(CONTINUE);
        }
        if (*rb).tt == T_USERDATA && !(*(*rb).u()).class.is_null() {
            let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
            set_pc(l, pc + 2);
            let ra = savestack(l, (*l).base.add(insn_a(*code) as usize));
            if vm::host_get(l, (*rb).u(), (*key).ts(), ra, code as *mut u32)? {
                return Ok(CONTINUE);
            }
        }
        set_pc(l, pc + 2);
        let ci = (*l).ci;
        let code = (*(*ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
        if (*rb).tt == T_VECTOR {
            let name = (*key).ts();
            let lane = ((*name).byte0() | b' ').wrapping_sub(b'x');
            if lane < 3 && (*name).len == 1 {
                *base.add(insn_a(*code) as usize) =
                    Value::number((*rb).vec()[lane as usize] as f64);
                return Ok(CONTINUE);
            }
        }
        vm::gettable(
            l,
            base.add(insn_b(*code) as usize),
            key,
            base.add(insn_a(*code) as usize),
        )?;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn arith(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let ci = (*l).ci;
        let insn = *(*(*ci).p).code.as_ptr().add(pc as usize);
        let op = insn_op(insn);
        let base = (*l).base;
        let k = (*(*ci).p).k.as_ptr();
        let reg = |r: u32| base.add(r as usize) as *const Value;
        let konst = |i: u32| k.add(i as usize);
        let (rb, rc, event) = match op {
            LOP_ADD => (reg(insn_b(insn)), reg(insn_c(insn)), TM_ADD),
            LOP_SUB => (reg(insn_b(insn)), reg(insn_c(insn)), TM_SUB),
            LOP_MUL => (reg(insn_b(insn)), reg(insn_c(insn)), TM_MUL),
            LOP_DIV => (reg(insn_b(insn)), reg(insn_c(insn)), TM_DIV),
            LOP_IDIV => (reg(insn_b(insn)), reg(insn_c(insn)), TM_IDIV),
            LOP_MOD => (reg(insn_b(insn)), reg(insn_c(insn)), TM_MOD),
            LOP_POW => (reg(insn_b(insn)), reg(insn_c(insn)), TM_POW),
            LOP_ADDK => (reg(insn_b(insn)), konst(insn_c(insn)), TM_ADD),
            LOP_SUBK => (reg(insn_b(insn)), konst(insn_c(insn)), TM_SUB),
            LOP_MULK => (reg(insn_b(insn)), konst(insn_c(insn)), TM_MUL),
            LOP_DIVK => (reg(insn_b(insn)), konst(insn_c(insn)), TM_DIV),
            LOP_IDIVK => (reg(insn_b(insn)), konst(insn_c(insn)), TM_IDIV),
            LOP_MODK => (reg(insn_b(insn)), konst(insn_c(insn)), TM_MOD),
            LOP_POWK => (reg(insn_b(insn)), konst(insn_c(insn)), TM_POW),
            LOP_SUBRK => (konst(insn_b(insn)), reg(insn_c(insn)), TM_SUB),
            LOP_DIVRK => (konst(insn_b(insn)), reg(insn_c(insn)), TM_DIV),
            _ => unreachable!("not arithmetic"),
        };
        vm::doarith(l, base.add(insn_a(insn) as usize), rb, rc, event)?;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn gettablen(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let insn = *(*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let index = (insn_c(insn) + 1) as i32;
        vm::gettable_num(
            l,
            base.add(insn_b(insn) as usize),
            index,
            base.add(insn_a(insn) as usize),
        )?;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn settablen(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let insn = *(*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let index = (insn_c(insn) + 1) as i32;
        let rb = base.add(insn_b(insn) as usize);
        let ra = base.add(insn_a(insn) as usize);
        if (*rb).tt == T_TABLE {
            let h = (*rb).h();
            if (*h).readonly == 0 && fastnotm((*h).metatable, TM_NEWINDEX) {
                let slot = table::setnum(l, h, (insn_c(insn) + 1) as i32)?;
                copy_value(slot, ra);
                gc::barrier_t(l, h, ra);
                return Ok(CONTINUE);
            }
        }
        vm::settable_num(l, rb, index, ra)?;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn settableks(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        let ci = (*l).ci;
        let code = (*(*ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let rb = base.add(insn_b(*code) as usize);
        if (*rb).tt == T_TABLE {
            let h = (*rb).h();
            let ra = base.add(insn_a(*code) as usize);
            let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
            set_pc(l, pc + 2);
            let slot = if fastnotm((*h).metatable, TM_NEWINDEX) && (*h).readonly == 0 {
                let res = table::setstr(l, h, (*key).ts())?;
                copy_value(res, ra);
                gc::barrier_t(l, h, ra);
                table::gval2slot(h, res)
            } else {
                (*l).cachedslot = (insn_c(*code) & (*h).nodemask8 as u32) as i32;
                vm::settable_str(l, rb, key, ra)?;
                (*l).cachedslot
            };
            patch_slot(code, slot);
            return Ok(CONTINUE);
        }
        if (*rb).tt == T_USERDATA && !(*(*rb).u()).class.is_null() {
            let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
            set_pc(l, pc + 2);
            if vm::host_set(
                l,
                (*rb).u(),
                (*key).ts(),
                base.add(insn_a(*code) as usize),
                code as *mut u32,
            )? {
                return Ok(CONTINUE);
            }
        }
        set_pc(l, pc + 2);
        let base = (*l).base;
        let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
        vm::settable(
            l,
            base.add(insn_b(*code) as usize),
            key,
            base.add(insn_a(*code) as usize),
        )?;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn table_find(h: *const Table, payload: u64, whole: u64) -> *const Value {
    unsafe {
        let key = Value {
            v: payload,
            extra: whole as u32,
            tt: (whole >> 32) as u32,
        };
        table::get(h, &key)
    }
}

pub unsafe extern "C" fn table_find_value(
    l: *mut State,
    h: *mut Table,
    start: i32,
    payload: u64,
    whole: u64,
) -> i32 {
    unsafe {
        let needle = Value {
            v: payload,
            extra: whole as u32,
            tt: (whole >> 32) as u32,
        };
        if needle.is_collectable() && !(*gettmbyobj(l, &needle, TM_EQ)).is_nil() {
            return -1;
        }
        table::rawfind(h, start, &needle)
    }
}

pub unsafe extern "C" fn gettable(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let insn = *(*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let (ra, rb, rc) = (
            base.add(insn_a(insn) as usize),
            base.add(insn_b(insn) as usize),
            base.add(insn_c(insn) as usize),
        );
        if (*rb).tt == T_TABLE && (*(*rb).h()).metatable.is_null() {
            copy_value(ra, table::get((*rb).h(), &*rc));
            return Ok(CONTINUE);
        }
        vm::gettable(l, rb, rc, ra)?;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn settable(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let insn = *(*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let base = (*l).base;
        let (ra, rb, rc) = (
            base.add(insn_a(insn) as usize),
            base.add(insn_b(insn) as usize),
            base.add(insn_c(insn) as usize),
        );
        if (*rb).tt == T_TABLE {
            let h = (*rb).h();
            let old = table::get(h, &*rc) as *mut Value;
            if !(*old).is_nil() && (*h).readonly == 0 {
                copy_value(old, ra);
                gc::barrier_t(l, h, ra);
                return Ok(CONTINUE);
            }
        }
        vm::settable(l, rb, rc, ra)?;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn table_len(h: *mut Table) -> f64 {
    unsafe { table::getn(h) as f64 }
}

pub unsafe extern "C" fn namecall(l: *mut State, pc: u32) -> u32 {
    unsafe {
        let ci = (*l).ci;
        let p = (*ci).p;
        let code = (*p).code.as_ptr().add(pc as usize);
        let insn = *code;
        let base = (*l).base;
        let ra = base.add(insn_a(insn) as usize);
        let rb = base.add(insn_b(insn) as usize);
        let kv = (*p).k.as_ptr().add(*code.add(1) as usize);
        let hit = |n: *const LuaNode| {
            (*n).key.tt() == T_STRING && (*n).key.v == (*kv).v && !(*n).val.is_nil()
        };
        let hinted = |h: *mut Table| {
            (*h).node
                .add((insn_c(insn) & (*h).nodemask8 as u32) as usize) as *const LuaNode
        };
        let found = match (*rb).tt {
            T_TABLE => {
                let h = (*rb).h();
                let n = (*h)
                    .node
                    .add(((*(*kv).ts()).hash & ((*h).sizenode() - 1) as u32) as usize);
                if hit(n) {
                    &raw const (*n).val
                } else if (*n).key.next() == 0 {
                    let mt = fasttm(l, (*h).metatable, TM_INDEX);
                    if !mt.is_null() && (*mt).tt == T_TABLE && hit(hinted((*mt).h())) {
                        &raw const (*hinted((*mt).h())).val
                    } else {
                        std::ptr::null()
                    }
                } else {
                    std::ptr::null()
                }
            }
            T_USERDATA
                if !(*(*rb).u()).class.is_null()
                    && fasttm(l, (*(*rb).u()).metatable, TM_NAMECALL).is_null() =>
            {
                let methods = (*(*(*rb).u()).class).methods;
                let n = hinted(methods);
                if hit(n) {
                    &raw const (*n).val
                } else {
                    let m = table::getstr(methods, (*kv).ts());
                    if (*m).is_nil() {
                        std::ptr::null()
                    } else {
                        patch_slot(code, table::gval2slot(methods, m));
                        m
                    }
                }
            }
            T_STRING => {
                let mt = fasttm(l, (*(*l).global).mt[T_STRING as usize], TM_INDEX);
                if !mt.is_null() && (*mt).tt == T_TABLE && hit(hinted((*mt).h())) {
                    &raw const (*hinted((*mt).h())).val
                } else {
                    std::ptr::null()
                }
            }
            _ => std::ptr::null(),
        };
        if !found.is_null() {
            let f = *found;
            copy_value(ra.add(1), rb);
            *ra = f;
            return CONTINUE;
        }
        if (*rb).tt == T_USERDATA {
            let handler = fasttm(l, (*(*rb).u()).metatable, TM_NAMECALL);
            if !handler.is_null() {
                let f = *handler;
                copy_value(ra.add(1), rb);
                *ra = f;
                (*l).namecall = (*kv).ts();
                return CONTINUE;
            }
        }
        if (*rb).tt == T_TABLE {
            return guard(l, || {
                set_pc(l, pc + 2);
                let object = *rb;
                *ra.add(1) = object;
                (*l).cachedslot = insn_c(insn) as i32;
                vm::gettable_str(l, &object, kv, ra)?;
                patch_slot(code, (*l).cachedslot);
                let ra = (*l).base.add(insn_a(insn) as usize);
                if (*ra).is_nil() {
                    return Err(crate::debug::methoderror(l, ra.add(1), (*kv).ts()));
                }
                Ok(CONTINUE)
            });
        }
        step(l, pc)
    }
}

pub unsafe extern "C" fn getglobal(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 2);
        let ci = (*l).ci;
        let code = (*(*ci).p).code.as_ptr().add(pc as usize);
        let h = (*curr_func(l)).env;
        let key = (*(*ci).p).k.as_ptr().add(*code.add(1) as usize);
        let env = Value::table(h);
        (*l).cachedslot = (insn_c(*code) & (*h).nodemask8 as u32) as i32;
        vm::gettable_str(l, &env, key, (*l).base.add(insn_a(*code) as usize))?;
        patch_slot(code, (*l).cachedslot);
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn newtable(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 2);
        let code = (*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let b = insn_b(*code);
        let t = table::new(
            l,
            *code.add(1) as i32,
            if b == 0 { 0 } else { 1 << (b - 1) },
        )?;
        *(*l).base.add(insn_a(*code) as usize) = Value::table(t);
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn duptable(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let ci = (*l).ci;
        let insn = *(*(*ci).p).code.as_ptr().add(pc as usize);
        let template = (*(*ci).p).k.as_ptr().add(insn_d(insn) as usize);
        let t = table::clone(l, (*template).h())?;
        *(*l).base.add(insn_a(insn) as usize) = Value::table(t);
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn concat(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let insn = *(*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let (b, c) = (insn_b(insn) as i32, insn_c(insn) as i32);
        vm::concat(l, c - b + 1, c)?;
        let base = (*l).base;
        *base.add(insn_a(insn) as usize) = *base.add(b as usize);
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn concat2(
    l: *mut State,
    ap: u64,
    aw: u64,
    bp: u64,
    bw: u64,
) -> *mut LString {
    unsafe {
        if gc::needs_gc(l) {
            return std::ptr::null_mut();
        }
        let ta = (aw >> 32) as u32;
        let tb = (bw >> 32) as u32;
        if (ta != T_STRING && ta != T_NUMBER) || (tb != T_STRING && tb != T_NUMBER) {
            return std::ptr::null_mut();
        }
        let mut buf_a = [0u8; 20];
        let mut buf_b = [0u8; 20];
        let sa = if ta == T_STRING {
            (*(ap as *const LString)).as_bytes()
        } else if let Some(s) = crate::num::whole2buf(f64::from_bits(ap), &mut buf_a) {
            &buf_a[s..]
        } else {
            return std::ptr::null_mut();
        };
        let sb = if tb == T_STRING {
            (*(bp as *const LString)).as_bytes()
        } else if let Some(s) = crate::num::whole2buf(f64::from_bits(bp), &mut buf_b) {
            &buf_b[s..]
        } else {
            return std::ptr::null_mut();
        };
        if sb.is_empty() && ta == T_STRING {
            return ap as *mut LString;
        }
        if sa.is_empty() && tb == T_STRING {
            return bp as *mut LString;
        }
        let tl = sa.len() + sb.len();
        if tl > 128 {
            return std::ptr::null_mut();
        }
        let mut short = [0u8; 128];
        crate::string::copy_bytes(short.as_mut_ptr(), sa.as_ptr(), sa.len());
        crate::string::copy_bytes(short.as_mut_ptr().add(sa.len()), sb.as_ptr(), sb.len());
        crate::string::new_lstr(l, &short[..tl]).unwrap_or(std::ptr::null_mut())
    }
}

pub unsafe extern "C" fn setlist(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 2);
        let code = (*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let (insn, aux) = (*code, *code.add(1));
        let base = (*l).base;
        let rb = base.add(insn_b(insn) as usize);
        let mut count = insn_c(insn) as i32 - 1;
        if count == LUA_MULTRET {
            count = (*l).top.offset_from(rb) as i32;
            (*l).top = (*(*l).ci).top;
        }
        let h = (*base.add(insn_a(insn) as usize)).h();
        let last = aux as i32 + count - 1;
        if last > (*h).sizearray {
            table::resizearray(l, h, last)?;
        }
        let array = (*h).array;
        for i in 0..count as usize {
            copy_value(array.add(aux as usize + i - 1), rb.add(i));
        }
        gc::barrier_fast(l, h);
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn getvarargs(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let ci = (*l).ci;
        let insn = *(*(*ci).p).code.as_ptr().add(pc as usize);
        let wanted = insn_b(insn) as i32 - 1;
        let have = (*l).base.offset_from((*ci).func) as i32 - (*(*ci).p).numparams as i32 - 1;
        if wanted == LUA_MULTRET {
            checkstack(l, have)?;
            let base = (*l).base;
            let ra = base.add(insn_a(insn) as usize);
            let from = base.sub(have as usize);
            for j in 0..have as usize {
                copy_value(ra.add(j), from.add(j));
            }
            (*l).top = ra.add(have as usize);
        } else {
            let base = (*l).base;
            let ra = base.add(insn_a(insn) as usize);
            let copied = wanted.min(have).max(0) as usize;
            let from = base.sub(have as usize);
            for j in 0..copied {
                copy_value(ra.add(j), from.add(j));
            }
            for j in copied..wanted as usize {
                *ra.add(j) = Value::NIL;
            }
        }
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn prepvarargs(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        set_pc(l, pc + 1);
        let ci = (*l).ci;
        let insn = *(*(*ci).p).code.as_ptr().add(pc as usize);
        let numparams = insn_a(insn) as usize;
        let stacksize = (*curr_func(l)).stacksize as usize;
        checkstack(l, stacksize as i32 + numparams as i32)?;
        let fixed = (*l).base;
        let base = (*l).top;
        for i in 0..numparams {
            *base.add(i) = *fixed.add(i);
            *fixed.add(i) = Value::NIL;
        }
        let ci = (*l).ci;
        (*ci).base = base;
        (*ci).top = base.add(stacksize);
        (*l).base = base;
        (*l).top = (*ci).top;
        Ok(CONTINUE)
    })
}

pub unsafe extern "C" fn forgprep(l: *mut State, pc: u32) -> u32 {
    unsafe {
        let ci = (*l).ci;
        let insn = *(*(*ci).p).code.as_ptr().add(pc as usize);
        let op = insn_op(insn);
        let ra = (*l).base.add(insn_a(insn) as usize);
        let safe = (*(*curr_func(l)).env).safeenv != 0;
        let iterate = match op {
            LOP_FORGPREP_INEXT => {
                safe && (*ra.add(1)).tt == T_TABLE
                    && (*ra.add(2)).tt == T_NUMBER
                    && (*ra.add(2)).n() == 0.0
            }
            LOP_FORGPREP_NEXT => safe && (*ra.add(1)).tt == T_TABLE && (*ra.add(2)).is_nil(),
            _ => false,
        };
        if iterate {
            *ra = Value::NIL;
            *ra.add(2) = Value::light(std::ptr::null_mut(), LU_TAG_ITERATOR);
            return CONTINUE;
        }
        if (*ra).is_function() {
            return CONTINUE;
        }
        step(l, pc)
    }
}

pub unsafe extern "C" fn closeupvals(l: *mut State, pc: u32) -> u32 {
    unsafe {
        let insn = *(*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let ra = (*l).base.add(insn_a(insn) as usize);
        if !(*l).openupval.is_null() && (*(*l).openupval).v >= ra {
            func::close_upvals(l, ra);
        }
        CONTINUE
    }
}

pub unsafe extern "C" fn newclosure(l: *mut State, pc: u32) -> u32 {
    guard(l, || unsafe {
        let ci = (*l).ci;
        let p = (*ci).p;
        let code = (*p).code.as_ptr().add(pc as usize);
        set_pc(l, pc + 1);
        let insn = *code;
        let cl = curr_func(l);
        let pv = (&(*p).p)[insn_d(insn) as usize];
        let ncl = func::new_lclosure(l, (*pv).nups as usize, (*cl).env, pv)?;
        let base = (*l).base;
        *base.add(insn_a(insn) as usize) = Value::closure(ncl);
        for ui in 0..(*pv).nups as usize {
            let capture = *code.add(1 + ui);
            match insn_a(capture) {
                LCT_VAL => copy_value((*ncl).upval(ui), base.add(insn_b(capture) as usize)),
                LCT_REF => {
                    let uv = func::find_upval(l, base.add(insn_b(capture) as usize))?;
                    *(*ncl).upval(ui) = Value::upval(uv);
                }
                _ => copy_value((*ncl).upval(ui), (*cl).upval(insn_b(capture) as usize)),
            }
        }
        gc::check_gc(l);
        Ok(CONTINUE)
    })
}
