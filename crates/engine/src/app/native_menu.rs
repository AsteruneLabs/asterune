use serde_json::Value;

#[cfg(target_os = "macos")]
pub(crate) fn set(description: &Value) -> Result<bool, String> {
    macos::set(description)?;
    Ok(true)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn set(_description: &Value) -> Result<bool, String> {
    Ok(false)
}

pub(crate) fn take_chosen() -> Vec<String> {
    CHOSEN.with(|chosen| std::mem::take(&mut *chosen.borrow_mut()))
}

pub(crate) fn on_chosen(wake: impl Fn() + 'static) {
    WAKE.with(|slot| *slot.borrow_mut() = Some(Box::new(wake)));
}

thread_local! {
    static CHOSEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static WAKE: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn choose(id: String) {
    CHOSEN.with(|chosen| chosen.borrow_mut().push(id));
    WAKE.with(|wake| {
        if let Some(wake) = wake.borrow().as_ref() {
            wake();
        }
    });
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
struct KeyEquivalent {
    key: String,
    command: bool,
    shift: bool,
    option: bool,
    control: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn key_equivalent(combo: &str) -> Option<KeyEquivalent> {
    let mut parts: Vec<&str> = combo.split('+').collect();
    let key = if combo.ends_with("++") {
        parts.truncate(parts.len().saturating_sub(2));
        "+"
    } else {
        parts.pop()?
    };
    let mut equivalent = KeyEquivalent {
        key: key_character(key)?,
        command: false,
        shift: false,
        option: false,
        control: false,
    };
    for modifier in parts {
        match modifier {
            "Ctrl" => equivalent.command = true,
            "Shift" => equivalent.shift = true,
            "Alt" => equivalent.option = true,
            "Meta" => equivalent.control = true,
            _ => return None,
        }
    }
    Some(equivalent)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn key_character(key: &str) -> Option<String> {
    let function = |offset: u32| char::from_u32(0xF700 + offset).map(String::from);
    if let Some(letter) = key.strip_prefix("Key")
        && letter.len() == 1
    {
        return Some(letter.to_ascii_lowercase());
    }
    if let Some(digit) = key.strip_prefix("Digit")
        && digit.len() == 1
    {
        return Some(digit.to_owned());
    }
    if let Some(number) = key.strip_prefix('F')
        && let Ok(number) = number.parse::<u32>()
        && (1..=20).contains(&number)
    {
        return function(0x04 + number - 1);
    }
    Some(
        match key {
            "ArrowUp" => return function(0x00),
            "ArrowDown" => return function(0x01),
            "ArrowLeft" => return function(0x02),
            "ArrowRight" => return function(0x03),
            "Delete" => return function(0x28),
            "Home" => return function(0x29),
            "End" => return function(0x2B),
            "PageUp" => return function(0x2C),
            "PageDown" => return function(0x2D),
            "Backspace" => "\u{8}",
            "Enter" | "NumpadEnter" => "\r",
            "Escape" => "\u{1b}",
            "Tab" => "\t",
            "Space" => " ",
            "Equal" => "=",
            "Minus" => "-",
            "BracketLeft" => "[",
            "BracketRight" => "]",
            "Slash" => "/",
            "Backslash" => "\\",
            "Comma" => ",",
            "Period" => ".",
            "Semicolon" => ";",
            "Quote" => "'",
            "Backquote" => "`",
            "+" => "+",
            _ => return None,
        }
        .to_owned(),
    )
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::ffi::c_void;

    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
    use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
    use objc2_app_kit::{
        NSApplication, NSEvent, NSEventModifierFlags, NSMenu, NSMenuDelegate, NSMenuItem,
    };
    use objc2_foundation::{MainThreadMarker, NSString};
    use serde_json::Value;

    use super::{choose, key_equivalent};
    use asterune_game_core::Payload;

    struct Built {
        target: Retained<MenuTarget>,
        ids: Vec<String>,
        description: Value,
    }

    thread_local! {
        static BUILT: RefCell<Option<Built>> = const { RefCell::new(None) };
    }

    declare_class!(
        struct MenuTarget;

        unsafe impl ClassType for MenuTarget {
            type Super = NSObject;
            type Mutability = mutability::MainThreadOnly;
            const NAME: &'static str = "AsteruneMenuTarget";
        }

        impl DeclaredClass for MenuTarget {}

        unsafe impl MenuTarget {
            #[method(choose:)]
            fn choose_item(&self, item: &NSMenuItem) {
                // SAFETY: reading the tag of the item AppKit hands over.
                let tag = unsafe { item.tag() };
                let id = BUILT.with(|built| {
                    built
                        .borrow()
                        .as_ref()
                        .and_then(|built| usize::try_from(tag).ok().and_then(|tag| built.ids.get(tag).cloned()))
                });
                if let Some(id) = id {
                    choose(id);
                }
            }
        }

        unsafe impl NSObjectProtocol for MenuTarget {}

        unsafe impl NSMenuDelegate for MenuTarget {
            #[method(menuHasKeyEquivalent:forEvent:target:action:)]
            fn has_key_equivalent(
                &self,
                _menu: &NSMenu,
                _event: &NSEvent,
                _target: *mut c_void,
                _action: *mut c_void,
            ) -> Bool {
                Bool::NO
            }
        }
    );

    impl MenuTarget {
        fn new(main: MainThreadMarker) -> Retained<Self> {
            let this = main.alloc::<Self>().set_ivars(());
            // SAFETY: NSObject's plain initializer.
            unsafe { msg_send_id![super(this), init] }
        }
    }

    fn role_action(role: &str) -> Option<Sel> {
        Some(match role {
            "hide" => sel!(hide:),
            "hideOthers" => sel!(hideOtherApplications:),
            "showAll" => sel!(unhideAllApplications:),
            "minimize" => sel!(performMiniaturize:),
            "zoom" => sel!(performZoom:),
            "fullscreen" => sel!(toggleFullScreen:),
            "front" => sel!(arrangeInFront:),
            _ => return None,
        })
    }

    struct Builder<'a> {
        main: MainThreadMarker,
        app: &'a NSApplication,
        target: &'a MenuTarget,
        ids: Vec<String>,
    }

    impl Builder<'_> {
        fn menu(&mut self, title: &str, items: &[Value], takes_keys: bool) -> Retained<NSMenu> {
            // SAFETY: a new menu, on the main thread.
            let menu =
                unsafe { NSMenu::initWithTitle(self.main.alloc(), &NSString::from_str(title)) };
            // SAFETY: as above; the delegate is the target, which `BUILT`
            // keeps alive as long as the menus are up.
            unsafe {
                menu.setAutoenablesItems(false);
                if !takes_keys {
                    menu.setDelegate(Some(ProtocolObject::from_ref(self.target)));
                }
            }
            for spec in items {
                let item = self.item(spec, takes_keys);
                menu.addItem(&item);
            }
            menu
        }

        fn item(&mut self, spec: &Value, takes_keys: bool) -> Retained<NSMenuItem> {
            let main = self.main;
            let Some(title) = spec.text("title") else {
                return NSMenuItem::separatorItem(main);
            };
            let title = NSString::from_str(title);
            if spec.flag("header") {
                if NSMenuItem::class()
                    .class_method(sel!(sectionHeaderWithTitle:))
                    .is_some()
                {
                    // SAFETY: a class constructor this macOS has.
                    return unsafe { NSMenuItem::sectionHeaderWithTitle(&title, main) };
                }
            }
            let role = spec.text("role");
            let action = match role {
                Some(role) => role_action(role),
                None => Some(sel!(choose:)),
            };
            let empty = NSString::from_str("");
            // SAFETY: a new item, on the main thread.
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(main.alloc(), &title, action, &empty)
            };
            // SAFETY: setting up the item just made, on the main thread.
            unsafe {
                if role.is_none() && !spec.flag("header") {
                    item.setTarget(Some(self.target));
                    item.setTag(self.ids.len() as isize);
                    self.ids
                        .push(spec.text("id").unwrap_or_default().to_owned());
                }
                if let Some(key) = spec.text("key").and_then(key_equivalent) {
                    item.setKeyEquivalent(&NSString::from_str(&key.key));
                    let mut mask = NSEventModifierFlags::empty();
                    for (held, flag) in [
                        (
                            key.command,
                            NSEventModifierFlags::NSEventModifierFlagCommand,
                        ),
                        (key.shift, NSEventModifierFlags::NSEventModifierFlagShift),
                        (key.option, NSEventModifierFlags::NSEventModifierFlagOption),
                        (
                            key.control,
                            NSEventModifierFlags::NSEventModifierFlagControl,
                        ),
                    ] {
                        if held {
                            mask |= flag;
                        }
                    }
                    item.setKeyEquivalentModifierMask(mask);
                }
                item.setEnabled(spec.boolean("enabled").unwrap_or(true) && !spec.flag("header"));
                if spec.flag("checked") {
                    item.setState(1);
                }
                if let Some(hint) = spec.text("hint") {
                    item.setToolTip(Some(&NSString::from_str(hint)));
                }
            }
            if role == Some("services") {
                let services = NSMenu::new(main);
                item.setSubmenu(Some(&services));
                // SAFETY: the application's Services menu, on the main thread.
                unsafe { self.app.setServicesMenu(Some(&services)) };
            } else if let Some(items) = spec.get("items").and_then(Value::as_array) {
                let submenu = self.menu(spec.text("title").unwrap_or_default(), items, takes_keys);
                item.setSubmenu(Some(&submenu));
            }
            item
        }
    }

    pub(super) fn set(description: &Value) -> Result<(), String> {
        let main = MainThreadMarker::new().ok_or("the menu bar is set on the main thread")?;
        let unchanged = BUILT.with(|built| {
            built
                .borrow()
                .as_ref()
                .is_some_and(|built| built.description == *description)
        });
        if unchanged {
            return Ok(());
        }
        let menus = description
            .get("menus")
            .and_then(Value::as_array)
            .ok_or("setMenu expects menus")?;
        let app = NSApplication::sharedApplication(main);
        let target = BUILT
            .with(|built| built.borrow().as_ref().map(|built| built.target.clone()))
            .unwrap_or_else(|| MenuTarget::new(main));
        let mut builder = Builder {
            main,
            app: &app,
            target: &target,
            ids: Vec::new(),
        };
        let bar = NSMenu::new(main);
        for spec in menus {
            let title = spec.text("title").unwrap_or_default();
            let items = spec
                .get("items")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            let menu = builder.menu(title, items, spec.flag("keys"));
            let holder = NSMenuItem::new(main);
            holder.setSubmenu(Some(&menu));
            bar.addItem(&holder);
            // SAFETY: the application's menus, set on the main thread.
            unsafe {
                match spec.text("role") {
                    Some("window") => app.setWindowsMenu(Some(&menu)),
                    Some("help") => app.setHelpMenu(Some(&menu)),
                    _ => {}
                }
            }
        }
        let ids = builder.ids;
        app.setMainMenu(Some(&bar));
        BUILT.with(|built| {
            *built.borrow_mut() = Some(Built {
                target,
                ids,
                description: description.clone(),
            });
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos_become_key_equivalents() {
        assert_eq!(
            key_equivalent("Ctrl+Shift+KeyS"),
            Some(KeyEquivalent {
                key: "s".into(),
                command: true,
                shift: true,
                option: false,
                control: false,
            })
        );
        let fullscreen = key_equivalent("Ctrl+Meta+KeyF").unwrap();
        assert!(fullscreen.command && fullscreen.control && !fullscreen.option);
        assert_eq!(key_equivalent("F5").unwrap().key, "\u{F708}");
        assert_eq!(key_equivalent("Alt+ArrowUp").unwrap().key, "\u{F700}");
        assert_eq!(key_equivalent("Backspace").unwrap().key, "\u{8}");
        assert_eq!(key_equivalent("Ctrl++").unwrap().key, "+");
        assert_eq!(key_equivalent("Ctrl+Digit0").unwrap().key, "0");
        assert_eq!(key_equivalent("Hyper+KeyS"), None);
        assert_eq!(key_equivalent("Ctrl+Gamepad"), None);
    }
}
