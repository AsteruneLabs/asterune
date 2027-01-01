use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use super::hub::{COMMIT_BUDGET, State, pump};
use super::{Commit, Spec, TaskError, TaskHub, TaskState, TaskbarState};

#[derive(Default)]
struct Host {
    applied: RefCell<Vec<String>>,
}

type Hub = RefCell<TaskHub<Host>>;

fn settle(host: &Host, hub: &Hub, done: impl Fn(&TaskHub<Host>) -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !done(&hub.borrow()) {
        assert!(Instant::now() < until, "tasks did not settle");
        pump(host, hub, COMMIT_BUDGET);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn state(hub: &Hub, id: u64) -> State {
    hub.borrow().record(id).expect("a task").state
}

fn finished(hub: &Hub, id: u64) -> bool {
    state(hub, id).finished()
}

#[test]
fn task_runs_on_worker_and_commits_on_caller() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let caller = std::thread::current().id();
    let id = hub.borrow_mut().run(
        Spec::new("test", "Adds"),
        move |_: &Host| {
            Ok(move |ctx: &super::TaskContext| {
                ctx.progress(0.5);
                assert_ne!(std::thread::current().id(), caller);
                Ok(2 + 2)
            })
        },
        move |host: &Host, sum: i32| {
            assert_eq!(std::thread::current().id(), caller);
            host.applied.borrow_mut().push(format!("sum {sum}"));
            Ok(Commit::said("four"))
        },
    );
    settle(&host, &hub, |hub| !hub.is_live(id));
    let record = hub.borrow().record(id).unwrap();
    assert_eq!(record.state, State::Done);
    assert_eq!(record.message.as_deref(), Some("four"));
    assert_eq!(record.fraction, Some(1.0));
    assert_eq!(*host.applied.borrow(), vec!["sum 4".to_owned()]);
}

fn waiting(hub: &Hub) -> (u64, std::sync::mpsc::Sender<Option<i32>>) {
    let (answer, told) = std::sync::mpsc::channel::<Option<i32>>();
    let id = hub.borrow_mut().run_waiting(
        Spec::new("test", "Waits"),
        move |_: &Host| {
            Ok(move |_: super::TaskContext| async move {
                let answer = std::future::poll_fn(|context| match told.try_recv() {
                    Ok(answer) => std::task::Poll::Ready(answer),
                    Err(_) => {
                        context.waker().wake_by_ref();
                        std::task::Poll::Pending
                    }
                })
                .await;
                assert!(super::current_context().is_some(), "after waiting too");
                Ok(answer.expect("an answer"))
            })
        },
        |host: &Host, sum: i32| {
            host.applied.borrow_mut().push(format!("sum {sum}"));
            Ok(Commit::done())
        },
    );
    (id, answer)
}

#[test]
fn deferred_task_commits_result() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let (id, answer) = waiting(&hub);
    settle(&host, &hub, |hub| {
        hub.record(id).unwrap().state == State::Running
    });
    assert!(host.applied.borrow().is_empty());
    answer.send(Some(4)).unwrap();
    settle(&host, &hub, |hub| !hub.is_live(id));
    assert_eq!(state(&hub, id), State::Done);
    assert_eq!(*host.applied.borrow(), ["sum 4"]);
}

#[test]
fn panic_after_waiting_fails_task() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let (id, answer) = waiting(&hub);
    answer.send(None).unwrap();
    settle(&host, &hub, |hub| !hub.is_live(id));
    assert_eq!(state(&hub, id), State::Failed);
    assert!(host.applied.borrow().is_empty());
}

#[test]
fn disjoint_claims_allow_parallel_tasks() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let barrier = Arc::new(Barrier::new(2));
    let ids: Vec<u64> = (0..2)
        .map(|index| {
            let barrier = Arc::clone(&barrier);
            hub.borrow_mut().run(
                Spec::new("test", format!("Side {index}")).blocking(),
                move |_: &Host| {
                    Ok(move |_: &super::TaskContext| {
                        barrier.wait();
                        Ok(())
                    })
                },
                |_: &Host, ()| Ok(Commit::done()),
            )
        })
        .collect();
    settle(&host, &hub, |hub| ids.iter().all(|&id| !hub.is_live(id)));
    assert!(ids.iter().all(|&id| state(&hub, id) == State::Done));
}

#[test]
fn shared_claims_serialize_tasks_with_fresh_state() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let release = Arc::new(AtomicBool::new(false));
    let first = {
        let release = Arc::clone(&release);
        hub.borrow_mut().run(
            Spec::new("test", "First").claim("terrain").blocking(),
            move |_: &Host| {
                Ok(move |_: &super::TaskContext| {
                    while !release.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Ok(())
                })
            },
            |host: &Host, ()| {
                host.applied.borrow_mut().push("first".into());
                Ok(Commit::done())
            },
        )
    };
    let second = hub.borrow_mut().run(
        Spec::new("test", "Second").claim("terrain"),
        |host: &Host| {
            let seen = host.applied.borrow().len();
            Ok(move |_: &super::TaskContext| Ok(seen))
        },
        |host: &Host, seen: usize| {
            host.applied.borrow_mut().push(format!("second saw {seen}"));
            Ok(Commit::done())
        },
    );
    pump(&host, &hub, COMMIT_BUDGET);
    assert_eq!(state(&hub, first), State::Running);
    assert_eq!(state(&hub, second), State::Queued);
    let list = hub.borrow().describe();
    assert_eq!(list["live"][1]["waitingFor"], "First");
    release.store(true, Ordering::Relaxed);
    settle(&host, &hub, |hub| !hub.is_live(second));
    assert_eq!(
        *host.applied.borrow(),
        vec!["first".to_owned(), "second saw 1".to_owned()]
    );
}

#[test]
fn cancellation_discards_result_at_next_checkpoint() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let started = Arc::new(AtomicBool::new(false));
    let stopped = Arc::new(AtomicBool::new(false));
    let id = {
        let (started, stopped) = (Arc::clone(&started), Arc::clone(&stopped));
        hub.borrow_mut().run(
            Spec::new("test", "Long").blocking(),
            move |_: &Host| {
                Ok(move |ctx: &super::TaskContext| {
                    started.store(true, Ordering::Relaxed);
                    loop {
                        if let Err(error) = ctx.checkpoint() {
                            stopped.store(true, Ordering::Relaxed);
                            return Err(error);
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    #[allow(unreachable_code)]
                    Ok(())
                })
            },
            |_: &Host, ()| -> Result<Commit<Host>, TaskError> {
                panic!("a cancelled task never commits")
            },
        )
    };
    settle(&host, &hub, |_| started.load(Ordering::Relaxed));
    assert!(hub.borrow_mut().cancel(id).stopping());
    assert_eq!(state(&hub, id), State::Cancelled);
    let until = Instant::now() + Duration::from_secs(5);
    while !stopped.load(Ordering::Relaxed) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn cancelled_writer_retains_claims_until_exit() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let release = Arc::new(AtomicBool::new(false));
    let (began, running) = std::sync::mpsc::channel();
    let writer = {
        let release = Arc::clone(&release);
        hub.borrow_mut().run(
            Spec::new("test", "Writer")
                .claim("file")
                .writes()
                .blocking(),
            move |_: &Host| {
                Ok(move |_: &super::TaskContext| {
                    began.send(()).unwrap();
                    while !release.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Ok(())
                })
            },
            |_: &Host, ()| Ok(Commit::done()),
        )
    };
    let next = hub.borrow_mut().run(
        Spec::new("test", "Next").claim("file"),
        |_: &Host| Ok(|_: &super::TaskContext| Ok(())),
        |_: &Host, ()| Ok(Commit::done()),
    );
    pump(&host, &hub, COMMIT_BUDGET);
    running.recv_timeout(Duration::from_secs(5)).unwrap();
    hub.borrow_mut().cancel(writer);
    pump(&host, &hub, COMMIT_BUDGET);
    assert_eq!(state(&hub, writer), State::Cancelling);
    assert_eq!(state(&hub, next), State::Queued);
    release.store(true, Ordering::Relaxed);
    settle(&host, &hub, |hub| !hub.is_live(next));
    assert_eq!(state(&hub, writer), State::Cancelled);
    assert_eq!(state(&hub, next), State::Done);
}

#[test]
fn worker_panic_fails_only_own_task() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let id = hub.borrow_mut().run(
        Spec::new("test", "Breaks"),
        |_: &Host| {
            Ok(|_: &super::TaskContext| -> Result<(), TaskError> { panic!("index out of range") })
        },
        |_: &Host, ()| Ok(Commit::done()),
    );
    let fine = hub.borrow_mut().run(
        Spec::new("test", "Fine"),
        |_: &Host| Ok(|_: &super::TaskContext| Ok(())),
        |_: &Host, ()| Ok(Commit::done()),
    );
    settle(&host, &hub, |_| finished(&hub, id) && finished(&hub, fine));
    let record = hub.borrow().record(id).unwrap();
    assert_eq!(record.state, State::Failed);
    assert_eq!(record.error_detail.as_deref(), Some("index out of range"));
    assert_eq!(state(&hub, fine), State::Done);
}

#[test]
fn start_or_commit_failure_reports_message() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let refused = hub.borrow_mut().run(
        Spec::new("test", "Refused"),
        |_: &Host| -> Result<fn(&super::TaskContext) -> Result<(), TaskError>, TaskError> {
            Err(TaskError::failed("the place has no terrain"))
        },
        |_: &Host, ()| Ok(Commit::done()),
    );
    let stale = hub.borrow_mut().run(
        Spec::new("test", "Stale"),
        |_: &Host| Ok(|_: &super::TaskContext| Ok(())),
        |_: &Host, ()| -> Result<Commit<Host>, TaskError> {
            Err("the terrain changed while this ran".into())
        },
    );
    settle(&host, &hub, |_| {
        finished(&hub, refused) && finished(&hub, stale)
    });
    let error = |id| hub.borrow().record(id).unwrap().error;
    assert_eq!(error(refused).as_deref(), Some("the place has no terrain"));
    assert_eq!(
        error(stale).as_deref(),
        Some("the terrain changed while this ran")
    );
}

#[test]
fn commit_spans_multiple_frames() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    fn part(left: usize) -> Commit<Host> {
        Commit::more(move |host: &Host| {
            host.applied.borrow_mut().push(format!("part {left}"));
            Ok(if left == 1 {
                Commit::said("all parts")
            } else {
                part(left - 1)
            })
        })
    }
    let id = hub.borrow_mut().run(
        Spec::new("test", "Parts"),
        |_: &Host| Ok(|_: &super::TaskContext| Ok(3usize)),
        |_: &Host, parts: usize| Ok(part(parts)),
    );
    let until = Instant::now() + Duration::from_secs(5);
    while hub.borrow().is_live(id) {
        assert!(Instant::now() < until);
        pump(&host, &hub, Duration::ZERO);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(host.applied.borrow().len(), 3);
    assert_eq!(state(&hub, id), State::Done);
}

#[test]
fn matching_task_key_supersedes_previous_request() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let release = Arc::new(AtomicBool::new(false));
    let make = |hub: &Hub, value: i32| {
        let release = Arc::clone(&release);
        hub.borrow_mut().run(
            Spec::new("test", "Preview")
                .quiet()
                .supersede("map")
                .blocking(),
            move |_: &Host| {
                Ok(move |_: &super::TaskContext| {
                    while !release.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Ok(value)
                })
            },
            |host: &Host, value: i32| {
                host.applied.borrow_mut().push(value.to_string());
                Ok(Commit::done())
            },
        )
    };
    let old = make(&hub, 1);
    pump(&host, &hub, COMMIT_BUDGET);
    let new = make(&hub, 2);
    assert!(!hub.borrow().is_live(old));
    release.store(true, Ordering::Relaxed);
    settle(&host, &hub, |hub| !hub.is_live(new));
    assert_eq!(*host.applied.borrow(), vec!["2".to_owned()]);
    assert!(hub.borrow().record(new).is_none());
    assert_eq!(
        hub.borrow().describe()["finished"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn aggregate_progress_is_monotonic() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let id = hub.borrow_mut().run(
        Spec::new("test", "Stages").blocking(),
        |_: &Host| {
            Ok(|ctx: &super::TaskContext| {
                let read = ctx.part(0.0, 0.5);
                read.progress(1.0);
                let write = ctx.part(0.5, 1.0);
                write.stage("Writing");
                write.progress(0.5);
                read.progress(0.2);
                ctx.log("wrote half");
                std::thread::sleep(Duration::from_millis(200));
                Ok(())
            })
        },
        |_: &Host, ()| Ok(Commit::done()),
    );
    settle(&host, &hub, |hub| {
        hub.record(id).unwrap().fraction.is_some_and(|f| f >= 0.74)
    });
    let record = hub.borrow().record(id).unwrap();
    assert!((record.fraction.unwrap() - 0.75).abs() < 1e-4);
    assert_eq!(record.stage.as_deref(), Some("Writing"));
    assert_eq!(record.log, vec!["wrote half".to_owned()]);
    settle(&host, &hub, |hub| !hub.is_live(id));
}

#[test]
fn external_task_cancel_is_requested_then_completed() {
    let hub: Hub = RefCell::default();
    let id = hub.borrow_mut().track(Spec::new("plugin.job", "Scatter"));
    hub.borrow_mut()
        .report(id, Some(0.4), Some("Placing rocks".into()));
    hub.borrow_mut().cancel(id);
    assert_eq!(hub.borrow_mut().take_cancel_requests(), vec![id]);
    assert_eq!(state(&hub, id), State::Cancelling);
    hub.borrow_mut().end(id, State::Cancelled, None);
    let record = hub.borrow().record(id).unwrap();
    assert_eq!(record.state, State::Cancelled);
    assert_eq!(record.fraction, Some(0.4));
}

#[test]
fn quit_preserves_precious_tasks() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let release = Arc::new(AtomicBool::new(false));
    let spin = |spec: Spec| {
        let release = Arc::clone(&release);
        hub.borrow_mut().run(
            spec.blocking(),
            move |_: &Host| {
                Ok(move |_: &super::TaskContext| {
                    while !release.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Ok(())
                })
            },
            |_: &Host, ()| Ok(Commit::done()),
        )
    };
    let save = spin(Spec::new("project.save", "Saving").precious());
    let generate = spin(Spec::new("terrain.generate", "Generating"));
    pump(&host, &hub, COMMIT_BUDGET);
    assert_eq!(hub.borrow_mut().cancel_all(), 1);
    assert_eq!(state(&hub, generate), State::Cancelled);
    assert_eq!(state(&hub, save), State::Running);
    release.store(true, Ordering::Relaxed);
    settle(&host, &hub, |hub| !hub.is_live(save));
    assert_eq!(state(&hub, save), State::Done);
}

#[test]
fn update_is_emitted_once_per_change() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    assert!(hub.borrow_mut().take_update().is_some());
    assert!(hub.borrow_mut().take_update().is_none());
    let id = hub.borrow_mut().run(
        Spec::new("test", "Quick"),
        |_: &Host| Ok(|_: &super::TaskContext| Ok(())),
        |_: &Host, ()| Ok(Commit::done()),
    );
    assert!(hub.borrow_mut().take_update().is_some());
    settle(&host, &hub, |hub| !hub.is_live(id));
    let update = hub
        .borrow_mut()
        .take_update()
        .expect("finished is a change");
    assert_eq!(update.finished[0].state, TaskState::Done);
    assert_eq!(hub.borrow().taskbar().state, TaskbarState::None);
}

fn held(hub: &Hub, spec: Spec, release: &Arc<AtomicBool>, value: i32) -> u64 {
    let release = Arc::clone(release);
    hub.borrow_mut().run(
        spec.blocking(),
        move |_: &Host| {
            Ok(move |ctx: &super::TaskContext| {
                ctx.log("started");
                while !release.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(value)
            })
        },
        |host: &Host, value: i32| {
            host.applied.borrow_mut().push(value.to_string());
            Ok(Commit::said(format!("applied {value}")))
        },
    )
}

#[test]
fn save_cancellation_stops_at_write_start() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let release = Arc::new(AtomicBool::new(false));
    let writing = held(
        &hub,
        Spec::new("save", "Saving").claim("save").precious(),
        &release,
        1,
    );
    let waiting = held(
        &hub,
        Spec::new("save", "Saving").claim("save").precious(),
        &release,
        2,
    );
    pump(&host, &hub, COMMIT_BUDGET);
    assert_eq!(state(&hub, writing), State::Running);
    assert!(!hub.borrow_mut().cancel(writing).stopping());
    assert_eq!(hub.borrow().describe()["live"][0]["cancellable"], false);
    assert!(hub.borrow_mut().cancel(waiting).stopping());
    assert_eq!(state(&hub, waiting), State::Cancelled);
    release.store(true, Ordering::Relaxed);
    settle(&host, &hub, |hub| !hub.is_live(writing));
    assert_eq!(state(&hub, writing), State::Done);
    assert_eq!(*host.applied.borrow(), vec!["1".to_owned()]);
}

#[test]
fn late_cancellation_preserves_write_receipt() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let release = Arc::new(AtomicBool::new(false));
    let writer = held(&hub, Spec::new("assets", "Adding").writes(), &release, 7);
    pump(&host, &hub, COMMIT_BUDGET);
    settle(&host, &hub, |hub| {
        !hub.record(writer).unwrap().log.is_empty()
    });
    assert!(hub.borrow_mut().cancel(writer).stopping());
    assert_eq!(state(&hub, writer), State::Cancelling);
    assert!(hub.borrow_mut().cancel(writer).stopping());
    release.store(true, Ordering::Relaxed);
    settle(&host, &hub, |hub| !hub.is_live(writer));
    let record = hub.borrow().record(writer).unwrap();
    assert_eq!(record.state, State::Cancelled);
    assert_eq!(record.message.as_deref(), Some("applied 7"));
    assert_eq!(*host.applied.borrow(), vec!["7".to_owned()]);
}

#[test]
fn scene_exit_discards_unapplied_results() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let release = Arc::new(AtomicBool::new(false));
    let make = |place: &str, value: i32| {
        let done = Arc::clone(&done);
        let release = Arc::clone(&release);
        hub.borrow_mut().run(
            Spec::new("test", "Edit").place(Some(place)).blocking(),
            move |_: &Host| {
                Ok(move |_: &super::TaskContext| {
                    while !release.load(Ordering::Relaxed) {
                        std::thread::yield_now();
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                    Ok(value)
                })
            },
            |host: &Host, value: i32| {
                host.applied.borrow_mut().push(value.to_string());
                std::thread::sleep(COMMIT_BUDGET * 2);
                Ok(Commit::done())
            },
        )
    };
    let first = make("a", 1);
    let second = make("b", 2);
    pump(&host, &hub, COMMIT_BUDGET);
    release.store(true, Ordering::Relaxed);
    let until = Instant::now() + Duration::from_secs(5);
    while done.load(Ordering::Relaxed) < 2 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(20));
    pump(&host, &hub, Duration::ZERO);
    assert!(finished(&hub, first));
    assert!(hub.borrow().is_live(second));
    hub.borrow_mut().leave_scene("b");
    settle(&host, &hub, |hub| !hub.is_live(second));
    assert_eq!(state(&hub, second), State::Cancelled);
    assert_eq!(*host.applied.borrow(), vec!["1".to_owned()]);
}

#[test]
fn unanswered_spawn_cancels_on_drop() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let mut quick = hub
        .borrow_mut()
        .spawn(Spec::new("test", "Quick"), |_: &super::TaskContext| Ok(42));
    let until = Instant::now() + Duration::from_secs(5);
    let answer = loop {
        pump(&host, &hub, COMMIT_BUDGET);
        if let Some(answer) = quick.take() {
            break answer;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(answer, Ok(42));
    assert_eq!(quick.take(), None);
    let quick_id = quick.id();
    drop(quick);
    settle(&host, &hub, |hub| !hub.is_live(quick_id));
    assert_eq!(state(&hub, quick_id), State::Done);

    let stopped = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let slow = {
        let stopped = Arc::clone(&stopped);
        let started = Arc::clone(&started);
        hub.borrow_mut().spawn(
            Spec::new("test", "Slow").blocking(),
            move |ctx: &super::TaskContext| {
                started.store(true, Ordering::Relaxed);
                while ctx.checkpoint().is_ok() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                stopped.store(true, Ordering::Relaxed);
                Err::<(), _>(TaskError::Cancelled)
            },
        )
    };
    let slow_id = slow.id();
    settle(&host, &hub, |_| started.load(Ordering::Relaxed));
    drop(slow);
    settle(&host, &hub, |hub| !hub.is_live(slow_id));
    assert_eq!(state(&hub, slow_id), State::Cancelled);
    let until = Instant::now() + Duration::from_secs(5);
    while !stopped.load(Ordering::Relaxed) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }

    let release = Arc::new(AtomicBool::new(false));
    let mut holding = {
        let release = Arc::clone(&release);
        hub.borrow_mut().spawn(
            Spec::new("test", "Held").blocking(),
            move |_: &super::TaskContext| {
                while !release.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(1)
            },
        )
    };
    assert!(hub.borrow_mut().cancel(holding.id()).stopping());
    assert!(holding.take().is_some_and(|answer| answer.is_err()));
    release.store(true, Ordering::Relaxed);
}

#[test]
fn waiting_task_releases_compute_thread() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    let release = Arc::new(AtomicBool::new(false));
    let waiting: Vec<u64> = (0..super::pool::workers() + 1)
        .map(|index| held(&hub, Spec::new("test", "Waiting"), &release, index as i32))
        .collect();
    let compute = hub.borrow_mut().run(
        Spec::new("test", "Compute"),
        |_: &Host| Ok(|_: &super::TaskContext| Ok(())),
        |_: &Host, ()| Ok(Commit::done()),
    );
    settle(&host, &hub, |hub| !hub.is_live(compute));
    assert_eq!(state(&hub, compute), State::Done);
    release.store(true, Ordering::Relaxed);
    settle(&host, &hub, |hub| {
        waiting.iter().all(|&id| !hub.is_live(id))
    });
}

#[test]
fn quiet_tasks_skip_ui_notifications() {
    let host = Host::default();
    let hub: Hub = RefCell::default();
    hub.borrow_mut().take_update();
    let id = hub.borrow_mut().run(
        Spec::new("test", "Preview").quiet(),
        |_: &Host| {
            Ok(|ctx: &super::TaskContext| {
                ctx.progress(0.5);
                Ok(())
            })
        },
        |_: &Host, ()| Ok(Commit::done()),
    );
    assert!(hub.borrow_mut().take_update().is_none());
    settle(&host, &hub, |hub| !hub.is_live(id));
    assert!(hub.borrow_mut().take_update().is_none());
}

#[test]
fn current_cancel_flag_is_restored_after_unwinding() {
    let context = super::TaskContext::detached();
    context.cancel().set();
    let caught = std::panic::catch_unwind(|| {
        super::context::with_current(context.clone(), || {
            assert!(super::current_cancelled());
            panic!("work failed");
        });
    });
    assert!(caught.is_err());
    assert!(!super::current_cancelled());
}
