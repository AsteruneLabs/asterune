use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

use asterune_game_core::providers::platform::{
    OverlayPage, PlatformEvent, PlatformProvider, PlatformUser,
};
use std::sync::Mutex;

#[cfg(target_os = "windows")]
const LIBRARY: &str = "steam_api64.dll";
#[cfg(target_os = "macos")]
const LIBRARY: &str = "libsteam_api.dylib";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const LIBRARY: &str = "libsteam_api.so";

const OVERLAY_ACTIVATED: i32 = 331;

#[repr(C)]
struct CallbackMsg {
    user: i32,
    callback: i32,
    param: *mut u8,
    size: i32,
}

type Interface = *mut c_void;

struct Api {
    run_frame: unsafe extern "C" fn(i32),
    next_callback: unsafe extern "C" fn(i32, *mut CallbackMsg) -> bool,
    free_callback: unsafe extern "C" fn(i32),
    shutdown: unsafe extern "C" fn(),
    set_achievement: unsafe extern "C" fn(Interface, *const c_char) -> bool,
    get_achievement: unsafe extern "C" fn(Interface, *const c_char, *mut bool) -> bool,
    clear_achievement: unsafe extern "C" fn(Interface, *const c_char) -> bool,
    store_stats: unsafe extern "C" fn(Interface) -> bool,
    set_presence: unsafe extern "C" fn(Interface, *const c_char, *const c_char) -> bool,
    open_overlay: unsafe extern "C" fn(Interface, *const c_char),
    persona_name: unsafe extern "C" fn(Interface) -> *const c_char,
    steam_id: unsafe extern "C" fn(Interface) -> u64,
}

struct Live {
    api: Api,
    pipe: i32,
    stats: Interface,
    friends: Interface,
    user: Interface,
}

// Steamworks' interfaces may be called from any thread; `Live` is only
// reached under the provider's lock.
unsafe impl Send for Live {}

pub struct SteamPlatform {
    live: Mutex<Live>,
    // Last, so the library outlives every call through `live`.
    _library: libloading::Library,
}

pub fn library_path() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let beside = executable.parent()?.join(LIBRARY);
    if asterune_platform::fs::is_file(&beside) {
        return Some(beside);
    }
    let resources = asterune_player_meta::player::resources_directory(&executable).join(LIBRARY);
    asterune_platform::fs::is_file(&resources).then_some(resources)
}

unsafe fn symbol<T: Copy>(library: &libloading::Library, names: &[&str]) -> Result<T, String> {
    for name in names {
        if let Ok(found) = unsafe { library.get::<T>(name.as_bytes()) } {
            return Ok(*found);
        }
    }
    Err(format!("{} lacks {}", LIBRARY, names[0]))
}

unsafe fn interface(library: &libloading::Library, names: &[&str]) -> Result<Interface, String> {
    let accessor: unsafe extern "C" fn() -> Interface = unsafe { symbol(library, names)? };
    let found = unsafe { accessor() };
    if found.is_null() {
        return Err(format!("Steam gave no {}", names[0]));
    }
    Ok(found)
}

impl SteamPlatform {
    pub fn open(path: &Path) -> Result<Self, String> {
        // SAFETY: the library is Valve's steam_api; its initialisers have
        // no preconditions beyond being loaded once.
        unsafe {
            let library = libloading::Library::new(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if let Ok(init) = symbol::<unsafe extern "C" fn(*mut [u8; 1024]) -> i32>(
                &library,
                &["SteamAPI_InitFlat"],
            ) {
                let mut message = [0u8; 1024];
                if init(&mut message) != 0 {
                    let text = CStr::from_bytes_until_nul(&message)
                        .map(|text| text.to_string_lossy().into_owned());
                    return Err(format!("Steam did not start: {}", text.unwrap_or_default()));
                }
            } else {
                let init: unsafe extern "C" fn() -> bool = symbol(&library, &["SteamAPI_Init"])?;
                if !init() {
                    return Err(
                        "Steam did not start: is it running, and does the game know its app ID?"
                            .into(),
                    );
                }
            }
            let manual: unsafe extern "C" fn() =
                symbol(&library, &["SteamAPI_ManualDispatch_Init"])?;
            manual();
            let pipe: unsafe extern "C" fn() -> i32 =
                symbol(&library, &["SteamAPI_GetHSteamPipe"])?;
            let api = Api {
                run_frame: symbol(&library, &["SteamAPI_ManualDispatch_RunFrame"])?,
                next_callback: symbol(&library, &["SteamAPI_ManualDispatch_GetNextCallback"])?,
                free_callback: symbol(&library, &["SteamAPI_ManualDispatch_FreeLastCallback"])?,
                shutdown: symbol(&library, &["SteamAPI_Shutdown"])?,
                set_achievement: symbol(&library, &["SteamAPI_ISteamUserStats_SetAchievement"])?,
                get_achievement: symbol(&library, &["SteamAPI_ISteamUserStats_GetAchievement"])?,
                clear_achievement: symbol(
                    &library,
                    &["SteamAPI_ISteamUserStats_ClearAchievement"],
                )?,
                store_stats: symbol(&library, &["SteamAPI_ISteamUserStats_StoreStats"])?,
                set_presence: symbol(&library, &["SteamAPI_ISteamFriends_SetRichPresence"])?,
                open_overlay: symbol(&library, &["SteamAPI_ISteamFriends_ActivateGameOverlay"])?,
                persona_name: symbol(&library, &["SteamAPI_ISteamFriends_GetPersonaName"])?,
                steam_id: symbol(&library, &["SteamAPI_ISteamUser_GetSteamID"])?,
            };
            let live = Live {
                pipe: pipe(),
                stats: interface(
                    &library,
                    &[
                        "SteamAPI_SteamUserStats_v013",
                        "SteamAPI_SteamUserStats_v012",
                        "SteamAPI_SteamUserStats_v011",
                    ],
                )?,
                friends: interface(
                    &library,
                    &["SteamAPI_SteamFriends_v018", "SteamAPI_SteamFriends_v017"],
                )?,
                user: interface(
                    &library,
                    &[
                        "SteamAPI_SteamUser_v023",
                        "SteamAPI_SteamUser_v022",
                        "SteamAPI_SteamUser_v021",
                    ],
                )?,
                api,
            };
            if let Ok(request) = symbol::<unsafe extern "C" fn(Interface) -> bool>(
                &library,
                &["SteamAPI_ISteamUserStats_RequestCurrentStats"],
            ) {
                request(live.stats);
            }
            Ok(Self {
                live: Mutex::new(live),
                _library: library,
            })
        }
    }
}

fn text(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|_| "holds a NUL byte".to_owned())
}

impl PlatformProvider for SteamPlatform {
    fn name(&self) -> Option<&str> {
        Some("Steam")
    }

    fn user(&self) -> Option<PlatformUser> {
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: interfaces from a started API; the name is Steam's own
        // NUL-terminated string, copied before the lock is let go.
        unsafe {
            let id = (live.api.steam_id)(live.user);
            let name = (live.api.persona_name)(live.friends);
            let name = if name.is_null() {
                String::new()
            } else {
                CStr::from_ptr(name).to_string_lossy().into_owned()
            };
            Some(PlatformUser {
                id: id.to_string(),
                name,
            })
        }
    }

    fn unlock_achievement(&self, id: &str) -> Result<bool, String> {
        let name = text(id)?;
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: as in `user`; `name` lives through the calls.
        unsafe {
            let mut had = false;
            if !(live.api.get_achievement)(live.stats, name.as_ptr(), &mut had) {
                return Err(format!("Steam has no achievement '{id}' for this game"));
            }
            if had {
                return Ok(false);
            }
            if !(live.api.set_achievement)(live.stats, name.as_ptr()) {
                return Err(format!("Steam refused achievement '{id}'"));
            }
            (live.api.store_stats)(live.stats);
            Ok(true)
        }
    }

    fn achievement(&self, id: &str) -> Option<bool> {
        let name = text(id).ok()?;
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut had = false;
        // SAFETY: as in `unlock_achievement`.
        unsafe { (live.api.get_achievement)(live.stats, name.as_ptr(), &mut had) }.then_some(had)
    }

    fn clear_achievement(&self, id: &str) -> Result<(), String> {
        let name = text(id)?;
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: as in `unlock_achievement`.
        unsafe {
            if !(live.api.clear_achievement)(live.stats, name.as_ptr()) {
                return Err(format!("Steam has no achievement '{id}' for this game"));
            }
            (live.api.store_stats)(live.stats);
        }
        Ok(())
    }

    fn set_presence(&self, key: &str, value: Option<&str>) -> Result<(), String> {
        let key_text = text(key)?;
        let value = text(value.unwrap_or(""))?;
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: as in `unlock_achievement`.
        if unsafe { (live.api.set_presence)(live.friends, key_text.as_ptr(), value.as_ptr()) } {
            Ok(())
        } else {
            Err(format!(
                "Steam refused rich presence '{key}' (at most 30 keys)"
            ))
        }
    }

    fn open_overlay(&self, page: OverlayPage) -> bool {
        let dialog = match page {
            OverlayPage::Friends => c"friends",
            OverlayPage::Achievements => c"achievements",
            OverlayPage::Community => c"community",
            OverlayPage::Players => c"players",
            OverlayPage::Settings => c"settings",
            OverlayPage::Stats => c"stats",
        };
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: as in `user`.
        unsafe { (live.api.open_overlay)(live.friends, dialog.as_ptr()) };
        true
    }

    fn poll(&self) -> Vec<PlatformEvent> {
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut events = Vec::new();
        // SAFETY: manual dispatch, started in `open`; each message is read
        // before it is freed.
        unsafe {
            (live.api.run_frame)(live.pipe);
            let mut message = CallbackMsg {
                user: 0,
                callback: 0,
                param: std::ptr::null_mut(),
                size: 0,
            };
            while (live.api.next_callback)(live.pipe, &mut message) {
                if message.callback == OVERLAY_ACTIVATED
                    && message.size >= 1
                    && !message.param.is_null()
                {
                    events.push(PlatformEvent::OverlayChanged(*message.param != 0));
                }
                (live.api.free_callback)(live.pipe);
            }
        }
        events
    }
}

impl Drop for SteamPlatform {
    fn drop(&mut self) {
        let live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: the library is still loaded (`_library` drops after this).
        unsafe { (live.api.shutdown)() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_library_names_path() {
        let error = SteamPlatform::open(Path::new("/nonexistent/libsteam_api.so"))
            .err()
            .unwrap();
        assert!(error.contains("/nonexistent/libsteam_api.so"), "{error}");
    }

    #[test]
    fn loader_rejects_missing_steam_symbols() {
        #[cfg(target_os = "linux")]
        let other = Path::new("libc.so.6");
        #[cfg(target_os = "macos")]
        let other = Path::new("/usr/lib/libSystem.B.dylib");
        #[cfg(target_os = "windows")]
        let other = Path::new("kernel32.dll");
        let error = SteamPlatform::open(other).err().unwrap();
        assert!(error.contains("lacks SteamAPI_Init"), "{error}");
    }

    fn mock_library() -> PathBuf {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mock_steam_api");
        let target = asterune_platform::fs::temp_dir().join(format!(
            "asterune-mock-steam-{}",
            asterune_platform::process_id()
        ));
        let status = std::process::Command::new(env!("CARGO"))
            .args(["build", "--quiet", "--offline", "--manifest-path"])
            .arg(fixture.join("Cargo.toml"))
            .env("CARGO_TARGET_DIR", &target)
            .status()
            .unwrap();
        assert!(status.success(), "the mock steam_api did not build");
        target
            .join("debug")
            .join(libloading::library_filename("steam_api"))
    }

    fn report(path: &Path) -> String {
        // SAFETY: the mock's own export, (buffer, capacity) -> length.
        unsafe {
            let library = libloading::Library::new(path).unwrap();
            let report: libloading::Symbol<unsafe extern "C" fn(*mut u8, usize) -> usize> =
                library.get(b"mock_steam_report").unwrap();
            let mut buffer = vec![0u8; 4096];
            let length = report(buffer.as_mut_ptr(), buffer.len());
            String::from_utf8(buffer[..length].to_vec()).unwrap()
        }
    }

    #[test]
    #[ignore = "builds the mock steam_api with cargo: cargo test -p asterune-engine --lib -- --ignored steam_platform"]
    fn mock_steam_api_round_trip() {
        let path = mock_library();
        // The mock's state is the process's: one test, failure first.
        // SAFETY: only the mock reads the variable, and nothing else runs it.
        unsafe { std::env::set_var("MOCK_STEAM_FAIL", "1") };
        let error = SteamPlatform::open(&path).err();
        unsafe { std::env::remove_var("MOCK_STEAM_FAIL") };
        assert_eq!(
            error.as_deref(),
            Some("Steam did not start: Steam is not running")
        );

        let steam = SteamPlatform::open(&path).unwrap();
        assert_eq!(steam.name(), Some("Steam"));
        assert_eq!(
            steam.user(),
            Some(PlatformUser {
                id: "76561197960287930".into(),
                name: "Gabe".into()
            })
        );

        assert_eq!(steam.achievement("FIRST_WIN"), Some(false));
        assert_eq!(steam.unlock_achievement("FIRST_WIN"), Ok(true));
        assert_eq!(
            steam.unlock_achievement("FIRST_WIN"),
            Ok(false),
            "a second unlock is not new"
        );
        assert_eq!(steam.achievement("FIRST_WIN"), Some(true));
        assert_eq!(steam.achievement("NOPE"), None);
        assert!(
            steam
                .unlock_achievement("NOPE")
                .unwrap_err()
                .contains("no achievement 'NOPE'")
        );
        steam.unlock_achievement("SECRET").unwrap();
        steam.clear_achievement("SECRET").unwrap();
        assert_eq!(steam.achievement("SECRET"), Some(false));

        steam.set_presence("status", Some("Level 3")).unwrap();
        steam
            .set_presence("steam_display", Some("#InLobby"))
            .unwrap();
        steam.set_presence("steam_display", None).unwrap();

        assert!(steam.poll().is_empty());
        assert!(steam.open_overlay(OverlayPage::Achievements));
        assert_eq!(
            steam.poll(),
            [
                PlatformEvent::OverlayChanged(true),
                PlatformEvent::OverlayChanged(false)
            ]
        );
        assert!(steam.poll().is_empty(), "each callback is read once");

        assert_eq!(
            report(&path),
            "stored=3\nunlocked=FIRST_WIN\noverlay=achievements\npresence.status=Level 3\n",
        );
    }

    #[test]
    #[ignore = "needs Valve's steam_api in ASTERUNE_TEST_STEAM_API and no Steam client running"]
    fn steam_api_requires_running_client() {
        let path = PathBuf::from(
            asterune_env::TEST_STEAM_API
                .os()
                .expect("ASTERUNE_TEST_STEAM_API names the library"),
        );
        let error = SteamPlatform::open(&path).err().unwrap();
        assert!(error.starts_with("Steam did not start: "), "{error}");
        assert!(
            error.len() > "Steam did not start: ".len(),
            "Steam's own reason is kept: {error}"
        );
    }

    #[test]
    #[ignore = "needs Valve's steam_api in ASTERUNE_TEST_STEAM_API, a signed-in Steam client and SteamAppId=480"]
    fn real_steam_api_round_trip() {
        const WIN: &str = "ACH_WIN_ONE_GAME";
        let path = PathBuf::from(
            asterune_env::TEST_STEAM_API
                .os()
                .expect("ASTERUNE_TEST_STEAM_API names the library"),
        );
        let steam = SteamPlatform::open(&path).unwrap();
        assert_eq!(steam.name(), Some("Steam"));
        let user = steam.user().expect("a signed-in user");
        assert!(
            user.id.len() == 17 && user.id.starts_with("765611"),
            "a SteamID64: {user:?}"
        );
        assert!(!user.name.is_empty());

        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(15);
        while steam.achievement(WIN).is_none() && asterune_platform::time::Instant::now() < deadline
        {
            steam.poll();
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(100));
        }
        let before = steam
            .achievement(WIN)
            .expect("Spacewar's achievements arrive");
        if before {
            steam.clear_achievement(WIN).unwrap();
        }
        assert_eq!(steam.unlock_achievement(WIN), Ok(true));
        assert_eq!(
            steam.unlock_achievement(WIN),
            Ok(false),
            "a second unlock is not new"
        );
        assert_eq!(steam.achievement(WIN), Some(true));
        steam.clear_achievement(WIN).unwrap();
        assert_eq!(steam.achievement(WIN), Some(false));
        if before {
            steam.unlock_achievement(WIN).unwrap();
        }
        assert_eq!(steam.achievement("NOPE"), None);
        assert!(
            steam
                .unlock_achievement("NOPE")
                .unwrap_err()
                .contains("no achievement 'NOPE'")
        );

        steam.set_presence("status", Some("Asterune test")).unwrap();
        steam.set_presence("status", None).unwrap();
        assert!(steam.open_overlay(OverlayPage::Friends));
        steam.poll();
    }
}
