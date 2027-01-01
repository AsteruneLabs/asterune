use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use anyhow::{Result, anyhow};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    Breakpoint,
    Step,
    Pause,
    Panic,
    Exception,
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Stopped(StopReason),
    Running,
    Exited,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub level: u64,
    pub function: String,
    pub file: Option<PathBuf>,
    pub line: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub name: String,
    pub kind: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Breakpoint {
    pub file: PathBuf,
    pub line: i64,
    pub condition: Option<String>,
}

pub trait NativeDebugger: Send {
    fn pid(&self) -> u32;
    fn is_stopped(&self) -> bool;
    fn poll(&mut self) -> Vec<Event>;
    fn set_breakpoints(&mut self, breakpoints: &[Breakpoint], on_panic: bool) -> Vec<Option<i64>>;
    fn resume(&mut self) -> Result<()>;
    fn step_over(&mut self) -> Result<()>;
    fn step_into(&mut self) -> Result<()>;
    fn step_out(&mut self) -> Result<()>;
    fn pause(&mut self) -> Result<()>;
    fn stack(&mut self) -> Result<Vec<Frame>>;
    fn locals(&mut self, level: u64) -> Result<Vec<Local>>;
    fn evaluate(&mut self, level: u64, expression: &str) -> Result<String>;
    fn instance(&mut self, level: u64, handle: &str) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Support {
    pub available: bool,
    pub supported: bool,
    pub install: Option<String>,
}

pub fn support() -> Support {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Support {
            available: true,
            supported: true,
            install: None,
        }
    } else if cfg!(target_os = "linux") {
        let available = super::gdb::available();
        Support {
            available,
            supported: true,
            install: (!available).then(super::gdb::install_command),
        }
    } else {
        Support {
            available: false,
            supported: false,
            install: None,
        }
    }
}

pub struct Attaching {
    pub pid: u32,
    pub answer: Receiver<Result<Box<dyn NativeDebugger>>>,
}

impl Attaching {
    pub fn take(&self) -> Option<Result<Box<dyn NativeDebugger>>> {
        match self.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(anyhow!("debugger attach thread exited"))),
        }
    }
}

pub fn attach(pid: u32) -> Attaching {
    let (tx, answer) = channel();
    let _ = asterune_platform::thread::Builder::new()
        .name("studio-attach".into())
        .spawn(move || tx.send(attach_now(pid)));
    Attaching { pid, answer }
}

fn attach_now(pid: u32) -> Result<Box<dyn NativeDebugger>> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        Ok(Box::new(super::windows_debugger::WindowsDebugger::attach(
            pid,
        )?))
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        Ok(Box::new(super::gdb::Gdb::attach(pid)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_reports_failure_once_known() {
        let attaching = attach(i32::MAX as u32);
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(30);
        let answer = loop {
            if let Some(answer) = attaching.take() {
                break answer;
            }
            assert!(
                asterune_platform::time::Instant::now() < deadline,
                "it never answered"
            );
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(10));
        };
        assert!(answer.is_err());
    }
}
