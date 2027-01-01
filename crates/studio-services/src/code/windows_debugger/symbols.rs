use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::System::Diagnostics::Debug::*;
use windows_sys::Win32::System::Threading::{
    CreateMutexA, GetCurrentProcessId, INFINITE, ReleaseMutex, WaitForSingleObject,
};

const HIDDEN_LINES: [u32; 2] = [0xf00f00, 0xfeefee];

const SYMFLAG_REGISTER: u32 = 0x8;
const SYMFLAG_REGREL: u32 = 0x10;
const SYMFLAG_FRAMEREL: u32 = 0x20;
const SYMFLAG_NULL: u32 = 0x80000;

const NAME_LENGTH: usize = 1024;

pub(super) struct Lock(HANDLE);

pub(super) fn lock() -> Lock {
    static MUTEX: OnceLock<usize> = OnceLock::new();
    let mutex = *MUTEX.get_or_init(|| {
        // SAFETY: plain call with a NUL-terminated name.
        let name = format!("Local\\RustBacktraceMutex{:08X}\0", unsafe {
            GetCurrentProcessId()
        });
        unsafe { CreateMutexA(std::ptr::null(), 0, name.as_ptr()) as usize }
    }) as HANDLE;
    // SAFETY: a mutex handle this process keeps open for good.
    unsafe { WaitForSingleObject(mutex, INFINITE) };
    Lock(mutex)
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: held by this thread since `lock`.
        unsafe { ReleaseMutex(self.0) };
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub(super) struct Context(pub CONTEXT);

impl Context {
    pub fn full() -> Self {
        // SAFETY: CONTEXT is plain data.
        let mut context: Self = unsafe { std::mem::zeroed() };
        context.0.ContextFlags = CONTEXT_FULL_AMD64;
        context
    }

    pub fn register(&self, number: u32) -> Option<u64> {
        let c = &self.0;
        Some(match number {
            328 => c.Rax,
            329 => c.Rbx,
            330 => c.Rcx,
            331 => c.Rdx,
            332 => c.Rsi,
            333 => c.Rdi,
            334 => c.Rbp,
            335 => c.Rsp,
            336 => c.R8,
            337 => c.R9,
            338 => c.R10,
            339 => c.R11,
            340 => c.R12,
            341 => c.R13,
            342 => c.R14,
            343 => c.R15,
            17..=24 => {
                let wide = [c.Rax, c.Rcx, c.Rdx, c.Rbx, c.Rsp, c.Rbp, c.Rsi, c.Rdi];
                wide[(number - 17) as usize] & 0xffff_ffff
            }
            154..=161 | 252..=259 => {
                let index = if number >= 252 {
                    number - 252 + 8
                } else {
                    number - 154
                };
                // SAFETY: the union's save area is plain data either way.
                unsafe { c.Anonymous.FltSave.XmmRegisters[index as usize].Low }
            }
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LineAt {
    pub file: PathBuf,
    pub line: u32,
    pub start: u64,
}

#[derive(Clone, Copy)]
pub(super) struct WalkedFrame {
    pub pc: u64,
    pub frame: u64,
    pub context: Context,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Location {
    Address(u64),
    Register(u32),
    Unavailable,
}

#[derive(Clone, Debug)]
pub(super) struct LocalSymbol {
    pub name: String,
    pub location: Location,
    pub module: u64,
    pub type_id: u32,
}

pub(super) struct Symbols {
    process: HANDLE,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub(super) fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase()
}

struct SymbolBuffer(Vec<u64>);

impl SymbolBuffer {
    fn new() -> Self {
        let bytes = std::mem::size_of::<SYMBOL_INFOW>() + NAME_LENGTH * 2;
        let mut buffer = Self(vec![0; bytes.div_ceil(8)]);
        let info = buffer.info();
        info.SizeOfStruct = std::mem::size_of::<SYMBOL_INFOW>() as u32;
        info.MaxNameLen = NAME_LENGTH as u32;
        buffer
    }

    fn info(&mut self) -> &mut SYMBOL_INFOW {
        // SAFETY: the buffer is large and aligned enough for one.
        unsafe { &mut *(self.0.as_mut_ptr() as *mut SYMBOL_INFOW) }
    }

    fn name(&mut self) -> String {
        let info = self.info();
        let length = (info.NameLen as usize).min(NAME_LENGTH);
        // SAFETY: dbghelp wrote `NameLen` characters into the room after it.
        let name = unsafe { std::slice::from_raw_parts(info.Name.as_ptr(), length) };
        String::from_utf16_lossy(name)
    }
}

unsafe fn wide_text(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let mut length = 0;
    // SAFETY: NUL-terminated, from dbghelp.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}

impl Symbols {
    pub fn new(process: HANDLE, search: &Path) -> Option<Self> {
        let _lock = lock();
        let search = wide(&search.to_string_lossy());
        // SAFETY: plain calls; `search` outlives them.
        unsafe {
            SymSetOptions(
                SymGetOptions()
                    | SYMOPT_LOAD_LINES
                    | SYMOPT_UNDNAME
                    | SYMOPT_DEFERRED_LOADS
                    | SYMOPT_FAIL_CRITICAL_ERRORS
                    | SYMOPT_NO_PROMPTS,
            );
            (SymInitializeW(process, search.as_ptr(), 0) != 0).then_some(Self { process })
        }
    }

    pub fn load_module(&self, path: &Path, base: u64, size: u32) {
        let _lock = lock();
        let path = wide(&path.to_string_lossy());
        // SAFETY: `path` outlives the call.
        unsafe {
            SymLoadModuleExW(
                self.process,
                std::ptr::null_mut(),
                path.as_ptr(),
                std::ptr::null(),
                base,
                size,
                std::ptr::null(),
                0,
            );
        }
    }

    pub fn unload_module(&self, base: u64) {
        let _lock = lock();
        // SAFETY: plain call.
        unsafe { SymUnloadModule64(self.process, base) };
    }

    pub fn lines_in(&self, base: u64, file: &Path) -> Vec<(u64, u32)> {
        unsafe extern "system" fn each(
            info: *const SRCCODEINFOW,
            context: *const c_void,
        ) -> windows_sys::core::BOOL {
            // SAFETY: dbghelp passes a filled-in record and our context.
            let (info, found) =
                unsafe { (&*info, &mut *(context as *mut Vec<(u64, u32, String)>)) };
            let end = info
                .FileName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.FileName.len());
            found.push((
                info.Address,
                info.LineNumber,
                String::from_utf16_lossy(&info.FileName[..end]),
            ));
            1
        }
        let Some(name) = file.file_name() else {
            return Vec::new();
        };
        let mask = wide(&format!("*\\{}", name.to_string_lossy()));
        let mut found: Vec<(u64, u32, String)> = Vec::new();
        {
            let _lock = lock();
            // SAFETY: the callback writes only to `found`, which outlives it.
            unsafe {
                SymEnumLinesW(
                    self.process,
                    base,
                    std::ptr::null(),
                    mask.as_ptr(),
                    Some(each),
                    &mut found as *mut _ as *const c_void,
                );
            }
        }
        let key = path_key(file);
        found
            .into_iter()
            .filter(|(_, line, name)| {
                !HIDDEN_LINES.contains(line) && path_key(Path::new(name)) == key
            })
            .map(|(address, line, _)| (address, line))
            .collect()
    }

    pub fn function_at(&self, address: u64) -> Option<(String, u64)> {
        let mut buffer = SymbolBuffer::new();
        let mut displacement = 0;
        let _lock = lock();
        // SAFETY: the buffer is set up as dbghelp wants.
        let found =
            unsafe { SymFromAddrW(self.process, address, &mut displacement, buffer.info()) != 0 };
        found.then(|| {
            let start = buffer.info().Address;
            (buffer.name(), start)
        })
    }

    pub fn named(&self, name: &str) -> Option<(u64, u64, u32)> {
        let mut buffer = SymbolBuffer::new();
        let name = wide(name);
        let _lock = lock();
        // SAFETY: as above.
        let found = unsafe { SymFromNameW(self.process, name.as_ptr(), buffer.info()) != 0 };
        found.then(|| {
            let info = buffer.info();
            (info.Address, info.ModBase, info.TypeIndex)
        })
    }

    pub fn line_at(&self, address: u64) -> Option<LineAt> {
        // SAFETY: plain data.
        let mut line: IMAGEHLP_LINEW64 = unsafe { std::mem::zeroed() };
        line.SizeOfStruct = std::mem::size_of::<IMAGEHLP_LINEW64>() as u32;
        let mut displacement = 0;
        let _lock = lock();
        // SAFETY: as above; the file name is copied before the lock goes.
        unsafe {
            if SymGetLineFromAddrW64(self.process, address, &mut displacement, &mut line) == 0
                || HIDDEN_LINES.contains(&line.LineNumber)
            {
                return None;
            }
            Some(LineAt {
                file: PathBuf::from(wide_text(line.FileName)),
                line: line.LineNumber,
                start: line.Address,
            })
        }
    }

    pub fn walk(&self, thread: HANDLE, context: &Context, most: usize) -> Vec<WalkedFrame> {
        let mut context = *context;
        // SAFETY: plain data.
        let mut frame: STACKFRAME64 = unsafe { std::mem::zeroed() };
        frame.AddrPC.Offset = context.0.Rip;
        frame.AddrPC.Mode = AddrModeFlat;
        frame.AddrStack.Offset = context.0.Rsp;
        frame.AddrStack.Mode = AddrModeFlat;
        frame.AddrFrame.Offset = context.0.Rbp;
        frame.AddrFrame.Mode = AddrModeFlat;
        let mut frames: Vec<WalkedFrame> = Vec::new();
        let _lock = lock();
        while frames.len() < most {
            // SAFETY: dbghelp reads the game's memory through `process` and
            // unwinds `context` in place, to the frame it returns.
            let walked = unsafe {
                StackWalk64(
                    u32::from(
                        windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_AMD64,
                    ),
                    self.process,
                    thread,
                    &mut frame,
                    &mut context.0 as *mut CONTEXT as *mut c_void,
                    None,
                    Some(SymFunctionTableAccess64),
                    Some(SymGetModuleBase64),
                    None,
                )
            };
            if walked == 0 || frame.AddrPC.Offset == 0 {
                break;
            }
            if frames.last().is_some_and(|last| {
                last.pc == frame.AddrPC.Offset && last.context.0.Rsp == context.0.Rsp
            }) {
                break;
            }
            frames.push(WalkedFrame {
                pc: frame.AddrPC.Offset,
                frame: frame.AddrFrame.Offset,
                context,
            });
        }
        frames
    }

    pub fn locals(&self, frame: &WalkedFrame, caller: bool) -> Vec<LocalSymbol> {
        struct Found<'a> {
            frame: &'a WalkedFrame,
            locals: Vec<LocalSymbol>,
        }
        unsafe extern "system" fn each(
            info: *const SYMBOL_INFOW,
            _size: u32,
            context: *const c_void,
        ) -> windows_sys::core::BOOL {
            // SAFETY: dbghelp passes a filled-in symbol and our context.
            let (info, found) = unsafe { (&*info, &mut *(context as *mut Found)) };
            let name = String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(info.Name.as_ptr(), info.NameLen as usize)
            });
            let name = name.trim_end_matches('\0').to_owned();
            let flags = info.Flags;
            let location = if flags & SYMFLAG_NULL != 0 {
                Location::Unavailable
            } else if flags & SYMFLAG_REGREL != 0 {
                match found.frame.context.register(info.Register) {
                    Some(base) => Location::Address(base.wrapping_add(info.Address)),
                    None => Location::Unavailable,
                }
            } else if flags & SYMFLAG_FRAMEREL != 0 {
                Location::Address(found.frame.frame.wrapping_add(info.Address))
            } else if flags & SYMFLAG_REGISTER != 0 {
                Location::Register(info.Register)
            } else {
                Location::Address(info.Address)
            };
            found.locals.push(LocalSymbol {
                name,
                location,
                module: info.ModBase,
                type_id: info.TypeIndex,
            });
            1
        }
        // SAFETY: plain data.
        let mut scope: IMAGEHLP_STACK_FRAME = unsafe { std::mem::zeroed() };
        scope.InstructionOffset = if caller { frame.pc - 1 } else { frame.pc };
        scope.StackOffset = frame.context.0.Rsp;
        scope.FrameOffset = frame.frame;
        let mut found = Found {
            frame,
            locals: Vec::new(),
        };
        let _lock = lock();
        // SAFETY: the callback writes only to `found`, which outlives it.
        unsafe {
            SymSetContext(self.process, &scope, std::ptr::null());
            SymEnumSymbolsW(
                self.process,
                0,
                std::ptr::null(),
                Some(each),
                &mut found as *mut _ as *const c_void,
            );
        }
        found.locals
    }

    pub fn type_u32(&self, module: u64, id: u32, what: IMAGEHLP_SYMBOL_TYPE_INFO) -> Option<u32> {
        let mut value = 0u32;
        let _lock = lock();
        // SAFETY: `what` answers with a 32-bit value.
        (unsafe {
            SymGetTypeInfo(
                self.process,
                module,
                id,
                what,
                &mut value as *mut u32 as *mut c_void,
            )
        } != 0)
            .then_some(value)
    }

    pub fn type_u64(&self, module: u64, id: u32, what: IMAGEHLP_SYMBOL_TYPE_INFO) -> Option<u64> {
        let mut value = 0u64;
        let _lock = lock();
        // SAFETY: `what` answers with a 64-bit value.
        (unsafe {
            SymGetTypeInfo(
                self.process,
                module,
                id,
                what,
                &mut value as *mut u64 as *mut c_void,
            )
        } != 0)
            .then_some(value)
    }

    pub fn type_name(&self, module: u64, id: u32) -> Option<String> {
        let mut name: *mut u16 = std::ptr::null_mut();
        let _lock = lock();
        // SAFETY: dbghelp allocates the name; it is freed here.
        unsafe {
            if SymGetTypeInfo(
                self.process,
                module,
                id,
                TI_GET_SYMNAME,
                &mut name as *mut _ as *mut c_void,
            ) == 0
                || name.is_null()
            {
                return None;
            }
            let text = wide_text(name);
            LocalFree(name as *mut c_void);
            Some(text)
        }
    }

    pub fn children(&self, module: u64, id: u32) -> Vec<u32> {
        let count = self.type_u32(module, id, TI_GET_CHILDRENCOUNT).unwrap_or(0) as usize;
        if count == 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u32; 2 + count];
        buffer[0] = count as u32;
        let _lock = lock();
        // SAFETY: the buffer has room for `count` ids.
        let found = unsafe {
            SymGetTypeInfo(
                self.process,
                module,
                id,
                TI_FINDCHILDREN,
                buffer.as_mut_ptr() as *mut c_void,
            ) != 0
        };
        if found {
            buffer.split_off(2)
        } else {
            Vec::new()
        }
    }

    pub fn constant(&self, module: u64, id: u32) -> Option<i128> {
        let mut variant = [0u64; 3];
        let _lock = lock();
        // SAFETY: room for a VARIANT.
        if unsafe {
            SymGetTypeInfo(
                self.process,
                module,
                id,
                TI_GET_VALUE,
                variant.as_mut_ptr() as *mut c_void,
            )
        } == 0
        {
            return None;
        }
        let kind = (variant[0] & 0xffff) as u16;
        let bits = variant[1];
        Some(match kind {
            16 => i128::from(bits as i8),
            17 => i128::from(bits as u8),
            2 | 11 => i128::from(bits as i16),
            18 => i128::from(bits as u16),
            3 | 22 => i128::from(bits as i32),
            19 | 23 => i128::from(bits as u32),
            20 => i128::from(bits as i64),
            21 => i128::from(bits),
            _ => return None,
        })
    }

    pub fn type_by_name(&self, module: u64, name: &str) -> Option<u32> {
        let mut buffer = SymbolBuffer::new();
        let name = wide(name);
        let _lock = lock();
        // SAFETY: as above.
        let found =
            unsafe { SymGetTypeFromNameW(self.process, module, name.as_ptr(), buffer.info()) != 0 };
        found.then(|| buffer.info().TypeIndex)
    }
}

impl Drop for Symbols {
    fn drop(&mut self) {
        let _lock = lock();
        // SAFETY: started in `new`.
        unsafe { SymCleanup(self.process) };
    }
}
