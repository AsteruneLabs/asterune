use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
}

type Listener = Box<dyn Fn(Stream, &str) + Send>;

fn listeners() -> &'static Mutex<Vec<Listener>> {
    static LISTENERS: OnceLock<Mutex<Vec<Listener>>> = OnceLock::new();
    LISTENERS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn listen(listener: impl Fn(Stream, &str) + Send + 'static) {
    if let Ok(mut all) = listeners().lock() {
        all.push(Box::new(listener));
    }
}

const ANDROID_LOG_INFO: i32 = 4;
const ANDROID_LOG_WARN: i32 = 5;
const ANDROID_LOG_ERROR: i32 = 6;

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(
        priority: i32,
        tag: *const libc::c_char,
        text: *const libc::c_char,
    ) -> i32;
}

pub fn log(tag: &str, stream: Stream, line: &str) {
    let lowered = line.to_ascii_lowercase();
    let priority = if lowered.contains("panicked at") || lowered.starts_with("error") {
        ANDROID_LOG_ERROR
    } else if stream == Stream::Err && lowered.starts_with("warning") {
        ANDROID_LOG_WARN
    } else {
        ANDROID_LOG_INFO
    };
    if line.starts_with('\u{1e}') {
        return;
    }
    let (Ok(tag), Ok(text)) = (CString::new(tag), CString::new(line.replace('\0', " "))) else {
        return;
    };
    // SAFETY: both are valid NUL-terminated strings for the call's duration.
    unsafe {
        __android_log_write(priority, tag.as_ptr(), text.as_ptr());
    }
}

fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for the two descriptors pipe writes.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: pipe succeeded, so both are open descriptors this code owns.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn redirect(stream: Stream, target: i32, tag: &'static str) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let (read, write) = pipe()?;
    // SAFETY: both descriptors are open; dup2 replaces `target` atomically.
    if unsafe { libc::dup2(write.as_raw_fd(), target) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    drop(write);
    std::thread::Builder::new()
        .name(format!("stdio-{stream:?}").to_lowercase())
        .spawn(move || {
            let reader = BufReader::new(std::fs::File::from(read));
            for line in reader.lines().map_while(Result::ok) {
                log(tag, stream, &line);
                if let Ok(all) = listeners().lock() {
                    for listener in all.iter() {
                        listener(stream, &line);
                    }
                }
            }
        })?;
    Ok(())
}

pub fn capture(tag: &'static str) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for (stream, fd) in [(Stream::Out, 1), (Stream::Err, 2)] {
            if let Err(error) = redirect(stream, fd, tag) {
                log(
                    tag,
                    Stream::Err,
                    &format!("error: could not capture {stream:?}: {error}"),
                );
            }
        }
    });
}

pub fn feed_stdin() -> std::io::Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    let (read, write) = pipe()?;
    // SAFETY: both descriptors are open; dup2 replaces fd 0 atomically.
    if unsafe { libc::dup2(read.as_raw_fd(), 0) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    drop(read);
    Ok(std::fs::File::from(write))
}
