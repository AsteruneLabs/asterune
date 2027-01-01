use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Breakpoint, Command, Debugger, ExceptionMode};
use crate::WorldRef;
use crate::instance::InstanceId;
use crate::scripting::host::setup::ScriptHost;
use crate::world::World;

fn debugged() -> (WorldRef, ScriptHost, Arc<Debugger>, Receiver<Value>) {
    debugged_holding(true)
}

fn debugged_holding(holds: bool) -> (WorldRef, ScriptHost, Arc<Debugger>, Receiver<Value>) {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Test").unwrap();
    let (send, events) = channel::<Value>();
    let send = Mutex::new(send);
    let debugger = Debugger::holding(
        holds,
        Box::new(move |event| {
            if std::env::var_os("DEBUGGER_TRACE").is_some() {
                eprintln!("EVENT {event}");
            }
            if let Ok(send) = send.lock() {
                let _ = send.send(event);
            }
        }),
    );
    host.attach_debugger(&debugger).unwrap();
    debugger.command(Command::Exceptions {
        mode: ExceptionMode::Never,
    });
    (world, host, debugger, events)
}

fn script(host: &ScriptHost, world: &WorldRef, name: &str, source: &str) -> u64 {
    host.run(
        &format!(
            "local s = Instance.new('Script')\ns.Name = {name:?}\ns.Source = {source:?}\n\
             s.Disabled = true\ns.Parent = game:GetService('Server')"
        ),
        "make",
    )
    .unwrap();
    let mut world = world.borrow_mut();
    let arena = world.instances_mut();
    let id: InstanceId = arena
        .iter()
        .find(|node| node.name == name)
        .map(|node| node.id)
        .expect("the script exists");
    arena.ensure_unique_id(id).expect("an identity")
}

fn enable(host: &ScriptHost, name: &str) {
    host.run(
        &format!("game:GetService('Server'):FindFirstChild({name:?}).Disabled = false"),
        "enable",
    )
    .unwrap();
}

fn breakpoints(debugger: &Debugger, uid: u64, list: Vec<Breakpoint>) {
    debugger.command(Command::Breakpoints {
        scripts: [(uid.to_string(), list)].into_iter().collect(),
    });
}

fn at(line: i32) -> Breakpoint {
    Breakpoint {
        line,
        enabled: true,
        ..Breakpoint::default()
    }
}

struct Studio {
    events: Receiver<Value>,
    debugger: Arc<Debugger>,
    seq: u64,
}

impl Studio {
    fn next(&self, kind: &str) -> Value {
        loop {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("no {kind} event came"));
            if event["event"] == kind {
                return event;
            }
        }
    }

    fn ask(&mut self, make: impl FnOnce(u64) -> Command) -> Value {
        self.seq += 1;
        let seq = self.seq;
        self.debugger.command(make(seq));
        loop {
            let event = self.next("reply");
            if event["seq"] == seq {
                assert!(event["error"].is_null(), "the request failed: {event}");
                return event["body"].clone();
            }
        }
    }

    fn variables(&mut self, reference: u64) -> Vec<Value> {
        self.ask(|seq| Command::Variables { seq, reference })
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    fn scope(&mut self, frame: u32, name: &str) -> Vec<Value> {
        let scopes = self.ask(|seq| Command::Scopes { seq, frame });
        let reference = scopes
            .as_array()
            .and_then(|list| list.iter().find(|scope| scope["name"] == name))
            .and_then(|scope| scope["reference"].as_u64())
            .unwrap_or_else(|| panic!("no {name} scope in {scopes}"));
        self.variables(reference)
    }
}

fn named<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {rows:?}"))
}

const COUNTER: &str = "local function add(a, b)
\tlocal sum = a + b
\treturn sum
end
local total = 0
local notes = { first = true, list = { 10, 20 } }
for i = 1, 3 do
\ttotal = add(total, i)
end
world:SetAttribute('total', total)
";

#[test]
fn breakpoint_allows_frame_inspection_and_stepping() {
    let (world, host, debugger, events) = debugged();
    let uid = script(&host, &world, "Counter", COUNTER);
    breakpoints(
        &debugger,
        uid,
        vec![Breakpoint {
            condition: Some("i == 2".into()),
            ..at(8)
        }],
    );
    enable(&host, "Counter");

    let studio = std::thread::spawn({
        let debugger = Arc::clone(&debugger);
        move || {
            let mut studio = Studio {
                events,
                debugger,
                seq: 0,
            };
            let paused = studio.next("paused");
            assert_eq!(paused["reason"], "breakpoint", "{paused}");
            assert_eq!(paused["line"], 8);
            assert_eq!(paused["script"], json!(uid.to_string()));
            assert_eq!(paused["frames"][0]["scriptName"], "Script.Counter");

            let locals = studio.scope(0, "Locals");
            assert_eq!(
                named(&locals, "i")["value"],
                "2",
                "the condition held: {locals:?}"
            );
            assert_eq!(named(&locals, "total")["value"], "1");
            assert_eq!(named(&locals, "add")["type"], "function");
            let notes = named(&locals, "notes");
            assert_eq!(notes["type"], "table");
            let reference = notes["reference"].as_u64().expect("a table opens");
            assert!(reference > 0);
            let inside = studio.variables(reference);
            assert_eq!(named(&inside, "first")["value"], "true");
            let list = named(&inside, "list")["reference"].as_u64().unwrap();
            let items = studio.variables(list);
            assert_eq!(items.len(), 2);
            assert_eq!(items[1]["name"], "[2]");
            assert_eq!(items[1]["value"], "20");

            let sum = studio.ask(|seq| Command::Evaluate {
                seq,
                frame: 0,
                expression: "total + i * 10".into(),
            });
            assert_eq!(sum["value"], "21");
            let place = studio.ask(|seq| Command::Evaluate {
                seq,
                frame: 0,
                expression: "world".into(),
            });
            assert_eq!(place["type"], "Instance");
            let properties = studio.variables(place["reference"].as_u64().unwrap());
            assert_eq!(properties[0]["name"], "Name", "Name leads: {properties:?}");
            assert_eq!(named(&properties, "ClassName")["value"], "\"World\"");
            studio.seq += 1;
            let seq = studio.seq;
            studio.debugger.command(Command::Evaluate {
                seq,
                frame: 0,
                expression: "nothing.here".into(),
            });
            let failed = studio.next("reply");
            assert!(
                failed["error"]
                    .as_str()
                    .is_some_and(|error| error.contains("index nil")),
                "{failed}"
            );

            studio.debugger.command(Command::StepInto);
            let into = studio.next("paused");
            assert_eq!(
                (into["reason"].clone(), into["line"].clone()),
                (json!("step"), json!(2)),
                "{into}"
            );
            assert_eq!(into["frames"][0]["name"], "add");
            assert_eq!(into["frames"][1]["line"], 8, "called from the loop");
            let args = studio.scope(0, "Locals");
            assert_eq!(named(&args, "a")["value"], "1");
            studio.debugger.command(Command::StepOver);
            let over = studio.next("paused");
            assert_eq!(over["line"], 3, "{over}");
            studio.debugger.command(Command::StepOut);
            let out = studio.next("paused");
            assert_eq!(out["frames"][0]["name"], "main chunk", "{out}");
            assert!(
                out["line"] == 8 || out["line"] == 7,
                "back in the loop: {out}"
            );
            studio.debugger.command(Command::Continue);
            studio.next("continued");
        }
    });
    host.step_simulation(1.0 / 60.0);
    studio.join().expect("the Studio side held");
    host.run(
        "if world:GetAttribute('total') ~= 6 then error('total is ' .. tostring(world:GetAttribute('total'))) end",
        "check",
    )
    .unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .map(|log| log.message)
        .collect();
    assert!(
        !errors.iter().any(|error| error.contains("total is")),
        "the script ran to its end: {errors:?}"
    );
}

#[test]
fn log_points_print_and_hit_counts_wait() {
    let (world, host, debugger, events) = debugged();
    let uid = script(&host, &world, "Logger", COUNTER);
    breakpoints(
        &debugger,
        uid,
        vec![
            Breakpoint {
                log: Some("total is {total} at {i}".into()),
                ..at(8)
            },
            Breakpoint {
                hit_count: Some(2),
                ..at(2)
            },
        ],
    );
    enable(&host, "Logger");
    let stepped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let studio = std::thread::spawn({
        let debugger = Arc::clone(&debugger);
        let stepped = Arc::clone(&stepped);
        move || {
            let studio = Studio {
                events,
                debugger,
                seq: 0,
            };
            let mut lines = Vec::new();
            let mut pauses = Vec::new();
            loop {
                let event = match studio.events.recv_timeout(Duration::from_millis(10)) {
                    Ok(event) => event,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                        if !stepped.load(std::sync::atomic::Ordering::Acquire) =>
                    {
                        continue;
                    }
                    Err(_) => break,
                };
                match event["event"].as_str() {
                    Some("output") => {
                        lines.push(event["text"].as_str().unwrap_or_default().to_owned())
                    }
                    Some("paused") => {
                        pauses.push(event["line"].clone());
                        studio.debugger.command(Command::Continue);
                    }
                    _ => {}
                }
            }
            (lines, pauses)
        }
    });
    host.step_simulation(1.0 / 60.0);
    stepped.store(true, std::sync::atomic::Ordering::Release);
    let (lines, pauses) = studio.join().expect("the Studio side held");
    assert_eq!(
        lines,
        vec!["total is 0 at 1", "total is 1 at 2", "total is 3 at 3"]
    );
    assert_eq!(
        pauses,
        vec![json!(2), json!(2)],
        "the second hit of line 2 and every one after"
    );
}

#[test]
fn debugger_without_thread_to_hold_never_pauses() {
    let (world, host, debugger, events) = debugged_holding(false);
    debugger.command(Command::Exceptions {
        mode: ExceptionMode::All,
    });
    let uid = script(
        &host,
        &world,
        "Runner",
        "for i = 1, 3 do\n\tworld:SetAttribute('Ran', i)\nend\n\
         pcall(error, 'caught')\nworld:SetAttribute('Ran', 4)\nerror('uncaught')\n",
    );
    breakpoints(&debugger, uid, vec![at(2)]);
    enable(&host, "Runner");
    let (done, finished) = channel();
    std::thread::spawn({
        let debugger = Arc::clone(&debugger);
        move || {
            if finished.recv_timeout(Duration::from_secs(10)).is_err() {
                while finished.try_recv().is_err() {
                    debugger.command(Command::Continue);
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    });
    host.step_simulation(1.0 / 60.0);
    debugger.command(Command::Pause);
    host.step_simulation(1.0 / 60.0);
    done.send(()).unwrap();

    host.run("assert(world:GetAttribute('Ran') == 4)", "ran")
        .unwrap();
    let logged = host.drain_logs();
    assert!(logged.iter().any(|log| log.message.contains("uncaught")));
    assert!(!logged.iter().any(|log| log.message.contains("assert")));
    let kinds: Vec<Value> = events
        .try_iter()
        .map(|event| event["event"].clone())
        .filter(|kind| kind != "breakpoints" && kind != "verified")
        .collect();
    assert_eq!(kinds, ["output"], "said once, whatever asked");
}

#[test]
fn uncaught_error_pauses_at_throw_site() {
    let (world, host, debugger, events) = debugged();
    debugger.command(Command::Exceptions {
        mode: ExceptionMode::Uncaught,
    });
    let _uid = script(
        &host,
        &world,
        "Thrower",
        "local reason = 'boom'\nlocal function fail()\n\terror(reason)\nend\nfail()\n",
    );
    enable(&host, "Thrower");
    let studio = std::thread::spawn({
        let debugger = Arc::clone(&debugger);
        move || {
            let mut studio = Studio {
                events,
                debugger,
                seq: 0,
            };
            let paused = studio.next("paused");
            assert_eq!(paused["reason"], "exception");
            assert!(
                paused["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("boom")),
                "{paused}"
            );
            let frames = paused["frames"].as_array().cloned().unwrap_or_default();
            let fail = frames
                .iter()
                .position(|frame| frame["name"] == "fail")
                .expect("the frame that threw is on the stack");
            assert_eq!(frames[fail]["line"], 3);
            let upvalues = studio.scope(fail as u32, "Upvalues");
            assert_eq!(named(&upvalues, "reason")["value"], "\"boom\"");
            studio.debugger.command(Command::Continue);
            studio.next("continued");
        }
    });
    host.step_simulation(1.0 / 60.0);
    studio.join().expect("the Studio side held");
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .map(|log| log.message)
        .collect();
    assert!(
        errors.iter().any(|error| error.contains("boom")),
        "still reported: {errors:?}"
    );
}

#[test]
fn breakpoint_set_while_running_reaches_live_closures() {
    let (world, host, debugger, events) = debugged();
    let uid = script(
        &host,
        &world,
        "Ticker",
        "local ticks = 0\ngame:GetService('Time').Update:Connect(function()\n\tticks += 1\nend)\n",
    );
    enable(&host, "Ticker");
    host.step_simulation(1.0 / 60.0);
    host.step_simulation(1.0 / 60.0);
    breakpoints(&debugger, uid, vec![at(3)]);
    let studio = std::thread::spawn({
        let debugger = Arc::clone(&debugger);
        move || {
            let mut studio = Studio {
                events,
                debugger,
                seq: 0,
            };
            let paused = studio.next("paused");
            assert_eq!(paused["line"], 3);
            let upvalues = studio.scope(0, "Upvalues");
            assert!(
                named(&upvalues, "ticks")["value"]
                    .as_str()
                    .is_some_and(|text| text != "0")
            );
            studio.debugger.command(Command::Continue);
            studio.next("continued");
        }
    });
    host.step_simulation(1.0 / 60.0);
    studio.join().expect("the Studio side held");
}

#[test]
fn pause_stops_at_next_executed_line() {
    static AROUND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    super::around_pauses(|pause| {
        AROUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        pause();
    });
    let (world, host, debugger, events) = debugged();
    script(
        &host,
        &world,
        "Spinner",
        "local turns = 0\ngame:GetService('Time').Update:Connect(function()\n\tturns += 1\nend)\n",
    );
    enable(&host, "Spinner");
    host.step_simulation(1.0 / 60.0);
    debugger.command(Command::Pause);
    let studio = std::thread::spawn({
        let debugger = Arc::clone(&debugger);
        move || {
            let studio = Studio {
                events,
                debugger,
                seq: 0,
            };
            let paused = studio.next("paused");
            assert_eq!(paused["reason"], "pause");
            assert_eq!(paused["frames"][0]["scriptName"], "Script.Spinner");
            studio.debugger.command(Command::Continue);
            studio.next("continued");
        }
    });
    host.step_simulation(1.0 / 60.0);
    studio.join().expect("the Studio side held");
    assert!(AROUND.load(std::sync::atomic::Ordering::Relaxed) >= 1);
}
