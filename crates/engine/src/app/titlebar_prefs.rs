#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    Minimize,
    Maximize,
    Close,
}

impl Button {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Minimize => "minimize",
            Self::Maximize => "maximize",
            Self::Close => "close",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    ToggleMaximize,
    #[cfg_attr(any(windows, target_family = "wasm"), allow(dead_code))]
    Minimize,
    Menu,
    None,
}

impl Action {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ToggleMaximize => "toggleMaximize",
            Self::Minimize => "minimize",
            Self::Menu => "menu",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TitlebarPrefs {
    pub left: Vec<Button>,
    pub right: Vec<Button>,
    pub double_click: Action,
    pub right_click: Action,
}

impl Default for TitlebarPrefs {
    fn default() -> Self {
        Self {
            left: Vec::new(),
            right: vec![Button::Minimize, Button::Maximize, Button::Close],
            double_click: Action::ToggleMaximize,
            right_click: Action::Menu,
        }
    }
}

impl TitlebarPrefs {
    pub(crate) fn without_menu(mut self) -> Self {
        for action in [&mut self.double_click, &mut self.right_click] {
            if *action == Action::Menu {
                *action = Action::None;
            }
        }
        self
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn read() -> TitlebarPrefs {
    TitlebarPrefs::default()
}

#[cfg(target_os = "macos")]
pub(crate) fn read() -> TitlebarPrefs {
    use objc2_foundation::{NSUserDefaults, ns_string};

    // SAFETY: plain reads of the global defaults domain.
    let (action, minimize) = unsafe {
        let defaults = NSUserDefaults::standardUserDefaults();
        (
            defaults
                .stringForKey(ns_string!("AppleActionOnDoubleClick"))
                .map(|value| value.to_string()),
            defaults.boolForKey(ns_string!("AppleMiniaturizeOnDoubleClick")),
        )
    };
    TitlebarPrefs {
        left: Vec::new(),
        right: Vec::new(),
        double_click: match action.as_deref() {
            Some("Minimize") => Action::Minimize,
            Some("None") => Action::None,
            Some(_) => Action::ToggleMaximize,
            None if minimize => Action::Minimize,
            None => Action::ToggleMaximize,
        },
        right_click: Action::None,
    }
}

#[cfg(any(target_os = "ios", target_os = "android", target_family = "wasm"))]
pub(crate) fn read() -> TitlebarPrefs {
    TitlebarPrefs::default()
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
pub(crate) fn read() -> TitlebarPrefs {
    if linux::desktop_is("KDE") {
        return linux::kwin();
    }
    linux::gnome().unwrap_or_default()
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)))]
pub(crate) mod linux {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::process::Command;

    use super::{Action, Button, TitlebarPrefs};

    const GNOME_SCHEMA: &str = "org.gnome.desktop.wm.preferences";

    pub(crate) fn desktop_is(name: &str) -> bool {
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| {
            desktops
                .split(':')
                .any(|desktop| desktop.eq_ignore_ascii_case(name))
        })
    }

    pub(super) fn gnome() -> Option<TitlebarPrefs> {
        let values = portal_values().or_else(gsettings_values)?;
        Some(from_gnome(&values))
    }

    fn from_gnome(values: &HashMap<String, String>) -> TitlebarPrefs {
        let defaults = TitlebarPrefs::default();
        let (left, right) = values
            .get("button-layout")
            .map_or((defaults.left, defaults.right), |layout| {
                parse_gnome_layout(layout)
            });
        let action = |key: &str, fallback: Action| {
            values
                .get(key)
                .map_or(fallback, |value| gnome_action(value))
        };
        TitlebarPrefs {
            left,
            right,
            double_click: action("action-double-click-titlebar", Action::ToggleMaximize),
            right_click: action("action-right-click-titlebar", Action::Menu),
        }
    }

    fn parse_gnome_layout(layout: &str) -> (Vec<Button>, Vec<Button>) {
        let side = |names: &str| {
            names
                .split(',')
                .filter_map(|name| match name.trim() {
                    "minimize" => Some(Button::Minimize),
                    "maximize" => Some(Button::Maximize),
                    "close" => Some(Button::Close),
                    _ => None,
                })
                .collect()
        };
        match layout.split_once(':') {
            Some((left, right)) => (side(left), side(right)),
            None => (side(layout), Vec::new()),
        }
    }

    fn gnome_action(value: &str) -> Action {
        match value {
            "toggle-maximize" => Action::ToggleMaximize,
            "minimize" => Action::Minimize,
            "menu" => Action::Menu,
            _ => Action::None,
        }
    }

    fn portal_values() -> Option<HashMap<String, String>> {
        let output = asterune_spawn::output(Command::new("dbus-send").args([
            "--reply-timeout=500",
            "--print-reply",
            "--dest=org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings.ReadAll",
            &format!("array:string:{GNOME_SCHEMA}"),
        ]))
        .ok()?;
        if !output.status.success() {
            return None;
        }
        let values = parse_portal_strings(&String::from_utf8(output.stdout).ok()?);
        (!values.is_empty()).then_some(values)
    }

    fn parse_portal_strings(reply: &str) -> HashMap<String, String> {
        let quoted = |line: &str| {
            let start = line.find("string \"")? + "string \"".len();
            let end = line.rfind('"')?;
            (end >= start).then(|| line[start..end].to_owned())
        };
        let lines: Vec<&str> = reply.lines().map(str::trim).collect();
        lines
            .windows(2)
            .filter(|pair| pair[0].starts_with("string \"") && pair[1].starts_with("variant"))
            .filter_map(|pair| Some((quoted(pair[0])?, quoted(pair[1])?)))
            .collect()
    }

    fn gsettings_values() -> Option<HashMap<String, String>> {
        let mut values = HashMap::new();
        for key in [
            "button-layout",
            "action-double-click-titlebar",
            "action-right-click-titlebar",
        ] {
            let Ok(output) =
                asterune_spawn::output(Command::new("gsettings").args(["get", GNOME_SCHEMA, key]))
            else {
                return None;
            };
            if output.status.success()
                && let Ok(value) = String::from_utf8(output.stdout)
            {
                values.insert(key.to_owned(), value.trim().trim_matches('\'').to_owned());
            }
        }
        (!values.is_empty()).then_some(values)
    }

    pub(super) fn kwin() -> TitlebarPrefs {
        let mut config = HashMap::new();
        for path in kwinrc_paths() {
            if let Ok(text) = asterune_platform::fs::read_to_string(&path) {
                parse_ini(&text, &mut config);
            }
        }
        from_kwin(&config)
    }

    fn kwinrc_paths() -> Vec<PathBuf> {
        let dirs = std::env::var_os("XDG_CONFIG_DIRS")
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| "/etc/xdg".into());
        let mut paths: Vec<_> = std::env::split_paths(&dirs)
            .filter(|path| path.is_absolute())
            .map(|path| path.join("kwinrc"))
            .collect();
        paths.reverse();
        let home = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        if let Some(home) = home {
            paths.push(home.join("kwinrc"));
        }
        paths
    }

    fn parse_ini(text: &str, into: &mut HashMap<String, String>) {
        let mut group = String::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') && line.ends_with(']') {
                group = line[1..line.len() - 1].to_owned();
            } else if let Some((key, value)) = line.split_once('=')
                && !line.starts_with('#')
            {
                let key = key.split('[').next().unwrap_or(key).trim();
                into.insert(format!("{group}/{key}"), value.trim().to_owned());
            }
        }
    }

    fn from_kwin(config: &HashMap<String, String>) -> TitlebarPrefs {
        let get = |key: &str, fallback: &'static str| {
            config.get(key).map_or(fallback, String::as_str).to_owned()
        };
        let left = get("org.kde.kdecoration2/ButtonsOnLeft", "MS");
        let right = get("org.kde.kdecoration2/ButtonsOnRight", "HIAX");
        let titlebar = |value: String| match value.as_str() {
            "Operations menu" => Action::Menu,
            "Minimize" => Action::Minimize,
            _ => Action::None,
        };
        TitlebarPrefs {
            left: kwin_buttons(&left),
            right: kwin_buttons(&right),
            double_click: match get("Windows/TitlebarDoubleClickCommand", "Maximize").as_str() {
                "Maximize" => Action::ToggleMaximize,
                "Minimize" => Action::Minimize,
                _ => Action::None,
            },
            right_click: titlebar(get(
                "MouseBindings/CommandActiveTitlebar3",
                "Operations menu",
            )),
        }
    }

    fn kwin_buttons(letters: &str) -> Vec<Button> {
        letters
            .chars()
            .filter_map(|letter| match letter {
                'I' => Some(Button::Minimize),
                'A' => Some(Button::Maximize),
                'X' => Some(Button::Close),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn gnome_layouts_split_at_colon() {
            assert_eq!(
                parse_gnome_layout("appmenu:close"),
                (vec![], vec![Button::Close])
            );
            assert_eq!(
                parse_gnome_layout("close,minimize,maximize:"),
                (
                    vec![Button::Close, Button::Minimize, Button::Maximize],
                    vec![]
                )
            );
            assert_eq!(
                parse_gnome_layout("icon:minimize,maximize,close"),
                (
                    vec![],
                    vec![Button::Minimize, Button::Maximize, Button::Close]
                )
            );
        }

        #[test]
        fn portal_dump_reads_string_settings() {
            let reply = r#"method return time=1 sender=:1.62 -> destination=:1.5 serial=3 reply_serial=2
   array [
      dict entry(
         string "org.gnome.desktop.wm.preferences"
         array [
            dict entry(
               string "button-layout"
               variant                   string "appmenu:minimize,close"
            )
            dict entry(
               string "num-workspaces"
               variant                   int32 4
            )
            dict entry(
               string "action-double-click-titlebar"
               variant                   string "minimize"
            )
         ]
      )
   ]
"#;
            let values = parse_portal_strings(reply);
            assert_eq!(values["button-layout"], "appmenu:minimize,close");
            assert_eq!(values["action-double-click-titlebar"], "minimize");
            assert!(!values.contains_key("num-workspaces"));
            let prefs = from_gnome(&values);
            assert_eq!(prefs.right, vec![Button::Minimize, Button::Close]);
            assert_eq!(prefs.double_click, Action::Minimize);
            assert_eq!(prefs.right_click, Action::Menu);
        }

        #[test]
        fn kwin_settings_override_defaults() {
            let mut config = HashMap::new();
            parse_ini(
                "[Windows]\nTitlebarDoubleClickCommand=Minimize\n\n[org.kde.kdecoration2]\nButtonsOnLeft=XIA\nButtonsOnRight=\n[MouseBindings]\nCommandActiveTitlebar3=Minimize\n",
                &mut config,
            );
            let prefs = from_kwin(&config);
            assert_eq!(
                prefs.left,
                vec![Button::Close, Button::Minimize, Button::Maximize]
            );
            assert!(prefs.right.is_empty());
            assert_eq!(prefs.double_click, Action::Minimize);
            assert_eq!(prefs.right_click, Action::Minimize);

            let defaults = from_kwin(&HashMap::new());
            assert_eq!(
                defaults.right,
                vec![Button::Minimize, Button::Maximize, Button::Close]
            );
            assert_eq!(defaults.double_click, Action::ToggleMaximize);
            assert_eq!(defaults.right_click, Action::Menu);
        }
    }
}
