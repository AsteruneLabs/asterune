const CHUNK: usize = 1 << 20;

struct Chunk {
    start: *mut u8,
    size: usize,
    used: usize,
}

#[derive(Default)]
pub struct Arena {
    chunks: Vec<Chunk>,
}

impl Arena {
    pub fn install(&mut self, code: &[u8]) -> Option<*const u8> {
        let size = code.len().next_multiple_of(16);
        if self.chunks.last().is_none_or(|c| c.used + size > c.size) {
            let want = size.max(CHUNK).next_multiple_of(page_size());
            let start = unsafe { map(want)? };
            self.chunks.push(Chunk {
                start,
                size: want,
                used: 0,
            });
        }
        let chunk = self.chunks.last_mut()?;
        unsafe {
            protect(chunk.start, chunk.size, false)?;
            let at = chunk.start.add(chunk.used);
            std::ptr::copy_nonoverlapping(code.as_ptr(), at, code.len());
            chunk.used += size;
            protect(chunk.start, chunk.size, true)?;
            flush_icache(at, code.len());
            log_code(at, code);
            Some(at)
        }
    }
}

fn log_code(at: *const u8, code: &[u8]) {
    use std::io::Write;
    if let Some(path) = std::env::var_os("LUAU_NATIVE_CODELOG")
        && let Ok(mut file) = asterune_platform::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let hex: String = code.iter().map(|byte| format!("{byte:02x}")).collect();
        let _ = writeln!(file, "{:x} {hex}", at as usize);
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        for chunk in &self.chunks {
            unsafe { unmap(chunk.start, chunk.size) };
        }
    }
}

fn page_size() -> usize {
    static PAGE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *PAGE.get_or_init(sys_page_size)
}

#[cfg(unix)]
fn sys_page_size() -> usize {
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) as usize }
}

#[cfg(unix)]
unsafe fn map(size: usize) -> Option<*mut u8> {
    unsafe {
        let p = libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        (p != libc::MAP_FAILED).then_some(p as *mut u8)
    }
}

#[cfg(unix)]
unsafe fn protect(p: *mut u8, size: usize, exec: bool) -> Option<()> {
    let prot = if exec {
        libc::PROT_READ | libc::PROT_EXEC
    } else {
        libc::PROT_READ | libc::PROT_WRITE
    };
    unsafe { (libc::mprotect(p as *mut _, size, prot) == 0).then_some(()) }
}

#[cfg(unix)]
unsafe fn unmap(p: *mut u8, size: usize) {
    unsafe {
        libc::munmap(p as *mut _, size);
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    pub const MEM_COMMIT_RESERVE: u32 = 0x1000 | 0x2000;
    pub const MEM_RELEASE: u32 = 0x8000;
    pub const PAGE_READWRITE: u32 = 0x04;
    pub const PAGE_EXECUTE_READ: u32 = 0x20;
    unsafe extern "system" {
        pub fn VirtualAlloc(addr: *mut c_void, size: usize, kind: u32, protect: u32)
        -> *mut c_void;
        pub fn VirtualProtect(addr: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
        pub fn VirtualFree(addr: *mut c_void, size: usize, kind: u32) -> i32;
    }
}

#[cfg(windows)]
fn sys_page_size() -> usize {
    4096
}

#[cfg(windows)]
unsafe fn map(size: usize) -> Option<*mut u8> {
    unsafe {
        let p = win::VirtualAlloc(
            std::ptr::null_mut(),
            size,
            win::MEM_COMMIT_RESERVE,
            win::PAGE_READWRITE,
        );
        (!p.is_null()).then_some(p as *mut u8)
    }
}

#[cfg(windows)]
unsafe fn protect(p: *mut u8, size: usize, exec: bool) -> Option<()> {
    let mut old = 0;
    let prot = if exec {
        win::PAGE_EXECUTE_READ
    } else {
        win::PAGE_READWRITE
    };
    unsafe { (win::VirtualProtect(p as *mut _, size, prot, &mut old) != 0).then_some(()) }
}

#[cfg(windows)]
unsafe fn unmap(p: *mut u8, _size: usize) {
    unsafe {
        win::VirtualFree(p as *mut _, 0, win::MEM_RELEASE);
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn flush_icache(p: *const u8, len: usize) {
    unsafe {
        let ctr: u64;
        std::arch::asm!("mrs {0}, ctr_el0", out(reg) ctr);
        let data_line = 4usize << ((ctr >> 16) & 0xf);
        let code_line = 4usize << (ctr & 0xf);
        let end = p as usize + len;
        for line in ((p as usize & !(data_line - 1))..end).step_by(data_line) {
            std::arch::asm!("dc cvau, {0}", in(reg) line);
        }
        std::arch::asm!("dsb ish");
        for line in ((p as usize & !(code_line - 1))..end).step_by(code_line) {
            std::arch::asm!("ic ivau, {0}", in(reg) line);
        }
        std::arch::asm!("dsb ish", "isb");
    }
}

#[cfg(not(target_arch = "aarch64"))]
unsafe fn flush_icache(_p: *const u8, _len: usize) {}
