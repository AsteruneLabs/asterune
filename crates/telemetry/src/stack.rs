use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;

use crate::schema::{Address, STACK_LIMIT, Symbols};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Image {
    pub start: usize,
    pub end: Option<usize>,
    pub base: usize,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NativeStack {
    pub frames: Vec<usize>,
    pub images: Vec<Image>,
}

impl NativeStack {
    pub fn read_line(&mut self, line: &str, maps: bool) -> bool {
        if let Some(rest) = line.strip_prefix("frame ") {
            if let Some(ip) = address(rest.trim()) {
                self.frames.push(ip);
            }
            return true;
        }
        if let Some(rest) = line.strip_prefix("image ") {
            let (base, path) = rest.split_once(' ').unwrap_or((rest, ""));
            if let Some(base) = address(base) {
                self.images.push(Image {
                    start: base,
                    end: None,
                    base,
                    path: path.trim().to_owned(),
                });
            }
            return true;
        }
        maps && self.read_mapping(line)
    }

    fn read_mapping(&mut self, line: &str) -> bool {
        let mut fields = line.split_whitespace();
        let (Some(range), Some(_perms), Some(offset), Some(_dev), Some(_inode)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return false;
        };
        let path = fields.collect::<Vec<_>>().join(" ");
        let Some((start, end)) = range.split_once('-') else {
            return false;
        };
        let (Ok(start), Ok(end), Ok(offset)) = (
            usize::from_str_radix(start, 16),
            usize::from_str_radix(end, 16),
            usize::from_str_radix(offset, 16),
        ) else {
            return false;
        };
        if path.starts_with('/') {
            self.images.push(Image {
                start,
                end: Some(end),
                base: start.wrapping_sub(offset),
                path,
            });
        }
        true
    }

    pub fn finish(&mut self) {
        let firsts: Vec<(String, usize)> = self
            .images
            .iter()
            .filter(|image| image.end.is_some() && image.base == image.start)
            .map(|image| (image.path.clone(), image.start))
            .collect();
        for image in &mut self.images {
            if image.end.is_some()
                && let Some((_, base)) = firsts.iter().find(|(path, _)| *path == image.path)
            {
                image.base = *base;
            }
        }
    }

    fn image_of(&self, ip: usize) -> Option<&Image> {
        self.images
            .iter()
            .find(|image| {
                image
                    .end
                    .is_some_and(|end| (image.start..end).contains(&ip))
            })
            .or_else(|| {
                self.images
                    .iter()
                    .filter(|image| image.end.is_none() && image.start <= ip)
                    .max_by_key(|image| image.start)
            })
    }
}

pub(crate) fn addresses(stack: &NativeStack) -> Vec<Address> {
    stack
        .frames
        .iter()
        .take(STACK_LIMIT)
        .map(|&ip| match stack.image_of(ip) {
            Some(image) => in_module(&image.path, ip - image.base),
            None => outside_modules(),
        })
        .collect()
}

pub(crate) fn addresses_here(ips: &[usize]) -> Vec<Address> {
    ips.iter()
        .take(STACK_LIMIT)
        .map(|&ip| match module_of(ip) {
            Some((base, path)) => in_module(&path, ip - base),
            None => outside_modules(),
        })
        .collect()
}

pub fn stack_lines() -> String {
    let mut ips = Vec::new();
    backtrace::trace(|frame| {
        ips.push(frame.ip() as usize);
        ips.len() < STACK_LIMIT * 2
    });
    let mut text = String::new();
    let mut images: Vec<(usize, String)> = Vec::new();
    for &ip in &ips {
        text.push_str(&format!("frame {ip:#018x}\n"));
        if let Some(image) = module_of(ip)
            && !images.contains(&image)
        {
            images.push(image);
        }
    }
    for (base, path) in images {
        text.push_str(&format!("image {base:#018x} {path}\n"));
    }
    text
}

fn in_module(path: &str, offset: usize) -> Address {
    let name = file_name(path);
    Address {
        module: if reportable_module(&name) {
            name
        } else {
            OTHER_MODULE.to_owned()
        },
        offset: offset as u64,
    }
}

fn outside_modules() -> Address {
    Address {
        module: String::new(),
        offset: 0,
    }
}

pub const OTHER_MODULE: &str = "other";

pub fn reportable_module(name: &str) -> bool {
    const SYSTEM: &[&str] = &[
        "ld-linux",
        "linux-vdso",
        "libc.",
        "libc-",
        "libm.",
        "libdl.",
        "libpthread.",
        "librt.",
        "libgcc_s",
        "libstdc++",
        "libz.",
        "libdbus-",
        "libsystemd",
        "libudev",
        "libvulkan",
        "libGL",
        "libEGL",
        "libGLX",
        "libGLdispatch",
        "libgbm",
        "libdrm",
        "libnvidia-",
        "libcuda",
        "libLLVM",
        "libvulkan_",
        "radeonsi",
        "iris_dri",
        "swrast",
        "libX11",
        "libXext",
        "libXcursor",
        "libXi",
        "libXrandr",
        "libxcb",
        "libxkbcommon",
        "libwayland-",
        "libdecor",
        "libasound",
        "libpulse",
        "libpipewire",
        "libjack",
        "libfontconfig",
        "libfreetype",
        "libgtk-",
        "libgdk-",
        "libglib-",
        "libgobject-",
        "libgio-",
        "ntdll.dll",
        "kernel32.dll",
        "kernelbase.dll",
        "user32.dll",
        "gdi32.dll",
        "win32u.dll",
        "ucrtbase.dll",
        "msvcrt.dll",
        "msvcp",
        "vcruntime",
        "combase.dll",
        "ole32.dll",
        "shell32.dll",
        "d3d12",
        "d3d11.dll",
        "dxgi.dll",
        "dxcore.dll",
        "vulkan-1.dll",
        "nvoglv64.dll",
        "nvwgf2umx.dll",
        "amdvlk64.dll",
        "igvk64.dll",
        "atio6axx.dll",
        "xinput",
        "dsound.dll",
        "mmdevapi.dll",
        "audioses.dll",
        "libsystem_",
        "libdyld",
        "libobjc",
        "libc++",
        "dyld",
        "CoreFoundation",
        "Foundation",
        "AppKit",
        "Metal",
        "MetalKit",
        "QuartzCore",
        "CoreGraphics",
        "IOKit",
        "CoreAudio",
        "AudioToolbox",
        "HIToolbox",
        "libMoltenVK",
        "AGXMetal",
    ];
    let name = name.to_ascii_lowercase();
    name.starts_with("asterune")
        || SYSTEM
            .iter()
            .any(|prefix| name.starts_with(&prefix.to_ascii_lowercase()))
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[cfg(unix)]
fn module_of(ip: usize) -> Option<(usize, String)> {
    // Safety: `dladdr` only reads the loader's tables; the name it gives is
    // the loader's own, alive while the module is loaded.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(ip as *const c_void, &mut info) == 0 || info.dli_fbase.is_null() {
            return None;
        }
        let name = if info.dli_fname.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(info.dli_fname)
                .to_string_lossy()
                .into_owned()
        };
        let name = if name.is_empty() || !name.contains('/') {
            std::env::current_exe()
                .map(|path| path.display().to_string())
                .unwrap_or(name)
        } else {
            name
        };
        Some((info.dli_fbase as usize, name))
    }
}

#[cfg(windows)]
fn module_of(ip: usize) -> Option<(usize, String)> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    let mut module = std::ptr::null_mut();
    // Safety: finds the module an address is in without holding it, and
    // reads its file name into a local buffer.
    unsafe {
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            ip as *const u16,
            &mut module,
        ) == 0
        {
            return None;
        }
        let mut name = [0u16; 1024];
        let length = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
        Some((module as usize, String::from_utf16_lossy(&name[..length])))
    }
}

#[cfg(not(any(unix, windows)))]
fn module_of(_ip: usize) -> Option<(usize, String)> {
    None
}

pub fn symbols() -> Option<&'static Symbols> {
    static SYMBOLS: OnceLock<Option<Symbols>> = OnceLock::new();
    SYMBOLS
        .get_or_init(|| {
            let path = std::env::current_exe().ok()?;
            Some(Symbols {
                module: file_name(&path.display().to_string()),
                id: build_id(&path)?,
            })
        })
        .as_ref()
}

fn elf_build_id<'data>(data: impl object::ReadRef<'data>) -> Option<Vec<u8>> {
    use object::elf::{ELF_NOTE_GNU, FileHeader64, NT_GNU_BUILD_ID};
    use object::read::elf::{FileHeader, ProgramHeader};
    let header = FileHeader64::<object::Endianness>::parse(data).ok()?;
    let endian = header.endian().ok()?;
    for segment in header.program_headers(endian, data).ok()? {
        let Ok(Some(mut notes)) = segment.notes(endian, data) else {
            continue;
        };
        while let Ok(Some(note)) = notes.next() {
            if note.name() == ELF_NOTE_GNU && note.n_type(endian) == NT_GNU_BUILD_ID {
                return Some(note.desc().to_vec());
            }
        }
    }
    None
}

pub fn build_id(path: &Path) -> Option<String> {
    use object::{Object, read::ReadCache};
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let file = asterune_platform::fs::File::open(path).ok()?;
    let cache = ReadCache::new(file);
    if let Some(id) = elf_build_id(&cache) {
        return Some(hex(&id));
    }
    let binary = object::File::parse(&cache).ok()?;
    if let Ok(Some(id)) = binary.build_id() {
        return Some(hex(id));
    }
    if let Ok(Some(uuid)) = binary.mach_uuid() {
        return Some(hex(&uuid));
    }
    if let Ok(Some(pdb)) = binary.pdb_info() {
        let guid = pdb.guid();
        let mut id = String::new();
        for range in [0..4, 4..6, 6..8] {
            id.push_str(&hex(&guid[range].iter().rev().copied().collect::<Vec<_>>()));
        }
        id.push_str(&hex(&guid[8..16]));
        let mut id = id.to_ascii_uppercase();
        id.push_str(&format!("{:X}", pdb.age()));
        return Some(id);
    }
    None
}

fn address(text: &str) -> Option<usize> {
    usize::from_str_radix(text.trim_start_matches("0x"), 16).ok()
}

type Frame = (String, Option<String>);

fn resolve(address: usize) -> Vec<Frame> {
    let mut frames = Vec::new();
    backtrace::resolve(address as *mut c_void, |symbol| {
        let name = symbol
            .name()
            .map_or_else(|| "<unknown>".to_owned(), |name| format!("{name:#}"));
        let place = symbol.filename().map(|file| {
            format!(
                "{}:{}:{}",
                file.display(),
                symbol.lineno().unwrap_or(0),
                symbol.colno().unwrap_or(0)
            )
        });
        frames.push((name, place));
    });
    frames
}

fn call_site(ip: usize, exact: bool) -> usize {
    const STEPS_BACK: usize = if cfg!(windows) { 2 } else { 1 };
    ip.saturating_add(if exact { STEPS_BACK } else { STEPS_BACK - 1 })
}

pub(crate) fn here(ips: &[usize]) -> Vec<Frame> {
    let mut frames = Vec::new();
    for &ip in ips {
        let resolved = resolve(call_site(ip, false));
        if resolved.is_empty() {
            frames.push((format!("{ip:#x}"), None));
        } else {
            frames.extend(resolved);
        }
    }
    frames
}

pub(crate) fn native(stack: &NativeStack, same_build: bool) -> Vec<Frame> {
    let executable = std::env::current_exe().ok();
    let ours = executable.as_deref().and_then(|path| path.file_name());
    let size = executable
        .as_deref()
        .and_then(|path| asterune_platform::fs::metadata(path).ok())
        .map_or(0, |metadata| metadata.len() as usize);
    let loaded = loaded_at();
    let mut frames = Vec::new();
    for (index, &ip) in stack.frames.iter().enumerate() {
        let Some(image) = stack.image_of(ip) else {
            frames.push((format!("{ip:#x}"), None));
            continue;
        };
        let offset = ip - image.base;
        let name = file_name(&image.path);
        let is_ours = ours.is_some_and(|ours| ours.to_string_lossy() == name);
        if is_ours
            && same_build
            && offset < size
            && let Some(loaded) = loaded
        {
            let resolved = resolve(call_site(loaded + offset, index == 0));
            if !resolved.is_empty() {
                frames.extend(resolved);
                continue;
            }
        }
        let shown = if is_ours || reportable_module(&name) {
            name
        } else {
            OTHER_MODULE.to_owned()
        };
        frames.push((format!("{shown} +{offset:#x}"), None));
    }
    frames
}

#[cfg(unix)]
fn loaded_at() -> Option<usize> {
    // Safety: `dladdr` fills `info` for an address in a loaded module; a
    // function of this executable's is one.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        (libc::dladdr(loaded_at as *const c_void, &mut info) != 0 && !info.dli_fbase.is_null())
            .then_some(info.dli_fbase as usize)
    }
}

#[cfg(windows)]
fn loaded_at() -> Option<usize> {
    // Safety: a null name asks for the executable's own module.
    let module =
        unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
    (!module.is_null()).then_some(module as usize)
}

#[cfg(not(any(unix, windows)))]
fn loaded_at() -> Option<usize> {
    None
}

pub(crate) fn text(frames: impl IntoIterator<Item = Frame>) -> String {
    let mut text = String::new();
    for (index, (name, place)) in frames.into_iter().enumerate() {
        text.push_str(&format!("{index:4}: {name}\n"));
        if let Some(place) = place {
            text.push_str(&format!("             at {place}\n"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn frame_resolution_uses_module_offset() {
        let mut stack = NativeStack::default();
        let base = loaded_at().expect("this test's executable");
        let function = a_function_to_find as *const () as usize;
        let elsewhere = 0x7f00_0000_1234_usize;
        let then = 0x5500_0000_0000_usize;
        let exe = std::env::current_exe().unwrap().display().to_string();
        for line in [
            format!("frame {:#x}", then + (function - base)),
            format!("frame {elsewhere:#x}"),
            "frame 0x10".to_owned(),
        ] {
            assert!(stack.read_line(&line, false));
        }
        for line in [
            format!("{then:x}-{:x} r--p 00000000 103:02 1 {exe}", then + 0x1000),
            format!(
                "{:x}-{:x} r-xp 00001000 103:02 1 {exe}",
                then + 0x1000,
                then + (64 << 20)
            ),
            "7f0000000000-7f0000100000 r-xp 00000000 103:02 2 /usr/lib/libvulkan_radeon.so"
                .to_owned(),
            "7f0000100000-7f0000200000 rw-p 00000000 00:00 0 ".to_owned(),
        ] {
            assert!(stack.read_line(&line, true), "{line}");
        }
        stack.finish();
        let frames = native(&stack, true);
        assert!(frames[0].0.contains("a_function_to_find"), "{frames:#?}");
        assert!(
            frames
                .iter()
                .any(|frame| frame.0 == "libvulkan_radeon.so +0x1234")
        );
        assert_eq!(frames.last().unwrap().0, "0x10");
        let other = native(&stack, false);
        assert!(
            other[0].0.ends_with(&format!("+{:#x}", function - base)),
            "{other:#?}"
        );
        let returned = here(&[function + 1]);
        assert!(
            returned[0].0.contains("a_function_to_find"),
            "{returned:#?}"
        );
    }

    #[test]
    fn executable_resolves_local_symbols() {
        let symbols = symbols().expect("a test binary has a build id");
        assert!(Symbols::is_valid_id(&symbols.id), "{symbols:?}");
        let here = addresses_here(&[a_function_to_find as *const () as usize]);
        assert_eq!(here[0].module, symbols.module);
        assert_eq!(
            in_module("/home/me/Secret/libsecret_game.so", 16).module,
            OTHER_MODULE
        );
        assert_eq!(
            in_module("/usr/lib/libvulkan.so.1", 16).module,
            "libvulkan.so.1"
        );
        assert_eq!(outside_modules().offset, 0);
        assert!(stack_lines().contains("\nimage 0x"));
    }

    #[test]
    fn frame_resolution_uses_image_offset() {
        let mut stack = NativeStack::default();
        let base = loaded_at().expect("this test's executable");
        let function = a_function_to_find as *const () as usize;
        let then = 0x7ff6_0000_0000_usize;
        let system = then + (1 << 32);
        let exe = std::env::current_exe().unwrap().display().to_string();
        for line in [
            format!("frame {:#x}", then + (function - base)),
            format!("frame {:#x}", system + 0x1234),
            "frame 0x10".to_owned(),
            format!("image {then:#018x} {exe}"),
            format!(r"image {system:#018x} C:\WINDOWS\System32\KERNEL32.DLL"),
        ] {
            assert!(stack.read_line(&line, false), "{line}");
        }
        let frames = native(&stack, true);
        assert!(frames[0].0.contains("a_function_to_find"), "{frames:#?}");
        assert!(
            frames.iter().any(|frame| frame.0 == "KERNEL32.DLL +0x1234"),
            "{frames:#?}"
        );
        assert_eq!(frames.last().unwrap().0, "0x10");
        let other = native(&stack, false);
        assert!(
            other[0].0.ends_with(&format!("+{:#x}", function - base)),
            "{other:#?}"
        );
    }

    #[inline(never)]
    fn a_function_to_find() -> u64 {
        std::hint::black_box(3u64) * std::hint::black_box(5u64)
    }

    #[test]
    fn elf_build_id_needs_no_symbol_table() {
        let mut note = Vec::new();
        for word in [4u32, 4, 3] {
            note.extend(word.to_le_bytes());
        }
        note.extend(b"GNU\0\xde\xad\xbe\xef");
        let mut elf = b"\x7fELF\x02\x01\x01".to_vec();
        elf.resize(16, 0);
        elf.extend([2, 0, 62, 0, 1, 0, 0, 0]);
        elf.extend(0u64.to_le_bytes());
        elf.extend(64u64.to_le_bytes());
        elf.extend(u64::MAX.to_le_bytes());
        elf.extend(0u32.to_le_bytes());
        for half in [64u16, 56, 1, 64, 1, 0] {
            elf.extend(half.to_le_bytes());
        }
        elf.extend(4u32.to_le_bytes());
        elf.extend(4u32.to_le_bytes());
        for field in [120, 120, 120, note.len() as u64, note.len() as u64, 4] {
            elf.extend(field.to_le_bytes());
        }
        elf.extend(&note);
        let file = std::env::temp_dir().join(format!("asterune-build-id-{}", std::process::id()));
        asterune_platform::fs::write(&file, &elf).unwrap();
        let id = build_id(&file);
        asterune_platform::fs::remove_file(&file).unwrap();
        assert_eq!(id.as_deref(), Some("deadbeef"));
    }
}
