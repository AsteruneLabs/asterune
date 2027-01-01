use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;

struct State {
    unlocked: BTreeSet<String>,
    presence: BTreeMap<String, String>,
    queued: VecDeque<Vec<u8>>,
    current: Option<Vec<u8>>,
    stored: u32,
    manual: bool,
    overlays: Vec<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    unlocked: BTreeSet::new(),
    presence: BTreeMap::new(),
    queued: VecDeque::new(),
    current: None,
    stored: 0,
    manual: false,
    overlays: Vec::new(),
});

const KNOWN: [&str; 2] = ["FIRST_WIN", "SECRET"];
const STATS: usize = 1;
const FRIENDS: usize = 2;
const USER: usize = 3;

#[repr(C)]
pub struct CallbackMsg {
    user: i32,
    callback: i32,
    param: *mut u8,
    size: i32,
}

unsafe fn text<'a>(pointer: *const c_char) -> &'a str {
    unsafe { CStr::from_ptr(pointer) }.to_str().unwrap()
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_InitFlat(message: *mut [u8; 1024]) -> i32 {
    if std::env::var_os("MOCK_STEAM_FAIL").is_some() {
        let why = b"Steam is not running\0";
        unsafe { (&mut *message)[..why.len()].copy_from_slice(why) };
        return 2;
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ManualDispatch_Init() {
    STATE.lock().unwrap().manual = true;
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_GetHSteamPipe() -> i32 {
    7
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ManualDispatch_RunFrame(pipe: i32) {
    assert_eq!(pipe, 7);
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ManualDispatch_GetNextCallback(
    pipe: i32,
    message: *mut CallbackMsg,
) -> bool {
    assert_eq!(pipe, 7);
    let mut state = STATE.lock().unwrap();
    assert!(state.manual, "callbacks read before ManualDispatch_Init");
    assert!(state.current.is_none(), "the last callback was not freed");
    let Some(mut param) = state.queued.pop_front() else {
        return false;
    };
    unsafe {
        *message = CallbackMsg {
            user: 1,
            callback: 331,
            param: param.as_mut_ptr(),
            size: param.len() as i32,
        };
    }
    state.current = Some(param);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ManualDispatch_FreeLastCallback(_: i32) {
    STATE.lock().unwrap().current = None;
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_Shutdown() {}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_SteamUserStats_v013() -> *mut c_void {
    STATS as *mut c_void
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_SteamFriends_v018() -> *mut c_void {
    FRIENDS as *mut c_void
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_SteamUser_v023() -> *mut c_void {
    USER as *mut c_void
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamUserStats_GetAchievement(
    this: *mut c_void,
    name: *const c_char,
    had: *mut bool,
) -> bool {
    assert_eq!(this as usize, STATS);
    let name = unsafe { text(name) };
    if !KNOWN.contains(&name) {
        return false;
    }
    unsafe { *had = STATE.lock().unwrap().unlocked.contains(name) };
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamUserStats_SetAchievement(
    this: *mut c_void,
    name: *const c_char,
) -> bool {
    assert_eq!(this as usize, STATS);
    let name = unsafe { text(name) };
    KNOWN.contains(&name) && {
        STATE.lock().unwrap().unlocked.insert(name.to_owned());
        true
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamUserStats_ClearAchievement(
    this: *mut c_void,
    name: *const c_char,
) -> bool {
    assert_eq!(this as usize, STATS);
    let name = unsafe { text(name) };
    KNOWN.contains(&name) && {
        STATE.lock().unwrap().unlocked.remove(name);
        true
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamUserStats_StoreStats(this: *mut c_void) -> bool {
    assert_eq!(this as usize, STATS);
    STATE.lock().unwrap().stored += 1;
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamFriends_SetRichPresence(
    this: *mut c_void,
    key: *const c_char,
    value: *const c_char,
) -> bool {
    assert_eq!(this as usize, FRIENDS);
    let (key, value) = unsafe { (text(key), text(value)) };
    let mut state = STATE.lock().unwrap();
    if value.is_empty() {
        state.presence.remove(key);
    } else {
        state.presence.insert(key.to_owned(), value.to_owned());
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamFriends_ActivateGameOverlay(
    this: *mut c_void,
    dialog: *const c_char,
) {
    assert_eq!(this as usize, FRIENDS);
    let dialog = unsafe { text(dialog) }.to_owned();
    let mut state = STATE.lock().unwrap();
    state
        .queued
        .push_back(vec![1, 0, 0, 0, 0x2c, 0x01, 0, 0, 0, 0, 0, 0]);
    state.overlays.push(dialog);
    state
        .queued
        .push_back(vec![0, 0, 0, 0, 0x2c, 0x01, 0, 0, 0, 0, 0, 0]);
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamFriends_GetPersonaName(this: *mut c_void) -> *const c_char {
    assert_eq!(this as usize, FRIENDS);
    c"Gabe".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn SteamAPI_ISteamUser_GetSteamID(this: *mut c_void) -> u64 {
    assert_eq!(this as usize, USER);
    76561197960287930
}

#[unsafe(no_mangle)]
pub extern "C" fn mock_steam_report(out: *mut u8, capacity: usize) -> usize {
    let state = STATE.lock().unwrap();
    let mut text = format!("stored={}\n", state.stored);
    for name in &state.unlocked {
        text.push_str(&format!("unlocked={name}\n"));
    }
    for dialog in &state.overlays {
        text.push_str(&format!("overlay={dialog}\n"));
    }
    for (key, value) in &state.presence {
        text.push_str(&format!("presence.{key}={value}\n"));
    }
    let length = text.len().min(capacity);
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, length) };
    length
}
