use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use super::*;

const TICK: &str = "\
fn tick(count: u64, name: &String) -> u64 {
    let doubled = count * 2 + name.len() as u64 * 0;
    doubled + 1
}

fn main() {
    let mut total = 0;
    let name = String::from(\"orb\");
    for count in 0.. {
        total = tick(count, &name);
        std::thread::sleep(std::time::Duration::from_millis(5));
        if total == u64::MAX { break; }
    }
}
";

struct Program {
    child: Child,
    source: PathBuf,
    folder: PathBuf,
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn start(name: &str, source: &str) -> Option<Program> {
    launch(name, source, Duration::from_millis(200))
}

fn launch(name: &str, source: &str, settle: Duration) -> Option<Program> {
    if Command::new("rustc").arg("--version").output().is_err() {
        eprintln!("no rustc; skipping");
        return None;
    }
    let folder = asterune_testkit::scratch_path(&format!("windows-debugger-{name}"));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.rs"));
    std::fs::write(&path, source).unwrap();
    let exe = folder.join(format!("{name}.exe"));
    let built = Command::new("rustc")
        .args(["--edition", "2021", "-g", "-C", "opt-level=0", "-o"])
        .arg(&exe)
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let child = Command::new(&exe)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(settle);
    Some(Program {
        child,
        source: path,
        folder,
    })
}

fn line_of(source: &str, text: &str) -> i64 {
    source
        .lines()
        .position(|line| line.contains(text))
        .expect("in the source") as i64
        + 1
}

fn breakpoint(file: &Path, line: i64, condition: Option<&str>) -> Breakpoint {
    Breakpoint {
        file: file.to_path_buf(),
        line,
        condition: condition.map(str::to_owned),
    }
}

fn next_stop(debugger: &mut WindowsDebugger) -> StopReason {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        for event in debugger.poll() {
            match event {
                Event::Stopped(reason) => return reason,
                Event::Exited => panic!("the program ended"),
                Event::Running => {}
            }
        }
        assert!(Instant::now() < deadline, "it did not stop");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn local<'a>(locals: &'a [Local], name: &str) -> &'a Local {
    locals
        .iter()
        .find(|local| local.name == name)
        .unwrap_or_else(|| panic!("no {name} in {locals:?}"))
}

#[test]
fn breakpoint_supports_inspection_step_and_resume() {
    let Some(mut program) = start("tick", TICK) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    assert!(
        debugger.is_stopped(),
        "it waits while its breakpoints go in"
    );
    assert_eq!(
        debugger.set_breakpoints(&[breakpoint(&program.source, 2, None)], true),
        [Some(2)]
    );
    debugger.resume().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Breakpoint);

    let stack = debugger.stack().unwrap();
    assert_eq!(stack[0].function, "tick::tick");
    assert_eq!(stack[0].line, Some(2));
    assert_eq!(
        symbols::path_key(stack[0].file.as_deref().unwrap()),
        symbols::path_key(&program.source)
    );
    assert_eq!(stack[1].function, "tick::main");
    assert_eq!(stack[1].line, Some(10));

    let locals = debugger.locals(0).unwrap();
    assert_eq!(local(&locals, "count").kind, "u64");
    assert_eq!(local(&locals, "name").value, "\"orb\"");
    assert_eq!(local(&locals, "name").kind, "&alloc::string::String");
    let count: u64 = debugger.evaluate(0, "count").unwrap().parse().unwrap();
    assert_eq!(debugger.evaluate(0, "*name").unwrap(), "\"orb\"");
    assert_eq!(debugger.evaluate(0, "count * 0 + 7").unwrap(), "7");
    assert_eq!(debugger.evaluate(1, "name").unwrap(), "\"orb\"");
    let caller_count: u64 = debugger.evaluate(1, "count").unwrap().parse().unwrap();
    assert_eq!(caller_count, count);

    debugger.set_breakpoints(&[], true);
    debugger.step_over().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Step);
    assert_eq!(debugger.stack().unwrap()[0].line, Some(3));
    let doubled: u64 = debugger.evaluate(0, "doubled").unwrap().parse().unwrap();
    assert_eq!(doubled, count * 2);
    debugger.step_over().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Step);
    assert_eq!(
        debugger.stack().unwrap()[0].line,
        Some(4),
        "the closing brace"
    );
    debugger.step_over().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Step);
    let back = &debugger.stack().unwrap()[0];
    assert_eq!(
        (back.function.as_str(), back.line),
        ("tick::main", Some(10)),
        "back in the caller"
    );

    debugger.resume().unwrap();
    drop(debugger);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        program.child.try_wait().unwrap().is_none(),
        "the program runs on after the debugger lets go"
    );
}

#[test]
fn conditional_breakpoint_requires_true_expression() {
    let Some(program) = start("condition", TICK) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    let line = line_of(TICK, "let doubled");
    debugger.set_breakpoints(
        &[breakpoint(
            &program.source,
            line,
            Some("count % 7 == 3 && *name == \"orb\""),
        )],
        false,
    );
    debugger.resume().unwrap();
    for _ in 0..2 {
        assert_eq!(next_stop(&mut debugger), StopReason::Breakpoint);
        let count: u64 = debugger.evaluate(0, "count").unwrap().parse().unwrap();
        assert_eq!(count % 7, 3, "stopped at count {count}");
        debugger.resume().unwrap();
    }
}

#[test]
fn blank_breakpoint_advances_to_next_executable_line() {
    let Some(program) = start("blank", TICK) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    let main = line_of(TICK, "fn main");
    let blank = main - 1;
    assert_eq!(
        debugger.set_breakpoints(&[breakpoint(&program.source, blank, None)], false),
        [Some(main)]
    );
    let nowhere = breakpoint(&program.folder.join("elsewhere.rs"), 3, None);
    assert_eq!(debugger.set_breakpoints(&[nowhere], false), [None]);
}

#[test]
fn step_into_and_out_of_call() {
    let Some(program) = start("into", TICK) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    let call = line_of(TICK, "total = tick(");
    debugger.set_breakpoints(&[breakpoint(&program.source, call, None)], false);
    debugger.resume().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Breakpoint);
    debugger.set_breakpoints(&[], false);
    debugger.step_into().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Step);
    let inside = &debugger.stack().unwrap()[0];
    assert_eq!(inside.function, "into::tick");
    assert_eq!(inside.line, Some(1), "at the function's start");
    debugger.step_out().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Step);
    let back = &debugger.stack().unwrap()[0];
    assert_eq!(
        (back.function.as_str(), back.line),
        ("into::main", Some(call))
    );
    debugger.resume().unwrap();
}

#[test]
fn pausing_shows_main_thread() {
    let Some(program) = start("pause", TICK) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    debugger.resume().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    debugger.pause().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Pause);
    let stack = debugger.stack().unwrap();
    assert!(
        stack.iter().any(|frame| frame.function == "pause::main"),
        "{stack:?}"
    );
    debugger.resume().unwrap();
    drop(program);
}

const PANICS: &str = "\
fn check(value: u32) {
    if value % 10 == 3 {
        panic!(\"three\");
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    for value in 0.. {
        let _ = std::panic::catch_unwind(|| check(value));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
";

#[test]
fn panic_stops_game() {
    let Some(program) = start("panics", PANICS) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    debugger.set_breakpoints(&[], true);
    debugger.resume().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Panic);
    let stack = debugger.stack().unwrap();
    assert!(stack[0].function.contains("rust_panic"), "{stack:?}");
    let check = stack
        .iter()
        .position(|frame| frame.function == "panics::check")
        .expect("the panicking frame");
    assert_eq!(stack[check].line, Some(line_of(PANICS, "panic!(")));
    let value: u32 = debugger
        .evaluate(check as u64, "value")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(value % 10, 3);
    debugger.resume().unwrap();
}

const KINDS: &str = "\
#[derive(Clone, Copy)]
enum Color { Red, Green = 5, Blue }
enum Shape { Circle(f32), Rect { w: u32, h: u32 }, Empty }
struct Point { x: i32, y: f64 }
static LIMIT: u64 = 77;

#[unsafe(no_mangle)]
pub extern \"C\" fn asterune_debug_instance(id: u64) -> *const std::ffi::c_char {
    if id == 42 { c\"Workspace.Orb (Part)\".as_ptr() } else { std::ptr::null() }
}

struct Handle { id: u64 }

#[inline(never)]
fn look(count: u64) -> u64 {
    let some = Some(count as u32 * 0 + 5);
    let none: Option<u32> = None;
    let color = Color::Green;
    let shape = Shape::Rect { w: 3, h: 4 };
    let circle = Shape::Circle(1.5);
    let empty = Shape::Empty;
    let text = \"hi there\";
    let list = vec![1u32, 2, 3];
    let array = [7u8, 8, 9];
    let slice: &[i32] = &[-1, -2];
    let pair = (1u8, 'x', true);
    let point = Point { x: -4, y: 2.5 };
    let ok: Result<u32, String> = Ok(5);
    let handle = Handle { id: 42 };
    std::hint::black_box((&some, &none, &color, &shape, &circle, &empty, &text, &list, &array, &slice, &pair, &point, &ok, &handle));
    count + LIMIT * 0
}

fn main() {
    std::hint::black_box(asterune_debug_instance as extern \"C\" fn(u64) -> *const std::ffi::c_char);
    std::hint::black_box(&LIMIT);
    for count in 0.. {
        std::hint::black_box(look(count));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
";

#[test]
fn debugger_matches_rust_value_display() {
    let Some(program) = start("kinds", KINDS) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    let line = line_of(KINDS, "std::hint::black_box((&some");
    debugger.set_breakpoints(&[breakpoint(&program.source, line, None)], false);
    debugger.resume().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Breakpoint);
    let locals = debugger.locals(0).unwrap();
    let shown = |name: &str| local(&locals, name).value.clone();
    assert_eq!(shown("some"), "Some(5)");
    assert_eq!(shown("none"), "None");
    assert_eq!(shown("color"), "Green");
    assert_eq!(shown("shape"), "Rect { w: 3, h: 4 }");
    assert_eq!(shown("circle"), "Circle(1.5)");
    assert_eq!(shown("empty"), "Empty");
    assert_eq!(shown("text"), "\"hi there\"");
    assert_eq!(shown("list"), "[1, 2, 3]");
    assert_eq!(shown("array"), "[7, 8, 9]");
    assert_eq!(shown("slice"), "[-1, -2]");
    assert_eq!(shown("pair"), "(1, 'x', true)");
    assert_eq!(shown("point"), "Point { x: -4, y: 2.5 }");
    assert_eq!(shown("ok"), "Ok(5)");
    assert_eq!(local(&locals, "text").kind, "&str");
    assert_eq!(local(&locals, "some").kind, "core::option::Option<u32>");
    assert_eq!(debugger.evaluate(0, "list[2] + point.x").unwrap(), "-1");
    assert_eq!(debugger.evaluate(0, "pair.1").unwrap(), "'x'");
    assert_eq!(debugger.evaluate(0, "shape.w * shape.h").unwrap(), "12");
    assert_eq!(debugger.evaluate(0, "kinds::LIMIT").unwrap(), "77");
    assert!(
        debugger
            .evaluate(0, "list[3]")
            .unwrap_err()
            .to_string()
            .contains("out of bounds")
    );
    assert_eq!(
        debugger.instance(0, "handle").as_deref(),
        Some("Workspace.Orb (Part)")
    );
    let after: u64 = debugger.evaluate(0, "count").unwrap().parse().unwrap();
    debugger.resume().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Breakpoint);
    let next: u64 = debugger.evaluate(0, "count").unwrap().parse().unwrap();
    assert_eq!(next, after + 1, "the call left the game as it was");
}

#[test]
fn debugger_detects_game_exit() {
    let Some(mut program) = start("ends", TICK) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    debugger.resume().unwrap();
    program.child.kill().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !debugger.poll().contains(&Event::Exited) {
        assert!(Instant::now() < deadline, "the end was not seen");
        std::thread::sleep(Duration::from_millis(20));
    }
}

const WAITS: &str = "\
#[link(name = \"kernel32\")]
unsafe extern \"system\" {
    fn CreateEventW(attributes: *const u8, manual: i32, initial: i32, name: *const u16) -> *mut u8;
    fn WaitForSingleObject(handle: *mut u8, milliseconds: u32) -> u32;
}

fn started(waited: u32) -> u32 {
    waited + 1
}

fn main() {
    let name: Vec<u16> = format!(\"Local\\\\AsteruneDebuggerReady-{}\", std::process::id()).encode_utf16().chain([0]).collect();
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
    let waited = unsafe { WaitForSingleObject(event, u32::MAX) };
    std::hint::black_box(started(waited));
    loop { std::thread::sleep(std::time::Duration::from_millis(10)); }
}
";

#[test]
fn startup_waits_for_breakpoint_installation() {
    let Some(program) = start("waits", WAITS) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    let line = line_of(WAITS, "waited + 1");
    debugger.set_breakpoints(&[breakpoint(&program.source, line, None)], false);
    debugger.resume().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Breakpoint);
    assert_eq!(
        debugger.evaluate(0, "waited").unwrap(),
        "0",
        "the wait ended by the event (WAIT_OBJECT_0)"
    );
}

#[test]
fn startup_attach_skips_pause() {
    let Some(program) = launch("early", TICK, Duration::ZERO) else {
        return;
    };
    let mut debugger = WindowsDebugger::attach(program.child.id()).expect("attach");
    let line = line_of(TICK, "let doubled");
    debugger.set_breakpoints(&[breakpoint(&program.source, line, None)], false);
    debugger.resume().unwrap();
    assert_eq!(next_stop(&mut debugger), StopReason::Breakpoint);
    assert_eq!(debugger.stack().unwrap()[0].function, "early::tick");
}
