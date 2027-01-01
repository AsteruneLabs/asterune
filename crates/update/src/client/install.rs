use std::path::{Path, PathBuf};

use asterune_version::Version;

use crate::layout;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    Directory { root: PathBuf, version: Version },
    MacApp { bundle: PathBuf },
    AppImage { file: PathBuf },
    Binary { file: PathBuf },
    Managed(Manager),
    Unmanaged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Flatpak,
    Snap,
    System,
    Homebrew,
    Winget,
    Scoop,
}

impl Manager {
    pub const fn name(self) -> &'static str {
        match self {
            Manager::Flatpak => "Flatpak",
            Manager::Snap => "Snap",
            Manager::System => "your package manager",
            Manager::Homebrew => "Homebrew",
            Manager::Winget => "winget",
            Manager::Scoop => "Scoop",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Manager::Flatpak => "flatpak",
            Manager::Snap => "snap",
            Manager::System => "system",
            Manager::Homebrew => "homebrew",
            Manager::Winget => "winget",
            Manager::Scoop => "scoop",
        }
    }
}

impl Install {
    pub fn updates_itself(&self) -> bool {
        matches!(
            self,
            Install::Directory { .. }
                | Install::MacApp { .. }
                | Install::AppImage { .. }
                | Install::Binary { .. }
        )
    }

    pub fn id(&self) -> &'static str {
        match self {
            Install::Directory { .. } => "directory",
            Install::MacApp { .. } => "mac-app",
            Install::AppImage { .. } => "appimage",
            Install::Binary { .. } => "binary",
            Install::Managed(manager) => manager.id(),
            Install::Unmanaged => "unmanaged",
        }
    }
}

pub fn detect_app() -> Install {
    let Ok(executable) = std::env::current_exe() else {
        return Install::Unmanaged;
    };
    let executable = asterune_fs::canonicalize(&executable).unwrap_or(executable);
    detect_app_at(&executable, &Environment::current())
}

pub fn detect_binary() -> Install {
    let Ok(executable) = std::env::current_exe() else {
        return Install::Unmanaged;
    };
    let executable = asterune_fs::canonicalize(&executable).unwrap_or(executable);
    let environment = Environment::current();
    if let Some(manager) = packaged(&executable, &environment).or_else(|| system(&executable)) {
        return Install::Managed(manager);
    }
    if in_build_folder(&executable) {
        return Install::Unmanaged;
    }
    Install::Binary { file: executable }
}

#[derive(Clone, Debug, Default)]
pub struct Environment {
    pub appimage: Option<PathBuf>,
    pub appdir: Option<PathBuf>,
    pub flatpak: bool,
    pub snap: Option<PathBuf>,
}

impl Environment {
    pub fn current() -> Self {
        let path = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self {
            appimage: path("APPIMAGE"),
            appdir: path("APPDIR"),
            flatpak: asterune_platform::fs::exists(Path::new("/.flatpak-info")),
            snap: path("SNAP"),
        }
    }

    fn appimage_of(&self, executable: &Path) -> Option<&PathBuf> {
        let appdir = self.appdir.as_ref()?;
        let appdir = asterune_fs::canonicalize(appdir).unwrap_or_else(|_| appdir.clone());
        executable
            .starts_with(&appdir)
            .then_some(self.appimage.as_ref())
            .flatten()
    }
}

pub fn detect_app_at(executable: &Path, environment: &Environment) -> Install {
    if let Some(manager) = packaged(executable, environment) {
        return Install::Managed(manager);
    }
    if cfg!(target_os = "linux")
        && let Some(file) = environment.appimage_of(executable)
    {
        return Install::AppImage { file: file.clone() };
    }
    if let Some((root, version)) = layout::install_of(executable) {
        return Install::Directory { root, version };
    }
    if let Some(manager) = system(executable) {
        return Install::Managed(manager);
    }
    if let Some(bundle) = executable.ancestors().find(|ancestor| {
        ancestor
            .extension()
            .is_some_and(|extension| extension == "app")
    }) && (cfg!(target_os = "macos")
        || asterune_platform::fs::is_file(bundle.join("Contents").join("Info.plist")))
    {
        return Install::MacApp {
            bundle: bundle.to_path_buf(),
        };
    }
    Install::Unmanaged
}

fn packaged(executable: &Path, environment: &Environment) -> Option<Manager> {
    if environment.flatpak {
        return Some(Manager::Flatpak);
    }
    if environment
        .snap
        .as_ref()
        .is_some_and(|snap| executable.starts_with(snap))
    {
        return Some(Manager::Snap);
    }
    let text = lowercase_path(executable);
    if text.contains("/caskroom/") || text.contains("/homebrew/") || text.contains("/cellar/") {
        return Some(Manager::Homebrew);
    }
    if text.contains("/microsoft/winget/packages/") {
        return Some(Manager::Winget);
    }
    if text.contains("/scoop/apps/") {
        return Some(Manager::Scoop);
    }
    None
}

fn system(executable: &Path) -> Option<Manager> {
    let text = lowercase_path(executable);
    (text.starts_with("/usr/") || text.starts_with("/opt/")).then_some(Manager::System)
}

fn lowercase_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

fn in_build_folder(executable: &Path) -> bool {
    executable.ancestors().any(|ancestor| {
        ancestor.file_name().is_some_and(|name| name == "target")
            && ancestor
                .parent()
                .is_some_and(|parent| asterune_platform::fs::is_file(parent.join("Cargo.toml")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_path_identifies_package_manager() {
        let none = Environment::default();
        let at = |path: &str| detect_app_at(Path::new(path), &none);
        assert_eq!(
            at("/usr/bin/asterune-studio"),
            Install::Managed(Manager::System)
        );
        assert_eq!(
            at("/opt/asterune-studio/asterune-studio"),
            Install::Managed(Manager::System)
        );
        assert_eq!(
            at(
                "/opt/homebrew/Caskroom/asterune-studio/26.1.0/Asterune Studio.app/Contents/MacOS/asterune-studio"
            ),
            Install::Managed(Manager::Homebrew)
        );
        assert_eq!(
            at(
                "C:/Users/a/AppData/Local/Microsoft/WinGet/Packages/AsteruneLabs.Asterune/app-26.1.0/asterune-studio.exe"
            ),
            Install::Managed(Manager::Winget)
        );
        assert_eq!(
            at("C:/Users/a/scoop/apps/asterune/current/asterune-studio.exe"),
            Install::Managed(Manager::Scoop)
        );
        let flatpak = Environment {
            flatpak: true,
            ..Environment::default()
        };
        assert_eq!(
            detect_app_at(Path::new("/app/bin/asterune-studio"), &flatpak),
            Install::Managed(Manager::Flatpak)
        );
        assert_eq!(at("/home/a/Downloads/asterune-studio"), Install::Unmanaged);
    }

    #[test]
    fn appimage_uses_executable_path() {
        let environment = Environment {
            appimage: Some(PathBuf::from("/home/a/Apps/Asterune_Studio.AppImage")),
            appdir: Some(PathBuf::from("/tmp/.mount_Aster")),
            ..Environment::default()
        };
        let install = detect_app_at(
            Path::new("/tmp/.mount_Aster/usr/bin/asterune-studio"),
            &environment,
        );
        if cfg!(target_os = "linux") {
            assert_eq!(
                install,
                Install::AppImage {
                    file: PathBuf::from("/home/a/Apps/Asterune_Studio.AppImage")
                }
            );
        }
        assert_eq!(
            detect_app_at(Path::new("/home/a/Downloads/asterune-studio"), &environment),
            Install::Unmanaged
        );
    }

    #[test]
    fn folder_install_under_opt_updates_itself() {
        let root = asterune_platform::fs::temp_dir().join(format!(
            "asterune-install-{}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
        let app = root.join("app-26.1.0");
        asterune_platform::fs::create_dir_all(&app).unwrap();
        asterune_platform::fs::write(root.join(layout::STATE_FILE), "{}").unwrap();
        let none = Environment::default();
        assert!(matches!(
            detect_app_at(&app.join("asterune-studio"), &none),
            Install::Directory { .. }
        ));
        let snap = Environment {
            snap: Some(PathBuf::from("/snap/asterune/12")),
            ..Environment::default()
        };
        assert!(matches!(
            detect_app_at(&app.join("asterune-studio"), &snap),
            Install::Directory { .. }
        ));
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }
}
