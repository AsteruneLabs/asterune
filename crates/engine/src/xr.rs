#[cfg(openxr)]
pub(crate) mod collision;
#[cfg(feature = "xr")]
#[cfg(feature = "xr")]
#[cfg(openxr)]
pub(crate) mod input;
#[cfg(openxr)]
pub(crate) mod mirror;
#[cfg(feature = "xr")]
pub(crate) mod panel;
#[cfg(feature = "xr")]
pub(crate) use asterune_render::panel_draw;
#[cfg(openxr)]
pub(crate) mod session;
#[cfg(openxr)]
pub(crate) mod vignette;
#[cfg(openxr)]
pub(crate) mod vulkan;

#[cfg(test)]
mod tests;

use asterune_game_core::Payload;
use glam::{Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XrPose {
    pub position: Vec3,
    pub orientation: Quat,
}

impl XrPose {
    pub const IDENTITY: Self = Self {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
    };
}

pub use asterune_render::headset::active;
#[cfg(openxr)]
pub(crate) use asterune_render::headset::set_active;

pub fn simulator_requested() -> bool {
    matches!(
        asterune_env::VR.string().as_deref(),
        Some("simulate" | "simulator" | "sim")
    )
}

pub fn requested_by_environment() -> bool {
    asterune_env::VR.flag() && !simulator_requested()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeStatus {
    pub name: Option<String>,
    pub manifest: Option<std::path::PathBuf>,
}

impl RuntimeStatus {
    pub fn found(&self) -> bool {
        self.manifest.is_some()
    }
}

pub fn runtime_status() -> RuntimeStatus {
    if let Some(path) = std::env::var_os("XR_RUNTIME_JSON") {
        return read_runtime_manifest(path.into()).unwrap_or_default();
    }
    let candidates: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let mut candidates = candidates;
    #[cfg(target_os = "linux")]
    {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".config"))
            });
        if let Some(config) = config {
            candidates.extend(linux_runtime_manifests(&config));
        }
        let dirs = std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".to_owned());
        for dir in dirs.split(':').filter(|dir| !dir.is_empty()) {
            candidates.extend(linux_runtime_manifests(std::path::Path::new(dir)));
        }
        candidates.extend(linux_runtime_manifests(std::path::Path::new("/etc")));
    }
    #[cfg(target_os = "windows")]
    {
        candidates.extend(
            machine_registry_text(r"SOFTWARE\Khronos\OpenXR\1", "ActiveRuntime")
                .map(std::path::PathBuf::from),
        );
    }
    candidates
        .into_iter()
        .find_map(read_runtime_manifest)
        .unwrap_or_default()
}

#[cfg(target_os = "windows")]
fn machine_registry_text(key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(key), wide(value));
    let mut buffer = [0_u16; 1024];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: the strings are NUL-terminated, and `size` is the buffer's size
    // in bytes, which the call does not write past.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let length = buffer.iter().position(|&unit| unit == 0)?;
    let text = String::from_utf16_lossy(&buffer[..length]);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(target_os = "linux")]
fn linux_runtime_manifests(config: &std::path::Path) -> [std::path::PathBuf; 2] {
    let abi = match std::env::consts::ARCH {
        "x86" => "i686",
        "x86_64" if cfg!(target_pointer_width = "32") => "x32",
        "arm" if cfg!(target_abi = "eabihf") => "armv7a-vfp",
        "arm" => "armv5te",
        "powerpc64" if cfg!(target_endian = "little") => "ppc64el",
        "powerpc64" => "ppc64",
        arch => arch,
    };
    let directory = config.join("openxr/1");
    [
        directory.join(format!("active_runtime.{abi}.json")),
        directory.join("active_runtime.json"),
    ]
}

fn read_runtime_manifest(path: std::path::PathBuf) -> Option<RuntimeStatus> {
    let bytes = asterune_platform::fs::read(&path).ok()?;
    Some(RuntimeStatus {
        name: Some(runtime_manifest_name(&bytes)?),
        manifest: Some(path),
    })
}

fn runtime_manifest_name(bytes: &[u8]) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if json.get("file_format_version")?.as_str()? != "1.0.0" {
        return None;
    }
    let runtime = json.get("runtime")?;
    let library = runtime.get("library_path")?.as_str()?.trim();
    if library.is_empty() {
        return None;
    }
    if let Some(name) = runtime.text("name").filter(|name| !name.trim().is_empty()) {
        return Some(name.to_owned());
    }
    let lower = library.to_ascii_lowercase();
    let known = [
        ("steamvr", "SteamVR"),
        ("monado", "Monado"),
        ("wivrn", "WiVRn"),
        ("oculus", "Oculus"),
    ];
    Some(
        known
            .into_iter()
            .find_map(|(key, name)| lower.contains(key).then_some(name.to_owned()))
            .unwrap_or_else(|| {
                std::path::Path::new(library)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| library.to_owned())
            }),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeFov {
    pub left: f32,
    pub right: f32,
    pub up: f32,
    pub down: f32,
}

impl EyeFov {
    pub fn from_angles(left: f32, right: f32, up: f32, down: f32) -> Self {
        Self {
            left: left.tan(),
            right: right.tan(),
            up: up.tan(),
            down: down.tan(),
        }
    }

    pub fn symmetric(fov_y: f32, aspect: f32) -> Self {
        let up = (fov_y * 0.5).tan();
        let right = up * aspect;
        Self {
            left: -right,
            right,
            up,
            down: -up,
        }
    }

    pub fn aspect(self) -> f32 {
        (self.right - self.left) / (self.up - self.down).max(1e-6)
    }
}

pub fn off_center_infinite_reverse_z(fov: EyeFov, near: f32) -> Mat4 {
    let width = fov.right - fov.left;
    let height = fov.up - fov.down;
    Mat4::from_cols(
        glam::Vec4::new(2.0 / width, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 2.0 / height, 0.0, 0.0),
        glam::Vec4::new(
            (fov.right + fov.left) / width,
            (fov.up + fov.down) / height,
            0.0,
            -1.0,
        ),
        glam::Vec4::new(0.0, 0.0, near, 0.0),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaySpace {
    pub position: Vec3,
    pub rotation: Quat,
    pub world_scale: f32,
}

impl Default for PlaySpace {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            world_scale: DEFAULT_WORLD_SCALE,
        }
    }
}

pub const DEFAULT_WORLD_SCALE: f32 = 1.0;

pub const DEFAULT_EYE_HEIGHT_METRES: f32 = 1.6;

impl PlaySpace {
    pub fn point(self, metres: Vec3) -> Vec3 {
        self.position + self.rotation * (metres * self.world_scale)
    }

    pub fn orientation(self, orientation: Quat) -> Quat {
        (self.rotation * orientation).normalize()
    }

    pub fn pose(self, position: Vec3, orientation: Quat) -> (Vec3, Quat) {
        (self.point(position), self.orientation(orientation))
    }

    pub fn view(self, position: Vec3, orientation: Quat) -> Mat4 {
        let (position, orientation) = self.pose(position, orientation);
        Mat4::from_rotation_translation(orientation, position).inverse()
    }

    pub fn transform(self) -> (Vec3, Quat) {
        (self.position, self.rotation)
    }
}

pub fn automatic_scale(avatar_eye_height: f32, eye_height: f32) -> f32 {
    if !(eye_height.is_finite() && avatar_eye_height.is_finite()) || eye_height < 0.5 {
        return DEFAULT_WORLD_SCALE;
    }
    (avatar_eye_height / eye_height).clamp(0.28, 3.36)
}

pub fn heading(orientation: Quat) -> f32 {
    let forward = orientation * -Vec3::Z;
    let flat = glam::Vec2::new(forward.x, forward.z);
    if flat.length_squared() < 1e-8 {
        let up = orientation * Vec3::Y;
        return (-up.x).atan2(-up.z) + std::f32::consts::PI;
    }
    (-forward.x).atan2(-forward.z)
}
