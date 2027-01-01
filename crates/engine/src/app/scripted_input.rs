use winit::keyboard::KeyCode;
#[derive(Clone, Debug)]
pub(crate) struct ScriptedInput {
    pub frame: u64,
    pub action: ScriptedAction,
}

#[derive(Clone, Debug)]
pub(crate) enum ScriptedAction {
    Move(f32, f32),
    Click(f32, f32),
    Key(KeyCode, bool),
    LeftButton(bool),
    RightButton(bool),
    Look(f32, f32),
    Scroll(f32),
}

pub(crate) fn scripted_inputs() -> Vec<ScriptedInput> {
    let Some(spec) = asterune_env::INPUT.string() else {
        return Vec::new();
    };
    let mut inputs = Vec::new();
    for entry in spec
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        match parse_scripted_input(entry) {
            Some(input) => inputs.push(input),
            None => tracing::warn!("Ignored malformed ASTERUNE_INPUT entry {entry:?}"),
        }
    }
    inputs.sort_by_key(|input| input.frame);
    inputs
}

fn parse_scripted_input(entry: &str) -> Option<ScriptedInput> {
    let (frame, rest) = entry.split_once(':')?;
    let frame = frame.trim().parse().ok()?;
    let mut parts = rest.split(',').map(str::trim);
    let action = match parts.next()? {
        "move" => ScriptedAction::Move(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?),
        "click" => ScriptedAction::Click(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?),
        "key" => {
            let code = scripted_key_code(parts.next()?)?;
            ScriptedAction::Key(code, matches!(parts.next()?, "down" | "press"))
        }
        "lclick" => ScriptedAction::LeftButton(matches!(parts.next()?, "down" | "press")),
        "rclick" => ScriptedAction::RightButton(matches!(parts.next()?, "down" | "press")),
        "look" => ScriptedAction::Look(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?),
        "scroll" => ScriptedAction::Scroll(parts.next()?.parse().ok()?),
        _ => return None,
    };
    Some(ScriptedInput { frame, action })
}

fn scripted_key_code(name: &str) -> Option<KeyCode> {
    let upper = name.to_ascii_uppercase();
    Some(match upper.as_str() {
        "A" => KeyCode::KeyA,
        "B" => KeyCode::KeyB,
        "C" => KeyCode::KeyC,
        "D" => KeyCode::KeyD,
        "E" => KeyCode::KeyE,
        "F" => KeyCode::KeyF,
        "G" => KeyCode::KeyG,
        "H" => KeyCode::KeyH,
        "I" => KeyCode::KeyI,
        "J" => KeyCode::KeyJ,
        "K" => KeyCode::KeyK,
        "L" => KeyCode::KeyL,
        "M" => KeyCode::KeyM,
        "N" => KeyCode::KeyN,
        "O" => KeyCode::KeyO,
        "P" => KeyCode::KeyP,
        "Q" => KeyCode::KeyQ,
        "R" => KeyCode::KeyR,
        "S" => KeyCode::KeyS,
        "T" => KeyCode::KeyT,
        "U" => KeyCode::KeyU,
        "V" => KeyCode::KeyV,
        "W" => KeyCode::KeyW,
        "X" => KeyCode::KeyX,
        "Y" => KeyCode::KeyY,
        "Z" => KeyCode::KeyZ,
        "SPACE" => KeyCode::Space,
        "LSHIFT" | "SHIFT" => KeyCode::ShiftLeft,
        "LCTRL" | "CTRL" => KeyCode::ControlLeft,
        "TAB" => KeyCode::Tab,
        "ESCAPE" | "ESC" => KeyCode::Escape,
        "ENTER" | "RETURN" => KeyCode::Enter,
        "BACKSPACE" => KeyCode::Backspace,
        "BACKQUOTE" | "GRAVE" => KeyCode::Backquote,
        "UP" => KeyCode::ArrowUp,
        "DOWN" => KeyCode::ArrowDown,
        "LEFT" => KeyCode::ArrowLeft,
        "RIGHT" => KeyCode::ArrowRight,
        "F1" => KeyCode::F1,
        "F2" => KeyCode::F2,
        "F3" => KeyCode::F3,
        "F4" => KeyCode::F4,
        "F5" => KeyCode::F5,
        "F6" => KeyCode::F6,
        "F7" => KeyCode::F7,
        "F8" => KeyCode::F8,
        "F9" => KeyCode::F9,
        "F10" => KeyCode::F10,
        "F11" => KeyCode::F11,
        "F12" => KeyCode::F12,
        "0" => KeyCode::Digit0,
        "1" => KeyCode::Digit1,
        "2" => KeyCode::Digit2,
        "3" => KeyCode::Digit3,
        "4" => KeyCode::Digit4,
        "5" => KeyCode::Digit5,
        "6" => KeyCode::Digit6,
        "7" => KeyCode::Digit7,
        "8" => KeyCode::Digit8,
        "9" => KeyCode::Digit9,
        _ => return None,
    })
}
