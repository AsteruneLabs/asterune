pub mod fs;
#[cfg(target_family = "wasm")]
pub mod pool;
pub mod thread;

pub fn complete<T: 'static>(
    work: impl Future<Output = T> + 'static,
    then: impl FnOnce(T) + 'static,
) {
    #[cfg(not(target_family = "wasm"))]
    then(pollster::block_on(work));
    #[cfg(target_family = "wasm")]
    {
        use std::task::{Context, Poll, Waker};
        let mut work = Box::pin(work);
        match work.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(done) => then(done),
            Poll::Pending => {
                wasm_bindgen_futures::spawn_local(async move { then(work.await) });
            }
        }
    }
}

pub mod time {
    pub use std::time::{Duration, TryFromFloatSecsError};
    pub use web_time::{Instant, SystemTime, SystemTimeError, UNIX_EPOCH};
}

pub const HAS_THREADS: bool = cfg!(not(target_family = "wasm"));

#[cfg(target_family = "wasm")]
static PROCESS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

#[cfg(target_family = "wasm")]
pub fn be_process(id: u32) {
    let _ = PROCESS.set(id);
}

pub fn process_id() -> u32 {
    #[cfg(target_family = "wasm")]
    {
        *PROCESS.get_or_init(|| 1 + (js_sys::Math::random() * f64::from(i32::MAX)) as u32)
    }
    #[cfg(not(target_family = "wasm"))]
    std::process::id()
}
