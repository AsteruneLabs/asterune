pub(crate) fn os() -> String {
    let arch = std::env::consts::ARCH;
    match os_version() {
        Some(version) => format!("{version}, {arch}"),
        None => format!("{}, {arch}", std::env::consts::OS),
    }
}

pub(crate) fn hardware() -> String {
    let cpus = asterune_platform::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    let cpu = match cpu_name() {
        Some(name) => format!("{name} ({cpus} logical CPUs)"),
        None => format!("{cpus} logical CPUs"),
    };
    match memory_bytes() {
        Some(bytes) => format!("{cpu}, {:.1} GiB RAM", bytes as f64 / (1u64 << 30) as f64),
        None => cpu,
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn cpu_name() -> Option<String> {
    let text = asterune_platform::fs::read_to_string("/proc/cpuinfo").ok()?;
    text.lines()
        .find(|line| line.starts_with("model name") || line.starts_with("Hardware"))
        .and_then(|line| line.split_once(':'))
        .map(|(_, name)| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

#[cfg(target_os = "macos")]
pub fn cpu_name() -> Option<String> {
    sysctl_string(c"machdep.cpu.brand_string")
}

#[cfg(windows)]
pub fn cpu_name() -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let value = wide("ProcessorNameString");
    let mut name = [0u16; 256];
    let mut size = std::mem::size_of_val(&name) as u32;
    // Safety: the strings are NUL-terminated and `size` is the buffer's size
    // in bytes, which the call does not write past.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            name.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let length = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    let name = String::from_utf16_lossy(&name[..length]).trim().to_owned();
    (!name.is_empty()).then_some(name)
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
pub fn cpu_name() -> Option<String> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn os_version() -> Option<String> {
    let kernel = kernel_release();
    let pretty = asterune_platform::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|value| value.trim_matches('"').to_owned())
        });
    match (pretty, kernel) {
        (Some(pretty), Some(kernel)) => Some(format!("{pretty} (kernel {kernel})")),
        (None, Some(kernel)) => Some(format!("{} {kernel}", std::env::consts::OS)),
        (pretty, None) => pretty,
    }
}

#[cfg(unix)]
fn kernel_release() -> Option<String> {
    // Safety: `uname` writes only into `names`.
    unsafe {
        let mut names: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut names) != 0 {
            return None;
        }
        let release = std::ffi::CStr::from_ptr(names.release.as_ptr());
        Some(release.to_string_lossy().into_owned())
    }
}

#[cfg(target_os = "macos")]
pub fn os_version() -> Option<String> {
    let version = sysctl_string(c"kern.osproductversion");
    let kernel = kernel_release();
    match (version, kernel) {
        (Some(version), Some(kernel)) => Some(format!("macOS {version} (Darwin {kernel})")),
        (Some(version), None) => Some(format!("macOS {version}")),
        (None, kernel) => kernel.map(|kernel| format!("Darwin {kernel}")),
    }
}

#[cfg(target_os = "macos")]
fn sysctl_string(name: &std::ffi::CStr) -> Option<String> {
    let mut buffer = [0u8; 128];
    let mut length = buffer.len();
    // Safety: the buffer and its length describe writable memory.
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    let text = &buffer[..length.min(buffer.len())];
    let text = text.split(|byte| *byte == 0).next().unwrap_or_default();
    Some(String::from_utf8_lossy(text).into_owned())
}

#[cfg(windows)]
pub fn os_version() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    // Safety: the structure is sized as the call asks.
    unsafe {
        let mut info: OSVERSIONINFOW = std::mem::zeroed();
        info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        if RtlGetVersion(&mut info) != 0 {
            return None;
        }
        let name = if info.dwMajorVersion == 10 && info.dwBuildNumber >= 22_000 {
            "Windows 11"
        } else if info.dwMajorVersion == 10 {
            "Windows 10"
        } else {
            "Windows"
        };
        Some(format!(
            "{name} ({}.{}.{})",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        ))
    }
}

#[cfg(not(any(unix, windows)))]
pub fn os_version() -> Option<String> {
    None
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "android", target_os = "macos"))
))]
pub fn os_version() -> Option<String> {
    kernel_release().map(|kernel| format!("{} {kernel}", std::env::consts::OS))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn memory_bytes() -> Option<u64> {
    let text = asterune_platform::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|line| line.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

#[cfg(target_os = "macos")]
pub fn memory_bytes() -> Option<u64> {
    let mut bytes = 0u64;
    let mut length = std::mem::size_of::<u64>();
    // Safety: `bytes` and its size describe writable memory.
    let status = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut bytes as *mut u64).cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0).then_some(bytes)
}

#[cfg(windows)]
pub fn memory_bytes() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // Safety: the structure is sized as the call asks.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut status) != 0).then_some(status.ullTotalPhys)
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
pub fn memory_bytes() -> Option<u64> {
    None
}

pub fn peak_memory_bytes() -> Option<u64> {
    peak_rss()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peak_rss() -> Option<u64> {
    let text = asterune_platform::fs::read_to_string("/proc/self/status").ok()?;
    let line = text.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

#[cfg(target_os = "macos")]
fn peak_rss() -> Option<u64> {
    // Safety: `getrusage` writes only into `usage`.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        (libc::getrusage(libc::RUSAGE_SELF, &mut usage) == 0).then_some(usage.ru_maxrss as u64)
    }
}

#[cfg(windows)]
fn peak_rss() -> Option<u64> {
    windows_memory().map(|counters| counters.PeakWorkingSetSize as u64)
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
fn peak_rss() -> Option<u64> {
    None
}

pub fn resident_memory_bytes() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let text = asterune_platform::fs::read_to_string("/proc/self/status").ok()?;
        let line = text.lines().find(|line| line.starts_with("VmRSS:"))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        kib.checked_mul(1024)
    }
    #[cfg(windows)]
    {
        windows_memory().map(|counters| counters.WorkingSetSize as u64)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
    {
        None
    }
}

#[cfg(windows)]
fn windows_memory() -> Option<windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // Safety: the structure is sized as the call asks; the process handle is
    // this process's pseudo-handle.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        counters.cb = size;
        (GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) != 0).then_some(counters)
    }
}
