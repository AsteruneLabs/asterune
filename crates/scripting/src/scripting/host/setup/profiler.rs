use std::ffi::{CStr, c_char};

use mlua::ffi;

use crate::profiler::sampler::{self, ScriptFrame};
use crate::scripting::context;

const MAX_DEPTH: usize = 64;

/// # Safety
/// The pointer must be the state the VM is interrupting.
pub(super) unsafe fn interrupt(state: *mut ffi::lua_State) {
    sampler::sample(context::running_core_scripts, |visit| {
        let mut frames = [ScriptFrame::default(); MAX_DEPTH];
        let mut count = 0;
        for (level, frame) in frames.iter_mut().enumerate() {
            // SAFETY: a zeroed lua_Debug is a valid out-parameter.
            let mut record: ffi::lua_Debug = unsafe { std::mem::zeroed() };
            // SAFETY: the caller supplies the interrupted state.
            if unsafe { ffi::lua_getinfo(state, level as i32, c"sln".as_ptr(), &mut record) } == 0 {
                break;
            }
            // SAFETY: the returned strings live at least until this interrupt ends.
            unsafe {
                *frame = ScriptFrame {
                    name: bytes(record.name),
                    source: bytes(record.source),
                    what: bytes(record.what),
                    line: record.linedefined,
                    current: record.currentline,
                };
            }
            count += 1;
        }
        for &frame in frames[..count].iter().rev() {
            visit(frame);
        }
    });
}

unsafe fn bytes<'a>(text: *const c_char) -> &'a [u8] {
    if text.is_null() {
        return b"";
    }
    // SAFETY: callers provide an Astra debug string valid for the sample.
    unsafe { CStr::from_ptr(text) }.to_bytes()
}
