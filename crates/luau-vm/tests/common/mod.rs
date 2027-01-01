use std::cell::RefCell;
use std::rc::Rc;

use asterune_luau_vm::Vm;

pub fn compile(source: &str, opt: u8) -> Vec<u8> {
    if std::env::var("LUAU_COMPILER").as_deref() == Ok("mlua") {
        return mlua::chunk::Compiler::new()
            .set_optimization_level(opt)
            .set_debug_level(1)
            .compile(source)
            .unwrap_or_else(|e| panic!("compile error: {e}"));
    }
    let options = asterune_luau_vm::compiler::CompileOptions {
        optimization_level: opt,
        ..Default::default()
    };
    asterune_luau_vm::compiler::compile_checked(source.as_bytes(), &options)
        .unwrap_or_else(|e| panic!("compile error: {e}"))
}

pub fn run_with(source: &str, opt: u8, sandbox: bool) -> Result<String, String> {
    let vm = Vm::new();
    let out = Rc::new(RefCell::new(Vec::new()));
    let sink = out.clone();
    vm.set_print(move |bytes| sink.borrow_mut().extend_from_slice(bytes));
    if sandbox {
        vm.sandbox()?;
        unsafe { vm.protected(|l| asterune_luau_vm::stdlib::sandboxthread(l))? };
    }
    let bytecode = compile(source, opt);
    // resumed on the main thread, like upstream's conformance runner (yieldable)
    let result = unsafe {
        let l = vm.state();
        if asterune_luau_vm::load::load(l, "=test", &bytecode, 0) != 0 {
            Err("load failed".to_string())
        } else {
            let status = asterune_luau_vm::ldo::resume(l, std::ptr::null_mut(), 0);
            if status == 0 {
                Ok(())
            } else {
                let v = asterune_luau_vm::api::index2addr(l, -1);
                Err(if (*v).tt == asterune_luau_vm::value::T_STRING {
                    (*(*v).ts()).as_str_lossy().into_owned()
                } else {
                    format!("status {status}")
                })
            }
        }
    };
    let text = String::from_utf8_lossy(&out.borrow()).into_owned();
    result.map(|_| text)
}

#[allow(dead_code)]
pub fn run(source: &str) -> Result<String, String> {
    run_with(source, 1, true)
}
