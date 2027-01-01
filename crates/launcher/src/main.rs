#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use asterune_update::layout;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            tell(&format!("Asterune Studio: {message}"));
            ExitCode::FAILURE
        }
    }
}

fn tell(message: &str) {
    eprintln!("{message}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (text, title) = (wide(message), wide("Asterune Studio"));
        // Safety: both strings are NUL-terminated and outlive the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

fn studio(app: &Path) -> PathBuf {
    app.join(if cfg!(windows) {
        "asterune-studio.exe"
    } else {
        "asterune-studio"
    })
}

fn run() -> Result<ExitCode, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let executable = asterune_fs::canonicalize(&executable).unwrap_or(executable);
    let root = executable
        .parent()
        .ok_or("the launcher is not in a folder")?
        .to_path_buf();
    let (_, state) = layout::prepare(&root)
        .map_err(|error| format!("could not read the install at {}: {error}", root.display()))?;
    let program = studio(&layout::app_dir(&root, &state.current));
    if !program.is_file() {
        return Err(format!(
            "{} is missing; reinstall Asterune Studio",
            program.display()
        ));
    }
    let mut command = std::process::Command::new(&program);
    command.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = command.exec();
        Err(format!("could not start {}: {error}", program.display()))
    }
    #[cfg(windows)]
    {
        console_for(&mut command);
        let status = command
            .status()
            .map_err(|error| format!("could not start {}: {error}", program.display()))?;
        std::process::exit(status.code().unwrap_or(1))
    }
    #[cfg(not(any(unix, windows)))]
    {
        command
            .spawn()
            .map_err(|error| format!("could not start {}: {error}", program.display()))?;
        Ok(ExitCode::SUCCESS)
    }
}

#[cfg(windows)]
fn console_for(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Safety: plain calls with constant arguments.
    let attached = unsafe {
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        (output.is_null() || output == INVALID_HANDLE_VALUE)
            && AttachConsole(ATTACH_PARENT_PROCESS) != 0
    };
    if !attached {
        command.creation_flags(CREATE_NO_WINDOW);
    }
}
