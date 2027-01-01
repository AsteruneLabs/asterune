use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use anyhow::Result;

use crate::render::{FullRenderer, Gfx, ParticleBatcher};
use crate::settings::{self, ClientSettings};

pub(crate) struct Building {
    thread: Option<asterune_platform::thread::JoinHandle<Result<Built>>>,
    state: Arc<AtomicU8>,
    settings: ClientSettings,
}

const UNDER_CONSTRUCTION: u8 = 0;
const READY: u8 = 1;
const ABANDONED: u8 = 2;

static UNDER_WAY: AtomicUsize = AtomicUsize::new(0);

struct Builder<Wake: Fn()> {
    state: Arc<AtomicU8>,
    wake: Wake,
}

impl<Wake: Fn()> Builder<Wake> {
    fn new(state: &Arc<AtomicU8>, wake: Wake) -> Self {
        UNDER_WAY.fetch_add(1, Ordering::AcqRel);
        Self {
            state: Arc::clone(state),
            wake,
        }
    }

    fn hand_over<T>(&self, built: Result<T>) -> Result<T> {
        if pass(&self.state, READY) {
            return built;
        }
        drop(built);
        Err(anyhow::anyhow!("the window this was built for has closed"))
    }
}

impl<Wake: Fn()> Drop for Builder<Wake> {
    fn drop(&mut self) {
        pass(&self.state, READY);
        UNDER_WAY.fetch_sub(1, Ordering::AcqRel);
        (self.wake)();
    }
}

fn pass(state: &AtomicU8, to: u8) -> bool {
    state
        .compare_exchange(UNDER_CONSTRUCTION, to, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

pub(super) fn under_way() -> bool {
    UNDER_WAY.load(Ordering::Acquire) > 0
}

struct Built {
    gfx: Gfx,
    particles: ParticleBatcher,
}

// SAFETY: a `Built` is made whole on the building thread and only leaves it as
// the thread's result, once the thread has ended. What keeps a renderer from
// being `Send` is `Rc`s: their other owners are inside the same `Built`, or
// were that thread's own (its stack and thread-locals, gone with it).
unsafe impl Send for Built {}

impl Building {
    pub(crate) fn start(
        renderer: FullRenderer,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let shaders = crate::render::builtin_shaders::current();
        let state = Arc::new(AtomicU8::new(UNDER_CONSTRUCTION));
        let builder = Builder::new(&state, wake);
        let thread = asterune_platform::thread::Builder::new()
            .name("build-renderer".to_owned())
            .stack_size(8 << 20)
            .spawn(move || {
                if let Some(shaders) = shaders {
                    crate::render::builtin_shaders::install(shaders);
                }
                builder.hand_over(renderer.build().map(|gfx| Built {
                    particles: crate::app::particle_batcher(&gfx),
                    gfx,
                }))
            })?;
        Ok(Self {
            thread: Some(thread),
            state,
            settings: settings::current(),
        })
    }

    pub(crate) fn finished(&self) -> bool {
        self.state.load(Ordering::Acquire) != UNDER_CONSTRUCTION
    }

    pub(crate) fn finish(mut self) -> Result<(Gfx, ParticleBatcher)> {
        let thread = self.thread.take().expect("a build is finished once");
        let Built { mut gfx, particles } = thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
        let settings = settings::current();
        if settings.profile() != self.settings.profile()
            || settings.anti_aliasing() != self.settings.anti_aliasing()
        {
            gfx.apply_quality(settings.profile());
        }
        Ok((gfx, particles))
    }
}

impl Drop for Building {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        if asterune_platform::thread::panicking() || !pass(&self.state, ABANDONED) {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod build_tests {
    use super::*;

    struct Product(std::sync::mpsc::Sender<bool>);

    impl Drop for Product {
        fn drop(&mut self) {
            let _ = self.0.send(UNDER_WAY.load(Ordering::Acquire) > 0);
        }
    }

    #[test]
    fn abandon_destroys_pending_build() {
        let state = Arc::new(AtomicU8::new(UNDER_CONSTRUCTION));
        let (destroyed, destroying) = std::sync::mpsc::channel();
        let builder = Builder::new(&state, || {});
        assert!(pass(&state, ABANDONED));
        assert!(builder.hand_over(Ok(Product(destroyed))).is_err());
        assert_eq!(destroying.try_recv(), Ok(true));
        drop(builder);
        assert_eq!(UNDER_WAY.load(Ordering::Acquire), 0);
    }

    #[test]
    fn finished_build_cannot_be_abandoned() {
        let state = Arc::new(AtomicU8::new(UNDER_CONSTRUCTION));
        let builder = Builder::new(&state, || {});
        assert_eq!(builder.hand_over(Ok(5)).unwrap(), 5);
        assert!(!pass(&state, ABANDONED));
    }

    #[test]
    fn panicked_build_is_ready_and_wakes() {
        let state = Arc::new(AtomicU8::new(UNDER_CONSTRUCTION));
        let (wake, woken) = std::sync::mpsc::channel();
        let builder = Builder::new(&state, move || wake.send(()).unwrap());
        let thread = asterune_platform::thread::spawn(move || {
            let _builder = builder;
            panic!("the driver refused");
        });
        assert!(thread.join().is_err());
        assert_eq!(state.load(Ordering::Acquire), READY);
        assert!(woken.try_recv().is_ok());
        assert_eq!(UNDER_WAY.load(Ordering::Acquire), 0);
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "a process for another test"]
    fn unfinished_build_process() {
        extern "C" fn on_exit() {
            // SAFETY: ends the process.
            unsafe { libc::_exit(7) }
        }
        // SAFETY: registers a function that lives as long as the process.
        unsafe { libc::atexit(on_exit) };
        UNDER_WAY.fetch_add(1, Ordering::AcqRel);
        let _ =
            crate::app::renderer_build::finish_process(Err(anyhow::anyhow!("the project is gone")));
    }

    #[cfg(unix)]
    #[test]
    fn unfinished_build_skips_exit_handlers() {
        let module = module_path!().split_once("::").unwrap().1;
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{module}::unfinished_build_process")])
            .args(["--ignored", "--nocapture"])
            .output()
            .unwrap();
        assert_eq!(ended.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&ended.stderr).contains("the project is gone"));
    }
}
