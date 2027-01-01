#[cfg(all(unix, not(target_vendor = "apple")))]
mod unix;

#[cfg(all(unix, not(target_vendor = "apple")))]
pub use unix::{
    RemoteChild, detached, output, output_with_input, serve, spawn, spawn_with, start, start_with,
};

pub const HELPER_ARG: &str = "spawn-helper";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Piped {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub own_group: bool,
    pub nice: i32,
}

impl Piped {
    pub const NONE: Piped = Piped {
        stdin: false,
        stdout: false,
        stderr: false,
    };
    pub const ALL: Piped = Piped {
        stdin: true,
        stdout: true,
        stderr: true,
    };
}

pub enum Child {
    Own(std::process::Child),
    #[cfg(all(unix, not(target_vendor = "apple")))]
    Helped(RemoteChild),
}

impl Child {
    pub fn start(command: &mut std::process::Command, piped: Piped) -> std::io::Result<Self> {
        Self::start_with(command, piped, Options::default())
    }

    pub fn start_with(
        command: &mut std::process::Command,
        piped: Piped,
        options: Options,
    ) -> std::io::Result<Self> {
        match spawn_with(command, piped, options) {
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Ok(child) => return Ok(Self::Helped(child)),
            #[cfg(any(not(unix), target_vendor = "apple"))]
            Ok(_) => {}
            Err(error) if error.kind() != std::io::ErrorKind::NotConnected => return Err(error),
            Err(_) => {}
        }
        use std::process::Stdio;
        if piped.stdin {
            command.stdin(Stdio::piped());
        }
        if piped.stdout {
            command.stdout(Stdio::piped());
        }
        if piped.stderr {
            command.stderr(Stdio::piped());
        }
        #[cfg(target_os = "windows")]
        windows::set_flags(
            command,
            piped.stdin || piped.stdout || piped.stderr,
            options.nice,
        );
        command.spawn().map(Self::Own)
    }

    pub fn id(&self) -> u32 {
        match self {
            Self::Own(child) => child.id(),
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Self::Helped(child) => child.id(),
        }
    }

    pub fn take_stdin(&mut self) -> Option<Box<dyn std::io::Write + Send>> {
        match self {
            Self::Own(child) => child.stdin.take().map(|pipe| Box::new(pipe) as _),
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Self::Helped(child) => child.stdin.take().map(|pipe| Box::new(pipe) as _),
        }
    }

    pub fn take_stdout(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        match self {
            Self::Own(child) => child.stdout.take().map(|pipe| Box::new(pipe) as _),
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Self::Helped(child) => child.stdout.take().map(|pipe| Box::new(pipe) as _),
        }
    }

    pub fn take_stderr(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        match self {
            Self::Own(child) => child.stderr.take().map(|pipe| Box::new(pipe) as _),
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Self::Helped(child) => child.stderr.take().map(|pipe| Box::new(pipe) as _),
        }
    }

    pub fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        match self {
            Self::Own(child) => child.try_wait(),
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Self::Helped(child) => child.try_wait(),
        }
    }

    pub fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        match self {
            Self::Own(child) => child.wait(),
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Self::Helped(child) => child.wait(),
        }
    }

    pub fn kill(&mut self) -> std::io::Result<()> {
        match self {
            Self::Own(child) => child.kill(),
            #[cfg(all(unix, not(target_vendor = "apple")))]
            Self::Helped(child) => child.kill(),
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    pub(super) const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleWindow() -> *mut std::ffi::c_void;
    }

    pub(super) fn flags(has_console: bool, piped: bool, nice: i32) -> Option<u32> {
        let hide = piped && !has_console;
        let below = nice > 0;
        (hide || below).then_some(
            if hide { CREATE_NO_WINDOW } else { 0 }
                | if below {
                    BELOW_NORMAL_PRIORITY_CLASS
                } else {
                    0
                },
        )
    }

    pub(super) fn set_flags(command: &mut std::process::Command, piped: bool, nice: i32) {
        use std::os::windows::process::CommandExt;
        // SAFETY: takes no arguments and only reads this process's console.
        let has_console = !unsafe { GetConsoleWindow() }.is_null();
        if let Some(flags) = flags(has_console, piped, nice) {
            command.creation_flags(flags);
        }
    }
}

#[cfg(any(not(unix), target_vendor = "apple"))]
mod other {
    use std::io;
    use std::process::Command;

    use super::Piped;

    pub fn start() {}

    pub fn start_with(_program: &std::path::Path) {}

    pub fn serve() {}

    pub struct RemoteChild;

    pub fn spawn(_command: &Command, _piped: Piped) -> io::Result<RemoteChild> {
        Err(io::ErrorKind::NotConnected.into())
    }

    pub fn spawn_with(
        _command: &Command,
        _piped: Piped,
        _options: super::Options,
    ) -> io::Result<RemoteChild> {
        Err(io::ErrorKind::NotConnected.into())
    }

    pub fn output(command: &mut Command) -> io::Result<std::process::Output> {
        #[cfg(target_os = "windows")]
        super::windows::set_flags(command, true, 0);
        command.output()
    }

    pub fn detached(command: &mut Command) -> io::Result<()> {
        command.spawn().map(|_| ())
    }

    pub fn output_with_input(
        command: &mut Command,
        input: &[u8],
    ) -> io::Result<std::process::Output> {
        use std::io::Write;
        use std::process::Stdio;
        #[cfg(target_os = "windows")]
        super::windows::set_flags(command, true, 0);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped");
        let input = input.to_vec();
        let writer =
            asterune_platform::thread::Builder::new().spawn(move || stdin.write_all(&input))?;
        let output = child.wait_with_output()?;
        let _ = writer.join();
        Ok(output)
    }
}

#[cfg(any(not(unix), target_vendor = "apple"))]
pub use other::{
    RemoteChild, detached, output, output_with_input, serve, spawn, spawn_with, start, start_with,
};

#[cfg(all(test, target_vendor = "apple"))]
mod apple_tests {
    use std::io::{Read, Write};
    use std::process::Command;

    use super::*;

    #[test]
    fn child_start_pipes_streams_without_helper() {
        let mut command = Command::new("sh");
        command.args(["-c", "read line; echo \"got $line\"; echo oops >&2; exit 4"]);
        let mut child = Child::start(&mut command, Piped::ALL).unwrap();
        writeln!(child.take_stdin().unwrap(), "word").unwrap();
        let (mut out, mut err) = (String::new(), String::new());
        child
            .take_stdout()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        child
            .take_stderr()
            .unwrap()
            .read_to_string(&mut err)
            .unwrap();
        assert_eq!((out.as_str(), err.as_str()), ("got word\n", "oops\n"));
        assert_eq!(child.wait().unwrap().code(), Some(4));
    }

    #[test]
    fn detached_reports_missing_program() {
        let error = detached(&mut Command::new("/nonexistent/program")).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }
}

#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;

    #[test]
    fn console_parent_shares_console_with_piped_child() {
        assert_eq!(windows::flags(true, true, 0), None);
    }

    #[test]
    fn windowed_parent_hides_piped_child_console() {
        assert_eq!(windows::flags(false, true, 0), Some(0x0800_0000));
        assert_eq!(windows::flags(false, false, 0), None);
    }

    #[test]
    fn nice_child_starts_below_normal() {
        assert_eq!(windows::flags(true, true, 10), Some(0x0000_4000));
        assert_eq!(windows::flags(false, true, 10), Some(0x0800_4000));
    }

    #[test]
    fn nice_child_runs_below_normal() {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
            fn GetPriorityClass(process: *mut std::ffi::c_void) -> u32;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }

        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "more"]);
        let mut child = Child::start_with(
            &mut command,
            Piped {
                stdin: true,
                stdout: true,
                stderr: false,
            },
            Options {
                nice: 10,
                ..Options::default()
            },
        )
        .expect("spawn cmd");

        let priority = unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, child.id());
            assert!(!handle.is_null(), "OpenProcess failed");
            let class = GetPriorityClass(handle);
            CloseHandle(handle);
            class
        };
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(priority, 0x0000_4000, "BELOW_NORMAL_PRIORITY_CLASS");
    }
}
