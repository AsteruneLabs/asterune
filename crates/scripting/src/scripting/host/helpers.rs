use mlua::{Lua, Value};

pub(crate) fn value_as_f32(value: &Value) -> Option<f32> {
    match value {
        Value::Number(n) => Some(*n as f32),
        Value::Integer(n) => Some(*n as f32),
        _ => None,
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Coerced(f64);

impl Coerced {
    pub(super) fn from_value(value: &Value) -> Self {
        Self(match value {
            Value::Number(number) => *number,
            Value::Integer(number) => *number as f64,
            Value::String(text) => text
                .to_str()
                .ok()
                .and_then(|text| parse_lua_number(&text))
                .unwrap_or(0.0),
            _ => 0.0,
        })
    }

    pub(crate) unsafe fn from_stack(
        state: *mut mlua::ffi::lua_State,
        index: std::ffi::c_int,
    ) -> Self {
        use mlua::ffi;
        // SAFETY: reads of the running state's stack, per the contract.
        Self(unsafe {
            match ffi::lua_type(state, index) {
                ffi::LUA_TNUMBER => ffi::lua_tonumberx(state, index, std::ptr::null_mut()),
                ffi::LUA_TSTRING => {
                    let mut length = 0;
                    let data = ffi::lua_tolstring(state, index, &mut length);
                    std::str::from_utf8(std::slice::from_raw_parts(data.cast::<u8>(), length))
                        .ok()
                        .and_then(parse_lua_number)
                        .unwrap_or(0.0)
                }
                _ => 0.0,
            }
        })
    }

    pub(crate) fn f32(self) -> f32 {
        self.0 as f32
    }

    pub(crate) fn i32(self) -> i32 {
        if self.0.is_nan() {
            return 0;
        }
        self.0
            .trunc()
            .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    }
}

impl mlua::FromLua for Coerced {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        Ok(Self::from_value(&value))
    }

    #[inline]
    unsafe fn from_stack(index: std::ffi::c_int, lua: &mlua::RawLua) -> mlua::Result<Self> {
        // SAFETY: the index is one of the running call's arguments.
        Ok(unsafe { Self::from_stack(lua.state(), index) })
    }
}

fn parse_lua_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest.trim_start()),
        None => (1.0, text.strip_prefix('+').unwrap_or(text).trim_start()),
    };
    if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex, 16)
            .ok()
            .map(|value| sign * value as f64);
    }
    digits.parse::<f64>().ok().map(|value| sign * value)
}
