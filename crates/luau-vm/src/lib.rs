#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
// Kept in the shape of the upstream code they're ported from.
#![allow(clippy::assign_op_pattern)]
#![allow(
    clippy::redundant_closure_call,
    clippy::field_reassign_with_default,
    clippy::if_same_then_else
)]
#![allow(
    clippy::should_implement_trait,
    clippy::wrong_self_convention,
    clippy::neg_cmp_op_on_partial_ord
)]
#![allow(dangerous_implicit_autorefs)]

pub mod api;
pub mod builtins;
pub mod bytecode;
pub mod compiler;
#[cfg(any(target_family = "wasm", test))]
mod cstd;
pub mod debug;
pub mod func;
pub mod gc;
pub mod ldo;
pub mod load;
#[cfg(not(target_family = "wasm"))]
pub mod native;
#[cfg(target_family = "wasm")]
#[path = "native/none.rs"]
pub mod native;
pub mod num;
pub mod object;
pub mod state;
pub mod stdlib;
pub mod string;
pub mod table;
pub mod tm;
pub mod value;
pub mod vm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Run = 2,
    Syntax = 3,
    Mem = 4,
    ErrErr = 5,
}

pub type VResult<T = ()> = Result<T, Status>;

pub struct Vm {
    l: *mut state::State,
}

impl Vm {
    pub fn new() -> Vm {
        unsafe {
            let l = state::newstate().expect("out of memory creating a Luau state");
            stdlib::openlibs(l).expect("opening the standard library");
            Vm { l }
        }
    }

    pub fn state(&self) -> *mut state::State {
        self.l
    }

    pub fn sandbox(&self) -> Result<(), String> {
        unsafe { self.protected(|l| stdlib::sandbox(l)) }
    }

    pub unsafe fn protected(
        &self,
        mut f: impl FnMut(*mut state::State) -> VResult<()>,
    ) -> Result<(), String> {
        unsafe {
            let l = self.l;
            let top = state::savestack(l, (*l).top);
            let status = ldo::pcall(l, &mut f, top, 0);
            if status != state::LUA_OK {
                let msg = self.error_text(-1);
                api::settop(l, 0);
                return Err(msg);
            }
            Ok(())
        }
    }

    unsafe fn error_text(&self, idx: i32) -> String {
        unsafe {
            let v = api::index2addr(self.l, idx);
            if (*v).tt == value::T_STRING {
                (*(*v).ts()).as_str_lossy().into_owned()
            } else {
                format!("(error object is a {} value)", tm::objtypename(self.l, v))
            }
        }
    }

    pub fn run_bytecode(&self, chunkname: &str, bytecode: &[u8]) -> Result<(), String> {
        unsafe {
            let l = self.l;
            if load::load(l, chunkname, bytecode, 0) != 0 {
                let msg = self.error_text(-1);
                api::settop(l, 0);
                return Err(msg);
            }
            let status = api::pcall(l, 0, 0, 0);
            if status != state::LUA_OK {
                let msg = self.error_text(-1);
                api::settop(l, 0);
                return Err(msg);
            }
            Ok(())
        }
    }

    pub fn set_function(
        &self,
        name: &str,
        f: object::CFunction,
        debugname: &'static str,
    ) -> Result<(), String> {
        unsafe {
            self.protected(|l| {
                api::pushcfunction(l, f, debugname)?;
                api::setfield(l, api::LUA_GLOBALSINDEX, name)
            })
        }
    }

    pub fn set_print(&self, f: impl Fn(&[u8]) + 'static) {
        unsafe { (*(*self.l).global).print = Some(Box::new(f)) }
    }
}

impl Default for Vm {
    fn default() -> Self {
        Vm::new()
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        unsafe { state::close(self.l) }
    }
}

pub mod bench_backend {

    use std::cell::RefCell;

    use crate::api;
    use crate::state::State;
    use crate::value::T_STRING;
    use crate::{VResult, Vm};

    type Report<'a> = &'a mut dyn FnMut(&str, f64, f64, u32);

    #[cfg(feature = "bench")]
    pub static STEPS: [std::sync::atomic::AtomicU64; 256] =
        [const { std::sync::atomic::AtomicU64::new(0) }; 256];

    pub fn print_steps() {
        #[cfg(feature = "bench")]
        if std::env::var_os("LUAU_BENCH_STEPS").is_some() {
            use std::sync::atomic::Ordering;
            let mut steps: Vec<(u64, usize)> = STEPS
                .iter()
                .enumerate()
                .map(|(op, n)| (n.load(Ordering::Relaxed), op))
                .filter(|&(n, _)| n > 0)
                .collect();
            steps.sort_unstable();
            for (n, op) in steps.iter().rev() {
                eprintln!("steps: op {op} x{n}");
            }
        }
    }

    thread_local! {
        static REPORT: RefCell<Option<Report<'static>>> = const { RefCell::new(None) };
    }

    unsafe fn report(l: *mut State) -> VResult<i32> {
        unsafe {
            let name = api::checklstring(l, 1)?.to_vec();
            let best = api::checknumber(l, 2)?;
            let median = api::checknumber(l, 3)?;
            let runs = api::checknumber(l, 4)? as u32;
            REPORT.with(|r| {
                if let Some(f) = r.borrow_mut().as_mut() {
                    f(&String::from_utf8_lossy(&name), best, median, runs);
                }
            });
            Ok(0)
        }
    }

    unsafe fn settled(l: *mut State) -> VResult<i32> {
        unsafe {
            api::pushboolean(l, crate::native::idle(l));
            Ok(1)
        }
    }

    unsafe fn require(l: *mut State) -> VResult<i32> {
        unsafe {
            let name = api::checklstring(l, 1)?.to_vec();
            if name.windows(13).any(|w| w == b"bench_support") {
                api::pushvalue(l, api::upvalueindex(1));
                return Ok(1);
            }
            let msg = format!("module '{}' not found", String::from_utf8_lossy(&name));
            Err(api::error_msg(l, &msg))
        }
    }

    pub fn run(
        bytecode: &[u8],
        chunk: &str,
        support: &[u8],
        budget: f64,
        report_fn: &mut dyn FnMut(&str, f64, f64, u32),
    ) -> Result<(), String> {
        // the callback only lives for this call
        let report_fn: Report<'static> = unsafe { std::mem::transmute(report_fn) };
        REPORT.with(|r| *r.borrow_mut() = Some(report_fn));
        let result = run_inner(bytecode, chunk, support, budget);
        REPORT.with(|r| *r.borrow_mut() = None);
        result
    }

    fn run_inner(bytecode: &[u8], chunk: &str, support: &[u8], budget: f64) -> Result<(), String> {
        let vm = Vm::new();
        unsafe {
            vm.protected(|l| {
                api::pushcfunction(l, report, "__bench_report")?;
                api::setfield(l, api::LUA_GLOBALSINDEX, "__bench_report")?;
                api::pushcfunction(l, settled, "__bench_settled")?;
                api::setfield(l, api::LUA_GLOBALSINDEX, "__bench_settled")?;
                api::pushnumber(l, budget);
                api::setfield(l, api::LUA_GLOBALSINDEX, "__bench_budget")
            })?;
            vm.sandbox()?;
            vm.protected(|l| crate::stdlib::sandboxthread(l))?;
            let l = vm.state();
            if crate::load::load(l, "=bench_support", support, 0) != 0 {
                return Err(error_at_top(l));
            }
            if api::pcall(l, 0, 1, 0) != 0 {
                return Err(error_at_top(l));
            }
            vm.protected(|l| {
                api::pushcclosurek(l, require, "require", 1, None)?;
                api::setfield(l, api::LUA_GLOBALSINDEX, "require")
            })?;
        }
        vm.run_bytecode(&format!("={chunk}"), bytecode)
    }

    unsafe fn error_at_top(l: *mut State) -> String {
        unsafe {
            let v = api::index2addr(l, -1);
            if (*v).tt == T_STRING {
                (*(*v).ts()).as_str_lossy().into_owned()
            } else {
                "error".into()
            }
        }
    }
}
