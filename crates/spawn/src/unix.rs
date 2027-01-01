use asterune_platform::fs::File;
use asterune_platform::time::Duration;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};

use super::{HELPER_ARG, Options, Piped};

const MESSAGE_LIMIT: usize = 1 << 20;
const REPLY_SPAWNED: u8 = 1;
const REPLY_FAILED: u8 = 2;
const REPLY_EXITED: u8 = 3;

#[derive(Default)]
struct Exit {
    status: Mutex<Option<i32>>,
    changed: Condvar,
}

struct Client {
    socket: OwnedFd,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::Sender<Result<(u32, Arc<Exit>), String>>>>,
    exits: Mutex<HashMap<u32, Arc<Exit>>>,
    gone: AtomicBool,
}

static CLIENT: OnceLock<Client> = OnceLock::new();

pub fn start() {
    if let Ok(exe) = std::env::current_exe() {
        start_with(&exe);
    }
}

pub fn start_with(program: &std::path::Path) {
    if CLIENT.get().is_some() {
        return;
    }
    let Ok((mine, theirs)) = socket_pair() else {
        return;
    };
    let started = Command::new(program)
        .arg(HELPER_ARG)
        .stdin(Stdio::from(theirs))
        .spawn();
    if started.is_err() {
        return;
    }
    let client = Client {
        socket: mine,
        next: AtomicU64::new(1),
        pending: Mutex::new(HashMap::new()),
        exits: Mutex::new(HashMap::new()),
        gone: AtomicBool::new(false),
    };
    if CLIENT.set(client).is_err() {
        return;
    }
    let _ = asterune_platform::thread::Builder::new()
        .name("spawn-replies".into())
        .spawn(read_replies);
}

fn read_replies() {
    let Some(client) = CLIENT.get() else {
        return;
    };
    let mut buffer = vec![0u8; 4096];
    loop {
        let Ok((length, _)) = receive(client.socket.as_raw_fd(), &mut buffer) else {
            break;
        };
        if length == 0 {
            break;
        }
        let mut reader = Reader::new(&buffer[..length]);
        match reader.u8() {
            Some(REPLY_SPAWNED) => {
                let (Some(id), Some(pid)) = (reader.u64(), reader.u32()) else {
                    continue;
                };
                let exit = Arc::new(Exit::default());
                lock(&client.exits).insert(pid, Arc::clone(&exit));
                if let Some(waiting) = lock(&client.pending).remove(&id) {
                    let _ = waiting.send(Ok((pid, exit)));
                }
            }
            Some(REPLY_FAILED) => {
                let (Some(id), Some(message)) = (reader.u64(), reader.bytes()) else {
                    continue;
                };
                if let Some(waiting) = lock(&client.pending).remove(&id) {
                    let _ = waiting.send(Err(String::from_utf8_lossy(message).into_owned()));
                }
            }
            Some(REPLY_EXITED) => {
                let (Some(pid), Some(status)) = (reader.u32(), reader.u32()) else {
                    continue;
                };
                if let Some(exit) = lock(&client.exits).remove(&pid) {
                    *lock(&exit.status) = Some(status as i32);
                    exit.changed.notify_all();
                }
            }
            _ => {}
        }
    }
    client.gone.store(true, Ordering::Release);
    lock(&client.pending).clear();
    for exit in lock(&client.exits).values() {
        exit.changed.notify_all();
    }
}

pub struct RemoteChild {
    pid: u32,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
    exit: Arc<Exit>,
}

impl RemoteChild {
    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = *lock(&self.exit.status) {
            return Ok(Some(ExitStatus::from_raw(status)));
        }
        Ok(self.lost().then(|| ExitStatus::from_raw(libc::SIGKILL)))
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        let mut status = lock(&self.exit.status);
        loop {
            if let Some(status) = *status {
                return Ok(ExitStatus::from_raw(status));
            }
            if self.lost() {
                return Ok(ExitStatus::from_raw(libc::SIGKILL));
            }
            status = self
                .exit
                .changed
                .wait_timeout(status, Duration::from_millis(50))
                .map(|(guard, _)| guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
    }

    pub fn kill(&mut self) -> io::Result<()> {
        if lock(&self.exit.status).is_some() || self.lost() {
            return Ok(());
        }
        // SAFETY: a plain signal to a pid this process was given.
        if unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) } != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }
        Ok(())
    }

    fn lost(&self) -> bool {
        CLIENT
            .get()
            .is_some_and(|client| client.gone.load(Ordering::Acquire))
            // SAFETY: signal 0 only asks whether the pid exists.
            && unsafe { libc::kill(self.pid as libc::pid_t, 0) } != 0
    }
}

pub fn spawn(command: &Command, piped: Piped) -> io::Result<RemoteChild> {
    spawn_with(command, piped, Options::default())
}

pub fn spawn_with(command: &Command, piped: Piped, options: Options) -> io::Result<RemoteChild> {
    let Some(client) = CLIENT.get() else {
        return Err(io::ErrorKind::NotConnected.into());
    };
    if client.gone.load(Ordering::Acquire) {
        return Err(io::ErrorKind::NotConnected.into());
    }
    let mut sent: Vec<OwnedFd> = Vec::new();
    let mut stdin = None;
    let mut stdout = None;
    let mut stderr = None;
    if piped.stdin {
        let (read, write) = pipe()?;
        sent.push(read);
        stdin = Some(File::from(write));
    }
    if piped.stdout {
        let (read, write) = pipe()?;
        sent.push(write);
        stdout = Some(File::from(read));
    }
    if piped.stderr {
        let (read, write) = pipe()?;
        sent.push(write);
        stderr = Some(File::from(read));
    }

    let mut environment: HashMap<OsString, OsString> = std::env::vars_os().collect();
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => {
                environment.insert(key.to_owned(), value.to_owned());
            }
            None => {
                environment.remove(key);
            }
        }
    }
    let id = client.next.fetch_add(1, Ordering::Relaxed);
    let mut message = Vec::new();
    put_u64(&mut message, id);
    put_bytes(&mut message, command.get_program().as_bytes());
    let args: Vec<_> = command.get_args().collect();
    put_u32(&mut message, args.len() as u32);
    for arg in args {
        put_bytes(&mut message, arg.as_bytes());
    }
    put_u32(&mut message, environment.len() as u32);
    for (key, value) in &environment {
        put_bytes(&mut message, key.as_bytes());
        put_bytes(&mut message, value.as_bytes());
    }
    match command.get_current_dir() {
        Some(dir) => {
            message.push(1);
            put_bytes(&mut message, dir.as_os_str().as_bytes());
        }
        None => message.push(0),
    }
    message.push(u8::from(piped.stdin) | u8::from(piped.stdout) << 1 | u8::from(piped.stderr) << 2);
    message.push(u8::from(options.own_group));
    put_u32(&mut message, options.nice as u32);
    if message.len() > MESSAGE_LIMIT {
        return Err(io::Error::other(
            "the command line and environment are too long",
        ));
    }

    let (answer, answered) = mpsc::channel();
    lock(&client.pending).insert(id, answer);
    let fds: Vec<RawFd> = sent.iter().map(AsRawFd::as_raw_fd).collect();
    if let Err(error) = send(client.socket.as_raw_fd(), &message, &fds) {
        lock(&client.pending).remove(&id);
        return Err(error);
    }
    drop(sent);
    match answered.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok((pid, exit))) => Ok(RemoteChild {
            pid,
            stdin,
            stdout,
            stderr,
            exit,
        }),
        Ok(Err(message)) => Err(io::Error::other(message)),
        Err(_) => {
            lock(&client.pending).remove(&id);
            Err(io::ErrorKind::NotConnected.into())
        }
    }
}

pub fn output(command: &mut Command) -> io::Result<Output> {
    let mut child = match spawn(
        command,
        Piped {
            stdin: false,
            stdout: true,
            stderr: true,
        },
    ) {
        Ok(child) => child,
        Err(error) if error.kind() == io::ErrorKind::NotConnected => return command.output(),
        Err(error) => return Err(error),
    };
    let mut stderr = child.stderr.take();
    let reading = asterune_platform::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stderr) = &mut stderr {
            let _ = stderr.read_to_end(&mut bytes);
        }
        bytes
    });
    let mut stdout = Vec::new();
    if let Some(out) = &mut child.stdout {
        out.read_to_end(&mut stdout)?;
    }
    let stderr = reading.join().unwrap_or_default();
    let status = child.wait()?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub fn detached(command: &mut Command) -> io::Result<()> {
    match spawn(command, Piped::NONE) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotConnected => command.spawn().map(|_| ()),
        Err(error) => Err(error),
    }
}

pub fn output_with_input(command: &mut Command, input: &[u8]) -> io::Result<Output> {
    let mut child = match spawn(command, Piped::ALL) {
        Ok(child) => child,
        Err(error) if error.kind() == io::ErrorKind::NotConnected => {
            use std::io::Write;
            let mut child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            let mut stdin = child.stdin.take().expect("piped");
            let input = input.to_vec();
            let writer = asterune_platform::thread::spawn(move || stdin.write_all(&input));
            let output = child.wait_with_output()?;
            let _ = writer.join();
            return Ok(output);
        }
        Err(error) => return Err(error),
    };
    let mut stdin = child.stdin.take();
    let input = input.to_vec();
    let writer = asterune_platform::thread::spawn(move || {
        use std::io::Write;
        if let Some(stdin) = &mut stdin {
            let _ = stdin.write_all(&input);
        }
    });
    let mut stderr = child.stderr.take();
    let reading = asterune_platform::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stderr) = &mut stderr {
            let _ = stderr.read_to_end(&mut bytes);
        }
        bytes
    });
    let mut stdout = Vec::new();
    if let Some(out) = &mut child.stdout {
        out.read_to_end(&mut stdout)?;
    }
    let _ = writer.join();
    let stderr = reading.join().unwrap_or_default();
    let status = child.wait()?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub fn serve() {
    // The socket came as standard input: moved off it (children must not
    // inherit it), with nothing in its place.
    // SAFETY: fd 0 is this process's own; duplicating it and replacing it
    // with /dev/null touches nothing else.
    let socket = unsafe {
        let socket = libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 3);
        if socket < 0 {
            return;
        }
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
        if null >= 0 {
            libc::dup2(null, 0);
            libc::close(null);
        }
        OwnedFd::from_raw_fd(socket)
    };
    let socket = Arc::new(socket);
    let mut buffer = vec![0u8; MESSAGE_LIMIT];
    loop {
        let Ok((length, fds)) = receive(socket.as_raw_fd(), &mut buffer) else {
            break;
        };
        if length == 0 {
            break;
        }
        let mut reader = Reader::new(&buffer[..length]);
        let Some(id) = reader.u64() else {
            continue;
        };
        let reply = match request(&mut reader, fds) {
            Ok(command) => command,
            Err(error) => Err(error),
        };
        match reply {
            Ok(mut child) => {
                let pid = child.id();
                let mut message = vec![REPLY_SPAWNED];
                put_u64(&mut message, id);
                put_u32(&mut message, pid);
                let _ = send(socket.as_raw_fd(), &message, &[]);
                let socket = Arc::clone(&socket);
                let _ = asterune_platform::thread::Builder::new()
                    .name("spawn-wait".into())
                    .spawn(move || {
                        let status = child.wait().map_or(libc::SIGKILL, ExitStatusExt::into_raw);
                        let mut message = vec![REPLY_EXITED];
                        put_u32(&mut message, pid);
                        put_u32(&mut message, status as u32);
                        let _ = send(socket.as_raw_fd(), &message, &[]);
                    });
            }
            Err(error) => {
                let mut message = vec![REPLY_FAILED];
                put_u64(&mut message, id);
                put_bytes(&mut message, error.to_string().as_bytes());
                let _ = send(socket.as_raw_fd(), &message, &[]);
            }
        }
    }
}

fn request(
    reader: &mut Reader<'_>,
    fds: Vec<OwnedFd>,
) -> io::Result<io::Result<std::process::Child>> {
    let malformed = || io::Error::other("a malformed request");
    let program = OsString::from_vec(reader.bytes().ok_or_else(malformed)?.to_vec());
    let mut command = Command::new(program);
    for _ in 0..reader.u32().ok_or_else(malformed)? {
        command.arg(OsString::from_vec(
            reader.bytes().ok_or_else(malformed)?.to_vec(),
        ));
    }
    command.env_clear();
    for _ in 0..reader.u32().ok_or_else(malformed)? {
        let key = OsString::from_vec(reader.bytes().ok_or_else(malformed)?.to_vec());
        let value = OsString::from_vec(reader.bytes().ok_or_else(malformed)?.to_vec());
        command.env(key, value);
    }
    if reader.u8().ok_or_else(malformed)? == 1 {
        command.current_dir(OsString::from_vec(
            reader.bytes().ok_or_else(malformed)?.to_vec(),
        ));
    }
    let mask = reader.u8().ok_or_else(malformed)?;
    if reader.u8().ok_or_else(malformed)? == 1 {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    let nice = reader.u32().ok_or_else(malformed)? as i32;
    if nice != 0 {
        // SAFETY: setpriority(2) is async-signal-safe and touches only the
        // child being started.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, move || {
                let current = libc::getpriority(libc::PRIO_PROCESS, 0);
                libc::setpriority(libc::PRIO_PROCESS, 0, current + nice);
                Ok(())
            });
        }
    }
    let mut fds = fds.into_iter();
    for (bit, stream) in [(1u8, 0), (2, 1), (4, 2)] {
        if mask & bit == 0 {
            continue;
        }
        let fd = fds.next().ok_or_else(malformed)?;
        match stream {
            0 => command.stdin(Stdio::from(fd)),
            1 => command.stdout(Stdio::from(fd)),
            _ => command.stderr(Stdio::from(fd)),
        };
    }
    Ok(command.spawn())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn socket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is the two ints socketpair writes.
    if unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both were just made and are owned here alone.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is the two ints pipe2 writes.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both were just made and are owned here alone.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn send(socket: RawFd, data: &[u8], fds: &[RawFd]) -> io::Result<()> {
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut libc::c_void,
        iov_len: data.len(),
    };
    // SAFETY: CMSG_SPACE only computes a size.
    let space = unsafe { libc::CMSG_SPACE(std::mem::size_of_val(fds) as u32) } as usize;
    let mut control = vec![0u8; space.max(1)];
    // SAFETY: a zeroed msghdr is valid; every pointer set below outlives the
    // sendmsg call, and the control buffer is CMSG_SPACE bytes for the fds.
    unsafe {
        let mut header: libc::msghdr = std::mem::zeroed();
        header.msg_iov = &mut iov;
        header.msg_iovlen = 1;
        if !fds.is_empty() {
            header.msg_control = control.as_mut_ptr().cast();
            header.msg_controllen = space as _;
            let cmsg = libc::CMSG_FIRSTHDR(&header);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of_val(fds) as u32) as _;
            std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(cmsg).cast(), fds.len());
        }
        loop {
            if libc::sendmsg(socket, &header, libc::MSG_NOSIGNAL) >= 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

fn receive(socket: RawFd, buffer: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
    let mut iov = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    // SAFETY: CMSG_SPACE only computes a size.
    let space = unsafe { libc::CMSG_SPACE((std::mem::size_of::<RawFd>() * 3) as u32) } as usize;
    let mut control = vec![0u8; space];
    // SAFETY: a zeroed msghdr is valid; its pointers outlive the call, and the
    // descriptors read back lie within the control buffer the kernel filled.
    unsafe {
        let mut header: libc::msghdr = std::mem::zeroed();
        header.msg_iov = &mut iov;
        header.msg_iovlen = 1;
        header.msg_control = control.as_mut_ptr().cast();
        header.msg_controllen = space as _;
        let length = loop {
            let length = libc::recvmsg(socket, &mut header, libc::MSG_CMSG_CLOEXEC);
            if length >= 0 {
                break length as usize;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        };
        let mut fds = Vec::new();
        let mut cmsg = libc::CMSG_FIRSTHDR(&header);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(cmsg).cast::<RawFd>();
                let count = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize)
                    / std::mem::size_of::<RawFd>();
                for index in 0..count {
                    fds.push(OwnedFd::from_raw_fd(data.add(index).read_unaligned()));
                }
            }
            cmsg = libc::CMSG_NXTHDR(&header, cmsg);
        }
        if header.msg_flags & libc::MSG_TRUNC != 0 {
            return Err(io::Error::other("a message too long"));
        }
        Ok((length, fds))
    }
}

fn put_u32(message: &mut Vec<u8>, value: u32) {
    message.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(message: &mut Vec<u8>, value: u64) {
    message.extend_from_slice(&value.to_le_bytes());
}

fn put_bytes(message: &mut Vec<u8>, bytes: &[u8]) {
    put_u32(message, bytes.len() as u32);
    message.extend_from_slice(bytes);
}

struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        if self.data.len() < count {
            return None;
        }
        let (taken, rest) = self.data.split_at(count);
        self.data = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = self.u32()? as usize;
        self.take(length)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn helper_child_responds_and_exits() {
        if std::env::args().any(|arg| arg == HELPER_ARG) {
            serve();
            return;
        }
        let Ok((mine, theirs)) = socket_pair() else {
            return;
        };
        let exe = std::env::current_exe().unwrap();
        let mut helper = Command::new(exe)
            .args([
                "--exact",
                "unix::tests::helper_child_responds_and_exits",
                "--nocapture",
                HELPER_ARG,
            ])
            .stdin(Stdio::from(theirs))
            .spawn()
            .unwrap();
        let client = Client {
            socket: mine,
            next: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            exits: Mutex::new(HashMap::new()),
            gone: AtomicBool::new(false),
        };
        assert!(CLIENT.set(client).is_ok());
        asterune_platform::thread::spawn(read_replies);

        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("read line; echo \"got $line $GREETING\"; echo oops >&2; exit 4")
            .env("GREETING", "hello");
        let mut child = spawn(&command, Piped::ALL).unwrap();
        assert!(child.id() > 0);
        writeln!(child.stdin.take().unwrap(), "word").unwrap();
        let mut out = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        let mut err = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut err)
            .unwrap();
        assert_eq!(out.trim(), "got word hello");
        assert_eq!(err.trim(), "oops");
        assert_eq!(child.wait().unwrap().code(), Some(4));

        let mut sleeper = Command::new("sleep");
        sleeper.arg("30");
        let mut child = spawn(&sleeper, Piped::NONE).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        assert!(child.wait().unwrap().signal().is_some());

        let missing = Command::new("/nonexistent/program");
        assert!(spawn(&missing, Piped::NONE).is_err());

        let _ = helper.kill();
        let _ = helper.wait();
    }
}
